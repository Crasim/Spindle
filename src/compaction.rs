use crate::{
    generation,
    ollama::Message,
    state::{Attachment, State, ThreadInfo},
};
use anyhow::{Context, Result, ensure};
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

#[path = "compaction/files.rs"]
mod files;
#[path = "compaction/receipts.rs"]
mod receipts;
pub(crate) use receipts::Receipt;
pub(crate) const ATTACHED_FILE: &str = "User-attached file ";

pub const UNKNOWN_WINDOW: u64 = 4096;
const FILE_CONTEXT_PERCENT: u64 = 25;
const SOURCE_FILES_TO_FIT: u64 = 2;
/// Ask after a sustained run on the larger model. A tool chain counts as one request.
const REQUESTS_BEFORE_LARGER_OFFER: usize = 12;

pub(crate) fn file_token_budget(window: u64) -> u64 {
    window.saturating_mul(FILE_CONTEXT_PERCENT) / 100
}

pub(crate) fn source_size_target(window: u64) -> u64 {
    // Aim to fit a source file and its companion in the shared file budget.
    (file_token_budget(window) / SOURCE_FILES_TO_FIT).saturating_mul(generation::TEXT_BYTES_PER_TOKEN)
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub(crate) enum SourceSizePolicy {
    Automatic,
    ActiveModel,
    KeepWithin(u64),
}

#[derive(Clone, Copy)]
pub(crate) struct SourceGuidance {
    pub window: u64,
    pub offer_larger: bool,
}

pub(crate) fn source_size_label(window: u64) -> String {
    let bytes = source_size_target(window);
    if bytes < 1024 {
        format!("{bytes} bytes")
    } else {
        format!("{} KiB", bytes / 1024)
    }
}

impl State {
    pub(crate) fn source_size_policy(&self, id: u64) -> Option<SourceSizePolicy> {
        let (thread, _) = self.thread_data(id)?;
        thread.source_size_policy.or_else(|| {
            self.project_source_sizes.get(thread.project.as_ref()?).copied()
        })
    }

    pub(crate) fn source_guidance(&self, id: u64, model: &str, active: u64, tool_chain: bool) -> SourceGuidance {
        let mut guidance = SourceGuidance { window: active, offer_larger: false };
        match self.source_size_policy(id) {
            Some(SourceSizePolicy::ActiveModel) => return guidance,
            Some(SourceSizePolicy::KeepWithin(window)) => {
                guidance.window = active.min(window);
                return guidance;
            }
            None | Some(SourceSizePolicy::Automatic) => {}
        }
        let Some((thread, history)) = self.thread_data(id) else { return guidance; };
        let requests = history.iter().enumerate().rev()
            .filter(|(i, msg)| msg.role == "user" && !thread.tool_results.contains(i));
        let mut end = history.len();
        let mut consecutive = 0;
        let mut still_consecutive = true;
        for (position, (request, _)) in requests.enumerate() {
            let turns = thread.turns.range(request + 1..end);
            end = request;
            let mut same_model = true;
            let mut smallest = active;
            for (_, turn) in turns.clone().filter(|(_, turn)| !turn.failed && turn.window.is_some()) {
                if turn.model != model {
                    smallest = smallest.min(turn.window.unwrap_or(active));
                    same_model = false;
                }
            }
            if smallest < active {
                guidance.window = smallest;
                guidance.offer_larger = consecutive >= REQUESTS_BEFORE_LARGER_OFFER;
                break;
            }
            if position == 0 && tool_chain { continue; }
            let finished = turns.last().is_some_and(|(_, turn)| !turn.failed && turn.call.is_none() && turn.window.is_some());
            still_consecutive &= same_model && finished;
            consecutive += usize::from(still_consecutive);
        }
        guidance
    }
}

#[derive(Default)]
pub(crate) struct FileContext {
    pub shortened: Vec<Receipt>,
    pub budget: u64,
    pub wanted: u64,
    pub used: u64,
    pub warning: Option<String>,
}

fn attachment_at(path: &str, name: &str, project: bool) -> bool {
    let path = crate::engine::file_key(path);
    if project {
        ["artifacts/", "_attachments/"].into_iter().any(|prefix|
            path.strip_prefix(prefix) == Some(name))
    } else {
        path == name
    }
}

pub(crate) fn release_attachment(thread: &mut ThreadInfo, request: usize, path: &str) -> bool {
    let Some(turn) = thread.turns.get_mut(&(request + 1)) else { return false; };
    let Some(file) = turn.pastes.iter().find(|f| attachment_at(path, &f.path, thread.project.is_some())) else { return false; };
    if turn.released_attachments.contains(&file.path) { return false; }
    turn.released_attachments.push(file.path.clone());
    true
}

/// Filled by inference after filtering. The engine never waits on a CPU scan to draw.
pub(crate) type Inspection = std::sync::Arc<std::sync::OnceLock<(Vec<PromptEntry>, u64)>>;

/// Text handed to the provider adapter. Keep images out of the inspector's memory.
pub(crate) struct PromptSnapshot {
    pub scanning: Option<Inspection>,
    pub task: u64,
    pub step: u32,
    pub model: String,
    pub window: Option<u64>,
    pub tokens: u64,
    pub entries: Vec<PromptEntry>,
    pub files: FileContext,
    pub enhancement: Option<String>,
    pub guidance: Option<SourceGuidance>,
}

pub(crate) struct PromptEntry {
    pub role: String,
    pub text: String,
    pub images: usize,
}

impl PromptSnapshot {
    pub fn inspected(messages: &[Message]) -> (Vec<PromptEntry>, u64) {
        (messages.iter().map(|m| PromptEntry {
            role: m.role.clone(), text: m.content.clone(), images: m.images.len(),
        }).collect(), generation::message_tokens(messages))
    }

    pub fn capture(task: u64, step: u32, model: &str, window: Option<u64>, messages: &[Message]) -> Self {
        let (entries, tokens) = Self::inspected(messages);
        Self {
            task, step, model: model.into(), window, tokens, scanning: None,
            files: FileContext::default(),
            enhancement: None,
            guidance: None,
            entries,
        }
    }
}

#[derive(Clone, Copy, PartialEq, Eq, Debug, Serialize, Deserialize)]
pub struct Policy {
    pub percent: u8,
    pub token_cap: Option<u32>,
    /// Compact generously while usage is low and harder as the model nears a usage limit.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub dynamic: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self {
            percent: 50,
            token_cap: None,
            dynamic: false,
        }
    }
}

