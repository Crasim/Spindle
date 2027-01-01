use super::*;
use serde_json::json;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

pub(super) async fn scan(lib: &Library, selected: &str, force: bool) -> Result<Index> {
    read(lib, selected, force, None, None).await
}

/// A foreground check must not wait for all other histories. Never use
/// this shortcut to authorize native sends or confirm a handoff.
pub(super) async fn focused(
    lib: &Library, selected: &str, force: bool, kind: &str, sid: &str,
) -> Result<Index> {
    if matches!(kind, "codex" | "claude-code") && lib.enabled.contains(kind) && !sid.is_empty() {
        let mut one = Library::default();
        one.enabled.insert(kind.to_owned());
        if let Some(old) = lib.index.entries.get(selected) {
            let mut index = Index::default();
            index.entries.insert(selected.to_owned(), old.clone());
            one.index = Arc::new(index);
        }
        let mut book = read(&one, selected, force, Some(sid), None).await?;
        if let Some(row) = book.entries.values().next()
            && book.entries.len() == 1 && row.kind == kind && row.sid == sid
            && (selected.is_empty() || row.key == selected)
            && !row.history_gap
        {
            book.focused = true;
            return Ok(book);
        }
    }
    // Renames, removals, nonstandard filenames and paginated forks need
    // the full index, including the verified path of the parent.
    scan(lib, selected, force).await
}

/// One foreground preview. No account, sharing or follow settings are inherited.
pub(super) async fn imported_project(ids: &BTreeSet<String>, previous: Option<Arc<Index>>) -> Result<Index> {
    ensure!(!ids.is_empty(), "No imported Claude sessions.");
    let mut local = Library::default();
    local.enabled.insert("claude-code".to_owned());
    if let Some(index) = previous { local.index = index; }
    let mut catalog = read(&local, "", false, None, Some(ids)).await?;
    let keys: BTreeSet<_> = catalog.entries.values()
        .filter(|s| ids.contains(&s.sid) && !s.timeline.is_empty())
        .map(|s| s.timeline.clone()).collect();
    ensure!(keys.len() == 1, "Could not match these saved sessions to a single local Claude project. Open Saved sessions to read the individual copies.");
    let key = keys.into_iter().next().unwrap();
    catalog.timeline = local.index.timeline.clone();
    local.index = Arc::new(catalog);
    let mut book = read(&local, &key, false, None, Some(ids)).await?;
    book.entries.retain(|_, s| s.timeline == key);
    ensure!(book.timeline.is_some() && book.entries.values().any(|s| ids.contains(&s.sid)),
        "Claude project changed while opening. Refresh to try again.");
    Ok(book)
}

async fn read(lib: &Library, selected: &str, force: bool, focus: Option<&str>, project_ids: Option<&BTreeSet<String>>) -> Result<Index> {
    let path = crate::migration::interpreter().context(
        "Install Python 3.11 or newer in Spindle’s dependency settings to connect local histories.",
    )?;
    let mut cmd = Command::new(&path);
    cmd.current_dir(path.parent().unwrap()).args(["-I","-S","-B","-X","utf8","-c",
        "import sys,json; code,payload=json.load(sys.stdin); exec(code,{'__name__':'connected_reader','request':payload})"]);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    run(lib, selected, force, focus, project_ids, cmd).await
}

