use super::*;

#[test]
fn in_memory_layout_hints_follow_changes_and_detach_from_other_views() {
    let mut msg = Message::new("user", "hello");
    let prior = msg.clone();
    msg.role = "assistant".into();
    msg.content = "ready to work".into();
    assert!(!msg.is_user() && msg.progress());
    assert_eq!(msg.body_len(), 13);
    assert!(prior.is_user() && !prior.progress());
    assert_eq!(prior.body_len(), 5);
    let mut turn: Record<Turn> = Turn::default().into();
    assert!(!turn.has_step() && !turn.has_divider());
    turn.call = Some("tool".into());
    turn.fallback_from = Some("old".into());
    assert!(turn.has_step() && turn.has_divider());
}

#[test]
fn dirty_boundaries_belong_only_to_the_immediate_snapshot() {
    let original = sample(2048);
    let mut changed = original.clone();
    changed.history.push(Message::new("user", "next"));
    changed.thread.turns.insert(2049, Turn::default());
    changed.thread.tool_results.insert(2048);
    assert_eq!(changed.history.unchanged_before(&original.history), 2048);
    assert_eq!(
        changed
            .thread
            .turns
            .unchanged_before(&original.thread.turns),
        2049
    );
    changed.thread.turns.get_mut(&21).unwrap().model = "different".into();
    assert_eq!(
        changed
            .thread
            .turns
            .unchanged_before(&original.thread.turns),
        21
    );
    changed.history[0].content.clear();
    assert_eq!(changed.history.unchanged_before(&original.history), 0);
    let mut coalesced = changed.clone();
    coalesced.history.push(Message::new("assistant", "next"));
    assert_eq!(coalesced.history.unchanged_before(&original.history), 0);
    assert_eq!(coalesced.history.unchanged_before(&changed.history), 2049);
    for m in &mut coalesced.history {
        m.images.clear();
    }
    assert_eq!(coalesced.history.unchanged_before(&changed.history), 0);
}
use crate::{
    ollama::Message,
    state::{Conversation, SESSION_MAGIC, Store, ToolNote},
};

fn sample(rows: usize) -> State {
    let mut s = State {
        chat_id: 10,
        serial: 42,
        ..Default::default()
    };
    for i in 0..rows {
        let role = if i % 2 == 0 { "user" } else { "assistant" };
        s.history.push(Message::new(
            role,
            format!("private-row-{i} {}", "text".repeat(80)),
        ));
        if i % 2 == 1 {
            s.thread.turns.insert(
                i,
                Turn {
                    model: format!("test-{i}"),
                    tool: (i % 4 == 1).then(|| ToolNote {
                        summary: "read".into(),
                        status: "done".into(),
                    }),
                    ..Default::default()
                },
            );
        }
        if i % 4 == 2 {
            s.thread.tool_results.insert(i);
        }
    }
    s
}
fn journal(dir: &Path) -> PathBuf {
    fs::read_dir(dir)
        .unwrap()
        .flatten()
        .map(|f| f.path())
        .find(|p| p.extension().is_some_and(|e| e == "pages"))
        .unwrap()
}

#[test]
#[ignore = "Measures journal and manifest bytes for two synthetic workspaces"]
fn append_write_amplification() -> Result<()> {
    let mut growth = vec![];
    for count in [1_000, 100_000] {
        let dir = tempfile::tempdir()?;
        let (store, _) = Store::open_directory(dir.path())?;
        let mut state = sample(count);
        store.save(&state)?;
        let file = journal(dir.path());
        let path = dir.path().join("session.json");
        let before = fs::metadata(&file)?.len();
        state.history.push(Message::new("user", "one new question"));
        state
            .history
            .push(Message::new("assistant", "one new reply"));
        state.thread.turns.insert(count + 1, Turn::default());
        store.save(&state)?;
        let delta = fs::metadata(&file)?.len() - before;
        let root = fs::metadata(&path)?.len();
        println!(
            "rows={count} manifest={root} appended={delta} total={}",
            root + delta
        );
        growth.push(root + delta);
        assert!(delta < 128 * 1024);
    }
    assert!(growth[1] <= growth[0] * 2, "{growth:?}");
    Ok(())
}

