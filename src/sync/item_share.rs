//! Separate encrypted spaces for a thread or a project's conversations.
//! Never export the workspace through an item transport. Only visible text
//! crosses this boundary. No tool receipts, instructions, files or grants.
use super::{
    adapter, chat,
    core::{self, Device, Kind, SpaceKeys},
    hosted::Client,
    space::{Identity, Space},
    transport::{self, Progress, Transport},
};
use crate::{
    ollama::Message,
    state::{Conversation, State},
};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
};
use tokio::time::{Duration, Instant};

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Shares {
    pub links: Vec<Link>,
    pub received: BTreeSet<u64>,
    pub projects: BTreeSet<PathBuf>,
    #[serde(skip)]
    pub status: String,
    #[serde(skip)]
    pub busy: bool,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct Link {
    identity: Identity,
    destination: String,
    project: Option<PathBuf>,
    chats: BTreeMap<u64, String>,
    #[serde(default)]
    removed: BTreeSet<String>,
    #[serde(default)]
    pending_deletes: BTreeSet<String>,
    pub name: String,
    pub invite: String,
    pub(crate) progress: Progress,
    pub status: String,
}

impl Link {
    fn mark(&self,state:&State)->u64 {
        use std::hash::{Hash,Hasher};
        let mut hash=std::collections::hash_map::DefaultHasher::new();
        let mut ids=self.chats.keys().copied().collect::<BTreeSet<_>>();
        if let Some(root)=&self.project{
            for (&id,c) in &state.chats {if c.thread.project.as_ref()==Some(root){ids.insert(id);}}
            if state.thread.project.as_ref()==Some(root){ids.insert(state.chat_id);}
        }
        for id in ids {
            if let Some((thread,history))=state.thread_data(id) {
                id.hash(&mut hash);thread.title.hash(&mut hash);history.len().hash(&mut hash);
                if let Some(last)=history.last(){last.content.hash(&mut hash);}
            }
        }
        self.pending_deletes.hash(&mut hash);
        hash.finish()
    }
    pub(crate) fn tracks(&self, id: u64) -> bool {
        self.chats.contains_key(&id)
    }

    pub(crate) fn originated_here(&self, id: u64) -> bool {
        self.chats.get(&id).is_some_and(|gid| {
            // Branches of a single-item share use one common stream. Do not
            // delete another branch as a side effect of deleting one chat.
            self.chats.values().filter(|other| *other == gid).count() == 1
                && (gid == "thread" || gid.split_once('-').is_some_and(|(origin, _)| origin == self.identity.device.id))
        })
    }

    pub(crate) fn remove_chat(&mut self, id: u64, everywhere: bool) {
        if let Some(gid) = self.chats.remove(&id) {
            if everywhere { self.pending_deletes.insert(gid.clone()); }
            if !self.chats.values().any(|g| g == &gid) { self.removed.insert(gid); }
        }
    }
    pub fn id(&self) -> &str {
        &self.identity.keys.space
    }
    pub fn includes(&self, id: u64, path: Option<&Path>) -> bool {
        match &self.project {
            Some(root) => Some(root.as_path()) == path,
            None => self.chats.contains_key(&id),
        }
    }
}

#[derive(Serialize, Deserialize)]
pub(crate) enum Command {
    Create {
        chat: u64,
        project: bool,
        destination: String,
        admin: String,
    },
    Join {
        destination: String,
        invite: String,
    },
    Leave(String),
    Sync(String),
}

#[derive(Serialize, Deserialize)]
enum Invite {
    Folder(SpaceKeys),
    Hosted { space: String, password: String },
}

fn hosted(destination: &str) -> Result<bool> {
    if destination.contains("://") {
        let u = reqwest::Url::parse(destination)?;
        ensure!(
            u.username().is_empty()
                && u.password().is_none()
                && u.query().is_none()
                && u.fragment().is_none()
                && (u.scheme() == "https"
                    || u.scheme() == "http"
                        && matches!(u.host_str(), Some("127.0.0.1" | "localhost" | "[::1]"))),
            "Use an HTTPS sync server or a local test server"
        );
        Ok(true)
    } else {
        ensure!(
            Path::new(destination).is_absolute(),
            "Choose an absolute shared folder path or an HTTPS sync server"
        );
        Ok(false)
    }
}

fn code(invite: &Invite) -> Result<String> {
    Ok(format!(
        "spindle-item-1.{}",
        core::b64(&serde_json::to_vec(invite)?)
    ))
}
fn parse(invite: &str) -> Result<Invite> {
    ensure!(invite.len() < 8192, "Invalid invitation");
    let data = invite
        .trim()
        .strip_prefix("spindle-item-1.")
        .context("Use a Spindle item invitation")?;
    serde_json::from_slice(&core::unb64(data)?).context("Invalid invitation")
}

fn lines(state: &State, id: u64) -> Vec<(String, String, Vec<String>, serde_json::Value)> {
    let Some((thread, history)) = state.thread_data(id) else {
        return Vec::new();
    };
    history
        .iter()
        .enumerate()
        .filter(|(i, m)| {
            matches!(m.role.as_str(), "user" | "assistant")
                && !thread.tool_results.contains(i)
                && !m.content.is_empty()
                && !(m.role == "user" && thread.turns.get(&(i + 1)).is_some_and(|t| t.subagent))
                && !thread.turns.get(i).is_some_and(|t| t.subagent || t.failed)
        })
        .map(|(_, m)| {
            (
                m.role.clone(),
                m.content.clone(),
                vec![],
                serde_json::Value::Null,
            )
        })
        .collect()
}

struct Stream {
    gid: String,
    title: String,
    turns: Vec<chat::Turn>,
}
struct Update {
    deleted: BTreeSet<String>,
    link: Link,
    streams: Vec<Stream>,
    joined: bool,
}

async fn setup(state: &State, cmd: Command, dir: &Path) -> Result<(Link, bool)> {
    match cmd {
        Command::Sync(id) => Ok((
            state
                .item_shares
                .links
                .iter()
                .find(|r| r.id() == id)
                .context("No such item share")?
                .clone(),
            false,
        )),
        Command::Create {
            chat,
            project,
            destination,
            admin,
        } => {
            let (t, h) = state
                .thread_data(chat)
                .context("Conversation no longer available")?;
            let (path, name) = if project {
                let path = t.project.clone().context("Choose a project conversation")?;
                let item = crate::projects::existing(&path)?.context("Project unavailable")?;
                (Some(path), item.name)
            } else {
                (None, t.label(h).to_owned())
            };
            let online = hosted(&destination)?;
            let mut space = Space::create(&super::live::hostname(), None)?;
            space.dir = Some(dir.join(&space.id.device.id));
            space.id.secrets = false;
            space.id.keys.secrets.clear();
            let sid = &space.id.keys.space;
            let invite = if online {
                let c = Client::new(&destination, sid, &space.id.device)?;
                let password = core::b64(&crate::vault::random::<32>()?);
                c.create_space(&admin).await?;
                c.set_account(&format!("item-{sid}"), &password, &space.keys_for(false))
                    .await?;
                Invite::Hosted {
                    space: sid.clone(),
                    password,
                }
            } else {
                Invite::Folder(space.keys_for(false))
            };
            space.save()?;
            space.put(
                Kind::Project,
                "item",
                json!({"version":1,"project":project,"name":name}),
            )?;
            let chats = if project {
                BTreeMap::new()
            } else {
                BTreeMap::from([(chat, "thread".into())])
            };
            Ok((
                Link {
                    identity: space.id,
                    destination,
                    project: path,
                    chats,
                    removed: Default::default(),
                    pending_deletes: Default::default(),
                    name,
                    invite: code(&invite)?,
                    progress: Progress::default(),
                    status: String::new(),
                },
                false,
            ))
        }
        Command::Join {
            destination,
            invite,
        } => {
            let device = Device::generate(&super::live::hostname())?;
            let keys = match (hosted(&destination)?, parse(&invite)?) {
                (false, Invite::Folder(keys)) => keys,
                (true, Invite::Hosted { space, password }) => {
                    ensure!(
                        space.chars().all(|c| c.is_ascii_hexdigit()),
                        "Invalid share ID"
                    );
                    Client::join_with_account(
                        &destination,
                        &format!("item-{space}"),
                        &password,
                        &device,
                    )
                    .await?
                }
                _ => bail!("Invitation and destination types differ"),
            };
            ensure!(
                keys.secrets.is_empty()
                    && keys.epochs.len() == 1
                    && keys
                        .epochs
                        .get(&1)
                        .is_some_and(|k| core::space_id(k) == keys.space),
                "Invalid item keys"
            );
            ensure!(
                !state.item_shares.links.iter().any(|l| l.id() == keys.space),
                "Already joined"
            );
            let identity = Identity {
                keys,
                device,
                secrets: false,
            };
            Ok((
                Link {
                    identity,
                    destination,
                    project: None,
                    chats: Default::default(),
                    removed: Default::default(),
                    pending_deletes: Default::default(),
                    name: String::new(),
                    invite: String::new(),
                    progress: Progress::default(),
                    status: String::new(),
                },
                true,
            ))
        }
        Command::Leave(_) => bail!("Leave is local"),
    }
}

async fn exchange(state: State, cmd: Command, dir: PathBuf) -> Result<Update> {
    let (mut link, joined) = setup(&state, cmd, &dir).await?;
    let mut space = Space::open(
        link.identity.clone(),
        Some(dir.join(&link.identity.device.id)),
    )?;
    let t = if hosted(&link.destination)? {
        Transport::Hosted(Client::new(
            &link.destination,
            link.id(),
            &link.identity.device,
        )?)
    } else {
        Transport::Folder(PathBuf::from(&link.destination))
    };
    let mut received = 0;
    let mut sent = 0;
    for pass in 0..2 {
        loop {
            let outcome = transport::sync(&mut space, &t, &mut link.progress).await?;
            received += outcome.received;
            sent += outcome.sent;
            if !outcome.more {
                break;
            }
            ensure!(
                outcome.received + outcome.sent > 0,
                "Sync stalled. Try again."
            );
        }
        if pass == 1 {
            break;
        }
        let item = space
            .value(Kind::Project, "item")
            .context("No item here. Check the destination and invitation.")?;
        ensure!(item["version"] == 1, "Unsupported item share");
        if joined {
            link.name = item["name"]
                .as_str()
                .unwrap_or("Shared")
                .chars()
                .take(80)
                .collect();
            if item["project"] == true {
                let root = PathBuf::from(state.preferences.projects_dir.trim());
                ensure!(
                    root.is_absolute(),
                    "Set a projects folder in Settings before joining a project"
                );
                // A new private directory, never a match by name or a peer-provided path.
                std::fs::create_dir_all(&root)?;
                let path = root.join(format!("Shared-{}", &space.id.device.id[..12]));
                std::fs::create_dir(&path)?;
                link.project = Some(crate::projects::create(&path, &link.name)?.path);
            }
            space.publish_self(space.member_entry()?)?;
            continue;
        }
        ensure!(
            space.is_member(&space.id.device.id),
            "This device is no longer a member"
        );
        let mut published = 0;
        for gid in link.pending_deletes.clone() {
            if space.value(Kind::Chat, &gid).is_some() {
                published += usize::from(space.delete(Kind::Chat, &gid)?.is_some());
            }
            link.pending_deletes.remove(&gid);
        }
        for id in std::iter::once(state.chat_id).chain(
            state
                .chats
                .keys()
                .copied()
                .filter(|id| *id != state.chat_id),
        ) {
            let Some((thread, h)) = state.thread_data(id) else {
                continue;
            };
            if !link.includes(id, thread.project.as_deref()) || crate::bobbins::withhold_chat(&state, id) {
                continue;
            }
            let gid = link
                .chats
                .entry(id)
                .or_insert_with(|| format!("{}-{id}", space.id.device.id));
            let turns = chat::chain(&lines(&state, id));
            let records = space.item(Kind::Chat, gid);
        if link.removed.contains(gid) || records.iter().any(|r| r.2.deleted) { continue; }
            let known = chat::collect(&records);
            ensure!(!known.has_gaps(), "Waiting for missing chat history");
            let first = records.is_empty();
            let title = thread.label(h);
            let delta = turns.into_iter().filter(|t| !known.contains(t));
            published += adapter::publish_chat_updates(
                &mut space,
                gid,
                json!({"title":title}),
                vec![],
                delta,
                first,
                true,
            )?;
        }
        if published == 0 {
            break;
        }
    }
    let mut streams = vec![];
    let mut deleted = BTreeSet::new();
    for (gid, meta) in space.items(Kind::Chat) {
        if link.project.is_none() && gid != "thread" {
            continue;
        }
        let records = space.item(Kind::Chat, &gid);
        if meta.is_none() || records.iter().any(|r| r.2.deleted) {
            deleted.insert(gid);
            continue;
        }
        if link.removed.contains(&gid) { continue; }
        let Some((_, first, _)) = records.first() else {
            continue;
        };
        let transcript = chat::collect(&records);
        ensure!(!transcript.has_gaps(), "Waiting for missing messages");
        let view = chat::view_transcript(&transcript, &first.device, None, &BTreeSet::new());
        let title = meta
            .as_ref()
            .and_then(|v| v["title"].as_str())
            .unwrap_or("Shared conversation")
            .chars()
            .take(120)
            .collect::<String>();
        for line in std::iter::once(view.main).chain(view.branches.into_iter().map(|b| b.turns)) {
            ensure!(
                line.iter()
                    .all(|p| matches!(p.turn.role.as_str(), "user" | "assistant")
                        && p.turn.images.is_empty()),
                "Unexpected content in shared transcript"
            );
            streams.push(Stream {
                gid: gid.clone(),
                title: title.clone(),
                turns: line.into_iter().map(|p| p.turn).collect(),
            });
        }
    }
    link.status = format!(
        "{} · {sent} sent · {received} received",
        chrono::Local::now().format("%H:%M")
    );
    Ok(Update {
        deleted,
        link,
        streams,
        joined,
    })
}

// Apply only a suffix of the visible text. Local edits made in flight win.
// Concurrent lines stay as independent chats and can both continue syncing.
fn accept(state: &mut State, update: Update) -> Result<()> {
    let Update {
        deleted,
        mut link,
        streams,
        joined,
    } = update;
    if joined && let Some(p) = &link.project {
        state.item_shares.projects.insert(p.clone());
    }
    let mut changed = 0;
    // A user may have removed a chat while the transport held its snapshot.
    if let Some(current) = state.item_shares.links.iter().find(|l| l.id() == link.id()) {
        link.removed.extend(current.removed.iter().cloned());
        link.pending_deletes.extend(current.pending_deletes.difference(&deleted).cloned());
        link.chats.retain(|_, gid| !link.removed.contains(gid));
    }
    let gone: Vec<_> = link.chats.iter().filter_map(|(&id, gid)| deleted.contains(gid).then_some(id)).collect();
    for id in gone {
        if state.thread_data(id).is_some() {
            if state.thread_work(id).0 != 0 || state.requests.iter().any(|r|r.chat==id)
                || state.browser_reads.contains_key(&id) || state.space.as_ref().is_some_and(|s|s.remote.waiting_in(id)) {
                continue;
            }
            state.forget_thread(id)?;
            changed += 1;
        }
        state.item_shares.received.remove(&id);
        link.remove_chat(id, false);
    }
    for stream in streams {
        if link.removed.contains(&stream.gid) { continue; }
        let mut best = None;
        let mut covered = false;
        for (&id, gid) in &link.chats {
            if &stream.gid != gid {
                continue;
            }
            let Some((t, _)) = state.thread_data(id) else {
                continue;
            };
            if !link.includes(id, t.project.as_deref()) {
                continue;
            }
            let local = lines(state, id);
            if local
                .iter()
                .zip(&stream.turns)
                .all(|(l, r)| l.0 == r.role && l.1 == r.content)
            {
                if local.len() >= stream.turns.len() {
                    covered = true;
                    break;
                }
                if best.is_none_or(|(_, len)| local.len() > len) {
                    best = Some((id, local.len()));
                }
            }
        }
        if covered {
            continue;
        }
        let (id, skip) = if let Some((id, n)) = best {
            if state
                .queue
                .iter()
                .any(|q| q.origin.unwrap_or(state.chat_id) == id)
                || state.requests.iter().any(|p| p.chat == id)
                || state
                    .space
                    .as_ref()
                    .is_some_and(|s| s.remote.waiting_in(id))
                || state.browser_reads.contains_key(&id)
            {
                continue;
            }
            (id, n)
        } else {
            state.serial += 1;
            let id = state.serial;
            let mut c = Conversation::default();
            c.thread.title = if link.chats.values().any(|g| g == &stream.gid) {
                format!("{} · branch", stream.title)
            } else {
                stream.title
            };
            c.thread.started = true;
            c.thread.project = link.project.clone();
            c.thread.section = "Shared items".into();
            state.chats.insert(id, c);
            link.chats.insert(id, stream.gid);
            state.item_shares.received.insert(id);
            (id, 0)
        };
        let h = if id == state.chat_id {
            &mut state.history
        } else {
            &mut state.chats.get_mut(&id).unwrap().history
        };
        h.extend(
            stream
                .turns
                .into_iter()
                .skip(skip)
                .map(|t| Message::new(&t.role, t.content)),
        );
        state.note_thread_update(id);
        if id != state.chat_id {
            state.unread.insert(id);
        }
        changed += 1;
    }
    if let Some(previous) = state
        .item_shares
        .links
        .iter_mut()
        .find(|l| l.id() == link.id())
    {
        *previous = link;
    } else {
        state.item_shares.links.push(link);
    }
    state.item_shares.status = format!("Item sync finished · {changed} conversations updated");
    Ok(())
}

pub(crate) struct Worker {
    marks:BTreeMap<String,u64>,
    job: Option<tokio::task::JoinHandle<Result<Update>>>,
    next: Instant,
    cursor: usize,
}
impl Default for Worker {
    fn default() -> Self {
        Self {
            marks:Default::default(),
            job: None,
            next: Instant::now(),
            cursor: 0,
        }
    }
}
impl Worker {
    pub fn start(&mut self, state: &mut State, cmd: Command) -> Result<String> {
        ensure!(self.job.is_none(), "An item sync is already running");
        if let Command::Leave(id) = cmd {
            state.item_shares.links.retain(|l| l.id() != id);
            state.item_shares.status =
                "Stopped syncing here. Other copies and their access remain.".into();
            return Ok(state.item_shares.status.clone());
        }
        let snapshot = state.clone();
        let dir = crate::runtime::data_dir().join("item-shares");
        self.job = Some(tokio::spawn(async move {
            tokio::time::timeout(Duration::from_secs(120), exchange(snapshot, cmd, dir))
                .await
                .context("Item sync timed out")?
        }));
        state.item_shares.busy = true;
        state.item_shares.status = "Syncing shared item…".into();
        Ok(state.item_shares.status.clone())
    }
    pub fn tick(&mut self, state: &mut State) {
        let n = state.item_shares.links.len();
        if self.job.is_none() && n > 0 && Instant::now() >= self.next {
            self.next=Instant::now()+Duration::from_secs(5);
            let index=self.cursor%n;
            self.cursor = self.cursor.wrapping_add(1);
            let link=&state.item_shares.links[index];
            let id=link.id().to_owned();
            let mark=link.mark(state);
            let now=crate::automation::now() as u64;
            let pending=!link.pending_deletes.is_empty();
            let s=&mut state.item_shares.links[index].progress.schedule;
            if pending || self.marks.insert(id.clone(),mark).is_some_and(|previous|previous!=mark){s.signal(now,now);}
            if !s.due(now){return;}
            s.checked(now);
            let _ = self.start(state, Command::Sync(id));
        }
    }
    pub async fn wake(&mut self, state: &mut State) {
        if let Some(job) = self.job.as_mut() {
            let result = job
                .await
                .context("Item sync interrupted")
                .and_then(|r| r)
                .and_then(|u| {
                    if u.joined
                        && let Some(path) = &u.link.project
                        && let Some(project) = crate::projects::existing(path)?
                    {
                        crate::projects::library(Some(&project))?;
                    }
                    accept(state, u)
                });
            if let Err(err) = result {
                state.item_shares.status = format!("Item sync failed · {err:#}");
            }
            state.item_shares.busy = false;
            self.next = Instant::now()
                + Duration::from_secs((45 / state.item_shares.links.len().max(1) as u64).max(5));
            self.job = None;
        } else if !state.item_shares.links.is_empty() {
            tokio::time::sleep_until(self.next).await
        } else {
            std::future::pending::<()>().await
        }
    }
}
impl Drop for Worker {
    fn drop(&mut self) {
        if let Some(job) = &self.job {
            job.abort();
        }
    }
}
#[cfg(test)]
mod tests {
    use super::*;

    fn example() -> State {
        let mut s = State {
            chat_id: 1,
            serial: 2,
            ..Default::default()
        };
        s.thread.title = "Visible".into();
        s.history.push(Message::new("user", "hello"));
        s.history.push(Message::new("user", "internal receipt"));
        s.thread.tool_results.insert(1);
        let mut c = Conversation::default();
        c.history.push(Message::new("user", "private sibling"));
        s.chats.insert(2, c);
        s
    }
    async fn refresh(s: &mut State, dir: &Path) -> Result<()> {
        let cmd = Command::Sync(s.item_shares.links[0].id().into());
        let update = exchange(s.clone(), cmd, dir.to_owned()).await?;
        accept(s, update)
    }

    #[tokio::test]
    async fn hosted_item_survives_offline_recipient() -> Result<()> {
        use crate::sync::hosted::{Mode, tests::start_in};
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let (destination, task) = start_in(&dir.join("server"), Mode::Store, Duration::ZERO).await;
        let mut a = example();
        let update = exchange(
            a.clone(),
            Command::Create {
                chat: 1,
                project: false,
                destination: destination.clone(),
                admin: "admin-token".into(),
            },
            dir.to_owned(),
        )
        .await?;
        let invite = update.link.invite.clone();
        accept(&mut a, update)?;
        let mut b = State::default();
        let update = exchange(
            b.clone(),
            Command::Join {
                destination,
                invite,
            },
            dir.to_owned(),
        )
        .await?;
        accept(&mut b, update)?;
        assert_eq!(b.chats.len(), 1);
        let c = b.chats.values_mut().next().unwrap();
        assert_eq!(c.history.len(), 1);
        assert_eq!(c.history[0].content, "hello");
        c.history.push(Message::new("assistant", "later"));
        refresh(&mut b, dir).await?;
        refresh(&mut a, dir).await?;
        assert_eq!(a.history.last().unwrap().content, "later");
        task.abort();
        Ok(())
    }

    #[tokio::test]
    #[ignore = "manual sync measurements on loopback"]
    async fn measure_item_sync() -> Result<()> {
        use crate::sync::hosted::{Mode, tests::start_in};
        let root = tempfile::tempdir()?;
        let (url, server) = start_in(root.path(), Mode::Store, Duration::ZERO).await;
        for compress in [false, true] {
            let mut a = Space::create("a", None)?;
            let mut b = crate::sync::space::tests::joined(&mut a, "b");
            let ca = Client::new(&url, &a.id.keys.space, &a.id.device)?;
            ca.create_space("admin-token").await?;
            ca.add_device(&b.id.device.id).await?;
            let ta = Transport::Hosted(ca);
            let tb = Transport::Hosted(Client::new(&url, &b.id.keys.space, &b.id.device)?);
            let (mut pa, mut pb) = (Progress::default(), Progress::default());
            let mut prior = 0;
            let mut msgs = Vec::new();
            for count in [1000, 1, 0] {
                let start = Instant::now();
                let skip = msgs.len();
                for i in skip..skip + count {
                    let body = (0..20)
                        .map(|j| {
                            format!(
                                "Step {j} of run {i}: tested component {} and saved the result.\n",
                                (i * 23 + j * 47) % 313
                            )
                        })
                        .collect::<String>();
                    msgs.push((
                        "assistant".to_owned(),
                        body,
                        vec![],
                        serde_json::Value::Null,
                    ));
                }
                let turns = chat::chain(&msgs);
                adapter::publish_chat_updates(
                    &mut a,
                    "id",
                    json!({"title":"bench"}),
                    vec![],
                    turns.into_iter().skip(skip),
                    skip == 0,
                    compress,
                )?;
                let encode = start.elapsed();
                let start = Instant::now();
                let out = transport::sync(&mut a, &ta, &mut pa).await?;
                let incoming = transport::sync(&mut b, &tb, &mut pb).await?;
                let elapsed = start.elapsed();
                let bytes = a
                    .store
                    .records
                    .values()
                    .map(|r| r.bytes().unwrap().len())
                    .sum::<usize>();
                let got = chat::collect(&b.item(Kind::Chat, "id"));
                assert!(!got.has_gaps());
                assert_eq!(
                    chat::view_transcript(&got, &a.id.device.id, None, &BTreeSet::new())
                        .main
                        .len(),
                    msgs.len()
                );
                println!(
                    "compressed={compress} new={count} bytes={} sent={} received={} encode={encode:?} sync={elapsed:?}",
                    bytes - prior,
                    out.sent,
                    incoming.received
                );
                prior = bytes;
            }
        }
        server.abort();
        Ok(())
    }

    #[tokio::test]
    async fn folder_room_syncs_only_one_thread_across_three_devices() -> Result<()> {
        let root = tempfile::tempdir()?;
        let dir = root.path();
        let destination = dir.join("relay").display().to_string();
        let mut a = example();
        let update = exchange(
            a.clone(),
            Command::Create {
                chat: 1,
                project: false,
                destination: destination.clone(),
                admin: String::new(),
            },
            dir.to_owned(),
        )
        .await?;
        let invite = update.link.invite.clone();
        accept(&mut a, update)?;
        let mut b = State::default();
        let mut c = State::default();
        for peer in [&mut b, &mut c] {
            let update = exchange(
                peer.clone(),
                Command::Join {
                    destination: destination.clone(),
                    invite: invite.clone(),
                },
                dir.to_owned(),
            )
            .await?;
            accept(peer, update)?;
            assert_eq!(peer.chats.len(), 1);
            let h = &peer.chats.values().next().unwrap().history;
            assert_eq!(h.len(), 1);
            assert_eq!(h[0].content, "hello");
        }
        b.chats
            .values_mut()
            .next()
            .unwrap()
            .history
            .push(Message::new("assistant", "answer"));
        refresh(&mut b, dir).await?;
        refresh(&mut a, dir).await?;
        refresh(&mut c, dir).await?;
        assert_eq!(a.history.last().unwrap().content, "answer");
        assert_eq!(
            c.chats
                .values()
                .next()
                .unwrap()
                .history
                .last()
                .unwrap()
                .content,
            "answer"
        );
        let link = &a.item_shares.links[0];
        let mut other = Space::create("unrelated", None)?;
        b.space = Some(crate::sync::adapter::SyncState::new(other.id.clone()));
        let id = *b.chats.keys().next().unwrap();
        assert!(!crate::sync::thread_live::permitted(&b, "elsewhere", id));
        adapter::export(&mut b, &mut other)?;
        assert!(other.items(Kind::Chat).is_empty());
        let room = Space::open(
            link.identity.clone(),
            Some(dir.join(&link.identity.device.id)),
        )?;
        assert_eq!(room.items(Kind::Chat).len(), 1);
        for kind in [
            Kind::Secret,
            Kind::Schedule,
            Kind::Settings,
            Kind::Provider,
            Kind::Memory,
            Kind::Skill,
        ] {
            assert!(room.items(kind).is_empty());
        }
        assert!(b.delete_chat(id, true).is_err());
        b.delete_chat(id, false)?;
        refresh(&mut b, dir).await?;
        assert!(b.chats.is_empty());
        assert_eq!(c.chats.len(), 1);
        a.delete_chat(1, true)?;
        refresh(&mut a, dir).await?;
        refresh(&mut c, dir).await?;
        assert!(c.chats.is_empty());
        // Removing the active chat can move its sibling out of the inactive
        // map and into the main display. Verify the content in either slot.
        assert_eq!(a.thread_data(2).unwrap().1[0].content, "private sibling");
        Ok(())
    }

    #[tokio::test]
    async fn projects_only_include_selected_chats_and_keep_files_local() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let path = tmp.path().join("source");
        std::fs::create_dir_all(&path)?;
        let project = crate::projects::create(&path, "Selected")?;
        let mut a = example();
        a.thread.project = Some(project.path.clone());
        let mut c = Conversation::default();
        c.thread.project = Some(project.path.clone());
        c.history.push(Message::new("user", "same project"));
        a.chats.insert(3, c);
        a.serial = 3;
        std::fs::write(path.join("private.txt"), "never copied")?;
        let destination = tmp.path().join("share").display().to_string();
        let update = exchange(
            a,
            Command::Create {
                chat: 1,
                project: true,
                destination: destination.clone(),
                admin: String::new(),
            },
            tmp.path().to_owned(),
        )
        .await?;
        let mut b = State::default();
        b.preferences.projects_dir = tmp.path().join("receiver").display().to_string();
        let data = exchange(
            b.clone(),
            Command::Join {
                destination,
                invite: update.link.invite,
            },
            tmp.path().to_owned(),
        )
        .await?;
        accept(&mut b, data)?;
        assert_eq!(b.chats.len(), 2);
        assert!(
            !b.item_shares.links[0]
                .project
                .as_ref()
                .unwrap()
                .join("private.txt")
                .exists()
        );
        Ok(())
    }
}
