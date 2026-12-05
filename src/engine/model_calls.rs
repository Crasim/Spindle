use super::*;
use crate::{
    execution::JobDone,
    state::HelperStatus,
    tools::Call,
    trust::{Capability, Permit},
};
use std::{
    sync::{
        Arc,
        atomic::{AtomicBool, Ordering},
    },
    time::Duration,
};

pub(super) fn changes_destination(caller: &str, worker: &str) -> bool {
    let cloud_tag = |id: &str| id.ends_with(":cloud") || id.ends_with("-cloud");
    route(caller).0 != route(worker).0 || cloud_tag(caller) != cloud_tag(worker)
}

pub(crate) struct Completion {
    id: String,
    model: String,
    usage: Observation,
    answer: Result<String>,
}

impl Completion {
    pub(crate) fn finish(self, engine: &mut Engine) -> Result<String> {
        record_inference_usage(&mut engine.state, &self.model, &self.usage);
        let (status, summary) = if engine.jobs.cancel.load(Ordering::Relaxed) {
            (HelperStatus::Stopped, "Stopped by user".to_owned())
        } else {
            match &self.answer {
                Ok(text) if text.starts_with("NEEDS_LEAD") => {
                    (HelperStatus::NeedsLead, text.chars().take(1200).collect())
                }
                Ok(text) => (HelperStatus::Completed, text.chars().take(1200).collect()),
                Err(e) => (HelperStatus::Failed, e.to_string()),
            }
        };
        engine
            .state
            .finish_helper(&self.id, status, summary, automation::now());
        self.answer
            .map(|a| format!("Helper {} returned:\n{a}", self.model))
    }
}

