use super::*;
use crate::state::ChatQuestion;

pub(super) fn asks_for_spawn_trust(question: &str, request: &str) -> bool {
    let q = question.to_ascii_lowercase();
    let asks_level = ["what trust level", "which trust level", "choose a trust level", "choose the trust level",
        "what permission level", "which permission level"].iter().any(|phrase| q.contains(phrase));
    asks_level && (super::model_calls::handoff_requested(request)
        || ["subagent", "sub-agent", "helper", "swarm"].iter().any(|word| q.contains(word)))
}

/// Use only successful helper-discovery results from this request in this chat.
fn discovery_result<'a>(state: &'a State, chat: u64, task: &'a Task) -> Option<&'a str> {
    if !task.tool_result { return None; }
    let (thread, history) = state.thread_data(chat)?;
    let discovered = |row: usize| thread.turns.get(&row).and_then(|turn| turn.tool.as_ref())
        .is_some_and(|note| note.summary == "List available helper models" && note.status == "Done");
    if history.len().checked_sub(1).is_some_and(discovered) { return Some(&task.text); }
    history.iter().enumerate().rev()
        .take_while(|(i, m)| m.role != "user" || thread.tool_results.contains(i))
        .find(|(i, _)| thread.tool_results.contains(i) && i.checked_sub(1).is_some_and(discovered))
        .map(|(_, m)| m.content.as_str())
}

/// Small models sometimes ask for internal IDs without repeating a single catalog entry.
/// Handle both prose and ask_user. A real product/design question must stay intact.
pub(super) fn helper_clarification(
    state: &State, chat: u64, task: &Task, reply: &str, ask: Option<&str>,
) -> Option<Result<crate::tools::Call, &'static str>> {
    use crate::tools::Call;
    let question = ask.unwrap_or(reply).to_lowercase();
    let technical = ["model id", "model's id", "model identifier", "routing id",
        "agent id", "agent's id", "worker id", "helper id"].iter().any(|s| question.contains(s))
        && (ask.is_some() || question.contains('?') || ["i need", "please provide", "tell me", "please supply"]
            .iter().any(|s| question.contains(s)));
    if !technical && (ask.is_some() || !reply.contains('?')) { return None; }
    let request = browser_request_text(state, chat, &task.text, task.tool_result);
    let result = discovery_result(state, chat, task);
    if technical && !["helper", "worker", "sub-agent", "subagent", "swarm", "spawn", "delegat", "connected model", "routing id"]
        .iter().any(|term| question.contains(term))
        && !["provide", "supply", "need the exact", "what are the exact"].iter().any(|term| question.contains(term)) {
        return None;
    }
    if technical && (result.is_none() || result.is_some_and(|r| r.contains("\nNo matching helper models.")))
        && super::model_calls::handoff_requested(request)
        && super::model_calls::project_allows(state, chat) {
        return Some(Ok(Call::CallModel { model: String::new(), cli_model: None, assignment: String::new(), trust: None, workers: vec![], helper: None, accept: None, source: None, resume: false }));
    }
    let unavailable = "There are no visible connected helper models. Connect a model provider or show a model in Settings → Models to start the helpers.";
    let result = result?;
    if technical && result.contains("\nThere are no visible connected helper models.") { return Some(Err(unavailable)); }
    let (_, catalog) = result.split_once("\nConnected helper IDs:\n")?;
    let ids: Vec<_> = catalog.lines().take_while(|line| !line.is_empty() && !line.starts_with("Correction: "))
        .filter(|id| !state.hidden_models.contains(*id)).collect();
    if technical && ids.is_empty() { return Some(Err(unavailable)); }
    if !technical && ids.iter().filter(|id| question.contains(&route(id).1.to_lowercase())).take(2).count() < 2 {
        return None;
    }
    let wanted = request.to_lowercase();
    let words: std::collections::HashSet<_> = wanted.split(|c: char| !c.is_alphanumeric())
        .filter(|s| !s.is_empty()).collect();
    let mut counts = std::collections::HashMap::new();
    for id in &ids { *counts.entry(route(id).1).or_insert(0usize) += 1; }
    let mut ranked = ids.iter().map(|&id| {
        let tag = route(id).1.to_lowercase();
        let score = tag.split(|c: char| !c.is_alphanumeric()).filter(|w| !w.is_empty() && words.contains(w))
            .map(|word| if word.chars().any(char::is_alphabetic) { 4 } else { 1 }).sum::<usize>();
        let mentioned = wanted.contains(&tag) || question.contains(&tag);
        let label = if counts[route(id).1] > 1 {
            state.model_label(id)
        } else { route(id).1.to_owned() };
        (std::cmp::Reverse((mentioned, score)), tag.len(), label)
    }).collect::<Vec<_>>();
    ranked.sort_unstable();
    let relevant = ranked.iter().any(|(rank, _, _)| rank.0 != (false, 0));
    let mut choices = Vec::new();
    for (rank, _, label) in ranked {
        if relevant && rank.0 == (false, 0) { break; }
        if label.chars().count() <= 160 && !choices.contains(&label) { choices.push(label); }
        if choices.len() == 4 { break; }
    }
    (!choices.is_empty()).then(|| Ok(Call::AskUser {
        question: if wanted.contains("swarm") { "Which model should the swarm use?" }
            else { "Which helper model should I use?" }.into(),
        choices,
    }))
}

