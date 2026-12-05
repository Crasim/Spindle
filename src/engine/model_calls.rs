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

pub(super) fn handoff_requested(text: &str) -> bool {
    let text = text.trim().to_ascii_lowercase();
    let directive = ["can you ", "could you ", "would you ", "i want you to "].iter()
        .find_map(|prefix| text.strip_prefix(prefix)).unwrap_or(&text);
    let directive = directive.strip_prefix("please ").unwrap_or(directive);
    ["spawn ", "ask ", "call ", "use ", "delegate ", "have ", "launch "].iter().any(|v| directive.starts_with(v))
        && ["subagent", "sub-agent", "sub agent", "swarm"].iter().any(|word| directive.contains(word))
}

/// Bind friendly names before trust evaluation and approval. Dispatch still verifies each
/// bound ID against the live catalog, so a removed or hidden route cannot be substituted.
pub(super) fn bind_names(state: &State, call: &mut Call) -> Result<()> {
    let Call::CallModel { model, assignment, workers, .. } = call else { return Ok(()) };
    if assignment.trim().is_empty() { return Ok(()) }
    if workers.len() > 1 && let Some((_, target)) = assignment.to_ascii_lowercase().split_once("your role:")
        && workers.iter().any(|w| target.trim_start().starts_with(&w.role.trim().to_ascii_lowercase())) {
        bail!("The shared brief assigns one worker's role to the entire swarm. Put the overall user request in assignment, and put each worker's instructions, files and prerequisites on its own workers entry.");
    }
    let mut catalog: Vec<_> = state.providers.iter().flat_map(|provider|
        provider.models.iter().map(|tag| format!("@{}/{tag}", provider.id))).collect();
    if state.preferences.ollama_on && let Some((base, models)) = &state.ollama_catalog
        && base == &crate::ollama::endpoint() {
        catalog.extend_from_slice(models);
    }
    catalog.retain(|id| !state.hidden_models.contains(id));
    catalog.sort_unstable();
    catalog.dedup();
    let bind = |name: &mut String| -> Result<()> {
        if name.is_empty() || name.starts_with('@') || catalog.contains(name) || state.hidden_models.contains(name) { return Ok(()) }
        let mut matches = catalog.iter().filter(|id| route(id).1.eq_ignore_ascii_case(name)
            || state.model_label(id).eq_ignore_ascii_case(name));
        if let Some(id) = matches.next() {
            ensure!(matches.next().is_none(), "Several connections offer {name}. Use call_model discovery and choose by provider.");
            *name = id.clone();
        }
        Ok(())
    };
    bind(model)?;
    for worker in workers {
        if worker.model.is_empty() { worker.model.clone_from(model); }
        else { bind(&mut worker.model)?; }
        ensure!(!worker.model.is_empty(), "Set a shared model or give each role a connected model.");
    }
    Ok(())
}

fn ceiling(state: &State, chat: u64) -> Option<crate::trust::Level> {
    let project = state.thread_data(chat)?.0.project.as_deref()?;
    let id = state.preferences.project_trust.get(project)?.at_most.as_deref()?;
    Some(crate::trust::find(&state.preferences.trust_levels, id))
}

pub(super) fn project_allows(state: &State, chat: u64) -> bool {
    ceiling(state, chat).is_none_or(|cap| cap.get(Capability::CallModel) != Permit::Deny)
}

pub(crate) fn run_level(state: &State, chat: u64, caller: &str, helper: &str, requested: Option<&str>, parent_model: Option<&str>) -> Result<(String, bool)> {
    let project = state.thread_data(chat).and_then(|(thread, _)| thread.project.as_deref());
    let (parent, _) = crate::trust::for_actor(state, caller, chat, project, parent_model);
    let (worker, _) = crate::trust::effective(state, helper, chat, project);
    let Some(id) = requested else {
        return Ok((if parent.rank() <= worker.rank() { parent.name } else { worker.name }, false));
    };
    let level = crate::trust::all(&state.preferences.trust_levels).into_iter()
        .find(|l| l.id.eq_ignore_ascii_case(id)).context("Unknown requested helper trust level")?;
    let exceeds = |other: &crate::trust::Level| level.rank() > other.rank()
        || Capability::ALL.iter().any(|&c| level.get(c) > other.get(c));
    ensure!(!ceiling(state, chat).is_some_and(|cap| exceeds(&cap)), "The requested helper trust exceeds this project's limit");
    let elevation = exceeds(&parent) || exceeds(&worker);
    Ok((level.name, elevation))
}

/// Only offer a saved model setting when changing it can actually unblock this chat.
pub(super) fn model_raise(state: &State, chat: u64, model: &str, current: &crate::trust::Level) -> Option<String> {
    let (thread, _) = state.thread_data(chat)?;
    if thread.trust_bump.as_ref().is_some_and(|b| b.model == model && b.question.is_none()) {
        return None;
    }
    let levels = &state.preferences.trust_levels;
    let own = crate::trust::find(levels, &crate::trust::model_level(state, model));
    let medium = crate::trust::find(levels, "medium");
    (current.rank().max(own.rank()) < medium.rank()
        && medium.get(Capability::CallModel) != Permit::Deny && project_allows(state, chat))
        .then_some(medium.id)
}

pub(crate) struct Completion {
    id: String,
    name: String,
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
                    (HelperStatus::NeedsLead, text.clone())
                }
                Ok(text) => (HelperStatus::Completed, text.clone()),
                Err(e) => (HelperStatus::Failed, e.to_string()),
            }
        };
        engine
            .state
            .finish_helper(&self.id, status, summary, automation::now());
        self.answer
            .map(|a| format!("Helper {} ({}) returned:\n{}", self.name, engine.state.model_label(&self.model), helper_activity::public_result(&a)))
    }
}

