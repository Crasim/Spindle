# Connected chats

Open **Misc → Connected chats** in the sidebar. Expand **Local libraries** and switch on the harnesses you use. Spindle groups sessions by their recorded project and checks for new sessions and messages automatically. The original harness stays in charge of its files.

## Read a Claude dynamic project

Open **Projects → your project → Main conversation**. Tap the arrow beside **Main conversation** to expand its sub-threads without leaving the current chat. Tap a title to open the thread in the regular chat column. Your messages appear in bubbles on the right and model replies on the left. On phones, choosing a thread closes the drawer.

On the computer where Claude saved its work, Spindle matches the imported session IDs against local history. With Claude Code disconnected, this opens a read-only preview and leaves your connection settings unchanged. Use **Refresh** to pick up newer sessions and continuations.

To update another device, open or refresh **Main conversation** on the computer with the original Claude files. With conversation sync enabled for the project, let both devices sync or use **Sync now** on each, starting with that computer. File sync can stay off. Spindle includes thread IDs, titles, times and link positions with matching saved imports. The map does not include the original files, extra message bodies or local paths. It does not change read status.

On Android or when the original files are unavailable, **Saved history · partial** uses the messages and assignments in your Spindle copies. A dated link marked **Original message unavailable on this device** means Spindle knows where work started but lacks the message text. If the exact assignment has no saved copy, the link opens its confirmed topic. Assignments without a shared thread ID stay separate even if they started from the same prompt. **Open saved chat** opens a task's full saved transcript. **Saved sessions** lists all the individual imports.

For automatic updates, enable **Claude Code** in **Connected chats** and open **Main conversation**. Subsequent checks reuse unchanged sessions. An existing Spindle project with the same working folder also lists the conversation under **Connected chats**. A manual folder link takes priority.

- The main view combines available user and coordinator messages in time order. Spindle recognizes repeated copies by message ID and marks changes of coordinator where Claude recorded them. **Earlier messages** loads more of the timeline.
- Choose **Threads** above the conversation to search and open a topic without opening the sidebar. A count such as **×3** means three original sessions are filed together. Session dividers identify each assignment. Expand **Reports to coordinator** and individual agents for details.
- Follow a **↳** link below a message to see the work it triggered. Links use Claude's recorded message IDs, thread starts and routing records. More than one thread can start at the same message. **← Main** takes you back to the conversation. Tasks without a matching message remain available in the thread list.
- Use **Open original** to inspect a session and **← Project timeline** to return to the same topic. **Original sessions** also lists each source individually.
- **Via parent** means the assignment lacks a direct thread ID and Claude’s saved thread directory lists its parent session under exactly one topic in this project. If that directory arrives later, the open assignment follows its topic.
- **Unlinked assignments** keeps work without a unique topic separate. Conflicting directory entries or contradictory thread IDs on sibling assignments prevent a parent match. Matching titles or a shared coordinator alone never join sessions.

The timeline is read-only. A listed thread may have no local transcript. Opening the timeline leaves Claude’s files untouched and sends no message to a model. Branching and experimental connected send still use individual original sessions.

Check **Summary** for thread and link counts, incomplete sessions or conflicting messages. On wide screens it sits beside the chat. On smaller screens or after closing the panel, open **Summary** above the messages. If an otherwise readable session contains a complete zero-filled record, you can still read messages on both sides of the gap. Spindle withholds that recovered version from sharing, branching, following and connected send. It checks again when the file changes.

For Codex, expand **Sub-threads** under a session to inspect its recorded branches and delegated agents. If a parent is unavailable the child is still listed. Spindle’s own Dynamic Projects keep their interactive main conversation and delegated tasks on the project page.

## Keep the main conversation focused

In a Spindle Dynamic Project, the coordinator is instructed to keep goals, constraints, decisions and outcomes in the main conversation. Each helper receives its own assignment, and revisions reuse that helper’s context. The coordinator is asked to split long work at verified milestones, passing along paths, checks, decisions, blockers and remaining work. The model chooses those milestones. There is no automatic cutoff after a fixed number of messages. Classic projects keep their existing behavior.

Browsing several Claude sessions as one topic does not concatenate their transcripts into a model prompt. Opening an original keeps its own context and permissions.

## When an imported chat looks out of date

**Device sync** reports exchanges between Spindle devices. An imported conversation starts as a **Saved copy** and can be current on every device while the original session has newer messages.

On the original computer, open **Saved copy** in the chat header. For example, choose **Follow Codex in this chat** to check that exact local session. Spindle appends new messages only while the saved history matches and the conversation is idle. If the histories differ, **Check source** explains why the update stopped. Your saved messages stay in place. New messages follow this chat’s existing device sync settings.

Following is local to this computer. It leaves the source files untouched and does not enable Connected send or connect your entire library. Spindle normally checks a followed chat about two seconds after the last check while you view it and every 45 seconds in the background. Open the source badge to see the last check, **Check now**, or **Stop following**. Stopping keeps the messages already added.

To browse the original separately, choose **Connect Codex** to enable its read-only library, or **Open source** if already connected. Use **← My copy** to return. A linked branch offers **Branch · Open source**. Matching uses the original session ID and app, so two chats with the same title stay separate. **Refresh** in Connected chats rereads the selected local transcript even if its file timestamp looks unchanged.

## Work from the latest copy

