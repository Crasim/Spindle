use super::*;
use crate::automation::{RunStatus, Schedule};

fn schedule(engine: &mut Engine, when: i64) -> u64 {
    let state = &mut engine.state;
    state.serial += 1;
    state.automation.schedules.push(Schedule {
        id: state.serial,
        title: "Daily status".into(),
        prompt: "Read status.txt and summarize the result.".into(),
        model: state.model.clone(),
        chat: state.chat_id,
        next: when,
        interval: 0,
        enabled: true,
        skill: None,
        chain: vec![],
    });
    state.serial
}

#[tokio::test(flavor = "current_thread")]
async fn background_schedule_reads_then_answers_before_recording_success() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let project = root.join("Project");
    std::fs::create_dir(&project)?;
    std::fs::write(project.join("status.txt"), "sensor-4859")?;
    let mut e = tests::fixture(&root);
    let session = root.join("Session");
    e.store = Some(Store::open_directory(&session)?.0);
    e.state.thread.project = Some(project);
    e.state.model = "@fixture/test".into();
    e.state.preferences.ollama_on = false;
    e.state.preferences.enhancement_workflows = false;
    let tuning = e.state.tuning.entry(e.state.model.clone()).or_default();
    tuning.trust_level = Some("low".into());
    tuning.context = Some(16384);
    e.state.automation.background = true;
    let schedule_id = schedule(&mut e, automation::now() - 10);
    TEST_MODEL.set(Some(|model, messages, _| {
        ensure!(model == "@fixture/test", "unexpected model");
        if messages.iter().any(|m| m.content.contains("sensor-4859")) {
            Ok("The reading is sensor-4859.".into())
        } else {
            Ok(r#"{"name":"read","args":{"path":"status.txt"}}"#.into())
        }
    }));
    let (_tx, input) = channel::unbounded_channel();
    let (output, _views) = mpsc::channel();
    let result = tokio::time::timeout(std::time::Duration::from_secs(10),
        e.run(input, output, SessionMode::Background)).await;
    TEST_MODEL.set(None);
    crate::ollama::configure(true, "");
    result??;
    let (_store, state) = Store::open_directory(&session)?;
    let run = state.automation.runs.values().next().context("missing scheduled run")?;
    assert_eq!(run.schedule, schedule_id);
    assert_eq!(run.status, RunStatus::Done, "{}", run.detail);
    assert!(run.finished.is_some());
    assert!(state.queue.is_empty() && state.requests.is_empty());
    assert_eq!(state.history.last().unwrap().content, "The reading is sensor-4859.");
    assert_eq!(state.thread.turns.len(), 2);
    assert!(state.thread.turns.values().all(|t| t.run_id == Some(run.id)));
    assert_eq!(state.automation.events.iter().filter(|s| s.contains("Finished schedule")).count(), 1);
    Ok(())
}

#[test]
fn schedule_survives_approval_and_safe_restart_without_replaying_a_tool() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("/trust model one low", false)?;
    let id = schedule(&mut e, 100);
    let (run, chat) = automation::background_run(&mut e.state, &e.models, 100).unwrap();
    finish_turn(&mut e.state, r#"{"name":"list","args":{"path":"."}}"#.into(),
        Turn::default(), Some(dir.path()))?;
    // Simulate a read policy that asks before dispatch.
    e.state.requests[0].approved = false;
    automation::reconcile(&mut e.state, |_| false);
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::WaitingApproval);
    assert!(!e.state.automation.events.iter().any(|s| s.contains("Finished schedule")));
    e.state = serde_json::from_slice(&serde_json::to_vec(&e.state)?)?;
    automation::recover_runs(&mut e.state);
    assert_eq!(automation::background_run(&mut e.state, &e.models, 150), None);
    e.state.requests[0].approved = true;
    e.dispatch_ready(false)?;
    automation::reconcile(&mut e.state, |_| false);
    let next = &e.state.queue[0];
    assert_ne!(next.id, run);
    assert_eq!((next.run_id(), next.schedule), (run, Some(id)));
    e.state.held = true;
    automation::recover_runs(&mut e.state);
    assert_eq!(automation::background_run(&mut e.state, &e.models, 180), Some((run, chat)));
    assert_eq!(e.state.actions.len(), 1);
    finish_turn(&mut e.state, "No more work remains.".into(), Turn::default(), Some(dir.path()))?;
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::Done);
    assert_eq!(e.state.actions.len(), 1);
    Ok(())
}