impl Policy {
    pub fn validate(self) -> Result<()> {
        ensure!(
            (1..=100).contains(&self.percent),
            "Choose a compaction percentage from 1 to 100"
        );
        ensure!(
            self.token_cap.is_none_or(|n| n > 0),
            "Choose a positive token ceiling"
        );
        Ok(())
    }

    pub fn threshold(self, window: u64) -> u64 {
        window
            .saturating_mul(u64::from(self.percent))
            .div_ceil(100)
            .min(self.token_cap.map(u64::from).unwrap_or(u64::MAX))
            .max(1)
    }

    /// The policy in force given how much of the model's usage allowance is spent
    /// (0.0 to 1.0, `None` when no limit is configured).
    pub fn effective(self, pressure: Option<f64>) -> Self {
        if !self.dynamic {
            return self;
        }
        // 75% (generous) with plenty of allowance, down to 20% at the limit.
        let percent = match pressure {
            Some(p) => (75.0 - 55.0 * p.clamp(0.0, 1.0)).round() as u8,
            None => 50,
        };
        Self { percent, ..self }
    }

    pub fn label(self) -> String {
        if self.dynamic {
            return "Dynamic · tightens as usage limits near".into();
        }
        let preset = match self.percent {
            25 => "Aggressive",
            50 => "Normal",
            75 => "Generous",
            _ => "Custom",
        };
        let mut label = format!("{preset} · {}%", self.percent);
        if let Some(cap) = self.token_cap {
            label.push_str(&format!(" · {cap} token ceiling"));
        }
        label
    }
}

#[derive(Clone, Default, PartialEq, Serialize, Deserialize)]
pub struct Summary {
    pub covered: usize,
    pub text: String,
}

impl Summary {
    fn messages(&self) -> [Message; 2] {
        [
            Message::new("user", "Earlier conversation excerpts for reference:"),
            Message::new("assistant", &self.text),
        ]
    }
}

#[derive(Clone, Copy)]
pub(crate) struct HistoryEstimate {
    pub full: u64,
    pub with_summary: Option<u64>,
}

/// Estimate the conversation contribution before request-specific instructions or trimming.
pub(crate) fn estimate_history(thread: &ThreadInfo, history: &crate::state::History) -> HistoryEstimate {
    let cost = |start, end| {
        generation::token_sum(history.iter().take(end).skip(start))
            + thread.turns.range(start..end)
                .filter_map(|(_, turn)| turn.call.as_ref())
                .map(|call| (call.len() + 2).div_ceil(3) as u64).sum::<u64>()
    };
    let Some(summary) = thread.summary.as_ref()
        .filter(|s| s.covered > 0 && s.covered <= history.len())
    else {
        return HistoryEstimate { full: cost(0, history.len()), with_summary: None };
    };
    let recent = cost(summary.covered, history.len());
    HistoryEstimate {
        full: cost(0, summary.covered) + recent,
        with_summary: Some(generation::message_tokens(&summary.messages()) + recent),
    }
}

fn clipped(s: &str, bytes: usize) -> String {
    let s = s.trim();
    if s.len() <= bytes {
        return s.into();
    }
    let mut end = bytes.saturating_sub('…'.len_utf8());
    while !s.is_char_boundary(end) {
        end -= 1;
    }
    format!("{}…", s[..end].trim_end())
}

// Extract goals, decisions, results and artifact names locally, retaining their speaker
// and turn number. Build from the transcript so repeated summarization never compounds errors.
fn digest(thread: &ThreadInfo, history: &crate::state::History, end: usize, budget: usize) -> String {
    let mut candidates = Vec::new();
    for (index, m) in history.iter().take(end).enumerate() {
        if thread.tool_results.contains(&index) {
            continue;
        }
        let mut in_code = false;
        let mut first = true;
        for line in m.content.lines().map(str::trim).filter(|l| !l.is_empty()) {
            if line.starts_with("```") || line.starts_with("~~~") {
                in_code = !in_code;
                continue;
            }
            if in_code || line.starts_with("<!-- spindle-title:") {
                continue;
            }
            let lower = line.to_lowercase();
            let decision = [
                "must ",
                "use ",
                "prefer",
                "require",
                "decid",
                "constraint",
                "agreed",
                "remaining",
                "failed",
                "passed",
                "todo",
                "next step",
                "do not",
            ]
            .iter()
            .any(|s| lower.contains(s));
            if first || decision {
                let score = u8::from(decision) * 3
                    + u8::from(m.role == "user")
                    + u8::from(index == 0 && first) * 3;
                candidates.push((score, index, candidates.len(), clipped(line, 220)));
            }
            first = false;
        }
        if let Some(turn) = thread.turns.get(&index) {
            if !turn.files.is_empty() {
                candidates.push((
                    6,
                    index,
                    candidates.len(),
                    clipped(&format!("Saved {}", turn.files.join(", ")), 220),
                ));
            }
        }
    }
    candidates.sort_by_key(|(priority, index, order, _)| {
        (
            std::cmp::Reverse(*priority),
            std::cmp::Reverse(*index),
            *order,
        )
    });
    let mut used = 0;
    let mut selected = Vec::new();
    let mut seen = BTreeSet::new();
    for (_, index, order, line) in candidates {
        let role = if history[index].role == "user" {
            "User"
        } else {
            "Assistant"
        };
        if !seen.insert((role, line.clone())) {
            continue;
        }
        let entry = format!("{} · {role}: {line}", index / 2 + 1);
        let room = budget.saturating_sub(used);
        if room < 32 {
            break;
        }
        if entry.len() > room && !selected.is_empty() {
            continue;
        }
        let entry = clipped(&entry, room);
        used += entry.len() + 1;
        selected.push((index, order, entry));
    }
    selected.sort_by_key(|(index, order, _)| (*index, *order));
    selected
        .into_iter()
        .map(|(_, _, s)| s)
        .collect::<Vec<_>>()
        .join("\n")
}

