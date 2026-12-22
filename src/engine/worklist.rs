//! A worklist is owned by one local chat. Its cursor is the count of accepted
//! results, never a number supplied by the model. Only one task is queued.
use super::*;
use serde::{Deserialize, Serialize};
use std::sync::Arc;

mod prompts;

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct Plan {
    #[serde(default)]
    pub shared: String,
    #[serde(default)]
    pub items: Vec<String>,
    pub steps: Vec<Step>,
}

#[derive(Serialize, Deserialize, Clone, Debug, Default, PartialEq)]
pub(crate) struct Step {
    pub task: String,
    pub check: String,
}

#[derive(Serialize, Deserialize, Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum Phase {
    Plan,
    Ready,
    Work,
    Review,
    Done,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Receipt {
    pub row: usize,
    pub handoff: String,
    digest: String,
    pub review: Option<usize>,
}

#[derive(Serialize, Deserialize, Clone)]
pub(crate) struct Worklist {
    pub brief: String,
    pub plan: Plan,
    pub phase: Phase,
    pub project: Option<PathBuf>,
    pub files: bool,
    pub expected: Option<usize>,
    pub excluded: usize,
    #[serde(default)]
    pub omitted: Vec<String>,
    pub model: String,
    pub review: bool,
    pub pause_after: bool,
    pub active: Option<u64>,
    pub reason: String,
    pub receipts: Vec<Receipt>,
    // Rows in the normal, paginated chat store hold the actual deliverables.
    from: usize,
    candidate: Option<Receipt>,
    feedback: String,
    revisions: u8,
}

impl Plan {
    fn validate(&self, expected: Option<usize>) -> Result<()> {
        if let Some(n) = expected {
            ensure!(
                self.items.len() == n,
                "Expected {n} items, got {}. Complete the list before starting.",
                self.items.len()
            );
        }
        use std::collections::BTreeSet;
        ensure!(
            self.shared.len() <= 4000,
            "Shorten the shared requirements to 4000 bytes."
        );
        ensure!(
            !self.items.is_empty() && self.items.len() <= 20_000,
            "Specify 1 to 20,000 items."
        );
        ensure!(
            !self.steps.is_empty() && self.steps.len() <= 64,
            "Specify 1 to 64 focused steps per item."
        );
        let mut items = BTreeSet::new();
        let mut steps = BTreeSet::new();
        for item in &self.items {
            ensure!(
                !item.trim().is_empty()
                    && item.len() <= 1000
                    && !item.chars().any(char::is_control),
                "Each item needs a short, single-line name."
            );
            ensure!(items.insert(item.trim()), "Duplicate item: {item}");
        }
        for step in &self.steps {
            ensure!(
                [&step.task, &step.check]
                    .iter()
                    .all(|s| !s.trim().is_empty() && s.len() <= 1500),
                "Give each step one task and one acceptance check."
            );
            ensure!(
                steps.insert(step.task.trim().to_lowercase()),
                "Duplicate step: {}",
                step.task
            );
        }
        Ok(())
    }
}

impl Worklist {
    pub fn total(&self) -> usize {
        self.plan.items.len() * self.plan.steps.len()
    }

    pub fn position(&self) -> (usize, usize) {
        let width = self.plan.steps.len().max(1);
        (self.receipts.len() / width, self.receipts.len() % width)
    }

    pub fn current(&self) -> Option<(&str, &Step)> {
        let (item, step) = self.position();
        Some((self.plan.items.get(item)?, self.plan.steps.get(step)?))
    }

    pub fn status(&self) -> String {
        let progress = format!("{}/{}", self.receipts.len(), self.total());
        let state = match self.phase {
            Phase::Ready => {
                return format!(
                    "Review worklist · {} items × {} steps",
                    self.plan.items.len(),
                    self.plan.steps.len()
                );
            }
            Phase::Done if self.files => {
                return format!(
                    "Audit complete · {progress} steps · {} files outside scope",
                    self.omitted.len() + self.excluded
                );
            }
            Phase::Done => return format!("Worklist complete · {progress}"),
            _ if self.active.is_none() => "Paused",
            Phase::Plan => return "Planning worklist".into(),
            Phase::Review => "Checking",
            Phase::Work => "Working",
        };
        if let Some((name, step)) = self.current() {
            format!("{state} · {progress} · {name} · {}", step.task)
        } else {
            format!("{state} · worklist")
        }
    }

