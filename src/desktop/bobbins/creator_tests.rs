use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};
use egui::{Event, Modifiers, PointerButton, Pos2};

/// Exercise the same native controls as a first-time owner. The live Ollama test
/// passes the command produced here directly to Spindle's engine.
pub(crate) fn launch_test_forge(
    dir: &std::path::Path,
    model: &str,
    opening: &str,
    width: f32,
) -> String {
    let (ctx, mut app) = fixture(dir, 0);
    let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
    app.tx = tx;
    app.view.models = vec![model.into()];
    app.view.state.model = model.into();
    app.bobbins.projects = Some(Vec::new());
    let frame = |app: &mut Desktop, events| {
        ctx.run(
            egui::RawInput {
                screen_rect: Some(egui::Rect::from_min_size(
                    Pos2::ZERO,
                    egui::vec2(width, 2000.),
                )),
                events,
                ..Default::default()
            },
            |ctx| {
                egui::CentralPanel::default().show(ctx, |ui| app.bobbins_page(ui));
            },
        )
    };
    let click = |app: &mut Desktop, label: &str| {
        frame(app, vec![]);
        let page = frame(app, vec![]);
        let pos =
            visible_text(&page, label).unwrap_or_else(|| panic!("Missing {label} at {width}"));
        for pressed in [true, false] {
            frame(
                app,
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        button: PointerButton::Primary,
                        pressed,
                        modifiers: Modifiers::NONE,
                    },
                ],
            );
        }
    };
    click(&mut app, "New Bobbin");
    click(&mut app, "Forge · Workshop");
    let editor = app.bobbins.editor.as_mut().expect("native creator");
    assert_eq!(editor.draft.form, crate::bobbins::Form::Forge);
    assert!(!editor.imported);
    editor.greeting = opening.into();
    assert!(commands.try_recv().is_err());
    click(&mut app, "Bring online and start interview");
    let command = commands
        .try_recv()
        .expect("one command should create Forge and start the interview");
    assert!(commands.try_recv().is_err());
    command
}

