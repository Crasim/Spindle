use crate::{
    engine::Engine,
    projects,
    providers::route,
    state::{Conversation, State, Store, ThreadInfo},
    vault,
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::{
    fs,
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Action {
    /// Send an edited prompt in a new version with the same preceding history.
    Resend {
        index: usize,
        original: String,
        replacement: String,
    },
    Edit {
        title: Option<String>,
        section: Option<String>,
        model: Option<String>,
    },
    Compaction(Option<crate::compaction::Policy>),
    CompactNow,
    ResendForSync,
    Pin(bool),
    Unread(bool),
    Archive(bool),
    Branch,
    Move(PathBuf),
    BranchTo(PathBuf),
    SetProject(Option<PathBuf>),
    /// The default delete is always local. Propagation requires a separate,
    /// explicit request and an origin check against current sync bindings.
    Delete,
    DeleteEverywhere,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum DeleteScope {
    Local,
    Origin,
    Replica,
}

impl State {
    pub(crate) fn delete_scope(&self, id: u64) -> DeleteScope {
        let mut scope = DeleteScope::Local;
        if let Some(sync) = self.space.as_ref().filter(|s| s.chats.contains_key(&id)) {
            if !sync.originated_here(id) { return DeleteScope::Replica; }
            scope = DeleteScope::Origin;
        }
        if let Some(pair) = self.sync.as_ref().filter(|p| p.tracks(id)) {
            if !pair.originated_here(id) { return DeleteScope::Replica; }
            scope = DeleteScope::Origin;
        }
        for link in self.item_shares.links.iter().filter(|l| l.tracks(id)) {
            if self.item_shares.received.contains(&id) || !link.originated_here(id) {
                return DeleteScope::Replica;
            }
            scope = DeleteScope::Origin;
        }
        scope
    }

    pub(crate) fn delete_chat(&mut self, id: u64, everywhere: bool) -> Result<()> {
        ensure!(!everywhere || self.delete_scope(id) == DeleteScope::Origin,
            "Only the original syncing device can delete this chat everywhere");
        self.forget_thread(id)?;
        if let Some(sync) = &mut self.space { sync.remove_chat(id, everywhere); }
        if let Some(pair) = &mut self.sync {
            if everywhere { pair.delete(id); } else { pair.remove_local(id); }
        }
        self.item_shares.received.remove(&id);
        for link in &mut self.item_shares.links { link.remove_chat(id, everywhere); }
        Ok(())
    }

    /// Group versions from existing edit markers and from the durable family marker.
    pub(crate) fn prompt_families(&self) -> std::collections::BTreeMap<u64, u64> {
        fn root(parents: &std::collections::BTreeMap<u64, u64>, mut id: u64) -> u64 {
            while let Some(next) = parents.get(&id).filter(|next| **next != id) {
                id = *next;
            }
            id
        }
        let mut first = std::collections::HashMap::new();
        let mut parents = std::collections::BTreeMap::new();
        for (id, thread) in self.chats.iter().map(|(id, c)| (*id, &c.thread)).chain([(self.chat_id, &self.thread)]) {
            for group in thread.prompt_family.as_deref().into_iter().chain(thread.prompt_versions.values().map(|v| v.group.as_str())) {
                let other = *first.entry(group).or_insert(id);
                let (a, b) = (root(&parents, id), root(&parents, other));
                parents.insert(a.max(b), a.min(b));
                parents.entry(a.min(b)).or_insert(a.min(b));
            }
        }
        parents.keys().map(|id| (*id, root(&parents, *id))).collect()
    }

    pub(crate) fn prompt_versions(&self, group: &str) -> Vec<u64> {
        let mut ids = self.chats.iter().map(|(id, c)| (*id, &c.thread))
            .chain([(self.chat_id, &self.thread)])
            .filter_map(|(id, thread)| {
                let version = thread.prompt_versions.values().find(|v| v.group == group)?;
                let synced = self.space.as_ref().and_then(|s| s.chats.get(&id));
                Some((version.number, synced, id))
            })
            .collect::<Vec<_>>();
        ids.sort_unstable();
        ids.into_iter().map(|(_, _, id)| id).collect()
    }

    /// Compaction policy a thread uses when it has no override of its own: the thread's
    /// model setting if one exists, otherwise the workspace default.
    /// The model a thread will use next.
    pub(crate) fn hidden_by_archive(&self, thread: &ThreadInfo) -> bool {
        thread.archived || thread.project.as_ref().is_some_and(|p| self.archived_projects.contains(p))
    }

    pub fn thread_model(&self, id: u64) -> &str {
        if id == self.chat_id {
            &self.model
        } else {
            self.chats
                .get(&id)
                .map(|c| &c.thread.model)
                .filter(|m| !m.is_empty())
                .unwrap_or(&self.model)
        }
    }

    pub fn default_compaction(&self, id: u64) -> crate::compaction::Policy {
        let model = self.thread_model(id);
        self.tuning
            .get(model)
            .and_then(|t| t.compaction)
            .unwrap_or(self.preferences.compaction)
    }

    /// Folder whose artifacts directory receives this thread's generated files and pastes.
    /// A project that is no longer available falls back to the workspace.
    pub fn files_root(&self, root: &Path, id: u64) -> PathBuf {
        if self.bobbins.runs.contains_key(&id) { return files_root(root, None); }
        files_root(root, self.thread_data(id).and_then(|(t, _)| t.project.as_deref()))
    }

    pub(crate) fn project_leads(&self) -> impl Iterator<Item = (&Path, u64)> {
        std::iter::once((self.chat_id, &self.thread))
            .chain(self.chats.iter().map(|(&id, c)| (id, &c.thread)))
            .filter(|(_, t)| t.project_lead && !t.archived)
            .filter_map(|(id, t)| Some((t.project.as_deref()?, id)))
    }

    pub(crate) fn project_lead(&self, path: &Path) -> Option<u64> {
        self.project_leads().find_map(|(p, id)| (p == path).then_some(id))
    }

    /// Project entry points share the main conversation. Classic still starts fresh.
    pub(crate) fn enter_project(&mut self, path: &Path) -> Result<()> {
        let lead = self.project_lead(path);
        if lead != Some(self.chat_id) {
            self.switch_chat(lead)?;
        }
        if lead.is_none() {
            self.thread.project = Some(path.to_owned());
        } else {
            self.mark_chat_read(self.chat_id);
        }
        Ok(())
    }

    pub fn thread_data(&self, id: u64) -> Option<(&ThreadInfo, &crate::state::History)> {
        if id == self.chat_id {
            Some((&self.thread, &self.history))
        } else {
            self.chats
                .get(&id)
                .map(|c| (&c.thread, &c.history))
        }
    }
    pub(crate) fn thread_mut(&mut self, id: u64) -> Result<&mut ThreadInfo> {
        if id == self.chat_id {
            Ok(&mut self.thread)
        } else {
            Ok(&mut self
                .chats
                .get_mut(&id)
                .context("Thread no longer exists")?
                .thread)
        }
    }
    pub fn conversation(&self, id: u64) -> Result<Conversation> {
        if id != self.chat_id {
            return self
                .chats
                .get(&id)
                .cloned()
                .context("Thread no longer exists");
        }
        let mut thread = self.thread.clone();
        thread.model.clone_from(&self.model);
        Ok(Conversation {
            thread,
            history: self.history.clone(),
            goal: self.goal.clone(),
            plan: self.plan.clone(),
        })
    }
    pub fn thread_work(&self, id: u64) -> (usize, usize) {
        (
            self.queue
                .iter()
                .filter(|t| t.origin.unwrap_or(self.chat_id) == id)
                .count(),
            self.automation
                .schedules
                .iter()
                .filter(|s| s.chat == id)
                .count(),
        )
    }
    pub(crate) fn insert_import(&mut self, id: u64, mut chat: Conversation) {
        chat.thread.imported_messages = Some(chat.history.len());
        self.chats.insert(id, chat);
        if self.preferences.imports_unread {
            self.note_thread_update(id);
        }
    }

    pub(crate) fn historical_import(&self, id: u64) -> bool {
        self.thread_data(id).is_some_and(|(thread, history)| {
            if let Some(n) = thread.imported_messages {
                return history.len() == n;
            }
            // Earlier imports had only an origin. Live branches have separate
            // identities. Leave chats with subsequent Spindle replies alone.
            thread.imported_from.as_deref().is_some_and(|source| !source.starts_with("branch-"))
                && thread.turns.values().next_back().is_none_or(|turn| turn.run_id.is_none())
        })
    }

    pub(crate) fn note_synced_chat(&mut self, id: u64, first_copy: bool) {
        if first_copy && !self.preferences.imports_unread && self.historical_import(id) {
            return;
        }
        self.note_thread_update(id);
    }

    pub(crate) fn note_thread_update(&mut self, id: u64) {
        if self.viewed_chat != Some(id) {
            self.unread.insert(id);
        } else {
            self.mark_chat_read(id);
        }
    }

    pub fn forget_thread(&mut self, id: u64) -> Result<()> {
        ensure!(self.thread_data(id).is_some(), "Thread no longer exists");
        self.libraries.followed.remove(&id);
        self.libraries.follow_status.remove(&id);
        self.queue
            .retain(|t| t.origin.unwrap_or(self.chat_id) != id);
        self.automation.schedules.retain(|s| s.chat != id);
        self.automation.runs.retain(|_, run| run.chat != id);
        if self.automation.wake.as_ref().is_some_and(|wake| !self.queue.iter().any(|q| q.id == wake.task)) {
            self.automation.wake = None;
            self.held = false;
        }
        if self.queue.is_empty() { self.held = false; }
        self.unread.remove(&id);
        if id == self.chat_id {
            let next = self
                .chats
                .iter()
                .rev()
                .find(|(_, c)| !self.hidden_by_archive(&c.thread))
                .map(|(&n, _)| n);
            self.switch_chat(next)?;
        }
        self.chats.remove(&id);
        self.worklists.remove(&id);
        self.placement.forget_chat(id);
        Ok(())
    }
}

pub(crate) fn files_root(workspace: &Path, project: Option<&Path>) -> PathBuf {
    project.filter(|p| crate::projects::existing(p).ok().flatten().is_some())
        .unwrap_or(workspace).to_owned()
}

fn checked_label(input: &str, max: usize, empty: bool) -> Result<String> {
    let title = input.trim();
    ensure!(
        (empty || !title.is_empty())
            && title.chars().count() <= max
            && !title.chars().any(char::is_control),
        "Enter a single line of up to {max} characters"
    );
    Ok(title.into())
}

impl Engine {
    pub fn thread_action(&mut self, id: u64, action: Action) -> Result<String> {
        ensure!(
            self.state.thread_data(id).is_some(),
            "Thread no longer exists"
        );
        let result = match action {
            Action::Resend {
                index,
                original,
                replacement,
            } => {
                ensure!(!replacement.trim().is_empty(), "Enter some message text");
                ensure!(
                    id == self.state.chat_id,
                    "Open the conversation to send an edited prompt"
                );
                ensure!(
                    !self
                        .state
                        .queue
                        .iter()
                        .any(|t| t.origin.unwrap_or(self.state.chat_id) == id),
                    "Stop the reply in progress before sending an edited prompt"
                );
                let message = self
                    .state
                    .history
                    .get(index)
                    .context("Message no longer exists")?;
                ensure!(
                    message.role == "user" && !self.state.thread.tool_results.contains(&index),
                    "Only your own prompts can be sent again"
                );
                ensure!(
                    message.content == original,
                    "This message changed while you were editing it. Review the latest text."
                );
                let images = message.images.clone();
                let pastes = self.state.thread.turns.get(&(index + 1)).map(|t| t.pastes.clone()).unwrap_or_default();
                let alternatives = crate::sync::adapter::prompt_choices(&self.state, id, index);
                let marker = self.state.thread.prompt_versions.get(&index).or_else(|| alternatives.iter().flatten()
                    .find_map(|branch| branch.prompt_versions.get(&index)));
                let group = if let Some(existing) = marker {
                    existing.group.clone()
                } else if let Some(gid) = self.state.space.as_ref().and_then(|s| s.chats.get(&id)) {
                    format!("{gid}/{index}")
                } else {
                    crate::sync::core::hex(&crate::vault::random::<16>()?)
                };
                let family = self.state.thread.prompt_family.clone()
                    .or_else(|| self.state.thread.prompt_versions.values().next().map(|v| v.group.clone()))
                    .unwrap_or_else(|| group.clone());
                let mut version = self.state.conversation(id)?;
                let title = version.thread.label(&version.history).to_owned();
                let pinned = version.thread.pinned;
                let archived = version.thread.archived;
                let versions = std::mem::take(&mut version.thread.prompt_versions);
                make_branch(&mut version);
                version.thread.title = title;
                version.thread.pinned = pinned;
                version.thread.archived = archived;
                version.thread.prompt_family = Some(family.clone());
                version.history.truncate(index);
                version.goal.clear();
                version.plan = None;
                let thread = &mut version.thread;
                thread.prompt_versions = versions.into_iter().filter(|(row, _)| *row < index).collect();
                thread.turns.retain(|k, _| *k < index);
                thread.helper_runs.retain(|run| run.history_row < index);
                thread.edited_messages.retain(|k| *k < index);
                thread.tool_results.retain(|k| *k < index);
                thread.compactions.retain(|k, _| *k <= index);
                thread.plan_notes.retain(|k, _| *k <= index);
                let number = self.state.prompt_versions(&group).iter()
                    .filter_map(|id| self.state.thread_data(*id))
                    .flat_map(|(thread, _)| thread.prompt_versions.values())
                    .filter(|v| v.group == group)
                    .map(|v| v.number)
                    .max().unwrap_or(0).saturating_add(1);
                thread.prompt_versions.insert(index, crate::state::PromptVersion { group: group.clone(), number });
                thread.steps.clear();
                thread.plan_changes.clear();
                thread.pending_steering.clear();
                thread.goal_done = false;
                thread.goal_runs = 0;
                thread.produced.clear();
                thread.sandbox_changes.clear();
                thread.unchecked.clear();
                if thread.summary.as_ref().is_some_and(|s| s.covered > index) {
                    thread.summary = None;
                }
                self.state.serial += 1;
                let branch = self.state.serial;
                crate::artifacts::inherit_files(&self.state.files_root(&self.root, id), id, branch, &version.thread)?;
                self.state.chats.insert(branch, version);
                let attachment = self.state.attachment.take();
                let pending = self.state.pending.take();
                self.state.switch_chat(Some(branch))?;
                // An edited command, such as /image, runs as the command in the new version
                // rather than going to the model as text.
                let command = replacement.trim_start().starts_with('/');
                let sent = if command {
                    self.command(replacement.trim(), false).map(|_| ())
                } else {
                    self.enqueue(&replacement, crate::state::Mode::Chat, String::new()).map(|_| ())
                };
                if let Err(error) = sent {
                    self.state.switch_chat(Some(id))?;
                    self.state.chats.remove(&branch);
                    self.state.attachment = attachment;
                    self.state.pending = pending;
                    return Err(error);
                }
                if !command && let Some(task) = self.state.queue.back_mut() {
                    task.images = images;
                    task.pastes = pastes;
                }
                let previous = &mut self.state.chats.get_mut(&id).unwrap().thread;
                previous.prompt_family = Some(family);
                previous.prompt_versions.entry(index)
                    .or_insert(crate::state::PromptVersion { group, number: 0 });
                "Edited prompt sent as a new version".into()
            }
            Action::Edit {
                title,
                section,
                model,
            } => {
                let title = title
                    .as_deref()
                    .map(|s| checked_label(s, 100, false))
                    .transpose()?;
                let section = section
                    .as_deref()
                    .map(|s| checked_label(s, 48, true))
                    .transpose()?;
                if let Some(m) = &model {
                    ensure!(self.models.contains(m), "Select an available model");
                }
                let previous = model.as_ref().map(|_| self.state.thread_model(id).to_owned());
                let info = self.state.thread_mut(id)?;
                if let Some(t) = title {
                    info.title_edited |= info.title != t;
                    info.title = t;
                }
                if let Some(s) = section {
                    info.section = s;
                }
                if let Some((m, previous)) = model.zip(previous) {
                    info.select_model(&previous, &m);
                    if id == self.state.chat_id {
                        if route(&self.state.model).0 != route(&m).0
                            && self.state.attachment.is_some()
                        {
                            self.state.pending = self.state.attachment.take();
                        }
                        self.state.model = m;
                    }
                }
                "Settings saved".into()
            }
            Action::Compaction(policy) => {
                if let Some(policy) = policy {
                    policy.validate()?;
                }
                self.state.thread_mut(id)?.compaction = policy;
                format!(
                    "Context compaction · {}",
                    policy.unwrap_or(self.state.default_compaction(id)).label()
                )
            }
            Action::CompactNow => {
                let info = self.state.thread_data(id).unwrap().0;
                let model = if id == self.state.chat_id {
                    &self.state.model
                } else {
                    &info.model
                };
                let window = info
                    .turns
                    .values()
                    .rev()
                    .filter(|t| &t.model == model)
                    .find_map(|t| t.window)
                    .unwrap_or(crate::compaction::UNKNOWN_WINDOW);
                self.state.compact_now(id, window)?
            }
            Action::ResendForSync => {
                let sync = self.state.space.as_mut().context("Set up sync first")?;
                ensure!(
                    sync.chats.contains_key(&id),
                    "This conversation hasn't synced yet"
                );
                sync.resend_chats.insert(id);
                sync.wanted = Some(crate::sync::adapter::Want::Now);
                "Full conversation queued for sync".into()
            }
            Action::SetProject(path) => {
                let project = path
                    .map(|p| {
                        crate::projects::existing(&p)?.context("Choose an existing Spindle project")
                    })
                    .transpose()?;
                let label = project
                    .as_ref()
                    .map(|p| format!("Moved to project {}", p.name))
                    .unwrap_or_else(|| "Removed from project".into());
                let thread = self.state.thread_mut(id)?;
                let target = project.map(|p| p.path);
                if thread.project != target {
                    thread.project_lead = false;
                    thread.project = target;
                }
                label
            }
            Action::Pin(value) => {
                self.state.thread_mut(id)?.pinned = value;
                "Pin updated".into()
            }
            Action::Unread(value) => {
                if value {
                    self.state.unread.insert(id);
                } else {
                    self.state.mark_chat_read(id);
                }
                "Read status updated".into()
            }
            Action::Archive(value) => {
                self.state.thread_mut(id)?.archived = value;
                if value && id == self.state.chat_id {
                    self.state.switch_chat(None)?;
                }
                if value { "Archived" } else { "Restored" }.into()
            }
            Action::Branch => {
                let mut c = self.state.conversation(id)?;
                make_branch(&mut c);
                c.thread.forked_from = Some((id, c.history.len()));
                self.state.serial += 1;
                let new_id = self.state.serial;
                crate::artifacts::inherit_files(&self.state.files_root(&self.root, id), id, new_id, &c.thread)?;
                self.state.chats.insert(new_id, c);
                self.state.switch_chat(Some(new_id))?;
                "Branch opened".into()
            }
            Action::Move(ref path) | Action::BranchTo(ref path) => {
                let moving = matches!(action, Action::Move(_));
                if moving {
                    ensure!(
                        self.state.thread_work(id) == (0, 0),
                        "Finish or remove this thread’s queued work and schedules, or branch to the project now"
                    );
                }
                let dest = projects::existing(path)?
                    .context("Choose a folder containing a Spindle project")?;
                ensure!(
                    dest.path != self.root,
                    "Thread already belongs to this workspace"
                );
                let mut conversation = self.state.conversation(id)?;
                if !moving {
                    make_branch(&mut conversation);
                }
                for turn in conversation.thread.turns.values_mut() {
                    turn.files.clear();
                }
                conversation.thread.started = true;
                let scope = route(&conversation.thread.model).0;
                let provider = self
                    .state
                    .providers
                    .iter()
                    .find(|p| p.id == scope)
                    .map(|p| (p.base.clone(), p.protocol));
                let transfer = Transfer {
                    conversation,
                    provider,
                };
                if self.state.transfer_namespace.is_none() {
                    self.state.transfer_namespace = Some(vault::random()?);
                    if let Some(store) = &self.store {
                        store.save(&self.state)?;
                    }
                }
                let operation = if moving {
                    None
                } else {
                    Some(vault::random::<16>()?)
                };
                let key = ring::digest::digest(
                    &ring::digest::SHA256,
                    &serde_json::to_vec(&(
                        self.state.transfer_namespace,
                        id,
                        operation,
                        &transfer,
                    ))?,
                );
                let receipt = crate::sync::core::hex(key.as_ref());
                deliver(&Store::directory(&dest.path)?, &receipt, &transfer)?;
                if moving {
                    self.delete_managed(id)?;
                }
                format!(
                    "{} to {}",
                    if moving { "Moved" } else { "Branched" },
                    dest.name
                )
            }
            Action::Delete | Action::DeleteEverywhere => {
                let everywhere = matches!(action, Action::DeleteEverywhere);
                self.state.delete_chat(id, everywhere)?;
                if everywhere { "Deleted here · deletion queued for sync" } else { "Deleted on this device" }.into()
            }
        };
        Ok(format!("Thread #{id} · {result}"))
    }

    fn delete_managed(&mut self, id: u64) -> Result<()> {
        if let Some(pair) = &mut self.state.sync {
            pair.delete(id);
        }
        self.state.forget_thread(id)
    }
}

pub(crate) fn make_branch(c: &mut Conversation) {
    c.thread.project_lead = false;
    c.thread.helper_runs.retain(|r| r.status != crate::state::HelperStatus::Running);
    let label = c
        .thread
        .label(&c.history)
        .chars()
        .take(84)
        .collect::<String>();
    c.thread.title = format!("{label} (branch)");
    c.thread.started = true;
    c.thread.pinned = false;
    c.thread.archived = false;
    c.thread.imported_from = None;
    c.thread.imported_messages = None;
    c.thread.imported_usage = None;
    c.thread.prompt_versions.clear();
    c.thread.prompt_family = None;
    c.thread.forked_from = None;
    c.thread.pending_steering.clear();
}

#[derive(Serialize, Deserialize)]
struct Transfer {
    conversation: Conversation,
    provider: Option<(String, crate::providers::Protocol)>,
}

fn deliver(dir: &Path, receipt: &str, transfer: &Transfer) -> Result<()> {
    let dir = dir.join("incoming-threads");
    fs::create_dir_all(&dir)?;
    let path = dir.join(format!("{receipt}.thread"));
    let plain = serde_json::to_vec(transfer)?;
    let blob = vault::local(&plain, true)?;
    let mut file = tempfile::NamedTempFile::new_in(&dir)?;
    file.write_all(&blob)?;
    file.as_file().sync_all()?;
    if let Err(err) = file.persist_noclobber(&path) {
        if err.error.kind() != std::io::ErrorKind::AlreadyExists {
            return Err(err.into());
        }
        match fs::read(&path) {
            Ok(bytes) => ensure!(
                vault::local(&bytes, false)? == plain,
                "Conflicting transfer in destination inbox"
            ),
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => {} // The recipient already committed and acknowledged this receipt.
            Err(e) => return Err(e.into()),
        }
    }
    Ok(())
}

pub fn receive(store: &Store, state: &mut State) -> Result<usize> {
    let dir = store.session_dir().join("incoming-threads");
    let entries = match fs::read_dir(dir) {
        Ok(e) => e,
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(0),
        Err(e) => return Err(e.into()),
    };
    let mut received = 0;
    for entry in entries {
        let entry = entry?;
        let path = entry.path();
        if path.extension().is_none_or(|e| e != "thread") || !entry.file_type()?.is_file() {
            continue;
        }
        let receipt = path
            .file_stem()
            .unwrap_or_default()
            .to_string_lossy()
            .to_string();
        if !state.received_threads.contains(&receipt) {
            let t: Transfer = serde_json::from_slice(&vault::local(&fs::read(&path)?, false)?)?;
            let mut c = t.conversation;
            if let Some((base, protocol)) = t.provider {
                let (_, tag) = route(&c.thread.model);
                c.thread.model = state
                    .providers
                    .iter()
                    .find(|p| {
                        p.base == base
                            && p.protocol == protocol
                            && p.models.iter().any(|m| m == tag)
                    })
                    .map(|p| format!("@{}/{tag}", p.id))
                    .unwrap_or_else(|| format!("@unavailable/{tag}"));
            }
            state.serial += 1;
            state.chats.insert(state.serial, c);
            state.unread.insert(state.serial);
            state.received_threads.insert(receipt);
            received += 1;
        }
        // Commit the imported conversation and receipt before acknowledging the delivery.
        store.save(state)?;
        fs::remove_file(path)?;
    }
    Ok(received)
}

pub fn transcript(title: &str, messages: &crate::state::History) -> String {
    let mut text = format!("# {title}\n");
    for m in messages {
        let who = match m.role.as_str() {
            "user"
                if m.content.starts_with("Tool result ")
                    || m.content.starts_with("Tool call not understood") =>
            {
                "Tool result"
            }
            "user" => "You",
            _ => "Assistant",
        };
        text.push_str(&format!("\n## {who}\n\n{}\n", m.content));
    }
    text
}

#[cfg(test)]
mod tests {
    use crate::ollama::Message;
    use super::*;
    #[test]
    fn transfer_into_an_open_workspace_is_encrypted_and_retryable() {
        let tmp = tempfile::tempdir().unwrap();
        let (store, mut state) = Store::open_directory(tmp.path()).unwrap();
        let mut c = Conversation::default();
        c.thread.title = "Private sample".into();
        c.history = vec![
            Message::new("user", "question"),
            Message::new("assistant", "answer"),
        ].into();
        let t = Transfer {
            conversation: c,
            provider: None,
        };
        deliver(tmp.path(), "repeat", &t).unwrap();
        deliver(tmp.path(), "repeat", &t).unwrap();
        let bytes = fs::read(tmp.path().join("incoming-threads/repeat.thread")).unwrap();
        assert!(!String::from_utf8_lossy(&bytes).contains("Private sample"));
        assert_eq!(receive(&store, &mut state).unwrap(), 1);
        deliver(tmp.path(), "repeat", &t).unwrap();
        assert_eq!(receive(&store, &mut state).unwrap(), 0);
        drop(store);
        let (_, state) = Store::open_directory(tmp.path()).unwrap();
        assert_eq!(state.chats.len(), 1);
        assert_eq!(
            state.chats.values().next().unwrap().thread.title,
            "Private sample"
        );
    }
}
