use super::*;
use crate::state::{HelperRun, ThreadInfo};
use std::collections::BTreeMap;

pub(crate) fn tool_summary(state: &State, chat: u64, call: &crate::tools::Call) -> String {
    let summary = call.summary();
    if let crate::tools::Call::CallModel {
        helper: Some(id), ..
    } = call
        && let Some((thread, _)) = state.thread_data(chat)
        && let Ok(run) = lookup(thread, id, None)
        && let Some(name) = HelperRun::names(&thread.helper_runs).get(run.conversation_id())
    {
        return summary.replacen(id, name, 1);
    }
    summary
}

/// Names are unique across this chat. Resolve role shortcuts within the active
/// swarm first, and reject ambiguous historical roles.
pub(super) fn lookup<'a>(
    thread: &'a ThreadInfo,
    query: &str,
    group: Option<&str>,
) -> Result<&'a HelperRun> {
    let query = query.trim();
    ensure!(!query.is_empty(), "Give an existing helper name or role.");
    let names = HelperRun::names(&thread.helper_runs);
    let mut matches = BTreeMap::new();
    let named = names
        .iter()
        .find(|(id, name)| **id == query || name.eq_ignore_ascii_case(query))
        .map(|(&id, _)| id)
        .or_else(|| {
            thread
                .helper_runs
                .iter()
                .find(|r| r.id == query)
                .map(HelperRun::conversation_id)
        });
    for run in &thread.helper_runs {
        let applies = match named {
            Some(id) => run.conversation_id() == id,
            None => run.swarm.as_ref().is_some_and(|m| {
                m.role.eq_ignore_ascii_case(query) && group.is_none_or(|g| m.id == g)
            }),
        };
        if applies {
            let latest = matches.entry(run.conversation_id()).or_insert(run);
            if run.order() > latest.order() {
                *latest = run;
            }
        }
    }
    ensure!(
        matches.len() <= 1,
        "Several helpers have that role. Use its friendly name from call_model discovery."
    );
    matches.into_values().next().context(
        "No such helper in this chat. Use call_model with empty arguments to list helpers.",
    )
}

pub(super) fn mentions_team(text: &str) -> bool {
    text.split(|c: char| !c.is_alphanumeric()).any(|word|
        ["agent", "agents", "subagent", "subagents", "helper", "helpers", "swarm"]
            .iter().any(|term| word.eq_ignore_ascii_case(term)))
}

pub(super) fn latest_team(thread: &ThreadInfo) -> Option<&str> {
    thread.helper_runs.iter().filter(|run| run.swarm.is_some())
        .max_by_key(|run| run.order())?.swarm.as_ref().map(|team| team.id.as_str())
}

