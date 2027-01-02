//! Personal-space Bobbin mirrors. Only the home device owns a runnable profile.
//! Chat bodies travel through normal conversation sync. One outstanding message
//! per host, with a signed, monotonic receipt, keeps retries idempotent.
use super::{
    adapter::{SyncState, Want},
    core::Kind,
    project_sync::Policies,
    space::Space,
};
use crate::{
    automation::now,
    bobbins::{Form, Picture, Status},
    state::State,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};

const PREFIX: &str = "bobbin-v1/";
const TTL: i64 = 86400;

#[derive(Default, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Mailbox {
    enabled: BTreeMap<String, String>,
    pub mirrors: BTreeMap<String, Mirror>,
    sent: BTreeMap<String, Letter>,
    received: BTreeMap<String, Receipt>,
    acknowledged: BTreeMap<String, Receipt>,
    #[serde(skip)]
    inbox: BTreeMap<String, Letter>,
    // Only for the transport pass following a changed publication. Never saved
    // or replicated. A targeted request or receipt takes priority over fan-out.
    #[serde(skip)]
    pub(super) direct: BTreeMap<String, bool>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Mirror {
    pub host: String,
    pub device: String,
    pub card: Card,
    pub pages: Vec<(String, String)>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Card {
    id: String,
    grant: String,
    revision: u64,
    project: Option<String>,
    pub name: String,
    pub picture: Picture,
    pub form: Form,
    pub color: usize,
    pub paused: bool,
    pub tasks: Vec<Task>,
}

#[derive(Clone, Serialize, Deserialize, PartialEq)]
pub(crate) struct Task {
    pub run: String,
    pub chat: String,
    pub title: String,
    pub status: Status,
    pub interview: bool,
    pub assignment: bool,
    #[serde(default)]
    pub home_only: bool,
    pub question: Option<(u64, String, Vec<String>)>,
}

impl Mirror {
    pub fn needs_answer(&self) -> bool {
        self.card.tasks.iter().any(|t| t.question.is_some())
    }
}

#[derive(Clone, Serialize, Deserialize)]
struct Letter {
    seq: u64,
    sent: i64,
    id: String,
    grant: String,
    revision: u64,
    project: Option<String>,
    action: Action,
}
#[derive(Clone, Serialize, Deserialize)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub(crate) enum Action {
    Message {
        text: String,
    },
    Answer {
        run: String,
        question: u64,
        value: Value,
        finish: bool,
    },
}
#[derive(Clone, Serialize, Deserialize, PartialEq)]
struct Receipt {
    seq: u64,
    message: String,
}

impl Mailbox {
    pub fn enabled(&self, id: &str) -> bool {
        self.enabled.contains_key(id)
    }
    pub fn status(&self, mirror: &Mirror) -> (bool, Option<&str>) {
        let Some(letter) = self.sent.get(&mirror.host) else {
            return (false, None);
        };
        if let Some(ack) = self
            .acknowledged
            .get(&mirror.host)
            .filter(|a| a.seq >= letter.seq)
        {
            return (
                false,
                (letter.id == mirror.card.id).then_some(ack.message.as_str()),
            );
        }
        if letter.sent < now() - TTL {
            return (
                false,
                Some("Message expired. Check the host before resending."),
            );
        }
        (true, Some("Queued for the home device · Waiting for sync"))
    }
}

pub(crate) fn changed(state: &mut State, chat: u64) {
    if state.bobbins.runs.get(&chat).is_some_and(|r|
        state.space.as_ref().is_some_and(|s| s.bobbin.enabled(&r.bobbin))) {
        super::live::want(state, Want::Activity);
    }
}

pub(super) fn direct_allowed(s: &SyncState, peer: &str) -> bool {
    !s.paused && s.switches.background && s.switches.peers && s.switches.conversations
        && !s.source_paused(peer)
        && !s.device_rules.get(peer).is_some_and(|r| r.blocked.contains("conversations"))
}

