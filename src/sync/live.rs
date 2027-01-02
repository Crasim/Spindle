//! Running sync inside the engine: when to sync, the space kept in memory between rounds,
//! and work that needs the network (registering with a server, saving an account, joining,
//! removing a device), done between rounds so the engine never waits on it in a command.

use super::adapter::{Link, Place, SyncState, Want, store_dir};
use super::core::Device;
use super::hosted::Client;
use super::space::{Identity, Space};
use super::transport::Transport;
use crate::state::State;
use anyhow::{Context, Result};
use std::path::{Path, PathBuf};
use std::sync::Mutex;
use std::sync::OnceLock;
use std::time::{Duration, Instant};

/// Network work waiting for the next round.
#[derive(Clone)]
pub enum Job {
    Preferences {url:String,prefs:super::checkins::Preferences,revision:u64},
    /// Register the space on a server with its admin token.
    Register { url: String, admin: String },
    /// Save an account for joining by sign-in.
    Account { user: String, password: String },
    /// Join a space by signing in to a server.
    Join {
        url: String,
        user: String,
        password: String,
        name: String,
    },
    /// Register a paired device with the servers.
    AddDevice { device: String },
}

struct Live {
    root: PathBuf,
    space: Option<Space>,
    jobs: Vec<Job>,
    next: Option<Instant>,
}

static LIVE: Mutex<Option<Live>> = Mutex::new(None);

/// The worker owns the full store while it exchanges records. Readers can use
/// this small local view without reopening a partially updated store on disk.
#[derive(Default)]
pub(super) struct ExchangeView {
    members: OnceLock<Vec<super::core::Member>>,
    baseline: OnceLock<super::core::OpenedIds>,
}

impl ExchangeView {
    fn capture(&self, space: &Space) {
        self.baseline.get_or_init(|| space.store.opened_ids());
        self.members.get_or_init(|| space.members());
    }
}

/// Decrypt the saved space once, off the window's command loop. Pairing can
/// install a newer space while the read runs, so only fill an empty cache.
pub(crate) fn preload(state: &State) -> Option<tokio::task::JoinHandle<Result<Space>>> {
    let sync = state.space.as_ref()?;
    if LIVE.lock().unwrap().as_ref().and_then(|l| l.space.as_ref()).is_some() { return None; }
    let identity = sync.identity.clone();
    Some(tokio::task::spawn_blocking(move || {
        let _time = crate::diagnostics::Timing::start("Background sync store load");
        let dir = store_dir(&crate::runtime::data_dir(), &identity.keys.space);
        Space::open(identity, Some(dir))
    }))
}

pub(crate) fn accept_preload(state: &State, space: Space) {
    if !state.space.as_ref().is_some_and(|s| s.identity.keys.space == space.id.keys.space
        && s.identity.device.id == space.id.device.id) { return; }
    let mut guard = LIVE.lock().unwrap();
    let live = guard.get_or_insert_with(|| Live {
        root: crate::runtime::data_dir(), space: None, jobs: Vec::new(), next: None,
    });
    if live.space.is_none() { live.space = Some(space); }
}
/// Set by a server's live channel when another device published something.
static WAKE: std::sync::atomic::AtomicBool = std::sync::atomic::AtomicBool::new(false);
/// One live-channel watcher per server.
static WATCHERS: Mutex<Vec<((String,String,String), tokio::task::JoinHandle<()>)>> = Mutex::new(Vec::new());

/// Keep a live connection to each server, so changes arrive within seconds.
pub(crate) fn watch(client: &Client, device:&str) {
    if client.is_point() { return; }
    let mut w = WATCHERS.lock().unwrap();
    w.retain(|(_, h)| !h.is_finished());
    let key=(client.base.clone(),client.space.clone(),device.to_owned());
    if w.iter().any(|(u, _)| *u == key) {
        return;
    }
    let sender=device.to_owned();
    let c = client.clone();
    let h = tokio::spawn(async move {
        use futures_util::{SinkExt,StreamExt};
        let mut outbound=super::thread_live::relays().subscribe();
        let mut retry=Duration::from_secs(1);
        loop {
            if let Ok(mut ws) = c.live().await {
                retry=Duration::from_secs(1);
                loop { tokio::select! {
                    message=ws.next()=>{
                        let Some(Ok(msg))=message else {break};
                        let Some(v)=msg.to_text().ok().and_then(|t|serde_json::from_str::<serde_json::Value>(t).ok()) else {continue};
                        match v["type"].as_str() {
                            Some("records"|"record")=>WAKE.store(true,std::sync::atomic::Ordering::Relaxed),
                            Some("relay")=>if let Some(from)=v["from"].as_str() && let Ok(e)=serde_json::from_value(v["payload"]["thread_live"].clone()) {
                                super::thread_live::receive(from,e);
                            },
                            _=>{}
                        }
                    }
                    frame=outbound.recv()=>{
                        if let Ok((space,to,e))=frame && space==c.space && e.device==sender {
                            let frame=serde_json::json!({"type":"relay","to":to,"payload":{"thread_live":e}});
                            if ws.send(tokio_tungstenite::tungstenite::Message::Text(frame.to_string().into())).await.is_err(){break;}
                        }
                    }
                }
                }
            }
            tokio::time::sleep(retry).await;
            retry=(retry*2).min(Duration::from_secs(30));
        }
    });
    w.push((key, h));
}

/// The last thing that went wrong before sync was set up here (a failed join).
static LAST: Mutex<String> = Mutex::new(String::new());

pub fn last_error() -> String {
    LAST.lock().unwrap().clone()
}

/// Queue network work for the next round.
pub fn queue(job: Job) {
    let mut g = LIVE.lock().unwrap();
    let live = g.get_or_insert_with(|| Live {
        root: crate::runtime::data_dir(),
        space: None,
        jobs: vec![],
        next: None,
    });
    live.jobs.push(job);
    live.next = None;
}

/// Ask for a round soon.
/// A quick fingerprint of what syncs: chats (length, last message, title and flags),
/// preferences, skills and memories. Cheap enough to take on every pass of the engine.
fn fingerprint(state: &State) -> u64 {
    use std::hash::{Hash, Hasher};
    let mut h = std::collections::hash_map::DefaultHasher::new();
    let chat = |h: &mut std::collections::hash_map::DefaultHasher,
                id: u64,
                t: &crate::state::ThreadInfo,
                m: &crate::state::History| {
        id.hash(h);
        m.len().hash(h);
        if let Some(last) = m.last() {
            last.content.hash(h);
        }
        t.title.hash(h);
        t.pinned.hash(h);
        t.archived.hash(h);
        t.section.hash(h);
        t.project.hash(h);
        if let Some(summary) = &t.summary {
            summary.covered.hash(h);
            summary.text.hash(h);
        }
    };
    // The active chat is stored separately. Hash it in ID order so viewing a chat
    // does not look like an edit and start another background sync.
    for (id, c) in state.chats.range(..state.chat_id) {
        chat(&mut h, *id, &c.thread, &c.history);
    }
    chat(&mut h, state.chat_id, &state.thread, &state.history);
    for (id, c) in state.chats.range(state.chat_id..) {
        chat(&mut h, *id, &c.thread, &c.history);
    }
    serde_json::to_string(&state.preferences)
        .unwrap_or_default()
        .hash(&mut h);
    for (k, v) in &state.skills {
        k.hash(&mut h);
        v.hash(&mut h);
    }
    for p in &state.providers {
        p.id.hash(&mut h);
        p.base.hash(&mut h);
        p.name.hash(&mut h);
        p.models.hash(&mut h);
        p.has_saved_key().hash(&mut h);
    }
    state.memories.len().hash(&mut h);
    serde_json::to_string(&state.memories)
        .map(|s| s.len())
        .unwrap_or_default()
        .hash(&mut h);
    h.finish()
}

/// Seen state, and when a change was noticed (synced a few seconds later, so a burst of
/// edits goes out together).
static CHANGES: Mutex<(u64, Option<Instant>)> = Mutex::new((0, None));

/// Called on every pass of the engine: something that syncs changed here (a reply finished,
/// a chat renamed or deleted, a setting changed): sync a few seconds later, rather than at
/// the next background check.
pub fn notice_changes(state: &mut State) {
    let Some(s) = state.space.as_ref() else {
        return;
    };
    if s.paused || !s.switches.background {
        return;
    }
    let fp = fingerprint(state);
    let mut g = CHANGES.lock().unwrap();
    if g.0 == 0 {
        // First look: nothing to compare with.
        g.0 = fp;
        return;
    }
    if fp != g.0 {
        g.0 = fp;
        g.1.get_or_insert_with(||Instant::now() + Duration::from_secs(3));
    }
    if g.1.is_some_and(|t| Instant::now() >= t) {
        g.1 = None;
        drop(g);
        want(state, Want::Activity);
    }
}

/// After a round: what it brought in isn't a change of ours to send back.
fn changes_seen(state: &State) {
    CHANGES.lock().unwrap().0 = fingerprint(state);
}

