# CLI and MCP

[Spindle](../README.md)

## Using Spindle from other programs (CLI and MCP)

Whichever Spindle has a workspace open (the window, or a windowless one) also answers other
programs on the same computer. If none is running, the command starts a windowless Spindle,
which stops after five minutes with no requests and no work, and hands the workspace over
when you open the window. Chats started this way appear in the normal chat list.

Commands run in the workspace folder (or pass `--dir`); add `--json` for scripts:

```
spindle ask "Make form.html: a contact form" [--project DIR] [--model qwen3.5:9b] [--goal]
spindle send 12 "Add a phone field"
spindle status [12] [--wait 120]
spindle chats · spindle show 12 [--full] · spindle file 12 form.html [--save out.html]
spindle approve 34 [once|conversation|project] · spindle deny 34   (at a terminal only)
spindle projects · spindle models
```

Anything that needs approval waits for you in the Spindle window, or at a terminal with
`spindle approve`. Scripts and agents can't approve (the command refuses without a terminal,
and MCP has no approve tool).

### Check progress or find a blocker

Run `spindle status` for a workspace overview. For one chat, use
`spindle status 12 --wait 120` or call `spindle_status` with `{"chat":12,"wait_seconds":120}`.
These wait while the chat is queued or running and return as soon as it needs a decision,
goes on hold or finishes. If the wait expires, check again with the same chat ID.

| Chat state | Next step |
| --- | --- |
| `queued`, `running` | Check again later. An earlier answer can still be visible. |
| `waiting_for_input` | Read the question and choices, then answer in the chat. |
| `waiting_for_approval` | Review the proposed action in Spindle or at an interactive terminal. |
| `held` | Check the reason and next attempt time. Open the chat to resume manually if needed. |
| `failed`, `idle` | Review the last response, steps and files before retrying or using the result. |

For scripts, `spindle status 12 --json` includes `state`, `run_id`, `waiting_for_input`,
`waiting_for_approval`, `hold_reason` and `retry_at` (Unix seconds). The run ID, reason
and retry time can be null.

### Native sessions and scoped delegation

From the project folder, run one of these commands. Use the same Spindle workspace directory as the running desktop app for budget accounting. If omitted, it defaults to the current folder.

```text
spindle companion claude-code --dir WORKSPACE --worker @ollama-cloud/ergo:cloud --worker @ollama-cloud/glm-5.4:cloud --worker @ollama-cloud/deepseek-v4.1-flash:1214-cloud
spindle companion codex --dir WORKSPACE --resume SESSION_UUID --worker LOCAL_MODEL
```

Use exact IDs from `spindle models --json`. Omit the optional worker flags to disable delegation. The interactive parent uses its native terminal for questions and approvals. The standalone launcher reports counts on exit. Launch from **Connected chats** in the desktop app for an in-app activity view. A native installation and login are required. Spindle's restrictions on Codex sessions still apply.

The optional session-scoped MCP server offers only `spindle_delegate(model, task)`. It accepts up to eight named models and one text task per model per launch. The input cap is 6,000 UTF-8 bytes and the output cap is 2,048 generated tokens. A repeat with the same task can retrieve the completed result. Other repeated requests are refused. Closing the session revokes its endpoints. A running inference may still count toward usage if the connection ends.

Workers use the machine's loopback Ollama service on port 11434. Spindle checks the selected model, the workspace request budget, and the included allowance for cloud models. It rejects unavailable balances, purchased balances, known automatic billing, or 95% usage of an included window. No other model is substituted. These checks cannot cap charges outside Spindle or guarantee billing against a balance that changes concurrently. Keep paid overage off on the native accounts.

This is separate from the general-purpose MCP server below. You do not need to install the general server, edit global MCP settings or enable experimental connected send to launch a session.

### MCP (Claude Code, Codex, VS Code, other agents)

`spindle mcp --dir WORKSPACE` is an MCP server on stdio with eight tools: `spindle_ask`,
`spindle_send`, `spindle_status`, `spindle_read_chat`, `spindle_list_chats`,
`spindle_list_projects`, `spindle_list_models`, `spindle_get_file`. WORKSPACE is the folder
Spindle runs in (for the desktop shortcut, this folder).

Claude Code:
```
claude mcp add spindle -- "C:\Projects\Spindle\target\release\spindle.exe" mcp --dir "C:\Projects\Spindle"
```
Codex (`~/.codex/config.toml`):
```toml
[mcp_servers.spindle]
command = 'C:\Projects\Spindle\target\release\spindle.exe'
args = ["mcp", "--dir", 'C:\Projects\Spindle']
```
VS Code (`.vscode/mcp.json`):
```json
{ "servers": { "spindle": { "type": "stdio",
  "command": "C:\\Projects\\Spindle\\target\\release\\spindle.exe",
  "args": ["mcp", "--dir", "C:\\Projects\\Spindle"] } } }
```
If the build script put the newest build in `target\staged\release`, use that path, or copy
`spindle.exe` somewhere fixed and point at that.

How it works: the owning Spindle listens on 127.0.0.1 (a random port) and writes the port and
a random token to `%LOCALAPPDATA%\Spindle\control\<workspace>.json` (Linux:
`~/.local/share/Spindle/control/`, mode 0600). Requests must carry the token.
