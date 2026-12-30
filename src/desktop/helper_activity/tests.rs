use super::*;
use crate::desktop::{
    submission,
    transcript_tests::{fixture, visible_text},
};
use egui::{Event, Pos2};

#[test]
#[ignore = "Reads a user-selected local Spindle snapshot without saving or sending"]
fn render_saved_helper_transcripts() {
    let dir = std::env::var_os("SPINDLE_REVIEW_SNAPSHOT").expect("Choose the snapshot directory");
    let state = crate::state::Store::read_snapshot(std::path::Path::new(&dir)).unwrap();
    let ctx = egui::Context::default();
    let mut chats = 0;
    let mut turns = 0;
    let mut total = 0;
    let mut layouts = 0;
    for id in std::iter::once(state.chat_id).chain(
        state
            .chats
            .keys()
            .copied()
            .filter(|id| *id != state.chat_id),
    ) {
        let (thread, _) = state.thread_data(id).unwrap();
        if thread.helper_runs.is_empty() {
            continue;
        }
        chats += 1;
        turns += thread.helper_runs.len();
        for group in conversations(&thread.helper_runs) {
            total += 1;
            for width in [320., 390., 960.] {
                let mut selected = Some((id, group.first.conversation_id().to_owned()));
                let frame = ctx.run(
                    egui::RawInput {
                        screen_rect: Some(egui::Rect::from_min_size(
                            Pos2::ZERO,
                            egui::vec2(width, 720.),
                        )),
                        ..Default::default()
                    },
                    |ctx| {
                        egui::CentralPanel::default().show(ctx, |ui| {
                            assert!(viewer(ui, &state, &mut selected, true).is_none());
                            assert!(
                                ui.min_rect().width() <= width,
                                "Overflow in layout {layouts} at {width}"
                            );
                        });
                    },
                );
                assert!(visible_text(&frame, "Sections").is_some());
                layouts += 1;
            }
        }
    }
    assert!(total > 0);
    println!("{chats} parents, {total} transcripts, {turns} turns, {layouts} layouts");
}

fn add_reply(app: &mut Desktop, number: u64, text: &str) -> String {
    let s = &mut app.view.state;
    let id = s
        .start_helper(s.chat_id, number, "fixture", "Review the draft")
        .unwrap();
    let item = s.thread.helper_runs.last_mut().unwrap();
    item.name = Some("Rowan".into());
    item.conversation = Some("editor".into());
    item.history_row = number as usize;
    item.status = HelperStatus::Completed;
    item.result = text.into();
    id
}

#[test]
fn summary_reply_keeps_the_desktop_reader_and_preserves_parent_draft() {
    for width in [390., 1210.] {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        let owner = app.view.state.chat_id;
        add_reply(&mut app, 1, "Review the save path.");
        app.reader.open_helper(owner, "editor".into());
        app.draft = "Unsent".into();
        let paint = |app: &mut Desktop, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(width, 780.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| eframe::App::update(app, ctx, &mut eframe::Frame::_new_kittest()),
            )
        };
        paint(&mut app, vec![]);
        let reader = paint(&mut app, vec![]);
        let pos = visible_text(&reader, "Reply in parent").unwrap();
        for pressed in [true, false] {
            paint(
                &mut app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: egui::PointerButton::Primary,
                        pressed,
                        modifiers: Default::default(),
                    },
                ],
            );
        }
        let reply = paint(&mut app, vec![]);
        assert_eq!(app.page, Page::Chat);
        assert_eq!(app.reader.open, width > 400.);
        assert_eq!(app.draft, "Unsent");
        assert!(
            visible_text(
                &reply,
                "Sub-agent Rowan · Turn 1 · Task #1  ·  Review the save path."
            )
            .is_some()
        );
        assert!(
            std::iter::from_fn(|| commands.try_recv().ok()).all(|c| !c.starts_with("/ui-submit "))
        );
    }
}

fn frame(
    app: &mut Desktop,
    ctx: &egui::Context,
    width: f32,
    events: Vec<Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(width, 550.),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                if app.page == Page::Subagent {
                    app.subagent_page(ui);
                } else {
                    app.composer_contents(ui);
                }
            });
        },
    )
}

fn click(app: &mut Desktop, ctx: &egui::Context, width: f32, pos: Pos2) -> egui::FullOutput {
    for pressed in [true, false] {
        frame(
            app,
            ctx,
            width,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
        );
    }
    frame(app, ctx, width, vec![]);
    frame(app, ctx, width, vec![])
}

