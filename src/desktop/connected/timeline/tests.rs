use super::*;
use crate::libraries::{Action, Controller, issue};
use crate::state::State;
use anyhow::{Context, Result, ensure};

#[test]
fn collapsed_codex_children_stay_nested_but_orphans_and_cycles_stay_visible() {
    let session = |key: &str, parent: &str| Session {
        key: key.into(),
        title: key.into(),
        kind: "codex".into(),
        parent: parent.into(),
        ..Default::default()
    };
    let rows = [
        session("Parent", ""),
        session("Child", "Parent"),
        session("Grandchild", "Child"),
        session("Orphan", "Absent"),
        session("Cycle A", "Cycle B"),
        session("Cycle B", "Cycle A"),
    ];
    let items = rows.iter().collect::<Vec<_>>();
    let ctx = egui::Context::default();
    let lib = Library::default();
    let render = || {
        ctx.run(Default::default(), |ctx| {
            egui::CentralPanel::default().show(ctx, |ui| {
                groups(ui, &lib, &items, "", false);
            });
        })
    };
    let _ = render();
    let frame = render();
    let visible = |name| crate::desktop::transcript_tests::visible_text(&frame, name).is_some();
    assert!(visible("Parent") && visible("Sub-threads · 1"));
    assert!(visible("Orphan") && visible("Cycle A") && visible("Cycle B"));
    assert!(!visible("Child") && !visible("Grandchild"));
}

