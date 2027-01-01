//! Explicit local user actions only. No shell, imported executable paths,
//! credential handling, permission overrides or fallbacks to a new session.
use super::*;
use std::{
    path::{Path, PathBuf},
    process::Stdio,
};
use tokio::{io::AsyncWriteExt, process::Command};

fn executable(kind: &str) -> Result<PathBuf> {
    use crate::engine::cli_helpers::Cli;
    match kind {
        "codex" => return Cli::Codex.find(),
        "claude-code" => return Cli::Claude.find(),
        "opencode" | "hermes" => {}
        _ => anyhow::bail!("Unknown source"),
    }
    let name = format!("{kind}{}", std::env::consts::EXE_SUFFIX);
    let mut dirs: Vec<_> =
        std::env::split_paths(&std::env::var_os("PATH").unwrap_or_default()).collect();
    if let Some(home) = std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
        let home = PathBuf::from(home);
        dirs.extend(
            [
                ".local/bin",
                ".opencode/bin",
                ".hermes/hermes-agent/venv/bin",
                ".hermes/hermes-agent/venv/Scripts",
            ]
            .map(|d| home.join(d)),
        );
    }
    #[cfg(windows)]
    if kind == "opencode"
        && let Some(npm) = std::env::var_os("APPDATA")
    {
        let platform = if cfg!(target_arch = "aarch64") {
            "arm64"
        } else {
            "x64"
        };
        dirs.push(PathBuf::from(npm).join(format!(
            "npm/node_modules/opencode-ai/node_modules/opencode-windows-{platform}/bin"
        )));
    }
    let cwd = std::env::current_dir()?.canonicalize()?;
    dirs.into_iter()
        .filter(|p| p.is_absolute() && p.canonicalize().ok().as_ref() != Some(&cwd))
        .map(|p| p.join(&name))
        .find(|p| p.is_file())
        .with_context(|| {
            format!(
                "Install {} and make {name} available on PATH on this computer.",
                label(kind)
            )
        })
}

pub(super) fn args<'a>(kind: &str, id: &'a str) -> Result<Vec<&'a str>> {
    let uuid = crate::companion::launch::uuid(id);
    let valid = (6..=150).contains(&id.len())
        && id.as_bytes()[0].is_ascii_alphanumeric()
        && id
            .bytes()
            .all(|c| c.is_ascii_alphanumeric() || matches!(c, b'_' | b'-'))
        && !id.eq_ignore_ascii_case("latest");
    Ok(match kind {
        "codex" if uuid => vec![
            "exec",
            "--json",
            "--skip-git-repo-check",
            "--sandbox",
            "read-only",
            // CLI 0.118 calls this codex_hooks. Explicit config keys work
            // across the rename, whereas --disable rejects unknown flags.
            "-c",
            "features.hooks=false",
            "-c",
            "features.codex_hooks=false",
            "--disable",
            "plugins",
            "--disable",
            "apps",
            "--disable",
            "multi_agent",
            "-c",
            "web_search=\"disabled\"",
            "resume",
            id,
            "-",
        ],
        "claude-code" if uuid => vec![
            "--print",
            "--resume",
            id,
            "--tools",
            "",
            "--disable-slash-commands",
            "--strict-mcp-config",
            "--settings",
            "{\"disableAllHooks\":true}",
            "--permission-mode",
            "dontAsk",
        ],
        "opencode" if valid && id.starts_with("ses_") => {
            vec!["run", "--session", id, "--format", "json"]
        }
        "hermes" if valid => vec![
            "chat",
            "--resume",
            id,
            "--query-file",
            "-",
            "--oneshot",
            "--quiet",
            "--source",
            "cli",
        ],
        _ => {
            anyhow::bail!("This session ID cannot be resumed safely. Branch it in Spindle instead.")
        }
    })
}

pub(crate) fn directory(session: &Session) -> Result<PathBuf> {
    let folder = &session.folder;
    if folder.is_empty() && session.kind == "hermes" {
        return std::env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" })
            .map(PathBuf::from)
            .filter(|p| p.is_absolute() && p.is_dir())
            .context("Local home directory unavailable");
    }
    let p = Path::new(folder);
    ensure!(
        p.is_absolute()
            && !folder.starts_with("//")
            && !folder.starts_with('\\')
            && !p
                .components()
                .any(|c| matches!(c, std::path::Component::ParentDir))
            && p.is_dir(),
        "The original working folder is unavailable here. Restore it or branch in Spindle."
    );
    Ok(p.to_owned())
}

pub(super) async fn submit(mut cmd: Command, text: &str) -> Result<()> {
    #[cfg(windows)]
    cmd.creation_flags(0x08000000);
    let mut child = cmd
        .kill_on_drop(true)
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .context("Could not launch the original harness")?;
    tokio::time::timeout(Duration::from_secs(900),async{
        let mut input=child.stdin.take().unwrap();
        input.write_all(text.as_bytes()).await?;
        drop(input);
        ensure!(child.wait().await?.success(),
            "The native CLI stopped. Check its sign-in, session and permission prompts before trying again. Nothing was automatically retried.");
        Ok::<_,anyhow::Error>(())
    }).await.context("Native reply timed out. Check the original session before retrying.")?
}
pub(super) fn matches_reply(old: &Session, new: &Session, text: &str) -> bool {
    if old.key != new.key
        || old.sid != new.sid
        || new.unavailable || new.catching_up
        || !new.lines.starts_with(&old.lines)
    {
        return false;
    }
    let tail = &new.lines[old.lines.len()..];
    tail.first()
        .is_some_and(|l| l.role == "user" && l.content.trim() == text.trim())
        && tail
            .iter()
            .skip(1)
            .take_while(|l| l.role != "user")
            .any(|l| l.role == "assistant" && !l.content.trim().is_empty())
}
pub(super) async fn resume(lib: Library, s: Session, text: String) -> Result<Index> {
    ensure!(
        lib.permits_send(&s.key),
        "Experimental connected send is disabled for this library."
    );
    let mut cmd = Command::new(executable(&s.kind)?);
    cmd.args(args(&s.kind, &s.sid)?).current_dir(directory(&s)?);
    let mut single = Library::default();
    single.index = lib.index.clone();
    single.enabled.insert(s.kind.clone());
    let before = reader::scan(&single, &s.key, true).await?;
    let last = before
        .entries
        .get(&s.key)
        .context("The session is no longer available")?;
    ensure!(
        !last.archived
            && !last.unavailable && !last.catching_up
            && last.revision == s.revision
            && last.folder == s.folder
            && last.sid == s.sid
            && (s.fid.is_empty() || last.stamp == s.stamp),
        "The original session changed. Review it before sending."
    );
    submit(cmd, &text).await?;
    for delay in [0, 500, 1500] {
        tokio::time::sleep(Duration::from_millis(delay)).await;
        let book = reader::scan(&lib, &s.key, true).await?;
        if book
            .entries
            .get(&s.key)
            .is_some_and(|next| matches_reply(&s, next, &text))
        {
            return Ok(book);
        }
    }
    anyhow::bail!(
        "The CLI exited but its reply could not be verified in this thread. Check the original before resending. No automatic retry."
    )
}
