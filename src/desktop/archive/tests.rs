use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};
use egui::{Event, Pos2};

#[test]
fn archive_filters_selection_and_requires_confirmation_on_phone_and_desktop() {
    let root = tempfile::tempdir().unwrap();
    for width in [320., 1060.] {
        let (ctx, mut app) = fixture(root.path(), 0);
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        app.tx = tx;
        app.navigate_to(Page::Archive);
        let path = root.path().join("Plans");
        let state = &mut app.view.state;
        state.archived_projects.insert(path.clone());
        for (id, name, archived) in [(11, "One", true), (12, "Two", true), (13, "Three", false)] {
            let mut chat = crate::state::Conversation::default();
            chat.thread.title = name.to_owned();
            chat.thread.archived = archived;
            if id != 11 {
                chat.thread.project = Some(path.clone());
            }
            state.chats.insert(id, chat);
        }
        let entries = Entries::collect(state);
        assert_eq!(entries.projects[&path], [13, 12]);
        assert_eq!(entries.chats, [12, 11]);
        let draw = |app: &mut Desktop, events: Vec<Event>| {
            ctx.run(
                egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        Pos2::ZERO,
                        egui::vec2(width, 830.),
                    )),
                    events,
                    ..Default::default()
                },
                |ctx| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        app.archive_page(ui);
                        assert!(ui.min_rect().width() <= width);
                    });
                },
            )
        };
        let click = |app: &mut Desktop, label: &str| {
            let out = draw(app, vec![]);
            let pos =
                visible_text(&out, label).unwrap_or_else(|| panic!("missing {label} at {width}"));
            for pressed in [true, false] {
                draw(
                    app,
                    vec![
                        Event::PointerMoved(pos),
                        Event::PointerButton {
                            pos,
                            pressed,
                            button: egui::PointerButton::Primary,
                            modifiers: egui::Modifiers::NONE,
                        },
                    ],
                );
            }
        };
        draw(&mut app, vec![]);
        click(&mut app, "Select idle chats");
        assert_eq!(app.archive.selected, BTreeSet::from([11, 12]));
        click(&mut app, "Delete selected…");
        assert!(app.archive.confirm && rx.try_recv().is_err());
        app.archive.filter = "one".into();
        draw(&mut app, vec![]);
        assert_eq!(app.archive.selected, BTreeSet::from([11]));
        assert!(!app.archive.confirm);
        click(&mut app, "Delete…");
        assert!(app.archive.confirm && rx.try_recv().is_err());
        click(&mut app, "Delete chats");
        assert_eq!(rx.try_recv().unwrap(), "/archive-cleanup [11]");
        app.archive.filter.clear();
        click(&mut app, "Restore project");
        assert_eq!(
            rx.try_recv().unwrap(),
            format!("/project-archive {}", serde_json::json!([path, false]))
        );
        assert!(rx.try_recv().is_err());
    }
}
