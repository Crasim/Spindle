use super::*;
use egui::{Event, Pos2};
use std::collections::BTreeMap;

fn frame(
    pane: &mut Pane,
    root: &Path,
    state: &crate::state::State,
    ctx: &egui::Context,
    events: Vec<Event>,
) -> BTreeMap<String, Pos2> {
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(360., 640.),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                pane.show(ui, true, state, root);
            });
        },
    );
    out.shapes
        .into_iter()
        .filter_map(|s| match s.shape {
            egui::Shape::Text(t) => {
                Some((t.galley.text().to_owned(), t.pos + t.galley.size() * 0.5))
            }
            _ => None,
        })
        .collect()
}

#[test]
fn viewer_cycles_adjacent_diffs_and_keeps_restore_separate() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("sample.rs");
    for (i, text) in ["first\n", "second\n", "third\n"].iter().enumerate() {
        crate::file_history::write(&path, text.as_bytes(), i != 0)?;
    }
    let state = crate::state::State::default();
    let mut pane = Pane::open(&path, &state, tmp.path())?;
    let ctx = egui::Context::default();
    let mut labels = frame(&mut pane, tmp.path(), &state, &ctx, vec![]);
    assert!(labels.contains_key("Diff 2 of 2"));
    assert!(pane.step.text.contains("-second\n+third\n"));
    for (button, expected) in [
        ("‹", "-first\n+second\n"),
        ("›", "-second\n+third\n"),
        ("›", "-first\n+second\n"),
    ] {
        let pos = labels[button];
        for pressed in [true, false] {
            frame(
                &mut pane,
                tmp.path(),
                &state,
                &ctx,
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
        labels = frame(&mut pane, tmp.path(), &state, &ctx, vec![]);
        assert!(pane.step.text.contains(expected), "{}", pane.step.text);
        assert_eq!(std::fs::read_to_string(&path)?, "third\n");
        assert!(!labels.contains_key("Restore this version"));
    }
    let pos = labels["Restore…"];
    for pressed in [true, false] {
        frame(
            &mut pane,
            tmp.path(),
            &state,
            &ctx,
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
    assert!(pane.restore_mode && !pane.confirming);
    assert!(
        pane.comparison
            .unwrap()
            .diff
            .unwrap()
            .contains("-first\n+third\n")
    );
    Ok(())
}

#[test]
fn recorded_and_exported_patches_open_without_a_saved_version() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path();
    std::fs::create_dir(root.join("src"))?;
    let path = root.join("src/new.js");
    std::fs::write(&path, "new\n")?;
    let patch = "--- a/src/new.js\n+++ b/src/new.js\n@@ -0,0 +1 @@\n+new\n";
    std::fs::write(root.join("src/new.js.patch"), patch)?;
    let mut state = crate::state::State::default();
    state
        .thread
        .turns
        .entry(1)
        .or_default()
        .edits
        .push(crate::edit_summary::Edit::between(
            "src/new.js",
            b"",
            b"new\n",
        ));
    let mut pane = Pane::open(&path, &state, root)?;
    assert_eq!(pane.versions.len(), 0);
    assert_eq!(pane.count(Source::Chat), 1);
    assert!(pane.step.text.contains("+new"));
    assert_eq!(pane.count(Source::Patches), 1);
    pane.source = Source::Patches;
    pane.load_step()?;
    assert_eq!(pane.step.text, patch);
    assert!(recorded::patches(&state, root, &root.join("other/new.js")).is_empty());
    Ok(())
}

#[test]
fn unified_headers_stay_neutral_and_literal_plus_and_minus_lines_have_color() {
    use notes::DiffTone::*;
    let patch = "--- a/f\n+++ b/f\n@@ -1,2 +1,2 @@\n--- old\n+++ new\n context\n";
    let tones: Vec<_> = notes::diff_lines(patch).map(|(_, tone)| tone).collect();
    assert_eq!(tones, [Header, Header, Hunk, Removed, Added, Body]);
    assert!(Added.color().g() > Added.color().r());
    assert!(Removed.color().r() > Removed.color().g());
}
