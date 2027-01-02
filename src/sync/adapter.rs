//! Between Spindle's state and the synced items: what this device publishes, and how merged
//! items from other devices are applied.
//!
//! Each round fetches remote records, publishes local changes, then imports the merged view.
//! Conversation sharing applies in both directions, with local project overrides taking
//! precedence over the global setting. Project working files stay local.

use super::chat::{self, Turn};
use super::core::Kind;
use super::project_sync::{self, Policies, make_project, project_id};
use super::space::{Identity, Space};
use super::transport::{Progress, Transport};
use crate::ollama::Message;
use crate::state::{HelperRun, State};
use anyhow::{Context, Result};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
mod append;
mod reading;

/// Global switches (Settings › Sync).
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub struct Switches {
    pub conversations: bool,
    pub files: bool,
    #[serde(default = "yes")]
    pub skills: bool,
    #[serde(default)]
    pub local_providers: bool,
    /// Sync every few minutes and when something changes.
    pub background: bool,
    /// Fetch a chat's latest turns when it opens.
    pub on_open: bool,
    /// A quick sync before sending in a synced chat.
    pub before_send: bool,
    /// Ask before using the local transcript if the quick sync is inconclusive.
    #[serde(default)]
    pub confirm_unverified_history: bool,
    /// Find this space's other devices on the local network and sync with them directly.
    #[serde(default = "yes")]
    pub peers: bool,
}

fn yes() -> bool {
    true
}

impl Default for Switches {
    fn default() -> Self {
        Self {
            conversations: true,
            files: false,
            skills: true,
            local_providers: false,
            background: true,
            on_open: true,
            before_send: true,
            confirm_unverified_history: false,
            peers: true,
        }
    }
}

