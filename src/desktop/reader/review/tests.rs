use super::*;
use crate::state::State;
use egui::{Event, Pos2};
use std::time::{Duration, Instant};

#[test]
fn type_navigation_subfolders_and_layout_preserve_selection() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("child"))?;
    for path in [
        "a.cfg",
        "a.png",
        "a.json",
        "child/a.json",
        "child/s.log",
        "child/b.CFG",
    ] {
        fs::write(root.join(path), "[zone]\nsize=42")?;
    }
    let library = crate::desktop::side_tabs::Library::fixture(root)?;
    let first = root.join("a.cfg");
    let mut deck = Review::default();
    deck.select(library.review_paths(&first, false), &first, None);
    assert_eq!(deck.position(), (0, 1));
    deck.refresh(library.review_paths(&first, true));
    assert_eq!(deck.position().1, 2);
    deck.step(true);
    assert_eq!(deck.current(), Some(root.join("child/b.CFG").as_path()));
    deck.step(true);
    assert_eq!(deck.current(), Some(first.as_path()));
    deck.filter(Cycle::Pictures);
    deck.details = true;
    assert_eq!(deck.showing(), Some(root.join("a.json").as_path()));
    let bounds = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(1000., 600.));
    let layout = Layout {
        beside: Some(false),
        vertical: Some(0.5),
        horizontal: None,
    };
    let (l, p) = split_regions(bounds, true, false, &layout);
    assert_eq!(l.unwrap().height(), 300.);
    assert_eq!(p.unwrap().width(), 1000.);
    Ok(())
}

#[test]
fn log_tail_keeps_utf8_and_color_spans_and_large_cfg_is_bounded() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let p = dir.path().join("run.log");
    fs::write(
        &p,
        format!("INFO: begin\n{}\nERROR: final 🔥", "界".repeat(40000)),
    )?;
    let Ok(Content::Log(start, end)) = read(&p, Some(&p), None, Some(dir.path())) else {
        panic!()
    };
    assert!(start.starts_with("INFO") && end.ends_with("final 🔥") && !end.contains('�'));
    fs::write(&p, b"size=100 km\xb2")?;
    assert!(matches!(read(&p,Some(&p),None,None),Ok(Content::Text(s)) if s=="size=100 km²"));
    fs::write(&p, b"\x08\x00\xfe\xff\x01")?;
    assert!(matches!(
        read(&p, Some(&p), None, None),
        Ok(Content::Binary(_))
    ));
    for (path, s) in [
        ("a.log", "12:03 WARN error INFO"),
        ("a.cfg", "[section]\nx=42 # annotation"),
        ("v.gd", "func init(): # hi"),
        ("m.gdshader", "uniform vec3 glow; // hi"),
    ] {
        let syntax = Syntax::for_file(Path::new(path));
        for dark in [true, false] {
            let layout = syntax.layout(s, dark);
            assert_eq!(s, layout.text);
            assert!(layout.sections.len() >= 3);
        }
    }
    Ok(())
}

#[test]
#[ignore = "read-only review against a user-selected game folder"]
fn game_review_folder() -> anyhow::Result<()> {
    let root = PathBuf::from(std::env::var("SPINDLE_GAME_REVIEW_ROOT")?);
    let library = crate::desktop::side_tabs::Library::fixture(&root)?;
    let items = library.review_paths(&root.join("captures/air.cfg"), true);
    println!("{} indexed files", items.len());
    for ext in [
        "log",
        "cfg",
        "gd",
        "gdshader",
        "gdshaderinc",
        "tscn",
        "godot",
        "res",
        "ctex",
        "scn",
        "glb",
        "jpg",
        "png",
        "mp4",
    ] {
        let Some(first) = items.iter().find(|p| extension(p) == ext) else {
            continue;
        };
        let mut deck = Review::default();
        deck.select(items.clone(), first, None);
        deck.filter(Cycle::Type(ext.into()));
        deck.loop_files = true;
        let n = deck.position().1;
        let mut seen = std::collections::BTreeSet::new();
        let mut ok = 0;
        let mut binary = 0;
        for i in 0..n {
            let p = deck.current().unwrap();
            assert_eq!(extension(p), ext);
            assert!(seen.insert(p.to_owned()));
            if !matches!(ext, "png" | "jpg") || i == 0 || i == n - 1 {
                let preview = read(p, Some(p), None, Some(&root));
                assert!(preview.is_ok(), "Preview failed for {ext} item {i}");
                if matches!(preview, Ok(Content::Binary(_))) {
                    binary += 1;
                }
                if matches!(ext, "cfg" | "gd" | "gdshader" | "gdshaderinc")
                    || (ext == "log" && p.parent() == Some(root.join("captures").as_path()))
                {
                    assert!(
                        matches!(preview, Ok(Content::Text(_) | Content::Log(..))),
                        "Unexpected binary at {ext} item {i}"
                    );
                }
                ok += 1;
            }
            deck.step(true);
        }
        assert_eq!(deck.current(), Some(first.as_path()));
        println!("{ext} · {n} positions · {ok} previews ({binary} binary)");
    }
    Ok(())
}

