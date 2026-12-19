use super::{Message, Observation, Ollama, helper_activity};
use anyhow::{Context, Result, bail, ensure};
use serde_json::Value;
use std::{env, path::PathBuf, process::Stdio, time::Duration};
use tokio::io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader};

#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Cli {
    Codex,
    Claude,
}

#[test]
fn development_guard_blocks_an_enabled_codex_helper() {
    let mut state = crate::state::State::default();
    state.development_only = true;
    state.cli_helpers.insert(Cli::Codex.id().into());
    let error = Cli::Codex.check_access(&state, state.chat_id, &crate::trust::builtins()[0], false).unwrap_err();
    assert!(error.to_string().contains("development workspace"));
    state.development_only=false;
    state.household_reserve=20;
    let error = Cli::Codex.check_access(&state, state.chat_id, &crate::trust::builtins()[0], false).unwrap_err();
    assert!(error.to_string().contains("household reserve"));
}

impl Cli {
    pub const ALL: [Self; 2] = [Self::Codex, Self::Claude];
    pub fn id(self) -> &'static str {
        match self {
            Self::Codex => "@cli/codex",
            Self::Claude => "@cli/claude",
        }
    }
    pub fn from_id(id: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|cli| cli.id() == id)
    }
    pub fn label(self) -> &'static str {
        match self {
            Self::Codex => "Codex CLI",
            Self::Claude => "Claude Code",
        }
    }
    pub fn login(self) -> &'static str {
        match self {
            Self::Codex => "codex login",
            Self::Claude => "claude auth login",
        }
    }
    pub fn docs(self) -> &'static str {
        match self {
            Self::Codex => "https://developers.openai.com/codex/cli/",
            Self::Claude => "https://code.claude.com/docs/en/quickstart",
        }
    }
    pub fn find(self) -> Result<PathBuf> {
        ensure!(
            cfg!(any(
                target_os = "windows",
                target_os = "macos",
                target_os = "linux"
            )),
            "Enable this helper on the computer running the chat."
        );
        let binary = match self {
            Self::Codex => "codex",
            Self::Claude => "claude",
        };
        let file = format!("{binary}{}", env::consts::EXE_SUFFIX);
        let mut dirs: Vec<_> = env::split_paths(&env::var_os("PATH").unwrap_or_default()).collect();
        if let Some(home) = env::var_os(if cfg!(windows) { "USERPROFILE" } else { "HOME" }) {
            dirs.push(PathBuf::from(home).join(".local/bin"));
        }
        #[cfg(windows)]
        if self == Self::Claude && let Some(local) = env::var_os("LOCALAPPDATA") {
            // WinGet changes the user PATH after installation. Already-open apps still have the old PATH.
            let winget = PathBuf::from(local).join("Microsoft/WinGet");
            dirs.push(winget.join("Links"));
            dirs.push(winget.join("Packages/Anthropic.ClaudeCode_Microsoft.Winget.Source_8wekyb3d8bbwe"));
        }
        #[cfg(windows)]
        if self == Self::Codex
            && let Some(roaming) = env::var_os("APPDATA")
        {
            let (package, target) = if cfg!(target_arch = "aarch64") {
                ("arm64", "aarch64")
            } else {
                ("x64", "x86_64")
            };
            dirs.push(PathBuf::from(roaming).join(format!(
                "npm/node_modules/@openai/codex/node_modules/@openai/codex-win32-{package}/vendor/{target}-pc-windows-msvc/codex")));
        }
        #[cfg(unix)]
        dirs.extend(["/usr/local/bin", "/opt/homebrew/bin"].map(PathBuf::from));
        let cwd = env::current_dir().ok().and_then(|p| p.canonicalize().ok());
        dirs.into_iter()
            .filter(|dir| dir.is_absolute())
            .filter(|dir| {
                cwd.as_deref()
                    .is_none_or(|cwd| dir.canonicalize().ok().as_deref() != Some(cwd))
            })
            .map(|dir| dir.join(&file))
            .find(|p| p.is_file())
            .with_context(|| {
                format!(
                    "Install {} on this device, make {file} available on PATH, then run {}.",
                    self.label(),
                    self.login()
                )
            })
    }

    pub fn permission(self) -> &'static str {
        match self {
            Self::Codex => {
                "Codex CLI can read files visible to its sandbox and run commands in a temporary workspace."
            }
            Self::Claude => "Claude Code can use its file tools in a temporary workspace.",
        }
    }

    pub fn check_access(
        self,
        state: &crate::state::State,
        chat: u64,
        level: &crate::trust::Level,
        read_only: bool,
    ) -> Result<()> {
        use crate::trust::{Capability::*, Permit};
        ensure!(!state.development_only || self != Self::Codex,
            "This development workspace blocks the Codex CLI helper.");
        ensure!(state.household_reserve == 0 || self != Self::Codex,
            "The Codex CLI cannot verify the household reserve. Choose a local model or a separately billed API.");
        ensure!(
            state.cli_helpers.contains(self.id()),
            "Enable {} in Settings › Computer use on the device running this chat.",
            self.label()
        );
        ensure!(
            super::local_host_access(state, chat),
            "Use Run on to start this chat on the device with the CLI enabled."
        );
        ensure!(
            !read_only,
            "This read-only task cannot launch an external coding CLI."
        );
        let required: &[_] = match self {
            Self::Codex => &[CallModel, Native, Sandbox, Shell, ReadOutside],
            Self::Claude => &[CallModel, Native, Sandbox, ReadOutside],
        };
        let project_cap = super::model_calls::ceiling(state, chat);
        for &cap in required {
            ensure!(
                level.get(cap) != Permit::Deny
                    && project_cap
                        .as_ref()
                        .is_none_or(|l| l.get(cap) != Permit::Deny),
                "{} requires {} at this model's effective trust level.",
                self.label(),
                cap.label()
            );
        }
        ensure!(
            self != Self::Codex
                || (level.shell_deny.is_empty()
                    && project_cap.as_ref().is_none_or(|l| l.shell_deny.is_empty())),
            "Codex CLI cannot enforce this model's custom shell deny rules. Use a Spindle helper for this task."
        );
        Ok(())
    }

    fn launch_args(self, requested: Option<&str>) -> Result<Vec<&str>> {
        let mut args = self.args().to_vec();
        if let Some(id) = requested.filter(|id| *id != "default") {
            ensure!(models::valid_id(id), "Invalid CLI model ID.");
            args.extend(["--model", id]);
        }
        if self == Self::Codex {
            args.push("-");
        }
        Ok(args)
    }

    fn args(self) -> &'static [&'static str] {
        match self {
            Self::Codex => &[
                "exec",
                "--json",
                "--ephemeral",
                "--skip-git-repo-check",
                "--sandbox",
                "workspace-write",
                "--ignore-user-config",
                "--disable",
                "hooks",
                "--disable",
                "apps",
                "--disable",
                "plugins",
                "--disable",
                "multi_agent",
                "--disable",
                "browser_use",
                "--disable",
                "computer_use",
                "-c",
                "web_search=\"disabled\"",
                "-c",
                "approval_policy=\"never\"",
                "-c",
                "sandbox_workspace_write.network_access=false",
                "-c",
                "sandbox_workspace_write.exclude_slash_tmp=true",
                "-c",
                "sandbox_workspace_write.exclude_tmpdir_env_var=true",
            ],
            Self::Claude => &[
                "-p",
                "--verbose",
                "--output-format",
                "stream-json",
                "--setting-sources",
                "",
                "--no-session-persistence",
                "--disable-slash-commands",
                "--strict-mcp-config",
                "--mcp-config",
                "{\"mcpServers\":{}}",
                "--settings",
                "{\"disableAllHooks\":true}",
                "--disallowedTools",
                "mcp__*",
                "--permission-mode",
                "dontAsk",
                "--tools",
                "Read,Edit,Write,Glob,Grep",
                "--allowedTools",
                "Read(./**)",
                "Edit(./**)",
                "Write(./**)",
                "Glob",
                "Grep",
            ],
        }
    }
}

