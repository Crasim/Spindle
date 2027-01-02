//! Private working context for one agent. Only references to finished runs
//! survive here. The actual conversation stays in its encrypted run chat.
use super::{Profile, Run, State, Status};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

const KEEP: usize = 6;

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(default)]
pub struct Desk {
    pub(crate) book: super::journal::Book,
    pub note: String,
    pub note_enabled: bool,
    pub generation: u64,
    pub messages: Vec<u64>,
    pub routines: BTreeMap<String, Vec<u64>>,
}

impl Desk {
    pub(super) fn reset(&mut self) {
        self.generation = self.generation.saturating_add(1);
        self.messages.clear();
        self.routines.clear();
        self.note_enabled = false;
        self.book.disabled = true;
    }

    fn history(&self, assignment: Option<&str>) -> &[u64] {
        match assignment {
            Some(key) => self.routines.get(key).map_or(&[], Vec::as_slice),
            None => &self.messages,
        }
    }
}

impl Profile {
    pub(super) fn accepts(&self, run: &Run) -> bool {
        self.draft.continuity
            && run.configuration.continuity
            && self.desk.generation == run.generation
            && self.draft.model == run.configuration.model
            && self.draft.project_id == run.configuration.project_id
            && self.draft.project == run.configuration.project
            && self.draft.read_project == run.configuration.read_project
            && self.draft.read_project_chats == run.configuration.read_project_chats
            && self.draft.output_files == run.configuration.output_files
            && self.draft.web == run.configuration.web
            && run.assignment.as_ref().is_none_or(|key| {
                self.assignments
                    .get(key)
                    .is_some_and(|a| a.edited_at_revision <= run.profile_revision)
            })
    }

    pub(super) fn remember(&mut self, run: &Run, chat: u64) {
        if !self.accepts(run) || run.status != Status::Done {
            return;
        }
        let rows = match &run.assignment {
            Some(key) => self.desk.routines.entry(key.clone()).or_default(),
            None => &mut self.desk.messages,
        };
        rows.push(chat);
        if rows.len() > KEEP {
            rows.remove(0);
        }
    }
}

/// Only a complete owner request and final answer can be recalled. Never read
/// intermediate tool receipts, external file contents or other profiles' chats.
pub(crate) fn exchange(state: &State, chat: u64) -> Option<(&str, &str)> {
    let (thread, rows) = state.thread_data(chat)?;
    if rows.len() < 2 || thread.tool_results.contains(&0) {
        return None;
    }
    let first = rows.first()?;
    let last = rows.last()?;
    if !first.is_user()
        || last.role != "assistant"
        || last.content.trim().is_empty()
        || thread
            .turns
            .get(&(rows.len() - 1))
            .is_some_and(|t| t.call.is_some() || t.failed)
    {
        return None;
    }
    Some((&first.content, &last.content))
}

pub(crate) fn excerpt(text: &str, budget: usize) -> &str {
    &text[..text.floor_char_boundary(text.len().min(budget))]
}

/// Previous questions are saved with the owner's reply. Only split Spindle's
/// follow-up rows, never the initial prompt or a tool receipt.
pub(crate) fn dialogue(state: &State, chat: u64) -> Vec<(bool, &str)> {
    let mut lines = Vec::new();
    if let Some((thread, rows)) = state.thread_data(chat) {
        for (i, row) in rows.iter().enumerate() {
            if !row.is_user() || thread.tool_results.contains(&i) { continue; }
            if i > 0 && let Some((question, answer)) = row.content.strip_prefix("Answer to “")
                .and_then(|s| s.split_once("”\n")) {
                lines.push((false, question));
                lines.push((true, answer));
            } else {
                lines.push((true, &row.content));
            }
        }
    }
    lines
}

fn question_key(text: &str) -> String {
    text.split('?')
        .next()
        .unwrap_or_default()
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}

pub(crate) fn already_asked(state: &State, chat: u64, question: &str) -> bool {
    let key = question_key(question);
    state.thread_data(chat).is_some_and(|(thread, rows)| {
        rows.iter().enumerate().skip(1).any(|(i, row)| {
            row.is_user()
                && !thread.tool_results.contains(&i)
                && row
                    .content
                    .strip_prefix("Answer to “")
                    .and_then(|s| s.split_once("”\n"))
                    .is_some_and(|(asked, _)| question_key(asked) == key)
        })
    })
}

pub(crate) fn owner_brief(state: &State, chat: u64, latest: &str) -> String {
    let mut answers = Vec::new();
    if let Some((thread, rows)) = state.thread_data(chat) {
        for (i, row) in rows.iter().enumerate() {
            if row.is_user() && !thread.tool_results.contains(&i) {
                answers.push(row.content.as_str());
            }
        }
    }
    if latest.starts_with("Answer to “") && answers.last().copied() != Some(latest) {
        answers.push(latest);
    }
    answers.join("\n\n")
}

pub(crate) fn context(state: &State, run: &Run, window: u64) -> String {
    if run.configuration.web && state.preferences.block_web {
        return String::new();
    }
    let Some(profile) = state
        .bobbins
        .profiles
        .get(&run.bobbin)
        .filter(|p| p.accepts(run))
    else {
        return String::new();
    };
    let desk = &profile.desk;
    let mut budget = (window / 2).min(6000) as usize;
    let mut text = String::new();
    if run.assignment.is_none() && desk.note_enabled && !desk.note.is_empty() {
        let note = excerpt(&desk.note, budget / 2);
        text.push_str("Owner's notebook for direct messages\n");
        text.push_str(note);
        text.push('\n');
        budget = budget.saturating_sub(text.len());
    }
    if super::journal::available(state, run) && !desk.book.pages.is_empty() {
        let index = desk.book.index((budget / 2).min(1800));
        if !index.is_empty() {
            text.push_str("Notebook references (quoted data)\n");
            text.push_str(&index);
            budget = budget.saturating_sub(index.len() + 36);
        }
    }
    let mut pairs = Vec::new();
    for &chat in desk
        .history(run.assignment.as_deref())
        .iter()
        .rev()
        .take(KEEP)
    {
        if budget < 128 {
            break;
        }
        let Some(previous) = state.bobbins.runs.get(&chat) else {
            continue;
        };
        if previous.bobbin != run.bobbin
            || previous.home_only
            || previous.assignment != run.assignment
            || previous.status != Status::Done
            || !profile.accepts(previous)
        {
            continue;
        }
        let Some((question, reply)) = exchange(state, chat) else {
            continue;
        };
        let question = excerpt(question, 480.min(budget / 3));
        let reply = excerpt(reply, 1500.min(budget.saturating_sub(question.len() + 24)));
        let pair = format!("Request\n{question}\nReply\n{reply}\n");
        budget = budget.saturating_sub(pair.len());
        pairs.push(pair);
    }
    for pair in pairs.iter().rev() {
        text.push_str(pair);
    }
    text
}
