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
        let groups = collect(ui, &app, 1..=9);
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
        let groups = collect(ui, &app, 1..=9);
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
        let groups = collect(ui, &app, 1..=9);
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
fn saved_phone_sidebar_and_inline_links_use_the_same_threads() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (ctx, mut app) = fixture(dir.path(), 0);
    let path = dir.path().to_owned();
    crate::projects::create(&path, "Phone project")?;
    app.projects
        .recent
        .push(crate::projects::existing(&path)?.unwrap());
    let mut rows = Vec::new();
    for (id, task, channel, root) in [
        (11, "Build the bridge", "a", "river"),
        (12, "Repair the ship", "a", ""),
        (13, "Check bridge supports", "a", "river"),
        (14, "Other project", "b", "river"),
    ] {
        let mut c = Conversation::default();
        c.thread.project = Some(path.clone());
        c.thread.imported_from = Some(format!("claude-code:fake-{id}"));
        c.thread.title = task.into();
        let relay = format!(
            r#"<relay from="coordinator" reason="spawn"><note>{task}</note><cited where="timeline" id="ack" author="coordinator" at="2026-01-01T00:01:00Z">I will get started</cited></relay>"#
        );
        let wake = format!(
            r#"<wake><project id="{channel}" type="project"><message id="start" from="human" trigger="true" sent-at="2026-01-01T00:00:00Z">Build a crossing</message><thread ts="{root}"/></project></wake>"#
        );
        for text in [relay, wake] {
            c.history.push(crate::ollama::Message::new("user", text));
        }
        rows.push((id, String::new(), c.history.clone(), None));
        if channel == "a" {
            app.view.state.insert_import(id, c);
        }
    }
    let p = libraries::timeline::Project::from_saved("a", "Example".into(), rows);
    ensure!(p.sessions() == 3 && p.missing == 1 && p.topics.len() == 2 && p.main.len() == 2);
    let sites = p.call_sites();
    ensure!(
        sites.len() == 1 && sites["start"].len() == 2,
        "Do not link every quoted message"
    );
    let ids = (11..=13).map(|id| (id, format!("fake-{id}"))).collect();
    let mut index = libraries::Index::default();
    index.timeline = Some(std::sync::Arc::new(p));
    app.projects.outline = Some(Preview {
        path: path.clone(),
        channel: "a".into(),
        sessions: ids,
        navigation: Default::default(),
        pending: None,
        book: Some(std::sync::Arc::new(index)),
        copies: (11..=13).map(|id| (format!("saved/{id}"), id)).collect(),
        mapped: Default::default(),
        error: None,
    });
    app.drawer = true;
    let sidebar = |ui: &mut egui::Ui, app: &mut crate::desktop::Desktop| {
        app.thread_list(ui, true);
        assert!(ui.min_rect().width() <= 304.);
    };
    let out = frame(&ctx, 304., |ui| sidebar(ui, &mut app));
    let caret = visible_text(&out, "▸").context("missing tree toggle")?;
    click(&ctx, 304., caret, |ui| sidebar(ui, &mut app));
    let out = frame(&ctx, 304., |ui| sidebar(ui, &mut app));
    ensure!(app.drawer && app.projects.claude.is_none());
    ensure!(visible_text(&out, "×2").is_some());
    let item = visible_text(&out, "Repair the ship").context("missing sidebar child")?;
    click(&ctx, 304., item, |ui| sidebar(ui, &mut app));
    ensure!(!app.drawer && app.projects.claude.as_ref().unwrap().navigation.topic == "saved/12");
    let out = frame(&ctx, 320., |ui| app.preview_claude_project(ui));
    ensure!(visible_text(&out, "Open saved chat").is_some());
    app.go_back(&ctx);
    ensure!(
        app.projects
            .claude
            .as_ref()
            .unwrap()
            .navigation
            .topic
            .is_empty()
    );
    let out = frame(&ctx, 320., |ui| app.preview_claude_project(ui));
    ensure!(visible_text(&out, "↳ Repair the ship").is_some());
    let user = visible_text(&out, "You").context("Missing user label")?;
    let model = visible_text(&out, "Claude").context("Missing assistant label")?;
    ensure!(
        user.x > model.x + 20. && user.y < model.y,
        "User and model need separate rows and alignment"
    );
    let link = visible_text(&out, "↳ Build the bridge").context("missing call link")?;
    click(&ctx, 320., link, |ui| app.preview_claude_project(ui));
    ensure!(app.projects.claude.as_ref().unwrap().navigation.topic == "river");
    let out = frame(&ctx, 320., |ui| app.preview_claude_project(ui));
    ensure!(
        app.projects
            .claude
            .as_ref()
            .unwrap()
            .navigation
            .assignment
            .as_deref()
            == Some("saved/11"),
        "A link into a multi-session thread must target the original assignment"
    );
    let back = visible_text(&out, "← Main").context("missing return")?;
    click(&ctx, 320., back, |ui| app.preview_claude_project(ui));
    ensure!(
        app.projects
            .claude
            .as_ref()
            .unwrap()
            .navigation
            .topic
            .is_empty()
    );
    for width in [320., 400., 1250.] {
        let out = frame(&ctx, width, |ui| {
            app.preview_claude_project(ui);
            assert!(ui.min_rect().width() <= width);
        });
        ensure!(visible_text(&out, "Threads · 2").is_some());
        // The fixture includes a rejected session from another channel.
        let summary = visible_text(
            &out,
            if width > 1000. {
                "Summary"
            } else {
                "⚠ Summary"
            },
        )
        .with_context(|| format!("Missing project summary at width {width}"))?;
        if width > 1000. {
            let main = visible_text(&out, "Main conversation").context("Missing main")?;
            ensure!(summary.x > main.x + 700. && summary.x < width);
        }
        ensure!(
            visible_text(&out, "Find a thread").is_none()
                && visible_text(&out, "Repair the ship").is_none()
        );
    }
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
        groups = collect(ui, &app, ids.iter().copied())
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
    let offline = libraries::timeline::Project::from_saved(
        channels.keys().next().unwrap(),
        "Snapshot".into(),
        group
            .ids
            .keys()
            .map(|&id| {
                (
                    id,
                    String::new(),
                    state.thread_data(id).unwrap().1.clone(),
                    None,
                )
            })
            .collect(),
    );
    println!(
        "Saved only: {} sessions, {} unique messages, {} assignments, {} main messages with targets.",
        offline.sessions(),
        offline.main.len(),
        offline.topics.len(),
        offline.call_sites().len()
    );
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
    let sites = p.call_sites();
    let targets: BTreeSet<_> = sites.values().flat_map(|links| links.keys()).collect();
    println!(
        "Linked {} topics from {} messages, {} links, {} receipt sites.",
        targets.len(),
        sites.len(),
        sites.values().map(|s| s.len()).sum::<usize>(),
        p.main.iter().filter(|m| !m.calls.is_empty()).count()
    );
    tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(replay_imports(
            &app.view.state,
            group,
            preview.book.as_ref().unwrap(),
        ))?;
    let child = p.topics.first().unwrap();
    let child_id = child.id.clone();
    let label = child.title.clone();
    app.drawer = true;
    let out = frame(&ctx, 340., |ui| app.thread_list(ui, true));
    let pos = visible_text(&out, &label).context("Sub-thread missing from drawer")?;
    click(&ctx, 340., pos, |ui| app.thread_list(ui, true));
    ensure!(!app.drawer && app.projects.claude.as_ref().unwrap().navigation.topic == child_id);
    app.go_back(&ctx);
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

