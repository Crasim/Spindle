use super::*;
use anyhow::Result;
#[cfg(not(target_os = "android"))]
use anyhow::{Context, ensure};
#[cfg(not(target_os = "android"))]
use std::process::Stdio;
#[cfg(not(target_os = "android"))]
use tokio::{io::AsyncWriteExt, process::Command};

#[derive(Clone, Default, Deserialize, Serialize)]
#[serde(default)]
pub struct Source {
    pub rows: Vec<Row>,
    pub checked: i64,
    pub skipped: u64,
    pub files: u64,
    pub unavailable: bool,
    /// Content-free incremental offsets and request IDs. Rebuild after restarting.
    #[serde(skip)]
    pub cache: Value,
}
pub type History = BTreeMap<String, Source>;

#[cfg(target_os = "android")]
pub(super) async fn scan(_: &Reports) -> Option<Result<History>> {
    None
}
#[cfg(not(target_os = "android"))]
pub(super) async fn scan(config: &Reports) -> Option<Result<History>> {
    let sources: Vec<_> = SOURCES[2..]
        .iter()
        .copied()
        .filter(|s| config.enabled.contains(*s))
        .collect();
    if sources.is_empty() {
        return None;
    }
    Some(run(&sources, &config.history).await)
}
#[cfg(not(target_os = "android"))]
async fn run(sources: &[&str], prev: &History) -> Result<History> {
    let python = crate::migration::interpreter().context(
        "History scanning needs Python 3.11+. Install it from Spindle’s dependency settings.",
    )?;
    let mut cmd = Command::new(&python);
    cmd.current_dir(python.parent().unwrap()).args(["-I","-S","-X","utf8","-c",
        "import sys,json; code,payload=json.load(sys.stdin); exec(code,{'__name__':'usage_reader','request':payload})"]);
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut process = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .spawn()?;
    let cache: BTreeMap<_, _> = prev
        .iter()
        .filter(|(k, _)| sources.contains(&k.as_str()))
        .map(|(k, s)| (k, &s.cache))
        .collect();
    let payload = serde_json::to_vec(
        &serde_json::json!([concat!(include_str!("../pylib/spindle_migrate.py"),"\n",include_str!("../pylib/usage_history.py")),
        {"sources":sources,"cache":cache,"since":now()-RETENTION,"now":now()}]),
    )?;
    let output = tokio::time::timeout(std::time::Duration::from_secs(90), async {
        let mut stdin = process.stdin.take().unwrap();
        stdin.write_all(&payload).await?;
        drop(stdin);
        process.wait_with_output().await
    })
    .await
    .context("History check timed out. Previous readings retained.")??;
    ensure!(
        output.status.success(),
        "History scan failed. Previous readings retained."
    );
    let mut v: Value = serde_json::from_slice(&output.stdout)?;
    let mut history = History::new();
    for &name in sources {
        let cache = v[name]["cache"].take();
        let mut source: Source = serde_json::from_value(v[name].take())?;
        source.cache = cache;
        if source.unavailable
            && let Some(old) = prev.get(name)
        {
            source = old.clone();
            source.unavailable = true;
        }
        history.insert(name.to_owned(), source);
    }
    Ok(history)
}
