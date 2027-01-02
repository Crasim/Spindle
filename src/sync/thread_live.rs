//! Transient thread updates. These frames never become conversation revisions.
use super::{
    adapter::{Place, SyncState},
    core::{self, Body, Envelope, Hlc, Kind},
    peer,
};
use crate::state::State;
use anyhow::{Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Mutex, OnceLock},
    time::Duration,
};

const LEASE_MS: u64 = 20_000;
const INPUT_MS: u64 = 60_000;
// A ready device checks once per minute. Only addressed controls may outlive
// a presence lease. A retry cannot extend the original input's lifetime.
const POINT_FRAME_MS: u64 = 90_000;
const POINT_INPUT_MS: u64 = 120_000;
#[test]
fn only_addressed_controls_survive_the_minute_between_checkins() {
    let sent=123_000;
    assert!(!fresh_frame(sent+60_000,sent,false));
    assert!(fresh_frame(sent+65_000,sent,true));
    assert!(!fresh_frame(sent+90_001,sent,true));
    assert!(!fresh_frame(sent,sent+20_001,true));
}
fn has_point(s: &SyncState) -> bool {
    s.links.iter().any(|l| matches!(&l.place, Place::Hosted {url} if url.ends_with("/index.php"))
        && l.progress.schedule.mode != super::checkins::Mode::Store)
}
fn fresh_frame(now: u64, wall: u64, point: bool) -> bool {
    wall.saturating_sub(now) <= LEASE_MS
        && now.saturating_sub(wall) <= if point { POINT_FRAME_MS } else { LEASE_MS }
}
pub(crate) mod delivery;
const MAX_FRAME: usize = 512 * 1024;
pub const INTERVAL: Duration = Duration::from_secs(2);
/// Focus and resume events coalesce. An idle device never polls from this signal.
pub(crate) static RESUME: tokio::sync::Notify=tokio::sync::Notify::const_new();

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Work {
    pub chat: String,
    pub run: String,
    pub anchor: String,
    pub model: String,
    pub status: String,
    pub prompt: String,
    pub preview: String,
    #[serde(default)]
    pub steered: Vec<String>,
    #[serde(default)]
    pub queued: Vec<String>,
    pub questions: Vec<crate::state::ChatQuestion>,
    pub permission: Option<(u64, String)>,
    pub can_decide: bool,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub enum Action {
    Steer(String),
    Queue(String),
    Answer(u64, serde_json::Value),
    Decide(u64, bool),
    Stop,
    Attach {
        prompt: String,
        files: Vec<(String, String)>,
        images: Vec<String>,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Input {
    pub chat: String,
    pub run: String,
    pub action: Action,
    pub id: String,
}
#[derive(Clone, Default, Serialize, Deserialize)]
struct Packet {
    #[serde(default,skip_serializing_if="Option::is_none")]
    point_until: Option<u64>,
    #[serde(default,skip_serializing_if="Vec::is_empty")]
    queries: Vec<String>,
    work: Vec<Work>,
    inputs: Vec<Input>,
    receipts: BTreeMap<String, (bool, String)>,
    #[serde(default)]
    piece: Option<Piece>,
    #[serde(default)]
    offsets: BTreeMap<String, usize>,
}

const CHUNK: usize = 96 * 1024;
const MAX_TRANSFER: usize = 40 * 1024 * 1024;
#[derive(Clone, Serialize, Deserialize)]
struct Piece {
    id: String,
    chat: String,
    run: String,
    offset: usize,
    size: usize,
    data: String,
}
struct Transfer {
    bytes: Vec<u8>,
    offset: usize,
}
struct Partial {
    bytes: Vec<u8>,
    size: usize,
    seen: u64,
}

#[derive(Clone)]
pub struct Watching {
    pub host: String,
    pub name: String,
    pub work: Work,
    pub same_branch: bool,
    pub reconnecting: bool,
    pub ambiguous: bool,
}
#[derive(Default)]
pub struct Channel {
    queries:BTreeMap<String,(String,u64)>,
    space: String,
    clock: Hlc,
    seen: BTreeMap<String, Hlc>,
    peers: BTreeMap<String, (u64, Vec<Work>)>,
    dismissed: BTreeSet<(String, String)>,
    pending: BTreeMap<String, (String, u64, Input)>,
    outgoing: BTreeMap<String, Transfer>,
    incoming: BTreeMap<(String, String), Partial>,
    receipts: BTreeMap<(String, String), (u64, (bool, String))>,
    tasks: BTreeMap<String, tokio::task::JoinHandle<()>>,
    point_last:BTreeMap<String,u64>,
    last_busy: Option<u64>,
    last_sent: u64,
    device: String,
    clients: BTreeMap<String, peer::Client>,
}
type Incoming = VecDeque<(String, Envelope, bool)>;
static INBOX: Mutex<Incoming> = Mutex::new(VecDeque::new());
// A phone can reach a workstation even when it cannot accept inbound connections.
// Its authenticated poll can carry input and retrieve the owner's latest frame at once.
static OUTBOX: Mutex<BTreeMap<(String, String), Envelope>> = Mutex::new(BTreeMap::new());
#[cfg(test)]
pub(crate) fn transfer_test_frame(from:&super::space::Identity, to:&super::space::Identity) {
    let e=for_peer(&from.keys.space,&from.device.id,&to.device.id).expect("live frame");
    receive(&from.device.id,e);
}
pub(super) fn for_peer(space: &str, device: &str, recipient: &str) -> Option<Envelope> {
    let frames = OUTBOX.lock().unwrap();
    frames
        .get(&(device.to_owned(), recipient.to_owned()))
        .filter(|e| e.space == space && e.clock.wall.abs_diff(Hlc::now_ms()) <= LEASE_MS)
        .cloned()
}
type Relay = (String, String, Envelope);
pub(super) fn relays() -> &'static tokio::sync::broadcast::Sender<Relay> {
    static TX: OnceLock<tokio::sync::broadcast::Sender<Relay>> = OnceLock::new();
    TX.get_or_init(|| tokio::sync::broadcast::channel(64).0)
}

pub(super) fn receive(sender: &str, envelope: Envelope) {
    enqueue(sender, envelope, false);
}
pub(super) fn receive_point(envelope: Envelope) {
    enqueue(&envelope.device.clone(), envelope, true);
}
fn enqueue(sender: &str, envelope: Envelope, point: bool) {
    if envelope.device != sender
        || envelope.kind != Kind::Chat
        || envelope.has_compressed_body()
        || envelope.body.len() > MAX_FRAME
    {
        return;
    }
    let mut inbox = INBOX.lock().unwrap();
    if inbox.len() >= 128 {
        inbox.pop_front();
    }
    inbox.push_back((sender.into(), envelope, point));
}

pub fn gid(sync: &SyncState, chat: u64) -> String {
    sync.chats
        .get(&chat)
        .cloned()
        .unwrap_or_else(|| format!("{}-{chat}", &sync.identity.device.id[..12]))
}

fn local(state: &State, gid: &str) -> Option<u64> {
    let sync = state.space.as_ref()?;
    sync.chats
        .iter()
        .find_map(|(id, g)| (g == gid).then_some(*id))
        .or_else(|| {
            let (origin, id) = gid.split_once('-')?;
            let id = id.parse().ok()?;
            (origin == &sync.identity.device.id[..12] && !sync.chats.contains_key(&id)
                && state.thread_data(id).is_some()).then_some(id)
        })
}

// Bind the first prompt to exactly the project and history the sender was viewing.
// Later input uses the host's short-lived run identifier instead.
#[derive(Serialize, Deserialize, PartialEq)]
pub(crate) struct Start {
    project: Option<String>,
    pub turns: usize,
    tip: String,
    pub model: String,
}

impl Start {
    pub fn matches_history(&self, other: &Self) -> bool {
        self.project == other.project && self.turns == other.turns && self.tip == other.tip
    }

    pub fn decode(run: &str) -> Result<Self> {
        Ok(serde_json::from_str(run.strip_prefix("start/").ok_or_else(|| anyhow::anyhow!("Invalid chat handoff"))?)?)
    }
}

pub(crate) fn start_context(state: &State, chat: u64) -> Result<Start> {
    use anyhow::Context;
    let sync = state.space.as_ref().context("Pair a device first")?;
    let (thread, history) = state.thread_data(chat).context("Conversation no longer exists")?;
    let project = match &thread.project {
        Some(path) => {
            let p = sync.projects.get(path).filter(|p| !p.id.is_empty()).context("Sync this project before starting its conversation on another device")?;
            Some(super::project_sync::resolved(&sync.project_aliases, &p.id).to_owned())
        }
        None => None,
    };
    Ok(Start { project, turns: history.len(), tip: super::adapter::line_tip(history), model: state.thread_model(chat).to_owned() })
}

pub(crate) fn start_key(state: &State, chat: u64) -> Result<String> {
    Ok(format!("start/{}", serde_json::to_string(&start_context(state, chat)?)?))
}

pub(crate) fn start_chat(state: &State, gid: &str) -> Option<u64> { local(state, gid) }

pub(crate) fn allows_start(state: &State, peer: &str) -> bool {
    state.space.as_ref().and_then(|s| s.device_rules.get(peer)).is_some_and(|r| r.host_conversations)
}

pub(crate) fn permitted(state: &State, peer: &str, chat: u64) -> bool {
    if crate::bobbins::withhold_chat(state, chat) { return false; }
    let Some(sync) = &state.space else {
        return false;
    };
    let Some((thread, _)) = state.thread_data(chat) else {
        return false;
    };
    let project = thread.project.as_deref();
    !state.item_shares.received.contains(&chat)
        && !project.is_some_and(|path| state.item_shares.projects.contains(path))
        && !sync.paused
        && sync.switches.background
        && sync.project_conversations(project)
        && !sync.device_rules.get(peer).is_some_and(|rule| {
            rule.paused
                || rule.blocked.contains("conversations")
                || project.and_then(|p| sync.projects.get(p)).is_some_and(|p| {
                    rule.blocked_projects
                        .contains(super::project_sync::resolved(&sync.project_aliases, &p.id))
                })
        })
}

impl Channel {
    pub(crate) fn wake(&mut self) {
        self.last_sent=0;
        self.queries.clear();
    }
    pub fn enter(&mut self, space: &str) {
        if self.space != space {
            self.reset();
            self.space = space.to_owned();
        }
    }
    pub fn reset(&mut self) {
        for (_, job) in std::mem::take(&mut self.tasks) {
            job.abort();
        }
        OUTBOX
            .lock()
            .unwrap()
            .retain(|(owner, _), _| owner != &self.device);
        *self = Default::default();
    }
    pub fn submit(&mut self, watching: &Watching, action: Action) -> Result<String> {
        ensure!(
            !watching.reconnecting,
            "Waiting for the running device to reconnect. Your draft was kept."
        );
        ensure!(
            !watching.ambiguous,
            "More than one device is running this version. Open a running device to direct this change."
        );
        if matches!(action, Action::Decide(..)) {
            ensure!(
                watching.work.can_decide,
                "Review this permission request on the running device"
            );
        }
        self.submit_to(&watching.host, &watching.work.chat, &watching.work.run, action)
    }
    pub(crate) fn submit_to(&mut self, host: &str, chat: &str, run: &str, action: Action) -> Result<String> {
        if let Action::Steer(text) | Action::Queue(text) = &action {
            ensure!(
                !text.trim().is_empty() && text.len() <= 9000,
                "Enter a message of up to 9000 bytes"
            );
        }
        ensure!(
            self.pending.len() < 16,
            "Wait for the running device to receive your earlier messages"
        );
        let id = core::hex(&crate::vault::random::<16>()?);
        let mut action = action;
        if matches!(action, Action::Attach { .. }) {
            let bytes = serde_json::to_vec(&action)?;
            ensure!(
                bytes.len() <= MAX_TRANSFER,
                "This attachment exceeds the live transfer limit"
            );
            ensure!(
                self.outgoing.is_empty(),
                "Another attachment is being delivered"
            );
            self.outgoing
                .insert(id.clone(), Transfer { bytes, offset: 0 });
            // The action travels in pieces. The small header pins its destination throughout the transfer.
            action = Action::Queue(String::new());
        }
        self.pending.insert(
            id.clone(),
            (
                host.to_owned(),
                Hlc::now_ms(),
                Input {
                    chat: chat.to_owned(),
                    run: run.to_owned(),
                    action,
                    id: id.clone(),
                },
            ),
        );
        Ok(id)
    }
    pub fn watching(
        &self,
        state: &State,
        members: &[(String, String, bool, bool)],
    ) -> BTreeMap<u64, Watching> {
        let mut result: BTreeMap<u64, Watching> = BTreeMap::new();
        let now = Hlc::now_ms();
        for (host, name, me, removed) in members {
            if *me || *removed {
                continue;
            }
            let Some((at, work)) = self.peers.get(host) else {
                continue;
            };
            let reconnecting = now.saturating_sub(*at) > LEASE_MS;
            for w in work {
                let Some(chat) = local(state, &w.chat) else {
                    continue;
                };
                if state.placement.host(chat).is_some_and(|selected| selected != host) || !permitted(state, host, chat)
                    || (reconnecting && self.dismissed.contains(&(host.clone(), w.run.clone())))
                {
                    continue;
                }
                let view = Watching {
                    host: host.clone(),
                    name: name.clone(),
                    work: w.clone(),
                    same_branch: matches_line(state, chat, &w.anchor),
                    reconnecting,
                    ambiguous: false,
                };
                if let Some(existing) = result.get_mut(&chat) {
                    let rank = |v: &Watching| (!v.reconnecting, v.same_branch);
                    if rank(&view) > rank(existing) {
                        *existing = view;
                    } else if rank(&view) == rank(existing) {
                        existing.ambiguous = true;
                    }
                } else {
                    result.insert(chat, view);
                }
            }
        }
        result
    }
    pub fn dismiss(&mut self, w: &Watching) -> Result<()> {
        ensure!(w.reconnecting, "The running device is connected");
        self.dismissed.insert((w.host.clone(), w.work.run.clone()));
        Ok(())
    }
    pub fn drain(
        &mut self,
        state: &State,
        members: &[(String, String, bool, bool)],
        work: &[(u64, Work)],
    ) -> (Vec<(String, Input)>, Vec<(String, bool, String)>) {
        let mut inputs = vec![];
        let mut notices = vec![];
        let now = Hlc::now_ms();
        let Some(sync) = &state.space else {
            return (inputs, notices);
        };
        self.enter(&sync.identity.keys.space);
        let target = format!("live-thread/{}", sync.identity.device.id);
        let Ok(tag) = sync.identity.keys.tag(Kind::Chat, &target) else {
            return (inputs, notices);
        };
        let mut arrived = vec![];
        let relay=has_point(sync);
        INBOX.lock().unwrap().retain(|(sender, e, point)| {
            if !fresh_frame(now,e.clock.wall,*point) {
                return false;
            }
            if e.space == self.space && e.item == tag {
                arrived.push((sender.clone(), e.clone(), *point));
                false
            } else {
                true
            }
        });
        for (from, e, point) in arrived {
            if !members
                .iter()
                .any(|(id, _, me, removed)| *id == from && !me && !removed)
                || sync.source_paused(&from)
                || e.space != self.space
                || (point && !relay)
                || self.seen.get(&from).is_some_and(|old| old >= &e.clock)
            {
                continue;
            }
            let Ok(body) = core::open(&sync.identity.keys, &e) else {
                continue;
            };
            if body.id != format!("live-thread/{}", sync.identity.device.id) {
                continue;
            }
            let Ok(p) = serde_json::from_value::<Packet>(body.value) else {
                continue;
            };
            if point {
                // Older preview frames have no signed deadline. Keep their old limit.
                if now > p.point_until.unwrap_or(e.clock.wall.saturating_add(LEASE_MS))
                    || !p.work.is_empty() || p.piece.is_some() || !p.offsets.is_empty()
                    || p.inputs.iter().any(|i|matches!(i.action,Action::Attach{..})) { continue; }
            }
            self.seen.insert(from.clone(), e.clock);
            if !point { self.dismissed.retain(|(host, _)| host != &from); }
            let returning=self.peers.get(&from).is_none_or(|(at,_)| now.saturating_sub(*at)>LEASE_MS);
            if returning {
                for (_,at) in self.queries.values_mut().filter(|(peer,_)| peer==&from) {
                    *at=now;
                }
            }
            if !point { self.peers.insert(from.clone(), (now, p.work)); }
            for id in p.queries.into_iter().take(16) {
                if id.len()!=32 || !id.bytes().all(|b|b.is_ascii_hexdigit()){continue}
                let key=format!("{from}/{id}");
                let decision=sync.delivery.received.get(&key)
                    .filter(|r|local(state,&r.chat).is_some_and(|c|permitted(state,&from,c)));
                let (ok,message)=match decision {
                    Some(r) if r.job.is_some_and(|job| state.queue.iter().any(|t| t.id==job &&
                        (state.held || t.hold_reason.is_some() || t.retry_at.is_some())))=>
                        (true,"Request accepted. Work is paused on the original device."),
                    Some(r) if r.job.is_some()=>(true,"Request already accepted on the original device"),
                    Some(_)=>(false,"The original device declined the request. Your draft was kept."),
                    None=>(false,delivery::UNKNOWN),
                };
                self.acknowledge(from.clone(),id,ok,message.into());
            }
            for (id, offset) in p.offsets {
                if let Some((target, at, _)) = self.pending.get_mut(&id)
                    && target == &from
                    && let Some(t) = self.outgoing.get_mut(&id)
                    && offset != t.offset
                    && offset < t.bytes.len() && offset.is_multiple_of(CHUNK)
                    && (offset == t.offset.saturating_add(CHUNK) || t.offset==0 || offset==0)
                {
                    t.offset = offset;
                    *at = now;
                }
            }
            for (id, (ok, msg)) in p.receipts {
                if self.queries.get(&id).is_some_and(|(host,at)|host==&from && (*at!=0 || msg!=delivery::UNKNOWN)) {
                    if msg==delivery::UNKNOWN {
                        self.queries.insert(id.clone(),(from.clone(),0));
                    } else {
                        self.queries.remove(&id);
                    }
                    notices.push((id,ok,msg));
                    continue;
                }
                if self.pending.get(&id).is_some_and(|(to, _, _)| to == &from) {
                    self.pending.remove(&id);
                    notices.push((id, ok, msg));
                }
            }
            if let Some(piece) = p.piece {
                let id = piece.id.clone();
                let seen = self.receipts.contains_key(&(from.clone(), id.clone()))
                    || inputs
                        .iter()
                        .any(|(sender, input): &(String, Input)| sender == &from && input.id == id);
                let awaiting_chat = piece.run.starts_with("start/") && allows_start(state, &from) && local(state, &piece.chat).is_none();
                if !seen && !awaiting_chat {
                    match self.assemble(state, work, &from, piece, now) {
                        Ok(Some(input)) => inputs.push((from.clone(), input)),
                        Ok(None) => {}
                        Err(e) => {
                            self.incoming.remove(&(from.clone(), id.clone()));
                            self.acknowledge(from.clone(), id, false, e.to_string());
                        }
                    }
                }
            }
            for input in p.inputs {
                if !self
                    .receipts
                    .contains_key(&(from.clone(), input.id.clone()))
                    && !inputs
                        .iter()
                        .any(|(f, i): &(String, Input)| f == &from && i.id == input.id)
                {
                    inputs.push((from.clone(), input));
                }
            }
        }
        self.pending.retain(|id,(to,at,input)| {
            if !members.iter().any(|(member,_,_,removed)|member==to && !removed) || !local(state,&input.chat).is_some_and(|chat|permitted(state,to,chat)) {
                notices.push((id.clone(),false,"Sharing for this conversation changed. Your input was kept.".into()));
                return false;
            }
            let timeout=if relay && !self.outgoing.contains_key(id) {POINT_INPUT_MS} else {INPUT_MS};
            let fresh=now.saturating_sub(*at)<timeout;
            if !fresh { notices.push((id.clone(),false,delivery::TIMEOUT.into())); }
            fresh
        });
        self.receipts
            .retain(|_, (at, _)| now.saturating_sub(*at) < if relay {POINT_INPUT_MS+POINT_FRAME_MS} else {INPUT_MS+LEASE_MS});
        self.incoming
            .retain(|_, p| now.saturating_sub(p.seen) < INPUT_MS);
        self.outgoing.retain(|id, _| self.pending.contains_key(id));
        (inputs, notices)
    }
    fn assemble(
        &mut self,
        state: &State,
        work: &[(u64, Work)],
        from: &str,
        p: Piece,
        now: u64,
    ) -> Result<Option<Input>> {
        let starting = p.run.starts_with("start/");
        if starting {
            ensure!(allows_start(state, from), "On this host, open Settings › Sync, select the sending device and enable ‘Allow this device to run conversations here’");
        }
        ensure!(
            (starting && local(state, &p.chat).is_some_and(|chat| permitted(state, from, chat)))
            || work.iter().any(|(chat, w)| w.chat == p.chat
                && w.run == p.run
                && permitted(state, from, *chat)),
            "The running task or sharing permissions changed before the attachment arrived"
        );
        ensure!(
            p.id.len() == 32
                && p.size > 0
                && p.size <= MAX_TRANSFER
                && p.offset < p.size
                && p.data.len() <= CHUNK * 2,
            "Invalid attachment frame"
        );
        let key = (from.to_owned(), p.id.clone());
        ensure!(
            self.incoming.contains_key(&key) || self.incoming.len() < 2,
            "The running device is receiving other attachments"
        );
        let partial = self.incoming.entry(key.clone()).or_insert_with(|| Partial {
            bytes: vec![],
            size: p.size,
            seen: now,
        });
        ensure!(partial.size == p.size, "Attachment length changed");
        if p.offset != partial.bytes.len() {
            return Ok(None);
        }
        let bytes = core::unb64(&p.data)?;
        ensure!(
            bytes.len() == CHUNK.min(p.size - p.offset),
            "Incomplete attachment chunk"
        );
        partial.bytes.extend(bytes);
        partial.seen = now;
        if partial.bytes.len() < p.size {
            return Ok(None);
        }
        let completed = self.incoming.remove(&key).unwrap();
        let action = serde_json::from_slice(&completed.bytes)?;
        ensure!(
            matches!(action, Action::Attach { .. }),
            "Invalid attachment submission"
        );
        Ok(Some(Input {
            id: p.id,
            chat: p.chat,
            run: p.run,
            action,
        }))
    }
    pub fn transferring(&self) -> bool {
        !self.outgoing.is_empty() || !self.incoming.is_empty()
    }
    pub fn acknowledge(&mut self, from: String, id: String, ok: bool, message: String) {
        self.receipts
            .insert((from, id), (Hlc::now_ms(), (ok, message)));
    }
    pub fn accept_target(
        &self,
        state: &State,
        from: &str,
        input: &Input,
        work: &[(u64, Work)],
    ) -> Option<u64> {
        work.iter()
            .find(|(chat, w)| {
                permitted(state, from, *chat) && w.chat == input.chat && w.run == input.run
            })
            .map(|(chat, _)| *chat)
    }
    pub fn publish(
        &mut self,
        state: &State,
        members: &[(String, String, bool, bool)],
        work: &[(u64, Work)],
    ) -> Result<()> {
        let Some(sync) = &state.space else {
            return Ok(());
        };
        let query_ms=if has_point(sync) {POINT_INPUT_MS} else {INPUT_MS};
        let active = !work.is_empty()
            || !self.pending.is_empty()
            || self.queries.values().any(|(_,at)|Hlc::now_ms().saturating_sub(*at)<query_ms)
            || !self.receipts.is_empty()
            || !self.incoming.is_empty();
        let now = Hlc::now_ms();
        if active {
            self.last_busy = Some(now);
        }
        let send = self
            .last_busy
            .is_some_and(|last| now.saturating_sub(last) < LEASE_MS)
            || now.saturating_sub(self.last_sent) >= LEASE_MS;
        if send {
            self.last_sent = now;
        }
        self.tasks.retain(|_, job| !job.is_finished());
        let ids: Vec<_> = members
            .iter()
            .filter(|(id, _, me, rm)| !me && !rm && !sync.source_paused(id))
            .map(|m| m.0.clone())
            .collect();
        let identity = &sync.identity;
        self.device.clone_from(&identity.device.id);
        OUTBOX.lock().unwrap().retain(|(from, to), e| {
            from != &self.device
                || (ids.contains(to)
                    && e.space == self.space
                    && now.abs_diff(e.clock.wall) <= LEASE_MS)
        });
        self.clients.retain(|key,_|sync.links.iter().any(|l|matches!(&l.place, Place::Peer{device:Some(id),addr} if ids.contains(id) && key==&format!("{id}/{addr}"))));
        self.clock = Hlc::tick(&self.clock, &identity.device.id);
        for peer_id in &ids {
            let envelope = if send {
                let mut packet = Packet {
                    point_until: None,
                    queries:self.queries.iter().filter(|(id, (to,at))|to==peer_id &&
                        now.saturating_sub(*at)<query_ms && sync.delivery.outgoing.get(*id)
                            .is_some_and(|p|local(state,&p.input.chat).is_some_and(|chat|permitted(state,to,chat))))
                        .take(16).map(|(id,_)|id.clone()).collect(),
                    work: work
                        .iter()
                        .filter(|(chat, _)| permitted(state, peer_id, *chat))
                        .map(|(_, w)| {
                            let mut w = w.clone();
                            w.can_decide &= sync
                                .device_rules
                                .get(peer_id)
                                .is_some_and(|r| r.thread_approvals);
                            w
                        })
                        .collect(),
                    inputs: self
                        .pending
                        .values()
                        .filter(|(to, _, i)| to == peer_id && !self.outgoing.contains_key(&i.id))
                        .take(2)
                        .map(|(_, _, i)| i.clone())
                        .collect(),
                    piece: self.outgoing.iter().find_map(|(id, t)| {
                        let (to, _, i) = self.pending.get(id)?;
                        (to == peer_id && t.offset < t.bytes.len()).then(|| Piece {
                            id: id.clone(),
                            chat: i.chat.clone(),
                            run: i.run.clone(),
                            size: t.bytes.len(),
                            offset: t.offset,
                            data: core::b64(
                                &t.bytes[t.offset..t.bytes.len().min(t.offset + CHUNK)],
                            ),
                        })
                    }),
                    offsets: self
                        .incoming
                        .iter()
                        .filter(|((from, _), _)| from == peer_id)
                        .map(|((_, id), p)| (id.clone(), p.bytes.len()))
                        .collect(),
                    receipts: self
                        .receipts
                        .iter()
                        .filter(|((to, _), _)| to == peer_id)
                        .map(|((_, id), (_, v))| (id.clone(), v.clone()))
                        .collect(),
                };
                // Keep control messages moving even when many threads are streaming.
                let budget = MAX_FRAME * 3 / 4 - 2048;
                if serde_json::to_vec(&packet)?.len() > budget {
                    for w in &mut packet.work {
                        w.preview.clear();
                        w.prompt.clear();
                        w.queued.clear();
                        w.steered.clear();
                        if let Some((_, details)) = &mut w.permission {
                            *details = "Open this request on the running device.".into();
                            w.can_decide = false;
                        }
                    }
                }
                let body = Body {
                    id: format!("live-thread/{peer_id}"),
                    value: serde_json::to_value(packet)?,
                    ..Default::default()
                };
                let envelope = core::seal(
                    &identity.keys,
                    &identity.device,
                    Kind::Chat,
                    &body,
                    vec![],
                    self.clock.clone(),
                    false,
                )?;
                if envelope.body.len() > MAX_FRAME {
                    continue;
                }
                if sync.switches.peers {
                    OUTBOX.lock().unwrap().insert(
                        (identity.device.id.clone(), peer_id.clone()),
                        envelope.clone(),
                    );
                }
                if sync
                    .links
                    .iter()
                    .any(|l| matches!(l.place, Place::Hosted { .. }))
                {
                    let _ = relays().send((self.space.clone(), peer_id.clone(), envelope.clone()));
                }
                Some(envelope)
            } else {
                None
            };
            for (index, link) in sync.links.iter().enumerate() {
                let key = format!("{index}/{peer_id}");
                if self.tasks.contains_key(&key) {
                    continue;
                }
                let job = match &link.place {
                    Place::Hosted {url} if url.ends_with("/index.php") &&
                            link.progress.schedule.mode!=super::checkins::Mode::Store => {
                        let Some(frame)=envelope.as_ref() else {continue};
                        // Give direct delivery two rounds first. Idle heartbeats and
                        // attachment chunks must never use the shared host.
                        let waiting=self.pending.iter().any(|(id,(to,at,_))|to==peer_id &&
                            !self.outgoing.contains_key(id) && now.saturating_sub(*at)>=4000)
                            || self.queries.values().any(|(to,at)|to==peer_id && (4000..query_ms).contains(&now.saturating_sub(*at)));
                        let returning=self.receipts.iter().any(|((to,_),(at,_))|
                            to==peer_id && now.saturating_sub(*at)<20_000);
                        if !waiting && !returning {continue;}
                        if self.point_last.get(&key).is_some_and(|t|now.saturating_sub(*t)<15_000){continue;}
                        let direct=sync.links.iter().find_map(|l|match &l.place{
                            Place::Peer{device:Some(id),addr} if id==peer_id=>self.clients.get(&format!("{peer_id}/{addr}")).cloned(),_=>None
                        });
                        let mut body=core::open(&identity.keys,frame)?;
                        let mut packet:Packet=serde_json::from_value(body.value)?;
                        packet.work.clear();packet.piece=None;packet.offsets.clear();
                        packet.inputs.retain(|i|!matches!(i.action,Action::Attach{..}));
                        packet.point_until=Some(packet.inputs.iter().filter_map(|i|self.pending.get(&i.id))
                            .map(|(_,start,_)|start.saturating_add(POINT_INPUT_MS))
                            .fold(now.saturating_add(POINT_FRAME_MS),u64::min));
                        if packet.inputs.is_empty() && packet.queries.is_empty() && packet.receipts.is_empty(){continue;}
                        body.value=serde_json::to_value(packet)?;
                        let e=core::seal(&identity.keys,&identity.device,Kind::Chat,&body,vec![],self.clock.clone(),false)?;
                        let c=super::hosted::Client::new(url,&self.space,&identity.device)?;
                        self.point_last.insert(key.clone(),now);
                        let to=peer_id.clone();
                        tokio::spawn(async move {
                            if !waiting && let Some(peer)=direct && peer.connected_device().await.is_some(){return;}
                            let _=tokio::time::timeout(Duration::from_secs(7),c.frame(&to,&e)).await;
                        })
                    }
                    Place::Peer {
                        device: Some(id),
                        addr,
                    } if sync.switches.peers && id == peer_id => {
                        let me = peer::Me {
                            identity: identity.clone(),
                            members: ids.clone(),
                            port: peer::port().unwrap_or(0),
                        };
                        let client = self
                            .clients
                            .entry(format!("{id}/{addr}"))
                            .or_insert_with(|| peer::Client::new(me, addr, Some(id)))
                            .clone();
                        let e = envelope.clone();
                        let watching=self.peers.get(peer_id).is_some_and(|(_,work)| !work.is_empty())
                            || self.pending.values().any(|(to,_,_)| to==peer_id)
                            || self.queries.values().any(|(to,at)| to==peer_id && now.saturating_sub(*at)<INPUT_MS);
                        tokio::spawn(async move {
                            let probing=watching && client.connected_device().await.is_some();
                            let result = tokio::time::timeout(
                                if probing { Duration::from_millis(1400) } else { Duration::from_secs(4) },
                                client.thread_frame(e.as_ref()),
                            )
                            .await;
                            // ask() drops a broken or timed-out socket. Immediately
                            // race the saved routes again with a read-only frame.
                            if probing && !matches!(result,Ok(Ok(()))) {
                                let _=tokio::time::timeout(Duration::from_secs(4),client.thread_frame(None)).await;
                            }
                        })
                    }
                    Place::Folder { path } => {
                        let dir = path.join("spindle-sync").join(&self.space).join("live");
                        let own = identity.device.id.clone();
                        let other = peer_id.clone();
                        let e = envelope.clone();
                        tokio::task::spawn_blocking(move || {
                            if let Some(e) = e {
                                use std::io::Write;
                                if let Ok(dir) = super::sync_write_dir(dir.clone())
                                    && let Ok(mut file) = tempfile::NamedTempFile::new_in(&dir)
                                    && serde_json::to_writer(&mut file, &e).is_ok()
                                    && file.flush().is_ok()
                                {
                                    let _ = file.persist(dir.join(format!("{own}-{other}")));
                                }
                            }
                            let path = dir.join(format!("{other}-{own}"));
                            if let Ok(file) = std::fs::File::open(path)
                                && file
                                    .metadata()
                                    .is_ok_and(|m| m.len() <= (MAX_FRAME + 4096) as u64)
                                && let Ok(e) = serde_json::from_reader(std::io::BufReader::new(file))
                            {
                                receive(&other, e);
                            }
                        })
                    }
                    _ => continue,
                };
                self.tasks.insert(key, job);
            }
        }
        Ok(())
    }
}

// The first divergent turn identifies which line is running even when later
// tool calls and streamed replies have not reached the viewer yet.
pub fn anchor(state: &State, chat: u64) -> String {
    let Some((_, history)) = state.thread_data(chat) else {
        return String::new();
    };
    let fork = state
        .space
        .as_ref()
        .and_then(|s| s.branches.get(&chat))
        .and_then(|bs| bs.iter().map(|b| b.fork).max());
    fork.filter(|&i| i < history.len())
        .map_or_else(String::new, |i| {
            format!("{i}/{}", super::adapter::line_tip(history.iter().take(i + 1)))
        })
}
fn matches_line(state: &State, chat: u64, expected: &str) -> bool {
    if expected.is_empty() {
        return state
            .space
            .as_ref()
            .and_then(|s| s.selected_versions.get(&gid(s, chat)))
            .is_none();
    }
    let Some((index, hash)) = expected.split_once('/') else {
        return false;
    };
    let Ok(index) = index.parse::<usize>() else {
        return false;
    };
    state
        .thread_data(chat)
        .is_some_and(|(_, h)| index < h.len() && super::adapter::line_tip(h.iter().take(index + 1)) == hash)
}
