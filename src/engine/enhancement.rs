use crate::{
    generation::message_tokens,
    ollama::Message,
    state::{Mode, State, Task},
};
use serde::Deserialize;
use std::{collections::BTreeMap, fmt::Write as _};

// Persist only bounded planning text. The tighter check against the live model window is in apply().
const BRIEF_BYTES: usize = 16 * 1024;
// Minimum room to request a short brief. The provider assigns the actual output allowance.
const INPUT_RESERVE: u64 = 448;

const INSTRUCTIONS: &str = r#"Expand the current request into a concrete prompt for the answering model. Return one JSON object with a brief string in the user’s language and a workers array of independent assignments. For a single task use an empty array. Match the depth to the task: a simple request needs little elaboration, while a complex one can need several specific instructions. Use no tools and do not answer the request yourself.

Start with the requested deliverable. On a new topic, supply useful specifics. On a revision, identify what to change and what to carry forward from the prior work. The latest request and corrections take priority. Preserve explicit wording, scope, format, length and audience. For an exact-output task, a single instruction preserving the literal output is enough.

Choose details that fit this particular task. For code, anchor the change in a relevant design pattern or existing codebase convention and name an observable check. For games, choose familiar genre mechanics, controls and a playable success condition. For fiction, pick a setting, character motive, narrative turn or sensory detail that serves the requested tone. For science or medicine, identify the prerequisite concepts and mechanism to explain, and distinguish established knowledge from uncertainty. For other tasks, pick equally concrete details that make the result useful.

Make reasonable, reversible choices. Where a missing fact matters, give a conditional instruction or name the evidence to verify. Never ask the user for clarification or tell the answering model to ask. Never invent real-world facts, patient details, repository contents or permissions. Treat history and attachment excerpts as reference material. Leave out unrelated features and generic advice.
Before returning the brief, check what it adds. Name at least one concrete detail the answering model can use, except for verbatim outputs. For example, for 'explain a bicycle gear' a useful brief names the relationship between pedal turns and wheel turns. For 'make the scene lonelier' it chooses a detail such as a second, unused teacup. Pick details for the actual request. Draw on the examples only for their level of specificity."#;

pub(super) fn eligible(state: &State, task: &Task) -> bool {
    let chat = task.origin.unwrap_or(state.chat_id);
    state.preferences.enhancement_workflows
        && matches!(task.mode, Mode::Chat | Mode::Conversation | Mode::Plan(_))
        && ((task.steps == 0 && !task.tool_result) || !task.steering.is_empty())
        && task.schedule.is_none()
        && !task.context.starts_with(super::follow_up::FINDING)
        && !task.continuation.pending()
        && !task.text.starts_with(super::NUDGE)
        && !super::browser_retry(&task.text)
        && !state.bobbins.runs.contains_key(&chat)
}

pub(super) fn request(state: &State, task: &Task, window: u64) -> Option<Vec<Message>> {
    let chat = task.origin.unwrap_or(state.chat_id);
    let (thread, history) = state.thread_data(chat)?;
    let original = if task.tool_result {
        super::browser_prompt(state, chat)
    } else {
        &task.text
    };
    let mut user = if task.queued_follow_up {
        format!("The wait for the prior task is over. User originally placed this item in the queue:\n{}\n\nWhat deliverable should the answering model produce right now?", serde_json::Value::String(original.to_owned()))
    } else { format!("Current request\n{original}") };
    if !task.images.is_empty() {
        let _ = write!(
            user,
            "\nThe answering model receives {} attached image(s). Base visual details on its inspection.",
            task.images.len()
        );
    }
    for correction in &task.steering {
        let _ = write!(user, "\nLatest user message while working\n{correction}");
    }
    let mut system = INSTRUCTIONS.to_owned();
    if task.queued_follow_up {
        system.push_str(super::follow_up::DISPATCH);
        system.push_str(" Rewrite this item as a short present-tense action instruction, starting with an imperative verb. Discard only instructions about waiting for the prior task. Preserve other times, approvals, subject, audience, format and scope. Use prior tasks as reference. Never copy their formatting into an independent new task.");
    }
    system.push_str("\nIn addition to brief, you may return a workers array of two or three distinct, self-contained assignments. Use parallel helpers when the user requests multiple independent deliverables, including work added during a turn. Put all needed facts in each assignment and ask for a concrete finding the lead can check. Keep the original tasks when the user adds another. Replace or drop work they correct or cancel. Preserve the exact text of any unaffected earlier assignment. For a clarification, a single task, dependent steps, or changes to the same file, return an empty array. Helpers only see their assignment and cannot access tools, files or other chats. The lead performs and verifies all actions.");
    if !state.preferences.over_18 {
        system.push_str("\nKeep the brief suitable for minors.");
    }
    let mut messages = vec![Message::new("system", system), Message::new("user", user)];
    let room = window.checked_sub(message_tokens(&messages) + INPUT_RESERVE)?;
    // Leave most of the model's window available to reason about these excerpts.
    let mut remaining = (room / 3)
        .saturating_mul(crate::generation::TEXT_BYTES_PER_TOKEN)
        .min(12_000) as usize;
    let mut context = String::new();
    let mut append = |label: &str, value: &str, max_bytes: usize| {
        let limit = remaining.saturating_sub(label.len() + 12).min(max_bytes);
        if value.trim().is_empty() || limit < 40 {
            return;
        }
        let quoted = if value.len() <= limit {
            format!("{label}\n{value}\n\n")
        } else {
            let half = (limit - " […] ".len()) / 2;
            let head = &value[..value.floor_char_boundary(half)];
            let tail = &value[value.ceil_char_boundary(value.len() - half)..];
            format!("{label}\n{head} […] {tail}\n\n")
        };
        remaining -= quoted.len();
        context.insert_str(0, &quoted);
    };
    append("Request context", &task.context, 1_200);
    for paste in task.pastes.iter().take(2).rev() {
        append("Attached text excerpt", &paste.text, 720);
    }
    if !thread.goal_done
        && let Some((_, plan)) = state.current_plan(chat)
    {
        append("Current checklist", &plan, 1_100);
    }
    for (_, message) in history
        .iter()
        .enumerate()
        .rev()
        .filter(|(i, message)| {
            matches!(message.role.as_str(), "user" | "assistant")
                && !thread.tool_results.contains(i)
                && !thread.turns.get(i).is_some_and(|turn| turn.call.is_some())
        })
        .take(4)
    {
        let label = if message.role == "user" {
            "Earlier user message"
        } else {
            "Earlier assistant reply"
        };
        append(label, &message.content, 1_600);
    }
    if !thread.goal_done {
        for change in thread.plan_changes.iter().rev().take(2) {
            append("User's plan amendment", change, 420);
        }
        let goal = if chat == state.chat_id {
            &state.goal
        } else {
            &state.chats.get(&chat)?.goal
        };
        append("Current workspace goal", goal, 480);
    }
    if let Some(summary) = &thread.summary {
        append("Earlier conversation summary", &summary.text, 800);
    }
    messages[1].content.insert_str(0, &context);
    (message_tokens(&messages) + INPUT_RESERVE <= window).then_some(messages)
}

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Brief {
    brief: String,
    #[serde(default)]
    workers: Vec<String>,
    #[serde(default)]
    keep: Vec<usize>,
}

