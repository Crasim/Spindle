use super::{HelperStatus, Observation, State};
use tokio::sync::mpsc;

pub(super) struct Event {
    id: String,
    status: HelperStatus,
    result: String,
    at: i64,
}

impl Event {
    pub(super) fn save(self, state: &mut State) {
        state.finish_helper(&self.id, self.status, self.result, self.at);
    }
}

pub(super) struct Activity {
    sender: mpsc::UnboundedSender<Event>,
    pub(super) events: mpsc::UnboundedReceiver<Event>,
}

impl Default for Activity {
    fn default() -> Self {
        let (sender, events) = mpsc::unbounded_channel();
        Self { sender, events }
    }
}

impl Activity {
    pub(super) fn start(
        &self,
        state: &mut State,
        chat: u64,
        task: u64,
        model: &str,
        assignment: &str,
    ) -> anyhow::Result<Call> {
        Ok(Call {
            id: Some(state.start_helper(chat, task, model, assignment)?),
            sender: self.sender.clone(),
        })
    }
    pub(super) fn start_turn(
        &self,
        state: &mut State,
        chat: u64,
        task: u64,
        model: &str,
        assignment: &str,
    ) -> anyhow::Result<Call> {
        // A model output limit may split one worker reply across several requests.
        // Keep its identity, public transcript and completion state together.
        if let Some(group) = state.queue.iter().find(|q| q.id == task && q.origin.unwrap_or(state.chat_id) == chat)
            .and_then(|q| match &q.mode {
                crate::state::Mode::Swarm(workers) => workers.iter().find(|w| w.answer.is_none()),
                _ => None,
            })
            && let Some(id) = group.swarm_id.as_ref()
            && let Some(run) = state.thread_data(chat).and_then(|(t, _)| t.helper_runs.iter().rev().find(|r|
                r.task == task && r.model == model && r.status == HelperStatus::Running
                && state.local_helper_runs.contains_key(&r.id)
                && r.swarm.as_ref().is_some_and(|s| &s.id == id && s.role == group.role))) {
            return Ok(Call { id: Some(run.id.clone()), sender: self.sender.clone() });
        }
        let turn = state
            .queue
            .iter()
            .find(|q| q.id == task && q.subagent && q.origin.unwrap_or(state.chat_id) == chat)
            .and_then(|q| q.helper_conversation.clone().map(|id| (id, q.tool_result)));
        let call = self.start(state, chat, task, model, assignment)?;
        if let Some((id, tool_input)) = turn {
            let runs = &mut state.thread_mut(chat)?.helper_runs;
            if let Some((receipt, previous)) = runs.split_last_mut() {
                if let Some(first) = previous.iter().find(|r| r.conversation_id() == id) {
                    receipt.name = first.name.clone();
                }
                receipt.conversation = Some(id);
                receipt.tool_input = tool_input;
            }
        }
        Ok(call)
    }

    pub(super) fn drain(&mut self, state: &mut State) {
        while let Ok(event) = self.events.try_recv() {
            event.save(state);
        }
        // Stopping between output segments removes the task while no inference
        // owns its receipt. Clear those pending receipts just like a cancelled call.
        let stopped: Vec<_> = state.local_helper_runs.iter().filter_map(|(id, chat)| {
            let (thread, _) = state.thread_data(*chat)?;
            let run = thread.helper_runs.iter().rev().find(|r| r.id == *id)?;
            run.swarm.as_ref()?;
            if run.conversation.is_some() { return None; } // Follow-ups run as normal model-call jobs.
            (!state.queue.iter().any(|t| t.id == run.task && t.origin.unwrap_or(state.chat_id) == *chat))
                .then(|| id.clone())
        }).collect();
        for id in stopped {
            state.finish_helper(&id, HelperStatus::Stopped, "The swarm stopped before the reply was complete.".into(), crate::automation::now());
        }
    }
}

pub(super) struct Call {
    id: Option<String>,
    sender: mpsc::UnboundedSender<Event>,
}

pub(crate) fn public_text(text: &str) -> String {
    let mut content = text.to_owned();
    for tag in ["think", "thinking", "analysis"] {
        let open = format!("<{tag}>");
        let close = format!("</{tag}>");
        while let Some(start) = content.find(&open) {
            let end = content[start..]
                .find(&close)
                .map_or(content.len(), |pos| start + pos + close.len());
            content.replace_range(start..end, "");
        }
    }
    content.trim().to_owned()
}

pub(super) fn public_result(text: &str) -> String {
    let content = public_text(text);
    if content.len() <= 16384 {
        return content.into();
    }
    format!(
        "{}\n[Output excerpt ends here]",
        &content[..content.floor_char_boundary(16384)]
    )
}

pub(super) fn preview(
    state: &mut State,
    id: &str,
    sender: Option<tokio::sync::watch::Sender<crate::ollama::ReplyPreview>>,
) -> tokio::sync::watch::Sender<crate::ollama::ReplyPreview> {
    let sender = sender.unwrap_or_else(|| tokio::sync::watch::channel(Default::default()).0);
    state
        .helper_previews
        .insert(id.to_owned(), sender.subscribe());
    sender
}