pub(crate) mod models;
mod process;

#[cfg(test)]
mod tests;

const RECORD_LIMIT: usize = 2 * 1024 * 1024;
const STREAM_LIMIT: usize = 32 * 1024 * 1024;
const LOG_LIMIT: usize = 96;

fn excerpt(text: &str, limit: usize) -> String {
    if text.len() <= limit {
        return text.into();
    }
    format!("{}…", &text[..text.floor_char_boundary(limit)])
}

#[derive(Default)]
struct Stream {
    last_message: String,
    done: bool,
}

impl Stream {
    fn event(&mut self, cli: Cli, record: &Value, usage: &mut Observation) -> Result<Vec<String>> {
        let mut entries = vec![];
        let kind = record["type"].as_str().unwrap_or_default();
        match (cli, kind) {
            (Cli::Codex, "thread.started") | (Cli::Claude, "system")
                if kind != "system" || record["subtype"] == "init" =>
            {
                entries.push(format!("{} started", cli.label()))
            }
            (Cli::Codex, "item.started" | "item.completed") => {
                let item = &record["item"];
                match item["type"].as_str() {
                    Some("agent_message") if kind == "item.completed" => {
                        let text =
                            helper_activity::public_text(item["text"].as_str().unwrap_or(""));
                        if !text.is_empty() {
                            entries.push(excerpt(&text, 800));
                            self.last_message = text;
                        }
                    }
                    Some("command_execution") => {
                        let action = if kind == "item.started" {
                            "Running"
                        } else {
                            "Ran"
                        };
                        let command = excerpt(item["command"].as_str().unwrap_or("command"), 240);
                        let status = item["exit_code"]
                            .as_i64()
                            .map(|code| format!(" (exit {code})"))
                            .unwrap_or_default();
                        entries.push(format!("{action} {command}{status}"));
                    }
                    Some("file_change") if kind == "item.completed" => {
                        for change in item["changes"].as_array().into_iter().flatten().take(12) {
                            if let Some(path) = change["path"].as_str() {
                                entries.push(format!("Changed {}", excerpt(path, 200)));
                            }
                        }
                    }
                    _ => {}
                }
            }
            (Cli::Codex, "turn.completed") => {
                self.done = true;
                counters(&record["usage"], usage);
            }
            (Cli::Codex, "turn.failed") => bail!(
                "{}",
                excerpt(
                    record["error"]["message"]
                        .as_str()
                        .unwrap_or("Codex turn failed"),
                    600
                )
            ),
            (Cli::Claude, "assistant") => {
                for block in record["message"]["content"]
                    .as_array()
                    .into_iter()
                    .flatten()
                {
                    match block["type"].as_str() {
                        Some("text") => {
                            let text =
                                helper_activity::public_text(block["text"].as_str().unwrap_or(""));
                            if !text.is_empty() {
                                entries.push(excerpt(&text, 800));
                            }
                        }
                        Some("tool_use") => {
                            if let Some(name) = block["name"].as_str() {
                                let path = block["input"]["file_path"]
                                    .as_str()
                                    .map(|p| format!(" {}", excerpt(p, 200)))
                                    .unwrap_or_default();
                                entries.push(format!("Used {}{path}", excerpt(name, 64)));
                            }
                        }
                        _ => {}
                    }
                }
            }
            (Cli::Claude, "result") => {
                ensure!(
                    record["subtype"] == "success" && record["is_error"] != true,
                    "Claude Code ended the task: {}",
                    excerpt(
                        record["result"]
                            .as_str()
                            .or(record["subtype"].as_str())
                            .unwrap_or("failed"),
                        600
                    )
                );
                self.done = true;
                self.last_message =
                    helper_activity::public_text(record["result"].as_str().unwrap_or(""));
                counters(&record["usage"], usage);
                usage.output_limited = record["stop_reason"] == "max_tokens";
            }
            _ => {}
        }
        Ok(entries)
    }

