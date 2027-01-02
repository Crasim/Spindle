//! Sync and branches are read-only at the source. Only an explicit local
//! experimental send can invoke a native harness to continue its own session.
use crate::{automation::now, state::State};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
    time::Duration,
};
use tokio::time::Instant;
use std::path::{Path, PathBuf};
#[cfg(not(target_os = "android"))]
pub(crate) mod native;
#[cfg(not(target_os = "android"))]
mod reader;
#[cfg(not(target_os = "android"))]
pub(crate) async fn preview_imports(ids: &BTreeSet<String>, previous: Option<Arc<Index>>) -> Result<Index> {
    reader::imported_project(ids, previous).await
}
mod sharing;
pub(crate) mod follow;
pub(crate) mod timeline;
pub(crate) mod handoff;
pub use sharing::{publish, receive};
#[cfg(test)]
mod tests;

pub const SOURCES: [(&str, &str); 4] = [
    ("codex", "Codex"),
    ("claude-code", "Claude Code"),
    ("opencode", "OpenCode"),
    ("hermes", "Hermes"),
];
pub const SYNC_ALL_SOURCES: [&str; 3] = ["codex", "claude-code", "opencode"];

/// Bind consent to the pool and device shown when the user made the choice.
pub fn sync_scope(sync: &crate::sync::adapter::SyncState) -> String {
    format!("{}:{}", sync.identity.keys.space, sync.identity.device.id)
}
pub fn label(kind: &str) -> &'static str {
    SOURCES
        .iter()
        .find(|(k, _)| *k == kind)
        .map_or("Unknown", |(_, v)| *v)
}

#[derive(Clone, Serialize, Deserialize, Debug, PartialEq)]
pub struct Line {
    pub role: String,
    pub content: String,
}
/// Display-only results from Spindle MCP workers and Claude Agent/Task calls.
/// Excluded from branches, prompts, revision hashes and shared histories.
#[derive(Clone, Deserialize)]
pub struct Delegate {
    pub model: String,
    pub task: String,
    pub answer: String,
    pub failed: bool,
    #[serde(default)]
    pub at: usize,
    #[serde(default)]
    pub native_agent: bool,
}