impl Call {
    pub(super) fn finish_segment(mut self, obs: &Observation, answer: &anyhow::Result<String>,
        mut prior: crate::generation::Continuation, files: &[String]) {
        if !obs.rejected && let Ok(text) = answer {
            match prior.accept(text.clone(), obs.output_limited, obs.output) {
                Ok(None) => { self.id.take(); }
                Ok(Some(full)) => self.finish(obs, &Ok(super::swarm::checked_delivery(files, full))),
                Err(error) => self.send(HelperStatus::Failed, format!("{error}\n{}", public_text(&prior.text))),
            }
        } else {
            self.finish(obs, answer);
        }
    }
    pub(super) fn preview(
        &self,
        state: &mut State,
        existing: Option<tokio::sync::watch::Sender<crate::ollama::ReplyPreview>>,
    ) -> tokio::sync::watch::Sender<crate::ollama::ReplyPreview> {
        preview(
            state,
            self.id.as_deref().expect("unfinished helper"),
            existing,
        )
    }
    fn send(&mut self, status: HelperStatus, result: String) {
        if let Some(id) = self.id.take() {
            let _ = self.sender.send(Event {
                id,
                status,
                result,
                at: crate::automation::now(),
            });
        }
    }

    pub(super) fn finish(mut self, obs: &Observation, answer: &anyhow::Result<String>) {
        let (status, result) = match answer {
            _ if obs.rejected => (
                HelperStatus::Failed,
                "The provider limited this request.".into(),
            ),
            Ok(text) if obs.output_limited => (
                HelperStatus::Failed,
                format!("Output limit reached.\n{}", public_text(text)),
            ),
            Ok(text) => {
                let text = public_text(text);
                if crate::state::HelperRun::blocked_reply(&text) {
                    (HelperStatus::NeedsLead, text)
                } else if text.is_empty() {
                    (
                        HelperStatus::Failed,
                        "The helper returned no public answer.".into(),
                    )
                } else {
                    (HelperStatus::Completed, text)
                }
            }
            Err(err) if err.to_string() == "Follow-up timed out" => {
                (HelperStatus::Failed, "The helper timed out.".into())
            }
            Err(_) => (
                HelperStatus::Failed,
                "The helper request failed before it returned a finding.".into(),
            ),
        };
        self.send(status, result);
    }
}

impl Drop for Call {
    fn drop(&mut self) {
        if self.id.is_some() {
            self.send(
                HelperStatus::Stopped,
                "The helper call was interrupted.".into(),
            );
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn results_arrive_individually_and_interrupted_calls_survive_reopen() -> anyhow::Result<()> {
        let mut state = State::default();
        let chat = state.chat_id;
        let mut activity = Activity::default();
        let first = activity.start(&mut state, chat, 10, "local", "Check the total")?;
        let second = activity.start(&mut state, chat, 10, "local", "Draft the title")?;
        let third = activity.start(&mut state, chat, 11, "local", "Check another task")?;
        assert!(
            state
                .thread
                .helper_runs
                .iter()
                .all(|run| run.status == HelperStatus::Running)
        );
        first.finish(&Observation::default(), &Ok("The total is 43.".into()));
        activity.drain(&mut state);
        assert_eq!(state.thread.helper_runs[0].result, "The total is 43.");
        assert_eq!(state.thread.helper_runs[1].status, HelperStatus::Running);
        drop(second);
        activity.drain(&mut state);
        assert_eq!(state.thread.helper_runs[1].status, HelperStatus::Stopped);
        let snapshot = serde_json::to_value(&state)?;
        let mut restored: State = serde_json::from_value(snapshot)?;
        restored.recover_helpers();
        assert_eq!(
            restored.thread.helper_runs[0].status,
            HelperStatus::Completed
        );
        assert_eq!(restored.thread.helper_runs[2].status, HelperStatus::Stopped);
        assert!(
            restored
                .thread
                .helper_runs
                .iter()
                .all(|run| run.finished.is_some())
        );
        drop(third);
        Ok(())
    }

    #[test]
    fn helper_receipts_contain_only_public_output() {
        assert_eq!(
            public_result("<think>internal</think> Finding A <analysis>private"),
            "Finding A"
        );
        assert_eq!(public_result(""), "");
    }

    #[test]
    fn concurrent_helpers_keep_separate_streams_and_full_public_transcripts() -> anyhow::Result<()>
    {
        let mut state = State::default();
        let chat = state.chat_id;
        let mut activity = Activity::default();
        let a = activity.start(&mut state, chat, 10, "same-model", "First assignment")?;
        let b = activity.start(&mut state, chat, 10, "same-model", "Second assignment")?;
        let first = a.id.clone().unwrap();
        let second = b.id.clone().unwrap();
        a.preview(&mut state, None)
            .send_modify(|p| p.text = "First draft".into());
        b.preview(&mut state, None)
            .send_modify(|p| p.text = "Second draft".into());
        assert_eq!(state.helper_previews[&first].borrow().text, "First draft");
        assert_eq!(state.helper_previews[&second].borrow().text, "Second draft");
        let full = "A finding. ".repeat(1700);
        a.finish(
            &Observation::default(),
            &Ok(format!("<think>private</think>{full}")),
        );
        activity.drain(&mut state);
        assert_eq!(state.thread.helper_runs[0].result, full.trim_end());
        assert!(public_result(&full).len() < state.thread.helper_runs[0].result.len());
        assert!(!state.helper_previews.contains_key(&first));
        assert!(!serde_json::to_string(&state)?.contains("Second draft"));
        Ok(())
    }
}