#[test]
fn only_links_known_chat_outputs() {
    let names = vec![
        "Stories/day1/one.png".into(),
        "Stories/day1/two.json".into(),
    ];
    for p in ["Stories/day1", "Stories/day1/", "artifacts/Stories/day1"] {
        assert_eq!(linked_folder(p, &names).as_deref(), Some("Stories/day1/"));
    }
    for p in [
        "/Stories",
        "Stories/day",
        "../Stories",
        "C:/Stories",
        "private",
        "https://Stories",
        "Stories/day1/one.png",
    ] {
        assert_eq!(linked_folder(p, &names), None);
    }
}

#[test]
fn keyboard_review_respects_text_focus_and_images_only() {
    let root = tempfile::tempdir().unwrap();
    let (ctx, mut app) = crate::desktop::transcript_tests::fixture(root.path(), 0);
    app.navigate_to(crate::desktop::Page::Chat);
    app.reader.open = true;
    app.reader.tab = Tab::Library;
    app.reader.reviews.library.select(
        vec!["first.png".into(), "first.json".into(), "last.png".into()],
        Path::new("first.png"),
        None,
    );
    let mut step = |editing| {
        let events = [true, false].map(|pressed| egui::Event::Key {
            key: egui::Key::ArrowRight,
            physical_key: None,
            pressed,
            repeat: false,
            modifiers: egui::Modifiers::NONE,
        });
        let _ = ctx.run(
            egui::RawInput {
                events: events.into(),
                ..Default::default()
            },
            |ctx| {
                ctx.memory_mut(|m| {
                    if editing {
                        m.request_focus(egui::Id::new("editor"))
                    } else {
                        m.stop_text_input()
                    }
                });
                app.keyboard_input(ctx);
                assert_eq!(ctx.input(|i| i.key_pressed(egui::Key::ArrowRight)), editing);
            },
        );
        app.reader.reviews.library.position()
    };
    assert_eq!(step(true), (0, 2));
    assert_eq!(step(false), (1, 2));
    assert_eq!(step(false), (1, 2));
}

#[test]
fn stepping_respects_order_and_images_skip_sidecars() {
    let mut review = Review::default();
    let items = [
        "take1.json",
        "take1.png",
        "take2.JSON",
        "take2.PNG",
        "readme.txt",
    ]
    .map(PathBuf::from)
    .to_vec();
    review.select(items, Path::new("take1.png"), Some(false));
    assert_eq!(review.position(), (0, 2));
    review.details = true;
    assert_eq!(review.showing(), Some(Path::new("take1.json")));
    review.go(1);
    assert_eq!(review.showing(), Some(Path::new("take2.PNG")));
    review.details = true;
    assert_eq!(review.showing(), Some(Path::new("take2.JSON")));
    review.filter(Cycle::All);
    assert_eq!(review.position(), (3, 5));
    review.go(4);
    assert_eq!(review.current(), Some(Path::new("readme.txt")));
    review.select(vec![], Path::new("readme.txt"), Some(false));
    assert!(review.current().is_none());
}

#[test]
fn narrow_layout_and_focus_keep_controls_reachable() {
    for (w, h) in [
        (260., 640.),
        (380., 730.),
        (720., 500.),
        (1100., 850.),
        (360., 280.),
    ] {
        let full = egui::Rect::from_min_size(Pos2::ZERO, egui::vec2(w, h));
        let (list, view) = regions(full, true, false);
        if h >= 360. {
            assert!(!list.unwrap().intersects(view.unwrap()));
            assert!(list.unwrap().width() >= 250. && view.unwrap().height() >= 200.);
        }
        assert_eq!(regions(full, true, true), (None, Some(full)));
        assert_eq!(regions(full, false, false), (Some(full), None));
    }
}