    fn finish(self) -> Result<String> {
        ensure!(
            self.done,
            "The CLI closed its stream before reporting a completed turn."
        );
        ensure!(
            !self.last_message.trim().is_empty(),
            "The CLI completed without a public reply."
        );
        Ok(self.last_message)
    }
}

fn counters(value: &Value, usage: &mut Observation) {
    usage.input = value["input_tokens"].as_u64().unwrap_or_default();
    usage.output = value["output_tokens"].as_u64().unwrap_or_default();
}

pub(super) async fn run(
    cli: Cli,
    requested: Option<&str>,
    messages: &[Message],
    api: &Ollama,
    usage: &mut Observation,
    log: &mut Vec<String>,
    reported_model: &mut Option<String>,
) -> Result<String> {
    let program = cli.find()?;
    let work = tempfile::Builder::new()
        .prefix("spindle-helper-")
        .tempdir()?;
    let mut cmd = tokio::process::Command::new(&program);
    if cli == Cli::Claude {
        cmd.env("CLAUDE_CODE_SAFE_MODE", "1");
    }
    cmd.args(cli.launch_args(requested)?);
    cmd.current_dir(work.path())
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .kill_on_drop(true);
    #[cfg(windows)]
    cmd.creation_flags(0x0800_0000);
    #[cfg(unix)]
    cmd.process_group(0);
    // Only the assignment goes to stdin. The model cannot choose executable paths or flags.
    let mut child = cmd
        .spawn()
        .with_context(|| format!("Start {} at {}", cli.label(), program.display()))?;
    #[cfg(any(unix, windows))]
    let _tree = process::ProcessTree::attach(&child)?;
    let mut stdin = child.stdin.take().context("Open CLI input")?;
    let stdout = child.stdout.take().context("Open CLI events")?;
    let stderr = child.stderr.take().context("Open CLI diagnostics")?;
    let context: Vec<_> = messages.iter().map(|m| (&m.role, &m.content)).collect();
    let prompt = format!(
        "Complete the assigned task in your temporary workspace. Your reply goes back to the requesting Spindle model. Include deliverable files as full fenced code blocks with filename=relative/path on the opening fence. Report the checks you actually ran. Request missing inputs from the lead. Assignment and helper conversation:\n{}",
        serde_json::to_string(&context)?
    );
    let send = async move {
        stdin.write_all(prompt.as_bytes()).await?;
        stdin.shutdown().await
    };
    let read = async {
        let mut stream = Stream::default();
        let mut reader = BufReader::new(stdout);
        let mut consumed = 0;
        let mut line = Vec::new();
        loop {
            line.clear();
            if (&mut reader)
                .take((RECORD_LIMIT + 1) as u64)
                .read_until(b'\n', &mut line)
                .await?
                == 0
            {
                break;
            }
            consumed += line.len();
            ensure!(
                line.len() <= RECORD_LIMIT && consumed <= STREAM_LIMIT,
                "The CLI exceeded the event stream limit."
            );
            if line.iter().all(|b| b.is_ascii_whitespace()) {
                continue;
            }
            let value = serde_json::from_slice(&line)
                .context("Invalid CLI event stream; check the installed CLI version")?;
            if let Some(model) = models::reported(cli, &value) {
                *reported_model = Some(model.to_owned());
            }
            for entry in stream.event(cli, &value, usage)? {
                if log.len() == LOG_LIMIT {
                    log.remove(0);
                }
                log.push(entry);
                if let Some(tx) = &api.1 {
                    tx.send_modify(|p| p.text = log.join("\n\n"));
                }
            }
        }
        Ok::<_, anyhow::Error>(stream)
    };
    let diagnostics = async {
        // Drain stderr to avoid backpressure. Only translate recognized startup problems into chat.
        let mut flags = (false, false);
        let mut reader = BufReader::new(stderr);
        let mut bytes = vec![];
        loop {
            bytes.clear();
            if (&mut reader)
                .take(8192)
                .read_until(b'\n', &mut bytes)
                .await?
                == 0
            {
                break;
            }
            let text = String::from_utf8_lossy(&bytes).to_ascii_lowercase();
            flags.0 |= [
                "not logged in",
                "unauthorized",
                "not authenticated",
                "login required",
            ]
            .iter()
            .any(|s| text.contains(s));
            flags.1 |= ["unexpected argument", "unknown option", "unknown feature"]
                .iter()
                .any(|s| text.contains(s));
        }
        Ok::<_, std::io::Error>(flags)
    };
    tokio::time::timeout(Duration::from_secs(900), async {
        let (stream, flags, status, _) = tokio::try_join!(
            read,
            async { Ok(diagnostics.await?) },
            async { Ok(child.wait().await?) },
            async {
                match send.await {
                    Err(e) if e.kind() == std::io::ErrorKind::BrokenPipe => Ok(()),
                    result => Ok(result?),
                }
            }
        )?;
        ensure!(
            !flags.0 || status.success(),
            "Sign in on the execution device with {}.",
            cli.login()
        );
        ensure!(
            !flags.1 || status.success(),
            "Update {} to a version supporting the required isolation flags.",
            cli.label()
        );
        ensure!(
            status.success(),
            "{} exited with {status}. Check CLI sign-in ({}) and version on the execution device.",
            cli.label(),
            cli.login()
        );
        stream.finish()
    })
    .await
    .context("The external helper timed out")?
}