pub(crate) fn share(state: &mut State, id: &str, enabled: bool) -> Result<String> {
    let p = state
        .bobbins
        .profiles
        .get(id)
        .context("Choose a local Bobbin")?;
    let s = state.space.as_mut().context("Pair your devices first")?;
    if enabled {
        ensure!(
            !p.archived
                && s.switches.conversations
                && s.project_conversations(p.draft.project.as_deref()),
            "Enable conversation sync for this device and project first."
        );
        s.bobbin.enabled.insert(id.into(), crate::bobbins::id()?);
    } else {
        s.bobbin.enabled.remove(id);
    }
    super::live::want(state, Want::Activity);
    Ok("Bobbin sync preference saved".into())
}

pub(crate) fn send(state: &mut State, key: &str, action: Action) -> Result<String> {
    let s = state.space.as_mut().context("Join a sync group first")?;
    let m = s
        .bobbin
        .mirrors
        .get(key)
        .context("This Bobbin is no longer shared.")?;
    ensure!(
        s.switches.conversations && !s.paused && !s.source_paused(&m.host) && !m.card.paused,
        "Sync or the Bobbin is paused."
    );
    ensure!(
        !s.bobbin.status(m).0,
        "Waiting for the previous message to reach this host."
    );
    match &action {
        Action::Message { text } => ensure!(
            !text.trim().is_empty() && text.len() <= 6000,
            "Use 1 to 6,000 bytes."
        ),
        Action::Answer {
            run,
            question,
            value,
            ..
        } => {
            ensure!(
                value.to_string().len() <= 8192
                    && m.card
                        .tasks
                        .iter()
                        .any(|t| t.run == *run
                            && t.question.as_ref().is_some_and(|q| q.0 == *question)),
                "That question is no longer open."
            )
        }
    }
    let seq = s
        .bobbin
        .sent
        .get(&m.host)
        .map_or(0, |l| l.seq)
        .max(s.bobbin.acknowledged.get(&m.host).map_or(0, |r| r.seq))
        .checked_add(1)
        .context("Message counter exhausted")?;
    s.bobbin.sent.insert(
        m.host.clone(),
        Letter {
            seq,
            sent: now(),
            id: m.card.id.clone(),
            grant: m.card.grant.clone(),
            revision: m.card.revision,
            project: m.card.project.clone(),
            action,
        },
    );
    super::live::want(state, Want::Activity);
    Ok("Queued for the Bobbin’s home device".into())
}

fn project(sync: &SyncState, p: &crate::bobbins::Profile) -> Option<Option<String>> {
    if p.archived
        || !sync.switches.conversations
        || !sync.project_conversations(p.draft.project.as_deref())
    {
        return None;
    }
    match &p.draft.project {
        None => Some(None),
        Some(path) => sync
            .projects
            .get(path)
            .filter(|ps| !ps.id.is_empty())
            .map(|ps| Some(ps.id.clone())),
    }
}

