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
        && ["subagent", "sub-agent", "sub agent", "swarm", "codex cli", "claude code", "claude cli"].iter().any(|word| directive.contains(word))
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
        if let Some(cli) = cli_helpers::Cli::ALL.into_iter().find(|c| state.cli_helpers.contains(c.id())
            && (c.label().eq_ignore_ascii_case(name) || (*c == cli_helpers::Cli::Claude && name.eq_ignore_ascii_case("Claude CLI")))) {
            *name = cli.id().into();
            return Ok(());
        }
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

pub(super) fn ceiling(state: &State, chat: u64) -> Option<crate::trust::Level> {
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
    chat: u64,
    shared_input: Option<String>,
    id: String,
    name: String,
    model: String,
    usage: Observation,
    answer: Result<String>,
    work_log: Vec<String>,
    reported_model: Option<String>,
}

impl Completion {
    pub(crate) fn finish(self, engine: &mut Engine) -> Result<String> {
        super::record_chat_usage(&mut engine.state, &self.model, &self.usage,Some(self.chat));
        if let Ok(t) = engine.state.thread_mut(self.chat)
            && let Some(run) = t.helper_runs.iter_mut().find(|r| r.id == self.id) {
            if let Some(input) = self.shared_input { run.assignment = input; }
            run.work_log = self.work_log;
            run.reported_model = self.reported_model;
        }
        let (status, summary) = if engine.jobs.cancel.load(Ordering::Relaxed) {
            (HelperStatus::Stopped, "Stopped by user".to_owned())
        } else {
            match &self.answer {
                Ok(text) if crate::state::HelperRun::blocked_reply(text) => {
                    (HelperStatus::NeedsLead, text.clone())
                }
                Ok(text) => (HelperStatus::Completed, text.clone()),
                Err(e) => (HelperStatus::Failed, e.to_string()),
            }
        };
        engine
            .state
            .finish_helper(&self.id, status, summary, automation::now());
        let files = engine.state.thread_data(self.chat).and_then(|(t,_)| t.helper_runs.iter().find(|r| r.id == self.id).map(|r| helper_session::inventory(t,r))).unwrap_or_default();
        self.answer.map(|a| format!("Helper {} ({}) · {}. Available files: {}. Follow up with this helper by name.\n{}", self.name, engine.state.model_label(&self.model), status.label(), files.join(", "), helper_activity::public_result(&a)))
    }
}