#[test]
fn a_deferred_chat_does_not_block_an_unrelated_schedule_or_reorder_its_own_queue() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("Resume this chat tomorrow", false)?;
    let original = e.state.queue[0].id;
    e.state.queue[0].retry_at = Some(500);
    e.state.queue[0].hold_reason = Some("Scheduled for later".into());
    schedule(&mut e, 90);
    e.state.switch_chat(None)?;
    let id = schedule(&mut e, 100);
    e.state.held = true;
    automation::recover_runs(&mut e.state);
    assert_eq!(automation::next_tick(&e.state, 95).as_secs(), 5);
    let (run, chat) = automation::background_run(&mut e.state, &e.models, 105).unwrap();
    assert_eq!(chat, e.state.chat_id);
    assert_eq!(e.state.queue[0].schedule, Some(id));
    assert_eq!(e.state.queue[1].id, original);
    assert!(!automation::due(&mut e.state, 110));
    stop_failed_task(&mut e.state, "No connection");
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::Failed);
    assert!(e.state.automation.schedules[0].enabled);
    assert_eq!(automation::background_run(&mut e.state, &e.models, 500).unwrap().0, original);
    Ok(())
}

#[test]
fn unknown_provider_reset_is_a_resumable_hold() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    schedule(&mut e, 100);
    let (run, _) = automation::background_run(&mut e.state, &e.models, 100).unwrap();
    e.state.queue[0].steering.push("Keep the summary short".into());
    let limit = automation::provider_limit(&Default::default(), 429, 100, 100).unwrap();
    e.state.automation.limits.insert("ollama".into(), limit.clone());
    e.state.automation.auto_resume = false;
    automation::hold_provider(&mut e.state, &limit);
    e.state.held = true;
    automation::recover_runs(&mut e.state);
    assert!(e.next_reply_task(&Default::default(), false, 200, |_| false).is_none());
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::Held);
    e.command("/quota clear ollama", false)?;
    e.command("/resume", false)?;
    assert_eq!(e.next_reply_task(&Default::default(), false, 200, |_| false), Some(run));
    assert_eq!(e.state.queue[0].steering, ["Keep the summary short"]);
    assert!(e.state.history.is_empty());
    Ok(())
}

#[test]
fn usage_resume_rechecks_unknown_limits_without_duplicate_tasks() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("Keep this request intact", false)?;
    let id = e.state.queue[0].id;
    e.state.queue[0].steering.push("Preserve the last result".into());
    let now = automation::now();
    let denial = automation::provider_limit(&Default::default(), 429, 100, now).unwrap();
    for n in automation::RETRY_MINUTES {
        e.command(&format!("/quota resume {n}"), false)?;
        let auto = &mut e.state.automation;
        auto.record_limit("ollama", denial.clone(), now);
        let block = auto.select("one", &[], &[], now).unwrap_err();
        assert!(block.reset.is_none());
        let at = now + i64::from(n) * 60;
        assert_eq!(block.check_at, Some(at));
        automation::hold_provider(&mut e.state, &block);
        assert_eq!(e.state.queue[0].retry_at, Some(at));
        assert!(e.next_reply_task(&Default::default(), false, at - 1, |_| false).is_none());
        assert_eq!(automation::next_tick(&e.state, at - 2).as_secs(), 2);
        assert_eq!(e.next_reply_task(&Default::default(), false, at, |_| false), Some(id));
        assert_eq!(e.state.automation.select("one", &[], &[], at).unwrap(), "one");
        assert_eq!(e.state.queue.len(), 1);
        assert_eq!(e.state.queue[0].steering, ["Preserve the last result"]);
    }
    for invalid in ["0", "14", "75", "10081", "11520", "-5"] {
        assert!(e.command(&format!("/quota resume {invalid}"), false).is_err());
    }
    Ok(())
}