pub(super) fn publish(
    state: &State,
    s: &mut SyncState,
    space: &mut Space,
    policies: &Policies,
) -> Result<usize> {
    let prefix = format!("{PREFIX}{}/", s.identity.device.id);
    let mut active = BTreeSet::new();
    let mut n = 0;
    for (id, grant) in &s.bobbin.enabled {
        let Some(p) = state.bobbins.profiles.get(id) else {
            continue;
        };
        let Some(project) = project(s, p) else {
            continue;
        };
        if project.as_ref().is_some_and(|id| policies.blocked(id))
            || p.draft
                .project
                .as_ref()
                .is_some_and(|path| state.item_shares.projects.contains(path))
        {
            continue;
        }
        let mut tasks = Vec::new();
        for (&chat, r) in state
            .bobbins
            .runs
            .iter()
            .rev()
            .filter(|(_, r)| r.bobbin == *id && r.generation == p.desk.generation)
        {
            if tasks.len() >= 80 && r.awaiting_answer.is_none() {
                continue;
            }
            let withheld = crate::bobbins::withhold_chat(state, chat);
            if !withheld && !s.chats.contains_key(&chat) { continue; }
            let Some((t, _)) = state.thread_data(chat) else {
                continue;
            };
            if t.project != p.draft.project
                || t.archived
                || state.item_shares.received.contains(&chat)
            {
                continue;
            }
            let question = t
                .questions
                .first()
                .filter(|_| !r.home_only && r.awaiting_answer.is_some())
                .map(|q| (q.id, q.prompt.clone(), q.choices.clone()));
            tasks.push(Task {
                run: r.id.clone(),
                chat: super::thread_live::gid(s, chat),
                title: if r.home_only { format!("Notebook review · #{chat}") }
                    else if withheld { format!("Working · #{chat}") } else { r.title.clone() },
                status: r.status,
                home_only: r.home_only,
                interview: r.interview,
                assignment: r.assignment.is_some() || r.handed_from.is_some(),
                question,
            });
        }
        // Owner preferences, lent note snapshots, suggestions and all tool settings remain local.
        let pages: Vec<_> = p
            .desk
            .book
            .pages
            .values()
            .filter(|e| e.source.is_none() && !p.desk.book.disabled)
            .map(|e| (&e.title, &e.text))
            .collect();
        // Keep the notebook off the hot path when a task changes status.
        if !pages.is_empty() {
            let key = format!("{prefix}book/{id}");
            n += usize::from(
                space
                    .put(
                        Kind::Settings,
                        &key,
                        json!({
                            "grant":grant, "project":project, "pages":pages
                        }),
                    )?
                    .is_some(),
            );
            active.insert(key);
        }
        let card = Card {
            id: id.clone(),
            grant: grant.clone(),
            revision: p.revision,
            project: project.clone(),
            name: p.draft.name.clone(),
            picture: p.draft.picture,
            form: p.draft.form,
            color: p.draft.color,
            paused: p.paused,
            tasks,
        };
        let key = format!("{prefix}card/{id}");
        n += usize::from(
            space
                .put(Kind::Settings, &key, json!({"card":card,"project":project}))?
                .is_some(),
        );
        active.insert(key);
    }
    let mut broadcast = n > 0;
    let mut targets = BTreeSet::new();
    for (peer, l) in &s.bobbin.sent {
        if !s.switches.conversations
            || l.sent < now() - TTL
            || s.bobbin
                .acknowledged
                .get(peer)
                .is_some_and(|r| r.seq >= l.seq)
            || s.source_paused(peer)
            || !space.is_member(peer)
            || l.project.as_ref().is_some_and(|pid| {
                policies.blocked(pid)
                    || s.projects.values().any(|ps| {
                        ps.id == *pid && (ps.paused || ps.hidden || ps.conversations == Some(false))
                    })
            })
        {
            continue;
        }
        let key = format!("{prefix}mail/{peer}");
        let before = n;
        n += usize::from(
            space
                .put(
                    Kind::Settings,
                    &key,
                    json!({"letter":l,"project":l.project}),
                )?
                .is_some(),
        );
        if n > before { targets.insert(peer.clone()); }
        active.insert(key);
    }
    for (peer, ack) in &s.bobbin.received {
        let key = format!("{prefix}ack/{peer}");
        let before = n;
        n += usize::from(
            space
                .put(Kind::Settings, &key, json!({"ack":ack}))?
                .is_some(),
        );
        if n > before { targets.insert(peer.clone()); }
        active.insert(key);
    }
    // Withdraw archived, unshared or removed profiles and delivered messages.
    let stale = space
        .store
        .grouped(Kind::Settings)
        .filter_map(|rows| {
            let (_, _, b) = rows
                .into_iter()
                .filter(|r| r.1.device == s.identity.device.id)
                .max_by_key(|r| &r.1.clock)?;
            (!b.deleted && b.id.starts_with(&prefix) && !active.contains(&b.id))
                .then(|| b.id.clone())
        })
        .collect::<Vec<_>>();
    for key in stale {
        broadcast |= !key.starts_with(&format!("{prefix}mail/"));
        n += usize::from(space.delete(Kind::Settings, &key)?.is_some());
    }
    // Export takes place after fetch. Wake the next pass only for real deltas,
    // never for an idle mirror, a timer or a hosted endpoint.
    if broadcast || !targets.is_empty() {
        for link in &s.links {
            let super::adapter::Place::Peer { device: Some(peer), .. } = &link.place else { continue };
            let priority = targets.contains(peer);
            if (broadcast || priority) && direct_allowed(s, peer) && space.is_member(peer) {
                *s.bobbin.direct.entry(peer.clone()).or_default() |= priority;
            }
        }
    }
    Ok(n)
}