#[cfg(test)]
#[test]
fn viewing_existing_chats_is_not_a_sync_edit() {
    let mut state = State::default();
    let first = state.chat_id;
    state.history.push(crate::ollama::Message::new("user", "First chat"));
    state.switch_chat(None).unwrap();
    state.history.push(crate::ollama::Message::new("user", "Second chat"));
    let before = fingerprint(&state);
    state.switch_chat(Some(first)).unwrap();
    assert_eq!(fingerprint(&state), before);
    state.history.push(crate::ollama::Message::new("user", "New message"));
    assert_ne!(fingerprint(&state), before);
}

pub fn want(state: &mut State, why: Want) {
    if let Some(s) = state.space.as_mut() {
        let allowed = match why {
            Want::Now => true,
            Want::Activity => !s.paused && s.switches.background,
            Want::Open => !s.paused && s.switches.on_open && s.project_conversations(state.thread.project.as_deref()),
            Want::Send => !s.paused && s.switches.before_send && s.project_conversations(state.thread.project.as_deref()),
        };
        if allowed && !s.links.is_empty() {
            // Navigation and periodic sync must not demote a pending send check.
            if why == Want::Activity || s.wanted == Some(Want::Send) {
                s.wanted.get_or_insert(why);
            } else {
                s.wanted = Some(why);
            }
        }
    }
}

/// A submission or completion is interactive. It can reach the paired
/// computer directly without changing any folder or hosted check-in policy.
pub(crate) fn run_transition(state: &mut State, peer: &str, chat: u64) {
    if !super::thread_live::permitted(state, peer, chat) { return; }
    if let Some(s) = state.space.as_mut()
        && s.switches.peers && !s.source_paused(peer)
        && s.links.iter().any(|l| matches!(&l.place, Place::Peer{device:Some(id),..} if id == peer))
    {
        s.direct_runs.insert(peer.to_owned(), (chat, false));
    }
    want(state, Want::Activity);
}

fn transports(sync: &SyncState, members: &[String]) -> Result<Vec<(usize, Transport)>> {
    let me = super::peer::Me {
        identity: sync.identity.clone(),
        members: members.iter().filter(|id| !sync.source_paused(id)).cloned().collect(),
        port: super::peer::port().unwrap_or(0),
    };
    sync.links
        .iter()
        .enumerate()
        .filter(|(_, link)| match &link.place {
            Place::Peer { device, .. } => sync.switches.peers && device.as_ref().is_none_or(|id| !sync.source_paused(id)),
            _ => true,
        })
        .map(|(i, l)| {
            Ok((
                i,
                match &l.place {
                    Place::Folder { path } => Transport::Folder(path.clone()),
                    Place::Hosted { url } => Transport::Hosted(Client::new(
                        url,
                        &sync.identity.keys.space,
                        &sync.identity.device,
                    )?),
                    Place::Peer { device, addr } => Transport::Peer(super::peer::Client::new(
                        me.clone(),
                        addr,
                        device.as_deref(),
                    )),
                },
            ))
        })
        .collect()
}

/// Read current routes from the signed sync records and include any fresh LAN discovery.
fn merge_peers(sync: &mut SyncState, space: &Space, discovered: &[(String, String)]) -> bool {
    let mut changed = false;
    for member in space.members() {
        let device = member.id;
        if member.removed.is_some() || device == sync.identity.device.id || sync.source_paused(&device) {
            continue;
        }
        let observed = discovered.iter().find(|(id, _)| *id == device)
            .map_or("", |(_, addr)| addr.as_str());
        let fresh = super::routes::merge(observed, &super::routes::advertised(space, &device));
        if fresh.is_empty() {
            continue;
        }
        if let Some(addr) = sync.links.iter_mut().find_map(|link| match &mut link.place {
            Place::Peer { device: Some(id), addr } if *id == device => Some(addr),
            _ => None,
        }) {
            let merged = super::routes::merge(&fresh, addr);
            changed |= merged != *addr;
            *addr = merged;
        } else if !sync.links.iter().any(|link| matches!(&link.place,
            Place::Peer { device: None, addr } if addr.split(',').any(|a| fresh.split(',').any(|b| b == a.trim()))
        )) {
            sync.links.push(Link {
                place: Place::Peer { device: Some(device), addr: fresh },
                progress: Default::default(),
            });
            changed = true;
        }
    }
    changed
}

/// Pin a manually entered name (or an old invite) only after a successful handshake.
async fn bind_peer_links(sync: &mut SyncState, transports: &[(usize, Transport)]) {
    for (i, transport) in transports {
        if let Transport::Peer(peer) = transport
            && let Some(Link { place: Place::Peer { device, .. }, .. }) = sync.links.get_mut(*i)
            && device.is_none()
        {
            *device = peer.connected_device().await;
        }
    }
    let mut links: Vec<Link> = Vec::with_capacity(sync.links.len());
    for link in std::mem::take(&mut sync.links) {
        if let Place::Peer { device: Some(id), addr } = &link.place
            && let Some(saved) = links.iter_mut().find_map(|known| match &mut known.place {
                Place::Peer { device: Some(known), addr } if known == id => Some(addr),
                _ => None,
            })
        {
            *saved = super::routes::merge(saved, addr);
            continue;
        }
        links.push(link);
    }
    sync.links = links;
}

/// Addresses of devices no longer on the list go; with no other devices left, so do
/// addresses not yet tied to a device (from a pairing that came to nothing). True when any
/// went.
fn prune_peers(s: &mut SyncState, members: &[String]) -> bool {
    let me = s.identity.device.id.clone();
    let others: Vec<&String> = members.iter().filter(|m| **m != me).collect();
    let before = s.links.len();
    s.links.retain(|l| match &l.place {
        Place::Peer {
            device: Some(d), ..
        } => others.contains(&d),
        Place::Peer { device: None, .. } => !others.is_empty(),
        _ => true,
    });
    s.links.len() != before
}

/// How a device on the network is shown: its name when known.
pub fn peer_label(state: &State, device: Option<&str>, addr: &str) -> String {
    let name = device.and_then(|d| {
        devices(state)
            .into_iter()
            .find(|(id, ..)| id == d)
            .map(|(_, n, ..)| n)
    });
    match name {
        Some(n) => format!("{n} on your network ({addr})"),
        None => format!("Device at {addr}"),
    }
}

/// When listening for peers last failed to start, so it isn't retried every moment.
static PEER_TRIED: Mutex<Option<Instant>> = Mutex::new(None);

/// Add a device's network address by hand (when announcements don't get through).
pub fn add_peer(state: &mut State, addr: &str) -> Result<String> {
    let addr = super::routes::endpoint(addr, super::peer::PORT)
        .context("Enter a DNS name or IP, with an optional :port")?;
    let sync = state.space.as_mut().context("Set up sync first")?;
    if !sync
        .links
        .iter()
        .any(|l| matches!(&l.place, Place::Peer { addr: a, .. } if a.split(',').any(|saved| saved.trim() == addr)))
    {
        sync.links.push(Link {
            place: Place::Peer {
                device: None,
                addr: addr.clone(),
            },
            progress: Default::default(),
        });
    }
    sync.wanted = Some(Want::Now);
    Ok(format!("Added the device at {addr}"))
}

pub fn peer_dns(state: &mut State, input: &str) -> Result<String> {
    let names = super::routes::normalize_names(input)?;
    let sync = state.space.as_mut().context("Set up sync first")?;
    sync.peer_dns = names;
    sync.wanted = Some(Want::Now);
    Ok("Sync DNS names saved".into())
}

pub fn local_peer_endpoints(port: u16, override_name: &str) -> String {
    super::routes::local_endpoints(port, override_name)
}

/// This computer's name, the default name for the device.
pub fn hostname() -> String {
    #[cfg(target_os = "android")]
    if let Some(model) = crate::android::device_name() {
        return model.chars().take(64).collect();
    }
    let name = std::env::var("COMPUTERNAME")
        .or_else(|_| std::env::var("HOSTNAME"))
        .ok()
        .or_else(|| std::fs::read_to_string("/etc/hostname").ok())
        .unwrap_or_default();
    let name = name.trim();
    if name.is_empty() {
        "This device".into()
    } else {
        name.chars().take(64).collect()
    }
}

pub fn provider_hostname(state: &mut State, input: &str) -> Result<String> {
    let name = input.trim().trim_end_matches('.');
    anyhow::ensure!(name.is_empty() || super::provider_sync::valid_hostname(name),
        "Enter a network hostname, for example model-host");
    let sync = state.space.as_mut().context("Set up sync first")?;
    sync.provider_host = name.to_ascii_lowercase();
    sync.wanted = Some(Want::Now);
    Ok("Provider hostname saved".into())
}

/// Rename this device in the space.
pub fn rename_device(state: &mut State, name: &str) -> Result<String> {
    let sync = state.space.as_ref().context("Sync isn't set up")?;
    let mut g = LIVE.lock().unwrap();
    let live = g.get_or_insert_with(|| Live {
        root: crate::runtime::data_dir(),
        space: None,
        jobs: vec![],
        next: None,
    });
    if live.space.is_none() {
        live.space = Some(Space::open(
            sync.identity.clone(),
            Some(store_dir(&live.root, &sync.identity.keys.space)),
        )?);
    }
    let space = live.space.as_mut().unwrap();
    space.rename(name)?;
    space.save()?;
    let id = space.id.clone();
    drop(g);
    let s = state.space.as_mut().unwrap();
    let shown = id.device.name.clone();
    s.identity = id;
    s.wanted = Some(Want::Now);
    Ok(format!("This device is now {shown}"))
}