#[derive(Clone, Deserialize)]
pub struct ClaudeActivity {
    pub at: usize,
    pub tools: usize,
    pub posts: Vec<String>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Session {
    pub key: String,
    pub kind: String,
    pub sid: String,
    pub title: String,
    pub project: String,
    pub folder: String,
    pub updated: i64,
    pub model: String,
    pub archived: bool,
    /// Non-reversible grouping key for multiple sessions of a single request.
    pub family: String,
    /// Local navigation metadata only. Never a native send or sharing target.
    pub timeline: String,
    pub parent: String,
    pub relation: String,
    pub fid: String,
    pub stamp: String,
    pub revision: String,
    #[serde(skip_serializing)]
    pub lines: Arc<Vec<Line>>,
    #[serde(skip_serializing)]
    pub delegates: Option<Arc<Vec<Delegate>>>,
    #[serde(skip_serializing)]
    pub activity: Arc<Vec<ClaudeActivity>>,
    /// Local Codex fork prefix. Never include parent contents in a child share.
    #[serde(skip_serializing)]
    pub inherited: Arc<Vec<Line>>,
    #[serde(skip_serializing)]
    pub inherited_jobs: usize,
    #[serde(skip_serializing)]
    pub history_gap: bool,
    /// Display-only recovery of a damaged Claude project session.
    pub recovered: bool,
    pub unavailable: bool,
    /// A complete prefix of an actively growing local transcript.
    #[serde(skip_serializing)]
    pub catching_up: bool,
    #[serde(skip)]
    pub read_at: i64,
    #[serde(skip)]
    pub host: String,
}
#[derive(Clone, Default, Deserialize)]
#[serde(default)]
pub struct Index {
    pub entries: BTreeMap<String, Session>,
    pub timeline: Option<Arc<timeline::Project>>,
    pub errors: BTreeMap<String, String>,
    pub skipped: usize,
    pub remaining: usize,
    #[serde(skip)]
    focused: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Library {
    pub enabled: BTreeSet<String>,
    /// Local opt-ins bind a chat to its exact original session. Only the
    /// appended user/assistant messages participate in normal chat sync.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub followed: BTreeMap<u64, String>,
    #[serde(skip)]
    pub follow_status: BTreeMap<u64, follow::Status>,
    /// Local navigation only. Source labels are never opened as filesystem paths.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub project_links: BTreeMap<String, ProjectLink>,
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    handoffs: BTreeMap<String, handoff::Receipt>,
    #[serde(skip)]
    pub inspecting: Option<String>,
    /// Local opt-ins only. Absent on upgrade, never published to the pool.
    pub connected_send: BTreeSet<String>,
    /// Each explicit share belongs only to the original device in that pool.
    pub shares: BTreeMap<String, String>,
    /// Separate from individual shares and native send permissions.
    pub sync_all: BTreeMap<String, String>,
    /// Revisions already in this device's signed manifest, for releasing cached text.
    #[serde(skip)]
    published: Arc<BTreeMap<String, String>>,
    /// Local navigation only. Refreshing the source never edits a working branch.
    pub branches: BTreeMap<String, (u64, String)>,
    #[serde(skip)]
    pub index: Arc<Index>,
    #[serde(skip)]
    pub peers: Arc<BTreeMap<String, Session>>,
    #[serde(skip)]
    pub checked: i64,
    #[serde(skip)]
    pub scanning: bool,
    #[serde(skip)]
    pub branching: bool,
    #[serde(skip)]
    pub sending: Option<String>,
    #[serde(skip)]
    pub feedback: Option<(String, bool, String)>,
    #[serde(skip)]
    pub completed: u64,
    #[serde(skip)]
    pub error: Option<String>,
    #[serde(skip)]
    pub branched: Option<(String, u64)>,
}
#[derive(Clone, Serialize, Deserialize)]
pub struct ProjectLink {
    pub name: String,
    pub path: PathBuf,
}

impl Session {
    pub fn folder_key(&self) -> Option<String> {
        if !self.host.is_empty() || self.folder.trim().is_empty() {
            return None;
        }
        let mut folder = self.folder.clone();
        if cfg!(windows) && folder.as_bytes().get(1) == Some(&b':') {
            folder = folder.replace('\\', "/");
            folder.make_ascii_lowercase();
        }
        while folder.len() > 1 && folder.ends_with('/') && !folder.ends_with(":/") {
            folder.pop();
        }
        Some(folder)
    }
}

impl Library {
    pub fn linked_project(&self, row: &Session) -> Option<&ProjectLink> {
        if self.project_links.is_empty() { return None; }
        self.project_links.get(&row.folder_key()?)
    }

    pub fn forget_project(&mut self, path: &Path) {
        self.project_links.retain(|_, target| target.path != path);
    }

