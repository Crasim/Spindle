use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};
use std::fs;

#[test]
fn attachment_batch_is_atomic_handles_duplicate_names_and_combines_overflow() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path().canonicalize()?;
    let (_, mut app) = fixture(&root, 0);
    let id = app.view.state.chat_id;
    fs::create_dir(root.join("nested"))?;
    let mut names = BTreeSet::from([PathBuf::from("東京.md"), PathBuf::from("nested/東京.md")]);
    fs::write(root.join("東京.md"), "one 🫠")?;
    assert!(app.attach_notes(id, &root, &names).is_err());
    assert!(!app.paste_drafts.files.contains_key(&id));
    fs::write(root.join("nested/東京.md"), "two 🧵")?;
    assert!(app.attach_text("東京.md".into(), "original".into()));
    app.attach_notes(id, &root, &names)?;
    let drafts = &app.paste_drafts.files[&id];
    assert_eq!(drafts.len(), 3);
    assert_eq!(drafts[0].body, "original");
    assert_eq!(
        drafts
            .iter()
            .map(|d| &d.name)
            .collect::<BTreeSet<_>>()
            .len(),
        3
    );
    for i in 1..=12 {
        let path = PathBuf::from(format!("note{i}.md"));
        fs::write(root.join(&path), format!("note{i}"))?;
        names.insert(path);
    }
    app.attach_notes(id, &root, &names)?;
    let drafts = &app.paste_drafts.files[&id];
    assert_eq!(drafts.len(), 4);
    let all = &drafts[3].body;
    assert!(all.contains("one 🫠") && all.contains("two 🧵") && all.contains("note12"));
    let full = vec![Draft::default(); pastes::MAX_FILES];
    assert!(prepare(&root, &names, &full).is_err());
    let target = id + 1;
    app.view.state.chats.insert(target, Default::default());
    app.attach_notes(target, &root, &names)?;
    assert_eq!(app.paste_drafts.files[&id].len(), 4);
    assert_eq!(app.paste_drafts.files[&target].len(), 1);
    assert!(app.view.state.chats[&target].history.is_empty());
    Ok(())
}

#[test]
fn small_and_wide_note_selection_respects_filter_and_confirm_cancel() -> Result<()> {
    for width in [390., 1120.] {
        let tmp = tempfile::tempdir()?;
        let root = tmp.path().canonicalize()?;
        let (ctx, mut app) = fixture(&root, 0);
        let book = &mut app.notebook;
        book.root = Some(root.clone());
        book.filter = "Test".into();
        for name in ["Test A.md", "Test B.md", "Keep.md"] {
            fs::write(root.join(name), "α 🧵")?;
            book.files.push(NoteCard {
                path: name.into(),
                excerpt: String::new(),
                stamp: trash::stamp(&root.join(name)),
            });
        }
        let mut frame = |events| {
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
                    egui::CentralPanel::default().show(ctx, |ui| app.notes_page(ui));
                },
            )
        };
        let mut click = |label: &str| {
            let output = frame(vec![]);
            let pos = visible_text(&output, label)
                .unwrap_or_else(|| panic!("missing {label} at {width}"));
            let button = |pressed| egui::Event::PointerButton {
                pos,
                pressed,
                button: egui::PointerButton::Primary,
                modifiers: Default::default(),
            };
            frame(vec![egui::Event::PointerMoved(pos), button(true)]);
            frame(vec![button(false)]);
        };
        for label in [
            "Select",
            "Select all",
            "2 selected",
            "Remove…",
            "Cancel",
            "Attach to…",
            "Back to selection",
        ] {
            click(label);
        }
        assert_eq!(app.notebook.bulk.paths.len(), 2);
        assert!(!app.notebook.bulk.paths.contains(Path::new("Keep.md")));
        assert!(!app.notebook.bulk.confirm && !app.notebook.bulk.moving());
        assert_eq!(notebook::list(&root)?.len(), 3);
    }
    Ok(())
}

#[test]
fn utf16_files_and_bounded_previews_keep_astral_characters() -> Result<()> {
    let tmp = tempfile::tempdir()?;
    let path = tmp.path().join("🧵.md");
    let s = "🌍 नमस्ते 世界 e\u{301} 👩🏽‍💻";
    for little in [false, true] {
        let bytes: Vec<_> = format!("\u{feff}{s}")
            .encode_utf16()
            .flat_map(|n| {
                if little {
                    n.to_le_bytes()
                } else {
                    n.to_be_bytes()
                }
            })
            .collect();
        fs::write(&path, &bytes)?;
        assert_eq!(pastes::file_text(&path)?, s);
        assert_eq!(notebook::read(tmp.path(), Path::new("🧵.md"))?, s);
        notebook::save(tmp.path(), Path::new("🧵.md"), s, "changed 🎈")?;
        assert_eq!(&fs::read(&path)?[..2], &bytes[..2]);
        assert_eq!(
            notebook::read(tmp.path(), Path::new("🧵.md"))?,
            "changed 🎈"
        );
        assert!(notebook::save(tmp.path(), Path::new("🧵.md"), s, "stale").is_err());
        fs::write(&path, &bytes)?;
        assert_eq!(crate::conversation_import::load_batch(&path)?.notes[0].1, s);
        assert_eq!(crate::documents::decode_prefix(&bytes[..4], true)?, "");
        assert!(crate::documents::decode(&bytes[..4]).is_err());
    }
    assert_eq!(
        crate::documents::decode_prefix(&s.as_bytes()[..3], true)?,
        ""
    );
    Ok(())
}
