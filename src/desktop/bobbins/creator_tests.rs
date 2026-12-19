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