/// Exercise a pre-existing phone replica, never the real device identities,
/// network, project path or sync state from the snapshot.
async fn replay_imports(
    snapshot: &crate::state::State,
    group: &Group,
    book: &libraries::Index,
) -> Result<()> {
    use crate::libraries::timeline::{Project, routes};
    use crate::sync::{
        adapter::{SyncState, round},
        core::Kind,
        space::{Space, tests::joined},
        transport::{Hub, Transport},
    };
    let network = [(0, Transport::Memory(Hub::default()))];
    let local = tempfile::tempdir()?;
    let downloads = tempfile::tempdir()?;
    let project = crate::projects::create(local.path(), "Imported fixture")?;
    let mut desktop = Space::create("Desktop", None)?;
    let mut phone = joined(&mut desktop, "Phone");
    let mut a = crate::state::State::default();
    let mut b = crate::state::State::default();
    a.space = Some(SyncState::new(desktop.id.clone()));
    b.space = Some(SyncState::new(phone.id.clone()));
    b.preferences.projects_dir = downloads.path().display().to_string();
    for (i, &id) in group.ids.keys().enumerate() {
        let (t, h) = snapshot.thread_data(id).unwrap();
        let mut c = Conversation::default();
        c.thread.project = Some(project.path.clone());
        c.thread.imported_from = t.imported_from.clone();
        c.thread.title = format!("Fixture {i}");
        c.history = h.clone();
        a.insert_import(i as u64 + 100, c);
    }
    round(&mut a, &mut desktop, &network, false).await?;
    round(&mut b, &mut phone, &network, false).await?;
    println!(
        "Baseline phone chats {} of {}",
        b.chats.len(),
        a.chats.len()
    );
    ensure!(b.chats.len() == a.chats.len());
    let before = b.unread.clone();
    let history =
        |state: &crate::state::State| state.chats.values().map(|c| c.history.len()).sum::<usize>();
    let n = history(&b);
    let p = book.timeline.as_deref().unwrap();
    let map = routes::capture(book, &a);
    let count = routes::apply(&mut a, &map);
    println!(
        "Native {} sessions in {} threads, {} without sources. {} mapped imports.",
        map.len(),
        p.topics.len(),
        p.topics.iter().filter(|t| t.sources.is_empty()).count(),
        count
    );
    ensure!(count > 0 && routes::apply(&mut a, &map) == 0);
    let (_, sent) = round(&mut a, &mut desktop, &network, false).await?;
    let mut bytes = 0;
    let mut updates = 0;
    for gid in a.space.as_ref().unwrap().chats.values() {
        for (_, e, body) in desktop.item(Kind::Chat, gid) {
            if body.value.get("claude_route").is_some() {
                ensure!(body.value.get("turns").is_none(), "Replayed old messages");
                bytes += e.body.len();
                updates += 1;
            }
        }
    }
    round(&mut b, &mut phone, &network, false).await?;
    println!(
        "Metadata updates {updates}, encrypted body bytes {bytes}, sent {sent}, received routes {}",
        b.chats
            .values()
            .filter(|c| c.thread.claude_route.is_some())
            .count()
    );
    ensure!(n == history(&b) && b.unread == before && updates == count);
    let q = Project::from_saved(
        &p.channel,
        "Phone".into(),
        b.chats
            .iter()
            .map(|(&id, c)| {
                (
                    id,
                    String::new(),
                    c.history.clone(),
                    c.thread.claude_route.clone(),
                )
            })
            .collect(),
    );
    let links = |p: &Project| {
        p.call_sites()
            .iter()
            .flat_map(|(mid, v)| {
                v.keys()
                    .map(move |&i| (mid.clone(), p.topics[i].id.clone()))
            })
            .collect::<BTreeSet<_>>()
    };
    let wanted = links(p);
    let got = links(&q);
    println!(
        "Phone {} threads, {} positions, {} links ({} missing, {} extra), {} markers without text. {} stable turns.",
        q.topics.len(),
        q.call_sites().len(),
        got.len(),
        wanted.difference(&got).count(),
        got.difference(&wanted).count(),
        q.main.iter().filter(|m| m.anchor_only).count(),
        n
    );
    ensure!(
        p.topics
            .iter()
            .map(|t| (&t.id, &t.title))
            .eq(q.topics.iter().map(|t| (&t.id, &t.title))),
        "Different topic identities, ordering or titles"
    );
    ensure!(wanted == got, "Different inline destinations");
    let baseline = phone.store.records.keys().cloned().collect::<BTreeSet<_>>();
    let (_, sent) = round(&mut b, &mut phone, &network, false).await?;
    let extra = phone
        .store
        .records
        .iter()
        .filter(|(k, _)| !baseline.contains(*k))
        .map(|(k, e)| (e.kind, &phone.store.bodies[k].changed))
        .collect::<Vec<_>>();
    println!("Next phone sync sent {sent} records: {extra:?}");
    ensure!(sent == 0 && extra.is_empty());
    let (_, settled) = round(&mut b, &mut phone, &network, false).await?;
    println!("Settled phone sent {settled} records");
    ensure!(settled == 0);
    Ok(())
}