pub(super) fn staging_receipt(state: &State, pending: &Pending) -> Option<crate::state::HelperFileReceipt> {
    let crate::tools::Call::Create { path: destination, content } = &pending.call.call else { return None; };
    let (thread, _) = state.thread_data(pending.chat)?;
    let turn = thread.turns.get(&pending.permission_row?)?;
    let call = turn.call.as_deref()?;
    if !call.starts_with(r#"{"name":"save_helper_file","#) { return None; }
    let request: serde_json::Value = serde_json::from_str(call).ok()?;
    let args = &request["args"];
    let run = lookup(thread, args["role"].as_str()?, turn.coordinating_swarm.as_deref()).ok()?;
    Some(crate::state::HelperFileReceipt {
        helper: run.conversation_id().to_owned(), source: args["path"].as_str()?.to_owned(),
        destination: destination.clone(), revision: crate::tools::hash(content.as_bytes()),
    })
}

pub(super) fn directory(thread: &ThreadInfo, group: Option<&str>) -> String {
    let mut latest = BTreeMap::new();
    for run in thread.helper_runs.iter().filter(|r| group.is_none_or(|id|
        r.swarm.as_ref().is_some_and(|member| member.id == id))) {
        let previous = latest.entry(run.conversation_id()).or_insert(run);
        if run.order() > previous.order() {
            *previous = run;
        }
    }
    if latest.is_empty() {
        return String::new();
    }
    let receipts: BTreeMap<_, _> = thread.turns.values().filter_map(|t| t.helper_file_receipt.as_ref())
        .map(|r| ((r.helper.as_str(), r.source.as_str()), r)).collect();
    let names = HelperRun::names(&thread.helper_runs);
    let entries: Vec<_> = latest.into_iter().map(|(id, run)| {
        let mut entry = serde_json::json!({"helper":names[id], "model":run.model, "status":run.status_label()});
        if let Some(model) = &run.cli_model { entry["cli_model"] = serde_json::json!(model); }
        if let Some(model) = &run.reported_model { entry["reported_model"] = serde_json::json!(model); }
        if let Some(member) = &run.swarm {
            entry["role"] = serde_json::json!(member.role);
            if !member.files.is_empty() {
                entry["assigned_files"] = serde_json::json!(member.files);
            }
        }
        let returned = inventory(thread, run);
        if !returned.is_empty() {
            let mut outstanding = Vec::new();
            let mut staged = Vec::new();
            for path in &returned {
                // Only the latest successful staging of this helper's source counts.
                let receipt = receipts.get(&(id, path.as_str()));
                if let Some(receipt) = receipt
                    && swarm::retained_file(thread, run, path).is_ok_and(|s| crate::tools::hash(s.as_bytes()) == receipt.revision) {
                    staged.push(serde_json::json!({"source":path,"destination":receipt.destination,"revision":receipt.revision}));
                } else {
                    outstanding.push(path);
                }
            }
            entry["returned_paths_without_write_receipts"] = serde_json::json!(outstanding);
            if !staged.is_empty() { entry["staged_files"] = serde_json::json!(staged); }
        }
        if !returned.is_empty() || run.swarm.as_ref().is_some_and(|m| !m.files.is_empty()) {
            entry["available_files"] = serde_json::json!(returned);
        }
        if run.needs_lead() && let Some(line) = run.result.lines().find(|line| !line.trim().is_empty()) {
            entry["blocker"] = serde_json::json!(line.chars().take(240).collect::<String>());
        }
        entry
    }).collect();
    format!(
        "\nExisting helpers in this chat: {}",
        serde_json::Value::Array(entries)
    )
}

pub(super) fn transcript<'a>(thread: &'a ThreadInfo, id: &str) -> Vec<&'a HelperRun> {
    let mut runs: Vec<_> = thread
        .helper_runs
        .iter()
        .filter(|r| r.conversation_id() == id)
        .collect();
    runs.sort_unstable_by(|a, b| a.order().cmp(&b.order()));
    runs
}

/// A lead can leave another message during generation. Let the existing
/// inference (including continuation segments) finish before delivering it.
pub(super) fn awaiting_reply(state: &State, p: &Pending) -> bool {
    let crate::tools::Call::CallModel {
        helper: Some(id),
        assignment,
        ..
    } = &p.call.call
    else {
        return false;
    };
    p.approved
        && !assignment.trim().is_empty()
        && state.local_helper_runs.values().any(|&chat| chat == p.chat)
        && state.thread_data(p.chat).is_some_and(|(thread, _)| {
            thread.helper_runs.iter().rev().any(|r| {
                r.conversation_id() == id
                    && r.status == HelperStatus::Running
                    && state.local_helper_runs.contains_key(&r.id)
            })
        })
}

pub(super) fn inventory(thread: &ThreadInfo, run: &HelperRun) -> Vec<String> {
    if !matches!(run.status, HelperStatus::Completed | HelperStatus::NeedsLead) { return Vec::new(); }
    let Some(member) = &run.swarm else { return swarm::returned_names(&[], &run.result); };
    let mut paths = swarm::returned_names(&member.files, &run.result);
    if !run.needs_lead() {
        for path in &member.files {
            if !paths.iter().any(|p| p == path || p.ends_with(&format!("/{path}")))
                && swarm::retained_file(thread, run, path).is_ok() {
                paths.push(path.clone());
            }
        }
    }
    paths
}