1. Choose a project and conversation. You can search by folder, title, source computer or model. **Archived** includes archived sessions.
2. Pick a model and choose **Branch in Spindle**. On the source computer, Spindle rereads the transcript before creating a chat. If it cannot get a complete copy, it leaves existing work alone. On a paired device, branching uses the latest complete copy received, which may lag behind the original.
3. Continue in the new chat with Spindle’s usual permissions and sync settings. The branch contains visible text and does not inherit the original working folder, tools or grants. The native session stays untouched.
4. Return to the connected conversation and choose **Open my branch** to continue the last branch, or **New branch** to start again from the latest source. New messages in the original session never overwrite an existing branch. Earlier branches remain ordinary Spindle chats.

## Link a project across apps

On the project page, choose **Connected chats → Link folders…**. Pick the local folder used by Claude Code, Codex or OpenCode. Spindle groups current and future connected chats from all apps that use that folder. Repeat for a second checkout. The list shows the source of each chat and opens it in its original connected view.

You can also open a local connected conversation and choose **Link project…** to pick an existing Spindle project. Search for the Spindle project name in Connected chats to see the group. If a folder belongs elsewhere, choose **Relink** or **Unlink**. The full working directory identifies the source, so two folders called Garden can have separate links.

Links stay on this device. They organize conversations without copying files, merging transcripts, changing permissions, enabling connected send or sharing anything with peers. Remote snapshots omit their source folder. A new branch starts with its own access settings. For an independent import, select groups together under **Bring projects into Spindle** and choose **Add to an existing Spindle project**.

## Choose where to run a message

In a desktop chat, **Run on** selects the computer. **Run in** selects Spindle or an existing local session in Codex, Claude Code or OpenCode. Native sessions require **This computer**. A remote copy is read-only.

1. Choose **Run in** and the app. Connect its library if necessary. **Connected send** is an extra opt-in for that app on this device.
2. Search for the destination session. The original session and linked projects appear first. Open the session and check the title, working folder and latest reply.
3. Spindle copies plain draft text into an empty native draft. Existing native drafts take priority. The original draft, chat history, attachments and project instructions stay in Spindle. To transfer earlier messages, use **Hand off**.
4. Finish any active turn in the other app. Choose **Send via** for that app to submit. Selecting a session alone sends nothing. The app uses its own account and permissions. **← My copy** returns to your Spindle chat.

## Hand off work to another app

1. Enable **Connected send** for the destination app on the computer where both histories live. The destination needs an existing writable local session. Leave the source read-only if you like.
2. Open a local source under **Connected chats** and choose **Hand off…**. To start from Spindle, use **Conversation settings → Context compaction → Hand off…** on the active chat or **Hand off current Spindle chat…** above the connected list. Run `/summary` first if you want the selected model to prepare the Spindle summary.
3. Choose a destination. Linked project sessions appear first. Verify the app, folder and chat. Enter the next request, read the outgoing text and explicitly send. The destination's CLI, account, tools and sharing settings apply. This can consume quota and expose the quoted text to that session's sync pool.
4. Spindle checks for a saved reply in the intended session. Only a verified delivery updates the local record of which messages were sent. If interrupted, inspect the destination before trying again.

The first transfer uses visible text, or a saved Spindle summary and subsequent messages. Later transfers use the changes since the last verified handoff between those sessions. Returning to a previous app includes the instruction and reply without nesting earlier transfers. Rewritten history causes a fresh preview. You can also choose **Include earlier messages**. History is bounded to about 60 KB and omissions are shown in the preview. No background summarization runs.

Transfers exclude separate files, images, credentials from account settings and private helper traces. Anything in the visible text or summary can travel, including pasted secrets or quoted tool results. A project link never authorizes a transfer. Peer copies remain read-only.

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

## Reading Claude conversations

Choose **Conversation** for a view organized by human requests. **Work** groups progress messages, task notifications and summaries. On the original computer, Spindle can also count tools, show confirmed project posts and list Claude Agent, Task and Spindle worker results under **Subagents** beside the request that launched them. Expand a result to copy a quote. An agent without a recorded reply is marked as such.

**Transcript** shows the original visible messages in order. It does not include private reasoning, a shell log or the contents of separate agent files. When several Claude Code sessions received the same project request, expand the session count to choose one. Their histories and branch actions stay separate. Identical titles alone never group conversations.

The source computer reads agent summaries and confirmed posts from the selected local session only. These extra details stay out of shared copies and new branch prompts. A paired device can show the reading view from the visible messages it received. A project reply recorded only as a post may therefore appear only on the source computer.

## Sync all Codex, Claude Code or OpenCode chats

On the computer with the original history, open **Connected chats → Local libraries**. Connect the harness there. With a sync pool set up, select **Codex**, **Claude Code** or **OpenCode** under **Sync all**. Confirm each library once. Each switch starts off and applies only to this computer and pool.

OpenCode sync reads the local database, including committed updates in a live write-ahead log. If both storage formats exist, each session appears once. When the newer table has no messages for a session, Spindle checks the earlier format for the same ID. Connecting or syncing OpenCode leaves **Connected send** off unless you enable it separately.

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

Run `python -B tests/connected_roundtrip.py <spindle-test-binary> handoff` to exercise a Codex to Claude Code handoff and the return trip. It uses temporary native sessions and a local provider.