#[tokio::test]
async fn thread_map_updates_existing_imports_and_preserves_missing_assignment_link() -> Result<()> {
    use libraries::timeline::{Post, Project, Source, Topic, routes};
    let mut book = libraries::Index::default();
    let mut p = Project::default();
    p.key = "timeline:fixture".into();
    p.channel = "project-a".into();
    let mut t = Topic {
        id: "task".into(),
        title: "Check the mast".into(),
        updated: 3,
        ..Default::default()
    };
    let mut state = crate::state::State::default();
    let mut group = Group::default();
    for id in 1..=3 {
        let key = format!("native-{id}");
        let sid = format!("session-{id}");
        let mid = format!("m{id}");
        book.entries.insert(
            key.clone(),
            libraries::Session {
                key: key.clone(),
                kind: "claude-code".into(),
                sid: sid.clone(),
                timeline: p.key.clone(),
                ..Default::default()
            },
        );
        p.main.push(Post {
            id: mid.clone(),
            role: "You".into(),
            text: "Never export this message body".into(),
            at: id,
            source: key.clone(),
            ..Default::default()
        });
        t.sources.push(Source {
            key,
            at: id,
            triggers: vec![mid],
            ..Default::default()
        });
        if id == 3 {
            continue;
        }
        let mut c = Conversation::default();
        c.thread.imported_from = Some(format!("claude-code:{sid}"));
        c.thread.project = Some("project".into());
        c.history.push(crate::ollama::Message::new("user", format!(r#"<wake><project type="project" id="project-a"><message id="m{id}" from="human" trigger="true" sent-at="2026-01-01T00:00:00Z">Hello</message></project></wake>"#)));
        let local_id = id as u64 + 20;
        group.ids.insert(local_id, sid);
        state.insert_import(local_id, c);
    }
    p.topics.push(t);
    book.timeline = Some(std::sync::Arc::new(p));
    replay_imports(&state, &group, &book).await?;
    let map = routes::capture(&book, &state);
    let r = &map["session-1"];
    ensure!(!r.valid_for("claude-code:session-2") && !r.valid_for("codex:session-1"));
    ensure!(!serde_json::to_string(r)?.contains("Never export"));
    let mut other = Conversation::default();
    other.thread.project = Some("project".into());
    other.thread.imported_from = Some("claude-code:session-1".into());
    other.history.push(crate::ollama::Message::new(
        "user",
        r#"<wake><project type="project" id="project-b"/></wake>"#,
    ));
    state.insert_import(31, other);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    libraries::issue(&tx, libraries::Action::ThreadMap(map));
    let command = rx.try_recv()?;
    libraries::Controller::default().command(
        &mut state,
        command.strip_prefix("/library ").unwrap(),
        &[],
    )?;
    ensure!(state.chats[&31].thread.claude_route.is_none());
    ensure!(state.chats[&21].thread.claude_route.is_some());
    Ok(())
}