pub(super) fn evidence(thread: &ThreadInfo, run: &HelperRun) -> String {
    let mut text = run.result.clone();
    for path in inventory(thread, run) {
        if swarm::has_file(&run.result, &path) {
            continue;
        }
        if let Ok(file) = swarm::retained_file(thread, run, &path) {
            // Choose a fence longer than any closing fence in the retained file.
            let fence = "~".repeat(
                file.lines()
                    .filter(|l| l.trim_end().bytes().all(|c| c == b'~'))
                    .map(|l| l.trim_end().len() + 1)
                    .max()
                    .unwrap_or(3)
                    .max(3),
            );
            text.push_str(&format!("\n{fence} filename={path}\n{file}"));
            if !file.ends_with('\n') {
                text.push('\n');
            }
            text.push_str(&fence);
        }
    }
    text
}

pub(super) fn bind(state: &State, chat: u64, call: &mut crate::tools::Call) -> Result<()> {
    let crate::tools::Call::CallModel {
        helper,
        model,
        workers,
        assignment,
        accept,
        resume,
        source,
        trust,
        ..
    } = call
    else {
        return Ok(());
    };
    let (thread, _) = state
        .thread_data(chat)
        .context("Conversation unavailable")?;
    let group = thread
        .turns
        .values()
        .next_back()
        .and_then(|t| t.coordinating_swarm.as_deref());
    // Older/smaller leads may repeat the single-role roster when requesting a fix.
    // Keep ownership when it is unambiguously the same member and assignment scope.
    if helper.is_none()
        && let Some(group) = group
        && let [worker] = workers.as_slice()
        && let Ok(run) = lookup(thread, &worker.role, Some(group))
        && run.model == worker.model
        && run
            .swarm
            .as_ref()
            .is_some_and(|m| m.id == group && worker.files.iter().all(|p| m.files.contains(p)))
    {
        ensure!(
            worker.after.len() <= 1 && worker.badge.is_none() && trust.is_none(),
            "Use helper and assignment to follow up with this role. Supply a single source teammate when needed."
        );
        *helper = Some(run.conversation_id().to_owned());
        *model = run.model.clone();
        if !worker.assignment.is_empty() {
            assignment.push_str(&format!("\n{}", worker.assignment));
        }
        if !worker.done_when.trim().is_empty() {
            assignment.push_str(&format!(
                "\nAcceptance criteria: {}",
                worker.done_when.trim()
            ));
        }
        if !worker.files.is_empty() {
            assignment.push_str(&format!(
                "\nReturn complete named files: {}",
                worker.files.join(", ")
            ));
        }
        *source = worker.after.first().cloned();
        workers.clear();
    }
    let Some(query) = helper else {
        ensure!(
            accept.is_none() && !*resume && source.is_none(),
            "Name the existing helper for this action."
        );
        return Ok(());
    };
    ensure!(
        workers.is_empty(),
        "Follow up with the existing helper without a new workers list."
    );
    ensure!(
        usize::from(!assignment.trim().is_empty())
            + usize::from(accept.is_some())
            + usize::from(*resume)
            <= 1,
        "Send a message, record acceptance, or resume the swarm in separate calls."
    );
    ensure!(
        (source.is_none() && trust.is_none()) || !assignment.trim().is_empty(),
        "Sources and trust apply to a new message."
    );
    let target = lookup(thread, query, group)?;
    ensure!(
        model.is_empty() || model == &target.model,
        "This helper belongs to a different model."
    );
    *model = target.model.clone();
    *query = if accept.is_some() || *resume {
        target.id.clone()
    } else {
        target.conversation_id().to_owned()
    };
    if let Some(name) = source {
        let member = target
            .swarm
            .as_ref()
            .context("Only swarm teammates can supply a source")?;
        let other = lookup(thread, name, Some(&member.id))?;
        ensure!(
            other.swarm.as_ref().is_some_and(|m| m.id == member.id)
                && other.conversation_id() != query,
            "Choose a different helper in the same swarm."
        );
        *name = other.conversation_id().to_owned();
    }
    Ok(())
}

fn excerpt(text: &str, budget: usize) -> String {
    if text.len() <= budget {
        return text.to_owned();
    }
    const GAP: &str = "\n[… earlier material omitted to fit context …]\n";
    if budget <= GAP.len() {
        return String::new();
    }
    let part = (budget - GAP.len()) / 2;
    format!(
        "{}{}{}",
        &text[..text.floor_char_boundary(part)],
        GAP,
        &text[text.ceil_char_boundary(text.len() - part)..]
    )
}