#[test]
fn usage_resume_persists_seven_day_wait_and_keeps_other_interrupted_work_paused() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("Wait for the weekly reset", false)?;
    let id = e.state.queue[0].id;
    let now = automation::now();
    let mut h = reqwest::header::HeaderMap::new();
    h.insert("x-codex-primary-used-percent", "100".parse()?);
    h.insert("x-codex-primary-reset-after-seconds", "18000".parse()?);
    h.insert("x-codex-secondary-used-percent", "100".parse()?);
    h.insert("x-codex-secondary-reset-after-seconds", "604800".parse()?);
    let limit = automation::provider_limit(&h, 429, 100, now).unwrap();
    let reset = now + automation::WEEK;
    assert_eq!(limit.reset, Some(reset));
    e.state.automation.record_limit("ollama", limit.clone(), now);
    automation::hold_provider(&mut e.state, &limit);
    e.command("/quota resume 15", false)?;
    assert_eq!(e.state.queue[0].retry_at, Some(reset));
    e.command("/new", false)?;
    e.command("Do not replay on restart", false)?;
    let session = dir.path().join("UsageWait");
    Store::open_directory(&session)?.0.save(&e.state)?;
    let (_, mut state) = Store::open_directory(&session)?;
    automation::recover_runs(&mut state);
    assert_eq!(state.automation.retry_minutes, 15);
    assert_eq!(state.queue[0].retry_at, Some(reset));
    assert!(automation::manual_hold(&state.queue[1]));
    assert!(!automation::due(&mut state, reset - 1));
    assert!(automation::due(&mut state, reset));
    assert_eq!(state.queue[0].id, id);
    assert!(automation::manual_hold(&state.queue[1]));
    Ok(())
}

#[test]
fn usage_resume_toggle_retry_and_cancel_target_only_the_waiting_chat() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("Try this again later", false)?;
    let id = e.state.queue[0].id;
    let now = automation::now();
    e.state.automation.record_limit("ollama", automation::provider_limit(&Default::default(), 429, 100, now).unwrap(), now);
    let block = e.state.automation.select("one", &[], &[], now).unwrap_err();
    automation::hold_provider(&mut e.state, &block);
    e.command("/quota resume off", false)?;
    assert!(automation::manual_hold(&e.state.queue[0]));
    assert_eq!(e.state.queue[0].retry_at, None);
    e.command("/quota resume on", false)?;
    assert!(e.state.queue[0].retry_at.unwrap() >= now + 1800);
    e.command(&format!("/quota retry {id}"), false)?;
    assert!(e.state.queue[0].retry_at.is_none());
    assert!(e.state.automation.limits.is_empty());
    assert!(e.command(&format!("/quota cancel {id}"), false).is_err());
    automation::hold_provider(&mut e.state, &block);
    e.command(&format!("/quota cancel {id}"), false)?;
    assert!(e.state.queue.is_empty());
    assert!(!automation::due(&mut e.state, now + automation::WEEK));
    Ok(())
}

