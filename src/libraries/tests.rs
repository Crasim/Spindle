use super::*;

use crate::sync::{
    adapter::SyncState,
    space::{Space, tests::joined},
};

fn line(role: &str, text: &str) -> Line {
    Line {
        role: role.into(),
        content: text.into(),
    }
}
fn example() -> Session {
    Session {
        kind: "codex".into(),
        key: "b".repeat(32),
        revision: "c".repeat(32),
        title: "Test".into(),
        folder: "private-folder".into(),
        sid: "private-native-session-id".into(),
        lines: Arc::new(vec![line("user", "one"), line("assistant", "two")]),
        ..Default::default()
    }
}
fn set(lib: &mut Library, s: Session) {
    let mut index = Index::default();
    lib.enabled.insert(s.kind.clone());
    index.entries.insert(s.key.clone(), s);
    lib.index = Arc::new(index);
}

#[test]
fn links_group_full_local_folders_across_sources_without_branching_or_sharing() -> Result<()> {
    let temp = tempfile::tempdir()?;
    let project = crate::projects::create(temp.path(), "Garden")?;
    let mut lib = Library::default();
    let mut a = example();
    a.folder = "/home/work/Garden/".into();
    set(&mut lib, a.clone());
    lib.link_project(a.folder_key().unwrap(), Some(project.path.clone()))?;
    for kind in ["claude-code", "opencode", "codex"] {
        a.kind = kind.into();
        a.folder = "/home/work/Garden".into();
        assert_eq!(lib.linked_project(&a).unwrap().path, project.path);
    }
    let mut restored: Library = serde_json::from_slice(&serde_json::to_vec(&lib)?)?;
    assert_eq!(restored.linked_project(&a).unwrap().name, "Garden");
    assert!(restored.shares.is_empty() && restored.connected_send.is_empty() && restored.branches.is_empty());
    a.host = "remote".into();
    assert!(lib.linked_project(&a).is_none());
    a.host.clear();
    restored.link_project(a.folder_key().unwrap(), None)?;
    assert!(restored.linked_project(&a).is_none());
    a.folder = "/other/Garden".into();
    assert!(lib.linked_project(&a).is_none());
    assert!(lib.link_project(a.folder_key().unwrap(), Some(project.path.clone())).is_err());
    set(&mut lib, a.clone());
    lib.link_project(a.folder_key().unwrap(), Some(project.path.clone()))?;
    assert_eq!(lib.project_links.len(), 2);
    lib.forget_project(&project.path);
    assert!(lib.project_links.is_empty());
    Ok(())
}

#[test]
fn branch_uses_selected_model_without_importing_native_permissions_or_paths() -> Result<()> {
    let mut state = State::default();
    state.chat_id = 7;
    state.thread.title = "Previous".into();
    let s = example();
    set(&mut state.libraries, s.clone());
    let mut service = Controller::default();
    state.household_reserve = 15;
    assert_eq!(state.chat_id, 7);
    let (tx, mut rx) = tokio::sync::mpsc::unbounded_channel();
    issue(&tx, Action::Branch(s.key.clone(), "local".into()));
    let cmd = rx.try_recv()?;
    let ticket = cmd.strip_prefix("/library ").unwrap();
    service.command(&mut state, ticket, &["local".into()])?;
    assert!(
        service
            .command(&mut state, ticket, &["local".into()])
            .is_err()
    );
    assert!(state.libraries.branching);
    assert_eq!(state.chat_id, 7);
    let mut recent = s.clone();
    recent.revision = "d".repeat(32);
    Arc::make_mut(&mut recent.lines).push(line("user", "new on source"));
    service.finish(&mut state, Ok(index(recent.clone())));
    assert_eq!(state.chat_id, 8);
    assert_eq!(
        state.libraries.branches[&s.key],
        (8, recent.revision.clone())
    );
    assert_eq!(state.history[2].content, "new on source");
    assert_eq!(state.history.len(), 3);
    assert_eq!(state.model, "local");
    let origin = state.thread.imported_from.as_deref().unwrap();
    assert!(origin.starts_with("branch-codex:"));
    assert!(!origin.contains(&s.key) && !origin.contains(&s.sid));
    assert!(state.thread.project.is_none());
    assert_eq!(state.chats[&7].thread.title, "Previous");
    assert!(state.queue.is_empty());
    state
        .history
        .push(crate::ollama::Message::new("assistant", "Spindle only"));
    assert_eq!(state.libraries.session(&s.key).unwrap().lines.len(), 3);
    recent.revision = "e".repeat(32);
    Arc::make_mut(&mut recent.lines).push(line("assistant", "source only"));
    service.finish(&mut state, Ok(index(recent.clone())));
    assert_eq!(state.history[3].content, "Spindle only");
    service.apply(
        &mut state,
        Action::Branch(s.key.clone(), "other".into()),
        &["other".into()],
    )?;
    service.finish(&mut state, Ok(index(recent)));
    assert_eq!(state.history[3].content, "source only");
    assert_eq!(state.chats[&8].history[3].content, "Spindle only");
    assert_eq!(state.chat_id, 9);
    let saved = serde_json::to_string(&state.libraries)?;
    assert!(!saved.contains("private-") && !saved.contains("one"));
    Ok(())
}