    fn label(&self) -> String {
        if self.phase == Phase::Plan {
            return format!("Plan a worklist\n{}", self.brief);
        }
        let (item, step) = self.current().expect("validated cursor");
        let label = if self.phase == Phase::Review {
            "Check"
        } else {
            "Work"
        };
        format!("{label} · {item}\n{}", step.task)
    }

    fn pause(&mut self, reason: &str) {
        self.active = None;
        self.pause_after = false;
        self.reason = reason.to_owned();
    }
}

pub(super) fn active<'a>(state: &'a State, task: &Task) -> Option<&'a Worklist> {
    let list = state.worklists.get(&task.origin.unwrap_or(state.chat_id))?;
    (list.active == Some(task.run_id())).then_some(list)
}

pub(super) fn interrupt(state: &mut State, task: &Task, reason: &str) {
    if let Some(w) = state
        .worklists
        .get_mut(&task.origin.unwrap_or(state.chat_id))
        && w.active == Some(task.run_id())
    {
        Arc::make_mut(w).pause(reason);
    }
}

fn inventory(root: &Path) -> Result<(Vec<String>, usize, Vec<String>)> {
    let mut items = Vec::new();
    let mut excluded = 0;
    let mut omitted = Vec::new();
    for (path, bytes) in crate::project_bundle::project_entries(root)? {
        let name = path
            .to_str()
            .context("A project filename is not Unicode.")?
            .replace(std::path::MAIN_SEPARATOR, "/");
        let lower = name.to_ascii_lowercase();
        let extension = Path::new(&lower)
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("");
        // Skip hidden files and common credential stores before building a draft.
        if name.split('/').any(|p| p.starts_with('.'))
            || lower.contains(".kdb")
            || lower.contains(".keyx")
            || lower
                .rsplit('/')
                .next()
                .is_some_and(|n| n.starts_with("id_rsa") || n.starts_with("id_ed25519"))
            || matches!(
                extension,
                "pem"
                    | "key"
                    | "pfx"
                    | "p12"
                    | "ppk"
                    | "jks"
                    | "keystore"
                    | "keyfile"
                    | "lnk"
                    | "url"
            )
            || matches!(
                lower.rsplit('/').next(),
                Some(
                    "credentials"
                        | "credentials.json"
                        | "secrets.json"
                        | "auth.json"
                        | "auth-profiles.json"
                        | "tokens.json"
                        | "cookies.txt"
                        | "state.db"
                        | "opencode.db"
                )
            )
        {
            excluded += 1;
        } else if bytes > crate::tools::MAX_READ {
            omitted.push(format!("Over 2 MB · {name}"));
        } else if matches!(
            extension,
            "png"
                | "jpg"
                | "jpeg"
                | "gif"
                | "ico"
                | "webp"
                | "bmp"
                | "avif"
                | "mp3"
                | "mp4"
                | "mov"
                | "ogg"
                | "flac"
                | "wav"
                | "webm"
                | "pdf"
                | "ttf"
                | "otf"
                | "woff"
                | "woff2"
                | "zip"
                | "gz"
                | "7z"
                | "tar"
                | "db"
                | "sqlite"
                | "sqlite3"
                | "docx"
                | "xlsx"
                | "pptx"
                | "jar"
                | "exe"
                | "dll"
                | "so"
                | "apk"
                | "wasm"
                | "pdb"
                | "pyc"
        ) {
            omitted.push(format!("Binary format · {name}"));
        } else {
            items.push(name);
        }
    }
    ensure!(!items.is_empty(), "This project has no eligible files.");
    ensure!(
        items.len() <= 20_000,
        "Choose a smaller project. No files were silently dropped."
    );
    Ok((items, excluded, omitted))
}