pub(super) fn post(state: &mut State, chat: u64, model: &str, prompt: &str, choices: &[String]) -> Result<bool> {
    let prompt = prompt.trim();
    ensure!(!prompt.is_empty() && prompt.chars().count() <= 500, "Ask one question in at most 500 characters.");
    ensure!(choices.len() <= 4, "Offer at most four choices, or omit choices for a free-text answer.");
    let choices: Vec<String> = choices.iter().map(|s| s.trim().to_owned()).collect();
    ensure!(choices.iter().enumerate().all(|(i, s)| !s.is_empty() && s.chars().count() <= 160
        && !choices[..i].iter().any(|earlier| s.eq_ignore_ascii_case(earlier))),
        "Use distinct, non-empty choices of at most 160 characters.");
    if let Some(run) = state.bobbins.runs.get(&chat) {
        ensure!(run.status.active() && run.awaiting_answer.is_none(), "This Bobbin cannot ask another question yet.");
    }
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
        let value: serde_json::Value = serde_json::from_str(value)?;
        let running= self.inference_in_chat(chat,busy).then(||self.state.queue.front().map(|t|t.id)).flatten();
        self.answer_in(chat,id,value,running)
    }

    pub(crate) fn answer_in(&mut self,chat:u64,id:u64,value:serde_json::Value,running:Option<u64>)->Result<String> {
        let thread=self.state.thread_data(chat).context("Conversation no longer exists")?.0;
        let at=thread.questions.iter().position(|q|q.id==id).context("This question is no longer open")?;
        let question=&thread.questions[at];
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
        let waiting = self.state.bobbins.runs.get(&chat).map(|run| {
            ensure!(run.status.active(), "This Bobbin run has ended.");
            let steps = run.awaiting_answer.context("The Bobbin is no longer waiting for input.")?;
            Ok::<_, anyhow::Error>((steps, run.configuration.model.clone()))
        }).transpose()?;
        let model = waiting.as_ref().map(|(_, model)| model).unwrap_or(&question.model).clone();
        let message = format!("Answer to “{}”\n{answer}", question.prompt);
        let steered = if waiting.is_some() {
            false
        } else if let Some(task)=running {
            self.steer_task(chat,task,&message).is_ok()
        } else if self.awaiting_tool(chat) {
            self.steer_waiting_tool(chat, &message).is_ok()
        } else if let Some(task) = self.state.queue.iter().find(|q| q.origin.unwrap_or(chat) == chat && q.tool_result) {
            self.steer_task(chat, task.id, &message).is_ok()
        } else { false };
        if !steered {
            // This is user input, even when it starts with a slash. Never interpret it as a command.
            let at = self.state.queue.len();
            queue_followup_at(&mut self.state, chat, &model, waiting.as_ref().map_or(0, |w| w.0), message, at);
            self.state.queue[at].tool_result = false;
            if let Some(run_id) = self.state.thread_data(chat).and_then(|(t,_)| t.turns.get(&row)).and_then(|turn| turn.run_id) {
                self.state.queue[at].run_id = Some(run_id);
                self.state.queue[at].schedule = self.state.automation.schedule_for(run_id, chat);
                let (chain, disconnected) = run_limits::continuation(&self.state.run_usage, run_id, &model);
                self.state.queue[at].chain = chain;
                self.state.queue[at].disconnected = disconnected;
            }
            self.state.queue[at].coordinating_swarm = self.state.thread_data(chat).and_then(|(t,_)| t.turns.get(&row))
                .and_then(|turn| turn.coordinating_swarm.clone());
        }
        if let Some(run) = self.state.bobbins.runs.get_mut(&chat) {
            run.awaiting_answer = None;
            crate::bobbins::name_interview(&mut self.state, chat, &answer);
        }
        let thread=self.state.thread_mut(chat)?;
        thread.questions.remove(at);
        if let Some(note) = thread.turns.get_mut(&row).and_then(|t| t.tool.as_mut()) {
            note.status = format!("Your answer · {answer}");
        }
        self.state.note_thread_update(chat);
        Ok(if steered { "Answer added to current work" } else { "Answer queued in this conversation" }.into())
    }
}