#[test]
fn pool_mirror_replaces_pages_without_exposing_native_session_or_duplicating_turns() -> Result<()> {
    let mut a = Space::create("desktop", None)?;
    let mut b = joined(&mut a, "phone");
    let (da, db) = (SyncState::new(a.id.clone()), SyncState::new(b.id.clone()));
    let owner = da.identity.device.id.clone();
    let names = BTreeMap::from([(owner.clone(), "desktop".to_owned())]);
    let mut state = State::default();
    let mut peer = State::default();
    state.space = Some(da.clone());
    let mut ctrl = Controller::default();
    let mut s = example();
    Arc::make_mut(&mut s.lines).push(line("assistant", &"🌱".repeat(68000)));
    set(&mut state.libraries, s.clone());
    assert_eq!(publish(&state.libraries, &da, &mut a)?, 0);
    ctrl.apply(
        &mut state,
        Action::Share(s.key.clone(), s.revision.clone(), true),
        &[],
    )?;
    assert_eq!(publish(&state.libraries, &da, &mut a)?, 3);
    assert_eq!(publish(&state.libraries, &da, &mut a)?, 0);
    let exchange = |a: &Space, b: &mut Space, peer: &mut State| -> Result<()> {
        b.receive(
            a.store
                .records
                .values()
                .map(|e| e.bytes().unwrap())
                .collect(),
        )?;
        receive(&mut peer.libraries, &db, b, &names);
        Ok(())
    };
    exchange(&a, &mut b, &mut peer)?;
    let key = format!("{owner}/{}", s.key);
    let copy = peer.libraries.session(&key).unwrap();
    assert!(copy.sid.is_empty() && copy.folder.is_empty() && copy.host == "desktop");
    assert_eq!(copy.lines, s.lines);
    ctrl.apply(
        &mut peer,
        Action::Branch(key.clone(), "my-model".into()),
        &["my-model".into()],
    )?;
    let existing = peer.chat_id;
    peer.history
        .push(crate::ollama::Message::new("user", "peer only"));
    s.revision = "d".repeat(32);
    Arc::make_mut(&mut s.lines).push(line("user", "later"));
    set(&mut state.libraries, s.clone());
    assert_eq!(publish(&state.libraries, &da, &mut a)?, 2);
    exchange(&a, &mut b, &mut peer)?;
    exchange(&a, &mut b, &mut peer)?;
    assert_eq!(peer.libraries.session(&key).unwrap().lines.len(), 4);
    assert_eq!(peer.history[3].content, "peer only");
    ctrl.apply(
        &mut peer,
        Action::Branch(key.clone(), "second".into()),
        &["second".into()],
    )?;
    assert_eq!(peer.history[3].content, "later");
    assert_eq!(peer.chats[&existing].history[3].content, "peer only");
    ctrl.apply(&mut state, Action::Source("codex".into(), false), &[])?;
    publish(&state.libraries, &da, &mut a)?;
    exchange(&a, &mut b, &mut peer)?;
    assert!(peer.libraries.peers.is_empty());
    assert_eq!(peer.history.len(), 4);
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[test]
fn sync_all_is_scoped_read_only_and_preserves_individual_choices() -> Result<()> {
    let mut desktop = Space::create("desktop", None)?;
    let mut phone = joined(&mut desktop, "phone");
    let sync = SyncState::new(desktop.id.clone());
    let remote = SyncState::new(phone.id.clone());
    let scope = sync_scope(&sync);
    let owner = &sync.identity.device.id;
    let names = BTreeMap::from([(owner.clone(), "desktop".to_owned())]);
    let mut source = State::default();
    let mut peer = Library::default();
    let mut c = Controller::default();
    let mut book = Index::default();
    let session = |kind: &str, id: u8| Session {
        kind: kind.into(),
        key: format!("{id:032x}"),
        ..example()
    };
    let explicit = session("codex", 1);
    let archived = Session {
        archived: true,
        ..session("codex", 2)
    };
    let claude = Session {
        family: "d".repeat(32),
        activity: Arc::new(vec![ClaudeActivity {at:1,tools:2,posts:vec!["source only".into()]}]),
        ..session("claude-code", 3)
    };
    for row in [
        explicit.clone(),
        archived.clone(),
        claude.clone(),
        session("opencode", 4),
    ] {
        source.libraries.enabled.insert(row.kind.clone());
        book.entries.insert(row.key.clone(), row);
    }
    c.finish(&mut source, Ok(book));
    let toggle = |kind: &str, on| Action::SyncAll(kind.into(), scope.clone(), on);
    assert!(c.apply(&mut source, toggle("codex", true), &[]).is_err());
    source.space = Some(sync.clone());
    assert!(c.apply(&mut source, toggle("hermes", true), &[]).is_err());
    assert!(
        c.apply(
            &mut source,
            Action::SyncAll("codex".into(), "other pool".into(), true),
            &[]
        )
        .is_err()
    );
    assert!(source.libraries.sync_all.is_empty());
    assert_eq!(publish(&source.libraries, &sync, &mut desktop)?, 0);
    c.apply(
        &mut source,
        Action::Share(explicit.key.clone(), explicit.revision.clone(), true),
        &[],
    )?;
    c.apply(&mut source, toggle("codex", true), &[])?;
    let mut exchange = |lib: &Library, space: &mut Space, recv: &mut Library| -> Result<usize> {
        let n = publish(lib, &sync, space)?;
        phone.receive(
            space
                .store
                .records
                .values()
                .map(|r| r.bytes().unwrap())
                .collect(),
        )?;
        receive(recv, &remote, &phone, &names);
        Ok(n)
    };
    assert_eq!(exchange(&source.libraries, &mut desktop, &mut peer)?, 3);
    assert_eq!(peer.peers.len(), 2);
    assert!(peer.peers[&format!("{owner}/{}", archived.key)].archived);
    assert!(peer.sync_all.is_empty() && peer.connected_send.is_empty());
    assert!(!source.libraries.permits_send(&explicit.key));
    let cold: Library = serde_json::from_slice(&serde_json::to_vec(&source.libraries)?)?;
    assert!(cold.syncs_all("codex", &scope));
    assert!(!cold.syncs_all("claude-code", &scope));
    assert!(cold.scan_config(Some(&remote)).sync_all.is_empty());
    assert_eq!(exchange(&cold, &mut desktop, &mut peer)?, 0);
    assert_eq!(peer.peers.len(), 2);
    c.apply(&mut source, toggle("claude-code", true), &[])?;
    let future = session("claude-code", 5);
    let mut later = Index::default();
    later.entries = source.libraries.index.entries.clone();
    later.entries.insert(future.key.clone(), future.clone());
    c.finish(&mut source, Ok(later));
    assert_eq!(exchange(&source.libraries, &mut desktop, &mut peer)?, 3);
    assert_eq!(peer.peers.len(), 4);
    let mirrored = &peer.peers[&format!("{owner}/{}",claude.key)];
    assert!(mirrored.activity.is_empty());
    assert_eq!(mirrored.family,claude.family);
    c.apply(&mut source,toggle("opencode",true),&[])?;
    assert_eq!(exchange(&source.libraries,&mut desktop,&mut peer)?,2);
    let oc = &peer.peers[&format!("{owner}/{:032x}",4)];
    assert_eq!(oc.kind,"opencode");
    assert_eq!(oc.lines.len(),2);
    assert!(!peer.permits_send(&oc.key));
    assert!(source.libraries.scan_config(Some(&remote)).sync_all.is_empty());
    assert_eq!(exchange(&source.libraries,&mut desktop,&mut peer)?,0);
    c.apply(&mut source,toggle("opencode",false),&[])?;
    assert_eq!(exchange(&source.libraries,&mut desktop,&mut peer)?,1);
    assert_eq!(peer.peers.len(),4);
    assert!(peer.peers.contains_key(&format!("{owner}/{}", future.key)));
    assert_eq!(exchange(&source.libraries, &mut desktop, &mut peer)?, 0);
    c.apply(&mut source, toggle("codex", false), &[])?;
    exchange(&source.libraries, &mut desktop, &mut peer)?;
    assert_eq!(peer.peers.len(), 3);
    assert!(
        !peer
            .peers
            .contains_key(&format!("{owner}/{}", archived.key))
    );
    c.apply(
        &mut source,
        Action::Source("claude-code".into(), false),
        &[],
    )?;
    exchange(&source.libraries, &mut desktop, &mut peer)?;
    assert_eq!(peer.peers.len(), 1);
    assert!(
        peer.peers
            .contains_key(&format!("{owner}/{}", explicit.key))
    );
    assert!(source.libraries.sync_all.is_empty());
    Ok(())
}

fn index(s: Session) -> Index {
    Index {
        entries: BTreeMap::from([(s.key.clone(), s)]),
        ..Default::default()
    }
}

#[test]
fn failed_partial_or_cancelled_refresh_never_branches_from_old_content() -> Result<()> {
    let mut state = State::default();
    let mut controller = Controller::default();
    let s = example();
    let old = state.chat_id;
    for mode in 0..4 {
        set(&mut state.libraries, s.clone());
        controller.apply(
            &mut state,
            Action::Branch(s.key.clone(), "m".into()),
            &["m".into()],
        )?;
        match mode {
            0 => controller.finish(&mut state, Err(anyhow::anyhow!("unavailable"))),
            1 => controller.finish(&mut state, Ok(Index::default())),
            2 => controller.finish(
                &mut state,
                Ok(index(Session {
                    unavailable: true,
                    ..s.clone()
                })),
            ),
            _ => {
                controller.apply(&mut state, Action::Open("different".into()), &[])?;
                controller.finish(&mut state, Ok(index(s.clone())));
            }
        }
        assert!(!state.libraries.branching);
        assert!(state.libraries.branches.is_empty());
        assert_eq!(state.chat_id, old);
        assert!(state.chats.is_empty());
    }
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tokio::test]
#[ignore = "Run from tests/test_connected.py using SPINDLE_LIBRARY_TEST_BIN and disposable profiles"]
async fn isolated_read_only_branches() -> Result<()> {
    let path = std::path::PathBuf::from(std::env::var("SPINDLE_LIBRARY_FIXTURE")?);
    ensure!(path.is_absolute() && path.join("test-only").is_file());
    for var in [
        "CODEX_HOME",
        "CLAUDE_CONFIG_DIR",
        "OPENCODE_DATA_DIR",
        "HERMES_HOME",
    ] {
        ensure!(std::path::PathBuf::from(std::env::var(var)?) == path);
    }
    let mut state = State::default();
    let mut c = Controller::default();
    state.libraries.enabled = SOURCES.iter().map(|s| s.0.to_owned()).collect();
    let catalog = reader::scan(&state.libraries, "", false).await?;
    ensure!(catalog.entries.len() == 5, "Expected five sessions");
    let mut config = state.libraries.clone();
    config.sync_all.insert("codex".into(), "test".into());
    config.sync_all.insert("claude-code".into(), "test".into());
    config.sync_all.insert("opencode".into(), "test".into());
    let batch = reader::scan(&config, "", false).await?;
    assert_eq!(
        batch
            .entries
            .values()
            .filter(|s| !s.lines.is_empty())
            .count(),
        4
    );
    let mut published = BTreeMap::new();
    for (key, s) in &batch.entries {
        if config.sync_all.contains_key(&s.kind) {
            assert_eq!(s.lines.len(), 2);
            published.insert(key.clone(), s.revision.clone());
        }
    }
    let key = published.keys().next().unwrap().clone();
    config.index = Arc::new(batch);
    config.published = Arc::new(published);
    config.index = Arc::new(reader::scan(&config, "", false).await?);
    assert!(config.index.entries.values().all(|s| s.lines.is_empty()));
    let opened = reader::scan(&config, &key, false).await?;
    assert_eq!(opened.entries[&key].lines.len(), 2);
    let keys = catalog.entries.keys().cloned().collect::<Vec<_>>();
    c.finish(&mut state, Ok(catalog));
    for key in keys {
        // Simulate an outdated view that still has the current filesystem stamp.
        let mut stale = state.libraries.index.entries[&key].clone();
        stale.revision = "old".into();
        stale.lines = Arc::new(vec![line("user", "stale")]);
        stale.delegates = Some(Arc::default());
        let mut idx = Index::default();
        idx.entries = state.libraries.index.entries.clone();
        idx.entries.insert(key.clone(), stale);
        state.libraries.index = Arc::new(idx);
        let saved = state.libraries.index.clone();
        c.apply(&mut state, Action::Open(key.clone()), &[])?;
        c.apply(&mut state, Action::Refresh, &[])?;
        c.tick(&mut state);
        let result = c.wait().await;
        c.finish(&mut state, result);
        assert_eq!(state.libraries.index.entries[&key].lines[1].content, "secret reply");
        assert!(!c.refresh_selected);
        state.libraries.index = saved;
        c.apply(
            &mut state,
            Action::Branch(key.clone(), "model".into()),
            &["model".into()],
        )?;
        c.tick(&mut state);
        let result = c.wait().await;
        c.finish(&mut state, result);
        ensure!(
            state.libraries.error.is_none(),
            "{:?}",
            state.libraries.error
        );
        assert_eq!(state.libraries.branches[&key].0, state.chat_id);
        assert_eq!(state.history.len(), 2);
        assert_eq!(state.history[0].content, "first");
        assert_eq!(state.history[1].content, "secret reply");
        state
            .history
            .push(crate::ollama::Message::new("user", "Spindle-only work"));
        assert_eq!(state.libraries.session(&key).unwrap().lines.len(), 2);
    }
    assert_eq!(state.libraries.branches.len(), 5);
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[test]
fn native_send_requires_local_opt_in_and_current_source() -> Result<()> {
    for (kind, _) in SOURCES {
        let mut state = State::default();
        let mut c = Controller::default();
        let mut s = example();
        s.kind = kind.into();
        let toggle = |on| Action::ConnectedSend(kind.into(), on);
        let send = || Action::Send(s.key.clone(), s.revision.clone(), "hello".into());
        assert!(c.apply(&mut state, toggle(true), &[]).is_err());
        set(&mut state.libraries, s.clone());
        assert!(!state.libraries.permits_send(&s.key));
        assert!(c.apply(&mut state, send(), &[]).is_err());
        c.apply(&mut state, toggle(true), &[])?;
        assert!(state.libraries.permits_send(&s.key));
        let saved: Library = serde_json::from_slice(&serde_json::to_vec(&state.libraries)?)?;
        assert_eq!(saved.connected_send, BTreeSet::from([kind.to_owned()]));
        assert!(saved.sending.is_none());
        assert!(
            c.apply(
                &mut state,
                Action::Send(s.key.clone(), "stale".into(), "hello".into()),
                &[]
            )
            .is_err()
        );
        if kind == "codex" {
            state.household_reserve = 15;
            assert!(c.apply(&mut state, send(), &[]).is_err());
            state.household_reserve = 0;
            state.development_only = true;
            assert!(c.apply(&mut state, send(), &[]).is_err());
            state.development_only = false;
        }
        let mut archived = s.clone();
        archived.archived = true;
        set(&mut state.libraries, archived);
        assert!(c.apply(&mut state, send(), &[]).is_err());
        state.libraries.index = Arc::default();
        let mut peer = s.clone();
        peer.host = "paired".into();
        Arc::make_mut(&mut state.libraries.peers).insert(s.key.clone(), peer);
        assert!(c.apply(&mut state, send(), &[]).is_err());
        assert!(!c.busy());
        set(&mut state.libraries, s.clone());
        state.libraries.sending = Some(s.key.clone());
        c.apply(&mut state, toggle(false), &[])?;
        assert!(state.libraries.sending.is_none());
        assert!(!state.libraries.permits_send(&s.key));
        c.apply(&mut state, toggle(true), &[])?;
        c.apply(&mut state, Action::Source(kind.into(), false), &[])?;
        assert!(state.libraries.connected_send.is_empty());
    }
    let previous: Library = serde_json::from_str(r#"{"enabled":["codex"]}"#)?;
    assert!(previous.connected_send.is_empty());
    assert!(previous.sync_all.is_empty());
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tokio::test]
async fn all_four_native_resume_commands_use_exact_ids_and_stdin() -> Result<()> {
    let Some(python) = crate::migration::interpreter() else {
        return Ok(());
    };
    let uuid = "395b4499-2fa4-4455-a9fb-41f620123456";
    for (kind, id, flag) in [
        ("codex", uuid, "resume"),
        ("claude-code", uuid, "--resume"),
        ("opencode", "ses_019721003059", "--session"),
        ("hermes", "20260530_172322_883cdf", "--resume"),
    ] {
        for bad in ["", "../other", "--last", "latest", "xx;echo", "abc\n123"] {
            assert!(native::args(kind, bad).is_err());
        }
        let dir = tempfile::tempdir()?;
        let mut cmd = tokio::process::Command::new(&python);
        let text = "--different-session\nA \"quoted\" $prompt";
        cmd.current_dir(dir.path())
            .args([
                "-I",
                "-S",
                "-c",
                "import sys,json;json.dump([sys.argv[1:],sys.stdin.read()],open('out','w'))",
            ])
            .args(native::args(kind, id)?);
        native::submit(cmd, text).await?;
        let (args, sent): (Vec<String>, String) =
            serde_json::from_slice(&std::fs::read(dir.path().join("out"))?)?;
        assert_eq!(sent, text);
        assert_eq!(args[args.iter().position(|x| x == flag).unwrap() + 1], id);
        assert!(
            !args
                .iter()
                .any(|a| a.contains("prompt") || a.contains("yolo") || a.contains("ephemeral"))
        );
    }
    let first = example();
    let mut next = first.clone();
    Arc::make_mut(&mut next.lines).push(line("user", "my turn"));
    assert!(!native::matches_reply(&first, &next, "my turn"));
    Arc::make_mut(&mut next.lines).push(line("assistant", "done"));
    assert!(native::matches_reply(&first, &next, "my turn"));
    assert!(!native::matches_reply(&first, &next, "other turn"));
    Ok(())
}

#[cfg(not(target_os = "android"))]
#[tokio::test]
#[ignore = "Requires tests/connected_roundtrip.py with an isolated home and loopback model"]
async fn isolated_real_cli() -> Result<()> {
    let path = std::path::PathBuf::from(std::env::var("SPINDLE_TEST_LIBRARY")?);
    ensure!(path.is_absolute() && path.join("test-only").is_file());
    let kind = std::env::var("SPINDLE_TEST_SOURCE")?;
    let (env, base) = match kind.as_str() {
        "codex" => ("CODEX_HOME", "OPENAI_BASE_URL"),
        "claude-code" => ("CLAUDE_CONFIG_DIR", "ANTHROPIC_BASE_URL"),
        _ => anyhow::bail!("Unknown fixture"),
    };
    ensure!(std::path::PathBuf::from(std::env::var(env)?) == path);
    ensure!(std::env::var(base)?.starts_with("http://127.0.0.1:"));
    let mut l = Library::default();
    l.enabled.insert(kind);
    let index = reader::scan(&l, "", true).await?;
    ensure!(
        index.entries.len() == 1,
        "Expected exactly one fixture, got {}",
        index.entries.len()
    );
    let key = index.entries.keys().next().unwrap().clone();
    let before = reader::scan(&l, &key, true).await?;
    let s = before.entries[&key].clone();
    ensure!(
        s.lines.iter().any(|l| l.content.contains("LANTERN_FIRST")),
        "Fixture prompt missing"
    );
    l.index = Arc::new(before);
    let mut state = State::default();
    state.libraries = l;
    let mut c = Controller::default();
    let send = || Action::Send(key.clone(), s.revision.clone(), "LANTERN_SECOND".into());
    ensure!(c.apply(&mut state, send(), &[]).is_err());
    c.apply(&mut state, Action::ConnectedSend(s.kind.clone(), true), &[])?;
    c.apply(&mut state, send(), &[])?;
    ensure!(c.apply(&mut state, send(), &[]).is_err());
    let result = c.wait().await;
    c.finish(&mut state, result);
    ensure!(
        matches!(state.libraries.feedback.as_ref(), Some((_, true, _))),
        "{:?}",
        state.libraries.feedback
    );
    ensure!(
        state.libraries.index.entries[&key]
            .lines
            .iter()
            .any(|l| l.content.contains("LANTERN_REPLY_TWO"))
    );
    Ok(())
}
