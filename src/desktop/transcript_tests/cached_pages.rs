use super::*;

#[cfg(windows)]
#[test]
fn a_paged_chat_opens_and_jumps_without_reading_the_middle() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 4096);
    for row in (1..4096).step_by(2) {
        app.view.state.thread.turns.insert(
            row,
            Turn {
                reply_at: Some(if row < 4040 { 100 } else { 8000 }),
                ..Default::default()
            },
        );
    }
    let (store, _) = crate::state::Store::open_directory(dir.path()).unwrap();
    store.save(&app.view.state).unwrap();
    drop(store);
    let (_store, state) = crate::state::Store::open_directory(dir.path()).unwrap();
    app.view.state = state;
    let _ = session_summary::Session::capture(&app.view);
    assert_eq!(
        app.view.state.thread.label(&app.view.state.history),
        "## Message 0"
    );
    assert_eq!(app.view.state.history[0].pages_read(), 1);
    for f in 0..5 {
        draw(&ctx, &mut app, f, vec![]);
    }
    let reads = app.view.state.history[0].pages_read();
    assert!(reads <= 3, "{reads} page reads at open");
    app.transcript.rail.jump = Some(128);
    for f in 5..10 {
        draw(&ctx, &mut app, f, vec![]);
    }
    let out = draw(&ctx, &mut app, 10, vec![]);
    assert!(visible_text(&out, "Message 128").is_some());
    let reads = app.view.state.history[0].pages_read();
    assert!(reads <= 7, "{reads} page reads after a jump");
}
use crate::state::{ToolNote, Turn};

fn call() -> Turn {
    Turn {
        model: "local".into(),
        tool: Some(ToolNote {
            summary: "Read".into(),
            status: "Done".into(),
        }),
        ..Default::default()
    }
}

#[test]
fn snapshots_share_untouched_rows_and_preserve_saved_layout() {
    let dir = tempfile::tempdir().unwrap();
    let (_, mut app) = fixture(dir.path(), 4);
    let state = &mut app.view.state;
    state.history[0].images.push("original".into());
    state.thread.turns.insert(1, call());
    state.thread.tool_results.insert(2);
    let old = state.clone();
    assert!(old.history.shares_storage(&state.history));
    assert!(old.thread.turns.shares_storage(&state.thread.turns));
    assert!(
        old.thread
            .tool_results
            .shares_storage(&state.thread.tool_results)
    );

    state
        .history
        .push(crate::ollama::Message::new("user", "more"));
    state.thread.turns.insert(3, call());
    assert!(old.history[0].shares_storage(&state.history[0]));
    assert!(old.thread.turns[&1].shares_storage(&state.thread.turns[&1]));
    state.history[0].images.clear();
    state.thread.turns.get_mut(&1).unwrap().model = "remote".into();
    state.thread.tool_results.clear();
    assert_eq!(old.history.len(), 4);
    assert_eq!(old.history[0].images, ["original"]);
    assert_eq!(old.thread.turns[&1].model, "local");
    assert!(old.thread.tool_results.contains(&2));
    assert!(!old.thread.turns.contains_key(&3));

    let saved = serde_json::to_value(&old.thread).unwrap();
    assert_eq!(saved["turns"]["1"]["model"], "local");
    assert_eq!(saved["tool_results"], serde_json::json!([2]));
    let restored: crate::state::ThreadInfo = serde_json::from_value(saved).unwrap();
    assert!(restored.turns == old.thread.turns);
    let saved = serde_json::to_value(&old.history).unwrap();
    assert_eq!(saved[0]["role"], "user");
    let history: crate::state::History = serde_json::from_value(saved).unwrap();
    assert_eq!(history, old.history);
}

#[test]
fn tool_run_across_two_pages_can_expand_close_and_jump() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 160);
    let state = &mut app.view.state;
    let chat = state.chat_id;
    for i in [61, 63, 65] {
        state.history[i].content.clear();
        state.thread.turns.insert(i, call());
        state.thread.tool_results.insert(i + 1);
    }
    state.history[65].content = "Progress in the middle".into();
    for f in 0..4 {
        draw(&ctx, &mut app, f, vec![]);
    }
    assert_eq!(app.transcript.groups[66], Some(61));
    assert!(app.transcript.block_heights.pages.iter().all(Option::is_some));
    app.open_steps.insert((chat, 61));
    draw(&ctx, &mut app, 4, vec![]);
    assert_eq!(app.transcript.block_heights.pages, vec![None, None]);
    app.open_steps.clear();
    draw(&ctx, &mut app, 5, vec![]);
    assert!(app.transcript.block_heights.pages.iter().all(Option::is_some));
    app.transcript.rail.jump = Some(65);
    for f in 6..11 {
        draw(&ctx, &mut app, f, vec![]);
    }
    let out = draw(&ctx, &mut app, 11, vec![]);
    assert!(visible_text(&out, "Progress in the middle").is_some());
    assert!(app.open_steps.contains(&(chat, 61)));
    for page in 0..2 {
        assert_eq!(
            app.transcript.block_heights.pages[page],
            app.transcript
                .page_height(&app.view.state, page, ctx.style().spacing.item_spacing.y)
        );
    }
}

#[test]
fn append_rebuilds_the_last_group_and_detects_changes_in_older_pages() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 129);
    let state = &mut app.view.state;
    state.thread.turns.insert(127, call());
    state.thread.tool_results.insert(128);
    draw(&ctx, &mut app, 0, vec![]);
    let before = app.view.state.clone();
    let state = &mut app.view.state;
    state
        .history
        .push(crate::ollama::Message::new("assistant", ""));
    state.thread.turns.insert(129, call());
    app.transcript.observe(&before, state);
    draw(&ctx, &mut app, 1, vec![]);
    assert_eq!(app.transcript.groups[129], Some(127));

    let before = app.view.state.clone();
    let state = &mut app.view.state;
    state
        .history
        .push(crate::ollama::Message::new("user", "done"));
    state.thread.turns.insert(1, call());
    state.thread.tool_results.insert(2);
    app.transcript.observe(&before, state);
    draw(&ctx, &mut app, 2, vec![]);
    assert_eq!(app.transcript.groups[2], Some(1));
    assert_eq!(app.transcript.groups[129], Some(127));
    assert_eq!(app.transcript.groups[130], None);
}