/// Start syncing: a new space with this device in it.
pub fn create(state: &mut State, name: &str) -> Result<String> {
    let name = if name.trim().is_empty() {
        hostname()
    } else {
        name.trim().to_owned()
    };
    let name = name.as_str();
    anyhow::ensure!(
        state.space.is_none(),
        "Sync is already set up on this device"
    );
    let dir = crate::runtime::data_dir();
    let tmp = Space::create(name, None)?;
    let space = Space {
        dir: Some(store_dir(&dir, &tmp.id.keys.space)),
        ..tmp
    };
    space.save()?;
    state.space = Some(SyncState::new(space.id.clone()));
    let mut g = LIVE.lock().unwrap();
    *g = Some(Live {
        root: dir,
        space: Some(space),
        jobs: vec![],
        next: None,
    });
    Ok("Sync is set up. Add your other devices with /sync pair (Settings › Sync › Add a device): on this network they sync directly, with no server.".into())
}

/// Use keys received by pairing or sign-in.
pub fn adopt(state: &mut State, identity: Identity, links: Vec<Place>) -> Result<()> {
    let dir = crate::runtime::data_dir();
    let space = Space::open(
        identity.clone(),
        Some(store_dir(&dir, &identity.keys.space)),
    )?;
    let mut sync = super::adapter::reconnect(state, identity);
    for place in links {
        sync.links.push(Link {
            place,
            progress: Default::default(),
        });
    }
    sync.wanted = Some(Want::Now);
    state.space = Some(sync);
    *LIVE.lock().unwrap() = Some(Live {
        root: dir,
        space: Some(space),
        jobs: vec![],
        next: None,
    });
    Ok(())
}

/// Whether a round is due now: asked for, or the background interval passed.
pub fn due(state: &State) -> Option<Want> {
    let g = LIVE.lock().unwrap();
    let pending_join = g
        .as_ref()
        .is_some_and(|l| l.jobs.iter().any(|j| matches!(j, Job::Join { .. })));
    if pending_join {
        return Some(Want::Now);
    }
    let sync = state.space.as_ref()?;
    if sync.paused && sync.wanted != Some(Want::Now) {
        return None;
    }
    if let Some(w) = sync.wanted {
        return Some(w);
    }
    if sync.switches.background && WAKE.swap(false, std::sync::atomic::Ordering::Relaxed) {
        return Some(Want::Activity);
    }
    // Peer to peer: start listening (the round does it), and sync when another device sent
    // something or showed up.
    if sync.switches.peers {
        if super::peer::port().is_none() {
            let mut tried = PEER_TRIED.lock().unwrap();
            if tried.is_none_or(|t| t.elapsed() > Duration::from_secs(60)) {
                *tried = Some(Instant::now());
                return Some(Want::Now);
            }
        } else if super::peer::WAKE.swap(false, std::sync::atomic::Ordering::Relaxed) {
            return Some(Want::Now);
        }
    }
    if g.as_ref().is_some_and(|l| !l.jobs.is_empty()) {
        return Some(Want::Now);
    }
    if !sync.switches.background || sync.links.is_empty() {
        return None;
    }
    if sync.links.iter().any(|l| {
        let enabled=match &l.place {
            Place::Peer{device,..}=>sync.switches.peers && device.as_ref().is_none_or(|id|!sync.source_paused(id)),
            _=>true
        };
        enabled && l.progress.schedule.due(crate::automation::now() as u64)
    }) {
        return Some(Want::Now);
    }
    match g.as_ref().and_then(|l| l.next) {
        Some(t) if Instant::now() < t => None,
        _ => Some(Want::Now),
    }
}

/// Only routing information goes to the transport worker. Project files,
/// conversations, settings and queued work remain under the engine's ownership.
pub(crate) struct Exchange {
    live: Live,
    routing: State,
    original: Option<(String, String, Vec<Place>)>,
    notice: Option<String>,
    leaving: bool,
    ready: bool,
}

fn routing_state(state: &State) -> State {
    let mut routing = State::default();
    routing.chat_id = state.chat_id;
    routing.space = state.space.as_ref().map(|s| {
        let mut r = SyncState::new(s.identity.clone());
        if s.project_conversations(state.thread.project.as_deref()) && let Some(id)=s.chats.get(&state.chat_id) {
            r.chats.insert(state.chat_id,id.clone());
        }
        r.exchange_view.clone_from(&s.exchange_view);
        for (peer, priority) in &s.bobbin.direct {
            if super::bobbin::direct_allowed(s, peer) {
                r.bobbin.direct.insert(peer.clone(), *priority);
            }
        }
        for (peer, &(chat, second)) in &s.direct_runs {
            if s.switches.peers && super::thread_live::permitted(state, peer, chat) && !s.source_paused(peer) {
                r.direct_runs.insert(peer.clone(), (chat, second));
                if let Some(gid) = s.chats.get(&chat) { r.chats.insert(chat, gid.clone()); }
            }
        }
        r.links = s.links.clone();
        r.switches = s.switches.clone();
        r.paused = s.paused;
        r.peer_dns = s.peer_dns.clone();
        r.pending_removals = s.pending_removals.clone();
        r.device_rules = s.device_rules.clone();
        r.status.last_ok = s.status.last_ok;
        r
    });
    routing
}

pub(crate) fn start(state: &mut State, why: Want) -> tokio::task::JoinHandle<Exchange> {
    let explicit=state.space.as_ref().is_some_and(|s|s.wanted==Some(Want::Now));
    let mut live = LIVE.lock().unwrap().take().unwrap_or_else(|| Live {
        root: crate::runtime::data_dir(), space: None, jobs: vec![], next: None,
    });
    let original = state.space.as_mut().map(|s| {
        let view = Arc::new(ExchangeView::default());
        if let Some(space) = live.space.as_ref() {
            view.capture(space);
        }
        s.exchange_view = Some(view);
        s.wanted = None;
        s.status.all_checked = false;
        s.status.syncing = true;
        (s.identity.keys.space.clone(), s.identity.device.id.clone(),
            s.links.iter().map(|l| l.place.clone()).collect())
    });
    let mut routing = routing_state(state);
    if let Some(s) = &mut state.space {
        s.direct_runs.clear();
        s.bobbin.direct.clear();
    }
    if let Some(s)=routing.space.as_mut(){
        s.wanted=if explicit || !live.jobs.is_empty() {Some(Want::Now)} else if why!=Want::Now {Some(why)} else {None};
    }
    let quick = why != Want::Now || !state.queue.is_empty() || !state.requests.is_empty();
    let leaving = LEAVING.lock().unwrap().is_some();
    let rt = tokio::runtime::Handle::current();
    // A folder may reside on a stalled network share. Run even the synchronous
    // portions of the exchange on a blocking thread, outside the command loop.
    tokio::task::spawn_blocking(move || {
        let _time = crate::diagnostics::Timing::start("Device sync transport");
        let mut ready = false;
        let notice = rt.block_on(run_with(&mut routing, &mut live, quick, &mut ready));
        Exchange { live, routing, original, notice, leaving, ready }
    })
}

