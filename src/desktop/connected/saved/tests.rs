use super::*;
use crate::desktop::transcript_tests::{fixture, visible_text};
use crate::state::{Conversation, Store};
use anyhow::{Context, Result, ensure};
use std::path::Path;

fn frame(ctx: &egui::Context, width: f32, mut show: impl FnMut(&mut egui::Ui)) -> egui::FullOutput {
    let input = egui::RawInput {
        screen_rect: Some(egui::Rect::from_min_size(
            egui::Pos2::ZERO,
            egui::vec2(width, 760.),
        )),
        ..Default::default()
    };
    ctx.run(input, |ctx| {
        egui::CentralPanel::default().show(ctx, |ui| show(ui));
    })
}

fn click(ctx: &egui::Context, width: f32, pos: egui::Pos2, mut show: impl FnMut(&mut egui::Ui)) {
    for pressed in [true, false] {
        let input = egui::RawInput {
            screen_rect: Some(egui::Rect::from_min_size(
                egui::Pos2::ZERO,
                egui::vec2(width, 760.),
            )),
            events: vec![
                egui::Event::PointerMoved(pos),
                egui::Event::PointerButton {
                    pos,
                    button: egui::PointerButton::Primary,
                    pressed,
                    modifiers: Default::default(),
                },
            ],
            ..Default::default()
        };
        let _ = ctx.run(input, |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| show(ui));
        });
    }
}

#[test]
fn only_unmodified_dynamic_imports_fold() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (ctx, mut app) = fixture(dir.path(), 0);
    let path = dir.path().to_owned();
    for id in 1..=9 {
        let mut c = Conversation::default();
        c.thread.project = Some(path.clone());
        c.thread.imported_from = Some(format!("claude-code:{id}"));
        if id == 2 {
            c.history.push(crate::ollama::Message::new(
                "user",
                r#"<relay from="coordinator"><note>Task</note></relay>"#,
            ));
            c.history
                .push(crate::ollama::Message::new("assistant", "Progress"));
        }
        let xml = r#"<wake><project id="a" type="project"><message from="human" trigger="true">Check</message></project></wake>"#;
        c.history.push(crate::ollama::Message::new(
            "user",
            match id {
                3 => "ordinary prompt",
                4 => "<wake>broken",
                5 => r#"<wake><project id="b" type="project"/></wake>"#,
                _ => xml,
            },
        ));
        c.thread.pinned = id == 6;
        if id == 7 {
            c.thread.imported_from = Some("branch-claude-code:fork".into());
        }
        if id == 8 {
            c.thread.project = Some(path.join("other"));
        }
        c.thread.title = format!("Saved number {id}");
        app.view.state.insert_import(id, c);
    }
    app.view
        .state
        .chats
        .get_mut(&9)
        .unwrap()
        .history
        .push(crate::ollama::Message::new("assistant", "Newer"));
    app.view.state.unread.insert(1);
    let out = frame(&ctx, 285., |ui| {
        let groups = collect(ui, &app.view, 1..=9);
        assert_eq!(groups.len(), 1);
        assert_eq!(groups[&path].len(), 1);
        let mut hidden = BTreeSet::new();
        controls(ui, &app.view, &path, &groups, &mut None, &mut hidden);
        assert_eq!(hidden, BTreeSet::from([1, 2]));
        assert_eq!(groups[&path]["a"].unread, 1);
        assert_eq!(entry_count(&groups, &path, 9), 8);
        assert_eq!(display_title(&groups, &path, 1), Some("1/2 · Check"));
        assert_eq!(display_title(&groups, &path, 2), Some("2/2 · Check"));
    });
    ensure!(visible_text(&out, "Main conversation").is_some());
    let pos =
        visible_text(&out, "▸ Saved sessions · 2 · 1 unread").context("Missing saved sessions")?;
    click(&ctx, 285., pos, |ui| {
        let groups = collect(ui, &app.view, 1..=9);
        controls(
            ui,
            &app.view,
            &path,
            &groups,
            &mut None,
            &mut BTreeSet::new(),
        );
    });
    let _ = frame(&ctx, 285., |ui| {
        let groups = collect(ui, &app.view, 1..=9);
        let mut hidden = BTreeSet::new();
        controls(ui, &app.view, &path, &groups, &mut None, &mut hidden);
        assert!(hidden.is_empty());
    });
    crate::projects::create(dir.path(), "Example")?;
    app.projects.home = crate::projects::existing(dir.path())?;
    app.projects.home.as_mut().unwrap().path = path;
    let project = frame(&ctx, 1050., |ui| app.project_home(ui));
    ensure!(
        visible_text(&project, "Main conversation").is_some(),
        "Missing project page entry"
    );
    Ok(())
}

