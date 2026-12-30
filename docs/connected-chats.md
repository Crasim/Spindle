# Connected chats

Open **Misc → Connected chats** in the sidebar. Expand **Local libraries** and switch on the harnesses you use. Spindle groups sessions by their recorded project and checks for new sessions and messages automatically. The original harness stays in charge of its files.

## Work from the latest copy

1. Choose a project and conversation. You can search by folder, title, source computer or model. **Archived** includes archived sessions.
2. Pick a model and choose **Branch in Spindle**. On the source computer, Spindle rereads the transcript before creating a chat. If it cannot get a complete copy, it leaves existing work alone. On a paired device, branching uses the latest complete copy received, which may lag behind the original.
3. Continue in the new chat with Spindle’s usual permissions and sync settings. The branch contains visible text and does not inherit the original working folder, tools or grants. The native session stays untouched.
4. Return to the connected conversation and choose **Open my branch** to continue the last branch, or **New branch** to start again from the latest source. New messages in the original session never overwrite an existing branch. Earlier branches remain ordinary Spindle chats.

## Connected send · Experimental

Off by default, including for previously connected libraries. To opt in on a desktop, open **Connected chats → Local libraries** and select the harness under **Connected send · Experimental**. This permission stays on this computer. Uncheck it or disconnect the library to revoke it. Sharing, refreshing and branching never invoke a native send, even when the option is enabled.

To add a turn to the original session, finish any active turn in the other app first. Select a local conversation, open **Send to original · Experimental**, enter a message and choose **Send via** for that harness. This invokes the installed, signed-in CLI, which may spend account usage, run tools and save the new turn in its own history. Spindle does not insert records into the harness database. Reopen the session in the other app if it hasn't refreshed.

Spindle checks the source again before launching the CLI. Afterward it looks for the prompt and an assistant reply in that session. If the history changed, a read was incomplete or the result is uncertain, check the original before resending. The draft stays in memory until a reply is verified. There are no automatic send retries. **Stop native reply** stops waiting and requests termination of the local process. Work already accepted by a server may finish. The original app and Spindle do not share a writer lock.

## Sources

The desktop reader uses Spindle’s Python runtime or a supported Python 3.11+ installation. It looks for normal profile locations on the computer running Spindle. Start Spindle with the appropriate profile environment if you keep the history elsewhere.

| Source | Live history | Native reply |
| --- | --- | --- |
| Codex | JSONL in `CODEX_HOME` or `~/.codex`, including the archived sessions directory | `codex exec resume` by UUID, with a read-only sandbox. A protected development workspace or household reserve blocks this path because a CLI turn cannot guarantee the reserve. |
| Claude Code | Local project JSONL in `CLAUDE_CONFIG_DIR` or `~/.claude` | `claude --print --resume` by UUID, with tools and hooks off. |
| OpenCode | `opencode.db` in `OPENCODE_DATA_DIR` or the standard XDG OpenCode data directory, including v1 and v2 tables | `opencode run --session` using an installed CLI and the matching local profile. |
| Hermes | `state.db` under `HERMES_HOME` or `~/.hermes` | `hermes chat --resume` with stdin, using a version supporting `--query-file` and `--oneshot`. Sessions without a recorded directory use the user's home directory. |

OpenCode and Hermes apply their own tool permissions. Native calls use the harness’s account and can spend its allowance. They are separate from Spindle model routing and tool approvals. Reading a library never submits prompts. Only explicit sends on the source computer can launch the native CLI. Keep the desktop CLI executable on PATH. On Windows the CLI must be an executable.

## Sync all Codex or Claude Code chats

On the computer with the original history, open **Connected chats → Local libraries**. Connect the harness there. With a sync pool set up, select **Codex**, **Claude Code** or both under **Sync all**. Confirm each library once. Both switches start off and apply only to this computer and pool.

Every device in that pool can read and branch from the visible messages in current, archived and future conversations. Enable **Archived** in the list to see archived chats. Spindle prepares the initial history in batches and checks for new messages automatically. Normal sync schedules and pauses still apply. Allow time for the source computer to finish syncing.

Turning off **Sync all** withdraws the bulk listings on the next sync. Chats you shared individually stay shared. Disconnecting the library removes both choices. Earlier copies and branches may remain. Syncing a library never enables **Connected send** or shares project files, credentials from account settings, or native session IDs. Visible text and titles may contain private information.

## Privacy and sharing

Local libraries are off by default. The **Usage** history settings are independent. The library indexes session headers, reads visible user and assistant text for open or shared conversations, and refreshes about every five seconds in the library or every 45 seconds when idle. The index and local transcript cache live in memory. The encrypted workspace retains source choices, per-harness send opt-ins, links to the most recent branch and explicit sharing selections. There is no bulk import step.

Use **Share… → Share this chat** for an individual conversation. Current and future visible messages, a project label, title, model label and timestamp go to the paired sync pool. Each device sees one source-owned copy. A receiving device can read the thread or branch it in Spindle. To send to the original session, use the source computer. Files, native session IDs and project directory fields are excluded. Anything typed into a visible message can still be shared. **Stop sharing** withdraws the listing on the next sync. Existing copies and branches may remain.

## Limits

- This works with supported local histories. Cloud-only chats, remote-only OpenCode servers, compressed rollouts, tool traces, private reasoning and binary attachments are outside this reader.
- Native replies require a usable session ID and an accessible local working directory. Restore archived conversations in the original harness before replying.
- Visible messages load in groups of 40. There is a 32 MiB text limit per open session and a 32 MiB encoded size limit for each shared transcript. A partial or oversized transcript is never silently sent as a new request.
- To work with a one-time copy, old export or custom project files, use Settings → Imports.

## Verification

`python -B tests/test_connected.py` creates disposable JSONL and live and closed SQLite fixtures. Set `SPINDLE_LIBRARY_TEST_BIN` to the compiled Rust test binary to also check that branching leaves the source files unchanged. The Rust tests cover native argument handling, input isolation, branching, replayed command tickets, household limits and encrypted multi-page sharing. For real CLI round trips, run `python -B tests/connected_roundtrip.py <spindle-test-binary> codex` or substitute `claude-code`. This test uses a temporary home, dummy credentials and a loopback provider. It checks the original client receives both previous replies on the third turn.
