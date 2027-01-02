//! Active linear histories only. Keep the COW page directory and a record
//! frontier. Interleaved edits, changes to old rows and forks use the tree merge.
use super::*;
use crate::state::{History, ThreadInfo, ToolResults, Turns};
use crate::sync::core::{Body, Envelope};
type Revisions<'a> = [(&'a String, &'a Envelope, &'a Body)];

#[derive(Clone)]
pub(super) struct Cursor {
    gid: String,
    ids: std::sync::Arc<Vec<String>>,
    tip: String,
    metadata: String,
    history: History,
    turns: Turns,
    results: ToolResults,
}

impl Cursor {
    pub(super) fn tip_for(&self, gid: &str, history: &History) -> Option<&str> {
        (self.gid == gid && self.history.shares_storage(history)).then_some(&self.tip)
    }

    pub(super) fn present(&self, space: &Space, gid: &str, project: &Option<String>) -> bool {
        let records = space.item(Kind::Chat, gid);
        self.ids
            .iter()
            .eq(records.iter().take(self.ids.len()).map(|r| r.0))
            && super::super::core::lww(&records[..self.ids.len()])
                .is_some_and(|v| v["project"] == json!(project))
    }
}

fn metadata(t: &ThreadInfo) -> String {
    fingerprint(&json!([
        t.title,
        t.model,
        t.pinned,
        t.archived,
        t.section,
        t.project,
        t.prompt_versions,
        t.prompt_family,
        t.imported_from,
        t.imported_messages,
        t.title_edited,
        t.project_lead,
        t.imported_usage,
        t.claude_route,
        t.summary,
        t.helper_runs
    ]))
}

fn simple(s: &SyncState, gid: &str, id: u64) -> bool {
    !s.selected_versions.contains_key(gid)
        && !s.pending_versions.contains(gid)
        && !s.branches.contains_key(&id)
        && !s.resend_chats.contains(&id)
        && !s.pending_merges.contains_key(gid)
        && !s.pending_main.contains(gid)
        && !s.main.contains_key(gid)
        && !s.dropped.get(gid).is_some_and(|d| !d.is_empty())
        && !s.seen.contains_key(&format!("chat:held:{gid}"))
        && !s.seen.contains_key(&format!("chat-partial:{gid}"))
        && !s.history_gap(id)
        && s.seen.contains_key(&format!("chatview:{gid}"))
}

pub(super) fn capture(
    s: &mut SyncState,
    state: &State,
    gid: &str,
    id: u64,
    records: &Revisions,
    tip: &str,
) {
    if state.chat_id != id {
        return;
    }
    s.linear = None;
    if state.history.is_empty()
        || !simple(s, gid, id)
        || legacy_provider_id(crate::providers::route(&state.thread.model).0).is_some()
    {
        return;
    }
    s.linear = Some(Cursor {
        gid: gid.to_owned(),
        ids: std::sync::Arc::new(records.iter().map(|r| r.0.clone()).collect()),
        tip: tip.to_owned(),
        metadata: metadata(&state.thread),
        history: state.history.clone(),
        turns: state.thread.turns.clone(),
        results: state.thread.tool_results.clone(),
    });
}
pub(super) fn unchanged(s: &SyncState, state: &State, gid: &str, id: u64) -> bool {
    state.chat_id == id
        && s.linear.as_ref().is_some_and(|c| {
            c.gid == gid
                && simple(s, gid, id)
                && c.history.shares_storage(&state.history)
                && c.turns.shares_storage(&state.thread.turns)
                && c.results.shares_storage(&state.thread.tool_results)
                && c.metadata == metadata(&state.thread)
        })
}

pub(super) fn apply(
    s: &mut SyncState,
    state: &mut State,
    gid: &str,
    id: u64,
    records: &Revisions,
) -> Option<usize> {
    if !unchanged(s, state, gid, id) {
        return None;
    }
    let cursor = s.linear.as_ref()?;
    let old = cursor.ids.len();
    if old > records.len() || !cursor.ids.iter().eq(records.iter().take(old).map(|r| r.0)) {
        return None;
    }
    if old == records.len() {
        return Some(0);
    }
    let mut tip = cursor.tip.clone();
    let mut tail = vec![];
    for (_, envelope, body) in &records[old..] {
        if reading::receipt(body).is_some() {
            continue;
        }
        if body.deleted
            || body.changed.as_slice() != ["turns"]
            || body
                .value
                .as_object()?
                .keys()
                .any(|key| key != "turns" && key != "project")
        {
            return None;
        }
        let values = body.value["turns"].as_array()?;
        if values.is_empty() {
            return None;
        }
        for value in values {
            let t: Turn = serde_json::from_value(value.clone()).ok()?;
            if t.p != tip || t.h != chat::turn_hash(&tip, &t.role, &t.content, &t.images) {
                return None;
            }
            tip.clone_from(&t.h);
            tail.push((t, *envelope));
        }
    }
    if tail.is_empty() {
        capture(s, state, gid, id, records, &tip);
        return Some(reading::receive(state, s, id, gid, records, false));
    }
    // No state mutation until the entire chain has been verified.
    for (t, e) in tail {
        restore_turn(
            state.history.len(),
            &t.info,
            &mut state.thread.turns,
            &mut state.thread.tool_results,
        );
        if t.role == "assistant" && t.info["failed"] != true && t.info["subagent"] != true {
            let at = t.info["reply_at"]
                .as_i64()
                .unwrap_or((e.clock.wall / 1000) as i64);
            state.placement.remember(
                id,
                state.thread.project.as_deref(),
                at.min(crate::automation::now()),
                &e.device,
            );
        }
        state
            .history
            .push(Message::new(&t.role, t.content).with_images(t.images));
    }
    state.note_thread_update(id);
    s.seen
        .insert(format!("chatview:{gid}"), format!("appended-{tip}"));
    capture(s, state, gid, id, records, &tip);
    reading::receive(state, s, id, gid, records, true);
    Some(1)
}