#[test]
fn static_preview_has_bounds_and_does_not_follow_an_outside_file() -> anyhow::Result<()> {
    let tmp = tempfile::tempdir()?;
    let root = tmp.path().join("project");
    fs::create_dir(&root)?;
    let page = tmp.path().join("outside.html");
    fs::write(&page, "<script>throw 1</script>")?;
    assert!(read(&page, Some(&page), None, Some(&root)).is_err());
    assert!(
        matches!(read(&page,Some(&page),None,None),Ok(Content::Text(s)) if s.starts_with("<script>"))
    );
    assert!(short_text(b"raw\0bytes", false).is_err());
    assert!(
        matches!(short_text("界".repeat(MAX_TEXT).as_bytes(),false),Ok(Content::Text(s)) if s.ends_with("64 KB."))
    );
    fs::remove_file(&page)?;
    assert!(read(&page, Some(&page), None, None).is_err());
    assert!(
        matches!(read(&page,Some(&page),Some("saved"),None),Ok(Content::Text(s)) if s=="saved")
    );
    Ok(())
}

fn frame(
    reader: &mut ReaderPane,
    root: &Path,
    ctx: &egui::Context,
    events: Vec<Event>,
    width: f32,
) -> Vec<(String, Pos2)> {
    let state = State::default();
    let out = ctx.run(
        egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                Pos2::ZERO,
                egui::vec2(width, 760.),
            )),
            events,
            ..Default::default()
        },
        |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| reader.browse(ui, root, &state));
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

fn wait_for(
    reader: &mut ReaderPane,
    root: &Path,
    ctx: &egui::Context,
    width: f32,
    name: &str,
) -> Pos2 {
    let deadline = Instant::now() + Duration::from_secs(10);
    loop {
        let labels = frame(reader, root, ctx, vec![], width);
        if let Some((_, p)) = labels.iter().find(|(s, _)| s == name) {
            return *p;
        }
        assert!(Instant::now() < deadline, "missing {name} in {labels:?}");
        std::thread::sleep(Duration::from_millis(8));
    }
}

fn click(reader: &mut ReaderPane, root: &Path, ctx: &egui::Context, width: f32, name: &str) {
    let pos = wait_for(reader, root, ctx, width, name);
    for pressed in [true, false] {
        frame(
            reader,
            root,
            ctx,
            vec![
                Event::PointerMoved(pos),
                Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: egui::Modifiers::NONE,
                },
            ],
            width,
        );
    }
}

