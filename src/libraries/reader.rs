use super::*;
use serde_json::json;
use std::process::Stdio;
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    process::Command,
};

pub(super) async fn scan(lib: &Library, selected: &str, force: bool) -> Result<Index> {
    let path = crate::migration::interpreter().context(
        "Install Python 3.11 or newer in Spindle’s dependency settings to connect local histories.",
    )?;
    let mut cmd = Command::new(&path);
    cmd.current_dir(path.parent().unwrap()).args(["-I","-S","-B","-X","utf8","-c",
        "import sys,json; code,payload=json.load(sys.stdin); exec(code,{'__name__':'connected_reader','request':payload})"]);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    run(lib, selected, force, cmd).await
}

async fn run(lib: &Library, selected: &str, force: bool, mut cmd: Command) -> Result<Index> {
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
    let input = serde_json::to_vec(
        &json!([concat!(include_str!("../pylib/spindle_migrate.py"),"\n",
        include_str!("../pylib/usage_history.py"),"\n",include_str!("../pylib/connected.py")),
        {"sources":lib.enabled,"index":index,"wanted":wanted,"selected":selected,"bulk":bulk,"loaded":loaded,"stamps":stamps}]),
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
    for (key, s) in &mut book.entries {
        ensure!(
            s.key == *key && lib.enabled.contains(&s.kind),
            "Source identity changed"
        );
        let open = wanted.contains(key.as_str());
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