#[tokio::test]
#[ignore = "Read only an explicitly selected local Claude project, without saving or sharing"]
async fn selected_local_project() -> Result<()> {
    let folder = std::env::var("SPINDLE_TEST_PROJECT")?;
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    let mut ctl = Controller::default();
    let mut state = State::default();
    let mut panel = Panel::default();
    let mut selected = String::new();
    for pass in 0..3 {
        let start = std::time::Instant::now();
        if pass == 0 {
            issue(&tx, Action::Source("claude-code".into(), true));
        } else {
            panel.select(selected.clone(), &tx);
        }
        let cmd = rx.try_recv()?;
        ctl.command(&mut state, cmd.strip_prefix("/library ").unwrap(), &[])?;
        ctl.tick(&mut state);
        ensure!(ctl.busy());
        let book = ctl.wait().await?;
        ctl.finish(&mut state, Ok(book));
        let lib = &state.libraries;
        let files: Vec<_> = lib
            .index
            .entries
            .values()
            .filter(|s| s.folder.eq_ignore_ascii_case(&folder))
            .collect();
        ensure!(!files.is_empty(), "No project found");
        selected = files
            .iter()
            .find(|s| !s.timeline.is_empty())
            .context("No dynamic project")?
            .timeline
            .clone();
        if pass == 0 {
            continue;
        }
        let p = lib.index.timeline.as_deref().context("Missing timeline")?;
        ensure!(
            p.key == selected
                && p.sessions() == files.iter().filter(|s| s.timeline == selected).count()
        );
        ensure!(lib.session(&selected).is_none() && !lib.permits_send(&selected));
        ensure!(lib.shares.is_empty() && lib.branches.is_empty() && state.space.is_none());
        ensure!(p.main.windows(2).all(|v| v[0].at <= v[1].at));
        ensure!(
            p.topics
                .iter()
                .all(|t| t.posts.windows(2).all(|v| v[0].at <= v[1].at)
                    && t.sources.windows(2).all(|v| v[0].at <= v[1].at))
        );
        println!(
            "Pass {pass} in {:?}. Files {} grouped {}. Main {} ({} user). Topics {}. Unlinked {}. Repeated {}. Conflicts {}. Missing {}.",
            start.elapsed(),
            files.len(),
            p.sessions(),
            p.main.len(),
            p.main.iter().filter(|m| m.role == "You").count(),
            p.topics.iter().filter(|t| !t.unlinked).count(),
            p.topics.iter().filter(|t| t.unlinked).count(),
            p.repeats,
            p.conflicts,
            p.missing
        );
        if pass == 1 {
            continue;
        }
        let parts: Vec<_> = p.topics.iter().flat_map(|t| &t.sources).collect();
        println!(
            "Topic posts {}. Reports {}. Agents {}. Multiple parts {:?}.",
            p.topics.iter().map(|t| t.posts.len()).sum::<usize>(),
            parts.iter().map(|s| s.reports.len()).sum::<usize>(),
            parts.iter().map(|s| s.agents.len()).sum::<usize>(),
            p.topics
                .iter()
                .map(|t| t.sources.len())
                .filter(|&n| n > 1)
                .collect::<Vec<_>>()
        );
        let mut frames = 0;
        let mut opened = false;
        let visible = crate::desktop::transcript_tests::visible_text;
        for width in [360., 1150.] {
            let ctx = egui::Context::default();
            for id in std::iter::once("").chain(p.topics.iter().map(|t| t.id.as_str())) {
                panel.navigation.choose(id);
                let input = egui::RawInput {
                    screen_rect: Some(egui::Rect::from_min_size(
                        egui::Pos2::ZERO,
                        egui::vec2(width, 760.),
                    )),
                    ..Default::default()
                };
                let frame = |ctx: &egui::Context, panel: &mut Panel| {
                    egui::CentralPanel::default().show(ctx, |ui| {
                        panel.show_project(ui, lib, &tx, &[]);
                        assert!(
                            ui.min_rect().width() <= width + 1.,
                            "width {} overflow {:?}",
                            width,
                            ui.min_rect()
                        );
                    });
                };
                let _ = ctx.run(input.clone(), |ctx| frame(ctx, &mut panel));
                let out = ctx.run(input.clone(), |ctx| frame(ctx, &mut panel));
                ensure!(!out.shapes.is_empty());
                if id.is_empty() {
                    ensure!(
                        visible(&out, "Main conversation").is_some(),
                        "Missing conversation"
                    );
                    if width < 600. {
                        ensure!(visible(&out, "Browse threads").is_some());
                    }
                } else if !opened
                    && width > 600.
                    && let Some(pos) = visible(&out, "Open original")
                {
                    for pressed in [true, false] {
                        let mut input = input.clone();
                        input.events = vec![
                            egui::Event::PointerMoved(pos),
                            egui::Event::PointerButton {
                                pos,
                                button: egui::PointerButton::Primary,
                                pressed,
                                modifiers: Default::default(),
                            },
                        ];
                        let _ = ctx.run(input, |ctx| frame(ctx, &mut panel));
                    }
                    ensure!(
                        lib.session(&panel.selected).is_some(),
                        "Original did not open"
                    );
                    ensure!(
                        panel.back(&tx) && panel.selected == p.key && panel.navigation.topic == id
                    );
                    opened = true;
                }
                frames += 1;
            }
        }
        ensure!(opened, "No original session button was usable");
        println!(
            "Rendered {frames} project and thread views, verified original and return navigation"
        );
    }
    let p = state.libraries.index.timeline.as_deref().unwrap();
    let incomplete: Vec<_> = p
        .topics
        .iter()
        .flat_map(|t| &t.sources)
        .filter(|s| s.unavailable)
        .map(|s| s.key.clone())
        .collect();
    println!(
        "{} coordinator markers, {} unmatched reply references, {} listed-only threads",
        p.main.iter().filter(|m| m.coordinator.is_some()).count(),
        p.main
            .iter()
            .chain(p.topics.iter().flat_map(|t| &t.posts))
            .filter(|m| m.gap)
            .count(),
        p.topics.iter().filter(|t| t.sources.is_empty()).count()
    );
    for key in incomplete {
        let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
        panel.select(key.clone(), &tx);
        let cmd = rx.try_recv()?;
        ctl.command(&mut state, cmd.strip_prefix("/library ").unwrap(), &[])?;
        ctl.tick(&mut state);
        ensure!(ctl.busy());
        let book = ctl.wait().await?;
        ctl.finish(&mut state, Ok(book));
        let row = state.libraries.session(&key).context("Missing original")?;
        if row.recovered {
            ensure!(
                !row.lines.is_empty()
                    && row.revision.is_empty()
                    && !state.libraries.permits_send(&key)
            );
            println!(
                "Recovered {} visible turns from a damaged session in read-only mode",
                row.lines.len()
            );
        }
    }
    Ok(())
}