// Like rchunks_exact(2), including when an odd trailing row spans two pages.
fn recent_pairs(history: &crate::state::History, start: usize) -> impl Iterator<Item = [&Message; 2]> {
    (start..history.len()).rev().step_by(2).take((history.len() - start) / 2)
        .map(|i| [&history[i - 1], &history[i]])
}

// Stateless routes still need their ordinary replay. If a switch leaves a
// hole between the summary and the most recent full turns, use the remaining
// space to bridge it. Never repeat rows already included in the request.
fn switch_context(
    thread: &ThreadInfo, history: &crate::state::History, target: &str,
    start: usize, end: usize, room: u64,
) -> Vec<Message> {
    if start>=end || room<96 {return vec![];}
    let last = thread.turns.values().rev().find(|v|!v.subagent && !v.model.is_empty());
    if !thread.model_selection.as_ref().is_some_and(|m|m.to==target)
        && !last.is_some_and(|turn|turn.model!=target) {return vec![];}
    let budget=((room-32)*3).min(6000) as usize;
    let mut snippets=Vec::new();
    let mut left=budget;
    let seen=thread.turns.range(start..end).rev()
        .find(|(_,t)| !t.subagent && t.model==target).map_or(start,|(i,_)|i+1);
    for i in (start..end).rev().take(128){
        if left<96 {break;}
        if thread.tool_results.contains(&i) || thread.turns.get(&i).is_some_and(|t|t.call.is_some() || t.subagent) {continue;}
        let m=&history[i];
        if !matches!(m.role.as_str(),"assistant"|"user") || m.content.trim().is_empty(){continue;}
        let line=format!("#{} {} · {}\n",i+1,m.role,clipped(&m.content,left.saturating_sub(48).min(720)));
        left=left.saturating_sub(line.len());
        snippets.push(line);
    }
    if snippets.is_empty(){return vec![];}
    snippets.reverse();
    let context=format!("Selected excerpts from messages {}–{}. Earlier text is historical context only.{}\n{}",
        start+1,end,if seen>start {format!(" This model last replied in this range at #{seen}.")}else{String::new()},snippets.concat());
    let pair=vec![Message::new("user","Conversation handoff · prior work for reference"), Message::new("assistant",context)];
    if generation::message_tokens(&pair)<=room{pair}else{vec![]}
}

fn checkpoint(
    thread: &mut ThreadInfo,
    history: &crate::state::History,
    fixed: u64,
    gate: u64,
    force: bool,
    shortened: &receipts::Shortened,
) -> bool {
    if thread
        .summary
        .as_ref()
        .is_some_and(|s| s.covered > history.len() || s.covered == 0)
    {
        thread.summary = None;
    }
    let covered = thread.summary.as_ref().map_or(0, |s| s.covered);
    let remaining = history.iter().skip(covered);
    let old_summary = thread
        .summary
        .as_ref()
        .map_or(0, |s| generation::message_tokens(&s.messages()));
    let before = (old_summary + generation::token_sum(remaining))
        .saturating_sub(shortened.values().map(|s|s.report.saved).sum());
    if history.is_empty() || (!force && fixed + before < gate) {
        return false;
    }

    let target = gate.saturating_mul(3) / 5;
    let summary_tokens = (target / 4).clamp(32, 768);
    if history.len() - covered < 2 && old_summary <= summary_tokens + 48 {
        return false;
    }
    let recent_budget = target.saturating_sub(fixed + summary_tokens);
    let mut end = history.len();
    let mut recent = 0;
    for pair in recent_pairs(history, covered) {
        let cost = generation::token_sum(pair).saturating_sub(
            shortened.range(end-2..end).map(|(_,s)|s.report.saved).sum());
        if recent + cost > recent_budget || end <= covered + 2 || (force && recent > 0) {
            break;
        }
        recent += cost;
        end -= 2;
    }
    let replaced = before.saturating_sub(recent);
    let budget = (summary_tokens.min(replaced / 2) * 3) as usize;
    if budget < 32 {
        return false;
    }
    let mut text = digest(thread, history, end, budget);
    if text.is_empty() {
        text = format!(
            "Earlier code and text are available in exchanges 1–{} of the transcript.",
            end / 2
        );
    }
    let summary = Summary { covered: end, text };
    if generation::message_tokens(&summary.messages()) >= replaced {
        return false;
    }
    thread.summary = Some(summary);
    true
}

impl State {
    fn context_parts(&mut self, id: u64) -> Result<(&mut ThreadInfo, &crate::state::History)> {
        if id == self.chat_id {
            Ok((&mut self.thread, &self.history))
        } else {
            let chat = self.chats.get_mut(&id).context("Thread no longer exists")?;
            Ok((&mut chat.thread, &chat.history))
        }
    }

    pub fn compact_now(&mut self, id: u64, window: u64) -> Result<String> {
        let defaults = self.default_compaction(id);
        let pressure = self.automation.pressure(self.thread_model(id));
        let (thread, history) = self.context_parts(id)?;
        let gate = thread
            .compaction
            .unwrap_or(defaults)
            .effective(pressure)
            .threshold(window);
        let changed = checkpoint(thread, history, 0, gate, true,&Default::default());
        if changed {
            let covered = thread.summary.as_ref().map_or(0, |s| s.covered / 2);
            thread.compactions.insert(history.len(), covered);
        }
        Ok(if changed {
            format!(
                "Compacted {} earlier exchanges for future prompts",
                thread.summary.as_ref().unwrap().covered / 2
            )
        } else {
            "No additional history to compact usefully yet".into()
        })
    }

    #[cfg(test)]
    pub fn add_chat_history(
        &mut self,
        id: u64,
        window: u64,
        messages: &mut Vec<Message>,
        tool_chain: bool,
        attachments: &[Attachment],
        current_read: Option<&str>,
    ) -> Result<FileContext> {
        self.history_for_route(id, window, messages, tool_chain, attachments, current_read, None)
    }