fn idle(state: &State, chat: u64) -> bool {
    !state
        .queue
        .iter()
        .any(|q| q.origin.unwrap_or(state.chat_id) == chat)
        && !state.requests.iter().any(|r| r.chat == chat)
        && !state.browser_reads.contains_key(&chat)
        && !state
            .space
            .as_ref()
            .is_some_and(|s| s.remote.waiting_in(chat))
        && state
            .thread_data(chat)
            .is_some_and(|(t, _)| t.questions.is_empty())
}

// Some denied or interrupted tools intentionally produce no follow-up.
// Never invent a completion, and never leave the user with a spinning cursor.
pub(super) fn reconcile(engine: &mut Engine) {
    let stranded: Vec<_> = engine
        .state
        .worklists
        .iter()
        .filter_map(|(&chat, w)| {
            let run = w.active?;
            if engine.awaiting_tool(chat)
                || engine.state.queue.iter().any(|t| t.run_id() == run)
                || engine
                    .state
                    .thread_data(chat)
                    .is_some_and(|(t, _)| !t.questions.is_empty())
            {
                return None;
            }
            Some(chat)
        })
        .collect();
    for chat in stranded {
        Arc::make_mut(engine.state.worklists.get_mut(&chat).unwrap()).pause(
            "The request stopped without a final result. Review any tool effects before resuming.",
        );
    }
}

fn schedule(state: &mut State, chat: u64, w: &mut Worklist) {
    let Some((thread, history)) = state.thread_data(chat) else {
        w.pause("The conversation is unavailable.");
        return;
    };
    if thread.project != w.project || !idle(state, chat) || state.placement.host(chat).is_some() {
        w.pause("The project changed or the chat has other work. Review before resuming.");
        return;
    }
    w.from = history.len();
    let id = Engine::queue_prompt(
        state,
        chat,
        w.model.clone(),
        &w.label(),
        Mode::Chat,
        String::new(),
        vec![],
    );
    let run = *w.active.get_or_insert(id);
    // One budget across automatic stages, including review and repairs.
    state.queue.back_mut().unwrap().run_id = Some(run);
    w.reason.clear();
}

