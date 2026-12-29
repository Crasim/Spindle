# What Spindle can borrow from other AI harnesses

Desktop design review · December 18, 2026

## Implementation progress

The desktop now includes work on all eight priorities. The original review and its acceptance targets follow below. The review drew on product documentation and source code. The timings here measure Spindle only.

1. **Paginated storage.** Spindle opens long conversations in pages. See the [storage report](paged-storage-performance.md) and [transcript rendering measurements](long-thread-performance.md).
2. **Incremental saves.** Spindle writes the changed parts of a conversation and shares unchanged [history segments](segmented-history-performance.md) across snapshots.
3. **Account budgets and household reserves.** Set a five-hour or weekly request budget across connections to one ChatGPT account. Runs show the billing route. The [optional household reserve](user-guide.md#saving-chatgpt-usage-for-the-household) checks provider reports before generation, including retries. A report expires after five minutes or at an earlier reset. If no current percentage is available, Spindle stops the protected request. The full development block takes precedence. Tests use synthetic usage headers. A request in progress, another app or another device can still take the account below the reserve.
4. **Tool output.** Spindle shortens duplicate results and excerpts large, older results before summarizing conversation history. It keeps originals in the transcript and makes them available under **Model context**. A test with six repeated shell outputs measured 11,855 estimated tokens of original history and 2,401 in the captured request, including request overhead. These are text estimates. Reported cache reads are tracked separately.
5. **Indexed search.** Ctrl+Shift+F searches native and imported chats, with filters for project, source, assigned device and date. The desktop builds a disposable index in memory on first use, reuses unchanged blocks and verifies candidates against message text. It reads cold pages one at a time and releases them after the scan.
6. **Capability delegation and failover.** An owner can [order devices by capability](user-guide.md#delegating-work-across-devices) for each Bobbin. Gmail, Outlook and prompt-based image generation use connection grants. The executor checks the exact grant again before work starts. Once submitted, a job follows its original ID. A missing or interrupted receipt for a send, draft or image requires reconciliation before repeating that operation. Incoming drafts and sends require approval on the executor.
7. **Portable dependencies.** [Setup checklists](user-guide.md#portable-setup-checklist) use nine built-in tool IDs. Project manifests, project ZIP files and shared Bobbin templates carry them. Spindle synchronizes matching checklists, detects local programs on demand and supplies its own setup paths. An imported list cannot select an installer, enable a connection or authorize an action.
8. **Unified recovery.** The [recovery panel](user-guide.md#recover-a-conversation-and-tracked-files) lets the owner choose a prompt, inspect the branch summary and file changes, then recover the conversation, checkpointed project files or both. A recovered chat opens as a new branch. The original stays available. Recovery checks saved versions and the current project and sandbox contents before changing files.

### Search measurements

The [Windows release measurements](benchmarks/harness-search-windows.txt) used 100,000 synthetic messages in one thread. Each of three runs searched 31 times for the same phrase, which appeared every 1,600 messages. Times include finding and preparing 50 results and checking for another page. The table gives the range across runs. Opening the workspace and drawing the results were outside the measurement.

| Thread storage | Initial index build | Warm first page, median | Warm first page, 95th percentile |
| --- | ---: | ---: | ---: |
| In memory | 34.9–36.7 ms | 0.057–0.104 ms | 0.109–0.156 ms |
| Saved and reopened, encrypted pages | 50.4–56.4 ms | 1.10–1.20 ms | 1.30–1.93 ms |

The reopened case includes reading and decoding candidate pages. Windows could still cache the underlying file. Very short queries, longer messages and many small chats may have different costs.

Reproduce the request capture and search measurement from the repository root.

```powershell
cargo test --release --locked --bin spindle repeated_outputs_are_shortened -- --nocapture
cargo test --release --locked --bin spindle search_hundred_thousand -- --ignored --nocapture --test-threads=1
```

### Verification for priorities 6–8

The routing tests use temporary workspaces and an in-memory sync transport. They exercise stale devices, changed connections, approval, replay protection and interrupted jobs. Recovery tests create disposable project files and verify cancellation, external edits, missing checkpoints, branch changes and multiple edits to the same file. The checklist tests cover both project and Bobbin transfer and rejection of arbitrary tool identifiers.

The end-to-end image test needs a loopback socket. It starts a temporary image server on 127.0.0.1, skips an unavailable primary device and routes a Bobbin's request to a paired test workspace. The server returns a small synthetic PNG. The test checks for one image request and one continuation in the home chat even when delivery runs twice. It requires no model, real account or GPU.

```powershell
cargo test --release --locked --bin spindle -- delegated_image sync::remote::delegation:: recovery::tests:: recovery_opens_at requirements::tests:: project_bundle:: bobbins::pack:: bobbin_checklists_sync a_project_from_another_device
```

## What each harness does particularly well

| Harness and primary source | Useful behavior | How it fits Spindle |
| --- | --- | --- |
| [OpenClaw session pruning](https://docs.openclaw.ai/concepts/session-pruning) and [prompt caching](https://docs.openclaw.ai/reference/prompt-caching) | Old tool results can shrink in the request while the transcript survives. Stable projections help preserve a reusable prompt prefix. | Extend [compaction](../src/compaction.rs) and its duplicate file references to command, search and browser output. Show exactly which results were abbreviated and make each retrievable. |
| [Hermes Agent sessions](https://hermesagent.com/docs/user-guide/sessions) | SQLite stores session metadata and messages with FTS5 full-text search. | Index approved imports alongside native chats. Search inside a project with source, device and date filters and jump directly to the match. Treat imported instructions as quoted content. |
| [Codex App Server](https://developers.openai.com/codex/app-server/) and [worktrees](https://developers.openai.com/codex/app/worktrees) | Thread metadata, paged turns and detailed items can be read separately. Worktree handoff moves an active chat between isolated and local development. | Open the newest page plus a prompt index. Give parallel programming Bobbins separate working directories and let a human review the diff before handoff. |
| [Claude Code checkpoints](https://code.claude.com/docs/en/checkpointing) and [subagents](https://code.claude.com/docs/en/sub-agents) | Conversation and file restoration have separate choices. A helper can have its own prompt, context and allowed tools. Helper requests still consume usage. | Tie each prompt version to the files Spindle actually recorded. Give each Bobbin explicit tools, routing and a budget charged to the parent task. |
| [OpenCode snapshots](https://opencode.ai/docs/snapshots) | Undo stages a rollback and restores the prompt for editing. Redo cancels the staged change until the replacement is submitted. | Give prompt revisions a preview with a cancel action, preserve the source branch, and warn when files have changed outside Spindle. |
| [T3 Code](https://github.com/pingdotgg/t3code) and its [ACP provider guide](https://github.com/pingdotgg/t3code/blob/main/docs/user/providers-acp.md) | A phone can approve work running on another computer. The Agent Client Protocol (ACP) supports multiple coding agents through a common interface. | Keep the Bobbin’s home device visible on every approval. Add a provider adapter for approved local agents with explicit installation, sign-in and capability checks. See the [conversation sync, Codex and Claude review](t3-code-review.md). |
| [Aider repository map](https://aider.chat/docs/repomap.html) | The repository map uses a dependency graph to select relevant symbols within a token budget. | Start a programming thread with a compact list of likely files and symbols. Keep exact source reads on demand. |
| [Pi branch summarization](https://github.com/earendil-works/pi/blob/main/packages/coding-agent/docs/compaction.md) | On a branch switch the user can carry a summary of the abandoned work into the destination. | Offer a reviewable handoff of findings, tests and unresolved questions between Spindle prompt versions and devices. |
| [Cline auto-approval](https://docs.cline.bot/features/auto-approve) and [checkpoints](https://docs.cline.bot/core-workflows/checkpoints) | Approval categories distinguish project access from broader access. Frequent checkpoints can become expensive on large repositories. | Make the exact project, tool, device, action and expiry visible. Limit undo storage to affected files and show its size. |
| [Gemini CLI statistics](https://geminicli.com/docs/reference/commands/#stats) | Session, model and tool views separate time, calls and quota information. | Extend [project totals](../src/project_usage.rs) with retry time, cache reads, helper usage and the account paying for each run. Preserve missing values as unknown. |

## Recommended order

Effort is relative to Spindle’s current code. Small work stays inside one surface, medium work crosses components, and large work changes persistence, execution or sync. Targets below are acceptance criteria for future work.

| Order | Improvement | Effort | How to tell it works |
| --- | --- | --- | --- |
| 1 | **Page history on disk.** Keep a thread manifest, stable turn IDs and a prompt index. Load the newest 64 rows and fetch older pages around a jump. Store large tool bodies and images by reference. | Large | With 100,000 rows, opening the conversation decodes at most two pages of bodies. Jump, copy, export, branch and search still reach the first turn. A legacy session can reopen after an interrupted upgrade. |
| 2 | **Save changed records.** Append new events to a recoverable journal and fold them into a checkpoint in the background. Preserve durable writes before tool execution and on shutdown. | Large | The bytes written for one ordinary reply stay within 2× from 1,000 to 100,000 existing rows, excluding scheduled checkpoints. Crash tests preserve the last acknowledged turn without repeating a side effect. |
| 3 | **Protect the household allowance.** Show the actual account and billing route on every run. Add a configurable reserve, for example 20%, to the existing development guard. Count helpers, retries and fallbacks. | Medium | An unmetered or stale household route cannot bypass the guard. A blocked request offers a separately billed or local route. Never infer account quota from a local token estimate. |
| 4 | **Show the cost of context.** Keep a stable prefix, trim stale tool output before summarizing user text, and display provider-reported cached tokens separately from estimated savings. | Medium | On a recorded noisy thread, halve repeated tool text while preserving the current goal, pinned evidence, active tool pairs and access to original output. Verify with a request capture. |
| 5 | **Index imported and native projects.** Build a local search index that can be discarded and rebuilt. Preserve source, original conversation ID, timestamp and branch ancestry. | Medium | A 100,000-turn test returns the first page of matches within 100 ms warm. Deleting or locking a workspace removes access to matches. Duplicate imports do not multiply hits. |
| 6 | **Route individual capabilities.** Show home, executor, account, health and queue state. A desktop Bobbin can ask an authorized laptop for email or image generation. Keep credentials on the executor. | Large | With both devices offline, show waiting or an explicit failure. After an uncertain send, reconcile the original operation before any retry. A stale approval cannot authorize a different device or account. |
| 7 | **Add a portable setup checklist.** Sync requirements with each project and Bobbin. Resolve them locally against the [optional tools catalog](../src/desktop/optional_tools.rs). | Medium | On a second PC each dependency has a working install or setup path. No keys, absolute vault paths, approval grants or executable commands are inherited from an import. |
| 8 | **Unify recovery.** Offer conversation only, tracked files only, or both. Preview the diff, support cancel, and offer a branch summary. | Medium | Tests cover an external edit, a missing snapshot and a branch switch. Untracked shell changes and external actions such as sent email are clearly excluded. |
| 9 | **Isolate parallel coding work.** Offer one Git worktree per task with a review and handoff screen. Add a token-limited repository map for large projects. | Large | Two Bobbins can edit the same file independently. The user sees conflicts before applying either change. Ignore generated directories and enforce repository access restrictions. |
| 10 | **Add an ACP adapter.** Keep the existing CLI helpers, negotiate supported operations and route approvals through Spindle. | Large | Two different agents share one task and event format. Unsupported features are disabled with a reason. Installation, sign-in and usage ownership are visible before enabling a provider. |
| 11 | **Reduce repeated approval prompts.** Offer [session and conversation approvals](#session-and-conversation-approvals) and show what each grant covers, where it applies and when it expires. | Medium | A read grant for one project never extends to another path, a write, or a remote device. Revocation is visible in the next request. |
| 12 | **Explain project time.** Split active, waiting, model and tool time. Show overlaps, retries, source coverage and per-thread totals. | Medium | Concurrent helpers do not double-count elapsed time. Imported sessions with missing timestamps or usage are labeled partial. Totals reconcile with individual runs. |

### Session and conversation approvals

The [beta.153 approval proposal](approval-proposal.md) compares the historical log below with the current implementation and outlines how to reduce interruptions while keeping sensitive actions explicit.

**Interruption log · a few minutes of one Godot task**

| What appeared | Count | Examples |
| --- | ---: | --- |
| PowerShell approval | 2 | Project file search, then a command listing additional folders |
| Sandbox review notice | 2 | Eight pending changes, then five |
| Apply-to-project approval | 2 | Batches showing `export_presets.cfg` and `debug_topology.py` |
| Resume unfinished checks | 1 | Tool step limit during validation |

Four approval prompts, two review notices and one resume button appeared during the same task. The first activity summary also showed six permissions already allowed. Those are excluded from the count because the screenshots may overlap. Count each distinct prompt once, even when shown in multiple screenshots.

**Beta.152** adds session and conversation choices for eligible local shell requests. Exact grants match the reviewed command, executable, working folder, model and trust. They cannot authorize a modified command or a remote job. Session grants are omitted from the saved permission list. Use the project's Permissions section or `/permissions` and `/revoke ID`. The preview flags common external paths and variables. It cannot resolve every expression in a script. A grant never treats a shell prefix as folder access.

The following acceptance criteria preserve the original problem and longer-term requests. Individual folder selection for arbitrary PowerShell expressions remains open. Use structured file tools for folder-scoped reads.

- Keep **Allow once** and **Deny**. Add **Allow for this session** and **Allow for this conversation** for eligible actions. Show the operation, folder, device and duration before approval.
- Let users inspect and revoke grants. Session grants expire when Spindle exits. Conversation grants stay with that chat across restarts and never carry into a different conversation.
- Verify that repeating an approved file search skips the prompt. A write, a different project or device, or an unrelated PowerShell command must still pass its own permission check.

#### Repeated PowerShell prompts for folders outside the project

The same Godot project showed another **Allow once** or **Deny** prompt under Full control. The visible command lists Downloads, Desktop, LocalAppData and Temp as possible search roots. The screenshot cuts off the rest of the command.

- Show the complete command and identify which folders fall outside the current grant. Explain why another approval is needed.
- For a verified read-only search, offer session or conversation access to selected folders. Test that repeating the search within those folders skips the prompt, while adding a new folder or switching to a write requires a fresh permission check. Never infer access to arbitrary PowerShell commands from a shared command prefix.

#### Sandbox review during multi-step work

The Godot prototype run showed 31 steps, six failed steps and six allowed permissions. The assistant said it was applying fixes while the chat offered **Review and apply** for eight sandbox changes. Check whether work was still running, waiting on a decision or already finished.

- While work continues, show a compact pending-change count with optional review. Batch the final changes into one review when approval is needed. Explain what is blocking automatic application.
- Keep **Allow once**, **Allow for this conversation**, **Allow for this project** and **Deny** on the final apply screen. Add **Allow for this session** for eligible edits. Reuse the existing automatic apply and Undo path. Keep shell approval separate from permission to write project files.
- Check the two-stage review seen when adding `export_presets.cfg` to the Godot project. **Review and apply** runs `/apply`. As of beta.153, `offer_sandbox_apply` checks existing grants for non-destructive edits. Keep the diff available for inspection and verify that an eligible grant avoids another prompt. When approval is required, present the diff and scope choices together.
- Test two successive batches with the same model and project under each grant. Verify that the second batch respects the first choice and that the UI explains any new approval request.
- Test with automatic apply on and off. Verify that subsequent eligible edits within scope need no further approval, deletions still get reviewed, and conflicting changes never overwrite newer work.

#### Tool step limit during sandbox validation

**Beta.152** continues a distinct pending tool step after a successful step in an ordinary chat. It preserves the run ID, accounting, approval checks and limits on model calls and elapsed time. A repeat among the last eight steps, failure or hard stop prevents renewal. Scheduled work, helpers and Bobbins keep their own limits. A paused run names the next tool. Applying a batch does not resume the run.

- Show which check is pending and whether work can continue in the sandbox. Keep the change count visible without suggesting that applying edits will resume the checks.
- Offer automatic continuation for unfinished checks that are making progress and already have permission. Keep explicit hard limits, budget checks and repeated-failure safeguards. Ask once if the next step needs a new permission.
- Test reaching the step limit with five pending edits. Resume from the unexecuted step without repeating completed actions, applying files prematurely or treating permission to validate as permission to launch an executable.
- The next screen requested permission to apply a batch containing a new `debug_topology.py` file. Reproduce the sequence with the earlier `export_presets.cfg` batch and each approval scope. Check whether validation can run entirely in the sandbox and leave temporary diagnostics there. If the script belongs in the project, honor a matching write grant or explain why another decision is needed.

### Remote threads, projects and selective sync

**Beta.152** adds [remote project defaults and one-item invitations](projects-and-sync.md#run-on-and-item-invitations). Invites share text through a shared folder or hosted store. Remote execution and permissions stay with paired devices.

- Default **Run on** to the device that last ran work for that conversation. For a new thread or one with no execution history, use the project's last working device. Opening or reading a thread elsewhere should leave this choice unchanged. Keep the manual device picker available.
- Show a small device icon beside remote threads in the sidebar, with a separate activity indicator while work runs remotely. Show the host name on hover or tap. Extend both indicators to project rows.
- Let a project live on a remote device. Keep its files there and run tools, edits and builds on that host without requiring a local project copy.
- Share a single thread or project with selected devices or participants. Sync only that item across the selected endpoints. Sharing one thread leaves sibling chats and the rest of the project private.
- Add [direct invitations for a conversation or project](t3-code-review.md#how-ad-hoc-sync-should-work). Devices should exchange changes whenever they meet, including through another authorized participant at different times. A hosted intermediary is optional. Pairing and direct sync must work with no server configured and during a hosting outage.

### Turn recurring failures across the fleet into regression tests

**Beta.152** adds a read-only review of conversations already available here, anonymized JSON examples and an [offline case runner](failure-review.md). No remote computer is contacted for a review. Full model and tool reproduction requires a curated fixture when historical evidence is incomplete.

- Review available conversation and tool history across authorized devices. Group recurring failures by cause and frequency, and link representative examples to their original runs.
- Turn each example into an editable, isolated test case. Capture the relevant conversation, model settings, system prompt, project and agent instructions, skills, tools, permissions and workspace state. Remove secrets and simulate external side effects.
- Define the expected result and the specific failure observed. Replay the original setup first and confirm it fails in the same way. Flag cases that cannot be reproduced separately.
- Use the baseline to improve prompts, skills and tools. Rerun the same cases after each change, compare scores and retain the cases to catch regressions.

### Investigate Cua for computer use improvements

**Reviewed in beta.152.** See [prioritized computer use recommendations](computer-use-and-sync-review.md#computer-use). Click and typing receipts now tell the model to verify their effects before repeating the action or claiming success.

### Review data transfer and sync efficiency

**Reviewed in beta.152.** See [protocol decisions and local benchmarks](computer-use-and-sync-review.md#sync-decisions). Physical network and battery measurements remain follow-ups.

- Measure time to reflect a change, bytes transferred, round trips, idle traffic, CPU and battery use on a LAN, over the internet and on unreliable mobile connections.
- Test whether improvements such as sending only changes, batching, compression or resumable transfers solve each bottleneck before proposing a protocol change.
- Recommend what to keep or change for each operation. Include measured gains, migration cost, compatibility with older devices, privacy and recovery after conflicting edits or interrupted transfers.

## Setup rule for new features

Ship each external dependency with an in-app install action or an official setup link, a reason it is needed, supported platforms, a way to recheck and a fallback when absent. Keep setup information in application code. An imported recipe may name a supported capability, but cannot supply an installer. Show remote service configuration separately from local executable detection. For bundled downloads, state the source, verify the pinned digest and start only after a deliberate click.

The desktop includes optional setup guidance, direct Python setup for missing import support on supported computers, and a KeePassXC link during provider setup and unlock. The [user guide](user-guide.md#optional-tools-and-downloads) gives the exact paths.