#[test]
fn lazy_pages_are_shared_and_edits_round_trip() -> Result<()> {
    let root = tempfile::tempdir()?;
    let (store, _) = Store::open_directory(root.path())?;
    let mut original = sample(4096);
    original.thread.turns.insert(4097, Turn::default());
    original.history[65].images.push("private-image".into());
    original.chats.insert(
        4,
        Conversation {
            history: original.history.clone(),
            thread: original.thread.clone(),
            ..Default::default()
        },
    );
    store.save(&original)?;
    drop(store);
    Store::troubleshooting_at(root.path())?;
    let path = journal(root.path());
    let old = fs::read(&path)?;
    for bytes in [&old, &fs::read(root.path().join("session.json"))?] {
        assert!(!bytes.windows(8).any(|s| s == b"private-"));
    }
    let (store, mut s) = Store::open_directory(root.path())?;
    let marker = s.history[0].clone();
    assert_eq!(marker.pages_read(), 1);
    assert_eq!(s.chats[&4].history.len(), 4096);
    assert_eq!(s.history[65].images, ["private-image"]);
    assert_eq!(s.thread.turns[&65].model, "test-65");
    assert_eq!(marker.pages_read(), 2);
    let previous = s.clone();
    s.thread.turns.get_mut(&65).unwrap().model = "updated".into();
    s.history[65].images.clear();
    s.thread.tool_results.remove(&66);
    s.history.push(Message::new("user", "another"));
    store.save(&s)?;
    assert_eq!(previous.thread.turns[&65].model, "test-65");
    assert_eq!(marker.pages_read(), 2);
    let newer = fs::read(&path)?;
    assert!(newer.starts_with(&old) && newer.len() - old.len() < old.len() / 10);
    s.serial += 1;
    store.save(&s)?;
    assert_eq!(fs::metadata(&path)?.len(), newer.len() as u64);
    drop(store);
    let (_store, mut checked) = Store::open_directory(root.path())?;
    assert_eq!(checked.thread.turns[&65].model, "updated");
    assert!(checked.history[65].images.is_empty());
    assert!(!checked.thread.tool_results.contains(&66));
    assert!(checked.thread.turns.contains_key(&4097));
    assert_eq!(checked.history[4096].content, "another");
    checked.switch_chat(Some(4))?;
    assert_eq!(checked.history, original.history);
    assert!(checked.thread.turns == original.thread.turns);
    Ok(())
}

#[test]
fn legacy_upgrade_and_interrupted_publication_preserve_the_last_commit() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("session.json");
    let mut state = sample(256);
    let old = [
        SESSION_MAGIC,
        &vault::local(&serde_json::to_vec(&state)?, true)?,
    ]
    .concat();
    fs::write(&path, &old)?;
    let (store, loaded) = Store::open_directory(dir.path())?;
    assert_eq!(state.history, loaded.history);
    assert_eq!(fs::read(&path)?, old);
    let mut disk = Paged::new()?;
    disk.interrupt = true;
    assert!(disk.save(&path, &state).is_err());
    assert_eq!(fs::read(&path)?, old);
    disk.interrupt = false;
    disk.save(&path, &state)?;
    let manifest = fs::read(&path)?;
    assert!(manifest.starts_with(MAGIC));
    state.history[0].content = "unsaved".into();
    disk.interrupt = true;
    assert!(disk.save(&path, &state).is_err());
    assert_eq!(fs::read(&path)?, manifest);
    drop(store);
    let (store, mut state) = Store::open_directory(dir.path())?;
    assert!(state.history[0].content.starts_with("private-row-0 "));
    state.history.truncate(115);
    state.thread.turns.retain(|i, _| *i < 115);
    state.thread.tool_results.retain(|i| *i < 115);
    state.history[0].content = "saved".into();
    store.save(&state)?;
    drop(store);
    let (_, reopened) = Store::open_directory(dir.path())?;
    assert_eq!(reopened.history, state.history);
    assert!(reopened.thread.turns == state.thread.turns);
    Ok(())
}

#[test]
fn corruption_blocks_serialization_and_saves_without_repairing_on_read() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let path = dir.path().join("session.json");
    let (store, _) = Store::open_directory(dir.path())?;
    store.save(&sample(512))?;
    drop(store);
    let pages = journal(dir.path());
    let original = fs::read(&path)?;
    let mut damaged = fs::read(&pages)?;
    damaged[20] ^= 1;
    fs::write(&pages, &damaged)?;
    let (store, mut state) = Store::open_directory(dir.path())?;
    assert!(state.history[2].check_page().is_err());
    assert!(state.storage_error.message().is_some());
    assert!(serde_json::to_vec(&state).is_err());
    state.serial += 1;
    assert!(store.save(&state).is_err());
    drop(store);
    assert_eq!(fs::read(&path)?, original);
    assert_eq!(fs::read(&pages)?, damaged);
    fs::write(&pages, &damaged[..damaged.len() - 1])?;
    assert!(Store::open_directory(dir.path()).is_err());
    fs::remove_file(&pages)?;
    assert!(Store::open_directory(dir.path()).is_err());
    Ok(())
}

#[test]
fn writer_barriers_keep_the_committed_branch_after_queued_changes() -> Result<()> {
    let dir = tempfile::tempdir()?;
    let (store, _) = Store::open_directory(dir.path())?;
    let mut state = sample(257);
    store.save(&state)?;
    for n in 1..12 {
        state.history[1].content = format!("queued {n}");
        store.checkpoint(&state, n)?;
    }
    state.history[1].content = "approved".into();
    store.save(&state)?;
    drop(store);
    let (_store, s) = Store::open_directory(dir.path())?;
    assert_eq!(s.history[1].content, "approved");
    Ok(())
}