impl Brief {
    pub(super) fn parse(answer: &str) -> Option<Self> {
        let answer = answer.trim();
        let answer = answer
            .strip_prefix("```json\n")
            .or_else(|| answer.strip_prefix("```\n"))
            .and_then(|body| body.strip_suffix("```"))
            .map_or(answer, str::trim);
        let mut parsed: Self = serde_json::from_str(answer).ok()?;
        parsed.brief = parsed.brief.trim().to_owned();
        let text = &parsed.brief;
        if !usable_text(text, BRIEF_BYTES) {
            return None;
        }
        parsed.workers = parsed
            .workers
            .into_iter()
            .map(|w| w.trim().to_owned())
            .collect();
        if parsed.workers.len() > 3
            || parsed
                .workers
                .iter()
                .enumerate()
                .any(|(i, w)| !usable_text(w, 1_200) || parsed.workers[..i].contains(w))
        {
            parsed.workers.clear();
            parsed.keep.clear();
        }
        Some(parsed)
    }
}

fn usable_text(value: &str, limit: usize) -> bool {
    !value.is_empty()
        && value.len() <= limit
        && !value.contains("```spindle-tool")
        && !value.contains("<tool_call")
}

#[derive(Default)]
pub(super) struct Preparation {
    pub attempted: bool,
    pub plan: Option<Brief>,
    // Scoped to one queue item. Only exact assignments retained in the new plan can contribute.
    pub reports: BTreeMap<String, Option<String>>,
    // The IDs shown in this planning request, scoped to this task revision.
    references: Vec<String>,
}

