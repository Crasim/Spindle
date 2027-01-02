use crate::ollama::Message;
mod helpers;
mod writer;
mod segments;
pub(crate) mod pages;
pub use helpers::{HelperBadge, HelperRun, HelperStatus};

pub const MAX_SWARM_MEMBERS: usize = 8;

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct MemberSpec {
    pub role: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub done_when: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assignment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<HelperBadge>,
}
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, VecDeque},
    fs::{self, File},
    io::Read,
    path::{Path, PathBuf},
    sync::Arc,
};

/// Read-only snapshots share the transcript and its indices until a writer edits
/// one of them. Transparent serialization preserves the existing session format.
#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(transparent)]
pub struct Shared<T>(Arc<T>, #[serde(skip)] Option<(std::sync::Weak<T>, usize)>);

pub type History = Shared<segments::Messages>;

impl From<Vec<Message>> for History {
    fn from(rows: Vec<Message>) -> Self { rows.into_iter().collect() }
}

impl History {
    pub(crate) fn push(&mut self, message: Message) {
        self.write_from(self.len()).push(message);
    }

    pub(crate) fn extend(&mut self, rows: impl IntoIterator<Item = Message>) {
        let history = self.write_from(self.len());
        for row in rows { history.push(row); }
    }

    pub(crate) fn truncate(&mut self, len: usize) {
        self.write_from(len).truncate(len);
    }
}

pub type ToolResults = Shared<segments::ResultSet>;

impl ToolResults {
    #[cfg(test)]
    pub(crate) fn remove(&mut self, row: &usize) -> bool {
        self.write_from(*row).remove(row)
    }

    pub(crate) fn insert(&mut self, row: usize) -> bool {
        self.write_from(row).insert(row)
    }
}

/// Share individual records as well as the map, so adding one tool call cannot
/// clone every prior call, attachment, permission record and edit.
pub type Turns = Shared<segments::RowMap<pages::Record<Turn>>>;

impl Turns {
    pub(crate) fn entry(&mut self, index: usize) -> std::collections::btree_map::Entry<'_, usize, pages::Record<Turn>> {
        self.write_from(index).entry(index)
    }

    pub(crate) fn same_record(&self, other: &Self, index: usize) -> bool {
        self.shares_storage(other) || self.0.get(&index) == other.0.get(&index)
    }

    pub(crate) fn insert(&mut self, index: usize, turn: Turn) -> Option<pages::Record<Turn>> {
        self.write_from(index).insert(index, turn.into())
    }

    pub(crate) fn get(&self, index: &usize) -> Option<&Turn> {
        self.0.get(index).map(std::ops::Deref::deref)
    }

    pub(crate) fn get_mut(&mut self, index: &usize) -> Option<&mut Turn> {
        self.write_from(*index).get_mut(index).map(std::ops::DerefMut::deref_mut)
    }

    pub(crate) fn values(&self) -> impl DoubleEndedIterator<Item = &Turn> + Clone {
        self.0.values().map(std::ops::Deref::deref)
    }
}

impl<T> Shared<T> {
    pub(crate) fn shares_storage(&self, other: &Self) -> bool {
        Arc::ptr_eq(&self.0, &other.0)
    }

    /// Only trust a dirty boundary for the exact snapshot we forked from.
    /// Coalesced saves, imports and arbitrary mutable access fall back to comparison.
    pub(crate) fn unchanged_before(&self, prior: &Self) -> usize {
        if self.shares_storage(prior) { return usize::MAX; }
        self.1.as_ref().filter(|(base, _)| base.as_ptr() == Arc::as_ptr(&prior.0))
            .map_or(0, |(_, row)| *row)
    }
}

impl<T: Clone> Shared<T> {
    fn write_from(&mut self, row: usize) -> &mut T {
        if Arc::strong_count(&self.0) > 1 {
            self.1 = Some((Arc::downgrade(&self.0), row));
        } else if let Some((_, first)) = &mut self.1 {
            *first = (*first).min(row);
        }
        Arc::make_mut(&mut self.0)
    }
}

impl<T: PartialEq> PartialEq for Shared<T> {
    fn eq(&self, other: &Self) -> bool { self.shares_storage(other) || self.0 == other.0 }
}

impl<T> std::ops::Deref for Shared<T> {
    type Target = T;
    fn deref(&self) -> &T { &self.0 }
}

impl<T: Clone> std::ops::DerefMut for Shared<T> {
    fn deref_mut(&mut self) -> &mut T {
        self.1 = None;
        Arc::make_mut(&mut self.0)
    }
}

impl<T> From<T> for Shared<T> {
    fn from(value: T) -> Self { Self(Arc::new(value), None) }
}

impl<I, T: FromIterator<I>> FromIterator<I> for Shared<T> {
    fn from_iter<Iter: IntoIterator<Item = I>>(items: Iter) -> Self {
        T::from_iter(items).into()
    }
}

impl<T: Clone + IntoIterator> IntoIterator for Shared<T> {
    type Item = T::Item;
    type IntoIter = T::IntoIter;
    fn into_iter(self) -> Self::IntoIter { Arc::unwrap_or_clone(self.0).into_iter() }
}

impl<'a, T> IntoIterator for &'a Shared<T> where &'a T: IntoIterator {
    type Item = <&'a T as IntoIterator>::Item;
    type IntoIter = <&'a T as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter { self.0.as_ref().into_iter() }
}

impl<'a, T: Clone> IntoIterator for &'a mut Shared<T> where &'a mut T: IntoIterator {
    type Item = <&'a mut T as IntoIterator>::Item;
    type IntoIter = <&'a mut T as IntoIterator>::IntoIter;
    fn into_iter(self) -> Self::IntoIter { std::ops::DerefMut::deref_mut(self).into_iter() }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Worker {
    pub role: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub files: Vec<String>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub assignment: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub after: Vec<String>,
    pub model: String,
    pub answer: Option<String>,
    #[serde(default)]
    pub corrections: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub badge: Option<HelperBadge>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub swarm_id: Option<String>,
}

#[derive(Clone, Serialize, Deserialize)]
pub(crate) struct WaitingSwarm {
    pub brief: String,
    pub workers: Vec<Worker>,
    pub blocked_role: String,
}