/// A project's own choices; `None` uses the global switch.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct ProjectSync {
    pub id: String,
    #[serde(default)]
    pub conversations: Option<bool>,
    #[serde(default)]
    pub files: Option<bool>,
    /// Don't show this project on other devices at all.
    #[serde(default)]
    pub hidden: bool,
    /// Where this device runs the project's work (phase 2): `None` is this device.
    #[serde(default)]
    pub run_on: Option<String>,
    /// For projects with file sync on: download files ("download"), or only when opened.
    #[serde(default)]
    pub download: Option<bool>,
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub pending_pause: Option<bool>,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(tag = "kind", rename_all = "lowercase")]
pub enum Place {
    Folder {
        path: PathBuf,
    },
    Hosted {
        url: String,
    },
    /// Another device on the local network: found by its announcements, or typed by hand
    /// (then the device isn't known until it answers).
    Peer {
        device: Option<String>,
        addr: String,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Link {
    pub place: Place,
    #[serde(default)]
    pub progress: Progress,
}

/// The sync state shown in the window.
#[derive(Clone, Debug, Default, Serialize, Deserialize, PartialEq)]
pub struct Status {
    /// Successful routes in this exchange, indexed by link. No peer polling per chat.
    #[serde(skip)]
    pub(super) checked: BTreeMap<usize,String>,
    /// A complete round in this session, including peers whose absence is normally silent.
    #[serde(skip)]
    pub all_checked: bool,
    /// Last successful sync (Unix seconds).
    pub last_ok: Option<i64>,
    /// Why the last attempt failed, if it did.
    pub error: Option<String>,
    pub syncing: bool,
    /// Other devices that were off or closed (a phone with Spindle shut) when nothing else
    /// could be reached: not an error, they catch up when they're back.
    #[serde(default)]
    pub waiting: Vec<String>,
    /// Addresses advertised during the most recent local sync round.
    #[serde(skip)]
    pub local_endpoints: String,
}

/// Another branch of a chat, for the switcher.
#[derive(Clone, Default, Serialize, Deserialize)]
pub struct BranchInfo {
    /// The branch's first turn after the fork.
    pub id: String,
    /// The device that started it.
    pub device: String,
    pub device_name: String,
    /// How many messages it shares with the main branch.
    pub fork: usize,
    pub messages: Vec<Message>,
    /// Messages before this position were already merged into the active history.
    #[serde(default)]
    pub new_from: usize,
    /// Syncable tool notes, results and attachments, keyed by position in this history.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub info: BTreeMap<usize, Value>,
    /// Sync record time in Unix milliseconds, in message order.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub recorded_at_ms: Vec<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) summary: Option<crate::compaction::Summary>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) prompt_versions: BTreeMap<usize, crate::state::PromptVersion>,
    /// Device-local state of a line that was previously open here.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) local: Option<crate::state::Conversation>,
}

impl BranchInfo {
    pub fn merge_from(&self) -> usize {
        self.fork.max(self.new_from)
    }

    /// Two devices can each finish a different prompt at the same position
    /// while offline. Keep explicit edits and ambiguous legacy forks as versions.
    pub(crate) fn independent_exchange(&self, thread: &crate::state::ThreadInfo) -> bool {
        let Some(reply) = self.fork.checked_add(1) else { return false };
        self.merge_from() == self.fork
            && !thread.prompt_versions.contains_key(&self.fork)
            && !thread.edited_messages.contains(&self.fork)
            && !self.prompt_versions.contains_key(&self.fork)
            && !thread.tool_results.contains(&self.fork)
            && self.messages.get(self.fork).is_some_and(Message::is_user)
            && self.info.get(&self.fork).is_none_or(|info| info["tool_result"] != true)
            && self.messages.get(reply).is_some_and(|m| m.role == "assistant")
            && self.info.get(&reply).is_some_and(|info| info["request_at"].is_i64() || info["reply_at"].is_i64())
            && thread.turns.get(&reply).is_some_and(|turn| turn.request_at.or(turn.reply_at).is_some())
    }

    pub(crate) fn is_prompt_version(&self, history: &crate::state::History, thread: &crate::state::ThreadInfo) -> bool {
        self.merge_from() == self.fork
            && !thread.tool_results.contains(&self.fork)
            && self.info.get(&self.fork).is_none_or(|info| info["tool_result"] != true)
            && history.get(self.fork).zip(self.messages.get(self.fork))
                .is_some_and(|(a, b)| a.role == "user" && b.role == "user" && a != b)
            && !self.independent_exchange(thread)
    }
}

/// Everything this device keeps about sync (inside Spindle's encrypted state).
#[derive(Clone, Serialize, Deserialize)]
pub struct SyncState {
    #[serde(default)]
    pub(crate) bobbin: super::bobbin::Mailbox,
    #[serde(skip)]
    linear:Option<append::Cursor>,
    /// Local encrypted session data. Never included in shared settings.
    #[serde(default)]
    pub(crate) delivery: super::thread_live::delivery::Ledger,
    #[serde(skip)]
    pub(crate) confirmed: Option<Confirmation>,
    /// Membership at the start of an active exchange. Never store a worker's cache on disk.
    #[serde(skip)]
    pub(super) exchange_view: Option<std::sync::Arc<super::live::ExchangeView>>,
    /// Short-lived direct routes for a Run on transition, never a change
    /// to the user's check-in policy. Peer -> (conversation, export pass).
    #[serde(skip)]
    pub(super) direct_runs: BTreeMap<String, (u64, bool)>,
    #[serde(skip)]
    pub(crate) relay_catalog: super::model_relay::Catalog,
    /// Host-signed catalog revisions for this device, restored from the sync store.
    #[serde(skip)]
    pub(crate) relay_offers: BTreeMap<String,String>,
    #[serde(skip)]
    pub(crate) relay_grants: BTreeMap<String,[u8;32]>,
    #[serde(skip)]
    pub(crate) model_routes: BTreeMap<String,(String,Option<u16>)>,
    #[serde(default)]
    pub(crate) direct_model_api: bool,
    #[serde(skip)]
    pub(crate) direct_api_port: Option<u16>,
    #[serde(skip)]
    pub(crate) direct_api_error: String,
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub(crate) remote_api_salt: Option<String>,
    #[serde(skip)]
    pub(crate) gateway_status: String,
    /// Local salt for the loopback API credential. Never published as a sync record.
    #[serde(default, skip_serializing_if="Option::is_none")]
    pub(crate) api_salt: Option<String>,
    #[serde(skip)]
    pub(crate) api_status: String,
    #[serde(default)]
    pub remote: super::remote::Remote,
    pub identity: Identity,
    #[serde(default)]
    pub switches: Switches,
    #[serde(default)]
    pub links: Vec<Link>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub device_rules: BTreeMap<String, DeviceRules>,
    /// Keep launch receipts across restarts while the sender may still retry.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) accepted_starts: BTreeMap<String, u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    admitted_records: Option<BTreeSet<String>>,
    /// Local chat ID → synced chat ID.
    #[serde(default)]
    pub chats: BTreeMap<u64, String>,
    /// Local reads awaiting publication, keyed by local conversation.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending_reads: BTreeMap<u64, String>,
    /// Suppress incoming copies on this device independently of the shared log.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    removed_chats: BTreeSet<String>,
    /// Only explicit origin-device requests may publish a deletion.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    chat_deletions: BTreeSet<String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pub(crate) resend_chats: BTreeSet<u64>,
    /// Local project folder → its sync settings.
    #[serde(default)]
    pub projects: BTreeMap<PathBuf, ProjectSync>,
    #[serde(default)]
    pub project_aliases: BTreeMap<String, String>,
    /// Projects other devices share that have no folder here.
    #[serde(default)]
    pub remote_projects: BTreeMap<String, Value>,
    #[serde(default)]
    pub project_deletions: BTreeMap<String, bool>,
    #[serde(default)]
    pub provider_host: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub peer_dns: String,
    #[serde(default)]
    pub imported_providers: BTreeMap<String, (String, String)>,
    #[serde(default)]
    pub imported_ollama: Option<(String, String)>,
    #[serde(default)]
    pub pending_removals: BTreeMap<String, BTreeSet<String>>,
    /// Local memory ID → synced ID.
    #[serde(default)]
    pub memories: BTreeMap<u64, String>,
    /// The fingerprint last published or applied, per item, to skip unchanged ones.
    #[serde(default)]
    pub seen: BTreeMap<String, String>,
    /// The value this device last published or applied, per item: what local changes are
    /// measured against, so a stale local copy never overwrites a newer edit elsewhere.
    #[serde(default)]
    pub base: BTreeMap<String, Value>,
    /// Other branches per local chat.
    #[serde(default)]
    pub branches: BTreeMap<u64, Vec<BranchInfo>>,
    /// The line this device is using. Changing it does not publish a new main branch.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) selected_versions: BTreeMap<String, String>,
    /// After switching, cached lines can still contain local turns not yet in the sync store.
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending_versions: BTreeSet<String>,
    /// A branch the user made main, per synced chat (published with the chat).
    #[serde(default)]
    pub main: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending_main: BTreeSet<String>,
    /// Turns hidden with Delete branch, per synced chat.
    #[serde(default)]
    pub dropped: BTreeMap<String, BTreeSet<String>>,
    /// Merge receipts waiting to be published together with the copied messages.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending_merges: BTreeMap<String, BTreeSet<chat::MergeCopy>>,
    #[serde(default)]
    pub status: Status,
    /// Sync and remote work paused from the tray or Settings.
    #[serde(default)]
    pub paused: bool,
    #[serde(default)]
    pub activity: Vec<String>,
    /// A sync was asked for (Sync now, a chat opened, a message about to be sent).
    #[serde(default, skip)]
    pub wanted: Option<Want>,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct DeviceRules {
    pub hide_shared_models: bool,
    pub relay_models: BTreeSet<String>,
    #[serde(skip_serializing_if="String::is_empty")]
    pub relay_epoch: String,
    pub host_conversations: bool,
    pub thread_approvals: bool,
    pub allow_host_jobs: bool,
    pub allow_browser: bool,
    pub paused: bool,
    pub blocked: BTreeSet<String>,
    pub blocked_projects: BTreeSet<String>,
    #[serde(skip_serializing_if = "BTreeSet::is_empty")]
    pub blocked_jobs: BTreeSet<super::placement::Kind>,
}

impl DeviceRules {
    fn allows(&self, kind: Kind, body: &super::core::Body, project: Option<&str>, aliases: &BTreeMap<String, String>) -> bool {
        let category = match kind {
            Kind::Project => "projects",
            Kind::Chat => "conversations",
            Kind::Settings if body.id.starts_with("bobbin-v1/") => "conversations",
            Kind::Settings if project.is_some() || body.id.starts_with("project-alias:") => "projects",
            Kind::Settings => "settings",
            Kind::Skill => "skills",
            Kind::Memory => "memories",
            Kind::Provider | Kind::Secret => "providers",
            Kind::Schedule => "settings",
            Kind::Devices | Kind::Keys => return true,
        };
        let other = (kind == Kind::Settings && body.id.starts_with("project-alias:"))
            .then(|| body.value["target"].as_str()).flatten();
        !self.paused && !self.blocked.contains(category)
            && [project, other].into_iter().flatten().all(|id|
                !self.blocked_projects.contains(project_sync::resolved(aliases, id)))
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Want {
    Now,
    Activity,
    Open,
    Send,
}

/// Local sync bindings survive leaving a space. Membership, keys and transports are
/// established afresh when the device is paired again.
#[derive(Clone, Serialize, Deserialize)]
pub struct DetachedSpace {
    #[serde(default)]
    removed_chats: BTreeSet<String>,
    #[serde(default)]
    chat_deletions: BTreeSet<String>,
    #[serde(default)]
    project_aliases: BTreeMap<String, String>,
    switches: Switches,
    projects: BTreeMap<PathBuf, ProjectSync>,
    chats: BTreeMap<u64, String>,
    project_base: BTreeMap<String, Value>,
    chat_fingerprints: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    branches: BTreeMap<u64, Vec<BranchInfo>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    selected_versions: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending_versions: BTreeSet<String>,
    #[serde(default)]
    main: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeSet::is_empty")]
    pending_main: BTreeSet<String>,
    #[serde(default)]
    dropped: BTreeMap<String, BTreeSet<String>>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pending_merges: BTreeMap<String, BTreeSet<chat::MergeCopy>>,
    #[serde(default)]
    provider_host: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    peer_dns: String,
    #[serde(default)]
    imported_providers: BTreeMap<String, (String, String)>,
    #[serde(default)]
    imported_ollama: Option<(String, String)>,
    #[serde(default)]
    device_rules: BTreeMap<String, DeviceRules>,
    #[serde(default)]
    admitted_records: Option<BTreeSet<String>>,
}

pub fn disconnect(state: &mut State) {
    if let Some(sync) = state.space.take() {
        state.detached_spaces.insert(
            sync.identity.keys.space,
            DetachedSpace {
                project_aliases: sync.project_aliases,
                switches: sync.switches,
                projects: sync.projects,
                chats: sync.chats,
                removed_chats: sync.removed_chats,
                chat_deletions: sync.chat_deletions,
                project_base: sync
                    .base
                    .into_iter()
                    .filter(|(key, _)| key.starts_with("project:"))
                    .collect(),
                chat_fingerprints: sync
                    .seen
                    .into_iter()
                    .filter(|(key, _)| key.starts_with("chat:") || key.starts_with("project-deleted:"))
                    .collect(),
                branches: sync.branches,
                selected_versions: sync.selected_versions,
                pending_versions: sync.pending_versions,
                main: sync.main,
                pending_main: sync.pending_main,
                dropped: sync.dropped,
                pending_merges: sync.pending_merges,
                provider_host: sync.provider_host,
                peer_dns: sync.peer_dns,
                imported_providers: sync.imported_providers,
                imported_ollama: sync.imported_ollama,
                device_rules: sync.device_rules,
                admitted_records: sync.admitted_records,
            },
        );
    }
}

pub fn reconnect(state: &mut State, identity: Identity) -> SyncState {
    disconnect(state);
    let detached = state.detached_spaces.remove(&identity.keys.space);
    let mut sync = SyncState::new(identity);
    if let Some(previous) = detached {
        sync.project_aliases = previous.project_aliases;
        sync.switches = previous.switches;
        sync.projects = previous.projects;
        sync.chats = previous.chats;
        sync.removed_chats = previous.removed_chats;
        sync.chat_deletions = previous.chat_deletions;
        sync.base = previous.project_base;
        sync.seen = previous.chat_fingerprints;
        sync.branches = previous.branches;
        sync.selected_versions = previous.selected_versions;
        sync.pending_versions = previous.pending_versions;
        sync.main = previous.main;
        sync.pending_main = previous.pending_main;
        sync.dropped = previous.dropped;
        sync.pending_merges = previous.pending_merges;
        sync.provider_host = previous.provider_host;
        sync.peer_dns = previous.peer_dns;
        sync.imported_providers = previous.imported_providers;
        sync.imported_ollama = previous.imported_ollama;
        sync.device_rules = previous.device_rules;
        sync.admitted_records = previous.admitted_records;
    }
    sync
}

impl SyncState {
    pub(crate) fn history_gap(&self, chat: u64) -> bool {
        self.chats.get(&chat).is_some_and(|gid| self.seen.contains_key(&format!("chat-gap:{gid}")))
    }

    pub(crate) fn confirmed_contact<'a>(&'a self, state:&State, chat:u64, now:i64)->Option<&'a Confirmation>{
        let c=self.confirmed.as_ref()?;
        let (_,history)=state.thread_data(chat)?;
        (c.chat==chat && !self.paused && self.links.iter().any(|l| l.place==c.place)
            && (0..=150).contains(&now.saturating_sub(c.at))
            && c.history.shares_storage(history) && !self.history_gap(chat)
            && self.chats.get(&chat)==Some(&c.gid)
            && !self.seen.contains_key(&format!("chat:held:{}", c.gid))
            && state.chat_host(chat).is_none_or(|host| matches!(&c.place,Place::Peer{device:Some(id),..} if id==host))
        ).then_some(c)
    }

    pub fn new(identity: Identity) -> Self {
        SyncState {
            bobbin: Default::default(),
            linear:None,
            delivery: Default::default(),
            confirmed: None,
            exchange_view: None,
            direct_runs: Default::default(),
            relay_catalog: Default::default(),
            relay_offers: Default::default(),
            relay_grants: Default::default(),
            model_routes: Default::default(),
            direct_model_api: false,
            direct_api_port: None,
            direct_api_error: Default::default(),
            remote_api_salt: None,
            gateway_status: String::new(),
            api_salt: None,
            api_status: String::new(),
            remote: Default::default(),
            project_aliases: Default::default(),
            identity,
            switches: Switches::default(),
            links: vec![],
            device_rules: Default::default(),
            accepted_starts: Default::default(),
            admitted_records: None,
            chats: BTreeMap::new(),
            pending_reads: BTreeMap::new(),
            removed_chats: BTreeSet::new(),
            chat_deletions: BTreeSet::new(),
            resend_chats: BTreeSet::new(),
            projects: BTreeMap::new(),
            remote_projects: BTreeMap::new(),
            project_deletions: BTreeMap::new(),
            provider_host: String::new(),
            peer_dns: String::new(),
            imported_providers: BTreeMap::new(),
            imported_ollama: None,
            pending_removals: BTreeMap::new(),
            memories: BTreeMap::new(),
            seen: BTreeMap::new(),
            base: BTreeMap::new(),
            branches: BTreeMap::new(),
            selected_versions: BTreeMap::new(),
            pending_versions: BTreeSet::new(),
            main: BTreeMap::new(),
            pending_main: BTreeSet::new(),
            dropped: BTreeMap::new(),
            pending_merges: BTreeMap::new(),
            status: Status::default(),
            paused: false,
            activity: vec![],
            wanted: None,
        }
    }

    pub fn log(&mut self, line: String) {
        self.activity.push(line);
        if self.activity.len() > 100 {
            self.activity.remove(0);
        }
    }

    pub(crate) fn set_device_rule(&mut self, device: &str, key: &str, on: bool, baseline: BTreeSet<String>) -> Result<()> {
        let mut rules = self.device_rules.get(device).cloned().unwrap_or_default();
        if key == "use-model-relay" {
            rules.hide_shared_models = !on;
        } else if key == "rotate-relay-key" {
            anyhow::ensure!(!rules.relay_models.is_empty(),"Choose a model to share first");
            rules.relay_epoch = super::core::hex(&crate::vault::random::<16>()?);
        } else if let Some(model) = key.strip_prefix("relay-model:") {
            anyhow::ensure!(!model.is_empty() && model.len() <= 512 && !super::model_relay::is_relay(model), "Choose a model configured on this device");
            if on {
                if rules.relay_models.is_empty() { rules.relay_epoch = super::core::hex(&crate::vault::random::<16>()?); }
                rules.relay_models.insert(model.to_owned());
            } else {
                rules.relay_models.remove(model);
                if rules.relay_models.is_empty() { rules.relay_epoch.clear(); }
            }
        } else if key == "host-conversations" {
            rules.host_conversations = on;
        } else if key == "thread-approvals" {
            rules.thread_approvals = on;
        } else if key == "sync" {
            rules.paused = !on;
        } else if key == "host-jobs" {
            rules.allow_host_jobs = on;
        } else if key == "host-browser" {
            rules.allow_browser = on;
        } else if let Some(key) = key.strip_prefix("job:") {
            let job = super::placement::Kind::OPERATIONS.into_iter()
                .find(|job| job.key() == key)
                .context("Unknown remote job category")?;
            if on { rules.blocked_jobs.remove(&job); } else { rules.blocked_jobs.insert(job); }
        } else {
            let (items, label) = if let Some(id) = key.strip_prefix("project:") {
                anyhow::ensure!(crate::projects::valid_sync_id(id), "Use a valid project ID");
                (&mut rules.blocked_projects, project_sync::resolved(&self.project_aliases, id))
            } else {
                anyhow::ensure!(matches!(key, "projects" | "conversations" | "settings" | "skills" | "memories" | "providers"), "Unknown sync category");
                (&mut rules.blocked, key)
            };
            if on { items.remove(label); } else { items.insert(label.to_owned()); }
        }
        if rules == DeviceRules::default() {
            self.device_rules.remove(device);
        } else {
            self.admitted_records.get_or_insert(baseline);
            self.device_rules.insert(device.to_owned(), rules);
        }
        self.wanted = Some(Want::Now);
        Ok(())
    }

    pub(crate) fn source_paused(&self, device: &str) -> bool {
        self.device_rules.get(device).is_some_and(|r| r.paused)
    }

    fn incoming(&mut self, space: &Space) -> Option<Space> {
        if self.device_rules.is_empty() {
            self.admitted_records = None;
            return None;
        }
        let admitted = self.admitted_records.get_or_insert_with(BTreeSet::new);
        let mut projects = BTreeMap::new();
        // A chat or memory tombstone has no value. Look up its project from its previous records.
        for (id, envelope) in &space.store.records {
            if matches!(envelope.kind, Kind::Chat | Kind::Memory)
                && let Some(body) = space.store.bodies.get(id)
                && !body.deleted
                && projects.get(&envelope.item).is_none_or(|(clock, _)| *clock < &envelope.clock)
            {
                projects.insert(&envelope.item, (&envelope.clock, body.value["project"].as_str()));
            }
        }
        for (id, envelope) in &space.store.records {
            let Some(body) = space.store.bodies.get(id) else { continue };
            if admitted.contains(id) { continue; }
            let project = match envelope.kind {
                Kind::Project => Some(body.id.as_str()),
                Kind::Chat | Kind::Memory if body.deleted => projects.get(&envelope.item).and_then(|(_, p)| *p),
                Kind::Chat | Kind::Memory => body.value["project"].as_str(),
                Kind::Settings if body.id.starts_with("bobbin-v1/") => body.value["project"].as_str(),
                Kind::Settings => ["project-sharing:", "project-deleted:", "project-alias:"]
                    .into_iter().find_map(|prefix| body.id.strip_prefix(prefix)),
                _ => None,
            };
            if self.device_rules.get(&envelope.device).is_none_or(|rules|
                rules.allows(envelope.kind, body, project, &self.project_aliases)) {
                admitted.insert(id.clone());
            }
        }
        if space.store.bodies.keys().all(|id| admitted.contains(id)) {
            return None;
        }
        Some(Space {
            id: space.id.clone(),
            store: space.store.admitting(admitted),
            dir: None,
        })
    }

    /// Whether a project's conversations sync (the project wins over the global switch).
    pub fn project_conversations(&self, project: Option<&Path>) -> bool {
        match project.and_then(|p| self.projects.get(p)) {
            Some(p) if p.hidden || p.paused => false,
            Some(p) => p.conversations.unwrap_or(self.switches.conversations),
            None => self.switches.conversations,
        }
    }
}

/// Where a space's records live on this device.
pub fn store_dir(data: &Path, space: &str) -> PathBuf {
    data.join("sync").join(space)
}

fn fingerprint(v: &Value) -> String {
    super::core::hex(&super::core::sha256(v.to_string().as_bytes())[..12])
}

/// Preference fields that stay with one device.
const LOCAL_PREFS: &[&str] = &[
    // Includes the literal terms behind local privacy substitutions.
    "privacy",
    "browser_path",
    "browser_mode",
    "disabled_browsers",
    "app_control",
    "web_country",
    "use_os_location",
    "sidebar_width",
    "zoom",
    "compact_sidebar",
    "sidebar_tabs",
    "sidebar_misc_order",
    "imports_unread",
    "keyboard_shortcuts",
    "text_size",
    "nerd_stats",
    "auto_check_updates",
    "compact_composer",
    "over_18",
    "enhancement_workflows",
    "background",
    "start_on_sign_in",
    // Addresses and folders: "localhost" or C:\ on one device means something else on another.
    "ollama",
    "ollama_on",
    "projects_dir",
];

fn pref_value(state: &State) -> Value {
    let mut prefs = serde_json::to_value(&state.preferences).unwrap_or(Value::Null);
    if let Some(o) = prefs.as_object_mut() {
        for &k in LOCAL_PREFS {
            o.remove(k);
        }
    }
    prefs
}

fn models_value(state: &State) -> Value {
    json!({
        "favorites": state.favorites,
        "hidden": state.hidden_models,
        "council": state.council,
    })
}

pub(super) fn provider_value(p: &crate::providers::Provider) -> Value {
    let mut v = serde_json::to_value(p).unwrap_or(Value::Null);
    if let Some(o) = v.as_object_mut() {
        for k in [
            "credential",
            "registration",
            "claude_login",
            "catalog_warning",
        ] {
            o.remove(k);
        }
    }
    v
}

pub(super) fn provider_from_wire(id: &str, value: &Value) -> Option<crate::providers::Provider> {
    if !id.starts_with('p')
        || id.len() > 96
        || !id.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-')
    {
        return None;
    }
    let mut value = value.as_object()?.clone();
    for field in ["credential", "registration", "claude_login"] {
        value.remove(field);
    }
    value.insert("id".into(), json!(id));
    serde_json::from_value(Value::Object(value)).ok()
}

// Connection metadata and its credential binding are complete snapshots. Applying them
// field by field could combine an older key or catalog with a different destination.
fn latest_snapshot(space: &Space, kind: Kind, id: &str) -> Option<Value> {
    let records = space.item(kind, id);
    let body = records.last()?.2;
    (!body.deleted).then(|| body.value.clone())
}

fn provider_fingerprint(p: &crate::providers::Provider) -> String {
    fingerprint(&json!([p.name, p.base, p.protocol]))
}

fn legacy_provider_id(id: &str) -> Option<&str> {
    let original = id
        .split_once("-legacy-")
        .map_or(id, |(original, _)| original);
    original
        .strip_prefix('p')
        .filter(|n| !n.is_empty() && n.bytes().all(|b| b.is_ascii_digit()))?;
    Some(original)
}

fn provider_alias(id: &str, provider: &crate::providers::Provider) -> String {
    format!("{id}-legacy-{}", provider_fingerprint(provider))
}

pub(crate) fn dismissal_key(provider: &crate::providers::Provider) -> String {
    match legacy_provider_id(&provider.id) {
        Some(original) => provider_alias(original, provider),
        None => provider.id.clone(),
    }
}

fn provider_record_id(space: &Space, p: &crate::providers::Provider) -> String {
    if legacy_provider_id(&p.id) == Some(p.id.as_str()) {
        let alias = provider_alias(&p.id, p);
        if space.value(Kind::Provider, &alias).is_some()
            || latest_snapshot(space, Kind::Provider, &p.id)
                .and_then(|v| provider_from_wire(&p.id, &v))
                .is_some_and(|remote| !p.same_connection(&remote))
        {
            return alias;
        }
    }
    p.id.clone()
}

fn local_provider_index(state: &State, remote: &crate::providers::Provider) -> Option<usize> {
    let original = legacy_provider_id(&remote.id).unwrap_or(&remote.id);
    let alias = provider_alias(original, remote);
    state.providers.iter().position(|p| {
        (p.id == remote.id || p.id == original || p.id == alias) && p.same_connection(remote)
    })
}

fn local_thread_model(state: &State, remote: &str, binding: &Value) -> String {
    let (scope, tag) = crate::providers::route(remote);
    let Some(original) = legacy_provider_id(scope) else {
        return remote.to_owned();
    };
    let Some(binding) = binding["connection"]
        .as_str()
        .filter(|_| binding["model"].as_str() == Some(remote))
        .filter(|id| id.len() == 24 && id.bytes().all(|b| b.is_ascii_hexdigit()))
    else {
        return remote.to_owned();
    };
    let alias = format!("{original}-legacy-{binding}");
    if let Some(p) = state
        .providers
        .iter()
        .find(|p| (p.id == original || p.id == alias) && provider_fingerprint(p) == binding)
    {
        return format!("@{}/{tag}", p.id);
    }
    // Keep the intended route unavailable until its provider arrives or the user selects one.
    format!("@{alias}/{tag}")
}

fn me(sync: &SyncState) -> String {
    sync.identity.device.id.clone()
}

impl SyncState {
    /// The original publisher's device prefix is part of the permanent chat ID.
    /// Last editor, current branch and the Run on selection can all change.
    pub(crate) fn originated_here(&self, id: u64) -> bool {
        self.chats.get(&id).is_some_and(|gid| self.owns_chat_key(gid))
    }

    fn owns_chat_key(&self, gid: &str) -> bool {
        gid.split_once('-').is_some_and(|(origin, number)| {
            self.identity.device.id.get(..12) == Some(origin) && number.parse::<u64>().is_ok()
        })
    }

    pub(crate) fn remove_chat(&mut self, id: u64, everywhere: bool) {
        self.pending_reads.remove(&id);
        let Some(gid) = self.chats.remove(&id) else { return; };
        if everywhere && self.owns_chat_key(&gid) {
            self.chat_deletions.insert(gid.clone());
            self.wanted = Some(Want::Now);
        }
        self.branches.remove(&id);
        self.resend_chats.remove(&id);
        self.selected_versions.remove(&gid);
        self.pending_versions.remove(&gid);
        self.main.remove(&gid);
        self.pending_main.remove(&gid);
        self.pending_merges.remove(&gid);
        self.dropped.remove(&gid);
        self.seen.remove(&format!("chat:{gid}"));
        self.seen.remove(&format!("chat:held:{gid}"));
        self.seen.remove(&format!("chatview:{gid}"));
        self.seen.remove(&format!("chat-read:{gid}"));
        self.seen.remove(&format!("chat-loading:{gid}"));
        self.removed_chats.insert(gid);
    }
}

/// Find a chat's messages and notes for writing.
fn chat_mut(
    state: &mut State,
    id: u64,
) -> Option<(&mut crate::state::History, &mut crate::state::ThreadInfo)> {
    if id == state.chat_id {
        Some((&mut state.history, &mut state.thread))
    } else {
        state
            .chats
            .get_mut(&id)
            .map(|c| (&mut c.history, &mut c.thread))
    }
}

/// A chat as turns: the role, text, images and Spindle's notes per message.
fn chat_turns(state: &State, id: u64) -> Vec<Turn> {
    let Some((thread, history)) = state.thread_data(id) else {
        return vec![];
    };
    let lines: Vec<_> = history
        .iter()
        .enumerate()
        .map(|(i, m)| {
            (m.role.clone(), m.content.clone(), m.images.clone(), wire_info(turn_info(thread, i)))
        })
        .collect();
    chat::chain(&lines)
}

fn turn_info(thread: &crate::state::ThreadInfo, row: usize) -> Value {
    if thread.tool_results.contains(&row) {
        return json!({ "tool_result": true });
    }
    thread.turns.get(&row).and_then(|turn| serde_json::to_value(turn).ok()).unwrap_or_default()
}

fn wire_info(mut info: Value) -> Value {
    if let Some(fields) = info.as_object_mut() {
        fields.remove("applied");
        fields.remove("edits");
    }
    info
}

fn branch_turns(branch: &BranchInfo) -> Vec<Turn> {
    chat::chain(&branch.messages.iter().enumerate().map(|(i, message)| (
        message.role.clone(), message.content.clone(), message.images.clone(),
        wire_info(branch.info.get(&i).cloned().unwrap_or_default()),
    )).collect::<Vec<_>>())
}

pub(super) fn line_tip<'a>(messages: impl IntoIterator<Item = &'a Message>) -> String {
    messages.into_iter().fold(String::new(), |parent, m| chat::turn_hash(&parent, &m.role, &m.content, &m.images))
}

fn project_value(project: &crate::projects::Project, settings: &ProjectSync, home: &str) -> Value {
    json!({
        "name": project.name,
        "description": project.description,
        "instructions": project.instructions,
        "requirements":project.requirements,
        "home": home,
        "conversations": settings.conversations,
        "files": settings.files,
    })
}

/// Publish what changed on this device.
pub fn export(state: &mut State, space: &mut Space) -> Result<usize> {
    if let Some(sync) = state.space.as_ref() { super::model_relay::publish(sync,space)?; }
    let filtered = state.space.as_mut().and_then(|sync| sync.incoming(space));
    project_sync::read_links(state, filtered.as_ref().unwrap_or(space));
    project_sync::normalize_bindings(state);
    let Some(mut sync) = state.space.take() else {
        return Ok(0);
    };
    let r = export_with(state, &mut sync, space);
    state.space = Some(sync);
    r
}

/// Publish only what changed here since this device last published or applied the item.
pub(super) fn put_item(
    sync: &mut SyncState,
    space: &mut Space,
    kind: Kind,
    id: &str,
    value: Value,
) -> Result<usize> {
    let key = format!("{}:{id}", kind.name());
    let base = sync.base.get(&key);
    if base == Some(&value) {
        return Ok(0);
    }
    // A device that has never published or applied an item that already exists in the space
    // (a new device's defaults) takes the space's value first, on import.
    if base.is_none() && space.value(kind, id).is_some() {
        return Ok(0);
    }
    let changed = super::core::changed_fields(base, &value);
    if base.is_some() && changed.is_empty() && value.is_object() {
        sync.base.insert(key, value);
        return Ok(0);
    }
    space.put_changes(kind, id, value.clone(), changed)?;
    sync.base.insert(key, value);
    Ok(1)
}

fn export_with(state: &State, sync: &mut SyncState, space: &mut Space) -> Result<usize> {
    let mut n = super::remote::export(sync, space)?;
    for gid in sync.chat_deletions.clone() {
        // A replacement device identity cannot claim an earlier device's chats.
        if !sync.owns_chat_key(&gid) || space.item(Kind::Chat, &gid).is_empty() { continue; }
        if space.value(Kind::Chat, &gid).is_some() {
            n += usize::from(space.delete(Kind::Chat, &gid)?.is_some());
        }
        sync.chat_deletions.remove(&gid);
    }
    n += crate::reporting::publish(&state.reporting,sync,space)?;
    n += crate::libraries::publish(&state.libraries,sync,space)?;
    n += super::remote::delegation::publish(sync, space, &state.preferences)?;
    for profile in state.bobbins.profiles.values() {
        let d = &profile.draft;
        if crate::requirements::valid_id(&d.checklist_id) {
            n += put_item(
                sync,
                space,
                Kind::Settings,
                &format!("bobbin-tools/{}", d.checklist_id),
                json!({"requirements":d.requirements}),
            )?;
        }
    }
    for (from, to) in &sync.project_aliases {
        let key = format!("project-alias:{from}");
        if space.value(Kind::Settings, &key).is_none() {
            n += usize::from(
                space
                    .put(Kind::Settings, &key, json!({"target":to}))?
                    .is_some(),
            );
        }
    }
    let device = me(sync);
    n += project_sync::publish(sync, space)?;
    let policies = if let Some(filtered) = sync.incoming(space) {
        Policies::read(&filtered)
    } else {
        Policies::read(space)
    };
    for p in sync.projects.values_mut() {
        p.paused = policies.paused(&p.id);
    }
    // Settings: everything but what belongs to this screen.
    n += put_item(
        sync,
        space,
        Kind::Settings,
        "preferences",
        pref_value(state),
    )?;
    n += put_item(
        sync,
        space,
        Kind::Settings,
        "tuning",
        serde_json::to_value(&state.tuning)?,
    )?;
    n += put_item(sync, space, Kind::Settings, "models", models_value(state))?;
    if sync.switches.skills {
        for (name, text) in &state.skills {
            n += put_item(sync, space, Kind::Skill, name, json!({ "text": text }))?;
        }
        for (name, v) in space.items(Kind::Skill) {
            if v.is_some()
                && !state.skills.contains_key(&name)
                && sync.base.contains_key(&format!("skill:{name}"))
            {
                space.delete(Kind::Skill, &name)?;
                sync.base.remove(&format!("skill:{name}"));
                n += 1;
            }
        }
    }
    // Memories (project memories only for shared projects).
    for m in &state.memories {
        if let Some(p) = &m.project
            && !sync.project_conversations(Some(p))
        {
            continue;
        }
        let gid = sync
            .memories
            .entry(m.id)
            .or_insert_with(|| format!("{}-{}", &device[..12], m.id))
            .clone();
        let project = match m.project.as_deref() {
            Some(p) => match project_id(sync, p) {
                Ok(id) if !policies.blocked(&id) => Some(id),
                _ => continue,
            },
            None => None,
        };
        n += put_item(
            sync,
            space,
            Kind::Memory,
            &gid,
            json!({ "text": m.text, "project": project, "saved": m.saved }),
        )?;
    }
    let live: BTreeSet<u64> = state.memories.iter().map(|m| m.id).collect();
    for (local, gid) in sync.memories.clone() {
        if !live.contains(&local) {
            space.delete(Kind::Memory, &gid)?;
            sync.memories.remove(&local);
            sync.base.remove(&format!("memory:{gid}"));
            n += 1;
        }
    }
    // Providers, without credentials or sign-ins; API keys as secrets.
    for p in &state.providers {
        if !p.protocol.oauth() && !p.needs_auth && !p.has_saved_key() {
            continue;
        }
        let id = provider_record_id(space, p);
        let mut value = provider_value(p);
        value["id"] = json!(id);
        value["needs_auth"] = json!(true);
        n += put_item(sync, space, Kind::Provider, &id, value)?;
        let oauth = p.protocol.oauth();
        if !oauth
            && p.keepass().is_none()
            && sync.identity.secrets
            && let Ok(key) = p.key()
            && !key.is_empty()
        {
            n += put_item(
                sync,
                space,
                Kind::Secret,
                &id,
                json!({ "key": key, "connection": provider_fingerprint(p) }),
            )?;
        }
    }
    n += super::provider_sync::export(state, sync, space)?;
    // Schedules run on the device that made them unless moved.
    for s in &state.automation.schedules {
        let mut v = serde_json::to_value(s)?;
        v["runs_on"] = json!(device);
        n += put_item(
            sync,
            space,
            Kind::Schedule,
            &format!("{}-{}", &device[..12], s.id),
            v,
        )?;
    }
    // Projects this device has.
    let paths: BTreeSet<PathBuf> = state
        .chats
        .values()
        .filter_map(|c| c.thread.project.clone())
        .chain(state.thread.project.clone())
        .chain(sync.projects.keys().cloned())
        .collect();
    let mut local_homes = BTreeMap::new();
    for (path, settings) in &sync.projects {
        let home = local_homes.entry(settings.id.clone()).or_insert_with(|| path.clone());
        if crate::projects::prefer_folder(path, home) { *home = path.clone(); }
    }
    for path in paths {
        if state.item_shares.projects.contains(&path) { continue; }
        let Ok(Some(p)) = crate::projects::existing(&path) else {
            continue;
        };
        if sync.projects.get(&p.path).is_some_and(|s| policies.deleted(&s.id)) {
            continue;
        }
        let pid = project_id(sync, &p.path)?;
        let ps = sync.projects.get(&p.path).cloned().unwrap_or_default();
        if policies.blocked(&pid) || local_homes.get(&pid).is_some_and(|home| home != &p.path) {
            continue;
        }
        if ps.hidden {
            // Don't show on other devices: take its listing down.
            if space.value(Kind::Project, &pid).is_some() {
                space.delete(Kind::Project, &pid)?;
                sync.base.remove(&format!("project:{pid}"));
                n += 1;
            }
            continue;
        }
        // The device that made it stays its home, whoever republishes it.
        let saved = space.value(Kind::Project, &pid);
        let home = saved
            .as_ref()
            .and_then(|v| v["home"].as_str())
            .unwrap_or(&device);
        n += put_item(sync, space, Kind::Project, &pid, project_value(&p, &ps, home))?;
    }
    // Conversations, as branch trees.
    let ids: Vec<u64> = state.chats.keys().copied().chain([state.chat_id]).collect();
    let compress = space.can_compress_chats();
    let mut reads = Vec::new();
    for id in ids {
        if crate::bobbins::withhold_chat(state, id) { continue; }
        let Some((thread, history)) = state.thread_data(id) else {
            continue;
        };
        if state.item_shares.received.contains(&id) || thread.project.as_ref().is_some_and(|p|state.item_shares.projects.contains(p)) {continue;}
        if history.is_empty() && thread.title.is_empty() && !thread.started && state.chat_host(id).is_none() && !state.queue.iter().any(|t|t.origin.unwrap_or(state.chat_id)==id) {
            continue;
        }
        if !sync.project_conversations(thread.project.as_deref()) {
            // A later import must not overwrite private edits before we have had a
            // chance to publish them alongside the other branches after opt-in.
            if let Some(gid) = sync.chats.get(&id) {
                sync.seen.entry(format!("chat:held:{gid}")).or_default();
            }
            continue;
        }
        // History contains committed turns only. The active reply travels separately.
        let project = match thread.project.as_deref() {
            Some(p) => match project_id(sync, p) {
                Ok(id) if !policies.blocked(&id) => Some(id),
                _ => continue,
            },
            None => None,
        };
        let gid = sync
            .chats
            .entry(id)
            .or_insert_with(|| format!("{}-{id}", &device[..12]))
            .clone();
        // Never publish a sidebar-only row as a new empty conversation.
        if history.is_empty() && sync.seen.contains_key(&format!("chat-loading:{gid}")) {
            continue;
        }
        // A read is independent of transcript edits, including the unchanged
        // fast path. Publish after the chat itself, through the same filters.
        if sync.pending_reads.contains_key(&id) && !sync.history_gap(id) {
            reads.push((id, gid.clone(), project.clone()));
        }
        if append::unchanged(sync,state,&gid,id) && sync.linear.as_ref().is_some_and(|c|
            c.present(space,&gid,&project)) {continue;}
        let turns = chat_turns(state, id);
        let resend = sync.resend_chats.contains(&id);
        let switched = sync.pending_versions.contains(&gid);
        let selected = sync.selected_versions.get(&gid).map(String::as_str);
        let saved_branches: Vec<_> = sync.branches.get(&id).into_iter().flatten()
            .filter(|branch| resend || (switched && branch.local.is_some()))
            .map(|branch| (branch, branch_turns(branch))).collect();
        let local: BTreeSet<&str> = turns.iter().map(|t| t.h.as_str()).collect();
        // Turns this device wrote that are no longer in its line (an edit) are dropped, so
        // they don't come back as a branch.
        let records = space.item(Kind::Chat, &gid);
        let origin = records
            .first()
            .map(|r| r.1.device.clone())
            .unwrap_or_else(|| device.clone());
        let before = space.value(Kind::Chat, &gid);
        // Fetch precedes export. Never resurrect a remote deletion with stale
        // local edits before import gets to apply it.
        if before.is_none() && !records.is_empty() { continue; }
        let saved_main = || sync.main.get(&gid).cloned();
        let main = if sync.pending_main.contains(&gid) || sync.pending_merges.contains_key(&gid) {
            saved_main()
        } else {
            before.as_ref().and_then(|v| v["main"].as_str()).map(str::to_owned).or_else(saved_main)
        };
        let pending_merge = sync.pending_merges.get(&gid);
        let dropped_now = sync.dropped.get(&gid).cloned().unwrap_or_default();
        let transcript = chat::collect(&records);
        let merged = chat::view_transcript(&transcript, &origin, selected.or(main.as_deref()), &dropped_now);
        let mut dropped = dropped_now;
        if !switched && pending_merge.is_none() && !sync.pending_main.contains(&gid) {
            for t in merged.main.iter().filter(|t| t.device == device) {
                if !local.contains(t.turn.h.as_str()) && turns.len() <= merged.main.len() {
                    dropped.insert(t.turn.h.clone());
                }
            }
        }
        sync.dropped.insert(gid.clone(), dropped.clone());
        let (scope, _) = crate::providers::route(&thread.model);
        let model_provider = legacy_provider_id(scope)
            .and_then(|_| state.providers.iter().find(|p| p.id == scope))
            .map(|p| json!({"model": thread.model, "connection": provider_fingerprint(p)}));
        let mut value = json!({
            "title": thread.title,
            "model": thread.model,
            "model_provider": model_provider,
            "pinned": thread.pinned,
            "archived": thread.archived,
            "section": thread.section,
            "project": project,
            "main": main,
            "dropped": dropped,
            "turns": turns,
        });
        if thread.title_edited { value["title_edited"]=json!(true); }
        if thread.project_lead { value["project_lead"]=json!(true); }
        if let Some(count) = thread.imported_messages {
            value["imported_messages"] = json!(count);
        }
        if let Some(origin) = &thread.imported_from {
            value["imported_from"] = json!(origin);
            if project.is_some() && state.historical_import(id)
                && let Some(route) = &thread.claude_route
                && route.valid_for(origin) {
                value["claude_route"] = json!(route);
            }
            if let Some(usage) = &thread.imported_usage {
                value["imported_usage"] = json!(usage);
            }
        }
        let mut versions: BTreeMap<String, crate::state::PromptVersion> = before.as_ref()
            .and_then(|v| serde_json::from_value(v["prompt_versions"].clone()).ok())
            .unwrap_or_default();
        versions.extend(thread.prompt_versions.iter().filter_map(|(i, version)| {
            Some((turns.get(*i)?.h.clone(), version.clone()))
        }));
        for (branch, line) in &saved_branches {
            versions.extend(branch.prompt_versions.iter().filter_map(|(i, version)|
                Some((line.get(*i)?.h.clone(), version.clone()))));
        }
        if !versions.is_empty() {
            value["prompt_versions"] = json!(versions);
        }
        if let Some(family) = &thread.prompt_family {
            value["prompt_family"] = json!(family);
        }
        if let Some(summary) = &thread.summary
            && let Some(turn) = prefix_turn(summary.covered, &turns)
        {
            value["context_summary"] = json!({"through": turn.h, "summary": summary});
        }
        let key = format!("chat:{gid}");
        if !thread.helper_runs.is_empty() {
            value["helper_runs"] = json!(thread.helper_runs);
        }
        let f = fingerprint(&value);
        if !resend && !switched && pending_merge.is_none() && sync.seen.get(&key) == Some(&f) {
            sync.seen.remove(&format!("chat:held:{gid}"));
            continue;
        }
        if resend {
            let mut copies = transcript.copies.clone();
            copies.extend(pending_merge.into_iter().flatten().cloned());
            if !copies.is_empty() {
                value["merges"] = serde_json::to_value(copies)?;
            }
        } else if let Some(copies) = pending_merge {
            value["merges"] = serde_json::to_value(copies)?;
        }
        value.as_object_mut().unwrap().remove("turns");
        value.as_object_mut().unwrap().remove("helper_runs");
        if !resend
            && let Some(summary) = value.get("context_summary")
            && records
                .iter()
                .any(|(_, _, body)| body.value.get("context_summary") == Some(summary))
        {
            value.as_object_mut().unwrap().remove("context_summary");
        }
        let changed = if resend {
            Vec::new()
        } else {
            // The multipart header belongs to the transport. Omitting its
            // loading marker on a normal chat edit is not a field deletion.
            super::core::changed_fields(before.as_ref(), &value).into_iter()
                .filter(|key| key != "initial_tip").collect()
        };
        let tip = turns.last().map(|turn| turn.h.clone());
        let mut delta: Vec<_> = turns
            .into_iter()
            .filter(|turn| resend || !transcript.contains(turn))
            .collect();
        if !saved_branches.is_empty() {
            let mut known: BTreeSet<_> = delta.iter().map(|t| t.h.clone()).collect();
            let mut summaries = Vec::new();
            for (branch, line) in saved_branches {
                if let Some(summary) = &branch.summary
                    && let Some(turn) = prefix_turn(summary.covered, &line)
                {
                    let value = json!({"through": turn.h, "summary": summary});
                    if !records.iter().any(|(_, _, body)| body.value.get("context_summary") == Some(&value))
                        && !summaries.contains(&value)
                    {
                        summaries.push(value);
                    }
                }
                delta.extend(
                    line.into_iter().filter(|turn| (resend || !transcript.contains(turn)) && known.insert(turn.h.clone())),
                );
            }
            for summary in summaries {
                space.put_chat(&gid, json!({"context_summary": summary}), vec!["context_summary".into()], compress)?;
                n += 1;
            }
        }
        // One revision per changed helper lets peers merge concurrent work by run ID.
        // Full resends also carry the helper records learned from other devices.
        let mut helpers = transcript.helper_runs.clone();
        HelperRun::merge(&mut helpers, thread.helper_runs.iter().cloned());
        let known: BTreeMap<_, _> = transcript.helper_runs.iter().map(|run| (&run.id, run)).collect();
        if changed == ["claude_route"] && delta.is_empty() && pending_merge.is_none()
            && value.get("claude_route").is_some() {
            value = json!({"project": project, "claude_route": value["claude_route"]});
        }
        n += publish_chat_updates(
            space,
            &gid,
            value,
            changed,
            delta.into_iter(),
            resend || before.is_none(),
            compress,
        )?;
        for run in helpers.iter().filter(|run| resend || known.get(&run.id).copied() != Some(*run)) {
            space.put_chat(&gid, json!({"project": project, "helper_run": run}), vec!["helper_run".into()], compress)?;
            n += 1;
        }
        sync.resend_chats.remove(&id);
        sync.pending_main.remove(&gid);
        sync.pending_merges.remove(&gid);
        sync.pending_versions.remove(&gid);
        if let Some(tip) = tip && let Some(selected) = sync.selected_versions.get_mut(&gid) {
            *selected = tip;
        }
        sync.seen.remove(&format!("chat:held:{gid}"));
        if let Some(main) = main { sync.main.insert(gid, main); }
        sync.seen.insert(key, f);
    }
    for (id, gid, project) in reads {
        n += reading::publish(sync, space, id, &gid, project)?;
    }
    n += super::bobbin::publish(state, sync, space, &policies)?;
    Ok(n)
}

fn prefix_turn(covered: usize, turns: &[Turn]) -> Option<&Turn> {
    if covered == 0 {
        return None;
    }
    turns.get(covered - 1)
}

fn synced_summary(
    records: &[(&String, &super::core::Envelope, &super::core::Body)],
    line: &[chat::Placed],
) -> Option<crate::compaction::Summary> {
    let since = records
        .iter()
        .rev()
        .find(|(_, _, body)| body.deleted)
        .map(|(_, e, _)| &e.clock);
    records
        .iter()
        .filter(|(_, e, _)| since.is_none_or(|since| &e.clock > since))
        .filter_map(|(_, e, body)| {
            let wire = body.value.get("context_summary")?;
            let summary =
                serde_json::from_value::<crate::compaction::Summary>(wire["summary"].clone())
                    .ok()?;
            let same_prefix = summary.covered > 0
                && line
                    .get(summary.covered - 1)
                    .is_some_and(|t| wire["through"] == t.turn.h);
            (same_prefix && !summary.text.is_empty() && summary.text.len() <= 4096)
                .then_some((summary, &e.clock))
        })
        .max_by(|(left, a), (right, b)| (left.covered, a).cmp(&(right.covered, b)))
        .map(|(summary, _)| summary)
}

/// Keep the project hint on each part for per-device filtering. The first part
/// carries the changed metadata. Remaining parts only claim to change turns.
pub(super) fn publish_chat_updates(
    space: &mut Space,
    id: &str,
    mut metadata: Value,
    changed: Vec<String>,
    turns: impl Iterator<Item = Turn>,
    new: bool,
    compress: bool,
) -> Result<usize> {
    const TARGET: usize = 512 << 10;
    let project = metadata["project"].clone();
    let mut bytes = serde_json::to_vec(&metadata)?.len();
    let mut written = 0;
    // Separate a small, ordinary encrypted header only for large new histories.
    // Older peers still see normal chat records. Small conversations stay one record.
    let turns: Vec<_> = turns.collect();
    let mut fields = changed;
    if new && turns.len() > 4 && turns.iter().map(|t| t.content.len()
        + t.images.iter().map(String::len).sum::<usize>() + 160).sum::<usize>() > TARGET {
        metadata["initial_tip"] = json!(turns.last().unwrap().h);
        space.put_chat(id, metadata, fields, compress)?;
        written += 1;
        metadata = json!({"project": project});
        fields = vec!["turns".into()];
        bytes = 0;
    }
    let mut batch = Vec::new();
    for turn in turns {
        let size = serde_json::to_vec(&turn)?.len() + 1;
        if !batch.is_empty() && bytes + size > TARGET {
            if !new && fields.is_empty() {
                fields.push("turns".into());
            }
            metadata["turns"] = json!(std::mem::take(&mut batch));
            space.put_chat(id, metadata, fields, compress)?;
            written += 1;
            metadata = json!({"project": project});
            fields = vec!["turns".into()];
            bytes = 0;
        }
        bytes += size;
        batch.push(turn);
    }
    if !batch.is_empty() || !fields.is_empty() || new {
        if !batch.is_empty() {
            if !new && fields.is_empty() {
                fields.push("turns".into());
            }
            metadata["turns"] = json!(batch);
        }
        space.put_chat(id, metadata, fields, compress)?;
        written += 1;
    }
    Ok(written)
}

/// Apply what other devices published.
#[cfg(test)]
pub fn import(state: &mut State, space: &Space) -> Result<usize> {
    import_before_sends(state, space, &[])
}

#[cfg(test)]
fn import_before_send(state: &mut State, space: &Space, chat_id: u64) -> Result<usize> {
    import_before_sends(state, space, &[chat_id])
}

/// The indicated chats can incorporate a clean extension before dispatch. Other
/// queued chats retain the ordinary busy-chat protection.
pub(crate) fn import_before_sends(state: &mut State, space: &Space, before_send: &[u64]) -> Result<usize> {
    let Some(sync) = state.space.as_mut() else { return Ok(0) };
    super::model_relay::read_offers(sync,space);
    let n = super::remote::import(sync, space)?;
    let incoming = sync.incoming(space);
    let space = incoming.as_ref().unwrap_or(space);
    project_sync::read_links(state, space);
    project_sync::normalize_bindings(state);
    let Some(mut sync) = state.space.take() else {
        return Ok(0);
    };
    super::remote::deliver(state,&mut sync);
    let mut conflicts = Vec::new();
    let r = import_with(state, &mut sync, space, before_send, &mut conflicts).map(|count| n + count);
    state.space = Some(sync);
    for chat in conflicts {
        crate::engine::preflight::hold(state, chat, "The shared history changed on another device.");
    }
    r
}

/// Whether a merged value differs from what this device last published or applied.
fn applied(sync: &mut SyncState, key: String, v: &Value) -> bool {
    sync.base.get(&key) != Some(v)
}

/// Only the initial prompt can be rebased. Once a request has run, its tool results,
/// retries and continuations all belong to the history used for that request.
pub(crate) fn unsent_prompt(state: &State, id: u64) -> bool {
    let mut tasks = state.queue.iter().filter(|t| t.origin.unwrap_or(state.chat_id) == id);
    let Some(task) = tasks.next() else { return false };
    tasks.next().is_none()
        && matches!(task.mode, crate::state::Mode::Chat | crate::state::Mode::Conversation)
        && task.actual.is_none() && task.steps == 0 && !task.tool_result
        && !task.continuation.pending() && !task.queued_follow_up && !task.subagent
        && task.retry_at.is_none() && task.hold_reason.is_none() && task.schedule.is_none()
}

fn import_with(
    state: &mut State,
    sync: &mut SyncState,
    space: &Space,
    before_send: &[u64],
    conflicts: &mut Vec<u64>,
) -> Result<usize> {
    let mut n = 0;
    let device = me(sync);
    let names: BTreeMap<String, String> = space
        .members()
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect();
    crate::reporting::receive(&mut state.reporting,sync,space,&names);
    crate::libraries::receive(&mut state.libraries,sync,space,&names);
    // Settings.
    for profile in state.bobbins.profiles.values_mut() {
        let id = &profile.draft.checklist_id;
        if !crate::requirements::valid_id(id) {
            continue;
        }
        let key = format!("bobbin-tools/{id}");
        if let Some(v) = space.value(Kind::Settings, &key)
            && applied(sync, format!("settings:{key}"), &v)
            && let Ok(tools) =
                serde_json::from_value::<crate::requirements::List>(v["requirements"].clone())
        {
            if profile.draft.requirements != tools {
                profile.draft.requirements = tools;
                profile.revision = profile.revision.saturating_add(1);
                n += 1;
            }
            sync.base.insert(format!("settings:{key}"), v);
        }
    }
    if let Some(v) = space.value(Kind::Settings, "preferences")
        && applied(sync, "settings:preferences".into(), &v)
    {
        let mut local = serde_json::to_value(&state.preferences)?;
        if let (Some(l), Some(r)) = (local.as_object_mut(), v.as_object()) {
            for (k, val) in r {
                if !LOCAL_PREFS.contains(&k.as_str()) {
                    l.insert(k.clone(), val.clone());
                }
            }
        }
        if let Ok(p) = serde_json::from_value(local) {
            state.preferences = p;
            n += 1;
        }
        sync.base
            .insert("settings:preferences".into(), pref_value(state));
    }
    if let Some(v) = space.value(Kind::Settings, "tuning")
        && applied(sync, "settings:tuning".into(), &v)
        && let Ok(t) = serde_json::from_value(v)
    {
        state.tuning = t;
        sync.base.insert(
            "settings:tuning".into(),
            serde_json::to_value(&state.tuning)?,
        );
        n += 1;
    }
    if let Some(v) = space.value(Kind::Settings, "models")
        && applied(sync, "settings:models".into(), &v)
    {
        if let Ok(f) = serde_json::from_value(v["favorites"].clone()) {
            state.favorites = f;
        }
        if let Ok(h) = serde_json::from_value(v["hidden"].clone()) {
            state.hidden_models = h;
        }
        if let Ok(c) = serde_json::from_value(v["council"].clone()) {
            state.council = c;
        }
        sync.base
            .insert("settings:models".into(), models_value(state));
        n += 1;
    }
    // Skills: the newest wins; a concurrent loser is kept under another name.
    let skills = if sync.switches.skills { space.items(Kind::Skill) } else { vec![] };
    for (name, v) in skills {
        let key = format!("skill:{name}");
        match v {
            Some(v) => {
                if !applied(sync, key.clone(), &v) {
                    continue;
                }
                if let Some(t) = v["text"].as_str() {
                    if state.skills.get(&name).map(String::as_str) != Some(t) {
                        state.skill_grants.remove(&name);
                    }
                    state.skills.insert(name.clone(), t.to_owned());
                    sync.base.insert(key, json!({ "text": t }));
                    n += 1;
                }
                if let Ok(tag) = space.id.keys.tag(Kind::Skill, &name) {
                    for (e, b) in super::core::conflict(&space.store, Kind::Skill, &tag)
                        .iter()
                        .skip(1)
                    {
                        if let Some(t) = b.value["text"].as_str() {
                            let from = names
                                .get(&e.device)
                                .cloned()
                                .unwrap_or_else(|| "another device".into());
                            state
                                .skills
                                .entry(format!("{name} (from {from})"))
                                .or_insert_with(|| t.to_owned());
                        }
                    }
                }
            }
            None => {
                if sync.base.remove(&key).is_some() && state.skills.remove(&name).is_some() {
                    state.skill_grants.remove(&name);
                    n += 1;
                }
            }
        }
    }
    // Memories.
    let projects_dir = Some(state.preferences.projects_dir.trim())
        .filter(|d| !d.is_empty())
        .map(PathBuf::from);
    let policies = Policies::read(space);
    n += project_sync::apply(state, sync, &policies, projects_dir.as_deref());
    n += super::bobbin::receive(sync, space, &policies);
    let mut project_paths = BTreeMap::new();
    for (path, settings) in &sync.projects {
        let home = project_paths.entry(settings.id.clone()).or_insert_with(|| path.clone());
        if crate::projects::prefer_folder(path, home) { *home = path.clone(); }
    }
    for (gid, v) in space.items(Kind::Memory) {
        let local = sync
            .memories
            .iter()
            .find(|(_, g)| **g == gid)
            .map(|(l, _)| *l);
        if local.and_then(|id| state.memories.iter().find(|m| m.id == id))
            .and_then(|m| m.project.as_deref())
            .is_some_and(|p| !sync.project_conversations(Some(p))
                || sync.projects.get(p).is_some_and(|settings| policies.blocked(&settings.id)))
        {
            continue;
        }
        if v.as_ref().and_then(|v| v["project"].as_str())
            .map(|p| project_sync::resolved(&sync.project_aliases, p))
            .is_some_and(|p| policies.blocked(p)
                || project_paths.get(p).is_none_or(|path| !sync.project_conversations(Some(path))))
        {
            continue;
        }
        let key = format!("memory:{gid}");
        match (v, local) {
            (Some(v), _) if !applied(sync, key.clone(), &v) => {}
            (Some(v), local) => {
                let text = v["text"].as_str().unwrap_or("").to_owned();
                let project = v["project"]
                    .as_str()
                    .and_then(|p| project_paths.get(project_sync::resolved(&sync.project_aliases, p)).cloned());
                sync.base.insert(key.clone(), v.clone());
                match local.and_then(|l| state.memories.iter_mut().find(|m| m.id == l)) {
                    Some(m) => {
                        m.text = text;
                        m.project = project;
                    }
                    None => {
                        let id = state.memories.iter().map(|m| m.id).max().unwrap_or(0) + 1;
                        state.memories.push(crate::memory::Memory {
                            id,
                            text,
                            project,
                            saved: v["saved"].as_i64().unwrap_or(0),
                        });
                        sync.memories.insert(id, gid.clone());
                    }
                }
                n += 1;
            }
            (None, Some(l)) => {
                state.memories.retain(|m| m.id != l);
                sync.memories.remove(&l);
                sync.base.remove(&key);
                n += 1;
            }
            (None, None) => {}
        }
    }
    // A synced catalog can update a matching connection. Credentials and endpoints stay local.
    for (pid, _) in space.items(Kind::Provider) {
        let Some(v) = latest_snapshot(space, Kind::Provider, &pid) else {
            continue;
        };
        let base = format!("provider:{pid}");
        if !applied(sync, base.clone(), &v) {
            continue;
        }
        let Some(mut profile) = provider_from_wire(&pid, &v) else {
            continue;
        };
        if state.dismissed_providers.contains(&dismissal_key(&profile)) {
            continue;
        }
        if !profile.protocol.oauth()
            && !profile.needs_auth
            && latest_snapshot(space, Kind::Secret, &pid).is_none()
            && !local_provider_index(state, &profile).is_some_and(|i| state.providers[i].has_saved_key())
        {
            continue;
        }
        profile.needs_auth = true;
        sync.base.insert(base, v);
        if let Some(index) = local_provider_index(state, &profile) {
            state.providers[index].merge_catalog(profile);
        } else {
            if state.providers.iter().any(|p| p.id == pid) {
                // Old versions assigned p1, p2, … independently on each device.
                let Some(original) = legacy_provider_id(&pid) else {
                    continue;
                };
                profile.id = provider_alias(original, &profile);
                if state.providers.iter().any(|p| p.id == profile.id) {
                    continue;
                }
            }
            state.providers.push(profile);
        }
        n += 1;
    }
    n += super::provider_sync::import(state, sync, space);
    // API keys: stored the way this device stores keys (Windows Credential Manager).
    if sync.identity.secrets {
        for (pid, _) in space.items(Kind::Secret) {
            let Some(v) = latest_snapshot(space, Kind::Secret, &pid) else {
                continue;
            };
            if !applied(sync, format!("secret:{pid}"), &v) {
                continue;
            }
            let Some(key) = v["key"].as_str().filter(|k| !k.is_empty()) else {
                continue;
            };
            let Some(profile) = latest_snapshot(space, Kind::Provider, &pid)
                .and_then(|value| provider_from_wire(&pid, &value))
            else {
                continue;
            };
            let valid = if let Some(connection) = v["connection"].as_str() {
                connection == provider_fingerprint(&profile)
            } else {
                // Legacy keys have no binding. A slot with more than one connection cannot
                // assign its key safely.
                space.item(Kind::Provider, &pid).iter().all(|(_, _, body)| {
                    provider_from_wire(&pid, &body.value)
                        .is_some_and(|previous| profile.same_connection(&previous))
                })
            };
            if !valid {
                continue;
            }
            let Some(index) = local_provider_index(state, &profile) else {
                continue;
            };
            let p = &mut state.providers[index];
            if p.has_saved_key() || p.protocol.oauth() {
                sync.base.insert(format!("secret:{pid}"), v);
                continue;
            }
            match p.store_key(key) {
                Ok(()) => {
                    sync.base.insert(format!("secret:{pid}"), v);
                    n += 1;
                }
                Err(e) => sync.log(format!("Couldn't store the API key for {}: {e:#}", p.name)),
            }
        }
    }
    // Schedules made elsewhere are listed but run only on their device.
    let mut remote_schedules = vec![];
    for (sid, v) in space.items(Kind::Schedule) {
        if let Some(v) = v
            && v["runs_on"].as_str() != Some(device.as_str())
        {
            remote_schedules.push((sid, v));
        }
    }
    // Projects made on another device. Where its conversations sync, this device gets a
    // project of its own to hold them (name, description and instructions; the files stay on
    // the other device until file sync), so its chats appear in it rather than loose.
    let mut made = false;
    for (pid, v) in space.items(Kind::Project) {
        if project_sync::resolved(&sync.project_aliases, &pid) != pid {
            sync.remote_projects.remove(&pid);
            continue;
        }
        if policies.deleted(&pid) {
            continue;
        }
        if policies.paused(&pid) {
            if !project_paths.contains_key(&pid) && let Some(mut value) = v {
                value["paused"] = json!(true);
                sync.remote_projects.insert(pid, value);
            }
            continue;
        }
        if let Some(path) = project_paths.get(&pid) {
            // Keep the local copy's name and notes current.
            if let Some(v) = &v
                && let Ok(Some(p)) = crate::projects::existing(path)
            {
                let (name, description, instructions) = (
                    v["name"].as_str().unwrap_or(&p.name),
                    v["description"].as_str().unwrap_or(&p.description),
                    v["instructions"].as_str().unwrap_or(&p.instructions),
                );
                let tools =
                    serde_json::from_value::<crate::requirements::List>(v["requirements"].clone())
                        .unwrap_or_else(|_| p.requirements.clone());
                let p = if tools != p.requirements
                    || (name, description, instructions)
                        != (
                            p.name.as_str(),
                            p.description.as_str(),
                            p.instructions.as_str(),
                        ) {
                    let Ok(p) = crate::projects::update_with_tools(
                        path,
                        name,
                        description,
                        instructions,
                        &tools,
                    ) else {
                        continue;
                    };
                    let _ = crate::projects::library(Some(&p));
                    n += 1;
                    p
                } else {
                    p
                };
                let home = v["home"].as_str().unwrap_or(&device);
                sync.base.insert(
                    format!("project:{pid}"),
                    project_value(&p, &sync.projects[path], home),
                );
            }
            continue;
        }
        let Some(v) = v else {
            sync.remote_projects.remove(&pid);
            continue;
        };
        // The other device's default cannot opt this one in.
        let conversations = sync.switches.conversations && v["conversations"] != false;
        // Only into the folder the person chose (asked on the first sync that brings one).
        if conversations
            && let Some(root) = projects_dir.as_deref()
            && let Some(p) = make_project(root, &pid, &v)
        {
            let settings = ProjectSync {
                id: pid.clone(),
                ..Default::default()
            };
            let home = v["home"].as_str().unwrap_or(&device);
            sync.base
                .insert(format!("project:{pid}"), project_value(&p, &settings, home));
            sync.projects.insert(p.path.clone(), settings);
            project_paths.insert(pid.clone(), p.path);
            sync.remote_projects.remove(&pid);
            made = true;
            n += 1;
            continue;
        }
        sync.remote_projects.insert(pid, v);
    }
    // Chats already brought in loose look again, now that their project exists.
    if made {
        sync.seen.retain(|k, _| !k.starts_with("chatview:"));
    }
    let _ = remote_schedules;
    // Conversations.
    for (gid, v) in space.items(Kind::Chat) {
        if sync.removed_chats.contains(&gid) { continue; }
        let local = sync.chats.iter().find(|(_, g)| **g == gid).map(|(l, _)| *l);
        let mut fast_forward = false;
        if let Some(id) = local {
            // Tombstones carry no project, and a peer can move a chat. Always check
            // the current local binding before considering the incoming one.
            let Some((thread, _)) = state.thread_data(id) else { continue };
            let path = thread.project.as_deref();
            if !sync.project_conversations(path) {
                sync.seen.entry(format!("chat:held:{gid}")).or_default();
                continue;
            }
            if sync.seen.contains_key(&format!("chat:held:{gid}"))
                || path.and_then(|p| sync.projects.get(p)).is_some_and(|p| policies.blocked(&p.id))
                || state.requests.iter().any(|p| p.chat == id) || state.browser_reads.contains_key(&id)
                || sync.remote.waiting_in(id) || !thread.questions.is_empty()
            {
                continue;
            }
            if state.queue.iter().any(|t| t.origin.unwrap_or(state.chat_id) == id) {
                if !sync.switches.before_send || !before_send.contains(&id) || !unsent_prompt(state, id) {
                    continue;
                }
                if v.is_none() {
                    conflicts.push(id);
                    continue;
                }
                fast_forward = true;
            }
        }
        let Some(v) = v else {
            // Deleted elsewhere: remove here unless work is running in it.
            if let Some(l) = local {
                state.forget_thread(l)?;
                sync.remove_chat(l, false);
                n += 1;
            }
            continue;
        };
        if sync.pending_merges.contains_key(&gid) || sync.pending_main.contains(&gid)
            || sync.pending_versions.contains(&gid) {
            continue;
        }
        // In a project waiting for its folder here: wait with it (not loose in Chats).
        let remote_project = v["project"].as_str().map(|p| project_sync::resolved(&sync.project_aliases, p));
        let project = remote_project.and_then(|p| project_paths.get(p));
        if remote_project.is_some_and(|p| policies.blocked(p))
            || !sync.project_conversations(project.map(PathBuf::as_path))
        {
            continue;
        }
        if local.is_none() && remote_project.is_some_and(|p| sync.remote_projects.contains_key(p)) {
            continue;
        }
        // A turn-only part may arrive before the initial metadata.
        if v.as_object().is_some_and(|fields| fields.is_empty()) {
            continue;
        }
        let records = space.item(Kind::Chat, &gid);
        if local==Some(state.chat_id) && project==state.thread.project.as_ref()
            && let Some(changes)=append::apply(sync,state,&gid,state.chat_id,&records) {
            n+=changes;
            continue;
        }
        let origin = records
            .first()
            .map(|r| r.1.device.clone())
            .unwrap_or_default();
        let main = v["main"]
            .as_str()
            .map(str::to_owned)
            .or_else(|| sync.main.get(&gid).cloned());
        if let Some(main) = &main { sync.main.insert(gid.clone(), main.clone()); }
        let mut dropped: BTreeSet<String> = sync.dropped.get(&gid).cloned().unwrap_or_default();
        for r in &records {
            if let Some(list) = r.2.value["dropped"].as_array() {
                dropped.extend(list.iter().filter_map(|x| x.as_str().map(str::to_owned)));
            }
        }
        let transcript = chat::collect(&records);
        let gap_key = format!("chat-gap:{gid}");
        let loading_key = format!("chat-loading:{gid}");
        let partial_key = format!("chat-partial:{gid}");
        let loading = v["initial_tip"].as_str().is_some_and(|tip|
            !transcript.turns.contains_key(tip) && !dropped.contains(tip));
        if loading {
            sync.seen.insert(loading_key.clone(), String::new());
        } else {
            sync.seen.remove(&loading_key);
        }
        let selected = sync.selected_versions.get(&gid).map(String::as_str);
        let mut view = chat::view_transcript(&transcript, &origin, selected.or(main.as_deref()), &dropped);
        let gaps = transcript.has_gaps();
        if gaps || loading {
            // The tree walk only returns root-connected lines. With outstanding parents,
            // accept a clean extension but never replace a selected line by a fallback.
            let anchored = selected.or(main.as_deref()).is_none_or(|tip|
                view.main.iter().any(|p|p.turn.h==tip));
            let previous = local.and_then(|id|state.thread_data(id)).map(|(_,h)|h);
            let extension = previous.is_some_and(|h| !h.is_empty() && view.main.len() >= h.len()
                && h.iter().zip(&view.main).all(|(m,p)| m.role==p.turn.role &&
                    m.content==p.turn.content && m.images==p.turn.images));
            let still_verified=view.main.last().is_some_and(|p|sync.seen.get(&partial_key)==Some(&p.turn.h));
            if !loading && anchored && extension &&
                (still_verified || selected.or(main.as_deref()).is_some() || previous.is_some_and(|h|view.main.len()>h.len())) {
                sync.seen.insert(partial_key.clone(),view.main.last().unwrap().turn.h.clone());
                sync.seen.remove(&gap_key);
            } else {
                sync.seen.insert(gap_key.clone(),String::new());
                sync.seen.remove(&partial_key);
                if !loading || previous.is_some_and(|h|!h.is_empty()) || selected.is_some() {
                    continue;
                }
                // Only import the title, grouping, pin and other metadata during catch-up.
                view.main.clear();
                view.branches.clear();
            }
        } else {
            sync.seen.remove(&gap_key);
            sync.seen.remove(&partial_key);
        }
        if let Some(selected) = selected
            && !view.main.iter().any(|turn| turn.turn.h == selected)
        {
            sync.selected_versions.remove(&gid);
            view = chat::view_transcript(&transcript, &origin, main.as_deref(), &dropped);
        }
        if fast_forward {
            let Some((thread, history)) = local.and_then(|id| state.thread_data(id)) else { continue };
            if thread.project.as_ref() != project
                || !history.iter().zip(&view.main).all(|(m, t)| {
                    m.role == t.turn.role && m.content == t.turn.content && m.images == t.turn.images
                })
            {
                // A divergent edit or move needs an explicit choice before dispatch.
                conflicts.extend(local);
                continue;
            }
            if history.len() >= view.main.len() { continue; }
        }
        let summary = synced_summary(&records, &view.main);
        let branch_summaries: Vec<_> = view.branches.iter().map(|b| synced_summary(&records, &b.turns)).collect();
        let mut chat_view = json!({
            "main": view.main.iter().map(|t| &t.turn.h).collect::<Vec<_>>(),
            "branches": view.branches.iter().map(|b| (b.new_from, b.turns.iter()
                .map(|t| &t.turn.h).collect::<Vec<_>>())).collect::<Vec<_>>(),
            "permissions": view.main.iter().chain(view.branches.iter().flat_map(|branch| &branch.turns))
                .filter_map(|t| t.turn.info.get("permissions").map(|entries| (&t.turn.h, entries)))
                .collect::<Vec<_>>(),
            "summary": summary,
            "branch_summaries": branch_summaries,
            "helper_runs": transcript.helper_runs,
            "meta": [&v["title"], &v["pinned"], &v["archived"], &v["section"], &v["project"], &v["prompt_versions"], &v["prompt_family"], &v["imported_from"], &v["imported_messages"], &v["imported_usage"], &v["title_edited"]],
        });
        // Preserve existing view fingerprints for Classic projects.
        if v["project_lead"] == true { chat_view["project_lead"] = json!(true); }
        if let Some(route) = v.get("claude_route") { chat_view["claude_route"] = route.clone(); }
        let fp = fingerprint(&chat_view);
        if sync.seen.get(&format!("chatview:{gid}")) == Some(&fp) {
            if let Some(id) = local {
                n += reading::receive(state, sync, id, &gid, &records, false);
            }
            if let (Some(id),Some(t))=(local,view.main.last()) && id==state.chat_id &&
                view.main.len()==state.history.len() && line_tip(&state.history)==t.turn.h {
                append::capture(sync,state,&gid,id,&records,&t.turn.h);
            }
            continue;
        }
        sync.seen.insert(format!("chatview:{gid}"), fp);
        let to_messages = |turns: &[chat::Placed]| -> Vec<Message> {
            turns
                .iter()
                .map(|t| Message::new(&t.turn.role, t.turn.content.clone()).with_images(t.turn.images.clone()))
                .collect()
        };
        let id = match local {
            Some(l) => l,
            None => {
                state.serial += 1;
                let id = state.serial;
                state.chats.insert(id, Default::default());
                sync.chats.insert(id, gid.clone());
                id
            }
        };
        let project = project.cloned();
        let imported_model = v["model"]
            .as_str()
            .map(|m| local_thread_model(state, m, &v["model_provider"]));
        let Some((history, thread)) = chat_mut(state, id) else {
            continue;
        };
        let title_or_project_changed = v["title"].as_str().is_some_and(|title| title != thread.title)
            || ((project.is_some() || v.get("project").is_some_and(Value::is_null)) && project != thread.project)
            || (thread.archived && v["archived"].as_bool() == Some(false));
        let helpers_changed = if thread.helper_runs == transcript.helper_runs {
            false
        } else {
            let mut merged = transcript.helper_runs;
            HelperRun::merge(&mut merged, thread.helper_runs.iter().cloned());
            let changed = thread.helper_runs != merged;
            thread.helper_runs = merged;
            changed
        };
        let shared = history.iter().zip(&view.main).take_while(|(m,t)|
            m.role==t.turn.role && m.content==t.turn.content && m.images==t.turn.images).count();
        let messages_changed = shared!=history.len() || shared!=view.main.len();
        if shared < history.len() {
            let mut turns = crate::state::Turns::default();
            let mut results = crate::state::ToolResults::default();
            if thread.summary.as_ref().is_some_and(|s| s.covered > shared) {
                thread.summary = None;
            }
            thread.prompt_versions.retain(|i, _| *i < shared);
            for (i, t) in view.main.iter().enumerate() {
                restore_turn(i, &t.turn.info, &mut turns, &mut results);
            }
            for (&index, turn) in thread.turns.range(..shared) {
                if !turn.permissions.is_empty() || turn.applied.is_some() || !turn.edits.is_empty() {
                    let restored = turns.entry(index).or_default();
                    crate::state::PermissionEvent::merge(&mut restored.permissions, turn.permissions.iter().cloned());
                    // Undo information is local and deliberately omitted on the wire.
                    restored.applied.clone_from(&turn.applied);
                    restored.edits.clone_from(&turn.edits);
                }
            }
            *history = to_messages(&view.main).into();
            thread.turns = turns;
            thread.tool_results = results;
        } else {
            // Keep copy-on-write history pages, local undo and the reader's anchors.
            // Refresh earlier metadata only where published notes have changed.
            for (index, turn) in view.main[..shared].iter().enumerate() {
                if messages_changed && !turn.turn.info.is_null() && turn.turn.info["tool_result"] != true
                    && turn.turn.info != wire_info(turn_info(thread,index))
                    && let Ok(mut updated) = serde_json::from_value::<crate::state::Turn>(turn.turn.info.clone()) {
                    let old=thread.turns.entry(index).or_default();
                    updated.applied.clone_from(&old.applied);
                    updated.edits.clone_from(&old.edits);
                    crate::state::PermissionEvent::merge(&mut updated.permissions,old.permissions.iter().cloned());
                    thread.turns.insert(index,updated);
                    continue;
                }
                if let Some(entries) = turn.turn.info.get("permissions")
                    && let Ok(events) = serde_json::from_value::<Vec<crate::state::PermissionEvent>>(entries.clone())
                {
                    crate::state::PermissionEvent::merge(&mut thread.turns.entry(index).or_default().permissions, events);
                }
            }
            if messages_changed {
                history.extend(to_messages(&view.main[shared..]));
                for (offset,t) in view.main[shared..].iter().enumerate() {
                    restore_turn(shared+offset,&t.turn.info,&mut thread.turns,&mut thread.tool_results);
                }
            }
        }
        if let Some(summary) = summary
            && thread
                .summary
                .as_ref()
                .is_none_or(|current| current.covered <= summary.covered)
        {
            thread.summary = Some(summary);
        }
        if let Some(t) = v["title"].as_str() {
            thread.title = t.to_owned();
            thread.title_edited = v["title_edited"].as_bool().unwrap_or(false);
            thread.project_lead = v["project_lead"].as_bool().unwrap_or(false);
        }
        if let Some(count) = v["imported_messages"].as_u64().and_then(|n| usize::try_from(n).ok()) {
            thread.imported_messages = Some(count);
        }
        if let Some(origin) = v["imported_from"].as_str().filter(|id| id.len() <= 150) {
            thread.imported_from = Some(origin.to_owned());
            thread.claude_route = v.get("claude_route")
                .filter(|r| v["project"].is_string() && r["anchors"].as_array().is_some_and(|a| a.len() <= 256))
                .and_then(|r| serde_json::from_value::<crate::libraries::timeline::routes::Route>(r.clone()).ok())
                .filter(|r| r.valid_for(origin)).map(std::sync::Arc::new);
            if let Ok(usage) = serde_json::from_value::<crate::project_usage::Imported>(v["imported_usage"].clone())
                && usage.model.len() <= 1024 && !usage.model.chars().any(char::is_control) {
                thread.imported_usage = Some(usage);
            }
        }
        if let Some(family) = v["prompt_family"].as_str().filter(|id| !id.is_empty() && id.len() <= 100) {
            thread.prompt_family = Some(family.to_owned());
        }
        thread.pinned = v["pinned"].as_bool().unwrap_or(thread.pinned);
        thread.archived = v["archived"].as_bool().unwrap_or(thread.archived);
        if let Some(s) = v["section"].as_str() {
            thread.section = s.to_owned();
        }
        let versions: BTreeMap<String, crate::state::PromptVersion> =
            serde_json::from_value(v["prompt_versions"].clone()).unwrap_or_default();
        let markers = |line: &[chat::Placed]| line.iter().enumerate()
            .filter(|(_, turn)| turn.turn.role == "user")
            .filter_map(|(i, turn)| {
                let v = versions.get(&turn.turn.h)?;
                (!v.group.is_empty() && v.group.len() <= 100).then(|| (i, v.clone()))
            }).collect::<BTreeMap<_, _>>();
        thread.prompt_versions.extend(markers(&view.main));
        if project.is_some() || v.get("project").is_some_and(Value::is_null) {
            thread.project = project;
        }
        if thread.model.is_empty()
            && let Some(m) = imported_model
        {
            thread.model = m;
        }
        thread.started = true;
        let previous = sync.branches.get(&id).map_or(&[][..], Vec::as_slice);
        let branches: Vec<BranchInfo> = view
            .branches
            .iter()
            .zip(branch_summaries)
            .map(|(b, summary)| BranchInfo {
                id: b.id().to_owned(),
                device: b.device.clone(),
                device_name: names
                    .get(&b.device)
                    .cloned()
                    .unwrap_or_else(|| "another device".into()),
                fork: b.fork,
                messages: to_messages(&b.turns),
                new_from: b.new_from,
                recorded_at_ms: b.turns.iter().map(|place| place.clock.wall).collect(),
                info: b.turns.iter().enumerate().skip(b.fork)
                    .filter(|(_, t)| !t.turn.info.is_null())
                    .map(|(index, t)| (index, t.turn.info.clone())).collect(),
                summary,
                prompt_versions: markers(&b.turns),
                local: None,
            })
            .map(|mut branch| {
                if let Some(old) = previous.iter().find(|old| old.messages == branch.messages && old.local.is_some()) {
                    branch.local = old.local.clone();
                    for (index, info) in &mut branch.info {
                        let Some(fields) = info.as_object_mut() else { continue };
                        for key in ["applied", "edits"] {
                            if let Some(value) = old.info.get(index).and_then(|info| info.get(key)) {
                                fields.insert(key.into(), value.clone());
                            }
                        }
                    }
                }
                branch
            })
            .collect();
        let branches_changed = sync.branches.get(&id).map_or(!branches.is_empty(), |previous| {
            previous.len() != branches.len() || previous.iter().zip(&branches)
                .any(|(a, b)| a.id != b.id || a.fork != b.fork || a.messages != b.messages)
        });
        let before = previous.len();
        let after = branches.len();
        let added = branches.iter().filter(|branch| !previous.iter().any(|old| old.id == branch.id)).count();
        if branches.is_empty() {
            sync.branches.remove(&id);
        } else {
            sync.branches.insert(id, branches);
        }
        let updated = messages_changed || branches_changed || helpers_changed || local.is_none();
        if updated {
            state.note_synced_chat(id, local.is_none());
        }
        reading::receive(state, sync, id, &gid, &records, updated);
        if before != after || added > 0 {
            crate::diagnostics::sync(state, id, crate::diagnostics::SyncDecision::BranchesChanged { before, after, added }, vec![]);
        }
        if local.is_none() || title_or_project_changed {
            crate::diagnostics::synced_title(state, id, local.is_none());
        }
        if let Some(t)=view.main.last() {append::capture(sync,state,&gid,id,&records,&t.turn.h);}
        // What's shown now matches what's published: don't publish it back unchanged.
        if let Some(last) = view.main.iter().rev().find(|p|p.turn.role=="assistant" && p.turn.info["failed"]!=true && p.turn.info["subagent"]!=true) {
            let path = state.thread_data(id).and_then(|(t,_)|t.project.clone());
            let at = last.turn.info["reply_at"].as_i64().unwrap_or((last.clock.wall/1000) as i64);
            state.placement.remember(id,path.as_deref(),at.min(crate::automation::now()),&last.device);
        }
        n += 1;
    }
    Ok(n)
}

fn restore_turn(index: usize, info: &Value, turns: &mut crate::state::Turns,
    results: &mut crate::state::ToolResults) {
    if info["tool_result"] == true {
        results.insert(index);
    } else if !info.is_null() && let Ok(mut turn) = serde_json::from_value::<crate::state::Turn>(info.clone()) {
        // A remote Undo entry points at files on a different device.
        turn.applied = None;
        turn.edits.clear();
        turns.insert(index, turn);
    }
}

/// Choices at a diverging user prompt. The prompt hashes give the same order
/// whichever line is open, without changing the shared main branch.
pub(crate) fn prompt_choices(state: &State, chat: u64, index: usize) -> Vec<Option<&BranchInfo>> {
    let Some((thread, history)) = state.thread_data(chat) else { return Vec::new() };
    let mut choices: Vec<_> = state.space.as_ref().and_then(|sync| sync.branches.get(&chat))
        .into_iter().flatten()
        .filter(|b| b.fork == index && b.is_prompt_version(history, thread))
        .map(|b| (b.id.clone(), Some(b))).collect();
    if !choices.is_empty() {
        choices.push((line_tip(history.iter().take(index + 1)), None));
        choices.sort_by(|a, b| a.0.cmp(&b.0));
        choices.dedup_by(|a, b| a.0 == b.0);
    }
    choices.into_iter().map(|(_, choice)| choice).collect()
}

pub(crate) fn switch_version(state: &mut State, chat: u64, branch: &str) -> Result<()> {
    anyhow::ensure!(state.chat_id == chat, "Open this conversation before switching versions");
    anyhow::ensure!(!state.queue.iter().any(|task| task.origin.unwrap_or(chat) == chat)
        && !state.requests.iter().any(|request| request.chat == chat)
        && !state.browser_reads.contains_key(&chat),
        "Finish this conversation's work before switching versions");
    let previous = state.conversation(chat)?;
    let sync = state.space.as_mut().context("Sync isn't set up")?;
    anyhow::ensure!(!sync.remote.waiting_in(chat), "Wait for this conversation's remote job to finish");
    let gid = sync.chats.get(&chat).cloned().context("This chat isn't synced")?;
    let list = sync.branches.get_mut(&chat).context("This conversation has no other versions")?;
    let at = list.iter().position(|b| b.id == branch)
        .context("This branch changed. Review the latest branches before switching")?;
    let next = &list[at];
    let fork = next.fork;
    anyhow::ensure!(previous.history.len() >= fork
        && previous.history.iter().take(fork).eq(next.messages.iter().take(fork)),
        "The conversation changed before the version could open");

    let mut saved = previous.clone();
    saved.history = Default::default();
    saved.thread.turns.clear();
    saved.thread.summary = None;
    saved.thread.prompt_versions.clear();
    saved.thread.helper_runs.clear();
    let outgoing = BranchInfo {
        id: line_tip(previous.history.iter().take(fork.saturating_add(1))),
        device: sync.identity.device.id.clone(),
        device_name: sync.identity.device.name.clone(),
        fork,
        new_from: fork,
        messages: previous.history.to_vec(),
        info: (0..previous.history.len()).filter_map(|i| {
            let info = turn_info(&previous.thread, i);
            (!info.is_null()).then_some((i, info))
        }).collect(),
        summary: previous.thread.summary.clone(),
        prompt_versions: previous.thread.prompt_versions.clone(),
        local: Some(saved),
        ..Default::default()
    };
    let next = std::mem::replace(&mut list[at], outgoing);
    for branch in list.iter_mut() {
        if branch.fork >= fork {
            branch.new_from = branch.merge_from();
            branch.fork = branch.messages.iter().zip(&next.messages)
                .take_while(|(a, b)| a == b).count();
        }
    }
    sync.selected_versions.insert(gid.clone(), line_tip(&next.messages));
    sync.pending_versions.insert(gid);
    crate::computer_use::stop(Some(chat));

    let has_local = next.local.is_some();
    let mut incoming = next.local.unwrap_or_default();
    let mut thread = incoming.thread;
    thread.title = previous.thread.title;
    thread.title_edited = previous.thread.title_edited;
    thread.project_lead = previous.thread.project_lead;
    thread.started = previous.thread.started;
    thread.pinned = previous.thread.pinned;
    thread.archived = previous.thread.archived;
    thread.section = previous.thread.section;
    thread.project = previous.thread.project;
    thread.prompt_family = previous.thread.prompt_family;
    thread.forked_from = previous.thread.forked_from;
    HelperRun::merge(&mut thread.helper_runs, previous.thread.helper_runs);
    thread.imported_from = previous.thread.imported_from;
    thread.claude_route = previous.thread.claude_route;
    thread.imported_messages = previous.thread.imported_messages;
    thread.imported_usage = previous.thread.imported_usage;
    thread.model = previous.thread.model;
    thread.compaction = previous.thread.compaction;
    thread.summary = next.summary.or_else(|| previous.thread.summary.filter(|summary| summary.covered <= fork));
    thread.prompt_versions = next.prompt_versions;
    for (i, version) in previous.thread.prompt_versions.into_iter().take_while(|(i, _)| *i < fork) {
        thread.prompt_versions.entry(i).or_insert(version);
    }
    thread.turns = previous.thread.turns.into_iter().take_while(|(i, _)| *i < fork).collect();
    thread.tool_results = previous.thread.tool_results.into_iter().take_while(|i| *i < fork).collect();
    for (&index, info) in next.info.range(fork..) {
        if has_local && info["tool_result"] != true
            && let Ok(turn) = serde_json::from_value::<crate::state::Turn>(info.clone())
        {
            thread.turns.insert(index, turn);
        } else {
            restore_turn(index, info, &mut thread.turns, &mut thread.tool_results);
        }
    }
    incoming.thread = thread;
    state.history = next.messages.into();
    state.thread = incoming.thread;
    state.goal = incoming.goal;
    state.plan = incoming.plan;
    state.attachment = None;
    state.pending = None;
    Ok(())
}

/// Append the branch's unmerged messages and publish which source turns they came from.
pub fn merge_branch(state: &mut State, chat: u64, branch: &str) -> Result<Option<usize>> {
    anyhow::ensure!(!state.queue.iter().any(|task| task.origin.unwrap_or(state.chat_id) == chat),
        "Finish or remove this chat's queued work before merging a branch");
    let sync = state.space.as_ref().context("Sync isn't set up")?;
    let gid = sync.chats.get(&chat).cloned().context("This chat isn't synced")?;
    let b = sync.branches.get(&chat).and_then(|list| list.iter().find(|b| b.id == branch))
        .cloned().context("This branch has already changed or been merged")?;
    let from = b.merge_from();
    let (history, thread) = chat_mut(state, chat).context("Chat no longer exists")?;
    anyhow::ensure!(from < b.messages.len() && b.messages.get(..b.fork).is_some()
        && history.iter().take(b.fork).eq(b.messages.iter().take(b.fork)),
        "The chat history has changed. Sync and review the branch again before merging");
    if b.is_prompt_version(history, thread) {
        return Ok(None);
    }

    let hash = |parent: &str, m: &Message| chat::turn_hash(parent, &m.role, &m.content, &m.images);
    let mut copy = history.iter().fold(String::new(), |parent, m| hash(&parent, m));
    let mut source = b.messages[..from].iter().fold(String::new(), |parent, m| hash(&parent, m));
    let mut receipts = BTreeSet::new();
    for (offset, message) in b.messages.into_iter().skip(from).enumerate() {
        source = hash(&source, &message);
        copy = hash(&copy, &message);
        receipts.insert(chat::MergeCopy { source: source.clone(), copy: copy.clone() });
        if let Some(info) = b.info.get(&(from + offset)) {
            restore_turn(history.len(), info, &mut thread.turns, &mut thread.tool_results);
        }
        history.push(message);
    }
    let count = receipts.len();
    let sync = state.space.as_mut().unwrap();
    sync.main.insert(gid.clone(), copy);
    sync.selected_versions.remove(&gid);
    sync.pending_merges.entry(gid.clone()).or_default().extend(receipts);
    if let Some(list) = sync.branches.get_mut(&chat) {
        list.retain(|b| b.id != branch);
    }
    sync.seen.remove(&format!("chatview:{gid}"));
    sync.wanted = Some(Want::Now);
    state.note_thread_update(chat);
    crate::diagnostics::sync(state, chat, crate::diagnostics::SyncDecision::BranchMerged { messages: count }, vec![]);
    Ok(Some(count))
}

/// Make a branch the main one (the old main becomes a branch).
pub fn make_main(state: &mut State, chat: u64, branch: &str) -> Result<()> {
    let sync = state.space.as_mut().context("Sync isn't set up")?;
    let gid = sync
        .chats
        .get(&chat)
        .cloned()
        .context("This chat isn't synced")?;
    let b = sync
        .branches
        .get(&chat)
        .and_then(|list| list.iter().find(|b| b.id == branch))
        .context("No such branch")?
        .clone();
    // The branch's tip: its last message's hash.
    let lines: Vec<_> = b
        .messages
        .iter()
        .map(|m| {
            (
                m.role.clone(),
                m.content.clone(),
                m.images.clone(),
                Value::Null,
            )
        })
        .collect();
    let tip = chat::chain(&lines)
        .last()
        .map(|t| t.h.clone())
        .context("Empty branch")?;
    sync.main.insert(gid.clone(), tip);
    sync.selected_versions.remove(&gid);
    sync.pending_main.insert(gid.clone());
    sync.seen.remove(&format!("chatview:{gid}"));
    sync.seen.remove(&format!("chat:{gid}"));
    // Show it now; the next sync publishes the choice.
    if let Some((history, thread)) = chat_mut(state, chat) {
        if thread.summary.as_ref().is_some_and(|summary| summary.covered > b.fork) {
            thread.summary = None;
        }
        *history = b.messages.clone().into();
        thread.turns.retain(|i, _| *i < b.fork);
        thread.tool_results.retain(|i| *i < b.fork);
        thread.prompt_versions.retain(|i, _| *i < b.fork);
        for (index, info) in &b.info {
            restore_turn(*index, info, &mut thread.turns, &mut thread.tool_results);
        }
    }
    state.space.as_mut().unwrap().wanted = Some(Want::Now);
    Ok(())
}

/// Hide a branch everywhere.
pub fn delete_branch(state: &mut State, chat: u64, branch: &str) -> Result<()> {
    let sync = state.space.as_mut().context("Sync isn't set up")?;
    let gid = sync
        .chats
        .get(&chat)
        .cloned()
        .context("This chat isn't synced")?;
    sync.dropped
        .entry(gid.clone())
        .or_default()
        .insert(branch.to_owned());
    if let Some(list) = sync.branches.get_mut(&chat) {
        list.retain(|b| b.id != branch);
    }
    sync.seen.remove(&format!("chat:{gid}"));
    sync.seen.remove(&format!("chatview:{gid}"));
    sync.wanted = Some(Want::Now);
    Ok(())
}

/// Exchange records with every transport.
pub(super) async fn pass(
    state: &mut State,
    space: &mut Space,
    transports: &[(usize, Transport)],
    deadline: Option<tokio::time::Instant>,
) -> (usize, usize, Vec<String>, Vec<String>, bool) {
    let mut got = 0;
    let mut out = 0;
    let mut errors = vec![];
    let mut away = vec![];
    let mut more = false;
    let names: BTreeMap<String, String> = space
        .members()
        .into_iter()
        .map(|m| (m.id, m.name))
        .collect();
    if let Some(s)=state.space.as_mut() {s.status.checked.clear();}
    for (position, (i, t)) in transports.iter().enumerate() {
        // A navigation or send gets one network budget across both passes.
        // Reserve a share for later peers even if the first device is asleep.
        let limit = match deadline {
            Some(end) => end.saturating_duration_since(tokio::time::Instant::now())
                .div_f64((transports.len() - position) as f64),
            None => std::time::Duration::from_secs(30),
        };
        if limit.is_zero() { more = true; break; }
        let mut progress = state
            .space
            .as_ref()
            .and_then(|s| s.links.get(*i))
            .map(|l| l.progress.clone())
            .unwrap_or_default();
        let focus = state.space.as_ref().and_then(|s| {
            let target = match t {
                Transport::Peer(client) => client.device.as_ref().and_then(|d| s.direct_runs.get(d)),
                _ => None,
            };
            s.chats.get(&target.map_or(state.chat_id, |&(chat, _)| chat))
        }).map(String::as_str);
        // A direct peer has already acknowledged these particular job records.
        // Do not also enqueue them at the shared host, even on a later refresh.
        if matches!(t,Transport::Hosted(c) if c.is_point()) && let Some(s)=&state.space {
            for (rid,e) in &space.store.records {
                if e.kind!=Kind::Settings || e.device!=space.id.device.id || progress.pushed.contains(rid){continue;}
                if let Some(body)=space.store.bodies.get(rid) && let Some(to)=super::remote::point_destination(space,body)
                    && s.links.iter().any(|l|matches!(&l.place,Place::Peer{device:Some(d),..} if d==&to) && l.progress.pushed.contains(rid)) {
                    progress.pushed.insert(rid.clone());
                }
            }
        }
        let result = tokio::time::timeout(limit, super::transport::sync_selected(space,t,&mut progress,focus)).await;
        if let Some(l) = state.space.as_mut().and_then(|s| s.links.get_mut(*i)) {
            l.progress = progress;
        }
        match result {
            Ok(Ok(o)) => {
                if !o.more && let Some(s)=state.space.as_mut() {
                    let name=match t {
                        Transport::Peer(c) => c.device.as_ref().and_then(|id|names.get(id)).cloned()
                            .unwrap_or_else(||"Paired device".into()),
                        Transport::Folder(_)=>"Shared folder".into(),
                        _=>"Sync store".into(),
                    };
                    s.status.checked.insert(*i,name);
                }
                got += o.received;
                out += o.sent;
                more |= o.more;
            }
            // Another device on the network that's off or asleep isn't an error by itself.
            Ok(Err(e)) if super::peer::offline(&e) => away.push(match t {
                Transport::Peer(c) => c
                    .device
                    .as_ref()
                    .and_then(|d| names.get(d).cloned())
                    .unwrap_or_else(|| c.addr.clone()),
                _ => t.label(),
            }),
            Ok(Err(e)) => errors.push(format!("{}: {e:#}", t.label())),
            Err(_) => errors.push(format!("{}: timed out after {} ms", t.label(), limit.as_millis())),
        }
    }
    (got, out, errors, away, more)
}

/// One full round. Fetch first (so this device knows what exists), publish what changed here
/// (measured against what it last published or applied), send that, then apply everything
/// merged. `quick` limits each transport to a short wait (before sending a message).
#[cfg(test)]
pub async fn round(
    state: &mut State,
    space: &mut Space,
    transports: &[(usize, Transport)],
    quick: bool,
) -> Result<(usize, usize)> {
    space.advertise_deflate()?;
    let deadline = quick.then(|| tokio::time::Instant::now() + std::time::Duration::from_secs(3));
    let mut received = 0;
    let mut sent = 0;
    let (r1, s1, mut errors, mut away, mut more) = pass(state, space, transports, deadline).await;
    received += r1;
    sent += s1;
    if export(state, space)? > 0 {
        let (r2, s2, e2, a2, m2) = pass(state, space, transports, deadline).await;
        received += r2;
        sent += s2;
        if deadline.is_none_or(|end| tokio::time::Instant::now() < end) || s2 + r2 > 0 {
            errors = e2;
            away = a2;
        }
        more = m2;
    }
    import(state, space)?;
    record_progress(state, received, sent, errors, away, more, transports.len());
    Ok((received, sent))
}

#[derive(Clone)]
pub(crate) struct Confirmation {
    pub chat:u64, pub gid:String, pub at:i64, pub history:crate::state::History,
    pub place:Place, pub name:String,
}

/// Compare only the open conversation against actual receipts after applying the
/// worker's results, so an edit during transport cannot inherit an older check.
pub(super) fn confirm_open(state:&mut State,space:&Space) {
    let Some(s)=state.space.as_ref() else {return};
    let chat=state.chat_id;
    let Some(gid)=s.chats.get(&chat) else {return};
    let records=space.item(Kind::Chat,gid);
    if records.is_empty() || s.history_gap(chat) || s.paused || !s.project_conversations(state.thread.project.as_deref())
        || s.seen.contains_key(&format!("chat:held:{gid}")) {return}
    let host=state.chat_host(chat);
    let Some((link,name))=s.status.checked.iter().find_map(|(i,name)|{
        let l=s.links.get(*i)?;
        if let Place::Peer {device:Some(id),..}=&l.place {
            if host.is_some_and(|h|h!=id) || s.source_paused(id){return None;}
        } else if host.is_some(){return None;}
        // A pending read receipt does not mean the peer is missing any messages.
        records.iter().all(|(rid,_,body)|l.progress.pushed.contains(*rid) || reading::receipt(body).is_some()).then_some((l,name))
    }) else {return};
    let c=Confirmation{chat,gid:gid.clone(),at:crate::automation::now(),history:state.history.clone(),
        place:link.place.clone(),name:name.clone()};
    state.space.as_mut().unwrap().confirmed=Some(c);
}

pub(super) fn record_progress(
    state: &mut State,
    received: usize,
    sent: usize,
    errors: Vec<String>,
    mut away: Vec<String>,
    more: bool,
    transport_count: usize,
) {
    let Some(sync) = state.space.as_mut() else { return };
    sync.status.all_checked = transport_count > 0 && !more && errors.is_empty() && away.is_empty();
    // Keep the global offline notice and retry policy limited to total outages.
    if away.len() < transport_count {
        away.clear();
    }
    sync.status.syncing = more && !sync.paused;
    if away.is_empty() && (errors.is_empty() || errors.len() < transport_count) {
        sync.status.last_ok = Some(crate::automation::now());
    }
    sync.status.error = (!errors.is_empty()).then(|| errors.join("; "));
    sync.status.waiting = away;
    if received + sent > 0 {
        sync.log(format!(
            "{}: received {received}, sent {sent}",
            crate::automation::local_time(crate::automation::now())
        ));
    }
    if let Some(e) = &sync.status.error {
        let e = e.clone();
        sync.log(format!("Couldn't sync: {e}"));
    }
}

#[cfg(test)]
mod conversation_tests;

#[cfg(test)]
mod tests {
    use super::super::transport::Hub;
    use super::*;

    fn device_state(space: &Space) -> State {
        let mut s = State::default();
        s.space = Some(SyncState::new(space.id.clone()));
        s
    }

    use crate::sync::space::tests::joined;

    fn say(state: &mut State, role: &str, text: &str) {
        state.history.push(Message::new(role, text));
        state.thread.title = "Chat".into();
    }

    #[test]
    fn partial_contact_cannot_confirm_history_even_when_the_global_notice_is_quiet() -> Result<()> {
        let mut state = device_state(&Space::create("Desktop", None)?);
        record_progress(&mut state, 1, 1, vec![], vec!["Phone".into()], false, 2);
        let status = &state.space.as_ref().unwrap().status;
        assert!(status.waiting.is_empty());
        assert!(status.last_ok.is_some());
        assert!(!status.all_checked);
        record_progress(&mut state, 1, 1, vec![], vec![], true, 2);
        assert!(!state.space.as_ref().unwrap().status.all_checked);
        record_progress(&mut state, 0, 0, vec![], vec![], false, 2);
        assert!(state.space.as_ref().unwrap().status.all_checked);
        Ok(())
    }

    fn queue_prompt(state: &mut State, chat: u64) -> Result<()> {
        state.serial += 1;
        state.queue.push_back(serde_json::from_value(json!({
            "origin": chat, "id": state.serial, "text": "Continue", "mode": "Chat",
            "model": "local", "context": "", "steering": []
        }))?);
        Ok(())
    }

    #[tokio::test]
    async fn before_send_only_advances_a_clean_unsent_chat() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        say(&mut a, "user", "Original prompt");
        say(&mut a, "assistant", "Shared answer");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let id = *b.chats.keys().next().unwrap();
        b.switch_chat(Some(id))?;
        b.thread.turns.entry(1).or_default().applied = Some(crate::state::Applied::default());
        queue_prompt(&mut b, id)?;
        say(&mut a, "user", "Another device continued");
        say(&mut a, "assistant", "Latest context");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, true).await?;
        assert_eq!(b.history.len(), 2, "ordinary imports leave queued work alone");
        import_before_send(&mut b, &phone, id + 1)?;
        assert_eq!(b.history.len(), 2, "an unrelated send cannot change this chat");
        b.queue[0].actual = Some("running".into());
        import_before_send(&mut b, &phone, id)?;
        b.queue[0].actual = None;
        b.queue[0].tool_result = true;
        import_before_send(&mut b, &phone, id)?;
        b.queue[0].tool_result = false;
        b.space.as_mut().unwrap().switches.before_send = false;
        import_before_send(&mut b, &phone, id)?;
        assert_eq!(b.history.len(), 2);

        b.space.as_mut().unwrap().switches.before_send = true;
        import_before_send(&mut b, &phone, id)?;
        assert_eq!(b.history, a.history);
        assert_eq!(b.queue[0].text, "Continue");
        assert!(b.thread.turns[&1].applied.is_some(), "retain local undo data on the shared prefix");
        assert!(b.space.as_ref().unwrap().branches.is_empty());

        say(&mut a, "user", "Desktop fork");
        say(&mut b, "user", "Phone fork");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, true).await?;
        import_before_send(&mut b, &phone, id)?;
        assert_eq!(b.history.last().unwrap().content, "Phone fork");
        assert!(crate::engine::preflight::held(&b.queue[0]));
        b.queue.clear();
        import(&mut b, &phone)?;
        assert_eq!(b.history.last().unwrap().content, "Desktop fork");
        assert_eq!(b.space.as_ref().unwrap().branches[&id][0].messages.last().unwrap().content, "Phone fork");
        Ok(())
    }

    #[tokio::test]
    async fn opting_out_after_sharing_keeps_local_edits_and_rejoins_as_a_branch() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let path = crate::projects::create_described(&root.join("source"), "Notes", "")?.path;
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        b.preferences.projects_dir = root.join("imports").display().to_string();
        a.thread.project = Some(path.clone());
        say(&mut a, "user", "Shared prompt");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let id = *b.chats.keys().next().unwrap();
        let local = b.chats[&id].thread.project.clone().unwrap();
        b.space.as_mut().unwrap().projects.get_mut(&local).unwrap().conversations = Some(false);
        b.chats.get_mut(&id).unwrap().history.push(Message::new("assistant", "Local only"));
        say(&mut a, "assistant", "Desktop addition");
        a.switch_chat(None)?;
        a.thread.project = Some(path);
        say(&mut a, "user", "New shared chat");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut desktop, &network, false).await?;
        assert_eq!(b.chats.len(), 1, "the opted-out project must not import new chats");
        assert_eq!(b.chats[&id].history.last().unwrap().content, "Local only");
        assert!(a.space.as_ref().unwrap().branches.is_empty(), "no private edits leaked");
        b = serde_json::from_value(serde_json::to_value(&b)?)?;
        let sync = b.space.as_mut().unwrap();
        sync.switches.conversations = false;
        sync.projects.get_mut(&local).unwrap().conversations = Some(true);
        import(&mut b, &phone)?;
        assert_eq!(b.chats[&id].history.last().unwrap().content, "Local only", "publish before replacing");
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(b.chats.len(), 2, "local project override wins over global off");
        assert_eq!(b.chats[&id].history.last().unwrap().content, "Desktop addition");
        assert_eq!(b.space.as_ref().unwrap().branches[&id][0].messages.last().unwrap().content, "Local only");
        Ok(())
    }

    #[tokio::test]
    async fn local_chat_removal_is_durable_and_only_the_original_host_can_delete_everywhere() -> Result<()> {
        use crate::threads::DeleteScope;
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut laptop = joined(&mut desktop, "Laptop");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        let mut c = device_state(&laptop);
        say(&mut a, "user", "Shared prompt");
        say(&mut a, "assistant", "Reply");
        let original = a.chat_id;
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut c, &mut laptop, &network, false).await?;
        let gid = a.space.as_ref().unwrap().chats[&original].clone();
        let copy = *b.chats.keys().next().unwrap();
        let open = *c.chats.keys().next().unwrap();
        assert_eq!(a.delete_scope(original), DeleteScope::Origin);
        assert_eq!(b.delete_scope(copy), DeleteScope::Replica);
        assert!(b.delete_chat(copy, true).is_err());
        assert!(b.thread_data(copy).is_some());
        // A member publishing a deletion directly still does not own this ID.
        phone.delete(Kind::Chat, &gid)?;
        assert!(phone.value(Kind::Chat, &gid).is_some());
        b.delete_chat(copy, false)?;
        let mut b: State = serde_json::from_slice(&serde_json::to_vec(&b)?)?;
        say(&mut a, "user", "More work");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert!(b.chats.is_empty());
        assert!(phone.value(Kind::Chat, &gid).is_some());
        round(&mut c, &mut laptop, &network, false).await?;
        c.switch_chat(Some(open))?;
        assert_eq!(c.history.len(), 3);
        a.delete_chat(original, true)?;
        let mut a: State = serde_json::from_slice(&serde_json::to_vec(&a)?)?;
        round(&mut a, &mut desktop, &network, false).await?;
        assert!(desktop.value(Kind::Chat, &gid).is_none());
        laptop.put(Kind::Chat, &gid, json!({"title":"A late offline edit"}))?;
        c.thread.title = "Local edit before reconnect".into();
        round(&mut c, &mut laptop, &network, false).await?;
        assert!(c.thread_data(open).is_none());
        assert!(c.chats.is_empty() && c.history.is_empty());
        round(&mut b, &mut phone, &network, false).await?;
        assert!(phone.value(Kind::Chat, &gid).is_none());
        assert!(b.chats.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn removing_a_host_copy_only_does_not_publish_a_delete() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut pc = Space::create("PC", None)?;
        let mut phone = joined(&mut pc, "Phone");
        let mut a = device_state(&pc);
        let mut b = device_state(&phone);
        say(&mut a, "user", "Keep on phone");
        round(&mut a, &mut pc, &network, false).await?;
        a.delete_chat(a.chat_id, false)?;
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(b.chats.len(), 1);
        assert!(a.chats.is_empty());
        let identity = pc.id.clone();
        disconnect(&mut a);
        a.space = Some(reconnect(&mut a, identity));
        round(&mut a, &mut pc, &network, false).await?;
        assert!(a.chats.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn global_opt_out_holds_new_chats_and_remote_tombstones() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        say(&mut a, "user", "Shared prompt");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let id = *b.chats.keys().next().unwrap();
        let gid = b.space.as_ref().unwrap().chats[&id].clone();
        b.space.as_mut().unwrap().switches.conversations = false;
        b.chats.get_mut(&id).unwrap().history.push(Message::new("assistant", "Private answer"));
        desktop.delete(Kind::Chat, &gid)?;
        a.switch_chat(None)?;
        say(&mut a, "user", "Second prompt");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert!(phone.value(Kind::Chat, &gid).is_none(), "tombstone received");
        assert_eq!(b.chats.len(), 1);
        assert_eq!(b.chats[&id].history.last().unwrap().content, "Private answer");
        b.space.as_mut().unwrap().switches.conversations = true;
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(b.chats[&id].history.last().unwrap().content, "Private answer");
        assert_eq!(b.chats.len(), 2);
        Ok(())
    }

    #[tokio::test]
    async fn remote_project_deletion_cannot_remove_an_opted_out_chat_or_its_files() -> Result<()> {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let path = crate::projects::create_described(&root.join("source"), "Notes", "")?.path;
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        b.preferences.projects_dir = root.join("imports").display().to_string();
        a.thread.project = Some(path.clone());
        say(&mut a, "user", "Shared prompt");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let id = *b.chats.keys().next().unwrap();
        let local = b.chats[&id].thread.project.clone().unwrap();
        std::fs::write(local.join("private.txt"), "keep")?;
        b.space.as_mut().unwrap().projects.get_mut(&local).unwrap().conversations = Some(false);
        b.chats.get_mut(&id).unwrap().history.push(Message::new("assistant", "My private work"));
        project_sync::request_delete(&mut a, &path, true)?;
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(b.chats[&id].history.last().unwrap().content, "My private work");
        b.space.as_mut().unwrap().projects.get_mut(&local).unwrap().conversations = Some(true);
        round(&mut b, &mut phone, &network, false).await?;
        assert!(local.join("private.txt").is_file());
        assert!(b.chats.contains_key(&id));
        assert!(b.space.as_ref().unwrap().activity.iter().any(|m| m.contains("local-only chats")));
        project_sync::request_delete(&mut b, &local, false)?;
        round(&mut b, &mut phone, &network, false).await?;
        assert!(local.join("private.txt").is_file(), "a peer cannot expand the local confirmation");
        assert!(crate::projects::existing(&local)?.is_none());
        assert!(!b.chats.contains_key(&id));
        Ok(())
    }

    #[tokio::test]
    async fn helpers_converge_after_concurrent_updates_stale_replay_and_full_resend() -> Result<()> {
        use crate::state::HelperStatus;
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        say(&mut a, "user", "Review the project");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let gid = a.space.as_ref().unwrap().chats[&a.chat_id].clone();
        let id = *b.space.as_ref().unwrap().chats.keys().next().unwrap();
        assert!(b.thread_data(id).unwrap().0.helper_runs.is_empty());

        // Task numbers are local. Independent helpers may have exactly the same number.
        let first = a.start_helper(a.chat_id, 1, "desktop-model", "Check the data")?;
        let running = a.thread.helper_runs[0].clone();
        let second = b.start_helper(id, 1, "phone-model", "Check the copy")?;
        b.finish_helper(&second, HelperStatus::NeedsLead, "Needs a source".into(), crate::automation::now());
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        a.finish_helper(&first, HelperStatus::Completed, "Data checked".into(), crate::automation::now());
        round(&mut a, &mut desktop, &network, false).await?;
        // A reconnected peer sends the older 'running' snapshot after the completion.
        phone.put_chat(&gid, json!({"project": null, "helper_run": running}), vec!["helper_run".into()], false)?;
        round(&mut b, &mut phone, &network, false).await?;
        a.space.as_mut().unwrap().resend_chats.insert(a.chat_id);
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let (thread, messages) = b.thread_data(id).unwrap();
        assert_eq!(thread.helper_runs, a.thread.helper_runs);
        assert_eq!(thread.helper_runs.len(), 2);
        assert!(thread.helper_runs.iter().any(|r| r.id == first && r.status == HelperStatus::Completed && r.result == "Data checked"));
        assert!(thread.helper_runs.iter().any(|r| r.id == second && r.status == HelperStatus::NeedsLead));
        assert_eq!(messages, &a.history);
        assert!(b.space.as_ref().unwrap().branches.is_empty());
        assert!(desktop.item(Kind::Chat, &gid).iter().all(|r| r.2.value.get("helper_run").is_none() || r.2.value.get("turns").is_none()));
        let count = desktop.item(Kind::Chat, &gid).len();
        round(&mut a, &mut desktop, &network, false).await?;
        assert_eq!(desktop.item(Kind::Chat, &gid).len(), count);
        Ok(())
    }

    #[tokio::test]
    async fn summary_only_changes_sync_and_a_full_resend_preserves_turn_identity() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        say(&mut a, "user", "Keep the old context");
        say(&mut a, "assistant", "Kept");
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let gid = a.space.as_ref().unwrap().chats[&a.chat_id].clone();
        let id = *b.space.as_ref().unwrap().chats.keys().next().unwrap();
        assert!(b.thread_data(id).unwrap().0.summary.is_none());
        a.thread.summary = Some(crate::compaction::Summary {
            covered: 2,
            text: "Exact summary".into(),
        });
        round(&mut a, &mut desktop, &network, false).await?;
        let records = desktop.item(Kind::Chat, &gid);
        assert!(records.last().unwrap().2.value.get("turns").is_none());
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(
            b.thread_data(id).unwrap().0.summary.as_ref().unwrap().text,
            "Exact summary"
        );

        desktop.put_chat(&gid, json!({"context_summary": {
            "through": "different conversation prefix", "summary": {"covered": 2, "text": "Wrong summary"},
        }}), vec!["context_summary".into()], true)?;
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(
            b.thread_data(id).unwrap().0.summary.as_ref().unwrap().text,
            "Exact summary"
        );

        let before = desktop.item(Kind::Chat, &gid)[0].2.value["turns"].clone();
        a.space.as_mut().unwrap().resend_chats.insert(a.chat_id);
        round(&mut a, &mut desktop, &network, false).await?;
        let records = desktop.item(Kind::Chat, &gid);
        let checkpoint = &records.last().unwrap().2.value;
        assert_eq!(checkpoint["turns"], before);
        assert_eq!(checkpoint["title"], "Chat");
        assert!(a.space.as_ref().unwrap().resend_chats.is_empty());
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(b.thread_data(id).unwrap().1.len(), 2);
        assert_eq!(b.space.as_ref().unwrap().chats.len(), 1);
        Ok(())
    }

    #[tokio::test]
    async fn long_project_chat_publishes_compressed_parts_then_only_new_turns() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let home = tempfile::tempdir()?;
        let downloads = tempfile::tempdir()?;
        let project = crate::projects::create(home.path(), "Sync fixture")?;
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        a.thread.project = Some(project.path.clone());
        b.preferences.projects_dir = downloads.path().display().to_string();
        let line = "A project turn with repeated text for the compression test. ".repeat(10_000);
        for role in ["user", "assistant", "user"] {
            say(&mut a, role, &line);
        }
        round(&mut a, &mut desktop, &network, false).await?;
        let gid = a.space.as_ref().unwrap().chats[&a.chat_id].clone();
        let records = desktop.item(Kind::Chat, &gid);
        assert_eq!(records.len(), 3);
        assert!(
            records
                .iter()
                .all(|(_, _, b)| b.value["turns"].as_array().unwrap().len() == 1)
        );
        let size: usize = records.iter().map(|(_, e, _)| e.body.len()).sum();
        assert!(size < line.len() / 10, "stored chat body bytes: {size}");

        say(&mut a, "assistant", "Only this new turn should be sent");
        round(&mut a, &mut desktop, &network, false).await?;
        let records = desktop.item(Kind::Chat, &gid);
        assert_eq!(records.len(), 4);
        assert_eq!(
            records[3].2.value["turns"][0]["content"],
            "Only this new turn should be sent"
        );
        assert_eq!(records[3].2.value["turns"].as_array().unwrap().len(), 1);
        round(&mut b, &mut phone, &network, false).await?;
        let id = b
            .space
            .as_ref()
            .unwrap()
            .chats
            .iter()
            .find(|(_, other)| **other == gid)
            .unwrap()
            .0;
        let (thread, history) = b.thread_data(*id).unwrap();
        assert_eq!(history.len(), 4);
        assert_eq!(history[0].content, line);
        assert!(
            thread
                .project
                .as_ref()
                .unwrap()
                .starts_with(downloads.path().canonicalize()?)
        );
        Ok(())
    }

    #[tokio::test]
    async fn prompt_versions_sync_in_original_first_order() -> Result<()> {
        let transports = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut sender = device_state(&desktop);
        let mut receiver = device_state(&phone);
        let group = "version-group";
        // Lexical sync order imports chat 11 before chat 9.
        for (id, number, prompt) in [(9, 0, "Original"), (11, 1, "Edited")] {
            if sender.chat_id != 0 {
                sender.switch_chat(None)?;
            }
            sender.chat_id = id;
            sender.serial = id;
            say(&mut sender, "user", prompt);
            say(&mut sender, "assistant", "Reply");
            sender.thread.prompt_versions.insert(0, crate::state::PromptVersion {
                group: group.into(), number,
            });
        }
        round(&mut sender, &mut desktop, &transports, true).await?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        let ids = receiver.prompt_versions(group);
        assert_eq!(ids.len(), 2);
        assert_eq!(receiver.thread_data(ids[0]).unwrap().1[0].content, "Original");
        assert_eq!(receiver.thread_data(ids[1]).unwrap().1[0].content, "Edited");
        Ok(())
    }

    #[tokio::test]
    async fn all_six_alternate_replies_are_switchable_on_the_joined_device() -> Result<()> {
        let links=[(0,Transport::Memory(Hub::default()))];
        let mut desktop=Space::create("Desktop",None)?;
        let mut tablet=joined(&mut desktop,"Android tablet");
        let mut host=device_state(&desktop);
        let mut viewer=device_state(&tablet);
        say(&mut host,"user","Shared prompt");
        say(&mut host,"assistant","Response 0");
        round(&mut host,&mut desktop,&links,false).await?;
        let gid=host.space.as_ref().unwrap().chats[&host.chat_id].clone();
        for version in 1..=6 {
            let lines=chat::chain(&[
                ("user".into(),"Shared prompt".into(),vec![],Value::Null),
                ("assistant".into(),format!("Response {version}"),vec![],Value::Null)
            ]);
            desktop.put_chat(&gid,json!({"turns":lines}),vec!["turns".into()],false)?;
        }
        round(&mut host, &mut desktop, &links, false).await?;
        round(&mut viewer,&mut tablet,&links,false).await?;
        let id=*viewer.space.as_ref().unwrap().chats.iter().find(|(_,g)|**g==gid).unwrap().0;
        viewer.switch_chat(Some(id))?;
        let mut visited=BTreeSet::new();
        for _ in 0..7 {
            visited.insert(viewer.history.last().unwrap().content.clone());
            let list=&viewer.space.as_ref().unwrap().branches[&id];
            assert_eq!(list.len(),6);
            let Some(next)=list.iter().find(|b| !visited.contains(&b.messages.last().unwrap().content)) else {break};
            let branch=next.id.clone();
            switch_version(&mut viewer,id,&branch)?;
        }
        assert_eq!(visited.len(),7);
        assert!(viewer.space.unwrap().pending_main.is_empty());
        Ok(())
    }

    #[tokio::test]
    async fn skill_sync_never_transfers_a_local_approval() -> Result<()> {
        let transports = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut sender = device_state(&desktop);
        let mut receiver = device_state(&phone);
        let review = |s: &mut State| -> Result<()> {
            crate::skill_safety::stage(s, std::path::Path::new("."), "tidy", true)?;
            let ticket = s.skill_review.as_ref().unwrap().id.clone();
            crate::skill_safety::approve(s, &ticket)?;
            Ok(())
        };
        let first = "---\nname: tidy\ndescription: Tidy notes\n---\nKeep the headings.";
        sender.skills.insert("tidy".into(), first.into());
        review(&mut sender)?;
        round(&mut sender, &mut desktop, &transports, true).await?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert_eq!(receiver.skills["tidy"], first);
        assert!(receiver.skill_definition("tidy").is_none());
        review(&mut receiver)?;
        assert_eq!(receiver.skill_definition("tidy"), Some(first));
        sender.skills.insert("tidy".into(), format!("{first} Sort by title."));
        review(&mut sender)?;
        round(&mut sender, &mut desktop, &transports, true).await?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert!(receiver.skills["tidy"].contains("Sort by title"));
        assert!(!receiver.skill_grants.contains_key("tidy"));
        assert!(receiver.skill_definition("tidy").is_none());
        Ok(())
    }

    #[tokio::test]
    async fn pausing_a_device_keeps_prior_changes_and_holds_new_ones() -> Result<()> {
        let transports = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut sender = device_state(&desktop);
        let mut receiver = device_state(&phone);
        let device = desktop.id.device.id.clone();
        sender.skills.insert("tidy".into(), "Initial".into());
        round(&mut sender, &mut desktop, &transports, true).await?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert_eq!(receiver.skills.get("tidy").map(String::as_str), Some("Initial"));
        let baseline = phone.store.bodies.keys().cloned().collect();
        receiver.space.as_mut().unwrap().set_device_rule(&device, "sync", false, baseline)?;
        sender.skills.insert("tidy".into(), "Updated".into());
        sender.skills.insert("new-skill".into(), "New".into());
        round(&mut sender, &mut desktop, &transports, true).await?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert_eq!(receiver.skills.get("tidy").map(String::as_str), Some("Initial"));
        assert!(!receiver.skills.contains_key("new-skill"));
        receiver.space.as_mut().unwrap().set_device_rule(&device, "skills", false, Default::default())?;
        receiver.space.as_mut().unwrap().set_device_rule(&device, "sync", true, Default::default())?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert!(!receiver.skills.contains_key("new-skill"));
        receiver.space.as_mut().unwrap().set_device_rule(&device, "skills", true, Default::default())?;
        round(&mut receiver, &mut phone, &transports, true).await?;
        assert_eq!(receiver.skills.get("tidy").map(String::as_str), Some("Updated"));
        assert!(receiver.skills.contains_key("new-skill"));
        Ok(())
    }

    #[tokio::test]
    async fn keepass_provider_sync_never_publishes_the_binding_or_a_secret() -> Result<()> {
        let mut space = Space::create("Desktop", None)?;
        let mut sender = device_state(&space);
        let provider: crate::providers::Provider = serde_json::from_value(json!({
            "id":"p-test","name":"Developer","protocol":"Responses","base":"https://example.invalid/v1",
            "models":[],"credential":"keepass://private-entry","needs_auth":true
        }))?;
        let record = provider_record_id(&space, &provider);
        sender.providers.push(provider);
        round(&mut sender, &mut space, &[(0, Transport::Memory(Hub::default()))], true).await?;
        let value = space.value(Kind::Provider, &record).context("missing profile")?;
        assert!(value.get("credential").is_none() && !value.to_string().contains("private-entry"));
        assert!(space.value(Kind::Secret, &record).is_none());
        Ok(())
    }

    #[tokio::test]
    async fn colliding_legacy_providers_keep_both_connections_and_local_credentials() {
        let hub = Transport::Memory(Hub::default());
        let transports = [(0, hub)];
        let mut desktop = Space::create("Desktop", None).unwrap();
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        for (state, name, url, model) in [
            (
                &mut a,
                "Desktop Maya",
                "http://127.0.0.1:18081/v1",
                "inkling",
            ),
            (&mut b, "Phone OpenAI", "https://api.openai.com/v1", "gpt"),
        ] {
            state.space.as_mut().unwrap().identity.secrets = false;
            state.model = format!("@p1/{model}");
            state.thread.model = state.model.clone();
            say(state, "user", name);
            state.providers.push(
                serde_json::from_value(json!({
                    "id": "p1", "name": name, "base": url, "protocol": "ChatCompletions",
                    "models": [model], "credential": format!("local-{model}")
                }))
                .unwrap(),
            );
        }
        // Both old clients published p1 before learning about the other device's p1.
        export(&mut a, &mut desktop).unwrap();
        export(&mut b, &mut phone).unwrap();
        for _ in 0..4 {
            round(&mut a, &mut desktop, &transports, false)
                .await
                .unwrap();
            round(&mut b, &mut phone, &transports, false).await.unwrap();
        }
        for (state, local, model) in [(&a, "Desktop Maya", "inkling"), (&b, "Phone OpenAI", "gpt")]
        {
            assert_eq!(state.providers.len(), 2);
            assert_eq!(state.model, format!("@p1/{model}"));
            let original = state.providers.iter().find(|p| p.id == "p1").unwrap();
            assert_eq!(original.name, local);
            assert!(original.has_saved_key());
            let other = state.providers.iter().find(|p| p.id != "p1").unwrap();
            assert!(other.id.starts_with("p1-legacy-"));
            assert!(!other.has_saved_key());
            let synced = state
                .chats
                .values()
                .find(|chat| {
                    chat.history
                        .first()
                        .is_some_and(|m| m.content == other.name)
                })
                .unwrap();
            assert_eq!(crate::providers::route(&synced.thread.model).0, other.id);
        }

        // A peer that can see the same connection but has no catalog cannot empty it.
        let profile = &b.providers[0];
        let slot = provider_record_id(&phone, profile);
        let mut empty = provider_value(profile);
        empty["id"] = json!(slot);
        empty["models"] = json!([]);
        phone.put(Kind::Provider, &slot, empty).unwrap();
        import(&mut b, &phone).unwrap();
        assert_eq!(b.providers[0].models, vec!["gpt"]);
        assert!(b.providers[0].has_saved_key());
    }

    #[tokio::test]
    async fn chats_settings_and_skills_reach_another_device_and_edits_branch() {
        let hub = Transport::Memory(Hub::default());
        let mut sa = Space::create("Desktop", None).unwrap();
        let mut sb = joined(&mut sa, "Laptop");
        let mut a = device_state(&sa);
        let mut b = device_state(&sb);
        a.preferences.enter_sends = false;
        a.preferences.compact_composer = true;
        a.preferences.auto_check_updates = false;
        a.preferences.sidebar_tabs = Some(vec!["bobbins".into(), "projects".into()]);
        a.preferences.sidebar_misc_order = vec!["recent".into(), "pinned".into()];
        a.preferences.imports_unread = true;
        a.preferences.privacy.rules.push(crate::privacy::custom::CustomRule {
            value: "Night Heron".into(), ..Default::default()
        });
        b.preferences.privacy.replies = true;
        b.preferences.sidebar_tabs = Some(vec!["notes".into()]);
        b.preferences.sidebar_misc_order = vec!["unread".into()];
        a.preferences.keyboard_shortcuts.insert("Search".into(), "F6".into());
        b.preferences.keyboard_shortcuts.insert("Search".into(), "F8".into());
        a.preferences.zoom = 150;
        a.preferences.web_country = "US".into();
        b.preferences.web_country = "CA".into();
        a.preferences.use_os_location = Some(true);
        b.preferences.use_os_location = Some(false);
        a.preferences.browser_mode = crate::browser_link::Mode::AllowAll;
        a.preferences.browser_allowlist.push("https://docs.example.com".into());
        a.preferences.browser_blocklist.push("https://bank.example.com".into());
        a.skills.insert("tidy".into(), "Tidy the notes".into());
        say(&mut a, "user", "hello");
        say(&mut a, "assistant", "hi there");
        let ts = [(0usize, hub.clone())];
        a.space.as_mut().unwrap().links.push(Link {
            place: Place::Folder { path: "/x".into() },
            progress: Default::default(),
        });
        b.space.as_mut().unwrap().links.push(Link {
            place: Place::Folder { path: "/x".into() },
            progress: Default::default(),
        });
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        assert!(!b.preferences.enter_sends);
        assert!(!b.preferences.compact_composer);
        assert_eq!(b.preferences.sidebar_tabs.as_ref().unwrap(), &["notes"]);
        assert_eq!(b.preferences.sidebar_misc_order, ["unread"]);
        assert!(!b.preferences.imports_unread);
        assert_eq!(b.preferences.keyboard_shortcuts["Search"], "F8");
        let exported = sa.value(Kind::Settings, "preferences").unwrap();
        assert!(exported.get("privacy").is_none());
        assert!(!exported.to_string().contains("Night Heron"));
        assert!(b.preferences.privacy.rules.is_empty());
        assert!(b.preferences.privacy.replies);
        assert!(exported.get("keyboard_shortcuts").is_none());
        a.preferences.keyboard_shortcuts.clear();
        assert!(exported.get("sidebar_tabs").is_none());
        assert!(exported.get("sidebar_misc_order").is_none());
        assert!(exported.get("imports_unread").is_none());
        a.preferences.sidebar_tabs.as_mut().unwrap().swap(0, 1);
        a.preferences.sidebar_misc_order.swap(0, 1);
        assert_eq!(pref_value(&a), exported, "a reorder should produce no preference delta");
        assert!(b.preferences.auto_check_updates, "update checks stay on each device");
        assert_eq!(b.preferences.zoom, 100, "zoom stays per device");
        assert_eq!(b.preferences.web_country, "CA", "country consent stays per device");
        assert_eq!(b.preferences.use_os_location, Some(false), "OS permission stays per device");
        assert_eq!(b.preferences.browser_mode, crate::browser_link::Mode::Allowlist);
        assert_eq!(b.preferences.browser_allowlist, ["https://docs.example.com"]);
        assert_eq!(b.preferences.browser_blocklist, ["https://bank.example.com"]);
        assert_eq!(b.skills["tidy"], "Tidy the notes");
        let (bid, chat) = b.chats.iter().next().map(|(i, c)| (*i, c.clone())).unwrap();
        assert_eq!(chat.history.len(), 2);
        assert_eq!(chat.thread.title, "Chat");

        // A decision can arrive while the tool is still running and the transcript is unchanged.
        let approval = crate::state::PermissionEvent { trust: None,
            time: 120, request: Some(42), tool: "setup".into(),
            decision: crate::state::PermissionDecision::Approved(crate::policy::Level::Once),
            sandbox_prerequisite: None,
        };
        a.thread.turns.entry(1).or_default().permissions.push(approval.clone());
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        assert_eq!(b.chats[&bid].thread.turns[&1].permissions, vec![approval]);
        assert!(b.grants.is_empty(), "historical decisions never grant access");

        // Both devices continue the chat at the same time: the desktop (where it started)
        // keeps the main branch; the laptop's turns become a branch.
        say(&mut a, "user", "desk question");
        let c = b.chats.get_mut(&bid).unwrap();
        c.history.push(Message::new("user", "laptop question"));
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        assert_eq!(a.history.last().unwrap().content, "desk question");
        let branches = &a.space.as_ref().unwrap().branches[&a.chat_id];
        assert_eq!(branches.len(), 1);
        assert!(a.sync_diagnostics.iter().any(|event| event.chat == a.chat_id
            && matches!(event.decision, crate::diagnostics::SyncDecision::BranchesChanged { before: 0, after: 1, added: 1 })));
        assert_eq!(branches[0].device_name, "Laptop");
        assert_eq!(
            branches[0].messages.last().unwrap().content,
            "laptop question"
        );
        // The laptop shows the main line too, with its own turns as a branch.
        let bc = &b.chats[&bid];
        assert_eq!(bc.history.last().unwrap().content, "desk question");
        assert_eq!(b.space.as_ref().unwrap().branches[&bid].len(), 1);
    }

    #[tokio::test]
    async fn conflicting_prompts_are_switchable_versions_of_one_synced_chat() -> Result<()> {
        let network = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        for n in 0..6 {
            say(&mut a, "user", &format!("Question {n}"));
            say(&mut a, "assistant", &format!("Answer {n}"));
        }
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let aid = a.chat_id;
        let bid = *b.space.as_ref().unwrap().chats.keys().next().unwrap();
        let gid = a.space.as_ref().unwrap().chats[&aid].clone();
        say(&mut a, "user", "Build for Windows");
        say(&mut a, "assistant", "Windows build output");
        a.thread.summary = Some(crate::compaction::Summary { text: "Desktop context".into(), covered: 14 });
        b.switch_chat(Some(bid))?;
        say(&mut b, "user", "Build for Android");
        say(&mut b, "assistant", "Android build output");
        b.thread.turns.insert(13, crate::state::Turn { model: "Phone model".into(), ..Default::default() });
        b.thread.summary = Some(crate::compaction::Summary { text: "Phone context".into(), covered: 14 });
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut desktop, &network, false).await?;
        let branch = prompt_choices(&a, aid, 12).into_iter().flatten().next().unwrap().id.clone();
        assert!(prompt_choices(&a, aid, 11).is_empty());
        assert_eq!(merge_branch(&mut a, aid, &branch)?, None);
        assert_eq!(a.history.len(), 14, "divergent prompts never get concatenated");

        say(&mut a, "user", "Work saved before switching, while offline");
        say(&mut a, "assistant", "Still on Windows");
        switch_version(&mut a, aid, &branch)?;
        assert_eq!(a.chat_id, aid);
        assert_eq!(a.history[12].content, "Build for Android");
        assert_eq!(a.history[13].content, "Android build output");
        assert_eq!(a.thread.turns[&13].model, "Phone model");
        assert_eq!(a.thread.summary.as_ref().unwrap().text, "Phone context");
        assert_eq!(prompt_choices(&a, aid, 12).len(), 2);
        say(&mut a, "user", "Continue the Android version");
        say(&mut a, "assistant", "Still on Android");

        // A restart before sync retains the chosen version and both unsent continuations.
        a = serde_json::from_value(serde_json::to_value(&a)?)?;
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(a.history[15].content, "Still on Android");
        assert_eq!(b.history[15].content, "Still on Windows");
        assert_eq!(b.space.as_ref().unwrap().chats.len(), 1);
        assert!(desktop.value(Kind::Chat, &gid).unwrap()["main"].is_null());
        let other = prompt_choices(&a, aid, 12).into_iter().flatten().next().unwrap().id.clone();
        switch_version(&mut a, aid, &other)?;
        assert_eq!(a.history[15].content, "Still on Windows");
        assert_eq!(a.thread.summary.unwrap().text, "Desktop context");
        Ok(())
    }

    #[tokio::test]
    async fn merged_branches_sync_once_and_keep_late_offline_messages() {
        let transport = [(0, Transport::Memory(Hub::default()))];
        let mut desktop = Space::create("Desktop", None).unwrap();
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        say(&mut a, "user", "shared question");
        say(&mut a, "assistant", "shared answer");
        round(&mut a, &mut desktop, &transport, false).await.unwrap();
        round(&mut b, &mut phone, &transport, false).await.unwrap();
        let aid = a.chat_id;
        let bid = *b.chats.keys().next().unwrap();

        say(&mut a, "assistant", "desktop question");
        let alt = b.chats.get_mut(&bid).unwrap();
        let mut question = Message::new("assistant", "phone question");
        question.images.push("example-image".into());
        alt.history.push(question);
        alt.history.push(Message::new("assistant", "phone answer"));
        let model_selection = crate::state::ModelChange { from: "earlier-model".into(), to: "example-model".into() };
        alt.thread.turns.insert(3, crate::state::Turn {
            model: "example-model".into(),
            model_selection: Some(model_selection.clone()),
            artifacts: vec![crate::state::Attachment { path: "answer.txt".into(), text: "answer".into() }],
            ..Default::default()
        });
        let offline = alt.clone();
        round(&mut a, &mut desktop, &transport, false).await.unwrap();
        round(&mut b, &mut phone, &transport, false).await.unwrap();
        round(&mut a, &mut desktop, &transport, false).await.unwrap();

        let branch = a.space.as_ref().unwrap().branches[&aid][0].id.clone();
        assert_eq!(merge_branch(&mut a, aid, &branch).unwrap(), Some(2));
        assert!(merge_branch(&mut a, aid, &branch).is_err());
        assert_eq!(a.history.iter().map(|m| m.content.as_str()).collect::<Vec<_>>(),
            ["shared question", "shared answer", "desktop question", "phone question", "phone answer"]);
        assert_eq!(a.history[3].images, ["example-image"]);
        assert_eq!(a.thread.turns[&4].artifacts[0].path, "answer.txt");

        // Pending merges also survive restarting before the first sync.
        a = serde_json::from_value(serde_json::to_value(&a).unwrap()).unwrap();
        round(&mut a, &mut desktop, &transport, false).await.unwrap();
        round(&mut b, &mut phone, &transport, false).await.unwrap();
        assert_eq!(b.chats[&bid].history, a.history);
        assert_eq!(b.chats[&bid].thread.turns[&4].model, "example-model");
        assert_eq!(b.chats[&bid].thread.turns[&4].model_selection.as_ref(), Some(&model_selection));
        assert!(a.space.as_ref().unwrap().branches.get(&aid).is_none());
        assert!(b.space.as_ref().unwrap().branches.get(&bid).is_none());

        // The phone already had another message in progress on the original branch.
        let mut delayed = offline;
        delayed.history.push(Message::new("user", "late phone message"));
        b.chats.insert(bid, delayed);
        round(&mut b, &mut phone, &transport, false).await.unwrap();
        round(&mut a, &mut desktop, &transport, false).await.unwrap();
        let late = &a.space.as_ref().unwrap().branches[&aid][0];
        assert_eq!(late.messages.len() - late.merge_from(), 1);
        assert_eq!(late.messages[late.merge_from()].content, "late phone message");
        let branch = late.id.clone();
        assert_eq!(merge_branch(&mut a, aid, &branch).unwrap(), Some(1));
        round(&mut a, &mut desktop, &transport, false).await.unwrap();
        round(&mut b, &mut phone, &transport, false).await.unwrap();
        assert_eq!(b.chats[&bid].history, a.history);
        assert_eq!(a.history.len(), 6);
        assert_eq!(a.history[5].content, "late phone message");
        assert!(a.space.as_ref().unwrap().branches.get(&aid).is_none());
        assert!(b.space.as_ref().unwrap().branches.get(&bid).is_none());
    }

    /// A project made on one device shows up on another as a project of its own (a folder
    /// under the data folder), with its chats inside, not loose.
    #[tokio::test]
    async fn bobbin_checklists_sync_only_between_matching_profiles() -> Result<()> {
        use crate::bobbins::{Profile,Draft};
        use crate::requirements::Tool;
        let hub = [(0usize, Transport::Memory(Hub::default()))];
        let mut sa = Space::create("First", None)?;
        let mut sb = joined(&mut sa, "Second");
        let mut a = device_state(&sa);
        let mut b = device_state(&sb);
        let mut draft = Draft::default();
        draft.checklist_id = "a".repeat(32);
        draft.requirements.insert(Tool::Git);
        draft.model = "local only".into();
        draft.web = true;
        let profile = Profile {
            draft,
            revision: 1,
            paused: false,
            archived: false,
            pinned: false,
            nearby: false,
            desk: Default::default(),
            assignments: Default::default(),
        };
        a.bobbins.profiles.insert("first".into(), profile.clone());
        let mut other = profile;
        other.draft = Draft {
            checklist_id: "a".repeat(32),
            ..Default::default()
        };
        b.bobbins.profiles.insert("second".into(), other.clone());
        other.draft.checklist_id = "b".repeat(32);
        b.bobbins.profiles.insert("third".into(), other);
        round(&mut a, &mut sa, &hub, false).await?;
        round(&mut b, &mut sb, &hub, false).await?;
        let received = &b.bobbins.profiles["second"].draft;
        assert!(received.requirements.contains(&Tool::Git));
        assert!(!received.web && received.model.is_empty() && received.routes.is_empty());
        assert!(b.bobbins.profiles["third"].draft.requirements.is_empty());
        b.bobbins
            .profiles
            .get_mut("second")
            .unwrap()
            .draft
            .requirements
            .clear();
        round(&mut b, &mut sb, &hub, false).await?;
        round(&mut a, &mut sa, &hub, false).await?;
        assert!(a.bobbins.profiles["first"].draft.requirements.is_empty());
        Ok(())
    }
    #[tokio::test]
    async fn dynamic_project_syncs_empty_main_then_tasks_to_the_same_thread() -> Result<()> {
        use crate::state::HelperStatus;
        let network = [(0, Transport::Memory(Hub::default()))];
        let dir = tempfile::tempdir()?;
        let project = crate::projects::create_described(&dir.path().join("Desktop"), "Field guide", "")?;
        let mut desktop = Space::create("Desktop", None)?;
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        b.preferences.projects_dir = dir.path().join("Phone").display().to_string();
        a.thread.project = Some(project.path);
        a.thread.title = "Main · Field guide".into();
        a.thread.started = true;
        a.thread.project_lead = true;
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let (here, main) = b.project_leads().next().map(|(p, id)| (p.to_owned(), id))
            .context("An empty orchestrator should reach the other device")?;
        assert_ne!(Some(&here), a.thread.project.as_ref());
        say(&mut a, "user", "Prepare two chapters.");
        let forest = a.start_helper(a.chat_id, 1, "model", "Forest")?;
        let lake = a.start_helper(a.chat_id, 2, "model", "Lake")?;
        a.finish_helper(&forest, HelperStatus::Completed, "Finished chapter".into(), crate::automation::now());
        a.finish_helper(&lake, HelperStatus::NeedsLead, "Missing map".into(), crate::automation::now());
        round(&mut a, &mut desktop, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        b.enter_project(&here)?;
        assert_eq!(b.chat_id, main);
        assert_eq!(b.project_leads().count(), 1);
        assert_eq!(b.thread.helper_runs.len(), 2);
        assert_eq!(b.thread.helper_runs, a.thread.helper_runs);
        assert_eq!(b.history, a.history);
        Ok(())
    }

    #[tokio::test]
    async fn a_project_from_another_device_holds_its_chats() {
        let hub = Transport::Memory(Hub::default());
        let tmp = tempfile::tempdir().unwrap();
        let data = tmp.path().join("Phone projects");
        let proj = tmp.path().canonicalize().unwrap().join("VRT reports");
        std::fs::create_dir_all(&proj).unwrap();
        crate::projects::create_described(&proj, "VRT reports", "Ridership").unwrap();
        let requirements:crate::requirements::List=[crate::requirements::Tool::Python,crate::requirements::Tool::Git].into();
        crate::projects::update_with_tools(&proj,"VRT reports","Ridership","",&requirements).unwrap();
        let mut sa = Space::create("Desktop", None).unwrap();
        let mut sb = joined(&mut sa, "Phone");
        let mut a = device_state(&sa);
        let mut b = device_state(&sb);
        say(&mut a, "user", "summarize route 9");
        say(&mut a, "assistant", "The route 9 pilot starts on April 17.");
        a.thread.imported_from = Some("hermes:test".into());
        a.thread.title_edited = true;
        a.thread.imported_usage = Some(crate::project_usage::Imported { input: Some(89), ..Default::default() });
        a.development_only = true;
        a.household_reserve = 20;
        a.thread.project = Some(proj.clone());
        let ts = [(0usize, hub.clone())];
        a.preferences.projects_dir = "/desktop/only".into();
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        // No folder chosen on the phone yet: the project waits, and its chat with it (not
        // loose in Chats). The desktop's folder setting doesn't come across.
        assert!(b.chats.is_empty());
        assert!(b.preferences.projects_dir.is_empty());
        assert!(!b.space.as_ref().unwrap().remote_projects.is_empty());
        // Chosen: the project is made there and the chat goes in it.
        b.preferences.projects_dir = data.display().to_string();
        b.space
            .as_mut()
            .unwrap()
            .seen
            .retain(|k, _| !k.starts_with("chatview:"));
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        let chat = b.chats.values().next().expect("the chat arrived");
        assert_eq!(chat.thread.imported_usage.as_ref().unwrap().input, Some(89));
        assert_eq!(chat.thread.imported_from.as_deref(),Some("hermes:test"));
        assert!(chat.thread.title_edited);
        assert!(!chat.thread.project_lead);
        assert!(!b.development_only);
        assert_eq!(b.household_reserve,0);
        let here = chat
            .thread
            .project
            .clone()
            .expect("in a project, not loose");
        assert!(here.starts_with(data.canonicalize().unwrap()), "{here:?}");
        let p = crate::projects::existing(&here).unwrap().unwrap();
        assert_eq!(p.requirements,requirements);
        assert_eq!(
            (p.name.as_str(), p.description.as_str()),
            ("VRT reports", "Ridership")
        );
        assert!(b.space.as_ref().unwrap().remote_projects.is_empty());
        b.thread.project = Some(here.clone());
        b.tuning.entry("reader".into()).or_default().trust_level = Some("high".into());
        let evidence = crate::project_history::access(&b, b.chat_id, "reader", None).unwrap()
            .related("When does the route 9 pilot start?").unwrap();
        assert!(evidence.contains("April 17"));
        // Renamed on the desktop: the phone's copy follows, and its home stays the desktop.
        crate::projects::update(&proj, "VRT reports 2026", "Ridership", "").unwrap();
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        assert_eq!(
            crate::projects::existing(&here).unwrap().unwrap().name,
            "VRT reports 2026"
        );
        let pid = &a.space.as_ref().unwrap().projects[&proj].id;
        assert_eq!(
            sb.value(Kind::Project, pid).unwrap()["home"],
            json!(sa.id.device.id)
        );
    }

    #[tokio::test]
    async fn rejoining_with_a_new_device_id_reuses_project_and_chat_ids() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let project = root.join("Reports");
        let peer_projects = root.join("Peer projects");
        crate::projects::create_described(&project, "Reports", "Original description").unwrap();
        let mut peer = Space::create("Remaining peer", None).unwrap();
        let mut old = joined(&mut peer, "Old desktop");
        let mut a = device_state(&old);
        let mut b = device_state(&peer);
        b.preferences.projects_dir = peer_projects.display().to_string();
        a.thread.project = Some(project.clone());
        let mapping = a.space.as_mut().unwrap();
        mapping.switches.conversations = false;
        project_id(mapping, &project).unwrap();
        mapping.projects.get_mut(&project).unwrap().conversations = Some(true);
        say(&mut a, "user", "Summarize the reports");
        let transport = [(0, Transport::Memory(Hub::default()))];
        round(&mut b, &mut peer, &transport, false).await.unwrap();
        round(&mut a, &mut old, &transport, false).await.unwrap();
        round(&mut b, &mut peer, &transport, false).await.unwrap();

        let previous = a.space.as_ref().unwrap();
        let project_id = previous.projects[&project].id.clone();
        let chat_id = previous.chats[&a.chat_id].clone();
        let peer_path = b
            .chats
            .values()
            .next()
            .unwrap()
            .thread
            .project
            .clone()
            .unwrap();
        std::fs::write(peer_path.join("keep.txt"), "peer file").unwrap();
        disconnect(&mut a);
        let snapshot = serde_json::to_vec(&a).unwrap();
        let mut a: State = serde_json::from_slice(&snapshot).unwrap();
        assert!(a.space.is_none());
        let other = Space::create("Unrelated sync space", None).unwrap();
        let unrelated = reconnect(&mut a, other.id.clone());
        assert!(unrelated.projects.is_empty() && unrelated.chats.is_empty());
        assert!(unrelated.switches.conversations);
        peer.remove_member(&old.id.device.id).unwrap();
        crate::projects::update(&peer_path, "Reports", "Edited while away", "").unwrap();
        round(&mut b, &mut peer, &transport, false).await.unwrap();

        let mut again = joined(&mut peer, "Same desktop, new identity");
        assert_ne!(again.id.device.id, old.id.device.id);
        a.space = Some(reconnect(&mut a, again.id.clone()));
        round(&mut b, &mut peer, &transport, false).await.unwrap();
        round(&mut a, &mut again, &transport, false).await.unwrap();
        round(&mut b, &mut peer, &transport, false).await.unwrap();

        let rejoined = a.space.as_ref().unwrap();
        assert_eq!(rejoined.projects[&project].id, project_id);
        assert!(!rejoined.switches.conversations);
        assert_eq!(rejoined.projects[&project].conversations, Some(true));
        assert_eq!(rejoined.chats[&a.chat_id], chat_id);
        assert!(a.chats.is_empty(), "existing chat was imported again");
        assert_eq!(b.chats.len(), 1, "peer received a duplicate chat");
        assert_eq!(peer.items(Kind::Project).len(), 1);
        assert_eq!(std::fs::read_dir(&peer_projects).unwrap().count(), 1);
        assert_eq!(
            std::fs::read_to_string(peer_path.join("keep.txt")).unwrap(),
            "peer file"
        );
        assert_eq!(
            crate::projects::existing(&project)
                .unwrap()
                .unwrap()
                .description,
            "Edited while away"
        );
    }

    #[tokio::test]
    async fn imported_history_arrives_read_but_new_replies_are_unread() {
        let mut a_space = Space::create("Desktop", None).unwrap();
        let mut b_space = joined(&mut a_space, "Phone");
        let mut a = device_state(&a_space);
        let mut b = device_state(&b_space);
        let ts = [(0, Transport::Memory(Hub::default()))];
        say(&mut a, "user", "Original question");
        say(&mut a, "assistant", "Imported history");
        a.thread.imported_from = Some("openai:history".into());
        a.thread.imported_messages = Some(a.history.len());
        round(&mut a,&mut a_space,&ts,false).await.unwrap();
        round(&mut b,&mut b_space,&ts,false).await.unwrap();
        let id = *b.chats.keys().next().unwrap();
        assert_eq!(b.chats[&id].thread.imported_messages, Some(2));
        assert!(!b.unread.contains(&id));
        say(&mut a,"user","New reply after import");
        round(&mut a,&mut a_space,&ts,false).await.unwrap();
        round(&mut b,&mut b_space,&ts,false).await.unwrap();
        assert!(b.unread.contains(&id));
        assert!(!b.historical_import(id));
    }

    #[tokio::test]
    async fn synced_read_status_follows_the_chat_across_three_devices() -> Result<()> {
        let mut pc = Space::create("Desktop", None)?;
        let mut phone = joined(&mut pc, "Phone");
        let mut laptop = joined(&mut pc, "Laptop");
        let mut a = device_state(&pc);
        let mut b = device_state(&phone);
        let mut c = device_state(&laptop);
        let network = [(0, Transport::Memory(Hub::default()))];
        b.serial = 60;
        c.serial = 120;
        say(&mut a, "user", "First question");
        say(&mut a, "assistant", "First answer");
        let first = a.chat_id;
        a.note_thread_update(first);
        a.switch_chat(None)?;
        say(&mut a, "user", "Unrelated");
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut c, &mut laptop, &network, false).await?;
        let gid = a.space.as_ref().unwrap().chats[&first].clone();
        let local = |s: &State| {
            *s.space
                .as_ref()
                .unwrap()
                .chats
                .iter()
                .find(|(_, g)| **g == gid)
                .unwrap()
                .0
        };
        let on_b = local(&b);
        let on_c = local(&c);
        assert_ne!(on_b, on_c);
        assert!(b.unread.contains(&on_b) && c.unread.contains(&on_c));
        b.switch_chat(Some(on_b))?;
        // A read made offline also survives a restart before the next round.
        b = serde_json::from_slice(&serde_json::to_vec(&b)?)?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut c, &mut laptop, &network, false).await?;
        assert!(!a.unread.contains(&first) && !c.unread.contains(&on_c));
        assert_eq!(c.unread.len(), 1, "the unrelated chat stays unread");
        let mut restored = device_state(&laptop);
        import(&mut restored, &laptop)?;
        assert!(
            !restored.unread.contains(&local(&restored)),
            "a first sync includes read history"
        );
        let receipts = || {
            phone
                .item(Kind::Chat, &gid)
                .into_iter()
                .filter(|(_, _, body)| body.value.get("read_through").is_some())
                .count()
        };
        assert_eq!(receipts(), 1);
        let count = phone.item(Kind::Chat, &gid).len();
        b.mark_chat_read(on_b);
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(phone.item(Kind::Chat, &gid).len(), count, "no read echo");
        c.unread.insert(on_c);
        round(&mut c, &mut laptop, &network, false).await?;
        assert!(
            c.unread.contains(&on_c),
            "preserve a local reminder on replay"
        );
        Ok(())
    }

    #[tokio::test]
    async fn synced_read_status_is_bound_to_the_history_actually_seen() -> Result<()> {
        let mut pc = Space::create("Desktop", None)?;
        let mut phone = joined(&mut pc, "Phone");
        let mut a = device_state(&pc);
        let mut b = device_state(&phone);
        let network = [(0, Transport::Memory(Hub::default()))];
        say(&mut a, "user", "Original");
        let id = a.chat_id;
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let remote = *b.chats.keys().next().unwrap();
        b.mark_chat_read(remote);
        say(&mut a, "assistant", "A newer reply");
        a.note_thread_update(id);
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut pc, &network, false).await?;
        assert!(a.unread.contains(&id) && b.unread.contains(&remote));
        // Manual read travels without opening. A live reply while reading
        // also gets acknowledged without closing and reopening the chat.
        b.mark_chat_read(remote);
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut pc, &network, false).await?;
        assert!(!a.unread.contains(&id));
        b.switch_chat(Some(remote))?;
        b.viewed_chat = Some(remote);
        say(&mut a, "user", "Follow-up");
        a.note_thread_update(id);
        round(&mut a, &mut pc, &network, false).await?;
        for _ in 0..2 {
            round(&mut b, &mut phone, &network, false).await?;
        }
        round(&mut a, &mut pc, &network, false).await?;
        assert!(!a.unread.contains(&id) && !b.unread.contains(&remote));
        assert_eq!(b.history.len(), 3);
        Ok(())
    }

    #[tokio::test]
    async fn synced_read_status_keeps_new_helper_results_unread() -> Result<()> {
        use crate::state::HelperStatus;
        let mut pc = Space::create("Desktop", None)?;
        let mut phone = joined(&mut pc, "Phone");
        let mut a = device_state(&pc);
        let mut b = device_state(&phone);
        let network = [(0, Transport::Memory(Hub::default()))];
        say(&mut a, "user", "Review the project");
        let id = a.chat_id;
        let run = a.start_helper(id, 1, "model", "Check the data")?;
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let remote = *b.chats.keys().next().unwrap();
        b.mark_chat_read(remote);
        a.finish_helper(
            &run,
            HelperStatus::Completed,
            "Done".into(),
            crate::automation::now(),
        );
        a.note_thread_update(id);
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut pc, &network, false).await?;
        assert!(a.unread.contains(&id) && b.unread.contains(&remote));
        b.mark_chat_read(remote);
        round(&mut b, &mut phone, &network, false).await?;
        round(&mut a, &mut pc, &network, false).await?;
        assert!(!a.unread.contains(&id));
        Ok(())
    }

    #[tokio::test]
    async fn synced_read_status_respects_disabled_conversation_sharing() -> Result<()> {
        let mut pc = Space::create("Desktop", None)?;
        let mut phone = joined(&mut pc, "Phone");
        let mut a = device_state(&pc);
        let mut b = device_state(&phone);
        let network = [(0, Transport::Memory(Hub::default()))];
        say(&mut a, "user", "Private read");
        round(&mut a, &mut pc, &network, false).await?;
        round(&mut b, &mut phone, &network, false).await?;
        let remote = *b.chats.keys().next().unwrap();
        b.space.as_mut().unwrap().switches.conversations = false;
        b.mark_chat_read(remote);
        assert!(!b.unread.contains(&remote));
        let sync = b.space.as_ref().unwrap();
        assert!(sync.pending_reads.is_empty());
        let gid = sync.chats[&remote].clone();
        let before = phone.item(Kind::Chat, &gid).len();
        round(&mut b, &mut phone, &network, false).await?;
        assert_eq!(phone.item(Kind::Chat, &gid).len(), before);
        Ok(())
    }

    #[tokio::test]
    async fn synced_updates_make_a_chat_unread_only_when_it_is_not_viewed() {
        let mut a_space = Space::create("Desktop", None).unwrap();
        let mut b_space = joined(&mut a_space, "Phone");
        let mut a = device_state(&a_space);
        let mut b = device_state(&b_space);
        let ts = [(0, Transport::Memory(Hub::default()))];
        say(&mut a, "user", "A synced question");
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        let id = *b.chats.keys().next().unwrap();
        assert!(b.unread.contains(&id));
        b.switch_chat(Some(id)).unwrap();
        assert!(!b.unread.contains(&id));
        b.viewed_chat = Some(id);

        say(&mut a, "assistant", "Visible update");
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(!b.unread.contains(&id));

        // A chat can remain selected while Settings covers it.
        b.viewed_chat = None;
        say(&mut a, "user", "Another update");
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(b.unread.contains(&id));
        b.unread.remove(&id);
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(!b.unread.contains(&id), "replay does not mark it unread again");
    }

    #[tokio::test]
    async fn provider_removal_survives_restart_and_updated_peer_catalogs() {
        let mut desktop = Space::create("Desktop", None).unwrap();
        let mut phone = joined(&mut desktop, "Phone");
        let mut a = device_state(&desktop);
        let mut b = device_state(&phone);
        let transports = [(0, Transport::Memory(Hub::default()))];
        for state in [&mut a, &mut b] {
            let sync = state.space.as_mut().unwrap();
            sync.switches.local_providers = true;
            sync.identity.secrets = false;
            sync.provider_host = "model-host".into();
        }
        for (id, keyed) in [("p1", false), ("p2", true)] {
            a.providers.push(serde_json::from_value(json!({
                "id": id, "name": "LM Studio", "base": "http://localhost:1234/v1",
                "protocol": "ChatCompletions", "models": ["mini"], "needs_auth": keyed
            })).unwrap());
        }
        round(&mut a, &mut desktop, &transports, false).await.unwrap();
        round(&mut b, &mut phone, &transports, false).await.unwrap();
        assert_eq!(b.providers.len(), 2);
        for id in ["p1", "p2"] {
            b.remove_provider(id).unwrap();
        }
        b = serde_json::from_slice(&serde_json::to_vec(&b).unwrap()).unwrap();
        for profile in &mut a.providers { profile.models.push("another".into()); }
        // Re-adding the same endpoint creates a distinct connection with a fresh ID.
        let mut new_profile = a.providers[0].clone();
        new_profile.id = crate::providers::Provider::new_id().unwrap();
        let new_id = new_profile.id.clone();
        a.providers.push(new_profile);
        for _ in 0..2 {
            round(&mut a, &mut desktop, &transports, false).await.unwrap();
            round(&mut b, &mut phone, &transports, false).await.unwrap();
        }
        assert_eq!(a.providers.len(), 3);
        assert_eq!(b.providers.len(), 1);
        assert_eq!(b.providers[0].id, new_id);
    }

    #[tokio::test]
    async fn skills_and_unauthenticated_endpoints_follow_device_switches() {
        let mut a_space = Space::create("Desktop", None).unwrap();
        let mut b_space = joined(&mut a_space, "Phone");
        let mut a = device_state(&a_space);
        let mut b = device_state(&b_space);
        let ts = [(0, Transport::Memory(Hub::default()))];
        a.preferences.ollama_on = true;
        a.preferences.ollama = "http://localhost:11434".into();
        a.space.as_mut().unwrap().provider_host = "model-host".into();
        b.preferences.ollama_on = false;
        b.preferences.ollama.clear();
        a.skills.insert("notes".into(), "My installed skill".into());
        a.providers.push(serde_json::from_value(json!({
            "id": "p-0123456789abcdef0123456789abcdef",
            "name": "Local Maya",
            "base": "http://127.0.0.1:9000/v1",
            "protocol": "ChatCompletions",
            "models": ["mini"]
        })).unwrap());
        b.space.as_mut().unwrap().switches.skills = false;
        assert!(!a.space.as_ref().unwrap().switches.local_providers);
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(b.skills.is_empty());
        assert!(b.providers.is_empty());
        assert!(!b.preferences.ollama_on);
        a.space.as_mut().unwrap().switches.local_providers = true;
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(b.providers.is_empty(), "receiver must opt in too");
        let switches = &mut b.space.as_mut().unwrap().switches;
        switches.skills = true;
        switches.local_providers = true;
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert_eq!(b.skills["notes"], "My installed skill");
        assert_eq!(b.preferences.ollama, "http://model-host:11434");
        assert_eq!(b.providers[0].base, "http://model-host:9000/v1");
        assert!(!b.providers[0].has_saved_key());
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        assert_eq!(b.providers.len(), 1);
        assert_eq!(a.providers.len(), 1);
        assert_eq!(a.providers[0].base, "http://127.0.0.1:9000/v1");
        assert_eq!(a.preferences.ollama, "http://localhost:11434");
    }

    #[tokio::test]
    async fn linked_legacy_projects_converge_without_cloning_folders() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let first = crate::projects::create_described(&root.join("SnakeTest"), "SnakeTest", "").unwrap();
        let copy = crate::projects::create_described(&root.join("SnakeTest (legacy)"), "SnakeTest", "").unwrap();
        let original = crate::projects::sync_identity(&first.path).unwrap().unwrap();
        let duplicate = crate::projects::sync_identity(&copy.path).unwrap().unwrap();
        let peer_dir = root.join("phone");
        std::fs::create_dir(&peer_dir).unwrap();
        let phone = crate::projects::create_synced(&peer_dir.join("SnakeTest"), "SnakeTest", "", &duplicate).unwrap();
        std::fs::write(copy.path.join("keep.txt"), "local artifact").unwrap();
        let mut sa = Space::create("Desktop", None).unwrap();
        let mut sb = joined(&mut sa, "Phone");
        let mut a = device_state(&sa);
        let mut b = device_state(&sb);
        project_id(a.space.as_mut().unwrap(), &first.path).unwrap();
        project_id(a.space.as_mut().unwrap(), &copy.path).unwrap();
        a.thread.project = Some(copy.path.clone());
        say(&mut a, "user", "Original chat");
        b.preferences.projects_dir = peer_dir.display().to_string();
        b.thread.project = Some(phone.path.clone());
        say(&mut b, "user", "Phone chat");
        let ts = [(0, Transport::Memory(Hub::default()))];
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        project_sync::link(&mut a, &duplicate, &original).unwrap();
        for _ in 0..2 {
            round(&mut a, &mut sa, &ts, false).await.unwrap();
            round(&mut b, &mut sb, &ts, false).await.unwrap();
        }
        assert_eq!(a.thread.project.as_ref(), Some(&first.path));
        assert_eq!(b.thread.project.as_ref(), Some(&phone.path));
        assert_eq!(crate::projects::sync_identity(&phone.path).unwrap(), Some(original));
        assert_eq!(std::fs::read_dir(peer_dir).unwrap().count(), 1);
        assert!(copy.path.join("keep.txt").is_file());
    }

    #[tokio::test]
    async fn project_identity_reuses_a_copy_in_the_import_folder() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let source = root.join("source");
        let imports = root.join("imports");
        std::fs::create_dir(&imports).unwrap();
        let project = crate::projects::create_described(&source, "Snake Test", "").unwrap();
        let id = crate::projects::sync_identity(&source).unwrap().unwrap();
        let copy = imports.join("A renamed copy");
        crate::projects::create_synced(&copy, "Snake Test", "", &id).unwrap();
        std::fs::write(copy.join("keep.txt"), "Local files").unwrap();

        let mut a_space = Space::create("Desktop", None).unwrap();
        let mut b_space = joined(&mut a_space, "Phone");
        let mut a = device_state(&a_space);
        let mut b = device_state(&b_space);
        b.preferences.projects_dir = imports.display().to_string();
        a.thread.project = Some(project.path);
        say(&mut a, "user", "This project has already been copied");
        let ts = [(0, Transport::Memory(Hub::default()))];
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();

        let copy = copy.canonicalize().unwrap();
        assert_eq!(b.space.as_ref().unwrap().projects[&copy].id, id);
        assert_eq!(b.chats.values().next().unwrap().thread.project.as_ref(), Some(&copy));
        assert_eq!(std::fs::read_dir(imports).unwrap().count(), 1);
        assert!(copy.join("keep.txt").is_file());
    }

    #[tokio::test]
    async fn stop_sync_after_forget_uses_the_saved_binding_without_recreating_files() -> Result<()> {
        let dir=tempfile::tempdir()?;
        let root=dir.path().canonicalize()?;
        let path=crate::projects::create_described(&root.join("local"),"Local","")?.path;
        let other=crate::projects::create_described(&root.join("other"),"Other","")?.path;
        let imports=root.join("phone");
        std::fs::create_dir(&imports)?;
        let mut left=Space::create("Desktop",None)?;
        let mut right=joined(&mut left,"Phone");
        let mut a=device_state(&left);
        let mut b=device_state(&right);
        b.preferences.projects_dir=imports.display().to_string();
        a.thread.project=Some(path.clone());
        say(&mut a,"user","Keep me on the phone");
        project_id(a.space.as_mut().unwrap(),&other)?;
        let transport=[(0,Transport::Memory(Hub::default()))];
        round(&mut a,&mut left,&transport,false).await?;
        round(&mut b,&mut right,&transport,false).await?;
        let remote=b.chats.values().next().unwrap().thread.project.clone().unwrap();
        std::fs::write(remote.join("keep.txt"),"remote")?;
        crate::projects::forget(&path)?;
        a.thread.project=None;
        project_sync::set_paused(&mut a,&path,true)?;
        a.space=serde_json::from_slice(&serde_json::to_vec(&a.space)?)?;
        std::fs::rename(&path,root.join("moved"))?;
        project_sync::set_paused(&mut a,&path,true)?;
        round(&mut a,&mut left,&transport,false).await?;
        round(&mut b,&mut right,&transport,false).await?;
        assert!(!path.exists());
        assert!(b.space.as_ref().unwrap().projects[&remote].paused);
        assert!(!a.space.as_ref().unwrap().projects[&other].paused);
        assert_eq!(std::fs::read_to_string(remote.join("keep.txt"))?,"remote");
        assert_eq!(b.chats.values().next().unwrap().history[0].content,"Keep me on the phone");
        project_sync::set_paused(&mut a,&path,true)?;
        assert!(a.space.as_ref().unwrap().projects[&path].pending_pause.is_none());
        Ok(())
    }

    #[tokio::test]
    async fn paused_project_keeps_changes_local_until_resumed() {
        let tmp = tempfile::tempdir().unwrap();
        let root = tmp.path().canonicalize().unwrap();
        let a_path = crate::projects::create_described(&root.join("source"), "Snake Test", "").unwrap().path;
        let imports = root.join("imports");
        std::fs::create_dir(&imports).unwrap();
        let mut a_space = Space::create("Desktop", None).unwrap();
        let mut b_space = joined(&mut a_space, "Phone");
        let mut a = device_state(&a_space);
        let mut b = device_state(&b_space);
        b.preferences.projects_dir = imports.display().to_string();
        a.thread.project = Some(a_path.clone());
        say(&mut a, "user", "Before the pause");
        let ts = [(0, Transport::Memory(Hub::default()))];
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        let b_path = b.chats.values().next().unwrap().thread.project.clone().unwrap();
        project_sync::set_paused(&mut a, &a_path, true).unwrap();
        say(&mut a, "assistant", "Keep this here for now");
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert!(b.space.as_ref().unwrap().projects[&b_path].paused);
        assert_eq!(b.chats.values().next().unwrap().history.len(), 1);
        project_sync::set_paused(&mut a, &a_path, false).unwrap();
        round(&mut a, &mut a_space, &ts, false).await.unwrap();
        round(&mut b, &mut b_space, &ts, false).await.unwrap();
        assert_eq!(b.chats.values().next().unwrap().history.len(), 2);
        assert!(!b.space.as_ref().unwrap().projects[&b_path].paused);
    }

    #[tokio::test]
    async fn deleting_a_project_reaches_an_offline_device_and_can_keep_its_files() {
        for files in [false, true] {
            let tmp = tempfile::tempdir().unwrap();
            let root = tmp.path().canonicalize().unwrap();
            let a_path = crate::projects::create_described(&root.join("source"), "Snake Test", "").unwrap().path;
            let b_root = root.join("phone");
            std::fs::create_dir(&b_root).unwrap();
            let mut a_space = Space::create("Desktop", None).unwrap();
            let mut b_space = joined(&mut a_space, "Phone");
            let mut a = device_state(&a_space);
            let mut b = device_state(&b_space);
            b.preferences.projects_dir = b_root.display().to_string();
            a.thread.project = Some(a_path.clone());
            say(&mut a, "user", "Project chat");
            let ts = [(0, Transport::Memory(Hub::default()))];
            round(&mut a, &mut a_space, &ts, false).await.unwrap();
            round(&mut b, &mut b_space, &ts, false).await.unwrap();
            let b_chat = *b.chats.keys().next().unwrap();
            let b_path = b.chats[&b_chat].thread.project.clone().unwrap();
            std::fs::write(b_path.join("keep.txt"), "File on the phone").unwrap();
            std::fs::write(a_path.join("keep.txt"), "File on the desktop").unwrap();
            let id = a.space.as_ref().unwrap().projects[&a_path].id.clone();

            b.switch_chat(Some(b_chat)).unwrap();
            say(&mut b, "assistant", "Made this change offline");
            project_sync::request_delete(&mut a, &a_path, files).unwrap();
            round(&mut a, &mut a_space, &ts, false).await.unwrap();
            round(&mut b, &mut b_space, &ts, false).await.unwrap();
            round(&mut a, &mut a_space, &ts, false).await.unwrap();

            assert!(a.thread.project.is_none() && b.thread.project.is_none());
            assert!(a.chats.is_empty() && b.chats.is_empty());
            assert!(b_space.value(Kind::Project, &id).is_none());
            assert!(crate::projects::existing(&a_path).unwrap().is_none());
            assert!(crate::projects::existing(&b_path).unwrap().is_none());
            assert_eq!(a_path.join("keep.txt").exists(), !files);
            assert_eq!(b_path.join("keep.txt").exists(), !files);
        }
    }

    #[tokio::test]
    async fn a_project_can_keep_its_conversations_on_this_device() {
        let hub = Transport::Memory(Hub::default());
        let tmp = tempfile::tempdir().unwrap();
        let proj = tmp.path().canonicalize().unwrap().join("Secret");
        std::fs::create_dir_all(&proj).unwrap();
        crate::projects::create(&proj, "Secret").unwrap();
        let mut sa = Space::create("Desktop", None).unwrap();
        let mut sb = joined(&mut sa, "Laptop");
        let mut a = device_state(&sa);
        let mut b = device_state(&sb);
        say(&mut a, "user", "private stuff");
        a.thread.project = Some(proj.clone());
        // Global says share; the project says no, and the project wins.
        let pid = project_id(a.space.as_mut().unwrap(), &proj).unwrap();
        a.space
            .as_mut()
            .unwrap()
            .projects
            .get_mut(&proj)
            .unwrap()
            .conversations = Some(false);
        let ts = [(0usize, hub.clone())];
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut b, &mut sb, &ts, false).await.unwrap();
        assert!(b.chats.is_empty());
        // The project itself is listed on the other device.
        assert_eq!(
            b.space.as_ref().unwrap().remote_projects[&pid]["name"],
            "Secret"
        );
        // Hidden: not even listed.
        a.space
            .as_mut()
            .unwrap()
            .projects
            .get_mut(&proj)
            .unwrap()
            .hidden = true;
        let mut sc = joined(&mut sa, "Phone");
        let mut c = device_state(&sc);
        round(&mut a, &mut sa, &ts, false).await.unwrap();
        round(&mut c, &mut sc, &ts, false).await.unwrap();
        assert!(c.chats.is_empty());
    }
}