#[test]
#[ignore = "Read a selected Spindle snapshot and local Claude project without saving or sending"]
fn saved_project_from_snapshot() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (ctx, mut app) = fixture(dir.path(), 0);
    let root = std::env::var_os("SPINDLE_REVIEW_SNAPSHOT").context("Choose snapshot")?;
    let needle = std::env::var("SPINDLE_REVIEW_PROJECT")?.to_lowercase();
    app.view.state = Store::read_snapshot(Path::new(&root))?;
    let state = &app.view.state;
    let ids: Vec<_> = state
        .chats
        .keys()
        .copied()
        .chain([state.chat_id])
        .filter(|&id| {
            state.thread_data(id).is_some_and(|(t, _)| {
                t.project
                    .as_ref()
                    .is_some_and(|p| p.to_string_lossy().to_lowercase().contains(&needle))
            })
        })
        .collect();
    ensure!(!ids.is_empty());
    let mut groups = Groups::new();
    let _ = frame(&ctx, 280., |ui| {
        groups = collect(ui, &app.view, ids.iter().copied())
    });
    println!(
        "Saved {} groups {} sizes {:?}",
        ids.len(),
        groups.len(),
        groups
            .values()
            .flatten()
            .map(|(_, g)| g.ids.len())
            .collect::<Vec<_>>()
    );
    let (path, channels) = groups
        .iter()
        .next()
        .context("Saved imports were not grouped")?;
    let group = channels.values().next().context("No channel")?;
    let labels: BTreeSet<_> = group.labels.values().collect();
    println!(
        "Distinct display labels {} of {}, generic fallbacks {}",
        labels.len(),
        group.labels.len(),
        labels
            .iter()
            .filter(|s| s.starts_with("Claude session #"))
            .count()
    );
    ensure!(labels.iter().all(|s| !s.contains("</message>")
        && !s.contains("Untitled conversation")
        && !s.contains("The messages below are picked by the coordinator")
        && !s.contains("This session is being continued")));
    let original = state.libraries.enabled.clone();
    let project = crate::projects::existing(path)?.context("Missing project")?;
    app.projects.recent.push(project);
    let out = frame(&ctx, 560., |ui| app.thread_list(ui, true));
    ensure!(
        visible_text(&out, "Main conversation").is_some(),
        "Missing sidebar entry"
    );
    let pos = visible_text(&out, "Main conversation").unwrap();
    click(&ctx, 560., pos, |ui| app.thread_list(ui, true));
    ensure!(app.projects.claude.is_some(), "Preview did not open");
    let start = std::time::Instant::now();
    loop {
        let _ = frame(&ctx, 1000., |ui| app.preview_claude_project(ui));
        let preview = app.projects.claude.as_ref().context("closed")?;
        if let Some(e) = &preview.error {
            anyhow::bail!("{e}");
        }
        if preview.book.is_some() {
            break;
        }
        ensure!(start.elapsed().as_secs() < 120);
        std::thread::sleep(std::time::Duration::from_millis(100));
    }
    let preview = app.projects.claude.as_ref().unwrap();
    let p = preview.book.as_ref().unwrap().timeline.as_ref().unwrap();
    println!(
        "Matched {} copies. Sessions {} main {} tasks {} unlinked {} missing {}.",
        preview.copies.len(),
        p.sessions(),
        p.main.len(),
        p.topics.len(),
        p.topics.iter().filter(|t| t.unlinked).count(),
        p.missing
    );
    ensure!(!p.main.is_empty() && preview.copies.len() == group.ids.len());
    for width in [360., 1120.] {
        let out = frame(&ctx, width, |ui| app.preview_claude_project(ui));
        ensure!(visible_text(&out, "Main conversation").is_some());
    }
    ensure!(original == app.view.state.libraries.enabled);
    let preview = app.projects.claude.as_mut().unwrap();
    let p = preview.book.as_ref().unwrap().timeline.as_ref().unwrap();
    let topic = p
        .topics
        .iter()
        .find(|t| {
            t.sources
                .last()
                .is_some_and(|s| preview.copies.contains_key(&s.key))
        })
        .context("No topic with a saved session")?;
    preview.navigation.topic = topic.id.clone();
    let _ = frame(&ctx, 1120., |ui| app.preview_claude_project(ui));
    let out = frame(&ctx, 1120., |ui| app.preview_claude_project(ui));
    let pos = visible_text(&out, "Open saved chat").context("Missing saved chat link")?;
    click(&ctx, 1120., pos, |ui| app.preview_claude_project(ui));
    ensure!(
        app.page == crate::desktop::Page::Chat,
        "Could not open the saved session"
    );
    Ok(())
}