#[test]
fn select_preview_and_advance_without_replacing_the_library_or_editor() -> anyhow::Result<()> {
    let dir = tempfile::tempdir()?;
    let root = dir.path();
    fs::create_dir(root.join("story"))?;
    fs::create_dir(root.join("sibling"))?;
    fs::write(root.join("sibling/other.png"), "")?;
    for n in 1..=3 {
        image::RgbImage::new(24, 32).save(root.join(format!("story/scene{n}.png")))?;
        fs::write(
            root.join(format!("story/scene{n}.json")),
            format!(r#"{{"take":{n}}}"#),
        )?;
    }
    for width in [318., 920.] {
        let ctx = egui::Context::default();
        let mut r = ReaderPane::default();
        r.tab = Tab::Library;
        r.dirty = true;
        r.file = root.join("draft.md");
        click(&mut r, root, &ctx, width, "scene1.png");
        assert!(r.reviews.library.current().is_some());
        assert_eq!(r.reviews.library.position(), (0, 3));
        click(&mut r, root, &ctx, width, "→");
        assert_eq!(
            r.reviews.library.current(),
            Some(root.join("story/scene2.png").as_path())
        );
        click(&mut r, root, &ctx, width, "JSON");
        assert_eq!(
            r.reviews.library.showing(),
            Some(root.join("story/scene2.json").as_path())
        );
        click(&mut r, root, &ctx, width, "Focus");
        click(&mut r, root, &ctx, width, "→");
        assert_eq!(
            r.reviews.library.showing(),
            Some(root.join("story/scene3.png").as_path())
        );
        click(&mut r, root, &ctx, width, "List");
        assert!(r.tab == Tab::Library && r.picked.is_none() && r.dirty);
        assert_eq!(r.file, root.join("draft.md"));
        assert!(r.reviews.library.current().is_none());
    }
    Ok(())
}

#[test]
fn source_packages_offer_only_neighboring_exports() {
    let paths = [
        "Props/Gate.uasset",
        "Other/Gate.glb",
        "Props/Gate.fbx",
        "Props/Hut.prefab",
    ]
    .map(PathBuf::from);
    let mut deck = Review::default();
    deck.select(paths.to_vec(), &paths[0], None);
    assert_eq!(deck.companion, Some(2));
    assert_eq!(deck.showing(), Some(paths[0].as_path()));
    deck.select(paths.to_vec(), &paths[3], None);
    assert_eq!(deck.companion, None);
}
#[test]
fn presented_models_cycle_separately_from_old_outputs_and_inputs() {
    let mut reader = ReaderPane::default();
    reader.review_output(
        "a/model.stl".into(),
        None,
        String::new(),
        vec!["a/model.stl".into(), "b/model.fbx".into()],
    );
    let files = [
        ("a/model.stl", false),
        ("a/old.obj", false),
        ("b/model.fbx", true),
        ("b/model.fbx", false),
        ("a/result.log", false),
    ]
    .into_iter()
    .map(|(name, input)| ChatFile {
        name: name.into(),
        input,
        disk: None,
        text: String::new(),
        size: 0,
        changed: false,
    })
    .collect();
    reader.replace_chat_files(files);
    assert_eq!(reader.reviews.files.position(), (0, 2));
    reader.step_review(true);
    assert_eq!(
        reader.reviews.files.current(),
        Some(Path::new("b/model.fbx"))
    );
    reader.step_review(true);
    assert_eq!(
        reader.reviews.files.current(),
        Some(Path::new("a/model.stl"))
    );
    reader.reviews.files.filter(Cycle::Models);
    assert_eq!(reader.reviews.files.position(), (0, 3));
}

#[test]
fn chat_folder_skips_inputs_and_other_stories() {
    let ctx = egui::Context::default();
    let mut reader = ReaderPane::default();
    for (name, input) in [
        ("mix/raw.txt", true),
        ("mix/1.txt", false),
        ("mix/2.txt", false),
        ("other/1.txt", false),
    ] {
        reader.chat_files.push(ChatFile {
            name: name.into(),
            input,
            disk: None,
            text: "a saved text".into(),
            size: 12,
            changed: false,
        });
    }
    reader.open_chat_folder("mix/");
    let root = Path::new(".");
    click(&mut reader, root, &ctx, 370., "1.txt");
    assert_eq!(reader.reviews.files.position(), (0, 2));
    click(&mut reader, root, &ctx, 370., "→");
    assert_eq!(reader.reviews.files.current(), Some(Path::new("mix/2.txt")));
    click(&mut reader, root, &ctx, 370., "Open");
    assert!(matches!(reader.picked,Some(Pick::ChatFile{ref name,..}) if name=="mix/2.txt"));
    reader.clear_reviews();
    assert!(reader.reviews.files.current().is_none());
}

#[test]
#[ignore = "read the two local ComfyUI trial folders"]
fn actual_story_folders() -> anyhow::Result<()> {
    let root = PathBuf::from(std::env::var("SPINDLE_REVIEW_FIXTURE")?);
    let mut dirs = 0;
    for entry in fs::read_dir(&root)? {
        let entry = entry?;
        if !entry.file_type()?.is_dir()
            || !entry
                .file_name()
                .to_string_lossy()
                .starts_with("Story-Trial")
        {
            continue;
        }
        let mut paths = fs::read_dir(entry.path())?
            .filter_map(Result::ok)
            .map(|e| e.path())
            .collect::<Vec<_>>();
        paths.sort();
        let mut deck = Review::default();
        let first = paths
            .iter()
            .find(|p| image_artifact(&p.to_string_lossy()))
            .unwrap()
            .clone();
        deck.select(paths, &first, None);
        let count = deck.position().1;
        assert!(count >= 3);
        for n in 0..count {
            deck.go(n);
            let p = deck.showing().unwrap();
            assert!(matches!(
                read(p, Some(p), None, Some(&root)),
                Ok(Content::Pixels(_))
            ));
            deck.details = true;
            let p = deck.showing().unwrap();
            assert!(matches!(
                read(p, Some(p), None, Some(&root)),
                Ok(Content::Text(_))
            ));
        }
        println!(
            "{} · {count} images and matching JSON",
            entry.file_name().to_string_lossy()
        );
        dirs += 1;
    }
    assert!(dirs >= 2);
    Ok(())
}