/// A navigation, new message, permission change or device removal can arrive
/// while a transport is pending. Only apply incoming records to the current state.
pub(crate) fn finish(state: &mut State, result: Exchange, before_send: &[u64]) -> Option<String> {
    let Exchange { mut live, mut routing, original, mut notice, leaving, ready } = result;
    let updated_was_manual=routing.space.as_ref().is_some_and(|s|s.wanted==Some(Want::Now));
    let changed_space = original.as_ref().map(|(s,d,_)| (s,d)) !=
        state.space.as_ref().map(|s| (&s.identity.keys.space, &s.identity.device.id));
    if changed_space { return None; }
    if let Some(s) = state.space.as_mut() { s.exchange_view = None; }
    let replaced = LIVE.lock().unwrap().as_ref().is_some_and(|l| l.space.is_some());
    if replaced || leaving != LEAVING.lock().unwrap().is_some() {
        // Membership was changed locally. Re-open the current keys and any
        // received records from disk on the next round.
        let mut cache = LIVE.lock().unwrap();
        if let Some(other) = cache.as_mut() { other.space = None; }
        if let Some(s) = state.space.as_mut() {
            s.status.syncing = false;
            s.wanted.get_or_insert(Want::Now);
        }
        return None;
    }
    if let Some(mut updated) = routing.space.take() {
        if original.is_none() {
            let joined = super::adapter::reconnect(state, updated.identity.clone());
            state.space = Some(joined);
        }
        if let Some(s) = state.space.as_mut() {
            let unchanged = original.as_ref().is_none_or(|(_, _, links)|
                s.links.iter().map(|l| &l.place).eq(links.iter()));
            if unchanged {
                for new in &mut updated.links {
                    // Discovery can merge duplicate peers or remove stale routes.
                    // Matching by position could transfer a peer's policy to a web host.
                    let Some(old)=s.links.iter().find(|l|match (&l.place,&new.place) {
                        (Place::Peer{device:Some(a),..},Place::Peer{device:Some(b),..})=>a==b,
                        _=>l.place==new.place,
                    }) else {continue};
                    let before=&old.progress.schedule;
                    let after=&mut new.progress.schedule;
                    after.prefs=before.prefs;
                    after.chosen=before.chosen;
                    after.mode=before.mode;
                    after.ready_until=before.ready_until;
                    if before.chosen {after.suggested=None;}
                }
                s.links = std::mem::take(&mut updated.links);
                s.pending_removals = updated.pending_removals;
            }
            s.identity = updated.identity;
            s.status = updated.status;
            if !unchanged {s.status.checked.clear();}
            s.status.all_checked &= unchanged && ready;
            if !ready { s.status.error = notice.clone(); s.status.syncing = false; }
            for entry in updated.activity { s.log(entry); }
        }
        if ready && !leaving && state.space.as_ref().is_some_and(|s| !s.paused)
            && let Some(space) = live.space.as_mut()
        {
            let _time = crate::diagnostics::Timing::start("Apply sync results");
            let merge = (|| -> Result<usize> {
                let published = super::adapter::export(state, space)?;
                super::adapter::import_before_sends(state, space, before_send)?;
                super::adapter::confirm_open(state,space);
                Ok(published)
            })();
            if let Some(s) = state.space.as_mut() {
                match merge {
                    // A follow-up transport pass sends newly committed records.
                    // It is independent of the pre-send wait for received history.
                    Ok(n) if n > 0 && !s.links.is_empty() => {
                        // The first pass exports only after the transport
                        // returns. Send those new records on the same route.
                        for (peer, (id, second)) in updated.direct_runs {
                            if !second { s.direct_runs.entry(peer).or_insert((id, true)); }
                        }
                        s.wanted.get_or_insert(if updated_was_manual {Want::Now} else {Want::Activity});
                    }
                    Err(err) => {
                        s.status.error = Some(format!("{err:#}"));
                        s.status.syncing = false;
                        notice = Some(format!("Sync pending · {err:#}"));
                    }
                    _ => {}
                }
            }
        }
    }
    changes_seen(state);
    // A device that left (or was removed) during that round: drop its address now rather
    // than failing to reach it until the next round, and the error with it.
    if let (Some(space), Some(s)) = (live.space.as_ref(), state.space.as_mut()) {
        let members: Vec<String> = space
            .members()
            .into_iter()
            .filter(|m| m.removed.is_none())
            .map(|m| m.id)
            .collect();
        if prune_peers(s, &members) && s.links.is_empty() {
            s.status.error = None;
        }
    }
    // Another device off or closed (a phone): look again soon, so a phone opened for a
    // minute catches up even when its announcements don't get through (a firewall).
    let soon = state.space.as_ref().is_some_and(|s| {
        !s.status.waiting.is_empty()
            && s.links.iter().any(|l| matches!(l.place, Place::Peer { .. }))
    });
    live.next = Some(Instant::now() + Duration::from_secs(if soon { 20 } else { 120 }));
    if let Some(s) = state.space.as_mut() {
        if s.status.syncing && !s.paused { s.wanted.get_or_insert(Want::Now); }
    }
    {
        let mut g = LIVE.lock().unwrap();
        // Changed while this round ran (a device paired in, one removed, renamed, a job
        // queued): those went to a copy of the space opened meanwhile and saved to disk.
        // Keep its jobs, and read the space from disk again so the change isn't lost: else
        // a newly paired device stays off this device's list (and is turned away) until
        // Spindle restarts.
        if let Some(meanwhile) = g.take() {
            live.jobs.extend(meanwhile.jobs);
            if meanwhile.space.is_some() {
                live.space = None;
                live.next = None;
            }
        }
        *g = Some(live);
    }
    // Leaving: the goodbye went out with that round (or couldn't): stop now.
    if leaving && state.space.is_some() {
        let told = ready && state.space.as_ref().is_some_and(|s| {
            s.status.error.is_none() && !s.status.syncing && s.status.waiting.is_empty() && !s.links.is_empty()
        });
        finish_leaving(state);
        return Some(if told {
            "This device no longer syncs; your other devices have been told. Its chats and settings stay here.".into()
        } else {
            "This device no longer syncs. Your other devices couldn't be reached: remove it there (Settings › Sync › Devices). Its chats and settings stay here.".into()
        });
    }
    notice
}

/// A worker panic or cancellation does not return an Exchange to finish().
pub(crate) fn exchange_failed(sync: &mut SyncState) {
    sync.exchange_view = None;
    sync.status.syncing = false;
}

#[cfg(test)]
mod exchange_tests {
    use super::*;
    use crate::sync::{adapter, core::Kind, space::tests::joined};
    use serde_json::json;