#[test]
fn jump_marks_work_with_one_long_answer_on_phone_and_desktop() {
    for width in [320., 1000.] {
        let dir = tempfile::tempdir().unwrap();
        let (ctx, mut app) = fixture(dir.path(), 0);
        ctx.style_mut(|style| style.animation_time = 0.);
        let reply = (1..=10)
            .map(|i| {
                format!(
                    "## Section {i}\n\n{}\n\n",
                    "This is part of the first answer. ".repeat(16)
                )
            })
            .collect::<String>();
        add_reply(&mut app, 1, &reply);
        app.open_subagent(app.view.state.chat_id, "editor".into());
        frame(&mut app, &ctx, width, vec![]);
        let first = frame(&mut app, &ctx, width, vec![]);
        assert!(visible_text(&first, "Section 1").is_some());
        assert!(visible_text(&first, "Section 10").is_none());
        let marks: Vec<_> = first
            .shapes
            .iter()
            .filter_map(|s| match &s.shape {
                egui::Shape::Rect(r)
                    if r.rect.center().x < 30.
                        && [6., 11.].contains(&r.rect.width())
                        && [2., 3.].contains(&r.rect.height()) =>
                {
                    Some(r.rect.center())
                }
                _ => None,
            })
            .collect();
        assert!(marks.len() >= 10, "{width} · {marks:?}");
        let last = click(&mut app, &ctx, width, *marks.last().unwrap());
        assert!(visible_text(&last, "Section 10").is_some(), "{width}");
        let first = click(&mut app, &ctx, width, marks[0]);
        assert!(visible_text(&first, "Section 1").is_some());
    }
}

#[test]
fn sections_distinguish_revisions_without_parsing_code_as_headings() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    ctx.style_mut(|style| style.animation_time = 0.);
    for i in [1, 2] {
        add_reply(
            &mut app,
            i,
            "## Plan\n\n```rust filename=src/ui.rs\n# fake heading\n```",
        );
    }
    app.open_subagent(app.view.state.chat_id, "editor".into());
    frame(&mut app, &ctx, 800., vec![]);
    let out = frame(&mut app, &ctx, 800., vec![]);
    assert!(visible_text(&out, "src/ui.rs").is_some());
    let list = click(
        &mut app,
        &ctx,
        800.,
        visible_text(&out, "Sections").unwrap(),
    );
    assert!(visible_text(&list, "1 · Plan").is_some());
    assert!(visible_text(&list, "1 · src/ui.rs").is_some());
    assert!(visible_text(&list, "1 · fake heading").is_none());
    let file = visible_text(&list, "2 · src/ui.rs").unwrap();
    let out = click(&mut app, &ctx, 800., file);
    assert!(visible_text(&out, "2 · src/ui.rs").is_none());
    assert!(visible_text(&out, "Turn 2").is_some());
}

#[test]
fn reply_is_a_reviewable_quote_in_the_parent_and_never_a_command() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
    app.tx = tx;
    let owner = app.view.state.chat_id;
    add_reply(&mut app, 1, "First line\n/cancel");
    add_reply(&mut app, 2, "New version");
    app.draft = "Please revise this.".into();
    app.open_subagent(owner, "editor".into());
    frame(&mut app, &ctx, 800., vec![]);
    let out = frame(&mut app, &ctx, 800., vec![]);
    click(
        &mut app,
        &ctx,
        800.,
        visible_text(&out, "Reply in parent").unwrap(),
    );
    assert_eq!(app.page, Page::Chat);
    assert_eq!(app.draft, "Please revise this.");
    assert!(commands.try_recv().is_err());
    assert!(app.helper_quotes.contains_key(&owner));
    app.submit_chat(submission::Intent::Send);
    let prompt = commands.try_recv().unwrap();
    assert_eq!(
        prompt,
        format!(
            "/ui-submit 1 {owner} > Sub-agent Rowan · Turn 1 · Task #1\n> First line\n> /cancel\n\nPlease revise this."
        )
    );
    assert!(app.helper_quotes.is_empty());
    assert!(commands.try_recv().is_err());
}

#[test]
fn stale_or_incomplete_replies_are_not_sent_and_remote_followups_keep_their_owner() {
    let dir = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(dir.path(), 0);
    let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
    app.tx = tx;
    let owner = app.view.state.chat_id;
    let id = add_reply(
        &mut app,
        1,
        "A short answer.\n```spindle-tool\n{\"v\":1,\"id\":\"c1\",\"tool\":\"read\",\"args\":{\"path\":\"private.txt\"}}\n```",
    );
    app.reply_to_helper(&ctx, owner + 1, &id);
    app.view.state.thread.helper_runs[0].status = HelperStatus::Running;
    app.reply_to_helper(&ctx, owner, &id);
    assert!(app.helper_quotes.is_empty());
    app.view.state.thread.helper_runs[0].status = HelperStatus::Completed;
    app.reply_to_helper(&ctx, owner, &id);
    assert!(app.helper_quotes.contains_key(&owner));
    app.view
        .remote_threads
        .insert(owner, submission::tests::watched_chat());
    app.draft = "/cancel".into();
    app.submit_chat(submission::Intent::Send);
    let message = commands.try_recv().unwrap();
    let (dest, host, _, action): (u64, String, String, crate::sync::thread_live::Action) =
        serde_json::from_str(message.split_once("/on-host ").unwrap().1).unwrap();
    assert_eq!(dest, owner);
    assert_eq!(host, "workstation");
    let crate::sync::thread_live::Action::Queue(prompt) = action else {
        panic!("incorrect host action")
    };
    assert!(prompt.contains("> A short answer."));
    assert!(prompt.ends_with("\n\n/cancel"));
    assert!(!prompt.contains("private.txt"));
    app.reject_all_submissions();
    assert_eq!(app.draft, prompt);
}