impl Engine {
    pub(super) fn start_model_call(&mut self, p: &Pending) -> Result<()> {
        let Call::CallModel { model, assignment } = &p.call.call else {
            unreachable!()
        };
        let project = self
            .state
            .thread_data(p.chat)
            .and_then(|(t, _)| t.project.as_deref());
        let (level, _) = crate::trust::effective(&self.state, &p.model, p.chat, project);
        ensure!(
            level.get(Capability::CallModel) != Permit::Deny,
            "Calling other models requires Medium trust or higher and the Call other models permission."
        );
        ensure!(
            !self.state.bobbins.runs.contains_key(&p.chat),
            "This Bobbin has its own model scope"
        );
        let available = |id: &String| !self.state.hidden_models.contains(id) && id != &p.model;
        let listing = || {
            let filter = model.to_lowercase();
            let words = filter
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            let names = self
                .models
                .iter()
                .filter(|id| available(id))
                .filter(|id| {
                    let name = id.to_lowercase();
                    words.iter().all(|w| name.contains(w))
                })
                .map(String::as_str)
                .collect::<Vec<_>>();
            if names.is_empty() {
                "No matching connected helpers. List all available IDs using call_model with empty arguments.".into()
            } else {
                format!("Connected helper IDs:\n{}", names.join("\n"))
            }
        };
        if assignment.trim().is_empty() {
            let text = listing();
            record_outcome(&mut self.state, p.id, "Listed helper models", true);
            set_tool_note(&mut self.state, p.chat, p.call.call.summary(), "Done");
            continue_tool(
                &mut self.state,
                p,
                format!("Tool result {}\n{text}", p.call.id),
                false,
            );
            return Ok(());
        }
        ensure!(
            self.models.iter().any(|id| id == model && available(id)),
            "Unknown or unavailable helper model '{model}'. Use the exact connected ID. {}",
            listing()
        );
        ensure!(
            assignment.len() <= 9000,
            "Keep the helper assignment under 9000 bytes."
        );
        self.state
            .automation
            .select(model, &[], &[], automation::now())
            .map_err(|limit| anyhow::anyhow!(limit.reason))?;
        let id = self.state.start_helper(p.chat, p.id, model, assignment)?;
        self.state.automation.debit(model);
        let mut api = self.api.clone();
        api.1 = None;
        let model = model.clone();
        let provider = self
            .state
            .providers
            .iter()
            .find(|v| v.id == route(&model).0)
            .cloned();
        let threshold = self.state.automation.reported_percent;
        let usage = Observation {
            tuning: self.state.tuning.get(&model).cloned().unwrap_or_default(),
            ..Default::default()
        };
        let messages = enhancement::worker_messages(assignment, self.state.preferences.over_18);
        self.jobs.track_tool(p);
        self.jobs.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.jobs.cancel.clone();
        let pending = Box::new(p.clone());
        self.jobs.started = Some(tokio::spawn(async move {
            let stopped = async {
                while !cancel.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            };
            let (usage, answer) = tokio::select! {
                answer = model_reply(&api, &model, provider.as_ref(), &messages, threshold, usage) => answer,
                _ = stopped => (Observation::default(), Err(anyhow::anyhow!("Helper stopped"))),
            };
            let answer = answer.and_then(|text| {
                ensure!(!usage.rejected, "The helper provider declined this request");
                let text = helper_activity::public_result(&text);
                ensure!(!text.trim().is_empty(), "Helper returned an empty answer");
                if usage.output_limited {
                    return Ok(format!(
                        "NEEDS_LEAD: The helper reached its output limit. Partial result:\n{text}"
                    ));
                }
                Ok(text)
            });
            JobDone::ModelCall {
                pending,
                completion: Box::new(Completion {
                    id,
                    model,
                    usage,
                    answer,
                }),
            }
        }));
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[tokio::test]
    #[ignore = "requires local Inkling 2 Mini and a signed-in Ollama with cloud Inkling 2 Small"]
    async fn local_inkling_delegates_hello_world_to_cloud_inkling_after_approval() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(dir.path());
        let lead = "inkling-2-mini:latest";
        let worker = "@ollama-cloud/inkling-2-small:cloud";
        let catalog = e.api.models().await?;
        ensure!(
            [lead, worker]
                .iter()
                .all(|id| catalog.iter().any(|m| m == *id)),
            "The local lead and the cloud helper must both be in the Ollama catalog"
        );
        e.models = vec![lead.into(), worker.into()];
        e.state.model = lead.into();
        e.command(&format!("/trust model {lead} medium"), false)?;
        e.command("Can you ask an Inkling 2 Small cloud sub-agent to write the C source for a hello world executable? Have the helper send you the source.", false)?;
        let mut approved = false;
        for _ in 0..4 {
            let task = e.state.queue.front().context("missing lead task")?;
            let (_, mut messages) = request(&e.state, task)?;
            let tool_result = task.tool_result;
            let chat = e.state.chat_id;
            e.state.add_chat_history(
                chat,
                Ollama::DEFAULT_CONTEXT,
                &mut messages,
                tool_result,
                &[],
                None,
            )?;
            let (_, answer) =
                model_reply(&e.api, lead, None, &messages, 100, Observation::default()).await;
            let answer = answer?;
            let (_, call) = crate::tools::extract(&answer);
            ensure!(
                matches!(call, Some(Ok(ref env)) if matches!(&env.call, Call::CallModel { .. })),
                "The lead did not call the delegation tool"
            );
            finish_turn(&mut e.state, answer, Turn::default(), Some(dir.path()))?;
            if let Some(p) = e.state.requests.iter().find(|p| !p.approved) {
                ensure!(matches!(&p.call.call, Call::CallModel { model, assignment }
                    if model == worker && !assignment.trim().is_empty()) && p.preview.contains(worker),
                    "Expected a one-time approval for the named cloud helper");
                ensure!(e.state.thread.helper_runs.is_empty(), "Cloud helper started before approval");
                e.command(&format!("/approve {} once", p.id), false)?;
                approved = true;
            }
            e.dispatch_ready(false)?;
            if let Some(job) = e.jobs.started.take() {
                e.finish_job(job.await?);
                let receipt = e
                    .state
                    .thread
                    .helper_runs
                    .last()
                    .context("missing helper receipt")?;
                ensure!(
                    approved && receipt.model == worker && receipt.status == HelperStatus::Completed,
                    "The named worker did not finish"
                );
                let returned = &e
                    .state
                    .queue
                    .front()
                    .context("missing lead continuation")?
                    .text;
                ensure!(
                    returned.contains("main(") && returned.to_lowercase().contains("hello"),
                    "No hello-world source returned to the lead"
                );
                return Ok(());
            }
        }
        bail!("The lead did not dispatch the named helper");
    }
}