    fn link_project(&mut self, folder: String, path: Option<PathBuf>) -> Result<()> {
        if let Some(path) = path {
            ensure!(
                self.index.entries.values().any(|s| s.folder_key().as_ref() == Some(&folder)),
                "This local folder is no longer in Connected chats. Refresh and try again."
            );
            let project = crate::projects::existing(&path)?.context("Open a Spindle project first.")?;
            ensure!(project.path == path, "The project location changed. Reopen it first.");
            self.project_links.insert(folder, ProjectLink { name: project.name, path });
        } else {
            self.project_links.remove(&folder);
        }
        Ok(())
    }
    pub fn syncs_all(&self, kind: &str, scope: &str) -> bool {
        SYNC_ALL_SOURCES.contains(&kind)
            && self.enabled.contains(kind)
            && self.sync_all.get(kind).is_some_and(|saved| saved == scope)
    }
    fn scan_config(&self, sync: Option<&crate::sync::adapter::SyncState>) -> Self {
        let mut config = self.clone();
        let scope = sync.map(sync_scope);
        config
            .sync_all
            .retain(|kind, _| scope.as_ref().is_some_and(|id| self.syncs_all(kind, id)));
        config
    }
    pub fn permits_send(&self, key: &str) -> bool {
        !cfg!(target_os = "android")
            && self.index.entries.get(key).is_some_and(|s| {
                s.key == key
                    && s.host.is_empty()
                    && !s.archived
                    && !s.unavailable
                    && !s.catching_up
                    && !s.lines.is_empty()
                    && !s.revision.is_empty()
                    && self.enabled.contains(&s.kind)
                    && self.connected_send.contains(&s.kind)
            })
    }
    pub fn session(&self, key: &str) -> Option<&Session> {
        self.index.entries.get(key).or_else(|| self.peers.get(key))
    }
    fn current(&self, key: &str, rev: &str) -> Result<&Session> {
        let item = self.session(key).context("Session no longer available")?;
        ensure!(
            !item.unavailable && !item.catching_up && !item.lines.is_empty() && !rev.is_empty() && item.revision == rev,
            "Conversation changed. Review the latest messages first."
        );
        Ok(item)
    }
}

// Commands carry only an unguessable one-use ticket through the UI channel.
// Local reads and sharing choices come from the desktop UI.
pub enum Action {
    ThreadMap(timeline::routes::Routes),
    Inspect(Option<String>),
    Handoff(handoff::Preview, String),
    LinkProject(String, Option<PathBuf>),
    Source(String, bool),
    ConnectedSend(String, bool),
    Send(String, String, String),
    Stop,
    Open(String),
    Locate(String, String),
    Follow(u64, bool),
    Refresh,
    Share(String, String, bool),
    SyncAll(String, String, bool),
    Branch(String, String),
}
static ACTIONS: std::sync::Mutex<Vec<(String, Action)>> = std::sync::Mutex::new(Vec::new());
pub fn issue(tx: &tokio::sync::mpsc::UnboundedSender<String>, action: Action) {
    if let Ok(ticket) = crate::providers::Provider::new_id() {
        let mut q = ACTIONS.lock().unwrap();
        if q.len() >= 32 {
            q.remove(0);
        }
        let _ = tx.send(format!("/library {ticket}"));
        q.push((ticket, action));
    }
}
fn take(ticket: &str) -> Result<Action> {
    let mut q = ACTIONS.lock().unwrap();
    let at = q
        .iter()
        .position(|(k, _)| k == ticket)
        .context("Use Connected chats in the sidebar")?;
    Ok(q.remove(at).1)
}
fn branch(state: &mut State, key: &str, model: String) -> Result<()> {
    let item = state
        .libraries
        .session(key)
        .context("The source conversation is no longer available.")?;
    ensure!(
        !item.unavailable && !item.catching_up && !item.lines.is_empty() && !item.revision.is_empty(),
        "Waiting for a complete conversation. No branch was created."
    );
    let rev = item.revision.clone();
    ensure!(
        !model.is_empty() && model.len() <= 1024 && !model.chars().any(char::is_control),
        "Choose a Spindle model"
    );
    let messages = item
        .lines
        .iter()
        .filter_map(|l| crate::conversation_import::message(&l.role, l.content.clone()))
        .collect();
    let mut chat = crate::conversation_import::conversation(Some(&item.title), messages)
        .context("No visible user messages")?;
    // Never inherit project paths, native permissions, tool events or file references.
    chat.thread.title = format!("{} · branch", chat.thread.title);
    // Independent working copies must not be collapsed as duplicate imports.
    // Keep the source kind, never the session ID or the remote lookup key.
    chat.thread.imported_from = Some(format!(
        "branch-{}:{}", item.kind, crate::providers::Provider::new_id()?
    ));
    chat.thread.model = model;
    let id = state
        .serial
        .max(state.chat_id)
        .max(state.chats.keys().copied().max().unwrap_or_default())
        .checked_add(1)
        .context("Chat IDs exhausted")?;
    state.serial = id;
    state.chats.insert(id, chat);
    state.switch_chat(Some(id))?;
    state.libraries.branches.insert(key.into(), (id, rev));
    state.libraries.branched = Some((key.into(), id));
    Ok(())
}

struct PendingBranch {
    key: String,
    model: String,
    previous_chat: u64,
}

pub struct Controller {
    selected: String,
    locate: Option<(String, String)>,
    catalog_due: Instant,
    refresh_selected: bool,
    delivery: Option<handoff::Delivery>,
    pending: Option<PendingBranch>,
    next: Instant,
    job: Option<tokio::task::JoinHandle<Result<Index>>>,
    fast_until: Instant,
}
impl Default for Controller {
    fn default() -> Self {
        Self {
            selected: String::new(),
            locate: None,
            catalog_due: Instant::now(),
            refresh_selected: false,
            delivery: None,
            pending: None,
            next: Instant::now(),
            job: None,
            fast_until: Instant::now(),
        }
    }
}
impl Drop for Controller {
    fn drop(&mut self) {
        if let Some(job) = self.job.take() {
            job.abort();
        }
    }
}
impl Controller {
    fn cancel(&mut self, lib: &mut Library) {
        self.locate = None;
        self.delivery = None;
        self.refresh_selected = false;
        if let Some(job) = self.job.take() {
            job.abort();
        }
        lib.scanning = false;
        self.pending = None;
        lib.branching = false;
        if let Some(key) = lib.sending.take() {
            lib.completed = lib.completed.wrapping_add(1);
            lib.feedback = Some((
                key,
                false,
                "Stopped waiting. Check the original session before resending.".into(),
            ));
        }
    }
    pub fn command(
        &mut self,
        state: &mut State,
        ticket: &str,
        models: &[String],
    ) -> Result<String> {
        let action = take(ticket)?;
        state.libraries.error = None;
        let result = self.apply(state, action, models);
        if let Err(e) = &result {
            state.libraries.error = Some(e.to_string());
        }
        result.map(|()| String::new())
    }
    fn apply(&mut self, state: &mut State, action: Action, models: &[String]) -> Result<()> {
        if let Action::Follow(id, on) = action {
            let origin = state.thread_data(id)
                .and_then(|(thread, _)| thread.imported_from.clone())
                .context("This saved import is no longer available.")?;
            let (kind, sid) = origin.split_once(':').context("No original session ID.")?;
            ensure!(!cfg!(target_os="android") && !sid.is_empty()
                && SOURCES.iter().any(|(k, _)| *k == kind), "Choose an imported local conversation.");
            if on {
                state.libraries.followed.insert(id, origin);
            } else {
                state.libraries.followed.remove(&id);
            }
            state.libraries.follow_status.remove(&id);
            return Ok(());
        }
        let (action,delivery)=match action {
            Action::Handoff(preview,prompt)=>{
                let (action,receipt)=preview.validate(state,&prompt)?;
                (action,Some(receipt))
            }
            other=>(other,None),
        };
        let lib = &mut state.libraries;
        match action {
            Action::Handoff(..) | Action::Follow(..)=>unreachable!(),
            Action::ThreadMap(routes) => {
                if timeline::routes::apply(state, &routes) > 0 {
                    crate::sync::live::want(state, crate::sync::adapter::Want::Activity);
                }
            }
            Action::Inspect(key)=>{
                ensure!(lib.sending.is_none() && !lib.branching,"Another connected action is in progress.");
                if let Some(k)=&key {
                    let s=lib.index.entries.get(k).context("Choose a local session.")?;
                    ensure!(lib.connected_send.contains(&s.kind) && lib.enabled.contains(&s.kind)
                        && s.host.is_empty() && !s.archived,"Enable connected send for the destination.");
                }
                self.cancel(lib);
                lib.inspecting=key;
            }
            Action::LinkProject(folder, path) => lib.link_project(folder, path)?,
            Action::ConnectedSend(kind, on) => {
                ensure!(
                    !cfg!(target_os = "android")
                        && SOURCES.iter().any(|(k, _)| *k == kind)
                        && lib.enabled.contains(&kind),
                    "Connect the local library first."
                );
                if on {
                    lib.connected_send.insert(kind);
                } else {
                    lib.connected_send.remove(&kind);
                    if lib
                        .sending
                        .as_ref()
                        .and_then(|key| lib.index.entries.get(key))
                        .is_some_and(|s| s.kind == kind)
                    {
                        self.cancel(lib);
                    }
                }
            }
            Action::Stop => {
                if lib.sending.is_some() {
                    self.cancel(lib);
                }
            }
            Action::Send(key, rev, text) => {
                #[cfg(target_os = "android")]
                {
                    let _ = (key, rev, text,delivery);
                    anyhow::bail!("Send from the source computer.");
                }
                #[cfg(not(target_os = "android"))]
                {
                    ensure!(
                        lib.sending.is_none() && !lib.branching,
                        "Another connected chat action is in progress."
                    );
                    ensure!(
                        lib.permits_send(&key),
                        "Connected send is disabled or unavailable for this conversation."
                    );
                    let s = lib.current(&key, &rev)?.clone();
                    let policy = state.preferences.privacy.scoped(None, (!s.folder.is_empty()).then(||std::path::Path::new(&s.folder)), Some(&s.kind));
                    let text = if policy.outbound { policy.checked_text(&text)?.into_owned() } else { text };
                    ensure!(
                        s.kind != "codex"
                            || (!state.development_only && state.household_reserve == 0),
                        "Connected send to Codex cannot enforce your account protections. Branch in Spindle instead."
                    );
                    ensure!(
                        !text.trim().is_empty() && text.len() <= 256 * 1024,
                        "Enter a message of up to 256 KiB."
                    );
                    self.cancel(lib);
                    self.selected = key.clone();
                    lib.sending = Some(key);
                    lib.feedback = None;
                    lib.inspecting=None;
                    self.delivery=delivery;
                    let check=self.delivery.as_ref().and_then(|d|d.check.clone());
                    let config = lib.scan_config(state.space.as_ref());
                    self.job = Some(tokio::spawn(async move {
                        if let Some((key,rev))=check {
                            let fresh=reader::scan(&config,&key,true).await?;
                            ensure!(fresh.entries.get(&key).is_some_and(|s|!s.unavailable && !s.catching_up && s.revision==rev),
                                "The handoff source changed. Review the latest messages first.");
                        }
                        native::resume(config, s, text).await
                    }));
                }
            }
            Action::Source(kind, on) => {
                self.catalog_due = Instant::now();
                ensure!(
                    SOURCES.iter().any(|(k, _)| *k == kind) && !cfg!(target_os = "android"),
                    "Unknown desktop library"
                );

                ensure!(
                    lib.sending.is_none(),
                    "Stop the connected send before changing libraries."
                );
                self.cancel(lib);
                if on {
                    lib.enabled.insert(kind);
                } else {
                    lib.connected_send.remove(&kind);
                    lib.sync_all.remove(&kind);
                    lib.enabled.remove(&kind);
                    lib.followed.retain(|_, id| !id.starts_with(&format!("{kind}:")));
                    lib.shares
                        .retain(|key, _| !key.starts_with(&format!("{kind}:")));
                    let mut index = Index::default();
                    index.entries.extend(
                        lib.index
                            .entries
                            .iter()
                            .filter(|(_, s)| s.kind != kind)
                            .map(|(k, s)| (k.clone(), s.clone())),
                    );
                    lib.index = Arc::new(index);
                    crate::sync::live::want(state, crate::sync::adapter::Want::Activity);
                }
            }
            Action::SyncAll(kind, scope, on) => {
                ensure!(
                    !cfg!(target_os = "android")
                        && SYNC_ALL_SOURCES.contains(&kind.as_str())
                        && lib.enabled.contains(&kind),
                    "Connect Codex, Claude Code or OpenCode on this computer first."
                );
                let sync = state.space.as_ref().context("Set up a sync pool first.")?;
                ensure!(
                    scope == sync_scope(sync),
                    "The sync pool changed. Review the sharing choice again."
                );
                if on {
                    lib.sync_all.insert(kind, scope);
                } else {
                    lib.sync_all.remove(&kind);
                }
                crate::sync::live::want(state, crate::sync::adapter::Want::Activity);
            }
            Action::Share(key, rev, on) => {
                let owner = &state
                    .space
                    .as_ref()
                    .context("Pair a device first")?
                    .identity
                    .device
                    .id;
                if on {
                    let item = lib.current(&key, &rev)?;
                    ensure!(
                        item.host.is_empty() && lib.enabled.contains(&item.kind),
                        "Only the source device can share this thread"
                    );
                    ensure!(
                        serde_json::to_vec(&*item.lines)?.len() <= sharing::MAX_BYTES,
                        "This conversation is too large to share"
                    );
                    lib.shares
                        .insert(format!("{}:{key}", item.kind), owner.clone());
                } else {
                    lib.shares.retain(|id, _| !id.ends_with(&format!(":{key}")));
                }
            }
            Action::Branch(key, model) => {
                ensure!(
                    lib.sending.is_none(),
                    "Wait for the connected send to finish."
                );
                ensure!(!lib.branching, "Already checking the latest conversation.");
                ensure!(
                    !model.is_empty() && (models.contains(&model) || model == state.model),
                    "The selected model is unavailable"
                );
                if lib.peers.contains_key(&key) {
                    // Peers have only signed, complete snapshots. They cannot reach
                    // the source harness or request a remote action.
                    return branch(state, &key, model);
                }
                let source = lib
                    .index
                    .entries
                    .get(&key)
                    .context("Session no longer available")?;
                ensure!(
                    lib.enabled.contains(&source.kind) && !cfg!(target_os = "android"),
                    "Reconnect this library to refresh the conversation."
                );
                self.cancel(lib);
                self.selected = key.clone();
                self.pending = Some(PendingBranch {
                    key,
                    model,
                    previous_chat: state.chat_id,
                });
                lib.branching = true;
            }
            Action::Locate(kind, sid) => {
                ensure!(lib.enabled.contains(&kind) && lib.sending.is_none() && !lib.branching,
                    "Connect this library before opening a source.");
                self.cancel(lib);
                self.selected.clear();
                self.locate = Some((kind, sid));
                self.fast_until = Instant::now() + Duration::from_secs(30);
            }
            Action::Open(key) => {
                lib.inspecting=None;
                if (key != self.selected || self.locate.is_some()) && lib.sending.is_none() {
                    self.cancel(lib);
                }
                self.selected = key;
                self.fast_until = Instant::now() + Duration::from_secs(30);
            }
            Action::Refresh => {
                // An explicit refresh checks the transcript even when the
                // harness has reused its last reported file stamp.
                self.refresh_selected = lib.index.entries.contains_key(&self.selected)
                    || self.selected.starts_with("timeline:");
            }
        }
        self.next = Instant::now();
        Ok(())
    }
    pub fn busy(&self) -> bool {
        self.job.is_some()
    }
    pub fn deadline(&self) -> Instant {
        self.next
    }
    pub fn scheduled(&self, lib: &Library) -> bool {
        !cfg!(target_os = "android") && !lib.enabled.is_empty() && !self.busy()
    }
    pub fn tick(&mut self, state: &mut State) {
        #[cfg(target_os = "android")]
        let _ = state;
        #[cfg(not(target_os = "android"))]
        if self.scheduled(&state.libraries) && Instant::now() >= self.next {
            let lib = &mut state.libraries;
            let mut config = lib.scan_config(state.space.as_ref());
            let selected = self.selected.clone();
            let force = std::mem::take(&mut self.refresh_selected) || self.pending.is_some();
            let project_only = selected.starts_with("timeline:") && lib.enabled.contains("claude-code")
                && Instant::now() < self.catalog_due && lib.index.remaining == 0
                && lib.inspecting.is_none() && self.pending.is_none();
            let focus = self.locate.take().or_else(|| {
                let row = lib.index.entries.get(&selected)?;
                (lib.inspecting.is_none() && self.pending.is_none()
                    && (force || (Instant::now() < self.catalog_due && lib.index.remaining == 0)))
                    .then(|| (row.kind.clone(), row.sid.clone()))
            });
            lib.scanning = true;
            self.job = Some(tokio::spawn(async move {
                if project_only {
                    config.enabled.retain(|kind| kind == "claude-code");
                    config.sync_all.clear();
                    config.shares.clear();
                    let mut result = reader::scan(&config, &selected, force).await?;
                    result.focused = true;
                    return Ok(result);
                }
                if let Some((kind, sid)) = focus {
                    return reader::focused(&config, &selected, force, &kind, &sid).await;
                }
                reader::scan(&config, &selected, force).await
            }));
            self.next = Instant::now() + Duration::from_secs(45);
        }
    }
    pub async fn wait(&mut self) -> Result<Index> {
        self.job
            .as_mut()
            .unwrap()
            .await
            .context("Library reader interrupted")?
    }
    pub fn finish(&mut self, state: &mut State, result: Result<Index>) {
        self.job = None;
        let pending = self.pending.take();
        let lib = &mut state.libraries;
        let sending = lib.sending.take();
        let delivery=self.delivery.take();
        if sending.is_some() {
            lib.completed = lib.completed.wrapping_add(1);
        }
        lib.scanning = false;
        lib.branching = false;
        let rescan = Instant::now() >= self.next;
        self.next = Instant::now()
            + Duration::from_secs(
                if Instant::now() < self.fast_until
                    || now() - LAST_VIEW.load(std::sync::atomic::Ordering::Relaxed) < 12
                {
                    if self.selected.is_empty() { 5 } else { 2 }
                } else {
                    45
                },
            );
        match result {
            Ok(mut book) => {
                let focused = book.focused;
                if focused {
                    // Keep other libraries and shares intact. A single file
                    // check says nothing about missing or deleted sessions.
                    let mut merged = (*lib.index).clone();
                    if self.selected.starts_with("timeline:") {
                        merged.timeline = book.timeline;
                        merged.errors.remove("claude-code");
                        merged.errors.extend(book.errors);
                        merged.entries.retain(|key, row| row.kind != "claude-code"
                            || book.entries.contains_key(key) || merged.errors.contains_key("claude-code"));
                    }
                    for (key, mut row) in book.entries {
                        if let Some(old) = merged.entries.get(&key) {
                            if self.selected.starts_with("timeline:") {
                                if old.stamp == row.stamp { continue; }
                            } else {
                                row.title = old.title.clone();
                            }
                        }
                        merged.entries.insert(key, row);
                    }
                    book = merged;
                } else {
                    if !self.selected.starts_with("timeline:") && lib.enabled.contains("claude-code") {
                        book.timeline = lib.index.timeline.clone();
                    }
                    self.catalog_due = Instant::now() + Duration::from_secs(45);
                    lib.checked = now();
                }
                if let Some(row) = book.entries.get(&self.selected)
                    && (row.catching_up || row.unavailable)
                {
                    self.next = Instant::now() + Duration::from_secs(1);
                }
                let catching_up = lib.index.remaining > 0;
                let notify = book.remaining == 0
                    && state.space.as_ref().is_some_and(|sync| {
                        let scope = sync_scope(sync);
                        lib.sync_all.keys().any(|k| lib.syncs_all(k, &scope))
                            && (catching_up
                                || lib.index.entries.len() != book.entries.len()
                                || book.entries.iter().any(|(key, row)| {
                                    lib.syncs_all(&row.kind, &scope)
                                        && lib.index.entries.get(key).is_none_or(|old| {
                                            old.revision != row.revision
                                                || old.title != row.title
                                                || old.archived != row.archived
                                        })
                                }))
                    });
                if book.remaining > 0 {
                    self.next = Instant::now() + Duration::from_millis(750);
                }
                lib.index = Arc::new(book);
                lib.error = None;
                if let Some(key) = sending {
                    if let Some(delivery)=delivery && let Some(target)=lib.index.entries.get(&key).cloned(){
                        delivery.confirm(lib,&target);
                    }
                    lib.feedback =
                        Some((key, true, "Reply verified in the original session.".into()));
                } else if let Some(pending) = pending
                    && state.chat_id == pending.previous_chat
                    && let Err(e) = branch(state, &pending.key, pending.model)
                {
                    state.libraries.error = Some(e.to_string());
                }
                let mapped = self.selected.starts_with("timeline:") && {
                    let routes = timeline::routes::capture(&state.libraries.index, state);
                    timeline::routes::apply(state, &routes) > 0
                };
                if notify || mapped {
                    crate::sync::live::want(state, crate::sync::adapter::Want::Activity);
                }
            }
            Err(e) => {
                if let Some(key) = sending {
                    lib.feedback = Some((key, false, e.to_string()));
                } else {
                    lib.error = Some(e.to_string());
                }
            }
        }
        if rescan {
            self.next = Instant::now();
        }
    }
}
pub static LAST_VIEW: std::sync::atomic::AtomicI64 = std::sync::atomic::AtomicI64::new(0);