pub(super) fn command(engine: &mut Engine, args: &str, busy: bool) -> Result<String> {
    let chat = engine.state.chat_id;
    let (action, rest) = split(args);
    let state = &mut engine.state;
    let old = state.worklists.get(&chat);
    if matches!(action, "" | "show" | "status") {
        let w = old.context("Use /worklist <request> or /worklist files <audit instructions>.")?;
        return Ok(format!(
            "{}\n{}\n{}\n{}{}",
            w.status(),
            w.reason,
            w.plan.items.join("\n"),
            w.plan
                .steps
                .iter()
                .map(|s| format!("• {} — {}", s.task, s.check))
                .collect::<Vec<_>>()
                .join("\n"),
            if w.files {
                format!(
                    "\n{} hidden or private paths excluded. {} other files outside scope.\n{}",
                    w.excluded,
                    w.omitted.len(),
                    w.omitted.join("\n")
                )
            } else {
                String::new()
            }
        ));
    }
    if action == "pause" {
        let w = state
            .worklists
            .get_mut(&chat)
            .context("No worklist here.")?;
        ensure!(
            w.active.is_some() && matches!(w.phase, Phase::Work | Phase::Review),
            "No active worklist step."
        );
        Arc::make_mut(w).pause_after = true;
        return Ok("Will pause after this step.".into());
    }
    ensure!(
        !busy && !engine.awaiting_tool(chat) && idle(&engine.state, chat),
        "Finish or stop the work in this chat first."
    );
    let state = &mut engine.state;
    if action == "clear" {
        state.worklists.remove(&chat);
        return Ok("Worklist closed. Results remain in the chat.".into());
    }
    ensure!(
        !state.bobbins.runs.contains_key(&chat),
        "Use a regular conversation for a worklist."
    );
    ensure!(
        state.placement.host(chat).is_none(),
        "Select this device in Run on before starting a local worklist."
    );
    ensure!(
        state.attachment.is_none(),
        "Clear the pending attachment or send it separately first."
    );
    let model = state.model.clone();
    ensure!(engine.models.contains(&model), "Select a connected model.");
    let mut w = match action {
        "start" | "resume" | "answer" | "set" | "begin" => {
            let mut w = state
                .worklists
                .get(&chat)
                .context("Create a worklist first.")?
                .as_ref()
                .clone();
            ensure!(
                w.project == state.thread.project,
                "The original project is no longer attached."
            );
            w.active = None;
            w.pause_after = false;
            w.model = model;
            match action {
                "start" => {
                    ensure!(w.phase == Phase::Ready, "Review a prepared list first.");
                    ensure!(
                        matches!(rest, "" | "review"),
                        "Use /worklist start or /worklist start review."
                    );
                    w.plan.validate(w.expected)?;
                    w.review = rest == "review";
                    w.phase = Phase::Work;
                }
                "set" | "begin" => {
                    ensure!(
                        matches!(w.phase, Phase::Plan | Phase::Ready),
                        "The list is locked once work starts."
                    );
                    let (review, mut plan, mut omit): (
                        bool,
                        Plan,
                        std::collections::BTreeSet<String>,
                    ) = if action == "begin" {
                        serde_json::from_str(rest).context("Invalid worklist changes")?
                    } else {
                        (
                            false,
                            serde_json::from_str(rest).context("Invalid worklist plan")?,
                            Default::default(),
                        )
                    };
                    if w.files {
                        // Only the user can narrow the original local inventory.
                        // Never accept extra paths from the UI or planner.
                        plan.items = w
                            .plan
                            .items
                            .iter()
                            .filter(|name| {
                                if omit.remove(name.as_str()) {
                                    w.omitted.push(format!("Excluded by you · {name}"));
                                    false
                                } else {
                                    true
                                }
                            })
                            .cloned()
                            .collect();
                    }
                    ensure!(
                        omit.is_empty(),
                        "The inventory changed. Review the file list again."
                    );
                    plan.validate(w.expected)?;
                    w.plan = plan;
                    w.review = review;
                    w.phase = if action == "begin" {
                        Phase::Work
                    } else {
                        Phase::Ready
                    };
                    w.reason.clear();
                }
                "answer" => {
                    ensure!(
                        w.phase == Phase::Plan && !rest.is_empty(),
                        "Use /worklist answer <clarification> while planning."
                    );
                    w.brief.push_str(&format!("\nUser clarification: {rest}"));
                    ensure!(w.brief.len() <= 8000, "Shorten the planning brief.");
                }
                _ => {
                    ensure!(
                        matches!(w.phase, Phase::Work | Phase::Review | Phase::Plan),
                        "Review the plan or start a new list."
                    );
                    ensure!(
                        rest.len() <= 2000,
                        "Keep resume instructions under 2000 bytes."
                    );
                    if !rest.is_empty() {
                        w.feedback = rest.to_owned();
                    }
                    w.revisions = 0;
                }
            }
            w
        }
        _ => {
            ensure!(
                state
                    .worklists
                    .get(&chat)
                    .is_none_or(|list| list.phase == Phase::Done),
                "This chat already has a worklist. Resume it or use /worklist clear."
            );
            let files = action == "files";
            let mut expected = None;
            let brief = if action == "--count" {
                let (count, brief) = split(rest);
                let n = count
                    .parse::<usize>()
                    .context("Use /worklist --count 8 <request>.")?;
                ensure!((1..=20_000).contains(&n), "Choose 1 to 20,000 items.");
                expected = Some(n);
                brief
            } else if files && rest.is_empty() {
                "Audit each file for correctness. Cite evidence and actionable findings."
            } else if files || action == "new" {
                rest
            } else {
                args
            };
            ensure!(
                !brief.is_empty() && brief.len() <= 8000,
                "Use /worklist <request> (up to 8000 bytes)."
            );
            let (items, excluded, omitted) = if files {
                inventory(
                    state
                        .thread
                        .project
                        .as_deref()
                        .context("Open a project chat for a file audit.")?,
                )?
            } else {
                Default::default()
            };
            Worklist {
                brief: brief.to_owned(),
                phase: Phase::Plan,
                project: state.thread.project.clone(),
                plan: Plan {
                    items,
                    ..Default::default()
                },
                files,
                expected,
                excluded,
                omitted,
                model,
                review: false,
                pause_after: false,
                active: None,
                reason: String::new(),
                receipts: vec![],
                from: 0,
                candidate: None,
                feedback: String::new(),
                revisions: 0,
            }
        }
    };
    if w.phase != Phase::Ready {
        crate::sync::live::want(state, crate::sync::adapter::Want::Send);
        state.thread.started = true;
        schedule(state, chat, &mut w);
    }
    let status = w.status();
    state.worklists.insert(chat, Arc::new(w));
    Ok(status)
}

