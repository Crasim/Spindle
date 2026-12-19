use super::*;
use crate::engine::{finish, tests::fixture};

const SMALL: &str = "@ollama-cloud/inkling-2-small:cloud";

fn sample() -> Preparation {
    let mut p = Preparation::default();
    p.set_plan(Brief::parse(
        r#"{"brief":"Check totals and units.","workers":["Check A","Check B","Check C"]}"#,
    ));
    for (key, text) in [
        ("Check A", "long finding ".repeat(250)),
        ("Check B", "18 kg".into()),
        ("Check C", "3 crates".into()),
    ] {
        p.reports.insert(key.into(), Some(text));
    }
    p
}

#[test]
fn compact_planning_preserves_latest_input_with_little_space() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut engine = fixture(dir.path());
    assert!(compact_planner(SMALL, 32768));
    assert!(compact_planner("@test/fixture", 4096));
    assert!(compact_instructions("One job").len() < INSTRUCTIONS.len() / 2);
    let text = "Receipt 47: one carton.\n".repeat(81);
    engine.enqueue(&text, Mode::Conversation, String::new())?;
    let mut task = engine.state.queue[0].clone();
    task.model = SMALL.into();
    task.steering.push("Change only the quantity to 8.".into());
    let messages = request(&engine.state, &task, 2048).unwrap();
    assert!(
        messages[0]
            .content
            .starts_with(&compact_instructions("One job"))
    );
    assert!(messages[1].content.contains(&text));
    assert!(
        messages[1]
            .content
            .ends_with("Change only the quantity to 8.")
    );
    assert!(message_tokens(&messages) + INPUT_RESERVE <= 2048);
    Ok(())
}

#[test]
fn explicit_independent_work_does_not_seed_an_empty_assignment_list() {
    let single = compact_instructions("Check one calculation.");
    let team = compact_instructions("Give two independent deliverables.");
    assert!(single.contains(r#""workers":[]"#));
    assert!(team.contains("Split 2-3") && !team.contains(r#""workers":[]"#));
    assert_eq!(compact_instructions("Don't run these in parallel."), single);
}

#[test]
fn complete_findings_fit_after_files_images_and_history() {
    let p = sample();
    let mut messages = vec![
        Message::new("system", "Answer."),
        Message::new("user", "Old request."),
        Message::new("assistant", "Old answer."),
        Message::new("user", "file contents ".repeat(466)),
        Message::new("user", "Keep the 3 crates. Use kg."),
        Message::new("assistant", "Continuation"),
    ];
    messages[4].images.push("fixture".into());
    let before = message_tokens(&messages);
    let (used, receipt) = guide(&mut messages, 4, 4096, Some(&p), None, Some("fallback"));
    let used = used.unwrap();
    assert!(used.starts_with("Check totals and units."));
    assert!(used.contains("18 kg") && used.contains("3 crates"));
    assert!(!used.contains("long finding"));
    let receipt = receipt.unwrap();
    assert!(receipt.contains("2 helper findings") && receipt.contains("did not fit"));
    assert_eq!(messages[1].content, "Old request.");
    assert_eq!(messages[3].content, "file contents ".repeat(466));
    assert!(messages[4].content.ends_with("Keep the 3 crates. Use kg."));
    assert_eq!(messages[5].content, "Continuation");
    assert!(message_tokens(&messages) > before);
    assert!(message_tokens(&messages) + INPUT_RESERVE <= 4096);
}

#[test]
fn quoted_budget_handles_unicode_and_keeps_the_core_or_nothing() {
    let mut p = sample();
    let text = "⚙\n\"\\\t".repeat(24);
    p.plan.as_mut().unwrap().brief = text.clone();
    let cost = serde_json::to_string(&text).unwrap().len();
    assert!(p.fit(cost - 1).is_none());
    assert_eq!(p.fit(cost).unwrap().text, text);
    let mut messages = vec![
        Message::new("system", "system"),
        Message::new("user", "request"),
    ];
    let (brief, receipt) = guide(&mut messages, 1, 512, Some(&p), None, Some("fallback"));
    assert!(brief.is_none());
    assert!(receipt.unwrap().starts_with("Skipped"));
    assert_eq!(messages[1].content, "request");
    assert_eq!(messages[0].content, "system");
}

#[test]
fn invalid_plans_and_attempted_tool_calls_are_not_evidence() {
    for guessed in ["1/3", "00:35", r#"{"id":null}"#, "42"] {
        let plan = serde_json::json!({"brief":guessed,"workers":["count A","count B"]});
        assert!(Brief::parse(&plan.to_string()).is_none());
    }
    assert!(finding(r#"{"name":"list","args":{"path":"."}}"#).is_none());
    assert!(finding("```spindle-tool\n{}\n```").is_none());
    assert!(finding(&"x".repeat(4097)).is_none());
    assert_eq!(
        finding("<think>draft</think> 3 crates").as_deref(),
        Some("3 crates")
    );
}

#[test]
fn strict_json_unwraps_only_a_complete_reply_without_altering_its_data() -> anyhow::Result<()> {
    let request = "Return a JSON object only.";
    let body = r#"{"note":"test","n":1.00,"items":[]}"#;
    let reply = format!("```JSON\r\n{body}\r\n```");
    assert_eq!(json_answer(request, &reply), Some(body));
    assert_eq!(json_answer("Explain this JSON.", &reply), None);
    assert_eq!(
        json_answer("Return JSON only in a code block.", &reply),
        None
    );
    assert_eq!(json_answer(request, &format!("{reply} extra")), None);
    assert_eq!(json_answer(request, "```json\n{bad}\n```"), None);
    assert_eq!(
        json_answer(request, "```json\n{\"name\":\"list\",\"args\":{}}\n```"),
        None
    );
    for enabled in [true, false] {
        let dir = tempfile::tempdir()?;
        let mut engine = fixture(dir.path());
        engine.state.preferences.enhancement_workflows = enabled;
        engine.enqueue(request, Mode::Conversation, String::new())?;
        finish(&mut engine.state, reply.clone())?;
        let answer = &engine.state.history.last().unwrap().content;
        assert_eq!(answer, if enabled { body } else { &reply });
    }
    Ok(())
}

#[test]
fn optional_inference_reserves_a_reply_even_with_multiple_workers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let mut e = fixture(dir.path());
    e.enqueue("Summarize the note.", Mode::Conversation, String::new())?;
    let task = e.state.queue[0].clone();
    let budget = |state: &State| TokenBudget::new(state, &task, 8192, None, false);
    e.state.preferences.run_limits.tokens = 0;
    assert!(budget(&e.state).cap(100, 2).is_none());
    e.state.preferences.run_limits.tokens = 800;
    assert!(!budget(&e.state).allows(300, 1));
    e.state.preferences.run_limits.tokens = 12000;
    let open = budget(&e.state);
    assert!(open.allows(300, 2));
    let cap = open.cap(300, 2).unwrap();
    assert!(2 * cap + 300 + INPUT_RESERVE <= 12000);
    e.state.run_usage.entry(task.run_id()).or_default().tokens = 11500;
    assert!(!budget(&e.state).allows(300, 1));
    let mut followup = task;
    followup.tool_result = true;
    let remaining = TokenBudget::remaining(&e.state, &followup);
    assert_eq!(remaining, 500);
    let mut messages = vec![
        Message::new("system", "Check the evidence."),
        Message::new("user", "Tool result 1"),
    ];
    let _ = guide(
        &mut messages,
        1,
        remaining,
        None,
        Some("Omit this optional note."),
        None,
    );
    assert_eq!(messages[1].content, "Tool result 1");
    Ok(())
}