pub(super) fn receive(s: &mut SyncState, space: &Space, policies: &Policies) -> usize {
    let me = &s.identity.device.id;
    let members = space
        .members()
        .into_iter()
        .filter(|m| m.removed.is_none())
        .map(|m| (m.id, m.name))
        .collect::<BTreeMap<_, _>>();
    let mut mirrors = BTreeMap::new();
    let mut books = BTreeMap::new();
    let mut changed = false;
    s.bobbin.inbox.clear();
    // Select the most recent complete snapshot signed by its *own* device.
    // Never merge independently authored settings into an executable request.
    for rows in space.store.grouped(Kind::Settings) {
        let Some((_, _, body)) = rows.first() else {
            continue;
        };
        let Some((author, tail)) = body.id.strip_prefix(PREFIX).and_then(|x| x.split_once('/'))
        else {
            continue;
        };
        let Some((kind, target)) = tail.split_once('/') else {
            continue;
        };
        let Some(name) = members.get(author) else {
            continue;
        };
        if s.source_paused(author)
            || s.device_rules
                .get(author)
                .is_some_and(|r| r.blocked.contains("conversations"))
        {
            continue;
        }
        let Some((_, _, body)) = rows
            .iter()
            .filter(|r| r.1.device == author)
            .max_by_key(|r| &r.1.clock)
        else {
            continue;
        };
        if body.deleted {
            continue;
        }
        let v = &body.value;
        if kind == "ack" {
            if (target == me || author == me)
                && let Ok(ack) = serde_json::from_value::<Receipt>(v["ack"].clone())
            {
                let (map, key) = if author == me {
                    (&mut s.bobbin.received, target)
                } else {
                    (&mut s.bobbin.acknowledged, author)
                };
                if map.get(key).is_none_or(|old| old.seq < ack.seq) {
                    map.insert(key.to_owned(), ack);
                    changed = true;
                }
            }
            continue;
        }
        if !s.switches.conversations || author == me {
            continue;
        }
        if v["project"].as_str().is_some_and(|pid| {
            policies.blocked(pid)
                || s.device_rules
                    .get(author)
                    .is_some_and(|r| r.blocked_projects.contains(pid))
                || s.projects.values().any(|ps| {
                    ps.id == pid && (ps.hidden || ps.paused || ps.conversations == Some(false))
                })
        }) {
            continue;
        }
        if kind == "book" {
            books.insert(format!("{author}/{target}"), v);
        } else if kind == "card"
            && let Ok(card) = serde_json::from_value::<Card>(v["card"].clone())
            && card.id == target
            && card.project.as_deref() == v["project"].as_str()
            && card.tasks.len() <= 256
            && card.tasks.iter().all(|t| {
                t.chat.split_once('-').is_some_and(|(prefix, id)| {
                    author.get(..12) == Some(prefix) && id.parse::<u64>().is_ok()
                })
            })
        {
            mirrors.insert(
                format!("{author}/{target}"),
                Mirror {
                    host: author.into(),
                    device: name.clone(),
                    pages: Vec::new(),
                    card,
                },
            );
        } else if kind == "mail"
            && target == me
            && let Ok(l) = serde_json::from_value::<Letter>(v["letter"].clone())
            && l.project.as_deref() == v["project"].as_str()
        {
            s.bobbin.inbox.insert(author.into(), l);
        }
    }
    for (key, m) in &mut mirrors {
        if let Some(v) = books.get(key)
            && v["grant"].as_str() == Some(&m.card.grant)
            && v["project"].as_str() == m.card.project.as_deref()
            && v["pages"].as_array().is_some_and(|a| a.len() <= 32)
            && let Ok(pages) = serde_json::from_value::<Vec<(String, String)>>(v["pages"].clone())
            && pages
                .iter()
                .all(|(title, text)| title.len() <= 140 && text.len() <= 8192)
        {
            m.pages = pages;
        }
    }
    s.bobbin
        .inbox
        .retain(|peer, l| s.bobbin.received.get(peer).is_none_or(|r| r.seq < l.seq));
    if s.bobbin.mirrors != mirrors {
        s.bobbin.mirrors = mirrors;
        changed = true;
    }
    usize::from(changed)
}

