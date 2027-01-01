//! Read a particular version of a conversation, never "all messages before
//! now". An offline reader cannot acknowledge a reply it has not received.
use super::*;
use crate::sync::core::{Body, Envelope};

/// Only a standalone receipt is safe to skip when checking transcript changes.
pub(super) fn receipt(body: &Body) -> Option<&str> {
    if body.deleted
        || body.changed.as_slice() != ["read_through"]
        || !body
            .value
            .as_object()?
            .keys()
            .all(|k| matches!(k.as_str(), "project" | "read_through"))
    {
        return None;
    }
    body.value["read_through"].as_str()
}

/// Use the same chained message identities on every device. Local row IDs,
/// titles, permissions, timestamps and working directories are irrelevant.
fn version(state: &State, sync: &SyncState, id: u64) -> Option<String> {
    content_version(state, Some(sync), id)
}

fn content_version(state: &State, sync: Option<&SyncState>, id: u64) -> Option<String> {
    let (thread, history) = state.thread_data(id)?;
    if sync
        .is_some_and(|s| s.history_gap(id) || !s.project_conversations(thread.project.as_deref()))
        || state.item_shares.received.contains(&id)
        || thread
            .project
            .as_ref()
            .is_some_and(|p| state.item_shares.projects.contains(p))
        || (history.is_empty() && thread.helper_runs.is_empty())
    {
        return None;
    }
    let tip = sync
        .and_then(|s| s.linear.as_ref()?.tip_for(s.chats.get(&id)?, history))
        .map(str::to_owned)
        .unwrap_or_else(|| line_tip(history));
    let mut branches: Vec<_> = sync
        .and_then(|s| s.branches.get(&id))
        .into_iter()
        .flatten()
        .map(|b| line_tip(&b.messages))
        .collect();
    if branches.is_empty() && thread.helper_runs.is_empty() {
        return Some(tip);
    }
    branches.sort_unstable();
    Some(fingerprint(&json!([tip, branches, thread.helper_runs])))
}

fn queue(sync: &mut SyncState, id: u64, mark: String) {
    if sync.pending_reads.get(&id) == Some(&mark)
        || sync
            .chats
            .get(&id)
            .is_some_and(|gid| sync.seen.get(&format!("chat-read:{gid}")) == Some(&mark))
    {
        return;
    }
    sync.pending_reads.insert(id, mark);
    if !sync.paused && sync.switches.background && !sync.links.is_empty() {
        sync.wanted.get_or_insert(Want::Activity);
    }
}

impl State {
    // Project folder sync stores independent conversations for offline forks.
    pub(in crate::sync) fn folder_read_version(&self, id: u64) -> Option<String> {
        content_version(self, None, id)
    }

    pub(crate) fn mark_chat_read(&mut self, id: u64) {
        self.unread.remove(&id);
        if self.sync.as_ref().is_some_and(|p| p.enabled)
            && let Some(mark) = self.folder_read_version(id)
            && let Some(pair) = &mut self.sync
        {
            pair.pending_reads.insert(id, mark);
        }
        if let Some(mark) = self.space.as_ref().and_then(|s| version(self, s, id))
            && let Some(sync) = &mut self.space
        {
            queue(sync, id, mark);
        }
    }
}

pub(super) fn publish(
    sync: &mut SyncState,
    space: &mut Space,
    id: u64,
    gid: &str,
    project: Option<String>,
) -> Result<usize> {
    let Some(mark) = sync.pending_reads.get(&id) else {
        return Ok(0);
    };
    let records = space.item(Kind::Chat, gid);
    if records.is_empty() || records.iter().any(|(_, _, b)| b.deleted) {
        return Ok(0);
    }
    let known = records.iter().any(|(_, _, b)| receipt(b) == Some(mark));
    if !known {
        // A partial field update must never claim the project, title or turns.
        space.put_chat(
            gid,
            json!({"project":project,"read_through":mark}),
            vec!["read_through".into()],
            false,
        )?;
    }
    sync.seen.insert(format!("chat-read:{gid}"), mark.clone());
    sync.pending_reads.remove(&id);
    Ok(usize::from(!known))
}

pub(super) fn receive(
    state: &mut State,
    sync: &mut SyncState,
    id: u64,
    gid: &str,
    records: &[(&String, &Envelope, &Body)],
    updated: bool,
) -> usize {
    let visible = updated && state.viewed_chat == Some(id);
    if !visible && !state.unread.contains(&id) {
        return 0;
    }
    let key = format!("chat-read:{gid}");
    let applied = sync.seen.get(&key).map(String::as_str);
    let mut marks = records.iter().rev().filter_map(|(_, _, b)| receipt(b));
    // Avoid paging in a long unread conversation just to replay an old receipt.
    if !visible && !marks.clone().any(|m| Some(m) != applied) {
        return 0;
    }
    let Some(mark) = version(state, sync, id) else {
        return 0;
    };
    // A later local "Mark unread" is a reminder. Replaying the same receipt
    // must not silently clear it or send an unread notification to peers.
    if applied == Some(mark.as_str()) {
        return 0;
    }
    if marks.any(|m| m == mark) {
        sync.seen.insert(key, mark);
        return usize::from(state.unread.remove(&id));
    }
    if visible {
        queue(sync, id, mark);
    }
    0
}

#[test]
fn synced_read_status_tracks_edits_and_forks_but_ignores_renames() -> Result<()> {
    let mut state = State::default();
    let id = state.chat_id;
    let mut sync = SyncState::new(Space::create("Desktop", None)?.id);
    state.history.push(Message::new("user", "Before"));
    state.history.push(Message::new("assistant", "Answer"));
    let original = version(&state, &sync, id).unwrap();
    state.thread.title = "New name".into();
    assert_eq!(version(&state, &sync, id).unwrap(), original);
    state.history = Default::default();
    state.history.push(Message::new("user", "Edited"));
    state.history.push(Message::new("assistant", "Answer"));
    let edited = version(&state, &sync, id).unwrap();
    assert_ne!(edited, original);
    sync.branches.insert(
        id,
        vec![BranchInfo {
            messages: vec![Message::new("user", "Another direction")],
            ..Default::default()
        }],
    );
    assert_ne!(version(&state, &sync, id).unwrap(), edited);
    Ok(())
}