#[tokio::test(flavor = "current_thread")]
async fn usage_resume_retries_a_real_http_429_once_then_finishes_the_original_turn() -> Result<()> {
    use axum::{Json, Router, routing::{get,post}, response::IntoResponse};
    use std::time::Duration;
    let dir = tempfile::tempdir()?;
    let mut engine = tests::fixture(dir.path());
    let (calls, mut observed) = channel::unbounded_channel();
    let first = std::sync::Arc::new(std::sync::atomic::AtomicBool::new(true));
    let router = Router::new()
        .route("/models", get(|| async { Json(serde_json::json!({"data":[{"id":"fixture"}]})) }))
        .route("/chat/completions", post(move |Json(body): Json<serde_json::Value>| {
            let first = first.clone();
            let calls = calls.clone();
            async move {
                calls.send((automation::now(), body["messages"].as_array().unwrap().last().unwrap().clone())).unwrap();
                if first.swap(false, std::sync::atomic::Ordering::Relaxed) {
                    (axum::http::StatusCode::TOO_MANY_REQUESTS, Json(serde_json::json!({
                        "error":{"type":"usage_limit_reached", "resets_in_seconds":2}
                    }))).into_response()
                } else {
                    "data: {\"choices\":[{\"delta\":{\"content\":\"Resumed successfully.\"},\"finish_reason\":\"stop\"}]}\n\ndata: [DONE]\n\n".into_response()
                }
            }
        }));
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await?;
    let base = format!("http://{}", listener.local_addr()?);
    let server = tokio::spawn(async move { axum::serve(listener, router).await.unwrap() });
    engine.state.preferences.ollama_on = false;
    engine.state.preferences.enhancement_workflows = false;
    engine.state.providers.push(serde_json::from_value(serde_json::json!({
        "id":"mock","name":"Fixture","base":base,"protocol":"ChatCompletions","models":["fixture"]
    }))?);
    let model = "@mock/fixture";
    engine.models = vec![model.into()];
    engine.state.model = model.into();
    engine.state.tuning.entry(model.into()).or_default().context = Some(8192);
    engine.command("Report progress once", false)?;
    // A saved beta.149 token pause should resume through the provider's real
    // quota gate. The HTTP 429 must still delay the retry until its reset.
    engine.state.preferences.run_limits.tokens = 41_150;
    let run = engine.state.queue[0].run_id();
    engine.state.run_usage.insert(run,RunUsage {
        tokens: 41_150, calls: 1, started_at: automation::now(), ..Default::default()
    });
    assert!(run_limits::pause(&mut engine.state,"Run token limit reached. Progress saved."));
    engine.state.held = true;
    let id = engine.state.queue[0].id;
    let (input, commands) = channel::unbounded_channel();
    let (output, views) = mpsc::channel::<View>();
    let scenario = async {
        let mut deadline = None;
        loop {
            for view in views.try_iter() {
                if let Some(q) = view.state.queue.front() {
                    assert_eq!(q.id, id);
                    if automation::usage_wait(q) { deadline = q.retry_at; }
                } else if view.state.history.last().is_some_and(|m| m.content == "Resumed successfully.") {
                    assert_eq!(view.state.run_usage[&run].extra_tokens, 41_150);
                    assert_eq!(view.state.history.iter().filter(|m| m.content == "Report progress once").count(), 1);
                    let (start, prompt) = observed.try_recv().unwrap();
                    let (retry, second) = observed.try_recv().unwrap();
                    assert_eq!(prompt, second);
                    assert!(deadline.unwrap() >= start + 2 && retry >= deadline.unwrap());
                    assert!(observed.try_recv().is_err());
                    input.send("/exit".into()).unwrap();
                    return;
                }
            }
            tokio::time::sleep(Duration::from_millis(10)).await;
        }
    };
    let result = tokio::time::timeout(Duration::from_secs(15), async {
        tokio::join!(engine.run(commands, output, SessionMode::Headless), scenario)
    }).await;
    server.abort();
    crate::ollama::configure(true, "");
    result?.0
}

#[test]
fn schedule_can_wait_for_input_and_finish_after_the_answer() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    e.command("/trust model one low", false)?;
    let id = schedule(&mut e, 100);
    let (run, chat) = automation::background_run(&mut e.state, &e.models, 100).unwrap();
    finish_turn(&mut e.state, r#"{"name":"ask_user","args":{"question":"Which report?","choices":["Brief","Detailed"]}}"#.into(),
        Turn::default(), Some(dir.path()))?;
    let question = e.state.thread.questions[0].id;
    finish_turn(&mut e.state, "Waiting for the report type.".into(), Turn::default(), Some(dir.path()))?;
    automation::reconcile(&mut e.state, |_| false);
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::WaitingInput);
    assert!(e.state.automation.runs[&run].finished.is_none());
    e.command(&format!(r#"/answer-question {chat} {question} "2""#), false)?;
    assert_eq!(e.state.queue[0].run_id(), run);
    assert_eq!(e.state.queue[0].schedule, Some(id));
    finish_turn(&mut e.state, "Here is the detailed report.".into(), Turn::default(), Some(dir.path()))?;
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::Done);
    Ok(())
}

#[test]
fn an_interrupted_action_is_never_replayed_by_the_background_runner() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = tests::fixture(dir.path());
    schedule(&mut e, 100);
    let (run, _) = automation::background_run(&mut e.state, &e.models, 100).unwrap();
    e.state.automation.update_run(run, RunStatus::Running, "Waiting for a tool.");
    e.state.queue.clear();
    automation::recover_runs(&mut e.state);
    assert_eq!(e.state.automation.runs[&run].status, RunStatus::Interrupted);
    assert!(automation::background_run(&mut e.state, &e.models, 120).is_none());
    assert!(e.state.queue.is_empty());
    Ok(())
}