impl Engine {
    pub(super) fn start_model_call(&mut self, p: &Pending) -> Result<()> {
        let Call::CallModel { model, assignment, trust, workers } = &p.call.call else {
            unreachable!()
        };
        let project = self
            .state
            .thread_data(p.chat)
            .and_then(|(t, _)| t.project.as_deref());
        let parent = crate::trust::parent_at(&self.state, p.chat, p.permission_row);
        let (level, _) = crate::trust::for_actor(&self.state, &p.model, p.chat, project, parent);
        ensure!(
            project_allows(&self.state, p.chat)
                && (level.get(Capability::CallModel) != Permit::Deny
                    || (p.delegation_exception() && p.allowed_once_by_user())),
            "Delegation is no longer authorized for this chat."
        );
        ensure!(
            !self.state.bobbins.runs.contains_key(&p.chat),
            "This Bobbin has its own model scope"
        );
        let available = |id: &String| !self.state.hidden_models.contains(id);
        if !workers.is_empty() {
            ensure!(trust.is_none(), "A swarm starts with inherited access. Request elevation separately for a specific helper and assignment.");
            ensure!(!assignment.trim().is_empty() && assignment.len() <= 9000, "Give the swarm a brief of up to 9000 bytes");
            ensure!(workers.iter().all(|w| available(&w.model)), "A swarm member is hidden");
            let roster = swarm::members(workers, &self.models)?;
            continue_tool(&mut self.state, p, assignment.clone(), false);
            let id = self.state.serial;
            let task = self.state.queue.iter_mut().find(|q| q.id == id).context("Could not queue the swarm")?;
            task.mode = Mode::Swarm(roster);
            record_outcome(&mut self.state, p.id, "Queued swarm", true);
            set_tool_note(&mut self.state, p.chat, p.call.call.summary(), "Queued swarm");
            return Ok(());
        }
        let listing = || {
            let filter = model.to_lowercase();
            let words = filter
                .split(|c: char| !c.is_alphanumeric())
                .filter(|s| !s.is_empty())
                .collect::<Vec<_>>();
            let connected: Vec<_> = self
                .models
                .iter()
                .filter(|id| available(id))
                .map(String::as_str)
                .collect();
            if connected.is_empty() {
                return "There are no visible connected helper models. A provider with a visible model is needed to delegate.".into();
            }
            let names: Vec<_> = connected.iter().copied().filter(|id| {
                let label = self.state.model_label(id).to_lowercase();
                id.eq_ignore_ascii_case(model) || words.iter().all(|word| label.contains(word))
            }).collect();
            let (notice, names) = if names.is_empty() {
                let alternatives: Vec<_> = connected.into_iter().filter(|id| {
                    let label = self.state.model_label(id).to_lowercase();
                    words.iter().any(|word| word.chars().any(char::is_alphabetic)
                        && label.split(|c: char| !c.is_alphanumeric()).any(|part| part == *word))
                }).collect();
                if alternatives.is_empty() {
                    return "No matching helper models. Use call_model with empty arguments to see connected alternatives.".into();
                }
                ("No exact filter match. Offer the user matching alternatives by name.", alternatives)
            } else {
                ("Use the model name or route below. Reuse one model for multiple roles. Spindle assigns agent IDs on launch.", names)
            };
            format!("{notice}\nConnected helper IDs:\n{}", names.join("\n"))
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
        let (run_level, elevation) = run_level(&self.state, p.chat, &p.model, model, trust.as_deref(), parent)?;
        self.state
            .automation
            .select(model, &[], &[], automation::now())
            .map_err(|limit| anyhow::anyhow!(limit.reason))?;
        ensure!(!elevation || p.allowed_once_by_user(), "Elevating helper trust requires your approval for this run");
        let mut messages = enhancement::worker_messages(assignment, self.state.preferences.over_18);
        let quoted_level = serde_json::to_string(&run_level)?;
        messages[0].content.push_str(&format!(" Your trust ceiling for this assignment is {quoted_level}. Return any action needing more access to the lead for user approval."));
        let id = self.state.start_helper_from(p.chat, p.id, &p.model, model, assignment, run_level)?;
        let runs = &self.state.thread_data(p.chat).context("Helper conversation unavailable")?.0.helper_runs;
        let name = crate::state::HelperRun::names(runs)[id.as_str()].clone();
        self.state.automation.debit(model);
        let mut api = self.api.clone();
        api.1 = Some(helper_activity::preview(&mut self.state, &id, None));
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
                let text = helper_activity::public_text(&text);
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
                    name,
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
        e.command(&format!("/trust model {lead} low"), false)?;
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
                ensure!(p.delegation_exception() && p.raise.as_deref() == Some("medium"),
                    "Expected in-chat permission choices at Low trust");
                if let Call::CallModel { model, assignment, .. } = &p.call.call
                    && !assignment.trim().is_empty() {
                    ensure!(model == worker && p.preview.contains(worker),
                        "Expected approval for the named cloud helper");
                    approved = true;
                }
                ensure!(e.state.thread.helper_runs.is_empty(), "Cloud helper started before approval");
                e.command(&format!("/approve {} once", p.id), false)?;
                ensure!(crate::trust::model_level(&e.state, lead) == "low", "One-time approval changed model trust");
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