#[derive(Clone, Serialize, Deserialize)]
pub enum Mode {
    Summary(Box<crate::engine::summarize::Rebuild>),
    /// Historical wire name for a tool-enabled turn.
    Chat,
    Conversation,
    Plan(u64),
    Build(String),
    Swarm(Vec<Worker>),
    Council(Vec<Worker>),
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Task {
    /// The initial request ID survives tool continuations and delayed approvals.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinating_swarm: Option<String>,
    /// A user explicitly assigned this turn to a subagent.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subagent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_conversation: Option<String>,
    /// This turn was explicitly queued behind work in the same chat.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub queued_follow_up: bool,
    /// When this prompt or continuation entered the queue.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub queued_at: Option<i64>,
    /// Tool actions already taken in this run of work, counting toward the limit.
    #[serde(default, skip_serializing_if = "no_steps")]
    pub steps: u32,
    /// This message carries a tool result back to the model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub tool_result: bool,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pastes: Vec<Attachment>,
    /// Base64 images attached to this message for a vision model.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub images: Vec<String>,
    #[serde(default)]
    pub continuation: crate::generation::Continuation,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub hold_reason: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub retry_at: Option<i64>,
    #[serde(default)]
    pub chain: Vec<String>,
    /// Only skip these once-disconnected models for this queued request.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disconnected: Vec<String>,
    #[serde(default)]
    pub origin: Option<u64>,
    #[serde(default)]
    pub schedule: Option<u64>,
    #[serde(default)]
    pub actual: Option<String>,
    pub id: u64,
    pub text: String,
    pub model: String,
    pub mode: Mode,
    pub context: String,
    pub steering: Vec<String>,
    #[serde(default)]
    pub skill: Option<(String, String)>,
}

fn default_zoom() -> u16 {
    100
}

fn no_steps(n: &u32) -> bool {
    *n == 0
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ToolNote {
    pub summary: String,
    pub status: String,
}

/// A tool call waiting for the user's decision (`approved` false) or approved and waiting to
/// run (`approved` true).
#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct Pending {
    /// Exact predecessor for an undoable full-text rewrite in a contained workspace.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub rewrite_base: Option<[u8; 32]>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub remote: Option<crate::sync::remote::Request>,
    /// Keep the result in ordinary Chat, with browser reads as its only tool.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub chat_read_only: bool,
    pub id: u64,
    pub chat: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    /// The folder tools work in.
    pub root: PathBuf,
    pub call: crate::tools::Envelope,
    pub risk: crate::policy::Risk,
    pub target: PathBuf,
    pub model: String,
    pub trust: crate::policy::Trust,
    /// The trust level that applied, and what it allows for this action.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub level: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permit: Option<crate::trust::Permit>,
    /// A higher built-in level that would allow this, offered as "trust more for this chat".
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub raise: Option<String>,
    pub steps: u32,
    pub created: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub permission_row: Option<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_prerequisite: Option<SandboxPrerequisite>,
    #[serde(default)]
    pub approved: bool,
    /// How it was allowed, for the log.
    #[serde(default)]
    pub reason: String,
    /// What the action would change, when the call itself doesn't show it (applying changes).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub preview: String,
}

/// A historical decision. These records never grant access.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum PermissionDecision {
    Requested,
    Approved(crate::policy::Level),
    UsedGrant { scope: crate::policy::Level, grant: u64 },
    Denied,
    Blocked,
    AlreadyDenied,
    Revoked,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum SandboxRequirement {
    RuntimeMissing,
    CheckRequired,
    CheckFailed,
}

impl SandboxRequirement {
    pub fn label(self) -> &'static str {
        match self {
            Self::RuntimeMissing => "Spindle's Python runtime was missing",
            Self::CheckRequired => "The sandbox needed a passing check",
            Self::CheckFailed => "The last sandbox check failed",
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct SandboxPrerequisite {
    pub requested_tool: String,
    pub requirement: SandboxRequirement,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct PermissionEvent {
    pub time: i64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request: Option<u64>,
    pub tool: String,
    pub decision: PermissionDecision,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox_prerequisite: Option<SandboxPrerequisite>,
    /// The trust level that blocked it, when that was the reason.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<String>,
}

impl PermissionEvent {
    pub(crate) fn merge(log: &mut Vec<Self>, events: impl IntoIterator<Item = Self>) {
        for event in events {
            if !log.contains(&event) { log.push(event); }
        }
        log.sort_by_key(|event| event.time);
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
pub(crate) struct ChatQuestion {
    pub id: u64,
    pub row: usize,
    pub prompt: String,
    pub choices: Vec<String>,
    pub model: String,
}

impl ChatQuestion {
    pub(crate) fn choice_index(&self, reply: &str) -> Option<usize> {
        let &[digit @ b'1'..=b'4'] = reply.trim().as_bytes() else { return None };
        let index = usize::from(digit - b'1');
        (index < self.choices.len()).then_some(index)
    }

    pub(crate) fn numbered_label(index: usize, label: &str) -> String {
        let number = index + 1;
        let label = label.strip_prefix(&format!("{number}. "))
            .or_else(|| label.strip_prefix(&format!("{number}) "))).unwrap_or(label);
        format!("{number}. {label}")
    }
}

impl Pending {
    pub(crate) fn delegation_exception(&self) -> bool {
        matches!(self.call.call, crate::tools::Call::CallModel { .. })
            && self.permit == Some(crate::trust::Permit::Deny)
    }

    /// The approvals offered for this request: what its trust level allows asking for.
    pub fn offered(&self, preferences: &crate::policy::ApprovalPreferences) -> Vec<crate::policy::Level> {
        use crate::{policy::Level, trust::Permit};
        if self.remote.as_ref().is_some_and(|r| r.delegated()) {
            return vec![Level::Once];
        }
        if matches!(self.call.call, crate::tools::Call::DesktopControl(_)) {
            return vec![Level::Once];
        }
        if matches!(self.call.call, crate::tools::Call::HostShell { .. }) {
            return if preferences.manual(self.risk) || self.permit == Some(Permit::Deny) {
                vec![Level::Once]
            } else {
                vec![Level::Once, Level::Task, Level::Session, Level::Conversation]
            };
        }
        if let crate::tools::Call::CallModel { model, assignment, trust, .. } = &self.call.call {
            if crate::engine::cli_helpers::Cli::from_id(model).is_some() && !assignment.trim().is_empty() {
                return vec![Level::Once];
            }
            return if self.permit == Some(Permit::Chat) && trust.is_none() {
                vec![Level::Once, Level::Conversation]
            } else { vec![Level::Once] };
        }
        let mut offered = match self.permit {
            Some(Permit::Chat) => {
                let mut offered = vec![Level::Once, Level::Conversation];
                for level in preferences.levels(self.risk, self.trust) {
                    if !offered.contains(level) {
                        offered.push(*level);
                    }
                }
                offered
            }
            Some(_) => {
                let mut offered = preferences.levels(self.risk, self.trust).to_vec();
                if !offered.contains(&Level::Once) {
                    offered.insert(0, Level::Once);
                }
                offered
            }
            None => preferences.levels(self.risk, self.trust).to_vec(),
        };
        if matches!(self.risk, crate::policy::Risk::Write | crate::policy::Risk::ReadOutside | crate::policy::Risk::SandboxBuild)
            && !preferences.manual(self.risk) && offered.contains(&Level::Conversation)
        {
            offered.insert(1, Level::Session);
            if self.remote.is_none() && !matches!(self.call.call,crate::tools::Call::Apply {}) {
                offered.insert(1,Level::Task);
            }
        }
        offered
    }

    pub(crate) fn approval_root(&self) -> &Path {
        if matches!(self.call.call, crate::tools::Call::Apply {}) || self.risk == crate::policy::Risk::SandboxBuild {
            self.project.as_deref().unwrap_or(&self.root)
        } else {
            &self.root
        }
    }
    /// The project or private chat folder stays the same when build inputs use a sandbox copy.
    pub(crate) fn permission_target(&self) -> &Path {
        if self.risk == crate::policy::Risk::SandboxBuild {
            self.project.as_deref().unwrap_or(&self.root)
        } else {
            &self.target
        }
    }

    pub(crate) fn allowed_once_by_user(&self) -> bool {
        self.approved && self.reason == "Allowed once by you"
    }

    pub(crate) fn confirmed_change(&self) -> bool {
        self.risk == crate::policy::Risk::Destructive && self.allowed_once_by_user()
    }

    pub(crate) fn permission_event(&self, decision: PermissionDecision) -> PermissionEvent {
        PermissionEvent {
            time: crate::automation::now(),
            request: Some(self.id),
            tool: self.call.call.name().into(),
            trust: (decision == PermissionDecision::Blocked && self.permit == Some(crate::trust::Permit::Deny))
                .then(|| self.level.clone()),
            decision,
            sandbox_prerequisite: self.sandbox_prerequisite.clone(),
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
pub struct ActionRecord {
    pub id: u64,
    pub time: i64,
    pub chat: u64,
    pub model: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub tool: String,
    pub summary: String,
    pub risk: crate::policy::Risk,
    pub decision: String,
    /// Empty until the action finishes; then a short result or the error.
    #[serde(default)]
    pub outcome: String,
    #[serde(default)]
    pub ok: bool,
}

#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub struct Attachment {
    pub path: String,
    pub text: String,
}

#[derive(Clone)]
pub struct BrowserRead {
    pub id: u64,
    pub destination: Option<reqwest::Url>,
    pub approved_origin: Option<String>,
    pub locating: Option<std::time::Instant>,
    pub model: String,
    pub steps: u32,
    pub call: crate::tools::Envelope,
    pub read_only_chat: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct State {
    #[serde(default)]
    pub(crate) libraries: crate::libraries::Library,
    /// Local reporting preferences and normalized counters. Only opted-in summaries cross devices.
    #[serde(default)]
    pub(crate) reporting: crate::reporting::Reports,
    /// Owner settings and restricted run markers are local. Live permissions never deserialize.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub(crate) model_access: BTreeMap<String, crate::engine::supervision::Profile>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) limited_runs: std::collections::BTreeSet<u64>,
    #[serde(skip)]
    pub(crate) monitor: crate::engine::supervision::Monitor,
    #[serde(skip)]
    pub(crate) task_choices: Vec<crate::engine::grants::Choice>,
    #[serde(skip)]
    pub(crate) background_drafts: BTreeMap<u64,crate::engine::background_draft::Draft>,
    #[serde(skip)]
    pub(crate) storage_error: pages::ReadFailure,
    /// Local to this workspace. Never inherited from a provider or a sync peer.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) development_only: bool,
    /// Sign-in plan protection belongs to this workspace and is never copied by sync.
    #[serde(default)]
    pub(crate) household_reserve: u8,
    /// Local counters survive restarts and retries. Never send them to a provider.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub run_usage: BTreeMap<u64, RunUsage>,
    /// Local execution cursors. Synced chat text must never start a second runner.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) worklists: BTreeMap<u64, std::sync::Arc<crate::engine::worklist::Worklist>>,
    /// Opt-ins for native CLI helpers installed on this device. Excluded from sync settings.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) cli_helpers: std::collections::BTreeSet<String>,
    /// Calls owned by this process, retained locally for crash recovery.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) local_helper_runs: BTreeMap<String, u64>,
    /// Public streaming output, scoped to the individual call and never serialized.
    #[serde(skip)]
    pub(crate) helper_previews: BTreeMap<String, tokio::sync::watch::Receiver<crate::ollama::ReplyPreview>>,
    /// Explicitly attached snapshots used in chats for the matching project.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_notes: BTreeMap<PathBuf, Vec<Attachment>>,
    /// A local visibility choice. A project archive never changes the individual
    /// archived bits on its chats or the project's files and sync policy.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) archived_projects: std::collections::BTreeSet<PathBuf>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) project_source_sizes: BTreeMap<PathBuf, crate::compaction::SourceSizePolicy>,
    #[serde(default, skip_serializing_if = "crate::bobbins::Registry::is_empty")]
    pub bobbins: crate::bobbins::Registry,
    #[serde(default, skip_serializing_if = "crate::sync::placement::Placement::is_empty")]
    pub placement: crate::sync::placement::Placement,
    #[serde(default)]
    pub(crate) item_shares: crate::sync::item_share::Shares,
    #[serde(skip)]
    pub browser_session: Option<crate::browser_link::Paired>,
    #[serde(skip)]
    pub browser_reads: BTreeMap<u64, BrowserRead>,
    #[serde(default)]
    pub unread: std::collections::BTreeSet<u64>,
    #[serde(skip)]
    pub viewed_chat: Option<u64>,
    /// A short-lived country result from the OS location provider. It is never saved or synced.
    #[serde(skip)]
    pub located_web_country: Option<(String, std::time::Instant)>,
    #[serde(default)]
    pub received_threads: std::collections::BTreeSet<String>,
    #[serde(default)]
    pub transfer_namespace: Option<[u8; 16]>,
    #[serde(default)]
    pub thread: ThreadInfo,
    #[serde(default)]
    pub sync: Option<crate::sync::Pairing>,
    /// Sync across devices (conversations, projects, settings…): this device's identity,
    /// switches, transports and maps. Records themselves live in the data folder.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub space: Option<crate::sync::adapter::SyncState>,
    /// Local project and chat bindings kept when this device leaves a sync space.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub detached_spaces: BTreeMap<String, crate::sync::adapter::DetachedSpace>,
    #[serde(skip)]
    pub sync_status: String,
    #[serde(default)]
    pub automation: crate::automation::Automation,
    #[serde(default)]
    pub council: Vec<String>,
    #[serde(default)]
    pub providers: Vec<crate::providers::Provider>,
    /// Connections explicitly removed on this device. Never exported to peers.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub(crate) dismissed_providers: std::collections::BTreeSet<String>,
    /// The last successful Ollama catalog for this device's configured endpoint.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub ollama_catalog: Option<(String, Vec<String>)>,
    #[serde(default)]
    pub preferences: Preferences,
    #[serde(default)]
    pub favorites: Vec<String>,
    /// Models hidden from the picker. They stay connected and usable by existing work.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub hidden_models: std::collections::BTreeSet<String>,
    /// Personal and per-project memories (see `memory.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub memories: Vec<crate::memory::Memory>,
    /// The latest sandbox check; running code is on only when it passed.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sandbox: Option<crate::sandbox::Report>,
    /// Standing permissions the user gave (see `policy.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty", serialize_with = "crate::policy::persistent_grants")]
    pub grants: Vec<crate::policy::Grant>,
    /// Tool calls waiting for the user's decision, and approved calls waiting to run.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub requests: Vec<Pending>,
    /// Every tool action: what was asked, what was decided and what happened. Newest last.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub actions: Vec<ActionRecord>,
    /// Local troubleshooting entries. Sync transports send conversation records separately.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub failures: Vec<crate::diagnostics::Failure>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sync_diagnostics: Vec<crate::diagnostics::SyncEvent>,
    #[serde(default, skip_serializing_if = "VecDeque::is_empty")]
    pub slow_operations: VecDeque<crate::diagnostics::SlowOperation>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub diagnostic_capture: Option<crate::diagnostics::Capture>,
    /// Projects whose memory is turned off.
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub memory_off: std::collections::BTreeSet<PathBuf>,
    /// Money budget per paid API provider. Missing entries use the $50-a-day default.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub budgets: BTreeMap<String, crate::meter::Budget>,
    /// Estimated spending per provider: (time, dollars), about six weeks kept.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub spend: BTreeMap<String, Vec<(i64, f64)>>,
    /// Credits left with each provider that reports them. Refreshed, not saved.
    #[serde(skip)]
    pub balances: BTreeMap<String, f64>,
    /// Advanced per-model settings, keyed by qualified model ID.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub tuning: BTreeMap<String, Tuning>,
    #[serde(default)]
    pub chats: BTreeMap<u64, Conversation>,
    #[serde(default)]
    pub chat_id: u64,
    pub model: String,
    pub history: History,
    pub queue: VecDeque<Task>,
    pub held: bool,
    pub serial: u64,
    pub goal: String,
    pub plan: Option<(u64, String)>,
    pub pending: Option<Attachment>,
    pub attachment: Option<Attachment>,
    pub drafts: BTreeMap<String, String>,
    pub skills: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) skill_grants: BTreeMap<String, crate::skill_safety::Grant>,
    #[serde(skip)]
    pub(crate) skill_review: Option<std::sync::Arc<crate::skill_safety::Review>>,
}

/// How much a reasoning model should think before answering.
#[derive(Clone, Copy, Default, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub enum Thinking {
    #[default]
    Default,
    Off,
    Low,
    Medium,
    High,
}
impl Thinking {
    pub const ALL: [Thinking; 5] = [
        Thinking::Default,
        Thinking::Off,
        Thinking::Low,
        Thinking::Medium,
        Thinking::High,
    ];
    pub fn label(self) -> &'static str {
        match self {
            Thinking::Default => "Model default",
            Thinking::Off => "Off",
            Thinking::Low => "Low",
            Thinking::Medium => "Medium",
            Thinking::High => "High",
        }
    }
    /// The effort name used by OpenAI-style and Ollama APIs.
    pub fn effort(self) -> Option<&'static str> {
        match self {
            Thinking::Low => Some("low"),
            Thinking::Medium => Some("medium"),
            Thinking::High => Some("high"),
            _ => None,
        }
    }
}

/// Advanced settings for one model. Every field defaults to "let the model decide".
#[derive(Clone, Default, PartialEq, Debug, Serialize, Deserialize)]
pub struct Tuning {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<crate::compaction::Policy>,
    #[serde(default, skip_serializing_if = "is_default_thinking")]
    pub thinking: Thinking,
    /// An exact thinking value the model reported (Ollama /api/show), used instead of
    /// `thinking` when set.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub think_value: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temperature: Option<f32>,
    /// Price override in dollars per million input and output tokens, for providers whose
    /// catalogs don't publish prices.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_in: Option<f64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub price_out: Option<f64>,
    /// Maximum context Spindle should use, also requested from local Ollama models.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub context: Option<u64>,
    /// How far this model is trusted to act on the computer; `None` uses its size and age.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust: Option<crate::policy::Trust>,
    /// The model's trust level (`crate::trust`); `None` is Untrusted.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_level: Option<String>,
}
fn is_default_thinking(t: &Thinking) -> bool {
    *t == Thinking::Default
}
impl Tuning {
    pub(crate) const CONTEXT_RANGE: std::ops::RangeInclusive<u64> = 2_048..=1_048_576;

    pub fn validate(&self) -> Result<()> {
        if let Some(p) = &self.compaction {
            p.validate()?;
        }
        if let Some(t) = self.temperature {
            ensure!(
                (0.0..=2.0).contains(&t),
                "Temperature must be between 0 and 2"
            );
        }
        if let Some(c) = self.context {
            ensure!(
                Self::CONTEXT_RANGE.contains(&c),
                "Context window must be between 2,048 and 1,048,576 tokens"
            );
        }
        Ok(())
    }
}

#[derive(Clone, Serialize, Deserialize)]
#[serde(default)]
pub struct ToolStepLimits {
    pub conversation: u32,
    pub bobbins: u32,
    pub pause_at_limit: bool,
}

/// Zero leaves that particular limit disabled.
#[derive(Clone, Copy, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunLimits {
    pub calls: u32,
    pub tokens: u64,
    pub minutes: u32,
    /// Opt into a hard stop instead of automatically renewing the token allowance.
    pub pause_at_tokens: bool,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct RunUsage {
    pub started_at: i64,
    pub calls: u32,
    pub tokens: u64,
    /// Manual or automatic renewals for this run, independent of account limits.
    pub extra_tokens: u64,
    #[serde(skip_serializing_if="BTreeMap::is_empty")]
    pub(crate) billing: BTreeMap<String, RouteUsage>,
    pub reason: Option<String>,
    pub(crate) chain: Vec<String>,
    pub(crate) disconnected: Vec<String>,
}

/// Local to the run ledger. Account labels never enter messages or sync payloads.
#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct RouteUsage {
    pub attempts: u32,
    pub metered: u32,
    pub helpers: u32,
    pub input: u64,
    pub output: u64,
    pub cached: Option<u64>,
}

impl Default for ToolStepLimits {
    fn default() -> Self {
        Self { conversation: 30, bobbins: 12, pause_at_limit: false }
    }
}

impl ToolStepLimits {
    pub(crate) fn for_run(&self, bobbin: bool) -> u32 {
        if bobbin { self.bobbins } else { self.conversation }.max(1)
    }
}

#[derive(Clone, Copy, Serialize, Deserialize)]
#[serde(default)]
pub struct ReplyNotifications {
    pub enabled: bool,
    pub approvals: bool,
    pub show_text: bool,
}

impl Default for ReplyNotifications {
    fn default() -> Self {
        Self { enabled: true, approvals: true, show_text: true }
    }
}

#[derive(Clone, Serialize, Deserialize)]
pub struct Preferences {
    #[serde(default)]
    pub compaction: crate::compaction::Policy,
    #[serde(default)]
    pub compact_sidebar: bool,
    /// Ordered device-local shortcuts. An empty list deliberately leaves just Misc.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_tabs: Option<Vec<String>>,
    /// Independent order of the views listed inside Misc on this device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sidebar_misc_order: Vec<String>,
    /// This device only. Live conversation updates keep their own unread state.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub imports_unread: bool,
    /// This device's keyboard overrides. Missing uses the registry default,
    /// an empty string explicitly leaves the action unbound.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub keyboard_shortcuts: BTreeMap<String, String>,
    /// Width the user dragged the sidebar to; `None` uses the default for the window size.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub sidebar_width: Option<u16>,
    pub enter_sends: bool,
    #[serde(default = "crate::memory::enabled")]
    pub enter_steers: bool,
    /// Opt in to a separate prompt preparation request on this device.
    #[serde(default)]
    pub enhancement_workflows: bool,
    #[serde(default)]
    pub tool_steps: ToolStepLimits,
    #[serde(default)]
    pub run_limits: RunLimits,
    /// Approval thresholds are local to this device and workspace.
    #[serde(default)]
    pub approvals: crate::policy::ApprovalPreferences,
    /// The user's own trust levels, after the built-in ones.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub trust_levels: Vec<crate::trust::Level>,
    /// Per-project limits on model trust, by project folder.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub project_trust: BTreeMap<PathBuf, crate::trust::ProjectRule>,
    /// Set once existing models have been given trust levels.
    #[serde(default)]
    pub trust_migrated: bool,
    #[serde(default)]
    pub reply_notifications: ReplyNotifications,
    #[serde(default)]
    pub nerd_stats: bool,
    /// Background release checks on this device. Downloads always require a click.
    #[serde(default = "crate::memory::enabled")]
    pub auto_check_updates: bool,
    /// Keep secondary message actions in the tools menu even on a wide display.
    #[serde(default)]
    pub compact_composer: bool,
    #[serde(default)]
    pub over_18: bool,
    pub text_size: u8,
    /// Interface zoom in percent, changed with Ctrl+Scroll or Ctrl+Plus/Minus.
    #[serde(default = "default_zoom")]
    pub zoom: u16,
    #[serde(default)]
    pub accent: crate::widgets::Accent,
    #[serde(default)]
    pub theme: crate::widgets::Theme,
    /// Use and save memories in chats.
    #[serde(default = "crate::memory::enabled")]
    pub memory: bool,
    /// Personal memories, used in every chat.
    #[serde(default = "crate::memory::enabled")]
    pub personal_memory: bool,
    /// Project memories, for every project unless turned off for one.
    #[serde(default = "crate::memory::enabled")]
    pub project_memory: bool,
    /// Apply the model's sandbox edits to the project when a reply finishes, with Undo,
    /// instead of asking each time.
    #[serde(default = "crate::memory::enabled")]
    pub auto_apply: bool,
    /// Block network access for the model browser while allowing local page tests.
    #[serde(default)]
    pub block_web: bool,
    /// Local disclosure settings. Independent of model trust and device pairing.
    #[serde(default)]
    pub(crate) privacy: crate::privacy::Settings,
    /// Local permissions for reads from this device's built-in browser.
    #[serde(default)]
    pub(crate) web_access: crate::public_web::Policy,
    /// Country explicitly shared with models for regional web tasks on this device.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub web_country: String,
    /// Whether the user allows Spindle to use this device's OS location service.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub use_os_location: Option<bool>,
    /// This device's preferred Chromium executable. Empty uses browser discovery.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub browser_path: String,
    #[serde(default)]
    pub browser_allowlist: Vec<String>,
    #[serde(default)]
    pub browser_blocklist: Vec<String>,
    #[serde(default)]
    pub browser_mode: crate::browser_link::Mode,
    /// Browser access preferences belong to this workspace on this device.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub disabled_browsers: Vec<crate::browser::LinkBrowser>,
    /// Local app control permissions for this workspace.
    #[serde(default)]
    pub app_control: crate::computer_use::Access,
    /// ComfyUI address for /image and the image tool, such as http://localhost:8188.
    #[serde(default)]
    pub comfyui: String,
    /// Where Ollama runs, such as http://model-host.local:11434; empty means this
    /// computer (or SPINDLE_OLLAMA).
    #[serde(default)]
    pub ollama: String,
    /// Whether Ollama is one of the providers. On by default on a computer (where Ollama
    /// usually runs), off on a phone; Settings › Model providers adds or removes it.
    #[serde(default = "ollama_default")]
    pub ollama_on: bool,
    /// Where projects from other devices are kept on this one (asked the first time sync
    /// brings one). Empty: not chosen yet, so they wait.
    #[serde(default)]
    pub projects_dir: String,
    /// Checkpoint for the built-in image workflow; empty picks an SDXL one.
    #[serde(default)]
    pub comfy_checkpoint: String,
    /// A workflow in ComfyUI's API format to use instead of the built-in one.
    #[serde(default)]
    pub comfy_workflow: String,
    /// ComfyUI API workflow with an input image, used for /image edit.
    #[serde(default)]
    pub comfy_edit_workflow: String,
    #[serde(default)]
    pub sd_webui: String,
    #[serde(default)]
    pub image_backend: crate::comfy::Backend,
    #[serde(default)]
    pub image_aspect_ratio: String,
    #[serde(default)]
    pub image_transparent: bool,
    /// Images made per prompt unless the request says; 0 means one.
    #[serde(default)]
    pub image_count: u32,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub comfy_profiles: Vec<crate::comfy::Workflow>,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub comfy_profile: String,
    /// Speech server (OpenAI-compatible audio API); empty uses the Ollama server.
    #[serde(default)]
    pub speech_url: String,
    /// API key for the speech server, if it needs one.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub speech_key: String,
    /// Text-to-speech model; empty picks one Ollama reports as able to speak.
    #[serde(default)]
    pub tts_model: String,
    #[serde(default)]
    pub tts_voice: String,
    /// Speech-to-text model; empty picks one Ollama reports as hearing audio.
    #[serde(default)]
    pub stt_model: String,
    /// Read each finished reply aloud.
    #[serde(default)]
    pub read_aloud: bool,
    /// Run in the background (starts at sign-in; closing the window hides it to the tray).
    #[serde(default)]
    pub background: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub start_on_sign_in: Option<bool>,
    /// Who speaks: "" for the OpenAI-style server above (Ollama by default), "fish" for
    /// Fish Audio.
    #[serde(default)]
    pub tts_provider: String,
    /// Who transcribes: "" or "fish", as above.
    #[serde(default)]
    pub stt_provider: String,
    /// Fish Audio API key, server (empty for api.fish.audio), models and voice.
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub fish_key: String,
    #[serde(default)]
    pub fish_url: String,
    #[serde(default)]
    pub fish_tts_model: String,
    /// A Fish Audio voice (its model id); empty uses Fish Audio's default voice.
    #[serde(default)]
    pub fish_voice: String,
    #[serde(default)]
    pub fish_voice_name: String,
    #[serde(default)]
    pub fish_stt_model: String,
    /// Built-in speech (tts_provider or stt_provider "builtin"): the Whisper size to listen
    /// with and the voice to speak with ("system" for the operating system's own).
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub builtin_whisper: String,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub builtin_voice: String,
    /// Android: built-in speech uses only on-device voices and recognition.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub private_speech: bool,
    #[serde(default)]
    pub live_dictation: crate::speech::LiveDictation,
}
impl Default for Preferences {
    fn default() -> Self {
        Self {
            compaction: Default::default(),
            compact_sidebar: false,
            sidebar_tabs: None,
            sidebar_misc_order: Vec::new(),
            imports_unread: false,
            keyboard_shortcuts: BTreeMap::new(),
            sidebar_width: None,
            enter_sends: true,
            enter_steers: true,
            enhancement_workflows: false,
            tool_steps: ToolStepLimits::default(),
            run_limits: RunLimits::default(),
            approvals: Default::default(),
            trust_levels: Vec::new(),
            project_trust: BTreeMap::new(),
            trust_migrated: true,
            reply_notifications: ReplyNotifications::default(),
            nerd_stats: false,
            auto_check_updates: true,
            compact_composer: false,
            over_18: false,
            text_size: 16,
            zoom: 100,
            accent: Default::default(),
            theme: Default::default(),
            memory: true,
            personal_memory: true,
            project_memory: true,
            auto_apply: true,
            block_web: false,
            privacy: Default::default(),
            web_access: Default::default(),
            web_country: String::new(),
            use_os_location: None,
            browser_path: String::new(),
            browser_allowlist: vec![],
            browser_blocklist: vec![],
            browser_mode: Default::default(),
            disabled_browsers: vec![],
            app_control: Default::default(),
            comfyui: String::new(),
            ollama: String::new(),
            ollama_on: ollama_default(),
            projects_dir: String::new(),
            comfy_checkpoint: String::new(),
            image_aspect_ratio: String::new(),
            image_transparent: false,
            image_count: 0,
            comfy_profiles: vec![],
            comfy_profile: String::new(),
            comfy_workflow: String::new(),
            comfy_edit_workflow: String::new(),
            sd_webui: String::new(),
            image_backend: crate::comfy::Backend::default(),
            speech_url: String::new(),
            speech_key: String::new(),
            tts_model: String::new(),
            tts_voice: String::new(),
            stt_model: String::new(),
            read_aloud: false,
            background: false,
            start_on_sign_in: None,
            tts_provider: String::new(),
            stt_provider: String::new(),
            fish_key: String::new(),
            builtin_whisper: String::new(),
            builtin_voice: String::new(),
            private_speech: false,
            live_dictation: Default::default(),
            fish_url: String::new(),
            fish_tts_model: String::new(),
            fish_voice: String::new(),
            fish_voice_name: String::new(),
            fish_stt_model: String::new(),
        }
    }
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct Conversation {
    #[serde(default)]
    pub thread: ThreadInfo,
    pub history: History,
    pub goal: String,
    pub plan: Option<(u64, String)>,
}

#[derive(Clone, Serialize, Deserialize)]
pub struct PromptVersion {
    pub group: String,
    pub number: u64,
}

#[derive(Clone, Default, Serialize, Deserialize)]
pub struct ThreadInfo {
    /// Transient validation of a single request. Never sync or persist source snapshots.
    #[serde(skip)]
    pub(crate) finance: crate::finance::Book,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) imported_usage: Option<crate::project_usage::Imported>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) questions: Vec<ChatQuestion>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub helper_runs: Vec<HelperRun>,
    /// Runnable work belongs to the device handling this chat, like its task queue.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub(crate) waiting_swarms: BTreeMap<String, WaitingSwarm>,
    /// The chat trusts its model more than usual, for this chat only.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub trust_bump: Option<crate::trust::Bump>,
    /// Capabilities the user allowed for a model for the rest of this chat.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub chat_permits: Vec<(String, crate::trust::Capability)>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) source_size_policy: Option<crate::compaction::SourceSizePolicy>,
    /// The note this local writing conversation was opened from.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) note: Option<crate::notebook::Link>,
    /// Local source and shared prefix of an explicitly forked chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub forked_from: Option<(u64, usize)>,
    /// Stable identity of a conversation copied from another local application.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_from: Option<String>,
    /// Navigation metadata for a saved Claude project session, never model input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) claude_route: Option<std::sync::Arc<crate::libraries::timeline::routes::Route>>,
    /// Length of the original bulk import. Later activity is a normal update.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub imported_messages: Option<usize>,
    /// Manual titles always take precedence over import repair suggestions.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub title_edited: bool,
    /// The coordinating conversation of an explicitly created Dynamic project.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub project_lead: bool,
    /// Prompt position → shared identifier for independently saved versions.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub prompt_versions: BTreeMap<usize, PromptVersion>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub prompt_family: Option<String>,
    #[serde(default, skip_serializing_if = "std::collections::BTreeSet::is_empty")]
    pub edited_messages: std::collections::BTreeSet<usize>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction: Option<crate::compaction::Policy>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<crate::compaction::Summary>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub started: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub pinned: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub archived: bool,
    #[serde(default, skip_serializing_if = "String::is_empty")]
    pub section: String,
    /// Files tools made in this chat's own folder since the last reply, shown as file cards on
    /// the next finished reply.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub produced: Vec<String>,
    /// Changes in this conversation's sandbox copy not yet applied to the project.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub sandbox_changes: Vec<String>,
    /// The prompt whose tools last refreshed the local project copy.
    #[serde(skip)]
    pub(crate) sandbox_request: Option<usize>,
    /// User-role messages that carry tool results back to the model.
    #[serde(default, skip_serializing_if = "segments::ResultSet::is_empty")]
    pub tool_results: ToolResults,
    /// Files the model changed since it last checked its work (ran, tested or opened them).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub unchecked: Vec<String>,
    /// Replies Spindle has continued automatically toward the conversation's goal.
    #[serde(default, skip_serializing_if = "is_zero32")]
    pub goal_runs: u32,
    /// The model said the goal is met.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub goal_done: bool,
    /// Where earlier messages were compacted for the model: message position at the time →
    /// exchanges the summary covered. Shown as a divider in the conversation.
    #[serde(default, skip_serializing_if = "std::collections::BTreeMap::is_empty")]
    pub compactions: std::collections::BTreeMap<usize, usize>,
    /// The living plan for this conversation (see `plan.rs`).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub steps: Vec<crate::plan::Step>,
    /// User amendments to the active plan, in order of precedence (latest last).
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub plan_changes: Vec<String>,
    /// Corrections entered while a tool is working. The next model step takes them.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pending_steering: Vec<String>,
    /// Plan edits made by the user, keyed by the number of messages at the time.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub plan_notes: BTreeMap<usize, crate::plan::Update>,
    /// Project folder this conversation belongs to; `None` is a standalone chat.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<PathBuf>,
    pub title: String,
    pub model: String,
    /// A model selection shown at the end of the chat until its next matching reply.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelChange>,
    pub turns: Turns,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct ModelChange {
    pub from: String,
    pub to: String,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub enum Verification {
    Changed,
    Failed,
    Passed,
}

/// Successful local staging of one exact revision from a helper conversation.
#[derive(Clone, PartialEq, Serialize, Deserialize)]
pub(crate) struct HelperFileReceipt {
    pub helper: String,
    pub source: String,
    pub destination: String,
    pub revision: String,
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Turn {
    /// Local execution provenance. Never grants permission to dispatch a tool.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub run_id: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) helper_file_receipt: Option<HelperFileReceipt>,
    /// An explicit /resume may start a fresh tool budget for this ordinary chat request.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub(crate) stopped_at_tool_limit: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub coordinating_swarm: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub prompt_resources: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) privacy_aliases: Vec<u64>,
    /// Verification evidence from the tool dispatched by this turn.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification: Option<Verification>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub verification_target: Option<String>,
    /// End-of-response evidence for a user-requested repair.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub repair_checked: Option<bool>,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub subagent: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub parent_model: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub helper_conversation: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub request_at: Option<i64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reply_at: Option<i64>,
    /// The optional task brief sent with the first request, retained for tool follow-ups.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) enhancement_brief: Option<String>,
    /// A status from Spindle after a run failed, rather than text from the model.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub failed: bool,
    /// The tool call this reply made, in the taught format, so the model sees it again in
    /// the history (the reply text shown keeps it out).
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub call: Option<String>,
    /// The range actually delivered by a successful workspace read at this revision.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub read_span: Option<crate::tools::ReadSpan>,
    /// Edits Spindle applied to the project when this reply finished.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub applied: Option<Applied>,
    /// Successful tool edits to files in the chat's own workspace.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) edits: Vec<crate::edit_summary::Edit>,
    /// The tool this reply called, with what happened.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub tool: Option<ToolNote>,
    /// Kept with the reply so exports and synced copies carry the permission history.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub permissions: Vec<PermissionEvent>,
    /// How this reply changed the conversation's plan.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub plan: Option<crate::plan::Update>,
    /// Memories this reply saved, so the desktop can offer Undo.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub remembered: Vec<u64>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub artifacts: Vec<Attachment>,
    /// Workspace HTML previews published by a tool, with a fallback when the files are absent.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub html_previews: Vec<Attachment>,
    /// Workspace-relative 3D presentations. Binary files stay subject to file sync settings.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub model_previews: Vec<String>,
    /// Workspace-relative references only. Resolved again on the device opening the file.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub file_previews: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub pastes: Vec<Attachment>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub released_attachments: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub output_budget: Option<u64>,
    #[serde(default, skip_serializing_if = "is_zero")]
    pub earlier_output: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub(crate) empty_retry: Option<crate::generation::EmptyAttempt>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub cached_input: Option<u64>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub cache_write: Option<u64>,
    #[serde(default,skip_serializing_if="Option::is_none")]
    pub reasoning_tokens: Option<u64>,
    pub model: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub model_selection: Option<ModelChange>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub fallback_from: Option<String>,
    pub input: u64,
    pub output: u64,
    pub tokens_per_second: Option<f64>,
    pub window: Option<u64>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window_override: Option<u64>,
    pub files: Vec<String>,
}

/// An automatic apply of the sandbox copy to the project, which the user can undo.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct Applied {
    pub summary: String,
    pub diff: String,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub(crate) edits: Vec<crate::edit_summary::Edit>,
    /// Folder holding the project's earlier versions of the files.
    pub keep: std::path::PathBuf,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub undone: Option<String>,
}

fn is_zero32(n: &u32) -> bool {
    *n == 0
}

fn is_zero(n: &u64) -> bool {
    *n == 0
}

impl ThreadInfo {
    pub fn select_model(&mut self, previous: &str, selected: &str) {
        if (self.started || !self.turns.is_empty()) && !previous.is_empty() && previous != selected {
            let from = self.model_selection.take().map_or_else(|| previous.to_owned(), |change| change.from);
            self.model_selection = (from != selected).then(|| ModelChange { from, to: selected.to_owned() });
        }
        self.model = selected.to_owned();
    }

    pub fn take_model_selection(&mut self, requested: &str) -> Option<ModelChange> {
        if self.model_selection.as_ref().is_some_and(|change| change.to == requested) {
            self.model_selection.take()
        } else {
            None
        }
    }

    pub fn label<'a>(&'a self, history: &'a History) -> &'a str {
        if self.title.is_empty() {
            history
                .first()
                .and_then(Message::first_line)
                .unwrap_or("New chat")
        } else {
            &self.title
        }
    }
}

impl Task {
    /// Steering forwards only the message text and removes the waiting task.
    /// Never offer it for work that would lose attachments or execution state.
    pub(crate) fn can_steer_as_text(&self) -> bool {
        matches!(self.mode, Mode::Chat | Mode::Conversation)
            && self.context.is_empty() && self.images.is_empty() && self.pastes.is_empty()
            && self.steering.is_empty() && self.skill.is_none() && self.schedule.is_none()
            && !self.tool_result && !self.subagent && !self.continuation.pending()
            && self.helper_conversation.is_none() && self.coordinating_swarm.is_none()
    }

    pub fn run_id(&self) -> u64 {
        self.run_id.unwrap_or(self.id)
    }

    pub fn fallback_from(&self, actual: &str) -> Option<&str> {
        (actual != self.model && self.chain.iter().any(|model| model == actual))
            .then_some(self.model.as_str())
    }
}

pub const APK_SKILL_NAME: &str = "android-apk";
pub const APK_SKILL: &str = include_str!("../skills/android-apk/SKILL.md");
pub const BROWSER_SKILL_NAME: &str = "browser-use";
pub const BROWSER_SKILL: &str = include_str!("../skills/browser-use/SKILL.md");
pub const BUILTIN_SKILLS: [(&str, &str); 11] = [
    (APK_SKILL_NAME, APK_SKILL),
    (BROWSER_SKILL_NAME, BROWSER_SKILL),
    ("spindle", include_str!("../skills/spindle/SKILL.md")),
    ("image-generation", include_str!("../skills/image-generation/SKILL.md")),
    ("image-editing", include_str!("../skills/image-editing/SKILL.md")),
    ("comfyui-workflows", include_str!("../skills/comfyui-workflows/SKILL.md")),
    ("workspace-files", include_str!("../skills/workspace-files/SKILL.md")),
    ("web-research", include_str!("../skills/web-research/SKILL.md")),
    ("html-preview", include_str!("../skills/html-preview/SKILL.md")),
    ("notes-workflow", include_str!("../skills/notes-workflow/SKILL.md")),
    ("project-recall", include_str!("../skills/project-recall/SKILL.md")),
];

pub(crate) fn builtin_skill(name: &str) -> Option<&'static str> {
    BUILTIN_SKILLS.iter().find(|(key, _)| *key == name).map(|(_, text)| *text)
}

pub(crate) fn skill_description(definition: &str) -> &str {
    definition.lines()
        .skip(1)
        .take_while(|line| *line != "---")
        .find_map(|line| line.strip_prefix("description:").map(str::trim))
        .unwrap_or("")
}

impl State {
    pub(crate) fn provider_work_chat(&self, id: &str) -> Option<u64> {
        let uses = |model: &str| crate::providers::route(model).0 == id;
        for task in &self.queue {
            let worker_uses = match &task.mode {
                Mode::Council(workers) | Mode::Swarm(workers) => workers.iter()
                    .any(|w| w.answer.is_none() && uses(&w.model)),
                _ => false,
            };
            if uses(&task.model) || task.actual.as_deref().is_some_and(uses) || worker_uses {
                return Some(task.origin.unwrap_or(self.chat_id));
            }
        }
        for pending in &self.requests {
            if uses(&pending.model) || matches!(&pending.call.call,
                crate::tools::Call::CallModel { model, workers, .. } if uses(model) || workers.iter().any(|w| uses(&w.model))) {
                return Some(pending.chat);
            }
        }
        if let Some((&chat, _)) = self.browser_reads.iter().find(|(_, read)| uses(&read.model)) {
            return Some(chat);
        }
        self.local_helper_runs.iter().find_map(|(run, &chat)| {
            self.thread_data(chat)?.0.helper_runs.iter()
                .any(|r| r.id == *run && uses(&r.model)).then_some(chat)
        })
    }

    pub(crate) fn ensure_provider_idle(&self, id: &str) -> Result<()> {
        if let Some(chat) = self.provider_work_chat(id) {
            anyhow::bail!("Finish or stop work in chat #{chat} before removing this connection.");
        }
        Ok(())
    }

    pub(crate) fn remove_provider(&mut self, id: &str) -> Result<()> {
        self.ensure_provider_idle(id)?;
        let index = self.providers.iter().position(|p| p.id == id).context("Unknown provider")?;
        self.providers[index].forget_key()?;
        let profile = self.providers.remove(index);
        self.automation.accounts.remove(id);
        self.dismissed_providers.insert(crate::sync::adapter::dismissal_key(&profile));
        for task in &mut self.queue {
            task.chain.retain(|m| crate::providers::route(m).0 != id);
        }
        self.automation.chain.retain(|m| crate::providers::route(m).0 != id);
        self.favorites.retain(|m| crate::providers::route(m).0 != id);
        Ok(())
    }

    pub(crate) fn provider_name(&self, id: &str) -> &str {
        if let Some(device) = id.strip_prefix("relay-") {
            return self.space.as_ref().and_then(|s| s.relay_catalog.get(device)).map_or("Paired device", |h| h.name.as_str());
        }
        match id {
            "ollama" => "Ollama",
            "ollama-cloud" => "Ollama Cloud",
            _ => self.providers.iter().find(|p| p.id == id).map_or("Disconnected", |p| p.name.as_str()),
        }
    }

    pub(crate) fn model_label(&self, model: &str) -> String {
        if let Some(cli) = crate::engine::cli_helpers::Cli::from_id(model) { return cli.label().into(); }
        let (provider, tag) = crate::providers::route(model);
        if let Some(remote) = crate::sync::model_relay::spec(self,model) { return format!("{} · {}",remote.label,self.provider_name(provider)); }
        if tag == model { return model.to_owned(); }
        format!("{tag} · {}", self.provider_name(provider))
    }

    pub(crate) fn available_provider_name(&self, label: &str) -> String {
        let occupied = |candidate: &str| {
            let folded = candidate.to_lowercase();
            (self.preferences.ollama_on && matches!(folded.as_str(), "ollama" | "ollama cloud"))
                || self.providers.iter().any(|profile| profile.name.to_lowercase() == folded)
        };
        if !occupied(label) { return label.to_owned(); }
        (2..).map(|number| {
            let suffix = format!("-{number}");
            let stem: String = label.chars().take(64usize.saturating_sub(suffix.len())).collect();
            format!("{stem}{suffix}")
        }).find(|name| !occupied(name)).unwrap()
    }

    pub(crate) fn current_plan(&self, chat: u64) -> Option<(u64, String)> {
        let (thread, saved) = if chat == self.chat_id {
            (&self.thread, &self.plan)
        } else {
            let c = self.chats.get(&chat)?;
            (&c.thread, &c.plan)
        };
        if thread.steps.is_empty() {
            return saved.clone();
        }
        // Older sessions could persist checklist edits without updating the saved draft.
        let revision = saved.as_ref().map_or(self.serial, |(rev, _)| *rev);
        Some((revision, crate::plan::checklist(&thread.steps)))
    }

    pub(crate) fn can_continue_stopped_goal(&self) -> bool {
        !self.goal.is_empty() && !self.thread.goal_done && (self.plan.is_some() || !self.thread.steps.is_empty())
            && self.history.len().checked_sub(1).and_then(|i| self.thread.turns.get(&i)).is_some_and(|t| t.failed)
            && !self.queue.iter().any(|q| q.origin.unwrap_or(self.chat_id) == self.chat_id)
            && !self.requests.iter().any(|r| r.chat == self.chat_id)
    }

    pub fn skill_definition(&self, name: &str) -> Option<&str> {
        match self.skills.get(name) {
            Some(text) => crate::skill_safety::approved(self, name).then_some(text.as_str()),
            None => builtin_skill(name),
        }
    }

    pub fn skill_catalog(&self, limit: usize, include_builtins: bool) -> String {
        BUILTIN_SKILLS.iter().filter(|_| include_builtins).map(|(name, _)| *name)
            .chain(self.skills.keys().map(String::as_str).filter(|name| {
                !include_builtins || builtin_skill(name).is_none()
            }))
            .filter_map(|name| {
                let definition = self.skill_definition(name)?;
                let description = crate::skill_safety::description(definition, 140);
                Some(if description.is_empty() {
                    format!("/{name}")
                } else {
                    format!("/{name} · {description}")
                })
            })
            .take(limit)
            .collect::<Vec<_>>()
            .join("\n")
    }

    pub fn switch_chat(&mut self, id: Option<u64>) -> Result<()> {
        for task in &mut self.queue {
            task.origin.get_or_insert(self.chat_id);
        }
        let next = if let Some(id) = id {
            self.chats.remove(&id).context("Unknown conversation")?
        } else {
            Conversation::default()
        };
        crate::computer_use::stop(Some(self.chat_id));
        self.thread.model.clone_from(&self.model);
        let previous = Conversation {
            thread: std::mem::replace(&mut self.thread, next.thread),
            history: std::mem::replace(&mut self.history, next.history),
            goal: std::mem::replace(&mut self.goal, next.goal),
            plan: std::mem::replace(&mut self.plan, next.plan),
        };
        if !self.thread.model.is_empty() {
            self.model.clone_from(&self.thread.model);
        }
        if self.queue.iter().any(|t| t.origin == Some(self.chat_id))
            || self.sync.as_ref().is_some_and(|p| p.tracks(self.chat_id))
            || !previous.history.is_empty()
            || !previous.thread.questions.is_empty()
            || self.requests.iter().any(|p| p.chat == self.chat_id)
            || !previous.goal.is_empty()
            || previous.thread.started
            || !previous.thread.steps.is_empty()
            || !previous.thread.title.is_empty()
            || previous.thread.pinned
            || previous.thread.archived
            || !previous.thread.section.is_empty()
            || self
                .automation
                .schedules
                .iter()
                .any(|s| s.chat == self.chat_id)
        {
            self.chats.insert(self.chat_id, previous);
        }
        self.chat_id = id.unwrap_or_else(|| {
            self.serial += 1;
            self.serial
        });
        self.attachment = None;
        self.pending = None;
        self.mark_chat_read(self.chat_id);
        Ok(())
    }
}

pub struct Store {
    path: PathBuf,
    // Drain and join the writer before releasing the workspace lock.
    writer: writer::SessionWriter,
    _lock: File,
}

const SESSION_MAGIC: &[u8] = b"SPINDLE-SESSION-1\0";

pub fn data_dir() -> Result<PathBuf> {
    std::env::var_os("LOCALAPPDATA")
        .or_else(|| std::env::var_os("XDG_STATE_HOME"))
        .map(PathBuf::from)
        .or_else(|| std::env::var_os("HOME").map(|h| PathBuf::from(h).join(".local/state")))
        .context("No user state directory available")
}

pub(crate) fn workspace_storage() -> Result<PathBuf> {
    static STORAGE: std::sync::OnceLock<PathBuf> = std::sync::OnceLock::new();
    if let Some(path) = STORAGE.get() {
        return Ok(path.clone());
    }
    let base = data_dir()?;
    Ok(STORAGE.get_or_init(|| resolve_workspace_storage(&base)).clone())
}

fn resolve_workspace_storage(base: &Path) -> PathBuf {
    let current = base.join("Spindle").join("state");
    if current.exists() {
        return current;
    }
    // Recognize previous installs by their encrypted session format and hashed
    // workspace directory. Reuse their location and locks in place.
    let candidates = fs::read_dir(base).into_iter().flatten().flatten();
    let mut legacy = candidates.filter(|entry| entry.file_type().is_ok_and(|kind| kind.is_dir()))
        .map(|entry| entry.path())
        .filter(|folder| {
            fs::read_dir(folder).into_iter().flatten().flatten().any(|workspace| {
                let name = workspace.file_name();
                let Some(hash) = name.to_str() else { return false };
                if hash.len() != 16 || !hash.bytes().all(|b| b.is_ascii_hexdigit())
                    || !workspace.file_type().is_ok_and(|kind| kind.is_dir()) {
                    return false;
                }
                let path = workspace.path().join("session.json");
                if !fs::symlink_metadata(&path).is_ok_and(|file| file.is_file()) {
                    return false;
                }
                let mut header = [0; SESSION_MAGIC.len()];
                File::open(path).is_ok_and(|mut file| file.read_exact(&mut header).is_ok())
                    && (header == SESSION_MAGIC || header == pages::MAGIC)
            })
        });
    match (legacy.next(), legacy.next()) {
        (Some(folder), None) => folder,
        _ => current,
    }
}

impl Store {
    /// Read an atomic snapshot without acquiring ownership, migrating, or saving.
    pub(crate) fn read_snapshot(dir:&Path)->Result<State>{
        let bytes=fs::read(dir.join("session.json"))?;
        if let Some(manifest)=bytes.strip_prefix(pages::MAGIC) {
            return Ok(pages::Paged::open(dir,manifest)?.0);
        }
        let sealed=bytes.strip_prefix(SESSION_MAGIC).context("Upgrade this workspace in Spindle first")?;
        Ok(serde_json::from_slice(&crate::vault::local(sealed,false)?)?)
    }

    pub(crate) fn troubleshooting(root: &Path) -> Result<crate::diagnostics::SavedDiagnostics> {
        // The owner publishes session snapshots by atomic replacement. Reading one here
        // doesn't need the workspace lock and never starts a second owner.
        Self::troubleshooting_at(&Self::directory(root)?)
    }

    fn troubleshooting_at(dir: &Path) -> Result<crate::diagnostics::SavedDiagnostics> {
        let bytes = fs::read(dir.join("session.json"))
            .context("No saved Spindle session for this workspace")?;
        if let Some(manifest) = bytes.strip_prefix(pages::MAGIC) {
            return pages::diagnostics(manifest);
        }
        let sealed = bytes.strip_prefix(SESSION_MAGIC).context("Open this workspace in Spindle to upgrade its session first")?;
        let plain = crate::vault::local(sealed, false)?;
        serde_json::from_slice(&plain).context("Read diagnostics from the saved session")
    }

    pub(crate) fn session_dir(&self) -> &Path {
        self.path.parent().unwrap()
    }
    pub(crate) fn directory(root: &Path) -> Result<PathBuf> {
        use std::hash::{DefaultHasher, Hash, Hasher};
        let mut hash = DefaultHasher::new();
        root.hash(&mut hash);
        Ok(workspace_storage()?.join(format!("{:016x}", hash.finish())))
    }

    pub fn open(root: &Path) -> Result<(Self, State)> {
        let _gate=crate::factory::Device::local()?.gate()?;
        Self::open_directory(&Self::directory(root)?)
    }

    pub(crate) fn open_directory(dir: &Path) -> Result<(Self, State)> {
        let _time = crate::diagnostics::Timing::start("Session load");
        fs::create_dir_all(dir)?;
        let lock = File::options()
            .write(true)
            .create(true)
            .truncate(false)
            .open(dir.join("session.lock"))?;
        try_lock(&lock)
            .context("This workspace is already open or its session lock is unavailable")?;
        let path = dir.join("session.json");
        let mut migrate = false;
        let mut saved_digest = None;
        let mut paged = None;
        let mut state: State = match fs::read(&path) {
            Ok(bytes) if bytes.starts_with(pages::MAGIC) => {
                let (state, disk) = pages::Paged::open(dir, &bytes[pages::MAGIC.len()..])
                    .context("Read conversation storage. Original files preserved")?;
                paged = Some(disk);
                state
            }
            Ok(bytes) => {
                let plain = if let Some(sealed) = bytes.strip_prefix(SESSION_MAGIC) {
                    let plain = crate::vault::local(sealed, false)?;
                    saved_digest = Some(ring::digest::digest(&ring::digest::SHA256, &plain).as_ref().try_into()?);
                    plain
                } else {
                    migrate = true;
                    bytes
                };
                serde_json::from_slice(&plain)
                    .context("Invalid session file; original preserved")?
            }
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => State::default(),
            Err(e) => return Err(e.into()),
        };
        if paged.is_none() {
            crate::artifacts::upgrade_history(&mut state.thread, &mut state.history);
            for c in state.chats.values_mut() {
                crate::artifacts::upgrade_history(&mut c.thread, &mut c.history);
            }
        }
        for request in &mut state.requests {
            // A queued operation can outlive the grant that approved it.
            if request.approved && let Some(id) = request.reason.strip_prefix("Allowed by permission #")
                .or_else(|| request.reason.split_once("(permission #").map(|(_,tail)|tail.trim_end_matches(')')))
                .and_then(|n|n.parse::<u64>().ok())
                && !state.grants.iter().any(|g|g.id==id) {
                request.approved=false;
                request.reason.clear();
            }
            if !request.approved && request.remote.is_none() && request.call.call.native()
                && request.risk == crate::policy::Risk::Native
            {
                request.risk = crate::policy::Risk::SandboxBuild;
            }
        }
        crate::trust::migrate(&mut state);
        state.held |= !state.queue.is_empty();
        let store = Self {
            writer: writer::SessionWriter::new(path.clone(), saved_digest, paged)?,
            path,
            _lock: lock,
        };
        if migrate {
            store.save(&state)?;
        }
        Ok((store, state))
    }

    /// Pre-action barriers, imports and shutdown always wait for durable storage.
    pub fn save(&self, state: &State) -> Result<()> {
        self.writer.save(state)
    }

    pub(crate) fn save_on_exit(&self, state: &State) -> Result<()> {
        // Readers such as scanners can briefly prevent replacing session.json on Windows.
        // Retry only sharing/access conflicts and only at the shutdown barrier.
        #[cfg(windows)]
        for delay in [50, 100, 200, 400, 800] {
            match self.save(state) {
                Err(err) if err.chain().any(|cause| {
                    cause.downcast_ref::<std::io::Error>()
                        .is_some_and(|io| matches!(io.raw_os_error(), Some(5 | 32 | 33)))
                }) => std::thread::sleep(std::time::Duration::from_millis(delay)),
                result => return result,
            }
        }
        self.save(state)
    }

    /// The command loop advances its revision on events that can change saved state.
    /// Pure timer wakes reuse a revision, avoiding even a snapshot clone.
    pub(crate) fn checkpoint(&self, state: &State, revision: u64) -> Result<()> {
        self.writer.checkpoint(state, revision)
    }
}

pub fn project_path(root: &Path, input: &str) -> Result<PathBuf> {
    let path = root.join(input.trim_matches('"')).canonicalize()?;
    let relative = path
        .strip_prefix(root)
        .context("Select a file inside this workspace")?;
    ensure!(
        !relative
            .components()
            .any(|c| c.as_os_str().eq_ignore_ascii_case(".git")),
        "Git internals are outside file review"
    );
    Ok(path)
}

pub fn read_project(root: &Path, input: &str, limit: usize) -> Result<Attachment> {
    let path = project_path(root, input)?;
    let relative = path.strip_prefix(root)?;
    let file = File::open(&path)?;
    ensure!(file.metadata()?.is_file(), "Expected a regular file");
    let mut bytes = Vec::new();
    file.take(limit as u64 + 1).read_to_end(&mut bytes)?;
    ensure!(
        bytes.len() <= limit,
        "File exceeds {limit} bytes; select a smaller excerpt"
    );
    Ok(Attachment {
        path: relative.display().to_string(),
        text: String::from_utf8(bytes).context("Expected UTF-8 text")?,
    })
}

pub const COMMANDS: &[&str] = &[
    "compact",
    "summary",
    "send-pastes",
    "thread",
    "threads",
    "usage",
    "sync-unlock",
    "sync-toggle",
    "preview",
    "providers",
    "automation",
    "runs",
    "resume-run",
    "sync-message",
    "fallback",
    "quota",
    "defer",
    "subagent",
    "reauth",
    "council",
    "connect",
    "disconnect",
    "refresh",
    "preferences",
    "favorite",
    "project-import",
    "read",
    "excerpt",
    "help",
    "new",
    "open",
    "goal",
    "plan",
    "model",
    "queue",
    "steer",
    "status",
    "cancel",
    "resume",
    "swarm",
    "skills",
    "permissions",
    "approve",
    "deny",
    "add",
    "exit",
];

pub fn skill_name(name: &str) -> Result<()> {
    ensure!(
        !name.is_empty()
            && name.len() <= 48
            && name.starts_with(|c: char| c.is_ascii_lowercase())
            && name
                .bytes()
                .all(|c| c.is_ascii_lowercase() || c.is_ascii_digit() || c == b'-')
            && !COMMANDS.contains(&name),
        "Use a unique lowercase skill name with letters, digits or hyphens"
    );
    Ok(())
}

pub fn parse_skill(text: &str) -> Result<String> {
    let normalized = text.replace("\r\n", "\n");
    let (meta, body) = normalized
        .strip_prefix("---\n")
        .and_then(|s| s.split_once("\n---\n"))
        .context("SKILL.md needs front matter with name and description")?;
    let field = |key: &str| {
        meta.lines()
            .find_map(|s| s.strip_prefix(key))
            .map(str::trim)
            .unwrap_or("")
    };
    let name = field("name:");
    skill_name(name)?;
    ensure!(
        !field("description:").is_empty() && !body.trim().is_empty(),
        "Missing skill description or instructions"
    );
    Ok(name.into())
}

#[cfg(all(test, windows))]
mod encryption_tests {
    use super::*;

    #[test]
    fn diagnostics_can_be_read_without_taking_the_owner_lock() {
        let dir = tempfile::tempdir().unwrap();
        let (store, mut state) = Store::open_directory(dir.path()).unwrap();
        state.goal = "Synthetic private conversation".into();
        state.diagnostic_capture = Some(crate::diagnostics::Capture::start(crate::automation::now(), 2).unwrap());
        crate::diagnostics::sync(&mut state, 10, crate::diagnostics::SyncDecision::BranchesChanged { before: 0, after: 1, added: 1 }, vec![]);
        store.save(&state).unwrap();
        assert!(Store::open_directory(dir.path()).is_err());
        let saved = Store::troubleshooting_at(dir.path()).unwrap();
        assert_eq!(saved.diagnostic_capture.unwrap().count(), 1);
        assert_eq!(saved.sync_diagnostics[0].chat, 10);
        assert_eq!(state.goal, "Synthetic private conversation");
        drop(store);
    }

    #[test]
    fn renamed_storage_reuses_existing_encrypted_workspaces() {
        let base = tempfile::tempdir().unwrap();
        let previous = base.path().join("previous-install");
        let workspace = previous.join("a3ab1b846af0d1e5");
        let (store, mut state) = Store::open_directory(&workspace).unwrap();
        state.goal = "Keep working on this".into();
        store.save(&state).unwrap();
        drop(store);
        assert_eq!(resolve_workspace_storage(base.path()), previous);
        assert_eq!(Store::open_directory(&workspace).unwrap().1.goal, state.goal);
        let empty = tempfile::tempdir().unwrap();
        assert_eq!(resolve_workspace_storage(empty.path()), empty.path().join("Spindle").join("state"));
    }

    #[test]
    fn plaintext_migrates_once_and_corruption_is_preserved() {
        let dir = tempfile::tempdir().unwrap();
        let path = dir.path().join("session.json");
        let old = State {
            goal: "password-example-secret".into(),
            ..Default::default()
        };
        fs::write(&path, serde_json::to_vec(&old).unwrap()).unwrap();
        let (store, loaded) = Store::open_directory(dir.path()).unwrap();
        assert_eq!(loaded.goal, old.goal);
        drop(store);
        let mut bytes = fs::read(&path).unwrap();
        assert!(bytes.starts_with(SESSION_MAGIC));
        assert!(!String::from_utf8_lossy(&bytes).contains(&old.goal));
        assert_eq!(Store::open_directory(dir.path()).unwrap().1.goal, old.goal);
        bytes.truncate(bytes.len() / 2);
        fs::write(&path, &bytes).unwrap();
        assert!(Store::open_directory(dir.path()).is_err());
        assert_eq!(fs::read(path).unwrap(), bytes);
    }
}

/// Wait for an exclusive lock on a file (released when the file closes). Android has no
/// standard-library file locks, so there it calls flock directly.
pub(crate) fn lock_file(file: &File) -> std::io::Result<()> {
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        loop {
            if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX) } == 0 {
                return Ok(());
            }
            let e = std::io::Error::last_os_error();
            if e.kind() != std::io::ErrorKind::Interrupted {
                return Err(e);
            }
        }
    }
    #[cfg(not(target_os = "android"))]
    file.lock()
}

/// Lock the session file for this process. The standard library's file locks aren't
/// available on Android, so there it calls flock directly (same behaviour: exclusive,
/// released when the file closes).
pub(crate) fn try_lock(file: &File) -> std::result::Result<(), std::fs::TryLockError> {
    #[cfg(target_os = "android")]
    {
        use std::os::fd::AsRawFd;
        if unsafe { libc::flock(file.as_raw_fd(), libc::LOCK_EX | libc::LOCK_NB) } == 0 {
            return Ok(());
        }
        let e = std::io::Error::last_os_error();
        return Err(if e.kind() == std::io::ErrorKind::WouldBlock {
            std::fs::TryLockError::WouldBlock
        } else {
            std::fs::TryLockError::Error(e)
        });
    }
    #[cfg(not(target_os = "android"))]
    file.try_lock()
}

fn ollama_default() -> bool {
    !cfg!(target_os = "android")
}