fn check_file(thread: &ThreadInfo, from: usize, path: &str) -> Result<()> {
    let mut pages: Vec<_> = thread
        .turns
        .range(from..)
        .filter_map(|(_, t)| t.read_span.as_ref())
        .filter(|p| p.path == path)
        .collect();
    let latest = pages
        .last()
        .copied()
        .context("The assigned file has no successful read. Check access or retry.")?;
    let lines = latest
        .total_lines
        .context("The file's extent could not be verified.")?;
    pages.retain(|p| p.hash == latest.hash && p.total_lines == Some(lines));
    pages.sort_by_key(|p| p.start);
    let until = crate::tools::ReadSpan::covered_until((1, 0), pages.into_iter());
    ensure!(
        until.0 > lines,
        "The read stopped before line {} of {lines}. Review the partial result and retry.",
        until.0
    );
    Ok(())
}

impl Worklist {
    fn accept(&mut self, receipt: Receipt) {
        self.receipts.push(receipt);
        self.feedback.clear();
        self.revisions = 0;
        self.candidate = None;
        if self.receipts.len() == self.total() {
            self.phase = Phase::Done;
            self.pause("");
        } else {
            self.phase = Phase::Work;
            if self.pause_after {
                self.pause("Paused after the last checked step.");
            }
        }
    }