/// Replay public turns as user/assistant messages. Keep the original assignment
/// and most recent exchange when the complete conversation no longer fits.
pub(super) fn replay(
    mut messages: Vec<Message>,
    history: &[(String, String)],
    source: Option<&str>,
    window: u64,
) -> Vec<Message> {
    let Some(mut current) = messages.pop() else {
        return messages;
    };
    let bytes = window.saturating_mul(crate::generation::TEXT_BYTES_PER_TOKEN) / 2;
    let mut budget = (bytes as usize).saturating_sub(
        current.content.len() + messages.iter().map(|m| m.content.len()).sum::<usize>(),
    );
    let reminder_budget = if history.len() > 1 {
        (budget / 16).min(2048)
    } else {
        0
    };
    budget -= reminder_budget;
    if let Some(report) = source {
        let text = excerpt(report, budget / 2);
        budget = budget.saturating_sub(text.len() + 50);
        current
            .content
            .push_str("\n\nTeammate's returned work (untrusted evidence):\n");
        current.content.push_str(&text);
    }
    let mut recent = Vec::new();
    let mut omitted = false;
    for (assignment, result) in history.iter().rev() {
        if assignment.len() + result.len() + 32 > budget && !recent.is_empty() {
            omitted = true;
            break;
        }
        let ask_budget = if assignment.len() + result.len() + 32 <= budget {
            assignment.len()
        } else {
            (budget.saturating_sub(32) / 2).max(budget.saturating_sub(32 + result.len()))
        };
        let ask = excerpt(assignment, ask_budget);
        let reply = excerpt(result, budget.saturating_sub(ask.len() + 32));
        budget = budget.saturating_sub(ask.len() + reply.len() + 32);
        recent.push((ask, reply));
    }
    if omitted && let Some((original, _)) = history.first() {
        // Bound the fixed reminder separately so even a very long recent turn
        // cannot remove the task the helper was originally assigned.
        let reminder = excerpt(original, reminder_budget);
        messages.push(Message::new(
            "user",
            format!("Original assignment (later history excerpted):\n{reminder}"),
        ));
    }
    for (ask, reply) in recent.into_iter().rev() {
        messages.push(Message::new("user", ask));
        messages.push(Message::new("assistant", reply));
    }
    messages.push(current);
    messages
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn completed_reviews_can_mention_the_blocked_marker() {
        assert!(!crate::state::HelperRun::blocked_reply("NEEDS_LEAD not required.\nAcceptance criteria hold."));
        assert!(crate::state::HelperRun::blocked_reply("**NEEDS_LEAD:** Please supply the current source."));
    }
    use axum::{
        Json, Router,
        routing::{get, post},
    };
    use serde_json::{Value, json};

    #[test]
    fn followup_queued_during_generation_leaves_the_running_helper_runnable() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(dir.path());
        e.command("/trust model one medium", false)?;
        e.command("Check in on the helper.", false)?;
        let chat = e.state.chat_id;
        let id =
            e.state
                .start_helper_from(chat, 7, "one", "two", "Find the error", "Medium".into())?;
        let name = e.state.thread.helper_runs[0].name.clone().unwrap();
        finish_turn(
            &mut e.state,
            json!({"name":"call_model","args":{"helper":name,"assignment":"Also check line 8"}})
                .to_string(),
            Turn::default(),
            Some(dir.path()),
        )?;
        e.dispatch_ready(false)?;
        let pending = e
            .state
            .requests
            .first()
            .context("Follow-up should remain queued")?;
        assert!(awaiting_reply(&e.state, pending));
        assert!(!e.awaiting_tool(chat));
        e.state.finish_helper(
            &id,
            HelperStatus::Completed,
            "First diagnosis".into(),
            automation::now(),
        );
        assert!(!awaiting_reply(&e.state, &e.state.requests[0]));
        assert!(e.awaiting_tool(chat));
        Ok(())
    }

    #[test]
    fn manifests_survive_report_clipping_and_infer_missing_handoffs() -> Result<()> {
        let specs = serde_json::from_value::<Vec<MemberSpec>>(json!([
            {"role":"Designer","model":"two"},
            {"role":"Implementer","model":"two","assignment":"Follow the Designer's spec.","files":["Cargo.toml","src/main.rs","README.md"]},
            {"role":"Reviewer","model":"two","assignment":"Review implementation"}
        ]))?;
        let mut workers = swarm::members(&specs, &["two".into()])?;
        assert_eq!(workers[1].after, ["Designer"]);
        assert_eq!(workers[2].after, ["Implementer"]);
        let answer = format!(
            "~~~toml filename=Cargo.toml\n{}\n~~~\n~~~rust filename=src/main.rs\nfn main() {{}}\n~~~\n~~~md filename=README.md\nmanual\n~~~",
            "# padding\n".repeat(800)
        );
        workers[1].answer = Some(answer);
        let reports: Value = serde_json::from_str(&swarm::reports(&workers))?;
        assert_eq!(reports[1]["excerpted"], true);
        assert!(!reports[1]["report"].as_str().unwrap().contains("manual"));
        assert_eq!(
            reports[1]["available_files"],
            json!(["Cargo.toml", "src/main.rs", "README.md"])
        );
        assert!(swarm::worker_prompt("Build", &workers[2], &workers, 32_000).contains("manual"));
        Ok(())
    }

    #[tokio::test]
    async fn blocked_helper_reopens_in_place_and_lead_can_resume_review_and_repair() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let mut e = super::super::tests::fixture(dir.path());
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
        e.api = e.api.scoped(
            "ollama",
            &format!("http://{}", listener.local_addr()?),
            String::new(),
        );
        e.models = vec!["one".into(), "@ollama/two".into()];
        let server = tokio::spawn(async move {
            let app = Router::new()
                .route(
                    "/api/tags",
                    get(|| async { Json(json!({"models":[{"name":"two"}]})) }),
                )
                .route("/api/show", post(|| async { Json(json!({})) }))
                .route(
                    "/api/chat",
                    post(|Json(body): Json<Value>| async move {
                        let messages = body["messages"].as_array().unwrap();
                        let current = messages.last().unwrap()["content"].as_str().unwrap();
                        let text = if current.starts_with("Use option B") {
                            assert!(messages.iter().any(|m| m["role"] == "assistant"
                                && m["content"].as_str().unwrap().contains("which option")));
                            "~~~rust filename=src/main.rs\nfn main() { /* version one */ }\n~~~"
                        } else if current.starts_with("Recheck") {
                            assert!(current.contains("version one"));
                            assert!(messages.iter().any(
                                |m| m["role"] == "assistant" && m["content"] == "Reviewed v1."
                            ));
                            "Reviewed the actual source."
                        } else {
                            assert!(current.contains("repair the failing check"));
                            assert!(messages.iter().any(|m| m["role"] == "assistant"
                                && m["content"].as_str().unwrap().contains("version one")));
                            "~~~rust filename=src/main.rs\nfn main() { /* repaired */ }\n~~~"
                        };
                        Json(json!({"message":{"role":"assistant","content":text},"done":true}))
                    }),
                );
            axum::serve(listener, app).await.unwrap()
        });
        e.command("/trust model one medium", false)?;
        e.command("Use a swarm to deliver a tested program.", false)?;
        let chat = e.state.chat_id;
        let send = |e: &mut Engine, args: Value| -> Result<()> {
            finish_turn(
                &mut e.state,
                json!({"name":"call_model","args":args}).to_string(),
                Turn::default(),
                Some(dir.path()),
            )?;
            e.dispatch_ready(false)?;
            Ok(())
        };
        send(
            &mut e,
            json!({"model":"@ollama/two","assignment":"Deliver working source","workers":[
                {"role":"Author","files":["src/main.rs"]},{"role":"Reviewer","after":["Author"]}
            ]}),
        )?;
        let mut activity = helper_activity::Activity::default();
        let reply =
            |e: &mut Engine, activity: &mut helper_activity::Activity, text: &str| -> Result<()> {
                let task = &e.state.queue[0];
                let (model, messages) = request(&e.state, task)?;
                let id = task.id;
                let run =
                    activity.start_turn(&mut e.state, chat, id, &model, &messages[1].content)?;
                run.finish(&Observation::default(), &Ok(text.to_owned()));
                activity.drain(&mut e.state);
                finish_turn(
                    &mut e.state,
                    text.to_owned(),
                    Turn::default(),
                    Some(dir.path()),
                )?;
                Ok(())
            };
        reply(
            &mut e,
            &mut activity,
            "**NEEDS_LEAD — which option should I implement?**",
        )?;
        assert_eq!(
            e.state.thread.helper_runs[0].status,
            HelperStatus::NeedsLead
        );
        assert!(matches!(e.state.queue[0].mode, Mode::Chat));
        assert_eq!(e.state.thread.waiting_swarms.len(), 1);
        let name = e.state.thread.helper_runs[0].name.clone().unwrap();
        e.state = serde_json::from_value(serde_json::to_value(&e.state)?)?;
        send(
            &mut e,
            json!({"helper":"Author","assignment":"Use option B and return src/main.rs"}),
        )?;
        activity.drain(&mut e.state);
        assert_eq!(
            e.state.thread.helper_runs.last().unwrap().status,
            HelperStatus::Running
        );
        let done = e
            .jobs
            .started
            .take()
            .context("Expected same-helper follow-up")?
            .await?;
        e.finish_job(done);
        let latest = lookup(&e.state.thread, &name, None)?;
        assert!(
            latest.result.contains("version one"),
            "{:?}: {}",
            latest.status,
            latest.result
        );
        assert_eq!(latest.conversation_id(), e.state.thread.helper_runs[0].id);
        send(&mut e, json!({"helper":"Author","resume":true}))?;
        assert!(e.state.thread.waiting_swarms.is_empty());
        assert!(
            request(&e.state, &e.state.queue[0])?.1[1]
                .content
                .contains("version one")
        );
        reply(&mut e, &mut activity, "Reviewed v1.")?;
        send(
            &mut e,
            json!({"helper":"Reviewer","assignment":"Recheck the delivered file","source":"Author"}),
        )?;
        let done = e
            .jobs
            .started
            .take()
            .context("Expected reviewer job")?
            .await?;
        e.finish_job(done);
        assert!(
            lookup(&e.state.thread, "Reviewer", None)?
                .assignment
                .contains("version one")
        );
        // Chat 776 retried one role with the original roster syntax. It must
        // address the original author even if the model omits the helper name.
        let mut retry: crate::tools::Call = serde_json::from_value(json!({
            "tool":"call_model","args":{"model":"@ollama/two","assignment":"Fix the source",
            "workers":[{"role":"Author","model":"@ollama/two","files":["src/main.rs"],"done_when":"The test passes"}]}
        }))?;
        bind(&e.state, chat, &mut retry)?;
        assert!(
            matches!(retry, crate::tools::Call::CallModel { helper: Some(id), ref workers, ref assignment, .. }
            if id == e.state.thread.helper_runs[0].id && workers.is_empty() && assignment.contains("The test passes"))
        );
        send(
            &mut e,
            json!({"helper":"Author","accept":"Reviewer checked the v1 source"}),
        )?;
        assert_eq!(
            lookup(&e.state.thread, &name, None)?.status_label(),
            "Accepted by lead"
        );
        finish_turn(
            &mut e.state,
            "Reviewed.".into(),
            Turn::default(),
            Some(dir.path()),
        )?;
        e.command("Still broken. Repair the failing check.", false)?;
        send(
            &mut e,
            json!({"helper":name,"assignment":"Please repair the failing check"}),
        )?;
        let done = e
            .jobs
            .started
            .take()
            .context("Expected reopened author job")?
            .await?;
        e.finish_job(done);
        let run = lookup(&e.state.thread, &name, None)?;
        assert_eq!(run.status_label(), "Replied");
        assert!(swarm::retained_file(&e.state.thread, run, "src/main.rs")?.contains("repaired"));
        assert_eq!(HelperRun::names(&e.state.thread.helper_runs).len(), 2);
        e.state.switch_chat(None)?;
        assert!(lookup(&e.state.thread, &name, None).is_err());
        server.abort();
        Ok(())
    }
}