fn dispatch(e: &mut crate::engine::Engine, peer: &str, l: Letter) -> Result<()> {
    let s = e.state.space.as_ref().context("Disconnected")?;
    ensure!(
        !s.paused && !s.source_paused(peer) && super::thread_live::allows_start(&e.state, peer),
        "Enable ‘Allow this device to run conversations here’ on the home device."
    );
    ensure!(
        l.sent >= now() - TTL && l.sent <= now() + 300,
        "Message expired or clock out of sync."
    );
    let p = e
        .state
        .bobbins
        .profiles
        .get(&l.id)
        .context("Bobbin unavailable")?;
    ensure!(
        s.bobbin.enabled.get(&l.id) == Some(&l.grant)
            && p.revision == l.revision
            && !p.paused
            && project(s, p) == Some(l.project.clone()),
        "Bobbin settings changed. Refresh before sending."
    );
    ensure!(
        !s.device_rules
            .get(peer)
            .is_some_and(|r| r.blocked.contains("conversations")
                || l.project
                    .as_ref()
                    .is_some_and(|pid| r.blocked_projects.contains(pid))),
        "Conversation sharing is blocked."
    );
    match l.action {
        Action::Message { text } => {
            crate::bobbins::queue(&mut e.state, &e.models, &l.id, None, Some(&text), now(), 0)?;
        }
        Action::Answer {
            run,
            question,
            value,
            finish,
        } => {
            let (&chat, r) = e
                .state
                .bobbins
                .runs
                .iter()
                .find(|(_, r)| {
                    r.bobbin == l.id
                        && r.id == run
                        && r.generation == p.desk.generation
                        && r.status.active()
                })
                .context("Task closed")?;
            ensure!(!finish || r.interview, "Invalid answer");
            e.answer_in(chat, question, value, None)?;
            if finish {
                e.state
                    .bobbins
                    .runs
                    .get_mut(&chat)
                    .unwrap()
                    .finish_interview = true;
            }
        }
    }
    Ok(())
}

pub(crate) fn owner(state: &State, chat: u64) -> Option<(&str, &Mirror)> {
    let sync = state.space.as_ref()?;
    let gid = sync.chats.get(&chat)?;
    sync.bobbin
        .mirrors
        .iter()
        .find(|(_, m)| m.card.tasks.iter().any(|t| t.chat == *gid))
        .map(|(key, m)| (key.as_str(), m))
}

pub(crate) fn deliver(e: &mut crate::engine::Engine) {
    let Some(s) = e
        .state
        .space
        .as_mut()
        .filter(|s| !s.paused && !s.bobbin.inbox.is_empty())
    else {
        return;
    };
    let inbox = std::mem::take(&mut s.bobbin.inbox);
    for (peer, l) in inbox {
        let seq = l.seq;
        let message = match dispatch(e, &peer, l) {
            Ok(()) => "Received by the home device".into(),
            Err(err) => format!("Unable to deliver · {err}"),
        };
        e.state
            .space
            .as_mut()
            .unwrap()
            .bobbin
            .received
            .insert(peer, Receipt { seq, message });
    }
    super::live::want(&mut e.state, Want::Activity);
}
