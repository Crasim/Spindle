# Moving development projects into Spindle

Start with **one project**. The desktop builds a preview from folders or exports you choose. It can combine chats from several tools, then collect files from multiple machines into one project directory. It never follows a working directory written in a transcript. Use offline copies or a share you have already mounted.

## Keep development separate

Open a dedicated workspace from PowerShell. From the repository root, the development build accepts this command.

```powershell
.\target\debug\spindle.exe --development "D:\Spindle\Development"
```

Spindle creates the workspace if necessary. The flag enables **Block ChatGPT sign-in and the Codex CLI in this workspace** under **Settings → Household usage** before starting work. The setting persists locally. A normal launch in the same directory retains it. Using the flag again re-enables protection. A separate workspace has its own chat state and provider settings. Spindle's project library is shared on the device.

Choose a local model or an API connection billed separately from family chat. To share the plan, turn off the full block and enable [Keep a ChatGPT plan reserve](user-guide.md#saving-chatgpt-usage-for-the-household). Spindle checks reported plan usage before each protected request. External programs, independently configured proxies, already running work and other machines can still use the allowance. Set the guard on each execution host and review remote routes before enabling them.

## Review a project

For an [Open WebUI folder or chat export](https://docs.openwebui.com/features/chat/files-import-export/), choose **Open WebUI** and add its JSON. The preview groups chats by folder ID within each file, with an option to select chats individually. It follows the selected message through its parents. Import [Open WebUI notes](https://github.com/open-webui/open-webui/blob/main/backend/open_webui/models/notes.py) separately under **Import a file**. See [project transfers](user-guide.md#import-open-webui-chats-and-notes) for sending project conversations back.

If a source needs Python and the reader is missing, **Set up Python** downloads Spindle’s verified build on supported x64 Windows and Linux desktops. A JSON transfer works without Python. To check installed programs, open [Optional tools and downloads](user-guide.md#optional-tools-and-downloads).

1. Open **Settings → Imports**. Choose a source, pick its folder or export, then click **Add source**. Repeat for other harnesses. On a mounted network share, select just the profile snapshot or export.
2. Optionally include Markdown references. Click **Preview projects**. Search the list and expand groups to inspect prompts, replies and original models. Nothing is selected initially. **Already imported** and **Partially imported** use source chat IDs. Check the destination paths and the number of new chats before continuing.
3. Check the groups that belong together. For example, combine the Codex chats for `C:\Work\Atlas` and the OpenCode chats for `/home/me/atlas` into **Atlas**. Same working paths group automatically. Similar folder names on different paths stay separate. Where a path is missing, the reader uses a source project identity, an OpenClaw agent, or a separate loose chat.
4. Check the name and destination. Spindle suggests its configured projects directory, falling back to **Documents → Spindle Projects**. When the first selected group points to one existing destination, Spindle suggests merging there. Check this path, especially when combining groups. Clear **Add to an existing Spindle project** to choose a new folder.
5. For a chats-only import, leave work folders and references empty. Otherwise use **Add work folder** for each source tree, then **Preview project files**. Review the names and total size. Optional skill, instruction and memory references have separate checkboxes and are saved under `Imported references` as plain text.
6. Check the new chat count and click **Import**. Existing chats stay in their current projects with their edits. If there are no new chats, you can still add selected files or references. Look for the result counts, then open the project from the sidebar. The chats use the destination workspace's selected model. The project folder contains normal Spindle metadata and any files you approved. Chats live in Spindle's workspace store.
7. To collect files later, repeat the preview, select the same chat groups, and choose the existing project. A matching source ID keeps its existing transcript, edits and project. A repeated import adds newly discovered chats. It does not append newer messages to a previously copied chat.

A new project is assembled in a temporary sibling folder before publication. Merges into existing projects add files individually. An interrupted merge can leave added files in place. Repeat the preview and merge to finish. Spindle retains relative paths, skips identical files at a matching path and keeps both versions of differing files, for example `docs/plan.md` and `docs/plan (import 2).md`. The original directories are left intact. A linked file, changed source or file-versus-directory collision can require a fresh preview or a different folder.

**Privacy.** Preview content may include private text. Review it before confirming. The reader masks some common token patterns, skips hidden tool and reasoning records, and never installs hooks, grants tool access or restores previous sign-ins. Selected work folders may still contain secrets, executables or project instructions. Keep unrelated material outside them. Common credential paths, KeePass databases, environment files, links, Spindle metadata, version-control internals and several rebuildable directories are excluded. Normal project and chat sync rules apply after import. Use a separate sync space for development when appropriate.

## Supported inputs

| Source | Select | What comes across |
| --- | --- | --- |
| Codex | A `.codex` snapshot or session JSONL | Visible session messages, titles from the index, working folder, archived sessions, available model and cumulative token data |
| Claude Code | Claude Code home, its projects folder, an individual session directory or a JSONL file | Main conversation, custom titles, working folder and available usage |
| Claude | An account export ZIP or conversations JSON | Human and assistant messages, title and project information when supplied |
| OpenAI / ChatGPT | [Account export](https://help.openai.com/en/articles/7260999-exporting-your-chatgpt-history-and-data) ZIP, conversations JSON or compatible JSON messages | Visible text on the active branch, numbered conversation files, project identifiers when supplied |
| OpenClaw | A profile containing [agent sessions](https://docs.openclaw.ai/concepts/session) or an individual session JSONL | Messages, working folder or agent group, available usage |
| Hermes | An offline profile, [session export](https://hermes-agent.nousresearch.com/docs/user-guide/sessions/) or `state.db` | Sessions and messages from the supported SQLite tables or JSON, available model and token data |
| OpenCode | [Session export](https://opencode.ai/docs/cli/commands/) JSON or an offline [opencode.db](https://opencode.ai/docs/cli/providers) | Session title, directory, visible message text parts and available usage |
| Spindle transfer | Version 1 JSON from the helper below | Previously selected project groups and optional references, without a local Python dependency |

Use a consistent SQLite backup with the harness closed. The reader refuses pending WAL or journal data and opens supported snapshots read-only. Hermes expects `sessions` and `messages`. OpenCode expects `session`, `message` and `part`. If the format has changed, use a JSON export. The importer doesn't recreate private reasoning, tool executions, account configuration or alternative conversation branches. Export attachments and generated binaries must be supplied as work folders. Each preview supports up to 256 MiB of transfer data. Each file collection supports up to 100,000 files and 4 GiB.

## Carry a preview between computers

The desktop can use the Spindle runtime or a system Python 3.11+ installed under standard Program Files on Windows or at `/usr/bin/python3` on Linux. The bundled script also runs on its own using only the standard library. Copy [spindle_migrate.py](../src/pylib/spindle_migrate.py) to the machine holding your snapshots. The first command prints group IDs and counts. Replace `GROUP_ID` with an ID from that preview. Repeat `--project` to carry several groups.

```powershell
python -I -S .\spindle_migrate.py --source codex D:\Snapshots\Codex --source hermes D:\Snapshots\Hermes
python -I -S .\spindle_migrate.py --source codex D:\Snapshots\Codex --source hermes D:\Snapshots\Hermes --project GROUP_ID --out D:\Transfer\Atlas.json
```

The transfer is **plaintext**. Use private storage. The helper refuses to overwrite an existing transfer. The optional `--notes` flag includes all allowlisted Markdown references from the specified profiles, even when you select a single project. Leave it off unless you intend to carry those references. Select **Spindle transfer** on the destination. Copy work folders separately or make them available on a mounted share. After migration, the regular Spindle project ZIP export can carry the project and its files together.

To support a new source, adapt its records in the Python reader, register its name in both source lists, and add synthetic tests. The versioned boundary accepts groups containing chats with a stable source-prefixed ID, title, visible user and assistant messages, optional archive flag, model label and reported usage. Rust reconstructs native conversations from those fields. A transfer cannot supply a destination, permissions, provider credentials or commands.

## Provision an API key through KeePass

Install KeePassXC with its [command-line helper](https://github.com/keepassxreboot/keepassxc/blob/develop/src/cli/Show.cpp) in the standard location, `%ProgramFiles%\KeePassXC\keepassxc-cli.exe` or `/usr/bin/keepassxc-cli`. This integration supports password-unlocked KDBX databases and a single-line API key stored in the entry's **Password** field. Key files, hardware challenges and browser sign-ins are outside this flow.

In **Settings → Model providers → Add provider**, choose OpenAI API, OpenAI-compatible or Claude API. Verify the exact HTTPS base URL. Select **Use a KeePass entry on this device**, pick the database, enter a path such as `Development/Provider`, enter the database password and choose **Test & connect**.

The local broker sends the unlock password to KeePassXC through standard input. It authorizes one provider protocol and base URL. The encrypted workspace saves the database path, entry and binding. The API key is available to Spindle in process memory for 30 minutes. Use **Lock** on the provider to end access earlier or **Unlock KeePass** after expiry or restart. A locked provider cannot use a synced substitute. A peer can receive provider metadata, but the KeePass reference and API key are excluded from credential sync.

### Verify the broker with a disposable database

Spindle uses the CLI directly. The KeePassXC desktop window can stay closed and its Windows startup entry can stay disabled. To repeat the integration test, use a development machine with KeePassXC CLI, Rust, Python 3 and Python's `cryptography` package. From the repository root run

```powershell
cargo test --locked --offline --bin spindle desktop::keepass::integration::real_keepassxc_broker_roundtrip -- --ignored --exact --nocapture
```

The test creates a fresh temporary KDBX, random test credentials and a separate Spindle workspace. It accepts no existing database path. A temporary HTTPS listener on `127.0.0.1` verifies the API key for model discovery and streamed replies. Only the test client trusts its certificate. The test checks bad credentials, missing entries, grant reuse, endpoint restrictions, saving and reloading, locking, unlocking again and disconnecting. It compares the KDBX bytes before and after broker access and removes the temporary directory. The ordinary test suite skips this integration test.

## Read the project totals

**Projects** shows project totals, including archived threads, directly in the library. Open a project for per-chat figures, or open **Conversation settings** in any chat. Time measures queued requests through recorded replies. Overlapping intervals count once in the project total. The report groups saved turns by model and excludes inherited turns on branches. Cached input is part of the input count. Imported activity is a separate estimate from consecutive message gaps of at most 15 minutes within each thread. A dash means the source didn't supply usable data. Removing history can change the totals. Use provider records for billing.