    fn result(&mut self, state: &State, chat: u64, answer: &str) -> Result<()> {
        let (thread, history) = state
            .thread_data(chat)
            .context("Conversation unavailable.")?;
        ensure!(
            thread.project == self.project,
            "The project changed while working."
        );
        ensure!(
            !answer.starts_with(crate::generation::LOOPED) && !answer.trim().is_empty(),
            "The model stopped without a complete answer."
        );
        let row = history.len() - 1;
        match self.phase {
            Phase::Plan => {
                let value = draft_value(answer).context(
                    "The planner did not return a list. Edit the draft or retry planning.",
                )?;
                if let Some(q) = value["question"].as_str().filter(|q| !q.trim().is_empty()) {
                    self.pause(q);
                    return Ok(());
                }
                let mut plan: Plan = serde_json::from_value(value)
                    .context("Expected items and steps with checks. Edit the draft or retry.")?;
                if self.files {
                    plan.items = self.plan.items.clone();
                }
                self.plan = plan;
                self.plan.validate(self.expected)?;
                self.phase = Phase::Ready;
                self.pause("");
            }
            Phase::Work => {
                let (item, _) = self.current().context("Missing worklist step.")?;
                if let Some(reason) = answer.trim().strip_prefix("BLOCKED:") {
                    bail!("Blocked: {}", reason.trim());
                }
                let (body, handoff) = answer
                    .trim()
                    .rsplit_once("\nSTEP COMPLETE:")
                    .context("No completion check received. Review this reply before retrying.")?;
                let handoff = handoff.trim();
                ensure!(
                    !body.trim().is_empty()
                        && !matches!(
                            body.trim().to_ascii_lowercase().as_str(),
                            "done" | "done." | "complete" | "complete."
                        )
                        && !handoff.contains('\n')
                        && handoff.split_whitespace().count() >= 3
                        && handoff.len() <= 1600,
                    "Expected a deliverable and a short, specific completion check."
                );
                ensure!(
                    !thread
                        .turns
                        .range(self.from..)
                        .any(|(_, t)| t.failed || t.stopped_at_tool_limit),
                    "A tool or generation stopped before the step was complete."
                );
                if self.files {
                    check_file(thread, self.from, item)?;
                }
                let receipt = Receipt {
                    row,
                    handoff: handoff.to_owned(),
                    digest: crate::tools::hash(history[row].content.as_bytes()),
                    review: None,
                };
                if self.review {
                    self.candidate = Some(receipt);
                    self.phase = Phase::Review;
                } else {
                    self.accept(receipt);
                }
            }
            Phase::Review => {
                let (verdict, reason) = answer
                    .trim()
                    .split_once(':')
                    .context("Expected PASS, REVISE or BLOCKED with evidence.")?;
                ensure!(
                    reason.split_whitespace().count() >= 3 && reason.len() <= 2000,
                    "Review needs a specific reason."
                );
                match verdict {
                    "PASS" => {
                        let mut receipt = self
                            .candidate
                            .take()
                            .context("Missing result for review.")?;
                        receipt.review = Some(row);
                        self.accept(receipt);
                    }
                    "REVISE" => {
                        self.feedback = reason.trim().into();
                        self.phase = Phase::Work;
                        ensure!(
                            self.revisions == 0,
                            "The revision still needs work. Review feedback before retrying."
                        );
                        self.revisions += 1;
                    }
                    _ => bail!("Review paused: {reason}"),
                }
            }
            _ => bail!("Worklist is inactive."),
        }
        Ok(())
    }
}

fn draft_value(answer: &str) -> Result<serde_json::Value> {
    let text = answer.trim();
    let text = text
        .strip_prefix("```json")
        .or_else(|| text.strip_prefix("```"))
        .and_then(|s| s.strip_suffix("```"))
        .unwrap_or(text);
    Ok(serde_json::from_str(text.trim())?)
}

pub(super) fn display(phase: Phase, answer: &str) -> String {
    if phase == Phase::Plan
        && let Ok(mut value) = draft_value(answer)
    {
        if let Some(q) = value["question"].as_str() {
            return q.to_owned();
        }
        if let Ok(plan) = serde_json::from_value::<Plan>(value.take()) {
            let mut text = "**Worklist draft**".to_owned();
            if !plan.items.is_empty() {
                text.push_str(&format!("\n\n{}", plan.items.join(", ")));
            }
            for (i, step) in plan.steps.iter().enumerate() {
                text.push_str(&format!("\n\n{}. {} — {}", i + 1, step.task, step.check));
            }
            return text;
        }
    }
    if phase == Phase::Work
        && let Some((body, check)) = answer.rsplit_once("\nSTEP COMPLETE:")
    {
        return format!("{body}\n\n**Completion check** {}", check.trim());
    }
    answer.to_owned()
}

pub(super) fn settle(state: &mut State, chat: u64, answer: &str) -> String {
    let mut entry = state.worklists.remove(&chat).expect("active worklist");
    let w = Arc::make_mut(&mut entry);
    if let Err(err) = w.result(state, chat, answer) {
        w.pause(&err.to_string());
    }
    if w.active.is_some() {
        schedule(state, chat, w);
    }
    let mut status = w.status();
    if !w.reason.is_empty() {
        status.push_str(&format!(" · {}", w.reason));
    }
    state.worklists.insert(chat, entry);
    status
}

#[cfg(test)]
mod tests;