async fn run(lib: &Library, selected: &str, force: bool, focus: Option<&str>, project_ids: Option<&BTreeSet<String>>, mut cmd: Command) -> Result<Index> {
    let mut wanted: BTreeSet<&str> = lib
        .shares
        .keys()
        .filter_map(|k| k.split_once(':').map(|(_, id)| id))
        .collect();
    if !selected.is_empty() {
        wanted.insert(selected);
    }
    if let Some(key)=lib.inspecting.as_deref(){
        wanted.insert(key);
    }
    let mut index = BTreeMap::new();
    let mut loaded = BTreeMap::new();
    let mut stamps = BTreeMap::new();
    let bulk: Vec<_> = SYNC_ALL_SOURCES
        .into_iter()
        .filter(|kind| lib.enabled.contains(*kind) && lib.sync_all.contains_key(*kind))
        .collect();
    for (key, s) in &lib.index.entries {
        if (!force || key != selected)
            && lib.enabled.contains(&s.kind)
            && !s.fid.is_empty()
            && !s.unavailable
        {
            index.insert(&s.fid, s);
        }
        let open = wanted.contains(key.as_str());
        if !force && key == selected && s.recovered && !s.unavailable && !s.lines.is_empty() {
            stamps.insert(key, &s.stamp);
        }
        let saved = !open && lib.published.get(key) == Some(&s.revision);
        if (!force || key != selected)
            && (open || bulk.contains(&s.kind.as_str()))
            && (!s.lines.is_empty() || saved)
            && !s.revision.is_empty()
            && !s.unavailable
        {
            loaded.insert(key, &s.revision);
            if key != selected || (s.delegates.is_some() && !s.history_gap)
                || !matches!(s.kind.as_str(), "claude-code"|"codex") {
                stamps.insert(key, &s.stamp);
            }
        }
    }
    let cache = lib.index.timeline.as_ref().filter(|t| !force && t.key == selected)
        .map(|t| &t.cache);
    let input = serde_json::to_vec(
        &json!([concat!(include_str!("../pylib/spindle_migrate.py"),"\n",
        include_str!("../pylib/usage_history.py"),"\n",include_str!("../pylib/project_history.py"),"\n",
        include_str!("../pylib/connected.py")),
        {"sources":lib.enabled,"index":index,"wanted":wanted,"selected":selected,"bulk":bulk,
            "loaded":loaded,"stamps":stamps,"focus":focus,"project_ids":project_ids,"project_cache":cache}]),
    )?;
    let mut proc = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not start the local session reader")?;
    let mut out = Vec::new();
    const LIMIT: u64 = 192 * 1024 * 1024;
    tokio::time::timeout(Duration::from_secs(90), async {
        let mut stdin = proc.stdin.take().unwrap();
        stdin.write_all(&input).await?;
        drop(stdin);
        proc.stdout
            .take()
            .unwrap()
            .take(LIMIT)
            .read_to_end(&mut out)
            .await?;
        ensure!(
            out.len() < LIMIT as usize,
            "Too many active library messages. Unshare some threads first."
        );
        ensure!(
            proc.wait().await?.success(),
            "History reader failed. Your sessions were left unchanged."
        );
        Ok::<_, anyhow::Error>(())
    })
    .await
    .context("History scan timed out")??;
    let mut book: Index = serde_json::from_slice(&out).context("Invalid session index")?;
    if let Some(project) = &book.timeline {
        ensure!(project.key == selected && lib.enabled.contains("claude-code")
            && project.valid(&book.entries), "Project identity changed");
    }
    for (key, s) in &mut book.entries {
        ensure!(
            s.key == *key && lib.enabled.contains(&s.kind),
            "Source identity changed"
        );
        let open = wanted.contains(key.as_str()) || focus == Some(s.sid.as_str());
        if s.recovered {
            s.revision.clear();
            if key == selected && s.lines.is_empty()
                && let Some(old) = lib.index.entries.get(key)
                && old.recovered && old.stamp == s.stamp && old.sid == s.sid
            {
                s.lines = old.lines.clone();
                s.delegates = old.delegates.clone();
                s.activity = old.activity.clone();
            }
        }
        if open && s.unavailable {
            // A partial final JSON record is common during streaming. Keep the
            // previous view readable, without permitting a send or a branch.
            if let Some(old) = lib.index.entries.get(key)
                && old.sid == s.sid && !old.lines.is_empty()
            {
                *s = old.clone();
                s.unavailable = true;
            }
        } else if open {
            s.read_at = now();
        }
        if !open && !bulk.contains(&s.kind.as_str()) {
            s.revision.clear();
        } else if s.lines.is_empty()
            && !s.revision.is_empty()
            && !s.unavailable
            && (open || lib.published.get(key) != Some(&s.revision))
            && let Some(old) = lib
                .index
                .entries
                .get(key)
                .filter(|old| old.revision == s.revision)
        {
            s.lines = old.lines.clone();
            if key == selected && old.stamp == s.stamp && s.delegates.is_none() {
                s.delegates = old.delegates.clone();
                s.activity = old.activity.clone();
                s.inherited = old.inherited.clone();
                s.inherited_jobs = old.inherited_jobs;
                s.history_gap = old.history_gap;
            }
        }
        ensure!(
            s.lines
                .iter()
                .all(|l| matches!(l.role.as_str(), "user" | "assistant")),
            "Unsupported message type"
        );
    }
    Ok(book)
}
