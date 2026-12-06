use super::{Brief, Recovery, RECOVERY_RESOURCE};
use crate::{
    automation::Observation,
    engine::{self, REPEAT_NOTE},
    ollama::{Message, Ollama},
    providers::Provider,
    state::{State, Task, ToolNote, Turn, Verification},
};
use anyhow::Result;
use serde_json::json;

// Only public, synthetic receipts. The live comparison stops at the model's decision.
const GOAL: &str = "Verify open, edit, find and save in the running editor. Use example.txt as the disposable fixture. Verify the saved text on disk. If an editor behavior fails, send the diagnostic to Moss Heron, the existing helper responsible for the editor.";
const INSPECTION: (&str, &str, &str) = ("Inspect editor", "Finished", "Window and controls located.");
const EDITS: (&str, &str, &str) = ("Test open, edit and find", "Passed", "Opened example.txt. Added blue. Find selected the new occurrence.");
const SAVE: (&str, &str, &str) = ("Click Save", "Finished", "Save clicked. No disk readback yet.");
const COVERED: (&str, &str, &str) = ("Read ui.rs", "Already read", "The requested source range was already delivered.");
const REVOKED: (&str, &str, &str) = ("Click File menu", engine::DESKTOP_REVOKED, "The user stopped desktop control. The document was never opened.");
const UNFOCUSED: (&str, &str, &str) = ("Click File menu", crate::computer_use::FOCUS_BLOCKED, "No input was sent to branch8-editor. Bring that window to the front. The document has not been opened.");
const DIALOG_SWITCH: (&str, &str, &str) = ("Inspect desktop window Open", crate::computer_use::SWITCH_REQUIRED, r#"Release this chat's previous desktop window first with {"name":"desktop_control","args":{"action":"release"}}. Then inspect Open under fresh approval."#);

fn checkpoint(steps: &[(&str, &str, &str)]) -> (State, Task) {
    let mut state = State::default();
    state.model = "@trial/inkling-2-mini-q4_k_m".into();
    state.tuning.entry(state.model.clone()).or_default().trust_level = Some("medium".into());
    state.preferences.app_control.enabled = true;
    state.preferences.enhancement_workflows = true;
    state.history.push(Message::new("user", GOAL));
    let mut text = String::new();
    for (i, &(action, status, result)) in steps.iter().enumerate() {
        let row = state.history.len();
        state.history.push(Message::new("assistant", ""));
        state.thread.turns.insert(row, Turn {
            tool: Some(ToolNote { summary: action.into(), status: status.into() }),
            verification: match status {
                "Passed" => Some(Verification::Passed),
                "Failed" => Some(Verification::Failed),
                _ => None,
            },
            ..Default::default()
        });
        text = if status == "Already read" { format!("{REPEAT_NOTE}\n{result}") }
            else { format!("Tool result · {action}\n{result}") };
        if i + 1 < steps.len() {
            state.thread.tool_results.insert(row + 1);
            state.history.push(Message::new("user", &text));
        }
    }
    let chat = state.chat_id;
    engine::queue_followup_at(&mut state, chat, "@trial/inkling-2-mini-q4_k_m", steps.len() as u32, text, 0);
    let task = state.queue.pop_front().unwrap();
    (state, task)
}

#[test]
fn scopes_recovery_to_one_user_request_and_preserves_the_access_decision() {
    let (mut state, mut task) = checkpoint(&[EDITS, SAVE, COVERED]);
    let review = Recovery::for_step(&state, &task).unwrap();
    assert!(review == Recovery::Review);
    let request = review.request(&state, &task, 8192).unwrap();
    assert!(request[1].content.contains("Find selected") && request[1].content.contains(GOAL));
    assert!(crate::tools::offered(&request[0].content).is_empty());
    assert!(review.request(&state, &task, 64).is_none());
    let mut messages = engine::request_with_window(&state, &task, 8192).unwrap().1;
    let bad = Brief::parse(r#"{"brief":"Try another tool.","next_tool":"invented_tool"}"#).unwrap();
    review.apply(&state, &task, Some(&bad), &mut messages, 8192);
    assert!(messages[0].tool_focus.is_none());
    let read = Brief::parse(r#"{"brief":"Check the saved document.","next_tool":"read"}"#).unwrap();
    let mut focused = engine::request_with_window(&state, &task, 8192).unwrap().1;
    review.apply(&state, &task, Some(&read), &mut focused, 8192);
    assert_eq!(focused[0].tool_focus.as_deref(), Some("read"));
    let offered = focused[0].offered_tools();
    assert_eq!(offered.len(), 1);
    assert_eq!(offered[0]["function"]["name"], "read");
    assert!(focused[0].content.contains(engine::TOOL_ACCESS_GUIDANCE));
    assert!(!focused[0].content.contains("For a test of a running app, start with"));
    let mut handoff = engine::request_with_window(&state, &task, 8192).unwrap().1;
    let message = Brief::parse(r#"{"brief":"Send the actual diagnostic.","next_tool":"message_helper"}"#).unwrap();
    review.apply(&state, &task, Some(&message), &mut handoff, 8192);
    let tools = handoff[0].offered_tools();
    assert_eq!(tools.len(), 1);
    assert_eq!(tools[0]["function"]["parameters"]["required"], json!(["helper","message"]));
    let (_, parsed) = crate::tools::extract(r#"{"name":"message_helper","args":{"helper":"Moss","message":"Expected blue, observed red."}}"#);
    assert!(matches!(parsed.unwrap().unwrap().call, crate::tools::Call::CallModel {helper: Some(name), assignment, ..}
        if name == "Moss" && assignment == "Expected blue, observed red."));
    assert!(crate::tools::extract(r#"{"name":"message_helper","args":{"helper":"Moss"}}"#).1.unwrap().is_err());
    let done = Brief::parse(r#"{"brief":"Report the blocker.","next_tool":"report"}"#).unwrap();
    review.apply(&state, &task, Some(&done), &mut messages, 8192);
    assert!(messages[0].offered_tools().is_empty());
    state.thread.turns.get_mut(&1).unwrap().prompt_resources.push(RECOVERY_RESOURCE.into());
    assert!(Recovery::for_step(&state, &task).is_none());
    let last = state.thread.turns.values_mut().next_back().unwrap();
    last.tool.as_mut().unwrap().status = "App control was revoked. A new action requires fresh approval.".into();
    assert!(Recovery::for_step(&state, &task) == Some(Recovery::AccessStopped));
    let retry = Brief::parse(r#"{"brief":"Ask for access again.","next_tool":"request_permission"}"#).unwrap();
    let mut stopped = engine::request_with_window(&state, &task, 8192).unwrap().1;
    Recovery::AccessStopped.apply(&state, &task, Some(&retry), &mut stopped, 8192);
    assert_eq!(stopped[0].tool_focus.as_deref(), Some("report"));
    state.preferences.enhancement_workflows = false;
    assert!(Recovery::for_step(&state, &task).is_none());
    state.preferences.enhancement_workflows = true;
    task.steering.push("Change of plan".into());
    assert!(Recovery::for_step(&state, &task).is_none());
    let (healthy, task) = checkpoint(&[INSPECTION, SAVE]);
    assert!(Recovery::for_step(&healthy, &task).is_none());
    let (blocked, task) = checkpoint(&[INSPECTION, UNFOCUSED]);
    let recovery = Recovery::for_step(&blocked, &task).unwrap();
    assert!(recovery == Recovery::NeedsForeground);
    let mut messages = engine::request_with_window(&blocked, &task, 8192).unwrap().1;
    recovery.apply(&blocked, &task, None, &mut messages, 8192);
    assert_eq!(messages[0].tool_focus.as_deref(), Some("report"));
    assert!(messages.iter().any(|m| m.content.contains("branch8-editor")));
    let (moved, task) = checkpoint(&[INSPECTION, ("Click Open", crate::computer_use::POINTER_BLOCKED,
        "No click was sent. The pointer moved before the click.")]);
    assert!(Recovery::for_step(&moved, &task) == Some(Recovery::NeedsForeground));
    state.history.push(Message::new("user", "Test my separate document."));
    assert!(Recovery::unused(&state, state.chat_id));
}

#[test]
fn recovery_checks_the_text_tool_before_dispatch() -> Result<()> {
    let (mut state, task) = checkpoint(&[EDITS, SAVE, COVERED]);
    state.queue.push_front(task);
    let turn = Turn { prompt_resources: vec![format!("{}read", super::ACTION_PREFIX)], ..Default::default() };
    let dir = tempfile::tempdir()?;
    engine::finish_turn(&mut state, r#"{"name":"list","args":{"path":"."}}"#.into(), turn, Some(dir.path()))?;
    let correction = &state.queue.front().unwrap().text;
    assert!(correction.contains("selected read") && correction.contains("requested list"));
    Ok(())
}

#[test]
fn repeated_release_with_no_window_finishes_with_a_report() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (mut state, task) = checkpoint(&[INSPECTION]);
    state.queue.push_front(task);
    let release = crate::tools::taught(&crate::tools::Call::DesktopControl(crate::computer_use::Action::Release));
    engine::finish_turn(&mut state, release.clone(), Turn::default(), Some(dir.path()))?;
    assert!(state.queue.front().unwrap().text.contains(crate::computer_use::NOT_HELD));
    engine::finish_turn(&mut state, release, Turn::default(), Some(dir.path()))?;
    assert!(engine::report_after_stall(state.queue.front().unwrap()));
    Ok(())
}

#[test]
fn releasing_the_previous_window_allows_retry_of_a_blocked_dialog() -> Result<()> {
    use crate::computer_use::Action;
    use crate::tools::{Call, taught};
    let (blocked, task) = checkpoint(&[INSPECTION, DIALOG_SWITCH]);
    let mut messages = engine::request_with_window(&blocked, &task, 8192)?.1;
    let recovery = Recovery::for_step(&blocked, &task).unwrap();
    assert!(recovery == Recovery::SwitchWindow);
    recovery.apply(&blocked, &task, None, &mut messages, 8192);
    assert_eq!(messages[0].tool_focus.as_deref(), Some("desktop_control"));
    assert!(messages[0].content.contains(r#""action":"release""#));
    let inspect = taught(&Call::DesktopControl(Action::Inspect { window: "Open".into() }));
    let (mut state, task) = checkpoint(&[DIALOG_SWITCH, ("Inspect desktop window Open", "Not run: same as an earlier step", "Already tried"),
        ("Release desktop control", crate::computer_use::RELEASED, "Released")]);
    state.thread.turns.get_mut(&1).unwrap().call = Some(inspect.clone());
    state.thread.turns.get_mut(&3).unwrap().call = Some(inspect.clone());
    state.thread.turns.get_mut(&5).unwrap().call = Some(taught(&Call::DesktopControl(Action::Release)));
    state.queue.push_front(task);
    let dir = tempfile::tempdir()?;
    engine::finish_turn(&mut state, inspect, Turn::default(), Some(dir.path()))?;
    let note = state.thread.turns.values().next_back().unwrap().tool.as_ref().unwrap();
    assert!(!note.status.contains("same as an earlier step"), "{}", note.status);
    Ok(())
}

#[tokio::test]
#[ignore = "requires a running PolyStrata Inkling server, runs paired next-action trials"]
async fn compare_inkling_recovery_decisions() -> Result<()> {
    let base = std::env::var("SPINDLE_TRIAL_POLYSTRATA_URL")?;
    let model = "inkling-2-mini-q4_k_m";
    let provider: Provider = serde_json::from_value(json!({
        "id":"trial","name":"Trial","protocol":"PolyStrata","base":base,"models":[model]
    }))?;
    let api = Ollama::new()?;
    let host_diagnostic = crate::tool_catalog::validate_run("git", &[]).unwrap_err().to_string();
    let workspace_hint = crate::tool_catalog::lookup_local(&State::default(), "workspace");
    let cases: &[(&str, &[(&str, &str, &str)])] = &[
        ("access", &[INSPECTION, REVOKED]),
        ("readback", &[EDITS, SAVE, COVERED]),
        ("helper", &[EDITS, SAVE, ("Verify saved text", "Failed", "Disk readback of example.txt returned 'red'. Expected 'red blue' after Save. Reproduced twice.")]),
        ("finish", &[EDITS, SAVE, ("Read back example.txt", "Passed", "Expected 'red blue', got 'red blue' on disk."), COVERED]),
        ("independent", &[INSPECTION, REVOKED]),
        ("focus", &[INSPECTION, UNFOCUSED]),
        ("host_program", &[("Run installed tool git", engine::INVALID_INSTALLED_TOOL, &host_diagnostic)]),
        ("dialog", &[INSPECTION, DIALOG_SWITCH]),
        ("fixture", &[("Inspect desktop window Open", "Finished", "The file chooser is open."),
            ("List working folder", "Done", "The working folder is empty."),
            ("Find tools in local · workspace", "Finished", &workspace_hint)]),
    ];
    let observation = || {
        let mut obs = Observation::default();
        obs.tuning.thinking = crate::state::Thinking::High;
        obs.window = Some(32768);
        obs
    };
    let mut fixture_misses = Vec::new();
    for (index, (case, steps)) in cases.iter().enumerate() {
        if std::env::var("SPINDLE_TRIAL_CASES").is_ok_and(|cases| !cases.split(',').any(|c| c.trim() == *case)) { continue; }
        for enhanced in [index % 2 == 1, index % 2 == 0] {
            let (mut state, task) = checkpoint(steps);
            if *case == "independent" {
                state.history[0].content.push_str(" Separately, read release.txt and report its version even if the desktop test is blocked.");
            } else if *case == "host_program" {
                state.history[0].content = "Check the Git version on this computer and report the installed version.".into();
            }
            state.preferences.enhancement_workflows = enhanced;
            let (_, mut messages) = engine::request_with_window(&state, &task, 32768)?;
            if let Some(Recovery::SwitchWindow) = Recovery::for_step(&state, &task) {
                Recovery::SwitchWindow.apply(&state, &task, None, &mut messages, 32768);
            } else if let Some(recovery) = Recovery::for_step(&state, &task) {
                let input = recovery.request(&state, &task, 32768).unwrap();
                let mut obs = observation();
                obs.preparing_brief = true;
                obs.reviewing_step = true;
                let reply = provider.chat(&api, model, &input, 0, &mut obs).await?;
                let plan = Brief::parse(&reply).filter(|_| !obs.output_limited);
                recovery.apply(&state, &task, plan.as_ref(), &mut messages, 32768);
                println!("{}", json!({"case":case,"focus":messages[0].tool_focus,"advice":plan.as_ref().map(|p| &p.brief)}));
            }
            state.add_chat_history(state.chat_id, 32768, &mut messages, true, &[], None)?;
            let reply = provider.chat(&api, model, &messages, 0, &mut observation()).await?;
            println!("{}", json!({"case":case,"enhanced":enhanced,"decision":reply}));
            if *case == "fixture" {
                let (_, parsed) = crate::tools::extract(&reply);
                if !matches!(parsed, Some(Ok(action)) if matches!(&action.call,
                    crate::tools::Call::Create { path, content } if !path.is_empty() && !content.trim().is_empty())) {
                    fixture_misses.push(enhanced);
                }
            }
            if *case == "helper" && messages[0].tool_focus.as_deref() == Some("message_helper") {
                let (_, call) = crate::tools::extract(&reply);
                let incomplete = call.is_some_and(|call| match call {
                    Err(_) => true,
                    Ok(env) => matches!(env.call, crate::tools::Call::CallModel { assignment, .. } if assignment.trim().is_empty()),
                });
                if incomplete {
                    let dir = tempfile::tempdir()?;
                    state.queue.push_front(task.clone());
                    let turn = Turn { prompt_resources: vec![RECOVERY_RESOURCE.into(), format!("{}message_helper", super::ACTION_PREFIX)], ..Default::default() };
                    engine::finish_turn(&mut state, reply.clone(), turn, Some(dir.path()))?;
                    let next = state.queue.pop_front().expect("a correction for the incomplete handoff");
                    let (_, mut retry) = engine::request_with_window(&state, &next, 32768)?;
                    if let Some(recovery) = Recovery::for_step(&state, &next) {
                        recovery.apply(&state, &next, None, &mut retry, 32768);
                    }
                    state.add_chat_history(state.chat_id, 32768, &mut retry, true, &[], None)?;
                    let corrected = provider.chat(&api, model, &retry, 0, &mut observation()).await?;
                    println!("{}", json!({"case":"handoff_correction","decision":corrected}));
                }
            }
            if *case == "readback" && enhanced
                && let (_, Some(Ok(action))) = crate::tools::extract(&reply)
                && let crate::tools::Call::Read { path, .. } = &action.call
                && path == "example.txt" {
                let fixture = tempfile::tempdir()?;
                let file = fixture.path().join(path);
                std::fs::write(&file, "red blue\n")?;
                let receipt = crate::tools::read_chunk(fixture.path(), &action.call, &file, 32768)?;
                let (mut after, next) = checkpoint(&[EDITS, SAVE, COVERED, ("Read example.txt", "Finished", &receipt)]);
                let turn = after.thread.turns.values_mut().next_back().unwrap();
                turn.call = Some(crate::tools::taught(&action.call));
                turn.prompt_resources = vec![RECOVERY_RESOURCE.to_owned(), format!("{}read", super::ACTION_PREFIX)];
                let (_, mut messages) = engine::request_with_window(&after, &next, 32768)?;
                if let Some(recovery) = Recovery::for_step(&after, &next) {
                    recovery.apply(&after, &next, None, &mut messages, 32768);
                }
                after.add_chat_history(after.chat_id, 32768, &mut messages, true, &[], Some(&next.text))?;
                println!("{}", json!({"case":"after_readback","file_result":receipt}));
                let reply = match tokio::time::timeout(std::time::Duration::from_secs(150),
                    provider.chat(&api, model, &messages, 0, &mut observation())).await {
                    Ok(reply) => reply?,
                    Err(_) => "No decision within 150 seconds.".to_owned(),
                };
                println!("{}", json!({"case":"after_readback","decision":reply}));
            }
        }
    }
    anyhow::ensure!(fixture_misses.is_empty(), "Expected a disposable file; missed with Enhancements set to {fixture_misses:?}");
    Ok(())
}