    #[test]
    fn bobbin_direct_delivery_respects_pause_and_leaves_low_host_on_schedule() -> Result<()> {
        let mut home = Space::create("Home", None)?;
        let phone = joined(&mut home, "Phone");
        let peer = phone.id.device.id.clone();
        let members: Vec<_> = home.members().into_iter().map(|m| m.id).collect();
        let mut s = SyncState::new(home.id.clone());
        let now = crate::automation::now() as u64;
        for place in [
            Place::Peer { device: Some(peer.clone()), addr: "127.0.0.1:39115".into() },
            Place::Hosted { url: "https://example.invalid/spindle-sync/index.php".into() },
        ] {
            let mut link = Link { place, progress: Default::default() };
            link.progress.schedule.checked(now);
            s.links.push(link);
        }
        let mut state = State::default();
        state.space = Some(s);
        let routes = |state: &State| -> Result<Vec<usize>> {
            let mut route = routing_state(state);
            let sync = route.space.as_mut().unwrap();
            sync.wanted = Some(Want::Activity);
            let mut ts = transports(sync, &members)?;
            select_routes(sync, &mut ts, now + 1, false);
            assert!(sync.links.iter().all(|l| l.progress.schedule.last == now));
            Ok(ts.into_iter().map(|(i, _)| i).collect())
        };
        assert!(routes(&state)?.is_empty());
        state.space.as_mut().unwrap().bobbin.direct.insert(peer.clone(), true);
        assert_eq!(routes(&state)?, [0]);
        state.space.as_mut().unwrap().switches.background = false;
        assert!(routes(&state)?.is_empty());
        let s = state.space.as_mut().unwrap();
        s.switches.background = true;
        s.device_rules.entry(peer).or_default().blocked.insert("conversations".into());
        assert!(routes(&state)?.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn run_on_pushes_reply_to_only_the_requester_despite_low_checkins() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut phone = Space::create("Phone", Some(dir.path().to_owned()))?;
        let mut desktop = joined(&mut phone, "Desktop");
        phone.save()?;
        let members:Vec<_> = phone.members().into_iter().map(|m|m.id).collect();
        let (addr, server) = super::super::peer::loopback(&phone.id, dir.path(), members.clone()).await?;
        let peer = phone.id.device.id.clone();
        let mut s = SyncState::new(desktop.id.clone());
        let now = crate::automation::now() as u64;
        for place in [
            Place::Folder {path:dir.path().join("unused")},
            Place::Peer {device:Some(peer.clone()),addr},
            Place::Hosted {url:"https://example.invalid/spindle-sync/index.php".into()},
        ] {
            let mut link = Link {place, progress:Default::default()};
            link.progress.schedule.checked(now);
            s.links.push(link);
        }
        let mut state = State::default();
        state.space = Some(s);
        state.history.push(crate::ollama::Message::new("user", "run remotely"));
        let id = state.chat_id;
        let start = Instant::now();
        for (role, line) in [("assistant","final reply"),("user","next message")] {
            state.history.push(crate::ollama::Message::new(role, line));
            run_transition(&mut state, &peer, id);
            let mut route = routing_state(&state);
            let sync = route.space.as_mut().unwrap();
            assert!(sync.direct_runs.contains_key(&peer));
            assert!(serde_json::to_value(&*sync)?.get("direct_runs").is_none());
            sync.wanted=Some(Want::Activity);
            let mut ts = transports(sync, &members)?;
            select_routes(sync, &mut ts, now+1, false);
            assert_eq!(ts.iter().map(|x|x.0).collect::<Vec<_>>(), [1]);
            assert!(sync.links.iter().all(|l|l.progress.schedule.last == now));
            adapter::export(&mut state,&mut desktop)?;
            let (_, sent, errors, away, _) = adapter::pass(&mut route,&mut desktop,&ts,
                Some(tokio::time::Instant::now()+Duration::from_secs(3))).await;
            assert!(sent>0 && errors.is_empty() && away.is_empty(), "{errors:?} {away:?}");
            assert!(super::super::peer::drain_inbox(dir.path(),&mut phone)? > 0);
            phone.save()?;
        }
        let mut recipient = State::default();
        recipient.space = Some(SyncState::new(phone.id.clone()));
        adapter::import(&mut recipient,&phone)?;
        let history = &recipient.chats.values().next().context("No conversation delivered")?.history;
        assert_eq!(history.len(),3);
        assert_eq!(history[1].content,"final reply");
        assert_eq!(history[2].content,"next message");
        println!("Direct delivery and follow-up under Low: {:?}",start.elapsed());
        server.abort();
        let sync = state.space.as_mut().unwrap();
        sync.paused=true;
        assert!(routing_state(&state).space.unwrap().direct_runs.is_empty());
        Ok(())
    }

    #[test]
    fn a_late_exchange_cannot_restore_a_disconnected_workspace() -> Result<()> {
        let mut state = State::default();
        let space = Space::create("First", None)?;
        let original = Some((space.id.keys.space.clone(), space.id.device.id.clone(), Vec::new()));
        state.space = Some(SyncState::new(space.id.clone()));
        state.history.push(crate::ollama::Message::new("user", "Local work"));
        state.goal = "Private goal".into();
        let routing = routing_state(&state);
        assert!(routing.history.is_empty() && routing.goal.is_empty());
        let result = Exchange {
            live: Live { root: PathBuf::new(), space: Some(space), jobs: vec![], next: None },
            routing, original, notice: Some("Old exchange".into()), leaving: false, ready: true,
        };
        let current = Space::create("Second", None)?;
        state.space = Some(SyncState::new(current.id.clone()));
        state.history.push(crate::ollama::Message::new("user", "Typed during sync"));
        assert_eq!(finish(&mut state, result, &[]), None);
        assert_eq!(state.space.unwrap().identity.keys.space, current.id.keys.space);
        assert_eq!(state.history.last().unwrap().content, "Typed during sync");
        Ok(())
    }

    #[test]
    fn a_rule_set_mid_exchange_only_keeps_previously_opened_records() -> Result<()> {
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let source = desktop.id.device.id.clone();
        let transfer = |from: &Space, to: &mut Space| -> Result<()> {
            let records = from.store.records.values().map(|r| r.bytes()).collect::<Result<_>>()?;
            to.receive(records)?;
            Ok(())
        };
        desktop.put(Kind::Skill, "notes", json!({"text":"Already visible"}))?;
        transfer(&desktop, &mut phone)?;
        let mut state = State::default();
        state.space = Some(SyncState::new(phone.id.clone()));
        adapter::import(&mut state, &phone)?;
        let view = Arc::new(ExchangeView::default());
        view.capture(&phone);
        state.space.as_mut().unwrap().exchange_view = Some(view);
        let routing = routing_state(&state);

        // The worker has now received updates, but the engine has not applied them.
        desktop.rename("New name")?;
        desktop.put(Kind::Skill, "notes", json!({"text":"Arriving now"}))?;
        desktop.put(Kind::Skill, "new", json!({"text":"Not visible yet"}))?;
        transfer(&desktop, &mut phone)?;
        routing.space.unwrap().exchange_view.unwrap().capture(&phone);
        assert!(devices(&state).iter().any(|(id, name, _, _)| id == &source && name == "Desktop"));
        set_device_rule(&mut state, &source, "skills", false)?;
        adapter::import(&mut state, &phone)?;
        assert_eq!(state.skills["notes"], "Already visible");
        assert!(!state.skills.contains_key("new"));
        set_device_rule(&mut state, &source, "skills", true)?;
        adapter::import(&mut state, &phone)?;
        assert_eq!(state.skills["notes"], "Arriving now");
        assert!(state.skills.contains_key("new"));
        let sync = state.space.as_mut().unwrap();
        assert!(serde_json::to_value(&*sync)?.get("exchange_view").is_none());
        exchange_failed(sync);
        assert!(sync.exchange_view.is_none());
        Ok(())
    }
}

fn select_routes(s: &mut SyncState, ts: &mut Vec<(usize, Transport)>, now: u64, force: bool) {
    let signal = s.wanted == Some(Want::Activity);
    let direct = |t: &Transport| matches!(t, Transport::Peer(c)
        if c.device.as_ref().is_some_and(|id| s.direct_runs.contains_key(id) || s.bobbin.direct.contains_key(id)));
    // During a direct handoff, don't divide the interactive timeout among
    // sleeping devices. An explicit sync and send preflight still check all.
    let priority = !force && signal && ts.iter().any(|(_, t)| direct(t));
    ts.retain(|(i, t)| {
        let schedule = &mut s.links[*i].progress.schedule;
        if signal { schedule.signal(now, now); }
        if priority { return direct(t); }
        let preflight = matches!(s.wanted, Some(Want::Open | Want::Send)) && matches!(t, Transport::Peer(_));
        if force || schedule.due(now) || preflight {
            schedule.checked(now);
            true
        } else { direct(t) }
    });
    ts.sort_by_key(|(_, t)| match t {
        Transport::Peer(c) if c.device.as_ref().is_some_and(|id|
            s.direct_runs.contains_key(id) || s.bobbin.direct.get(id) == Some(&true)) => 0,
        _ if direct(t) => 1,
        Transport::Hosted(c) if c.is_point() => 3,
        _ => 2,
    });
}

async fn run_with(state: &mut State, live: &mut Live, quick: bool, ready: &mut bool) -> Option<String> {
    let mut notice = None;
    // Joining comes first: there's no space here yet.
    if let Some(i) = live.jobs.iter().position(|j| matches!(j, Job::Join { .. })) {
        let Job::Join {
            url,
            user,
            password,
            name,
        } = live.jobs.remove(i)
        else {
            unreachable!()
        };
        let result = async {
            let device = Device::generate(&name)?;
            let keys = Client::join_with_account(&url, &user, &password, &device).await?;
            let identity = Identity {
                secrets: !keys.secrets.is_empty(),
                keys,
                device,
            };
            let mut space = Space::open(
                identity.clone(),
                Some(store_dir(&live.root, &identity.keys.space)),
            )?;
            // The device adds itself (it holds the key; the server registered it at sign-in).
            let me = space.member_entry()?;
            space.publish_self(me)?;
            Ok::<_, anyhow::Error>((identity, space))
        }
        .await;
        match result {
            Ok((identity, space)) => {
                let mut sync = super::adapter::reconnect(state, identity);
                sync.links.push(Link {
                    place: Place::Hosted { url },
                    progress: Default::default(),
                });
                state.space = Some(sync);
                live.space = Some(space);
                notice = Some("Joined. Syncing…".into());
            }
            Err(e) => {
                let msg = format!("Couldn't join: {e:#}");
                *LAST.lock().unwrap() = msg.clone();
                return Some(msg);
            }
        }
    }
    let sync = state.space.as_ref()?;
    if live.space.is_none() {
        match Space::open(
            sync.identity.clone(),
            Some(store_dir(&live.root, &sync.identity.keys.space)),
        ) {
            Ok(s) => live.space = Some(s),
            Err(e) => return Some(format!("Couldn't open sync: {e:#}")),
        }
    }
    let space = live.space.as_mut().unwrap();
    // Keep the identity in step with the space (new keys after a device was removed).
    if let Some(s) = state.space.as_mut() {
        // Snapshot only the already-opened records before processing the inbox
        // or any transport. The owner may block a device during this exchange.
        if let Some(view) = &s.exchange_view { view.capture(space); }
        s.identity = space.id.clone();
    }
    // Peer to peer: listen with the current device list, take in what peers sent, and
    // add the devices heard on the network.
    let members: Vec<String> = space
        .members()
        .into_iter()
        .filter(|m| m.removed.is_none())
        .map(|m| m.id)
        .collect();
    // Removed by another device (Remove pressed there): the others turn it away, and what
    // it adds (a device it pairs with) doesn't count. Say so instead of failing to reach.
    let me_id = space.id.device.id.clone();
    if !members.contains(&me_id) && !LEAVING.lock().unwrap().is_some() {
        let msg = "Another of your devices removed this one, so the others turn it away. Use Stop syncing here, then pair it again.".to_string();
        if let Some(s) = state.space.as_mut() {
            if s.status.error.as_deref() != Some(msg.as_str()) {
                s.log(msg.clone());
            }
            s.status.error = Some(msg.clone());
            s.status.syncing = false;
        }
        return Some(msg);
    }
    let peers = state
        .space
        .as_ref()
        .is_some_and(|s| s.switches.peers && !s.paused);
    if peers {
        if let Some(dir) = space.dir.clone()
            && let Err(e) = super::peer::serve(&space.id, &dir, Some(members.clone()))
            && let Some(s) = state.space.as_mut()
        {
            s.log(format!("Couldn't listen for your other devices: {e:#}"));
        }
        if let Some(s) = state.space.as_mut() {
            super::routes::refresh_dns().await;
            merge_peers(s, space, &super::peer::discovered());
        }
    } else {
        super::peer::stop();
    }
    if let Some(s) = state.space.as_mut() {
        prune_peers(s, &members);
        let addresses = super::peer::port()
            .filter(|_| peers)
            .map_or_else(String::new, |p| local_peer_endpoints(p, &s.peer_dns));
        if let Err(err) = super::routes::publish(space, &addresses) {
            s.log(format!("Could not publish sync addresses: {err:#}"));
        }
        s.status.local_endpoints = addresses;
    }
    if let Some(dir) = space.dir.clone()
        && let Err(err) = super::peer::drain_inbox(&dir, space)
    {
        return Some(format!("Peer records are pending · {err:#}"));
    }
    let mut ts = match transports(state.space.as_ref().unwrap(), &members) {
        Ok(t) => t,
        Err(e) => return Some(format!("Couldn't sync: {e:#}")),
    };
    let live_enabled = state
        .space
        .as_ref()
        .is_some_and(|s| s.switches.background && !s.paused);
    WATCHERS.lock().unwrap().retain(|((base,group,device),watcher)|{
        let keep=live_enabled && group==&space.id.keys.space && device==&space.id.device.id &&
            ts.iter().any(|(_,t)|matches!(t,Transport::Hosted(c) if &c.base==base));
        if !keep {watcher.abort();}
        keep
    });
    if live_enabled {
        for (_, t) in &ts {
            if let Transport::Hosted(c) = t {
                watch(c,&space.id.device.id);
            }
        }
    }
    // Network work between rounds.
    for job in std::mem::take(&mut live.jobs) {
        let r = async {
            match &job {
                Job::Preferences{url,prefs,revision}=>{
                    Client::new(url,&space.id.keys.space,&space.id.device)?.recommend(*prefs,*revision).await
                }
                Job::Register { url, admin } => {
                    let client = Client::new(url, &space.id.keys.space, &space.id.device)?;
                    let history=state.space.as_ref().is_some_and(|s|s.links.iter().any(|link|
                        matches!(&link.place,Place::Hosted{url:u} if u==url) && link.progress.schedule.history_allowed()));
                    client.register_space(admin,history).await?;
                    if client.is_point() {
                        for id in &members {
                            if id != &me_id {client.add_device(id).await?;}
                        }
                    }
                    Ok(())
                }
                Job::Account { user, password } => {
                    let url = hosted_url(state).context("Add a server first")?;
                    Client::new(&url, &space.id.keys.space, &space.id.device)?
                        .set_account(user, password, &space.keys_for(true))
                        .await
                }
                Job::AddDevice { device } => {
                    for (_, t) in &ts {
                        if let Transport::Hosted(c) = t {
                            c.add_device(device).await?;
                        }
                    }
                    Ok(())
                }
                Job::Join { .. } => Ok(()),
            }
        }
        .await;
        let label = match &job {
            Job::Preferences{..}=>"Updating suggested check-ins",
            Job::Register { .. } => "Registering with the server",
            Job::Account { .. } => "Saving the account",
            Job::Join { .. } => "Joining",
            Job::AddDevice { .. } => "Registering the new device with the server",
        };
        let line = match r {
            Ok(()) => format!("{label}: done"),
            Err(e) => format!("{label}: {e:#}"),
        };
        if let Some(s) = state.space.as_mut() {
            s.log(line.clone());
        }
        notice = Some(line);
    }
    if let Some(sync) = state.space.as_mut() {
        for (id, urls) in sync.pending_removals.clone() {
            for url in urls {
                let result = async {
                    Client::new(&url, &space.id.keys.space, &space.id.device)?
                        .remove_device(&id).await
                }.await;
                match result {
                    Ok(()) => {
                        if let Some(pending) = sync.pending_removals.get_mut(&id) {
                            pending.remove(&url);
                        }
                    }
                    Err(e) => sync.log(format!("Device removal pending on {url}: {e:#}")),
                }
            }
        }
        sync.pending_removals.retain(|_, urls| !urls.is_empty());
    }
    if let Some(s) = state.space.as_mut() {
        s.status.syncing = true;
    }
    if let Err(e) = space.advertise_deflate() {
        return Some(format!("Could not prepare sync · {e:#}"));
    }
    let deadline = quick.then(|| tokio::time::Instant::now() + Duration::from_secs(3));
    let count=ts.len();
    if let Some(s)=state.space.as_mut(){
        let now=crate::automation::now() as u64;
        let force=s.wanted==Some(Want::Now) || LEAVING.lock().unwrap().is_some();
        select_routes(s, &mut ts, now, force);
    }
    let (received, sent, errors, away, more) = super::adapter::pass(state, space, &ts, deadline).await;
    if !ts.is_empty(){
        super::adapter::record_progress(state, received, sent, errors, away, more, ts.len());
    } else if let Some(s)=state.space.as_mut(){s.status.syncing=false;}
    if let Some(s)=state.space.as_mut(){s.status.all_checked &= ts.len()==count;}
    *ready = true;
    if received > 0 && notice.is_none() {
        notice = Some(format!("Synced {received} change{}", if received == 1 { "" } else { "s" }));
    }
    if let Some(s) = state.space.as_mut() {
        s.identity = space.id.clone();
        if peers {
            bind_peer_links(s, &ts).await;
            if merge_peers(s, space, &super::peer::discovered()) {
                super::peer::WAKE.store(true, std::sync::atomic::Ordering::Relaxed);
            }
        }
    }
    notice
}

fn hosted_url(state: &State) -> Option<String> {
    state
        .space
        .as_ref()?
        .links
        .iter()
        .find_map(|l| match &l.place {
            Place::Hosted { url } => Some(url.clone()),
            _ => None,
        })
}

/// Where projects from other devices go on this one. Checked by making the folder and
/// writing in it; chats waiting for their project are brought in next round.
pub fn projects_folder(state: &mut State, path: &str) -> Result<String> {
    let path = path.trim().trim_matches('"');
    anyhow::ensure!(!path.is_empty(), "Give a folder");
    let dir = std::path::PathBuf::from(path);
    anyhow::ensure!(dir.is_absolute(), "Give the folder's full path");
    std::fs::create_dir_all(&dir).with_context(|| format!("Couldn't make {}", dir.display()))?;
    let probe = dir.join(".spindle-write-test");
    std::fs::write(&probe, b"ok")
        .with_context(|| format!("Spindle can't write in {}", dir.display()))?;
    let _ = std::fs::remove_file(probe);
    state.preferences.projects_dir = dir.display().to_string();
    if let Some(s) = state.space.as_mut() {
        s.seen.retain(|k, _| !k.starts_with("chatview:"));
        s.wanted = Some(Want::Now);
    }
    Ok(format!(
        "Projects from your other devices go in {}",
        dir.display()
    ))
}

/// A suggested projects folder, somewhere the person can find it.
pub fn suggested_projects_folder() -> String {
    #[cfg(target_os = "android")]
    {
        "/storage/emulated/0/Documents/Spindle".into()
    }
    #[cfg(not(target_os = "android"))]
    {
        let home = std::env::var("USERPROFILE")
            .or_else(|_| std::env::var("HOME"))
            .unwrap_or_default();
        std::path::Path::new(&home)
            .join("Documents")
            .join("Spindle Projects")
            .display()
            .to_string()
    }
}

/// Set while this device says goodbye: one more round tells the others it left.
static LEAVING: Mutex<Option<Instant>> = Mutex::new(None);

/// Stop syncing on this device. Its chats, projects and settings stay here; it can start
/// again, or join another device, at any time. First, where other devices are on the list,
/// it marks itself removed and syncs once, so they stop syncing with it and drop its
/// addresses; if none can be reached it stops anyway (they can remove it themselves).
pub fn leave(state: &mut State) -> Result<String> {
    anyhow::ensure!(state.space.is_some(), "This device doesn't sync");
    let others = devices(state)
        .into_iter()
        .filter(|(_, _, me, removed)| !me && !removed)
        .count();
    if others > 0 && !state.space.as_ref().is_some_and(|s| s.links.is_empty()) {
        let sync = state.space.as_ref().unwrap();
        let mut g = LIVE.lock().unwrap();
        let live = g.get_or_insert_with(|| Live {
            root: crate::runtime::data_dir(),
            space: None,
            jobs: vec![],
            next: None,
        });
        if live.space.is_none() {
            live.space = Some(Space::open(
                sync.identity.clone(),
                Some(store_dir(&live.root, &sync.identity.keys.space)),
            )?);
        }
        if live.space.as_mut().unwrap().leave().is_ok() {
            drop(g);
            *LEAVING.lock().unwrap() = Some(Instant::now());
            let s = state.space.as_mut().unwrap();
            s.paused = false;
            s.wanted = Some(Want::Now);
            return Ok("Telling your other devices this one is leaving…".into());
        }
    }
    finish_leaving(state);
    Ok("This device no longer syncs. Its chats and settings stay here.".into())
}

/// The last step of leaving: forget the space here.
fn finish_leaving(state: &mut State) {
    for (_,watcher) in WATCHERS.lock().unwrap().drain(..) {watcher.abort();}
    *LEAVING.lock().unwrap() = None;
    super::peer::stop();
    if let Some(h) = HOST.lock().unwrap().take() {
        h.cancel();
    }
    if let Some(j) = JOIN.lock().unwrap().take() {
        j.task.abort();
    }
    *LIVE.lock().unwrap() = None;
    super::adapter::disconnect(state);
}

/// Remove a device: a new device list and new keys now, the server told next round.
pub fn remove_device(state: &mut State, device: &str) -> Result<String> {
    let sync = state.space.as_ref().context("Sync isn't set up")?;
    let mut g = LIVE.lock().unwrap();
    let live = g.get_or_insert_with(|| Live {
        root: crate::runtime::data_dir(),
        space: None,
        jobs: vec![],
        next: None,
    });
    if live.space.is_none() {
        live.space = Some(Space::open(
            sync.identity.clone(),
            Some(store_dir(&live.root, &sync.identity.keys.space)),
        )?);
    }
    let space = live.space.as_mut().unwrap();
    let name = space
        .members()
        .into_iter()
        .find(|m| m.id == device && m.removed.is_none())
        .map(|m| m.name)
        .context("No such device")?;
    space.remove_member(device)?;
    let id = space.id.clone();
    let members: Vec<String> = space.members().into_iter()
        .filter(|m| m.removed.is_none()).map(|m| m.id).collect();
    drop(g);
    let s = state.space.as_mut().unwrap();
    s.identity = id;
    let urls = s.links.iter().filter_map(|link| match &link.place {
        Place::Hosted { url } => Some(url.clone()),
        _ => None,
    }).collect();
    s.pending_removals.insert(device.to_owned(), urls);
    prune_peers(s, &members);
    s.wanted = Some(Want::Now);
    Ok(format!(
        "Removed {name}. It keeps what it already had, but gets nothing new."
    ))
}

/// The devices in the space: (id, name, is this device, removed).
pub fn devices(state: &State) -> Vec<(String, String, bool, bool)> {
    let Some(sync) = state.space.as_ref() else {
        return vec![];
    };
    if let Some(view) = &sync.exchange_view {
        return device_rows(&sync.identity, view.members.get().cloned().unwrap_or_default());
    }
    devices_for(&sync.identity).unwrap_or_default()
}

pub(super) fn devices_for(identity: &Identity) -> Result<Vec<(String, String, bool, bool)>> {
    let cached = LIVE.lock().unwrap().as_ref().and_then(|l| l.space.as_ref())
        .filter(|s| s.id.keys.space == identity.keys.space)
        .map(Space::members);
    let list = match cached {
        Some(members) => members,
        None => Space::open(
            identity.clone(),
            Some(store_dir(
                &crate::runtime::data_dir(),
                &identity.keys.space,
            )),
        )?.members(),
    };
    Ok(device_rows(identity, list))
}

fn device_rows(identity: &Identity, list: Vec<super::core::Member>) -> Vec<(String, String, bool, bool)> {
    list.into_iter()
        .map(|m| {
            let me = m.id == identity.device.id;
            (m.id, m.name, me, m.removed.is_some())
        })
        .collect()
}

pub fn set_device_rule(state: &mut State, id: &str, option: &str, on: bool) -> Result<String> {
    anyhow::ensure!(devices(state).iter().any(|(device, _, me, removed)| device == id && !me && !removed), "Choose a paired device");
    let sync = state.space.as_mut().context("Set up sync first")?;
    let mut baseline = std::collections::BTreeSet::new();
    if sync.device_rules.is_empty() && !on && let Some(view) = &sync.exchange_view {
        // Disk may already contain newly downloaded records, which must respect
        // the new rule. Only previously visible records are grandfathered.
        baseline = view.baseline.get().context("The device list is still loading")?.baseline();
    } else if sync.device_rules.is_empty() && !on {
        let guard = LIVE.lock().unwrap();
        if let Some(space) = guard.as_ref().and_then(|live| live.space.as_ref()) {
            baseline.extend(space.store.bodies.keys().cloned());
        } else {
            let data = crate::runtime::data_dir();
            let space = Space::open(sync.identity.clone(), Some(store_dir(&data, &sync.identity.keys.space)))?;
            baseline.extend(space.store.bodies.keys().cloned());
        }
    }
    sync.set_device_rule(id, option, on, baseline)?;
    Ok("Device permissions saved".into())
}

/// Add a device after pairing (the new device's entry, with its keys already handed over).
pub fn add_device(state: &mut State, member: super::core::Member) -> Result<()> {
    let sync = state.space.as_ref().context("Sync isn't set up")?;
    let mut g = LIVE.lock().unwrap();
    let live = g.get_or_insert_with(|| Live {
        root: crate::runtime::data_dir(),
        space: None,
        jobs: vec![],
        next: None,
    });
    if live.space.is_none() {
        live.space = Some(Space::open(
            sync.identity.clone(),
            Some(store_dir(&live.root, &sync.identity.keys.space)),
        )?);
    }
    live.space.as_mut().unwrap().add_member(member)?;
    live.next = None;
    Ok(())
}

/// The records this device has, for handing to a new device during pairing.
pub fn records(state: &State) -> Vec<Vec<u8>> {
    let Some(sync) = state.space.as_ref() else {
        return vec![];
    };
    let g = LIVE.lock().unwrap();
    let from = |s: &Space| {
        s.store
            .records
            .values()
            .filter_map(|e| e.bytes().ok())
            .collect()
    };
    match g.as_ref().and_then(|l| l.space.as_ref()) {
        Some(s) => from(s),
        None => Space::open(
            sync.identity.clone(),
            Some(store_dir(
                &crate::runtime::data_dir(),
                &sync.identity.keys.space,
            )),
        )
        .map(|s| from(&s))
        .unwrap_or_default(),
    }
}

/// Read a sync-on/off word.
pub fn on_off(word: &str) -> Result<Option<bool>> {
    Ok(match word {
        "on" | "yes" | "true" => Some(true),
        "off" | "no" | "false" => Some(false),
        "global" | "default" | "inherit" => None,
        _ => anyhow::bail!("Use on, off or global"),
    })
}

pub fn folder_link(path: &Path) -> Result<Place> {
    let path = path
        .canonicalize()
        .with_context(|| format!("{} doesn't exist", path.display()))?;
    anyhow::ensure!(path.is_dir(), "Choose a folder");
    Ok(Place::Folder { path })
}

// ------------------------------------------------------------------ pairing

struct Joining {
    number: Arc<Mutex<Option<u32>>>,
    task: tokio::task::JoinHandle<Result<(super::pair::Joined, Device, Option<String>)>>,
}

static HOST: Mutex<Option<super::pair::Host>> = Mutex::new(None);
static JOIN: Mutex<Option<Joining>> = Mutex::new(None);

use std::sync::Arc;

/// Start adding a device: returns the QR code, the link and the typed code.
pub fn pair_start(state: &State, short: bool) -> Result<String> {
    let sync = state.space.as_ref().context("Set up sync first")?;
    let relay = hosted_url(state).filter(|url| !url.ends_with("/index.php") || (!short &&
        sync.links.iter().any(|l| matches!(&l.place,Place::Hosted{url:u} if u==url) &&
            l.progress.schedule.owner==sync.identity.device.id)));
    let point=relay.as_ref().filter(|url|url.ends_with("/index.php"))
        .map(|url|Client::new(url,&sync.identity.keys.space,&sync.identity.device)).transpose()?;
    // Only servers travel with the keys: folders are paths on this device.
    let mut links: Vec<String> = sync
        .links
        .iter()
        .filter_map(|l| match &l.place {
            Place::Hosted { url } => Some(url.clone()),
            _ => None,
        })
        .chain(
            super::peer::port()
                .map(|port| local_peer_endpoints(port, &sync.peer_dns))
                .filter(|list| !list.is_empty())
                .map(|list| format!("peer:{list}")),
        )
        .collect();
    for l in &sync.links {
        if let Place::Hosted{url}=&l.place {
            links.push(format!("prefs:{}",serde_json::to_string(&(url,l.progress.schedule.prefs,l.progress.schedule.mode,&l.progress.schedule.owner))?));
        }
    }
    let mut welcome=records(state);
    if point.is_some() {
        welcome.retain(|r|super::core::Envelope::parse(r).is_ok_and(|e| matches!(e.kind,super::core::Kind::Devices|super::core::Kind::Keys)));
    }
    let host = super::pair::start(
        sync.identity.keys.clone(),
        serde_json::json!(links),
        welcome,
        relay,
        true,
        short,
        &sync.peer_dns,
        point,
    )?;
    let v = host.view.lock().unwrap().clone();
    if let Some(old) = HOST.lock().unwrap().replace(host) {
        old.cancel();
    }
    Ok(format!(
        "On the new device, scan this code with Spindle, or run `spindle sync join` with the link or the typed code.\n\n{}\nLink: {}\nCode: {}\n\nThe new device then shows a number from 1 to 100: type it here with /sync pair NUMBER.",
        super::pair::qr_text(&v.link).unwrap_or_default(),
        v.link,
        v.typed
    ))
}

/// What the existing device's pairing shows now.
pub fn pair_view() -> Option<super::pair::HostView> {
    HOST.lock()
        .unwrap()
        .as_ref()
        .map(|h| h.view.lock().unwrap().clone())
}

/// The number typed from the new device's screen, or `None` to cancel.
pub fn pair_answer(number: Option<u32>) -> Result<String> {
    let mut g = HOST.lock().unwrap();
    let h = g.as_mut().context("No pairing in progress")?;
    let Some(n) = number else {
        h.answer(None);
        g.take().map(|h| h.cancel());
        return Ok("Pairing cancelled".into());
    };
    anyhow::ensure!(
        h.view.lock().unwrap().asking,
        "The new device hasn't connected yet; type the number once it shows one"
    );
    h.answer(Some(n));
    Ok(format!("Checking {n}…"))
}

/// Join from the new device with a link, or a typed code and where to connect.
pub fn join_start(state: &State, input: &str, place: Option<&str>, name: &str) -> Result<String> {
    // A device that syncs only with itself so far may join another device's space instead;
    // its own chats and settings go along.
    anyhow::ensure!(
        state.space.is_none() || devices(state).iter().filter(|(_, _, _, removed)| !removed).count() <= 1,
        "This device already syncs with other devices"
    );
    let invite = super::pair::Invite::parse(input, place)?;
    let device = Device::generate(name)?;
    let number = Arc::new(Mutex::new(None));
    let d2 = number.clone();
    let relay = invite.relay.clone();
    let task = tokio::spawn(async move {
        let joined = super::pair::join(&invite, &device, true, move |n| {
            *d2.lock().unwrap() = Some(n)
        })
        .await?;
        Ok((joined, device, relay))
    });
    *JOIN.lock().unwrap() = Some(Joining { number, task });
    Ok(
        "Connecting… this device will show a number (/sync status); type it on the other device."
            .into(),
    )
}

/// The number the new device shows while joining.
pub fn join_number() -> Option<u32> {
    JOIN.lock()
        .unwrap()
        .as_ref()
        .and_then(|j| *j.number.lock().unwrap())
}

/// Finish pairing on either side when it's done. Returns a notice.
pub async fn pair_poll(state: &mut State) -> Option<String> {
    // The existing device: add the new one.
    let done = HOST
        .lock()
        .unwrap()
        .as_ref()
        .and_then(|h| h.view.lock().unwrap().done.clone());
    if let Some(result) = done {
        HOST.lock().unwrap().take();
        return Some(match result {
            Ok(member) => {
                let id = member.id.clone();
                let name = member.name.clone();
                match add_device(state, member) {
                    Ok(()) => {
                        queue(Job::AddDevice { device: id });
                        want(state, Want::Now);
                        format!("Added {name}")
                    }
                    Err(e) => format!("Couldn't add the device: {e:#}"),
                }
            }
            Err(e) => format!("Pairing: {e}"),
        });
    }
    // The new device: take the keys and records.
    let finished = JOIN
        .lock()
        .unwrap()
        .as_ref()
        .is_some_and(|j| j.task.is_finished());
    if finished {
        let j = JOIN.lock().unwrap().take()?;
        let result = j
            .task
            .await
            .map_err(|e| anyhow::anyhow!("{e}"))
            .and_then(|r| r);
        return Some(match result {
            Ok((joined, device, relay)) => {
                let identity = Identity {
                    secrets: !joined.keys.secrets.is_empty(),
                    keys: joined.keys,
                    device,
                };
                let given: Vec<&str> = joined
                    .links
                    .as_array()
                    .into_iter()
                    .flatten()
                    .filter_map(|u| u.as_str())
                    .collect();
                let mut links: Vec<Place> = given
                    .iter()
                    .find(|u| !u.starts_with("peer:") && !u.starts_with("prefs:"))
                    .map(|u| Place::Hosted {
                        url: (*u).to_owned(),
                    })
                    .or(relay.map(|url| Place::Hosted { url }))
                    .into_iter()
                    .collect();
                // The device it paired with, directly on the network.
                links.extend(given.iter().filter_map(|u| {
                    u.strip_prefix("peer:").map(|a| Place::Peer {
                        device: None,
                        addr: a.to_owned(),
                    })
                }));
                match adopt(state, identity, links) {
                    Ok(()) => {
                        if let Some(s)=state.space.as_mut(){
                            for entry in &given {
                                if let Some(raw)=entry.strip_prefix("prefs:") &&
                                    let Ok((url,prefs,mode,owner))=serde_json::from_str::<(String,super::checkins::Preferences,super::checkins::Mode,String)>(raw) &&
                                    let Some(link)=s.links.iter_mut().find(|l|matches!(&l.place,Place::Hosted{url:u} if *u==url)) {
                                    link.progress.schedule.suggest(prefs);
                                    link.progress.schedule.mode=mode;
                                    link.progress.schedule.owner=owner;
                                }
                            }
                        }
                        let mut g = LIVE.lock().unwrap();
                        if let Some(space) = g.as_mut().and_then(|l| l.space.as_mut()) {
                            let _ = space.receive(joined.records);
                            if let Ok(me) = space.member_entry() {
                                let _ = space.publish_self(me);
                            }
                        }
                        "Joined. Syncing…".into()
                    }
                    Err(e) => format!("Couldn't join: {e:#}"),
                }
            }
            Err(e) => {
                let msg = format!("Couldn't join: {e:#}");
                *LAST.lock().unwrap() = msg.clone();
                msg
            }
        });
    }
    None
}

/// The CLI can be called from the engine runtime. The UI starts its own worker directly.
pub fn check(state: &State) -> String {
    let Some(sync) = &state.space else {
        return "Sync isn't set up on this device.".into();
    };
    let check = super::diagnostics::Check::new(sync);
    std::thread::spawn(move || check.run().to_string())
        .join()
        .unwrap_or_else(|_| "The connection check stopped unexpectedly.".into())
}

/// Windows: what the firewall does with Spindle, and which kind of network this is (a
/// "Public" network blocks other devices from reaching it unless a rule allows it).
#[cfg(windows)]
pub fn firewall_report() -> String {
    let exe = std::env::current_exe()
        .map(|p| p.display().to_string())
        .unwrap_or_default();
    let script = format!(
        "$ErrorActionPreference='Stop';\
         try {{ Get-NetConnectionProfile | ForEach-Object {{ 'Network: ' + $_.Name + ' (' + $_.InterfaceAlias + ') is ' + $_.NetworkCategory }} }} catch {{ 'Windows network profile unavailable: ' + $_.Exception.Message }};\
         try {{ $rules = Get-NetFirewallApplicationFilter | Where-Object {{ $_.Program -ieq '{}' }} | Get-NetFirewallRule;\
         if (-not $rules) {{ 'Firewall: no application-specific rule found for Spindle' }};\
         $rules | ForEach-Object {{ 'Firewall rule: ' + $_.DisplayName + ' · ' + $_.Direction + ' ' + $_.Action + ' · profiles ' + $_.Profile + ' · enabled ' + $_.Enabled }} }} catch {{ 'Firewall rules unavailable: ' + $_.Exception.Message }}",
        exe.replace('\'', "''")
    );
    std::thread::spawn(move || {
        let rt = tokio::runtime::Builder::new_current_thread().enable_all().build()?;
        rt.block_on(async {
            let mut cmd = tokio::process::Command::new("powershell.exe");
            cmd.args(["-NoProfile", "-NonInteractive", "-Command", &script])
                .creation_flags(0x0800_0000).kill_on_drop(true);
            let o = tokio::time::timeout(Duration::from_secs(8), cmd.output()).await??;
            anyhow::ensure!(o.status.success(), "{}", String::from_utf8_lossy(&o.stderr).trim());
            Ok::<_, anyhow::Error>(format!("Program: {exe}\n{}", String::from_utf8_lossy(&o.stdout).trim_end()))
        })
    }).join().unwrap_or_else(|_| Err(anyhow::anyhow!("Windows check stopped")))
      .unwrap_or_else(|e| format!("Windows firewall details unavailable: {e}"))
}

/// Windows: allow this Spindle through the firewall for your other devices (asks Windows
/// for permission). The connection is still only accepted from your own devices.
#[cfg(windows)]
pub fn allow_firewall() -> Result<String> {
    use std::os::windows::process::CommandExt;
    let exe = std::env::current_exe()?.display().to_string().replace('\'', "''");
    let inner = format!(
        "Remove-NetFirewallRule -DisplayName 'Spindle sync' -ErrorAction SilentlyContinue;\
         New-NetFirewallRule -DisplayName 'Spindle sync' -Direction Inbound -Action Allow -Program '{exe}' -Protocol TCP -Profile Any | Out-Null;\
         New-NetFirewallRule -DisplayName 'Spindle sync' -Direction Inbound -Action Allow -Program '{exe}' -Protocol UDP -LocalPort {} -Profile Any | Out-Null;\
         Get-NetFirewallApplicationFilter | Where-Object {{ $_.Program -ieq '{exe}' }} | Get-NetFirewallRule | Where-Object {{ $_.Action -eq 'Block' }} | Disable-NetFirewallRule",
        super::peer::BEACON_PORT
    );
    // Encoded, so nothing in it is read twice by the outer PowerShell.
    let utf16: Vec<u8> = inner.encode_utf16().flat_map(|c| c.to_le_bytes()).collect();
    let outer = format!(
        "Start-Process powershell.exe -Verb RunAs -Wait -WindowStyle Hidden -ArgumentList '-NoProfile','-EncodedCommand','{}'",
        {
            use base64::Engine;
            base64::engine::general_purpose::STANDARD.encode(utf16)
        }
    );
    let o = std::process::Command::new("powershell.exe")
        .args(["-NoProfile", "-NonInteractive", "-Command", &outer])
        .creation_flags(0x0800_0000)
        .output()?;
    anyhow::ensure!(
        o.status.success(),
        "Windows didn't allow it: {}",
        String::from_utf8_lossy(&o.stderr).trim()
    );
    Ok(format!("Done.\n{}", firewall_report()))
}