#[test]
fn interview_renders_saved_speakers_and_sends_multiline_answers() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    for width in [360., 1100.] {
        let (ctx, mut app) = fixture(dir.path(), 0);
        let (tx, mut commands) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.bobbins.projects = Some(vec![]);
        app.bobbins.select("pip", Tab::Overview);
        let state = &mut app.view.state;
        state.bobbins.profiles.insert("pip".into(),serde_json::from_value(json!({
            "revision":1,"draft":{"name":"Pip","purpose":"Collect decisions","model":"one","picture":"Companion","continuity":true},
            "paused":false,"archived":false,"pinned":false,"nearby":false,"assignments":{}
        }))?);
        let chat = crate::bobbins::queue(
            state,
            &["one".into()],
            "pip",
            None,
            Some("Collect decisions"),
            0,
            0,
        )?;
        let run = state.bobbins.runs.get_mut(&chat).unwrap();
        run.interview = true;
        run.awaiting_answer = Some(2);
        let convo = state.chats.get_mut(&chat).unwrap();
        for text in ["Collect decisions", "Answer to “Which project?”\nWakeward"] {
            convo
                .history
                .push(crate::ollama::Message::new("user", text));
        }
        convo.thread.questions.push(crate::state::ChatQuestion {
            id: 42,
            row: 1,
            prompt: "What format?".into(),
            choices: vec![],
            model: "one".into(),
        });
        let height = std::cell::Cell::new(800.);
        let frame = |app: &mut Desktop, events| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(width, height.get()),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.bobbins_page(ui);
                    });
                },
            )
        };
        let click = |app: &mut Desktop, pos| {
            for pressed in [true, false] {
                frame(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: PointerButton::Primary,
                            modifiers: Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        frame(&mut app, vec![]);
        let page = frame(&mut app, vec![]);
        let position =
            |label| visible_text(&page, label).unwrap_or_else(|| panic!("No {label} at {width}"));
        assert!(position("Which project?").x < position("Wakeward").x);
        assert!(position("What format?").y > position("Wakeward").y);
        click(&mut app, position("Your reply…"));
        let response = "A checklist\nInclude reasons and follow-up decisions.".to_owned();
        if width == 360. {
            // Simulate a phone keyboard covering the lower part of the screen.
            height.set(440.);
        }
        frame(&mut app, vec![Event::Paste(response.clone())]);
        for _ in 0..24 { frame(&mut app, vec![]); }
        let page = frame(&mut app, vec![]);
        assert!(visible_text(&page, "Draft brief now").is_some(), "hidden by keyboard at {width}");
        click(&mut app, visible_text(&page, "Send").unwrap());
        let msg = commands.try_recv()?;
        let cmd: Value = serde_json::from_str(msg.strip_prefix("/bobbin ").unwrap())?;
        assert_eq!(cmd["value"], response);
        assert_eq!(cmd["question"], 42);
        assert!(commands.try_recv().is_err());
        height.set(360.);
        frame(&mut app, vec![]);
        frame(&mut app, vec![
            Event::PointerMoved(Pos2::new(width / 2., 40.)),
            Event::MouseWheel { unit: egui::MouseWheelUnit::Point,
                delta: egui::vec2(0., -1500.), modifiers: Modifiers::NONE },
        ]);
        for _ in 0..24 { frame(&mut app, vec![]); }
        let bottom = frame(&mut app, vec![]);
        assert!(visible_text(&bottom, "Open conversation").is_some(), "clipped at {width}");
    }
    Ok(())
}

#[test]
fn native_creation_needs_no_import_or_opening_message() {
    let dir = tempfile::tempdir().unwrap();
    for width in [390., 980.] {
        let cmd = launch_test_forge(dir.path(), "local-test", "", width);
        let setup: Value = serde_json::from_str(cmd.strip_prefix("/bobbin ").unwrap()).unwrap();
        assert_eq!(setup["action"], "save");
        assert_eq!(setup["draft"]["name"], "Forge");
        assert_eq!(setup["draft"]["model"], "local-test");
        assert_eq!(setup["assignments"][0]["title"], "Review a build");
        assert!(!setup["interview"].as_str().unwrap().is_empty());
    }
}

#[test]
fn review_in_notes_requires_explicit_selection_for_conflicts() -> anyhow::Result<()> {
    use crate::bobbins::journal::{Book, Change};
    let mut book = Book::default();
    let key = book.insert("User note", "Blue\nBoat", Some("User.md".into()))?;
    let change: Change = serde_json::from_value(json!({"id":"rev","text":"Green\nRaft","chat":1}))?;
    for width in [360., 980.] {
        let ctx = egui::Context::default();
        let frame = |events, dirty| {
            let mut command = None;
            let output = ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(width, 540.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        command = workspace::review_suggestions(
                            ui,
                            &key,
                            &book.pages[&key],
                            &change,
                            Some("Amber\nBoat"),
                            dirty,
                        );
                    });
                },
            );
            (output, command)
        };
        let click = |pos, dirty| {
            let events = |pressed| {
                vec![
                    Event::PointerMoved(pos),
                    Event::PointerButton {
                        pos,
                        pressed,
                        button: PointerButton::Primary,
                        modifiers: Modifiers::NONE,
                    },
                ]
            };
            frame(events(true), dirty);
            frame(events(false), dirty).1
        };
        frame(vec![], true);
        let page = frame(vec![], true).0;
        assert!(visible_text(&page, "Replace my edit · Line 1").is_some());
        assert!(click(visible_text(&page, "Merge selected (1)").unwrap(), true).is_none());
        let page = frame(vec![], false).0;
        let result = click(visible_text(&page, "Merge selected (1)").unwrap(), false).unwrap();
        assert_eq!(result["selected"], json!([1]));
        assert_eq!(result["saved_hash"], crate::tools::hash(b"Amber\nBoat"));
        let page = frame(vec![], false).0;
        click(
            visible_text(&page, "Replace my edit · Line 1").unwrap(),
            false,
        );
        let page = frame(vec![], false).0;
        assert!(visible_text(&page, "Merge selected (2)").is_some());
    }
    Ok(())
}

#[test]
fn appearance_defaults_respect_a_personal_choice() {
    use crate::bobbins::Form;
    let mut editor = Editor::new(
        None,
        None,
        Draft {
            picture: Picture::Companion,
            ..Default::default()
        },
        false,
    );
    editor.select_form(Form::Orbit);
    assert!(editor.draft.shows_sigil());
    editor.select_form(Form::Forge);
    assert!(!editor.draft.shows_sigil());
    editor.select_form(Form::Bastion);
    assert!(editor.draft.shows_sigil());
    editor.follow_form = false;
    editor.draft.sigil_badge = false;
    editor.select_form(Form::Orbit);
    assert!(!editor.draft.shows_sigil());
}
