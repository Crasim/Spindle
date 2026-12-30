use super::*;
use crate::engine::cli_helpers::Cli;
use std::process::Command;

pub(crate) struct Session {
    pub kind: String,
    pub sid: Option<String>,
    pub folder: PathBuf,
    pub models: Vec<String>,
}

pub(crate) fn uuid(id: &str) -> bool {
    id.len() == 36
        && id.bytes().enumerate().all(|(i, c)| {
            if matches!(i, 8 | 13 | 18 | 23) {
                c == b'-'
            } else {
                c.is_ascii_hexdigit()
            }
        })
}

pub(super) fn arguments(session: &Session, server: &Endpoints) -> Result<Vec<String>> {
    if let Some(id) = &session.sid {
        ensure!(uuid(id), "This session ID cannot be resumed safely.")
    }
    let mut args = vec![];
    match session.kind.as_str() {
        "claude-code" => {
            let hooks: serde_json::Map<String, Value> = HOOKS
                .iter()
                .map(|e| {
                    (
                        e.to_string(),
                        json!([{"hooks":[{"type":"http","url":server.hook,"timeout":2}]}]),
                    )
                })
                .collect();
            args.extend(["--settings".into(), json!({"hooks":hooks}).to_string()]);
            if !session.models.is_empty() {
                let config =
                    json!({"mcpServers":{"spindle_session":{"type":"http","url":server.mcp}}});
                args.extend([
                    "--mcp-config".into(),
                    config.to_string(),
                    "--allowedTools".into(),
                    "mcp__spindle_session__spindle_delegate".into(),
                ]);
            }
            if let Some(id) = &session.sid {
                args.extend(["--resume".into(), id.clone()])
            }
        }
        "codex" => {
            if !session.models.is_empty() {
                for key in [
                    format!("url=\"{}\"", server.mcp),
                    "tool_timeout_sec=180".into(),
                    "enabled_tools=[\"spindle_delegate\"]".into(),
                ] {
                    args.extend(["-c".into(), format!("mcp_servers.spindle_session.{key}")]);
                }
            }
            if let Some(id) = &session.sid {
                args.extend(["resume".into(), id.clone()])
            }
        }
        _ => bail!("Choose claude-code or codex"),
    }
    Ok(args)
}

fn safe_folder(folder: &Path) -> Result<()> {
    let path = folder.to_string_lossy();
    ensure!(
        folder.is_absolute()
            && folder.is_dir()
            && !path.starts_with("//")
            && (!path.starts_with(r"\\")
                || path.starts_with(r"\\?\") && !path.starts_with(r"\\?\UNC\")),
        "Choose a local project folder"
    );
    Ok(())
}

fn launch(
    binary: &Path,
    folder: &Path,
    args: &[String],
    window: bool,
) -> Result<std::process::Child> {
    let mut command = Command::new(binary);
    #[cfg(target_os = "linux")]
    if window {
        let terminal = [
            "/usr/bin/x-terminal-emulator",
            "/usr/bin/konsole",
            "/usr/bin/xterm",
        ]
        .into_iter()
        .find(|t| Path::new(t).is_file())
        .context("No terminal launcher found. Run spindle companion from your terminal.")?;
        command = Command::new(terminal);
        command.arg("-e").arg(binary);
    }
    #[cfg(windows)]
    if window {
        use std::os::windows::process::CommandExt;
        // User-initiated interactive session, never a hidden CLI print invocation.
        command.creation_flags(0x00000010);
    }
    #[cfg(not(any(target_os = "linux", windows)))]
    ensure!(
        !window,
        "Run spindle companion from a terminal on this platform"
    );
    command
        .current_dir(folder)
        .args(args)
        .spawn()
        .context("Could not open native terminal session")
}

async fn run(
    root: PathBuf,
    session: Session,
    events: mpsc::SyncSender<Value>,
    window: bool,
    cancel: tokio::sync::oneshot::Receiver<()>,
) -> Result<()> {
    safe_folder(&session.folder)?;
    let cli = match session.kind.as_str() {
        "claude-code" => Cli::Claude,
        "codex" => Cli::Codex,
        _ => bail!("Choose claude-code or codex"),
    };
    let binary = cli.find()?;
    if cli == Cli::Codex {
        let policy = control(root.clone(), json!({"op":"companion-policy"})).await?;
        ensure!(
            policy["codex"] == true,
            "Codex is blocked by this workspace's account protections."
        );
    }
    let server = serve(&root, session.models.clone(), events.clone()).await?;
    let args = arguments(&session, &server)?;
    let child = launch(&binary, &session.folder, &args, window)?;
    let mut child = child;
    let _ = events.try_send(json!({"event":"opened"}));
    let mut cancel = cancel;
    loop {
        if let Some(exit) = child.try_wait()? {
            ensure!(
                exit.success(),
                "The native session exited with {exit}. Review the terminal before retrying."
            );
            return Ok(());
        }
        tokio::select! {_=tokio::time::sleep(Duration::from_millis(250))=>{}, _=&mut cancel=>{
            // Disconnecting Spindle must not terminate the user's native session.
            std::thread::spawn(move||{let _=child.wait();});
            return Ok(())
        }}
    }
}

pub(crate) struct Watch {
    pub events: mpsc::Receiver<Value>,
    _keep: tokio::sync::oneshot::Sender<()>,
}

pub(crate) fn start(root: PathBuf, session: Session, window: bool) -> Result<Watch> {
    let (tx, events) = mpsc::sync_channel(256);
    let (keep, cancel) = tokio::sync::oneshot::channel();
    std::thread::Builder::new()
        .name("spindle-companion".into())
        .spawn(move || {
            let result = tokio::runtime::Builder::new_current_thread()
                .enable_all()
                .build()
                .map_err(anyhow::Error::from)
                .and_then(|rt| rt.block_on(run(root, session, tx.clone(), window, cancel)));
            let _ = tx
                .try_send(json!({"event":"closed","error":result.err().map(|e|format!("{e:#}"))}));
        })?;
    Ok(Watch {
        events,
        _keep: keep,
    })
}

pub(crate) fn cli(args: &[String]) -> Result<()> {
    let mut args = args.iter();
    let kind = args
        .next()
        .context("Use spindle companion claude-code|codex")?
        .clone();
    let folder = std::env::current_dir()?;
    let mut root = folder.clone();
    let mut session = Session {
        kind,
        folder,
        sid: None,
        models: vec![],
    };
    while let Some(k) = args.next() {
        let value = args.next().context("Missing option value")?;
        match k.as_str() {
            "--resume" => session.sid = Some(value.clone()),
            "--worker" => session.models.push(value.clone()),
            "--dir" => root = PathBuf::from(value),
            _ => bail!("Unknown companion option"),
        }
    }
    let handle = start(root.canonicalize()?, session, false)?;
    let mut calls = 0;
    let mut returned = 0;
    let mut batches = 0;
    while let Ok(event) = handle.events.recv() {
        match event["event"].as_str().unwrap_or_default() {
            "assigned" => calls += 1,
            "returned" if event["ok"] == true => returned += 1,
            "MessageDisplay" => batches += 1,
            "closed" => {
                println!(
                    "Spindle · {batches} display batches · {returned}/{calls} delegated tasks completed"
                );
                if let Some(error) = event["error"].as_str() {
                    bail!("{error}")
                }
                return Ok(());
            }
            _ => {}
        }
    }
    bail!("Observer disconnected")
}
