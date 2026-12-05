use super::*;
use crate::state::ChatQuestion;

pub(super) fn asks_for_spawn_trust(question: &str, request: &str) -> bool {
    let q = question.to_ascii_lowercase();
    let asks_level = ["what trust level", "which trust level", "choose a trust level", "choose the trust level",
        "what permission level", "which permission level"].iter().any(|phrase| q.contains(phrase));
    asks_level && (super::model_calls::handoff_requested(request)
        || ["subagent", "sub-agent", "helper", "swarm"].iter().any(|word| q.contains(word)))
}

/// Older models sometimes repeat the catalog and ask in prose. Only use IDs from the
/// preceding helper discovery, and keep ambiguous names provider-qualified.
pub(super) fn helper_choices(result: &str, reply: &str) -> Option<Vec<String>> {
    let (_, catalog) = result.split_once("\nConnected helper IDs:\n")?;
    let ids: Vec<_> = catalog.lines().map(str::trim).filter(|s| !s.is_empty()).collect();
    let mut choices: Vec<_> = ids.iter().filter_map(|&id| {
        let name = route(id).1;
        if !reply.contains(name) { return None; }
        Some(if ids.iter().filter(|other| route(other).1 == name).count() == 1 { name } else { id }.to_owned())
    }).collect();
    if choices.len() < 2 { return None; }
    choices.sort_by_key(String::len);
    choices.truncate(4);
    Some(choices)
}

pub(super) fn post(state: &mut State, chat: u64, model: &str, prompt: &str, choices: &[String]) -> Result<bool> {
    let prompt = prompt.trim();
    ensure!(!prompt.is_empty() && prompt.chars().count() <= 500, "Ask one question in at most 500 characters.");
    ensure!(choices.len() <= 4, "Offer at most four choices, or omit choices for a free-text answer.");
    let choices: Vec<String> = choices.iter().map(|s| s.trim().to_owned()).collect();
    ensure!(choices.iter().enumerate().all(|(i, s)| !s.is_empty() && s.chars().count() <= 160
        && !choices[..i].iter().any(|earlier| s.eq_ignore_ascii_case(earlier))),
        "Use distinct, non-empty choices of at most 160 characters.");
    ensure!(!state.bobbins.runs.contains_key(&chat), "Interactive questions are available in ordinary chats.");
    let row = permission_row(state, chat).context("The question has no conversation turn")?;
    let id = state.serial.checked_add(1).context("Question ID exhausted")?;
    let thread = state.thread_mut(chat)?;
    if thread.questions.iter().any(|q| q.prompt.eq_ignore_ascii_case(prompt) && q.choices == choices) {
        return Ok(false);
    }
    thread.questions.push(ChatQuestion { id, row, model: model.into(), prompt: prompt.into(), choices });
    state.serial = id;
    state.note_thread_update(chat);
    Ok(true)
}

impl Engine {
    pub(super) fn answer_question(&mut self, args: &str, busy: bool) -> Result<String> {
        let (chat, args) = split(args);
        let (id, value) = split(args);
        let chat: u64 = chat.parse()?;
        ensure!(chat == self.state.chat_id, "Open the conversation that asked this question");
        let id: u64 = id.parse()?;
        let at = self.state.thread.questions.iter().position(|q| q.id == id).context("This question is no longer open")?;
        let question = &self.state.thread.questions[at];
        let value: serde_json::Value = serde_json::from_str(value)?;
        let choice = match value.as_u64() {
            Some(index) => Some(usize::try_from(index)?),
            None => value.as_str().and_then(|text| question.choice_index(text)),
        };
        let answer = if let Some(index) = choice {
            let label = question.choices.get(index).context("Choose a displayed option")?;
            ChatQuestion::numbered_label(index, label)
        } else if let Some(text) = value.as_str() {
            let text = text.trim();
            ensure!(!text.is_empty() && text.len() <= 4000, "Enter an answer of up to 4000 bytes");
            text.to_owned()
        } else {
            ensure!(value.is_null(), "Choose an option, enter an answer, or skip the question");
            "Skipped by the user".into()
        };
        let row = question.row;
        let model = question.model.clone();
        let message = format!("Answer to “{}”\n{answer}", question.prompt);
        let steered = if self.inference_in_chat(chat, busy) {
            self.steer(&message).is_ok()
        } else if self.awaiting_tool(chat) {
            self.steer_waiting_tool(chat, &message).is_ok()
        } else if let Some(task) = self.state.queue.iter().find(|q| q.origin.unwrap_or(chat) == chat && q.tool_result) {
            self.steer_task(chat, task.id, &message).is_ok()
        } else { false };
        if !steered {
            // This is user input, even when it starts with a slash. Never interpret it as a command.
            let at = self.state.queue.len();
            queue_followup_at(&mut self.state, chat, &model, 0, message, at);
            self.state.queue[at].tool_result = false;
        }
        self.state.thread.questions.remove(at);
        if let Some(note) = self.state.thread.turns.get_mut(&row).and_then(|t| t.tool.as_mut()) {
            note.status = format!("Your answer · {answer}");
        }
        self.state.note_thread_update(chat);
        Ok(if steered { "Answer added to current work" } else { "Answer queued in this conversation" }.into())
    }
}