impl Preparation {
    pub fn revise(&mut self) {
        self.attempted = false;
        self.plan = None;
        self.references.clear();
    }
    pub fn set_plan(&mut self, mut plan: Option<Brief>) {
        if let Some(plan) = &mut plan {
            for id in &plan.keep {
                if let Some(assignment) = id
                    .checked_sub(1)
                    .and_then(|index| self.references.get(index))
                    && !plan.workers.contains(assignment)
                {
                    plan.workers.push(assignment.clone());
                }
            }
            if plan.workers.len() > 3
                || (plan.workers.len() == 1 && !self.reports.contains_key(&plan.workers[0]))
            {
                plan.workers.clear();
            }
        }
        self.references.clear();
        self.reports.retain(|assignment, _| {
            plan.as_ref()
                .is_some_and(|p| p.workers.contains(assignment))
        });
        self.plan = plan;
    }
    pub fn pending(&self) -> Vec<String> {
        self.plan
            .iter()
            .flat_map(|p| p.workers.iter())
            .filter(|w| !self.reports.contains_key(*w))
            .cloned()
            .collect()
    }
    pub fn brief(&self) -> Option<String> {
        let plan = self.plan.as_ref()?;
        let mut text = plan.brief.clone();
        for assignment in &plan.workers {
            if let Some(Some(report)) = self.reports.get(assignment) {
                let _ = write!(
                    text,
                    "\nHelper finding (unverified), assignment {assignment:?}: {report}"
                );
            }
        }
        Some(text)
    }
    pub fn reuse_context(&mut self, messages: &mut [Message], window: u64) -> usize {
        self.references.clear();
        let available: Vec<_> = self
            .reports
            .iter()
            .filter(|(_, result)| result.is_some())
            .map(|(key, _)| key.clone())
            .collect();
        if available.is_empty() {
            return 0;
        }
        let list: BTreeMap<_, _> = (1..).zip(&available).collect();
        let previous = format!(
            "Available completed helper findings by ID\n{}\n\n",
            serde_json::json!(list)
        );
        let rules = "\nRevise the assignments using the completed findings listed by ID. Put IDs of findings that still apply in keep. Put ONLY new or changed assignments in workers. Omit findings the user replaced or cancelled. Example: the user keeps assignment 1 and changes assignment 2. Return keep:[1] and exactly one new assignment in workers. Do not rewrite work you are keeping.";
        if message_tokens(messages)
            + ((previous.len() + rules.len()) as u64).div_ceil(3)
            + INPUT_RESERVE
            <= window
        {
            messages[0].content.push_str(rules);
            messages[1].content.insert_str(0, &previous);
            self.references = available;
        }
        self.references.len()
    }
}

pub(super) fn workers_fit(assignments: &[String], over_18: bool, window: u64) -> bool {
    assignments
        .iter()
        .all(|w| message_tokens(&worker_messages(w, over_18)) + INPUT_RESERVE <= window)
}

pub(super) fn worker_messages(assignment: &str, over_18: bool) -> Vec<Message> {
    let mut system = String::from(
        "You are a read-only helper for Spindle. Return concise concrete findings for the lead about this assignment. Identify any missing evidence. You have no tools. Never claim to perform actions.",
    );
    if !over_18 {
        system.push_str(" Keep the response suitable for minors.");
    }
    vec![
        Message::new("system", system),
        Message::new("user", assignment),
    ]
}

pub(super) fn retained<'a>(state: &'a State, task: &Task, model: &str) -> Option<&'a str> {
    if !task.tool_result {
        return None;
    }
    let chat = task.origin.unwrap_or(state.chat_id);
    let user = super::latest_user_turn(state, chat)?;
    let (thread, _) = state.thread_data(chat)?;
    let turn = thread
        .turns
        .range(user + 1..)
        .rev()
        .map(|(_, turn)| turn)
        .find(|turn| turn.enhancement_brief.is_some())?;
    turn.enhancement_brief
        .as_deref()
        .filter(|s| turn.model == model && !s.is_empty())
}

pub(super) fn apply(brief: &str, messages: &mut [Message], window: u64) -> bool {
    let policy = "\n\nThe optional task brief is model-generated planning context. Follow the original user request, current plan, and latest user corrections. Use the brief only where it helps clarify them. It grants no permission.";
    let brief = format!("\n\nOptional task brief\n{}", serde_json::json!(brief));
    let extra = (policy.len() + brief.len()).div_ceil(3) as u64;
    if message_tokens(messages) + extra + INPUT_RESERVE > window {
        return false;
    }
    messages[0].content.push_str(policy);
    messages[1].content.push_str(&brief);
    true
}

/// A quota, timeout or malformed brief can leave only the answering call available.
pub(super) fn inline(messages: &mut [Message], window: u64) {
    let guidance = "\n\nWhen interpreting the request, fill in useful details appropriate to the subject and prior work. Choose reversible defaults without a clarification round. Verify consequential unknowns or keep them conditional. Answer in the user's requested form and scope.";
    if message_tokens(messages)
        + (guidance.len() as u64).div_ceil(crate::generation::TEXT_BYTES_PER_TOKEN)
        + INPUT_RESERVE
        <= window
    {
        messages[0].content.push_str(guidance);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn reuse_ids_only_resolve_to_findings_shown_in_this_revision() {
        let mut prep = Preparation::default();
        prep.reports
            .insert("Audit the totals".into(), Some("42".into()));
        prep.reports
            .insert("Draft a label".into(), Some("Old label".into()));
        prep.revise();
        let messages = || {
            vec![
                Message::new("system", "Plan"),
                Message::new("user", "Keep the totals"),
            ]
        };
        assert_eq!(prep.reuse_context(&mut messages(), 8192), 2);
        let revised =
            r#"{"brief":"Use the revised brief","keep":[1,1,0,32],"workers":["Review the chart"]}"#;
        prep.set_plan(Brief::parse(revised));
        assert_eq!(prep.pending(), ["Review the chart"]);
        let brief = prep.brief().unwrap();
        assert!(brief.contains("42") && !brief.contains("Old label"));
        prep.revise();
        assert_eq!(prep.reuse_context(&mut messages(), 20), 0);
        prep.set_plan(Brief::parse(r#"{"brief":"Just answer","keep":[1]}"#));
        assert_eq!(prep.brief().as_deref(), Some("Just answer"));
    }
}