    pub(crate) fn history_for_route(
        &mut self,
        id: u64,
        window: u64,
        messages: &mut Vec<Message>,
        tool_chain: bool,
        attachments: &[Attachment],
        current_read: Option<&str>,
        mut replay: Option<&mut crate::engine::media::Replay<'_>>,
    ) -> Result<FileContext> {
        self.storage_error.check()?;
        let defaults = self.default_compaction(id);
        let pressure = self.automation.pressure(self.thread_model(id));
        let (thread, history) = self.context_parts(id)?;
        let gate = thread
            .compaction
            .unwrap_or(defaults)
            .effective(pressure)
            .threshold(window);
        // Reserve reply space and charge the latest read to the shared file budget.
        let input_limit = window.saturating_sub((window / 10).min(1024));
        let mut working = files::WorkingFiles::default();
        let mut seen = std::collections::HashSet::new();
        let active_request = if tool_chain {
            history.iter().enumerate().rev()
                .find(|(i, m)| m.role == "user" && !thread.tool_results.contains(i))
        } else {
            None
        };
        let test_start = active_request.map(|(i, m)| (i, m.content.as_str()))
            .or_else(|| messages.get(1).map(|m| (history.len(), m.content.as_str())))
            .filter(|(_, text)| crate::engine::testing_running_app(text)).map(|(i, _)| i);
        let saved = active_request.and_then(|(i, _)| thread.turns.get(&(i + 1)));
        let attached = saved.map_or(&[][..], |turn| turn.pastes.as_slice());
        let file_group = |path: &str| attached.iter()
            .find(|f| attachment_at(path, &f.path, thread.project.is_some()))
            .map(|f| f.path.as_str());
        let current_page = current_read.and_then(|text| {
            let span = thread.turns.get(&history.len().checked_sub(1)?)?.read_span.as_ref()?;
            Some((text, messages.get(1)?.content.find(text)?, span))
        }).map(|(text, start, span)| {
            seen.insert((&span.path, &span.hash, span.start, span.end));
            messages[1].content.replace_range(start..start + text.len(), &files::read_reference(text, false));
            (file_group(&span.path).unwrap_or(&span.path), text)
        });
        let fixed = generation::message_tokens(messages) + 64;
        let mut room = input_limit.saturating_sub(fixed);
        let active_images = active_request.map_or(0, |(_, m)| m.images.len() as u64 * generation::IMAGE_TOKENS);
        anyhow::ensure!(active_images == 0 || room >= active_images + 48,
            "The current images no longer fit this model's working context. Choose a larger context or attach fewer images.");
        // A tool result is a continuation of the last real request. Reserve its
        // goal before the summary and the working history compete for space.
        let anchor = if room >= 48 {
            active_request
                .map(|(index, m)| {
                    let max_bytes =
                        usize::try_from((room - 12 - active_images).saturating_mul(3)).unwrap_or(usize::MAX);
                    let original = generation::message_tokens(std::slice::from_ref(m));
                    let mut m = match &mut replay {
                        Some(route) => route.copy(m, thread.turns.get(&(index + 1))),
                        None => m.clone(),
                    };
                    if m.content.len() > max_bytes {
                        m.content = clipped(&m.content, max_bytes);
                    }
                    room -= generation::message_tokens(std::slice::from_ref(&m));
                    (index, m, original)
                })
        } else {
            None
        };
        if let Some((request, _, _)) = &anchor {
            let turns = thread.turns.range(*request + 1..history.len());
            // Recent exact ranges marked keep take priority within their file's share.
            for keep in [true, false] {
                if !keep && let Some(saved) = saved {
                    for file in attached {
                        if !saved.released_attachments.contains(&file.path) {
                            working.add_attachment(file);
                        }
                    }
                }
                for (&i, turn) in turns.clone().rev() {
                    let Some(span) = turn.read_span.as_ref() else { continue; };
                    use crate::tools::PageContext::{Keep, Release};
                    if span.context == Some(Release) || (span.context == Some(Keep)) != keep {
                        continue;
                    }
                    let result = i + 1;
                    let Some(message) = history.get(result).filter(|_| thread.tool_results.contains(&result)) else { continue; };
                    if file_page_body(&message.content).is_some() && seen.insert((&span.path, &span.hash, span.start, span.end)) {
                        working.add_read(file_group(&span.path).unwrap_or(&span.path), &message.content);
                    }
                }
            }
        }
        for file in attachments {
            working.add_attachment(file);
        }
        let (mut allocation, file_messages) = working.select(file_token_budget(window).min(room), current_page);
        room -= allocation.used;
        let fixed = fixed + allocation.used;
        let before_active = if tool_chain {active_request.map_or(0,|(i,_)|i)} else {history.len()};
        let mut shortened=receipts::project(thread, history,before_active,gate.min(input_limit));
        if !tool_chain && checkpoint(thread, history, fixed, gate.min(input_limit), false,&shortened) {
            let covered = thread.summary.as_ref().unwrap().covered / 2;
            thread.compactions.insert(history.len(), covered);
        }
        let goal_cost = anchor.as_ref().map_or(0, |(_, message, _)| generation::message_tokens(std::slice::from_ref(message)));
        if allocation.wanted > 0 && gate <= window / 3 && fixed + goal_cost >= gate * 3 / 5 {
            allocation.warning = Some(format!(
                "Compaction starts at about {gate} tokens for this chat. File context leaves less room for earlier messages and tool results. Use Conversation settings → Context compaction to keep more history for this task."
            ));
        }
        let mut recalled = Vec::new();
        let mut start = 0;
        if let Some(summary) = &thread.summary
            && summary.covered <= history.len()
        {
            let excerpt = summary.messages();
            let cost = generation::message_tokens(&excerpt);
            if cost <= room {
                start = summary.covered;
                room -= cost;
                recalled.extend(excerpt);
            }
        }
        // Keep the latest verbatim copy of each file page that fits in this prompt.
        // Compare the actual result (including revision, range and any appended corrections).
        // A repeated read in an old export can benefit without new receipt metadata.
        let read_body = |index: usize| index.checked_sub(1)
            .and_then(|prior| thread.turns.get(&prior))
            .is_some_and(|t| t.read_span.is_some() || t.call.as_deref()
                .is_some_and(|call| call.starts_with(r#"{"name":"read""#)));
        let mut pages = std::collections::HashSet::new();
        if tool_chain && read_body(history.len())
            && let Some(body) = messages.get(1).and_then(|m| file_page_body(&m.content)) {
            pages.insert(body);
        }
        let mut duplicate_pages = BTreeSet::new();
        let mut file_references = std::collections::BTreeMap::new();
        // Earlier calls cannot verify a fresh live test. Preserve earlier user
        // instructions and final answers, and replay this test's actions normally.
        let prior_test_step = |i: usize| test_start.is_some_and(|start| i < start)
            && (thread.tool_results.contains(&i) || thread.turns.get(&i).is_some_and(|t| t.call.is_some()))
            && !history[i].content.contains("\nCorrection: ");
        let mut first_recent = history.len();
        for pair in recent_pairs(history, start) {
            let at = first_recent - pair.len();
            let mut cost = generation::token_sum(pair);
            if let Some((index, _, original)) = &anchor
                && (at..first_recent).contains(index)
            {
                cost -= original;
            }
            for index in at..first_recent {
                if prior_test_step(index) {
                    cost -= generation::message_tokens(std::slice::from_ref(&history[index]));
                    continue;
                }
                if let Some(reduction)=shortened.get(&index) {
                    cost=cost.saturating_sub(reduction.report.saved);
                } else if let Some(short) = prior_read_reference(thread, index, &history[index]) {
                    cost = cost - history[index].content.len().div_ceil(3) as u64
                        + short.len().div_ceil(3) as u64;
                    file_references.insert(index, short);
                } else if thread.tool_results.contains(&index) && read_body(index)
                    && let Some(body) = file_page_body(&history[index].content)
                    && !pages.insert(body) {
                    let original = history[index].content.len().div_ceil(3);
                    cost = cost - original as u64 + REPEATED_PAGE.len().div_ceil(3) as u64;
                    duplicate_pages.insert(index);
                }
                if let Some(call) = thread.turns.get(&index).and_then(|turn| turn.call.as_ref()) {
                    cost += (call.len() + 2).div_ceil(3) as u64;
                }
            }
            if cost > room {
                break;
            }
            room -= cost;
            first_recent -= 2;
        }
        if !tool_chain && let Some(route)=replay.as_ref(){
            recalled.extend(switch_context(thread,history,route.model,start,first_recent,room));
        }
        if let Some((index, request, _)) = &anchor
            && *index < first_recent
        {
            recalled.push(request.clone());
        }
        // A reply that called a tool is sent back with its call: without it the model sees
        // itself announcing steps and stopping, and small models copy that.
        for (i, m) in history.iter().enumerate().skip(first_recent) {
            if prior_test_step(i) { continue; }
            if let Some(reduction)=shortened.remove(&i) {
                recalled.push(Message::new("user",reduction.text));
                allocation.shortened.push(reduction.report);
                continue;
            }
            if let Some(short) = file_references.remove(&i) {
                recalled.push(Message::new("user", short));
                continue;
            }
            if duplicate_pages.contains(&i) {
                recalled.push(Message::new("user", REPEATED_PAGE));
                continue;
            }
            if let Some((index, request, _)) = &anchor
                && i == *index
            {
                recalled.push(request.clone());
                continue;
            }
            match thread.turns.get(&i).and_then(|t| t.call.as_deref()) {
                Some(call) if m.role == "assistant" => {
                    let mut m = match &mut replay {
                        Some(route) => route.copy(m, thread.turns.get(&i)),
                        None => m.clone(),
                    };
                    m.content = format!("{}\n\n{call}", m.content.trim_end());
                    recalled.push(m);
                }
                _ => recalled.push(match &mut replay {
                    Some(route) => route.copy(m, thread.turns.get(&(i + 1))),
                    None => m.clone(),
                }),
            }
        }
        recalled.extend(file_messages);
        self.storage_error.check()?;
        messages.splice(1..1, recalled);
        Ok(allocation)
    }
}

const REPEATED_PAGE: &str = "Same file page as a later read in this context.";

fn prior_read_reference(thread: &ThreadInfo, index: usize, message: &Message) -> Option<String> {
    if !thread.tool_results.contains(&index) { return None; }
    let span = thread.turns.get(&index.checked_sub(1)?)?.read_span.as_ref()?;
    file_page_body(&message.content)?;
    Some(files::read_reference(&message.content, span.context == Some(crate::tools::PageContext::Release)))
}

pub(crate) fn file_page_body(text: &str) -> Option<&str> {
    let (header, body) = text.strip_prefix("Tool result ")?.split_once('\n')?;
    (header.contains(" · Read ") && body.len() > REPEATED_PAGE.len()).then_some(body)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn switch_bridges_only_the_gap_and_ignores_tool_output() {
        let mut s=State::default();
        for text in ["already summarized","confirmed goal","private tool output","recent answer"] {
            s.history.push(Message::new("user",text));
        }
        s.thread.started=true;
        s.thread.select_model("a","b");
        s.thread.tool_results.insert(2);
        let pair=switch_context(&s.thread,&s.history,"b",1,3,150);
        assert!(generation::message_tokens(&pair)<=150);
        assert!(pair[1].content.contains("confirmed goal"));
        for excluded in ["summarized","private tool","recent answer"]{assert!(!pair[1].content.contains(excluded));}
        assert!(switch_context(&s.thread,&s.history,"b",1,3,28).is_empty());
        assert!(switch_context(&s.thread,&s.history,"a",1,3,150).is_empty());
    }
    #[test]
    fn history_estimate_counts_summary_and_suffix_only() {
        let mut thread = ThreadInfo::default();
        let history = [
            Message::new("user", "First question".repeat(50)),
            Message::new("assistant", "First answer".repeat(50)),
            Message::new("user", "Second question"),
            Message::new("assistant", "Second answer"),
        ];
        thread.summary = Some(Summary { covered: 2, text: "Older exchange".into() });
        thread.turns.entry(3).or_default().call = Some("1234".into());
        let rows = history.iter().cloned().collect();
        let estimate = estimate_history(&thread, &rows);
        assert_eq!(estimate.full, generation::message_tokens(&history) + 2);
        assert_eq!(estimate.with_summary, Some(
            generation::message_tokens(&thread.summary.as_ref().unwrap().messages())
                + generation::message_tokens(&history[2..]) + 2
        ));
        thread.summary.as_mut().unwrap().covered = 8;
        assert_eq!(estimate_history(&thread, &rows).with_summary, None);
    }

    fn prompt() -> Vec<Message> {
        vec![
            Message::new("system", "Answer the user"),
            Message::new("user", "What did we decide?"),
        ]
    }

    #[test]
    fn crossing_the_exact_threshold_summarizes_once_and_preserves_the_transcript() {
        let mut state = State::default();
        for n in 0..8 {
            let goal = if n == 0 {
                "We must use ORCHARD for the project name."
            } else {
                "Add a progress note."
            };
            state.history.push(Message::new("user", goal));
            state.history.push(Message::new(
                "assistant",
                format!("Round {n}\n{}", "Routine telemetry. ".repeat(55)),
            ));
        }
        let size =
            generation::token_sum(state.history.iter()) + generation::message_tokens(&prompt()) + 64;
        let original = serde_json::to_vec(&state.history).unwrap();
        let mut before = prompt();
        state
            .add_chat_history(0, size * 2 + 2, &mut before, false, &[], None)
            .unwrap();
        assert!(state.thread.summary.is_none());
        assert_eq!(before.len(), 18);
        let mut after = prompt();
        state
            .add_chat_history(0, size * 2, &mut after, false, &[], None)
            .unwrap();
        let summary = state.thread.summary.as_ref().unwrap();
        assert!(summary.text.contains("ORCHARD"));
        assert!(summary.covered < state.history.len());
        assert!(generation::message_tokens(&after) < generation::message_tokens(&before));
        assert_eq!(
            after[after.len() - 2].content,
            state.history.last().unwrap().content
        );
        assert_eq!(serde_json::to_vec(&state.history).unwrap(), original);
        let mut again = prompt();
        state
            .add_chat_history(0, size * 2, &mut again, false, &[], None)
            .unwrap();
        assert_eq!(
            serde_json::to_vec(&again).unwrap(),
            serde_json::to_vec(&after).unwrap()
        );
    }

    #[test]
    fn recommended_sizes_scale_with_the_effective_window_without_a_fixed_kib_ceiling() {
        for (reported, chosen, window, kib) in [
            (32_768, Some(2048), 2048, "768 bytes"),
            (32_768, Some(16_384), 16_384, "6 KiB"),
            (32_768, None, 32_768, "12 KiB"),
            (32_768, Some(65_536), 32_768, "12 KiB"),
            (1_048_576, Some(500_000), 500_000, "183 KiB"),
            (1_048_576, None, 1_048_576, "384 KiB"),
        ] {
            let effective = generation::effective_window(Some(reported), chosen).unwrap();
            assert_eq!((effective, source_size_label(effective).as_str()), (window, kib));
        }
    }

    #[test]
    fn guidance_waits_for_a_sustained_model_change_and_honors_scope_overrides() {
        fn exchange(state: &mut State, model: &str, window: u64, tool: bool) {
            let row = state.history.len();
            if tool { state.thread.tool_results.insert(row); }
            state.history.extend([Message::new("user", "Test"), Message::new("assistant", "Finished")]);
            state.thread.turns.insert(row + 1, crate::state::Turn {
                model: model.into(), window: Some(window), ..Default::default()
            });
        }
        let mut state = State::default();
        let small = 16_384;
        let large = 500_000;
        exchange(&mut state, "small", small, false);
        for i in 0..REQUESTS_BEFORE_LARGER_OFFER {
            let proposed = state.source_guidance(0, "large", large, false);
            assert_eq!(proposed.window, small);
            assert!(!proposed.offer_larger);
            exchange(&mut state, "large", large, false);
            for _ in 0..REQUESTS_BEFORE_LARGER_OFFER {
                exchange(&mut state, "large", large, true);
            }
            assert!(!state.source_guidance(0, "large", large, true).offer_larger, "tools in request {i} aren't new requests");
        }
        assert!(state.source_guidance(0, "large", large, false).offer_larger);
        exchange(&mut state, "small", small, false);
        assert!(!state.source_guidance(0, "large", large, false).offer_larger);
        let project = std::path::PathBuf::from("project");
        state.thread.project = Some(project.clone());
        state.project_source_sizes.insert(project, SourceSizePolicy::ActiveModel);
        assert_eq!(state.source_guidance(0, "large", large, false).window, large);
        state.thread.source_size_policy = Some(SourceSizePolicy::KeepWithin(small));
        assert_eq!(state.source_guidance(0, "large", large, false).window, small);
        assert_eq!(state.source_guidance(0, "large", small / 2, false).window, small / 2);
        state.thread.project = None;
        state.thread.source_size_policy = None;
        assert_eq!(state.source_guidance(0, "small", 8192, false).window, 8192);
    }

    #[test]
    fn working_files_share_a_quarter_and_survive_followups_under_aggressive_compaction() -> Result<()> {
        let mut state = State::default();
        state.preferences.compaction.percent = 25;
        let html = Attachment { path: "index.html".into(), text: "<header>HTML fixture</header>".into() };
        let js = Attachment {
            path: "game.js".into(),
            text: format!("START\n{}\nEND", "const lantern = '猫';\n".repeat(5_000)),
        };
        let files = [html.clone(), js.clone()];
        let mut first = prompt();
        let allocation = state.add_chat_history(0, 32_768, &mut first, false, &files, None)?;
        assert_eq!(allocation.budget, 8_192);
        assert!(allocation.used > 8_000 && allocation.used <= allocation.budget);
        assert!(allocation.warning.is_some());
        let js_context = first.iter().find(|m| m.content.starts_with("User-attached file game.js")).unwrap();
        assert!(js_context.content.len() > 23_000, "the larger file inherits the small file's share");
        assert!(js_context.content.contains("START") && js_context.content.ends_with("END"));
        assert!(js_context.content.contains("middle omitted"));
        assert!(first.iter().any(|m| m.content.ends_with(&html.text)));
        assert_eq!(source_size_target(32_768), 12 * 1024);

        state.history.extend([Message::new("user", "Work on both files."), Message::new("assistant", "Running a test.")]);
        state.thread.turns.entry(1).or_default().pastes = files.to_vec();
        let mut continuation = prompt();
        let later = state.add_chat_history(0, 32_768, &mut continuation, true, &[], None)?;
        assert_eq!(later.used, allocation.used);
        assert!(continuation.iter().any(|m| m.content.ends_with(&html.text)));
        assert!(continuation.iter().any(|m| m.content.ends_with("END")));
        assert!(release_attachment(&mut state.thread, 0, "game.js"));
        let mut after_release = prompt();
        let released = state.add_chat_history(0, 32_768, &mut after_release, true, &[], None)?;
        assert!(released.used < 100 && released.warning.is_none());
        assert!(after_release.iter().all(|m| !m.content.starts_with("User-attached file game.js")));
        assert_eq!(state.thread.turns[&1].pastes[1].text, js.text);
        Ok(())
    }

    #[test]
    fn active_read_and_attachment_use_the_same_budget_and_keep_current_steering() -> Result<()> {
        let mut state = State::default();
        state.history.extend([Message::new("user", "Inspect both files."), Message::new("assistant", "Reading JS.")]);
        let turn = state.thread.turns.entry(1).or_default();
        turn.pastes = vec![Attachment { path: "index.html".into(), text: "<title>Small file</title>".into() }];
        turn.read_span = Some(serde_json::from_value(serde_json::json!({
            "path":"game.js","hash":"123456789abc","start":[1,0],"end":[2,0]
        }))?);
        let body = format!("Tool result r · Read game.js\ngame.js · lines 1-1 of 1 · hash 123456789abc\n{}", "LONG_LINE".repeat(3000));
        let mut messages = vec![Message::new("system", "Rules"), Message::new("user", format!("{body}\nUser correction: check the timer"))];
        let files = state.add_chat_history(0, 32_768, &mut messages, true, &[], Some(&body))?;
        assert!(files.used <= 8192);
        assert!(messages.iter().any(|m| m.content.ends_with("<title>Small file</title>")));
        assert_eq!(messages.iter().filter(|m| m.content.contains("LONG_LINE")).count(), 1);
        assert!(messages.last().unwrap().content.ends_with("User correction: check the timer"));
        Ok(())
    }

    #[test]
    fn current_read_that_fits_stays_whole_under_attachment_pressure() -> Result<()> {
        let mut state = State::default();
        state.history.extend([Message::new("user", "Test this change."), Message::new("assistant", "Reading the source.")]);
        let turn = state.thread.turns.entry(1).or_default();
        turn.pastes = ["one.rs", "two.rs"].map(|path| Attachment { path: path.into(), text: "older code ".repeat(2000) }).to_vec();
        turn.read_span = Some(serde_json::from_value(serde_json::json!({
            "path":"current.rs","hash":"abcdef123456","start":[1,0],"end":[31,0]
        }))?);
        let excerpt = format!("current.rs · lines 1-30 of 30 · hash abcdef123456\n{}\nIMPORTANT MIDDLE\n{}", "before ".repeat(145), "after ".repeat(155));
        let body = format!("Tool result r · Read current.rs\n{excerpt}");
        let mut messages = vec![Message::new("system", "Rules"), Message::new("user", &body)];
        let files = state.add_chat_history(0, 4096, &mut messages, true, &[], Some(&body))?;
        assert!(files.used <= files.budget && files.wanted > files.budget);
        assert_eq!(messages.iter().filter(|m| m.content.contains(&excerpt)).count(), 1);
        Ok(())
    }

    #[test]
    fn live_test_keeps_the_users_constraints_and_its_own_actions() -> Result<()> {
        let mut state = State::default();
        state.history.extend([
            Message::new("user", "Only use disposable files"), Message::new("assistant", "Checking git"),
            Message::new("user", "Old git diagnostic"), Message::new("assistant", "The editor was built."),
            Message::new("user", "Test the running editor"), Message::new("assistant", "Inspecting its window"),
        ]);
        state.thread.tool_results.insert(2);
        state.thread.turns.entry(1).or_default().call = Some("old_git_command".into());
        state.thread.turns.entry(5).or_default().call = Some("new_inspection".into());
        let mut messages = vec![Message::new("system","Rules"), Message::new("user","Editor controls")];
        state.add_chat_history(0, 32_768, &mut messages, true, &[], None)?;
        for expected in ["Only use disposable files", "The editor was built.", "Test the running editor", "new_inspection", "Editor controls"] {
            assert!(messages.iter().any(|m| m.content.contains(expected)));
        }
        assert!(!messages.iter().any(|m| m.content.contains("old_git_command") || m.content.contains("Old git diagnostic")));
        assert_eq!(state.history[2].content, "Old git diagnostic");
        Ok(())
    }

    #[test]
    fn a_kept_excerpt_survives_history_pressure_and_release_preserves_the_transcript() -> Result<()> {
        use crate::tools::PageContext;
        let mut state = State::default();
        let excerpt = "game.js · lines 1-1 of 1 · hash 123456789abc\n    1  function uniqueFunction() {}";
        state.history.extend([
            Message::new("user", "Check the game"),
            Message::new("assistant", "Reading the function"),
            Message::new("user", format!("Tool result c · Read game.js\n{excerpt}\nCorrection: use metric units")),
            Message::new("assistant", "Running tests"),
            Message::new("user", "test output ".repeat(1400)),
            Message::new("assistant", "Looking at results"),
        ]);
        let span = serde_json::from_value(serde_json::json!({
            "path":"game.js","hash":"123456789abc","start":[1,0],"end":[2,0],"context":"keep"
        }))?;
        state.thread.turns.entry(1).or_default().read_span = Some(span);
        state.thread.tool_results.extend([2, 4]);
        let mut messages = prompt();
        state.add_chat_history(0, 2048, &mut messages, true, &[], None)?;
        assert_eq!(messages.iter().filter(|m| m.content.contains(excerpt)).count(), 1);
        assert!(generation::message_tokens(&messages) < 2048);
        state.thread.turns.get_mut(&1).unwrap().read_span.as_mut().unwrap().context = Some(PageContext::Release);
        let mut messages = prompt();
        state.add_chat_history(0, 32_768, &mut messages, true, &[], None)?;
        assert!(messages.iter().all(|m| !m.content.contains(excerpt)));
        assert!(messages.iter().any(|m| m.content.contains("Correction: use metric units")));
        assert!(state.history[2].content.contains(excerpt));
        Ok(())
    }

    #[test]
    fn only_the_latest_identical_file_page_is_sent_and_the_full_log_is_kept() -> Result<()> {
        let mut state = State::default();
        state.history.push(Message::new("user", "Check the functions"));
        let request = crate::state::Turn {
            call: Some(r#"{"name":"read","args":{"path":"game.js"}}"#.into()), ..Default::default()
        };
        let body = format!("game.js · lines 1-30 of 30 · hash abcdef012345\n{}", "test data ".repeat(120));
        for i in 0..3 {
            state.thread.turns.insert(state.history.len(), request.clone());
            state.history.push(Message::new("assistant", "Reading."));
            state.thread.tool_results.insert(state.history.len());
            state.history.push(Message::new("user", format!("Tool result {i} · Read game.js\n{body}")));
        }
        state.history.push(Message::new("assistant", "Done"));
        let mut msgs = prompt();
        state.add_chat_history(0, 32_000, &mut msgs, false, &[], None)?;
        assert_eq!(msgs.iter().filter(|m| m.content.contains(&body)).count(), 1);
        assert_eq!(msgs.iter().filter(|m| m.content == REPEATED_PAGE).count(), 2);
        assert_eq!(state.history.iter().filter(|m| m.content.contains(&body)).count(), 3);
        Ok(())
    }

    #[test]
    fn reading_through_many_pages_keeps_the_original_request_until_the_tool_run_finishes() {
        let mut state = State::default();
        state.preferences.compaction.percent = 25;
        let request = "Find the one line containing LANTERN in the file and report its value";
        state.history.push(Message::new("user", request));
        state
            .history
            .push(Message::new("assistant", "I'll read the first page."));
        for n in 1..=14 {
            let row = state.history.len();
            state.thread.tool_results.insert(row);
            state.history.push(Message::new(
                "user",
                format!(
                    "Tool result from page {n}\n{}",
                    "unrelated file text ".repeat(148)
                ),
            ));
            state.history.push(Message::new(
                "assistant",
                "I'll follow the next read cursor.",
            ));
            let page = format!("Next page: {}\n{}", n + 1, "more evidence ".repeat(180));
            let mut msgs = vec![
                Message::new(
                    "system",
                    "Follow the user's request and use read with the supplied cursor.",
                ),
                Message::new("user", page.clone()),
            ];
            state.add_chat_history(0, 4096, &mut msgs, true, &[], None).unwrap();
            assert_eq!(msgs.iter().filter(|m| m.content == request).count(), 1);
            assert_eq!(msgs.last().unwrap().content, page);
            assert!(generation::message_tokens(&msgs) < 4096);
            assert!(state.thread.summary.is_none() && state.thread.compactions.is_empty());
        }
        // A queued read from an older build may already have been compacted.
        state.compact_now(0, 4096).unwrap();
        let before = state.thread.compactions.clone();
        let mut resumed = prompt();
        state.add_chat_history(0, 4096, &mut resumed, true, &[], None).unwrap();
        assert!(resumed.iter().any(|m| m.content == request));
        assert_eq!(state.thread.compactions, before);
        // At the next user message the normal trigger is enabled again.
        state.thread.summary = None;
        state
            .add_chat_history(0, 4096, &mut prompt(), false, &[], None)
            .unwrap();
        assert!(state.thread.summary.is_some());
    }

    #[test]
    fn presets_custom_ceiling_and_thread_overrides_round_trip() {
        for (percent, trigger) in [(25, 1024), (50, 2048), (75, 3072), (37, 1516)] {
            let p = Policy {
                percent,
                token_cap: None,
                dynamic: false,
            };
            assert_eq!(p.threshold(4096), trigger);
        }
        let mut s = State::default();
        s.thread.compaction = Some(Policy {
            percent: 25,
            token_cap: Some(512),
            dynamic: false,
        });
        let restored: State = serde_json::from_slice(&serde_json::to_vec(&s).unwrap()).unwrap();
        assert_eq!(restored.thread.compaction.unwrap().threshold(65536), 512);
        assert_eq!(restored.preferences.compaction.percent, 50);
        // Dynamic: generous with no spend, tight near the limit, normal with no budget set.
        let dynamic = Policy {
            dynamic: true,
            ..Policy::default()
        };
        assert_eq!(dynamic.effective(Some(0.0)).percent, 75);
        assert_eq!(dynamic.effective(Some(1.0)).percent, 20);
        assert_eq!(dynamic.effective(None).percent, 50);
        let mut s = State {
            model: "@ollama-cloud/big".into(),
            ..State::default()
        };
        s.preferences.compaction = dynamic;
        s.automation.rules.push(crate::automation::Rule {
            scope: "ollama-cloud".into(),
            period: 3600,
            cap: 100,
            percent: 90,
            used: 80,
            reset: 0,
            pause: false,
        });
        let id = s.chat_id;
        assert_eq!(
            s.default_compaction(id)
                .effective(s.automation.pressure(s.thread_model(id)))
                .percent,
            31
        );
    }
}
