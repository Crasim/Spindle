use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};

fn key(key: Key, modifiers: Modifiers) -> Vec<Event> {
    [true, false]
        .map(|pressed| Event::Key {
            key,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers,
        })
        .into()
}
fn draw(
    ctx: &egui::Context,
    app: &mut Desktop,
    width: f32,
    events: Vec<Event>,
) -> egui::FullOutput {
    ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 760.),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            app.keyboard_input(ctx);
            assert!(!app.closing(ctx));
            egui::CentralPanel::default().show(ctx, |ui| {
                if app.page == Page::Settings {
                    app.settings_page(ui);
                } else {
                    ui.text_edit_singleline(&mut app.draft);
                }
            });
        },
    )
}

#[test]
fn registry_defaults_are_unique_parseable_and_match_the_guide() {
    let p = Preferences::default();
    let mut ids = std::collections::HashSet::new();
    for &action in Action::ALL {
        assert!(ids.insert(action.id()));
        if action.supported() && !action.default_key().is_empty() {
            let c = Chord::parse(action.key(&p)).unwrap();
            assert_eq!(c.label(), action.default_key());
            assert_eq!(Action::owner(&p, c), Some(action));
            assert!(action.hint(&p, action.title()).contains(action.key(&p)));
        }
    }
    for &k in Key::ALL {
        let c = Chord::new(k, Modifiers::COMMAND);
        if c.validate().is_ok() {
            assert_eq!(Chord::parse(&c.label()), Some(c));
        }
    }
    assert_eq!(Action::slash(&p, "/model"), "Ctrl+K");
    assert!(
        serde_json::to_value(p)
            .unwrap()
            .get("keyboard_shortcuts")
            .is_none()
    );
}
#[test]
fn guide_and_palette_search_on_phone_and_desktop_preserve_drafts() {
    let tmp = tempfile::tempdir().unwrap();
    for width in [320., 1100.] {
        let (ctx, mut app) = fixture(tmp.path(), 0);
        app.draft = "half written".to_owned();
        draw(&ctx, &mut app, width, key(Key::Slash, Modifiers::COMMAND));
        let out = draw(&ctx, &mut app, width, vec![]);
        assert!(visible_text(&out, "All shortcuts").is_some(), "{width}");
        draw(&ctx, &mut app, width, vec![Event::Text("ctrl+n".into())]);
        let out = draw(&ctx, &mut app, width, vec![]);
        assert!(visible_text(&out, Action::NewChat.title()).is_some());
        assert!(visible_text(&out, Action::Search.title()).is_none());
        draw(&ctx, &mut app, width, key(Key::Escape, Modifiers::NONE));
        assert!(!app.shortcuts.active());
        draw(
            &ctx,
            &mut app,
            width,
            key(Key::P, Modifiers::COMMAND | Modifiers::SHIFT),
        );
        draw(&ctx, &mut app, width, vec![]);
        draw(&ctx, &mut app, width, vec![Event::Text("customize".into())]);
        draw(&ctx, &mut app, width, key(Key::Enter, Modifiers::NONE));
        assert!(app.page == Page::Settings);
        assert_eq!(app.settings_nav.section, Section::Shortcuts);
        assert_eq!(app.draft, "half written");
        assert!(!app.shortcuts.active());
    }
}
#[test]
fn capture_conflict_move_and_reset_use_live_bindings_and_never_trigger_quit() {
    let tmp = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(tmp.path(), 0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.tx = tx;
    app.open_section(Section::Shortcuts);
    app.shortcuts.capture = Some(Action::Search);
    draw(&ctx, &mut app, 1100., key(Key::Q, Modifiers::COMMAND));
    assert_eq!(app.shortcuts.conflict.as_ref().unwrap().1, Action::Quit);
    draw(&ctx, &mut app, 1100., key(Key::Escape, Modifiers::NONE));
    assert!(app.view.state.preferences.keyboard_shortcuts.is_empty());
    app.shortcuts.capture = Some(Action::Search);
    draw(&ctx, &mut app, 1100., key(Key::X, Modifiers::COMMAND));
    assert!(app.shortcuts.feedback.contains("Reserved"));
    draw(&ctx, &mut app, 1100., key(Key::K, Modifiers::COMMAND));
    let (target, owner, binding) = app.shortcuts.conflict.clone().unwrap();
    assert_eq!(owner, Action::Model);
    assert!(rx.try_recv().is_err());
    app.save_binding(target, binding, Some(owner));
    let msg = rx.try_recv().unwrap();
    let saved: Preferences =
        serde_json::from_str(msg.strip_prefix("/preferences ").unwrap()).unwrap();
    assert_eq!(Action::slash(&saved, "/model"), "");
    assert_eq!(Action::Search.hint(&saved, "Find"), "Find (Ctrl+K)");
    draw(&ctx, &mut app, 1100., key(Key::K, Modifiers::COMMAND));
    assert!(app.page == Page::ChatSearch);
    app.propose(Action::Model, "Ctrl+K");
    assert!(app.shortcuts.conflict.is_some());
    app.propose(Action::Search, Action::Search.default_key());
    app.propose(Action::Model, Action::Model.default_key());
    assert!(app.view.state.preferences.keyboard_shortcuts.is_empty());
}
#[test]
fn exact_modifiers_and_context_protect_typing_and_send_keys() {
    let tmp = tempfile::tempdir().unwrap();
    let (ctx, mut app) = fixture(tmp.path(), 0);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    app.tx = tx;
    for (k, m) in [
        (Key::N, Modifiers::COMMAND | Modifiers::SHIFT),
        (Key::ArrowLeft, Modifiers::NONE),
        (Key::S, Modifiers::COMMAND),
        (Key::Enter, Modifiers::COMMAND),
        (Key::Enter, Modifiers::NONE),
    ] {
        let _ = ctx.run(
            egui::RawInput {
                events: key(k, m),
                ..Default::default()
            },
            |ctx| {
                app.keyboard_input(ctx);
                assert!(ctx.input(|i| i.key_pressed(k)));
            },
        );
    }
    assert!(rx.try_recv().is_err());
    draw(&ctx, &mut app, 1000., key(Key::N, Modifiers::COMMAND));
    assert_eq!(rx.try_recv().unwrap(), "/new");
    for (k, m) in [
        (Key::K, Modifiers::CTRL | Modifiers::ALT),
        (Key::A, Modifiers::NONE),
        (Key::Escape, Modifiers::NONE),
    ] {
        assert!(Chord::new(k, m).validate().is_err());
    }
    let p = &mut app.view.state.preferences;
    p.enter_sends = false;
    p.enter_steers = true;
    assert!(reference(p).contains(&("Send while idle", "Ctrl+Enter")));
    assert!(reference(p).contains(&("Queue while working", "Ctrl+Enter")));
    p.enter_steers = false;
    assert!(reference(p).contains(&("Queue while working", "Enter")));
}