impl Engine {
    pub(super) fn start_model_call(&mut self, p: &Pending) -> Result<()> {
        let Call::CallModel { model, cli_model, assignment, trust, workers, helper, source, accept, resume } = &p.call.call else {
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
        let (thread, _) = self.state.thread_data(p.chat).context("Conversation unavailable")?;
        let target = helper.as_deref().map(|id| helper_session::lookup(thread, id, None)).transpose()?;
        if let Some(run) = target {
            ensure!(model == &run.model, "The helper's model changed. Inspect this chat's helpers again.");
            ensure!((accept.is_none() && !*resume) || helper.as_deref() == Some(run.id.as_str()), "A newer reply arrived. Review it before accepting or resuming.");
            if let Some(evidence) = accept {
                let evidence = evidence.trim();
                ensure!(!evidence.is_empty() && evidence.len() <= 4000, "Record what was checked and the observed result.");
                ensure!(run.status == HelperStatus::Completed && !run.needs_lead(), "Resolve this helper's outstanding work before accepting it.");
                if let Some(member) = &run.swarm {
                    for path in &member.files { swarm::retained_file(thread, run, path)?; }
                }
                let id = run.id.clone();
                let entry = self.state.thread_mut(p.chat)?.helper_runs.iter_mut().find(|r| r.id == id).context("Missing helper reply")?;
                ensure!(entry.verification.as_deref().is_none_or(|v| v == evidence), "This reply already has a recorded review. Send a follow-up to reopen it.");
                entry.verification = Some(evidence.into());
                self.state.note_thread_update(p.chat);
                crate::sync::live::want(&mut self.state, crate::sync::adapter::Want::Send);
                self.helper_result(p, "Accepted by lead", format!("Recorded verification: {evidence}"));
                return Ok(());
            }
            if *resume {
                let member = run.swarm.as_ref().context("This helper has no waiting swarm")?;
                let group = member.id.clone();
                let waiting = thread.waiting_swarms.get(&group).context("This swarm has no waiting roles")?;
                ensure!(waiting.blocked_role == member.role && run.status == HelperStatus::Completed && !run.needs_lead(), "Message the blocked helper and resolve its request before resuming.");
                ensure!(waiting.workers.iter().filter(|w| w.answer.is_none()).all(|w| self.models.contains(&w.model) && available(&w.model)), "A waiting helper model is no longer available.");
                let answer = helper_session::evidence(thread, run);
                swarm::require_files(&member.files, &answer)?;
                let mut waiting = self.state.thread_mut(p.chat)?.waiting_swarms.remove(&group).unwrap();
                if let Some(worker) = waiting.workers.iter_mut().find(|w| w.role == waiting.blocked_role) { worker.answer = Some(answer); }
                self.helper_result(p, "Resumed swarm", waiting.brief);
                let task = self.state.queue.iter_mut().find(|q| q.id == self.state.serial).context("Missing resumed swarm task")?;
                task.chain.clear();
                task.mode = Mode::Swarm(waiting.workers);
                return Ok(());
            }
            if assignment.trim().is_empty() {
                let files = helper_session::inventory(thread, run);
                let mut detail = format!("{} · {}\nAvailable files: {}\n{}", run.status_label(), run.model, files.join(", "), helper_activity::public_result(&run.result));
                if let Some(path) = files.first() {
                    let names = crate::state::HelperRun::names(&thread.helper_runs);
                    let example = crate::tools::Call::SaveHelperFile {
                        role: names[run.conversation_id()].clone(), path: path.clone(), destination: None,
                    };
                    detail.push_str(&format!("\n\nThese files are attached to this helper reply. To stage a missing file, use {}. Set destination to the full relative path in the user's chosen folder. Then build or test the staged files. Send any failure to the same helper.", crate::tools::taught(&example)));
                }
                self.helper_result(p, "Inspected helper", detail);
                return Ok(());
            }
            ensure!(run.status != HelperStatus::Running, "This helper is still generating its reply. Continue other work until it returns.");
        }
        if !workers.is_empty() {
            ensure!(trust.is_none(), "A swarm starts with inherited access. Request elevation separately for a specific helper and assignment.");
            ensure!(!assignment.trim().is_empty() && assignment.len() <= 9000, "Give the swarm a brief of up to 9000 bytes");
            ensure!(workers.iter().all(|w| available(&w.model)), "A swarm member is hidden");
            let roster = swarm::members(workers, &self.models)?;
            continue_tool(&mut self.state, p, assignment.clone(), false);
            let id = self.state.serial;
            let task = self.state.queue.iter_mut().find(|q| q.id == id).context("Could not queue the swarm")?;
            task.chain.clear();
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
                .chain(self.state.cli_helpers.iter().map(String::as_str))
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
            let mut listing = format!("{notice}\nConnected helper IDs:\n{}", names.join("\n"));
            for cli in names.into_iter().filter_map(cli_helpers::Cli::from_id) {
                listing.push_str(&cli_helpers::models::describe(cli));
            }
            listing
        };
        if assignment.trim().is_empty() {
            let text = format!("{}{}", listing(), helper_session::directory(thread, None));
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
        let cli = cli_helpers::Cli::from_id(model);
        if let Some(cli) = cli {
            cli.check_access(&self.state, p.chat, &level, p.chat_read_only)?;
            ensure!(trust.is_none() && p.allowed_once_by_user(), "External CLI execution requires approval for this assignment.");
        }
        ensure!(
            cli.is_some() || self.models.iter().any(|id| id == model && available(id)),
            "Unknown or unavailable helper model '{model}'. Use the exact connected ID. {}",
            listing()
        );
        ensure!(
            assignment.len() <= 9000,
            "Keep the helper assignment under 9000 bytes."
        );
        let (run_level, elevation) = if cli.is_some() { (level.name.clone(), false) }
            else { run_level(&self.state, p.chat, &p.model, model, trust.as_deref(), parent)? };
        ensure!(!elevation || p.allowed_once_by_user(), "Elevating helper trust requires your approval for this run");
        let prior = target.map(|r| (r.conversation_id().to_owned(), r.name.clone(), r.glyph(), r.swarm.clone()));
        let history: Vec<_> = target.into_iter().flat_map(|r| helper_session::transcript(thread, r.conversation_id()))
            .map(|r| (r.assignment.clone(), helper_activity::public_text(&r.result))).collect();
        let shared = source.as_deref().map(|id| helper_session::lookup(thread, id, None).map(|r| helper_session::evidence(thread,r))).transpose()?;
        let dynamic_task = thread.project_lead;
        self.state.automation.select(model, &[], &[], automation::now()).map_err(|limit| anyhow::anyhow!(limit.reason))?;
        let mut messages = if cli.is_some() {
            enhancement::helper_brief(assignment, self.state.preferences.over_18,
                "You are an external coding helper for Spindle. Use the tools your CLI provides in the temporary workspace for this assignment. State what you actually checked. The lead can supply additional source or run project-specific checks.")
        } else {
            enhancement::worker_messages(assignment, self.state.preferences.over_18)
        };
        messages[0].content.push_str(" When blocked, start with NEEDS_LEAD: followed by the exact missing input or check. Otherwise begin with your result. For new or corrected files return the full contents in fenced blocks with filename=RELATIVE_PATH on each opening fence. The lead stages and tests the files and can send further messages.");
        if dynamic_task {
            messages[0].content.push_str(" This is a focused project task. Keep working notes here. Give the coordinator a brief result with decisions, relevant paths, checks, blockers and the next step if unfinished. Omit repeated history and raw logs. Include all required deliverables.");
        }
        let quoted_level = serde_json::to_string(&run_level)?;
        messages[0].content.push_str(&format!(" Your trust ceiling for this assignment is {quoted_level}. Return any action needing more access to the lead for user approval."));
        let charge = if let Some(run) = run_limits::pending_id(&self.state, p) {
            let input = run_limits::estimate(&messages, None);
            Some(run_limits::reserve(&mut self.state, run, 1, input, automation::now())?)
        } else { None };
        let id = self.state.start_helper_from(p.chat, p.id, &p.model, model, assignment, run_level)?;
        let cli_model = cli.map(|_| cli_model.as_deref().unwrap_or("default").to_owned());
        if cli_model.is_some() {
            self.state.thread_mut(p.chat)?.helper_runs.last_mut().unwrap().cli_model = cli_model.clone();
        }
        if let Some((conversation, name, badge, member)) = prior {
            let receipt = self.state.thread_mut(p.chat)?.helper_runs.last_mut().unwrap();
            receipt.conversation = Some(conversation);
            receipt.name = name;
            receipt.badge = Some(badge);
            receipt.swarm = member;
        }
        let runs = &self.state.thread_data(p.chat).context("Helper conversation unavailable")?.0.helper_runs;
        let name = crate::state::HelperRun::names(runs)[runs.last().unwrap().conversation_id()].clone();
        let window = self.model_window(model);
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
            privacy: crate::privacy::for_chat(&self.state,p.chat,&model),
            run: charge,
            tuning: self.state.tuning.get(&model).cloned().unwrap_or_default(),
            ..Default::default()
        };
        self.jobs.track_tool(p);
        self.jobs.cancel = Arc::new(AtomicBool::new(false));
        let cancel = self.jobs.cancel.clone();
        let pending = Box::new(p.clone());
        let p_chat = p.chat;
        self.jobs.started = Some(tokio::spawn(async move {
            let mut work_log = vec![];
            let mut reported_model = None;
            let inference = async {
                let messages = if history.is_empty() && shared.is_none() { messages } else {
                    helper_session::replay(messages, &history, shared.as_deref(), window.await.unwrap_or(Ollama::DEFAULT_CONTEXT))
                };
                let shared_input = shared.and_then(|_| messages.last().map(|m| m.content.clone()));
                let mut usage = usage;
                if let Some(charge) = &mut usage.run
                    && let Err(e) = charge.include_replay(run_limits::estimate(&messages, provider.as_ref())) {
                    return (usage, Err(e), shared_input);
                }
                let (usage, answer) = if let Some(cli) = cli {
                    let privacy = usage.privacy.clone();
                    let input = match privacy.reviewed_input(&messages,&model).await {
                        Ok(safe) => safe,
                        Err(e) => return (usage, Err(e), shared_input),
                    };
                    let messages = match input.messages(&messages) {
                        Ok(safe) => safe,
                        Err(e) => return (usage, Err(e), shared_input),
                    };
                    let mut api = api.clone();
                    let preview = privacy.preview(&mut api);
                    let call = cli_helpers::run(cli, cli_model.as_deref(), &messages, &api, &mut usage, &mut work_log, &mut reported_model);
                    let answer = preview.run(run_limits::until_deadline(charge, call)).await;
                    if let Some(charge) = &mut usage.run && let Ok(text) = &answer {
                        charge.fallback_output = (text.len() as u64).div_ceil(crate::generation::TEXT_BYTES_PER_TOKEN);
                    }
                    if privacy.replies {
                        for line in &mut work_log {
                            if let std::borrow::Cow::Owned(safe) = privacy.clean(line) { *line = safe; }
                        }
                    }
                    (usage, privacy.reply(answer))
                } else {
                    model_reply(&api, &model, provider.as_ref(), &messages, threshold, usage).await
                };
                (usage, answer, shared_input)
            };
            let stopped = async {
                while !cancel.load(Ordering::Relaxed) {
                    tokio::time::sleep(Duration::from_millis(200)).await;
                }
            };
            let (usage, answer, shared_input) = tokio::select! {
                answer = inference => answer,
                _ = stopped => (Observation::default(), Err(anyhow::anyhow!("Helper stopped")), None),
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
                    chat: p_chat,
                    shared_input,
                    work_log,
                    reported_model,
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

    fn helper_result(&mut self, p: &Pending, status: &str, detail: String) {
        let summary = tool_summary(&self.state, p.chat, &p.call.call);
        record_outcome(&mut self.state, p.id, status, true);
        set_tool_note(&mut self.state, p.chat, summary, status);
        continue_tool(&mut self.state, p, detail, false);
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn cli_followups_inherit_change_and_recover_legacy_defaults() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(dir.path());
        let chat = engine.state.chat_id;
        let id = engine.state.start_helper_from(chat, 1, "lead", "@cli/claude", "Review", "medium".into())?;
        for (previous, explicit, expected) in [
            (None, None, "default"), (Some("haiku"), None, "haiku"), (Some("sonnet"), Some("opus"), "opus"),
        ] {
            engine.state.thread.helper_runs.last_mut().unwrap().cli_model = previous.map(String::from);
            let mut call: Call = serde_json::from_value(serde_json::json!({"tool":"call_model","args":{
                "helper":id, "assignment":"Review the failed check", "cli_model":explicit
            }}))?;
            helper_session::bind(&engine.state, chat, &mut call)?;
            cli_helpers::models::bind(&engine.state, chat, &mut call)?;
            assert!(matches!(call, Call::CallModel { cli_model:Some(ref actual), .. } if actual == expected));
        }
        for args in [serde_json::json!({"model":"@cli/claude","cli_model":"haiku"}),
                     serde_json::json!({"model":"@another/model","assignment":"Review","cli_model":"opus"})] {
            let mut call: Call = serde_json::from_value(serde_json::json!({"tool":"call_model","args":args}))?;
            assert!(cli_helpers::models::bind(&engine.state, chat, &mut call).is_err());
        }
        Ok(())
    }

    #[tokio::test]
    async fn external_cli_requires_one_time_approval_and_rechecks_device_opt_in() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(dir.path());
        let cli = cli_helpers::Cli::Claude;
        engine.state.cli_helpers.insert(cli.id().into());
        engine.command("/trust model one medium", false)?;
        engine.command("Ask Claude Code for a helper review", false)?;
        finish_turn(&mut engine.state, serde_json::json!({"name":"call_model","args":{"model":"Claude Code","cli_model":"Astra","assignment":"Review a function"}}).to_string(),
            Turn::default(), Some(dir.path()))?;
        let p = engine.state.requests.first().context("Missing launch approval")?.clone();
        assert!(!p.approved && p.preview.contains("temporary workspace"));
        assert!(p.preview.contains("Requested model: fable"));
        assert_eq!(p.risk, crate::policy::Risk::Native);
        assert_eq!(p.offered(&engine.state.preferences.approvals), vec![crate::policy::Level::Once]);
        assert!(engine.start_model_call(&p).is_err());
        assert!(engine.jobs.started.is_none());
        let mut p = p;
        p.approved = true;
        p.reason = "Allowed once by you".into();
        engine.command(r#"/cli-helper ["@cli/claude",false]"#, false)?;
        assert!(engine.state.requests.is_empty());
        assert!(engine.start_model_call(&p).unwrap_err().to_string().contains("Enable"));
        assert!(engine.state.thread.helper_runs.is_empty());
        Ok(())
    }

    #[tokio::test]
    #[ignore = "uses the real signed-in Codex CLI on the execution device"]
    async fn signed_in_codex_returns_file_and_work_log_to_original_chat() -> Result<()> {
        let choice = std::env::var("SPINDLE_TEST_CODEX_CLI_MODEL").ok();
        check_signed_in_cli_handoff(cli_helpers::Cli::Codex, choice.as_deref()).await
    }

    #[tokio::test]
    #[ignore = "uses the real signed-in Claude Code CLI on the execution device"]
    async fn signed_in_claude_returns_file_and_model_to_original_chat() -> Result<()> {
        check_signed_in_cli_handoff(cli_helpers::Cli::Claude, Some("haiku")).await
    }

    async fn check_signed_in_cli_handoff(cli: cli_helpers::Cli, choice: Option<&str>) -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut engine = super::super::tests::fixture(dir.path());
        engine.command(&format!("/cli-helper {}", serde_json::json!([cli.id(), true])), false)?;
        engine.command("/trust model one medium", false)?;
        engine.command(&format!("Ask {} to implement a tiny Rust function", cli.label()), false)?;
        let assignment = "Write answer.rs defining pub fn answer() -> u8 { 42 }. Use your local tools to create or check the file. Return its full contents with filename=answer.rs on the opening fence.";
        let call = serde_json::json!({"name":"call_model","args":{"model":cli.id(),"cli_model":choice,"assignment":assignment}});
        finish_turn(&mut engine.state, call.to_string(), Turn::default(), Some(dir.path()))?;
        let id = engine.state.requests.first().context("Expected approval")?.id;
        engine.command(&format!("/approve {id} once"), false)?;
        let done = engine.jobs.started.take().context("Missing CLI job")?.await?;
        let origin = engine.state.chat_id;
        engine.state.switch_chat(None)?;
        engine.finish_job(done);
        let thread = engine.state.thread_data(origin).unwrap().0;
        let run = thread.helper_runs.last().context("Missing CLI receipt")?;
        // A CLI whose sandbox forbids compilation can still deliver source and request a lead check.
        ensure!(matches!(run.status, HelperStatus::Completed | HelperStatus::NeedsLead), "{}", run.result);
        ensure!(!run.work_log.is_empty(), "Missing CLI activity");
        ensure!(run.cli_model.is_some(), "Missing CLI model selection");
        if let Some(choice) = choice { ensure!(run.cli_model.as_deref() == Some(choice), "CLI selection changed"); }
        if cli == cli_helpers::Cli::Claude {
            let model = run.reported_model.as_deref().context("No Claude model in the returned activity")?;
            ensure!(model.contains("haiku"), "Expected a Haiku response, got {model}");
            println!("{} reported {model}; {} public work-log entries", cli.label(), run.work_log.len());
        }
        ensure!(helper_session::inventory(thread, run).iter().any(|f| f == "answer.rs"), "Missing returned source: {}", run.result);
        let name = crate::state::HelperRun::names(&thread.helper_runs)[run.conversation_id()].clone();
        let returned = swarm::resolve_file(&engine.state, origin, &name, "answer.rs", None)?;
        ensure!(matches!(returned, Call::Create { ref content, .. } if content.contains("fn answer") && content.contains("42")), "Returned source could not be staged");
        assert!(engine.state.thread.helper_runs.is_empty());
        assert!(engine.state.queue.iter().any(|t| t.origin == Some(origin) && t.text.contains("answer.rs")));
        Ok(())
    }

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
