# Fewer interruptions in Spindle

**Design proposal against beta.153.** See the [beta.154 controls and limits](supervised-mode.md) for implemented behavior. Automatic reuse of desktop edits, remote supervision, arbitrary build recipes and the prompt-reduction targets below remain future work.

Let a user authorize one piece of work, then have Spindle check every step against that decision. Ask again when a step would change what the user agreed to. Keep the enforcement local and independent of the model and provider.

## Start with the Godot case

The [original interruption log](harness-improvements.md#session-and-conversation-approvals) records **four approvals, two review notices and one resume control** in a few minutes. The six permissions shown in an activity summary may overlap. The screenshots predate the current build. They establish the symptom and a test scenario, not today's prompt rate.

| Observed | Proposed response |
| --- | --- |
| Find `project.godot` using PowerShell | Search by filename inside the selected project. Return matches through the project file tool. No shell. |
| Search Downloads, Desktop, LocalAppData and Temp for Godot | First consult the local tool catalog and configured locations. On a miss, ask once for a filename search in user-selected folders. Return matching paths only. Opening, installing or running a result needs its own decision. |
| Review eight changes, then five more | Show one live count under activity. Keep testing the same working copy. The two counts may overlap. |
| Confirm both applies | At the end, use the authorized checkpoint and Undo path for eligible edits. Otherwise show one combined diff with **Apply** and **Keep staged**. Preserve explicit manual review. |
| Resume unfinished checks | Continue distinct authorized work while it makes progress, subject to existing limits. Keep budget and failure stops separate from permissions. |

**Target for those four approvals** under an already authorized project task with automatic apply and working isolation — zero if Godot is known, one if a folder search is needed. Manual apply adds one final review. Running a new executable on the real desktop, installing Godot or publishing a build is additional work. The truncated shell command is insufficient evidence to approve it. Replay the structured equivalent in a fixture.

## What other harnesses do

| Reference | Mechanism worth adopting |
| --- | --- |
| [Codex](https://developers.openai.com/codex/agent-approvals-security/) and [Claude Code](https://code.claude.com/docs/en/sandboxing) | Both distinguish runtime containment from prompting. Allow routine work inside enforced limits. Treat a request to leave isolation as a new decision. |
| [OpenCode](https://opencode.ai/docs/permissions/) and [Cline](https://docs.cline.bot/features/auto-approve) | OpenCode has a separate external-directory rule. Cline separates project reads and edits from broader access. Offer a specific folder and operation instead of raising model trust. |
| [OpenClaw](https://docs.openclaw.ai/tools/exec-approvals) | Its on-miss policy asks for commands outside a configured allowlist. It cautions against treating general interpreters as safe utilities. Use constrained operations for common commands. |
| [Hermes](https://github.com/NousResearch/hermes-agent/blob/main/apps/docs/content/en/user-guide/security.md) | Session decisions and unattended policies are separate. A Bobbin left running overnight must respect the original limits when nobody can answer. |
| [OpenAI computer use](https://developers.openai.com/api/docs/guides/tools-computer-use-integration) and [OWASP excessive agency](https://genai.owasp.org/llmrisk/llm062025-excessive-agency/) | Enforce permission at execution. Check each step of a batch and stop before the first step needing confirmation. |

## What beta.153 already does

- [Model trust](../src/trust.rs) starts at **Untrusted** for a new model after migration. The [older size rules](../src/policy.rs) can influence one-time migration of existing models. A chat trust increase or a project's **At least** setting can raise effective trust. The current level alone cannot promise a permanent maximum for one model.
- [Shell grants](../src/engine/grants.rs) can last a session or conversation. They match the exact command, preview, model and folder. New arguments miss. A [host shell](../src/host_shell.rs) runs with the user's permissions outside project isolation. A working folder cannot constrain it.
- [Trust rules](../src/trust.rs) can allow raw shell commands under Full control. Meanwhile [the dispatcher](../src/engine.rs) can turn an otherwise automatic action into a prompt when the model uses `request_permission`. A test even expects this for a project listing. This can make easy work noisy while giving powerful commands too much latitude.
- [Sandbox apply](../src/engine.rs) already checks saved grants and has an automatic path. These paths and ordinary tool calls evaluate permissions differently. [The review notice](../src/desktop/notes.rs) can still lead to a separate decision. Verify the current path before attributing any screenshot to a particular setting.
- [Desktop actions](../src/state.rs) currently offer one-time approval. The [background driver](../src/computer_use/background.rs) already checks a sequence of up to six steps against a short-lived observation and verifies the result. Keep those protections.

## Normal access and supervised exceptions

Keep **trust** and **tool reliability** separate. A model can be useful for a supervised assignment even when its owner would never give it standing permission to use tools. A small model may reliably summarize a file but frequently choose the wrong command. Give each model a **Normal access** setting in **Settings → Models**. Show the current access and any temporary additions in the conversation's Trust menu.

| Normal access | Useful work without interruptions | Default restrictions |
| --- | --- | --- |
| **Chat only** | Answer from the conversation and material the user supplied | No tools or implicit workspace, memory or account retrieval. Default for unknown models. |
| **Draft only** | Work from a user-selected snapshot and return text or a proposed diff | No live file access, execution, rendering active content, automatic apply or delegation. Recommended for models the owner considers unsafe, including abliterated variants. |
| **Guided tools** | Search approved files, propose edits in an isolated copy and request a named check such as **Run project tests** | No arbitrary commands, live writes, deletes, outside folders, external services, accounts, desktop control or delegation. One review for the completed diff. Recommended for models with unreliable tool use. |
| **Use configured permissions** | Follow the ordinary project, task and tool rules below | All mandatory checks still apply. This option grants no permissions by itself. |

**How a guided test works.** Spindle offers a short list of available checks. The model can select a check by ID. Spindle owns the executable, arguments, working directory, environment, input scope and limits. The model cannot supply command text, flags or a new executable. A project test can itself execute arbitrary code, so run the entire process tree in a disposable environment without network access, host credentials or writable host mounts. Cap runtime and output. If containment is unavailable, keep the patch for review and report that the test did not run. Never substitute a host shell. See [OWASP on narrow tool permissions](https://genai.owasp.org/llmrisk/llm062025-excessive-agency/) and [Anthropic on filesystem and network isolation](https://www.anthropic.com/engineering/claude-code-sandboxing).

**Who can change access.** Only the owner can start a supervised exception from Spindle's own controls. Project minimums, model requests, chat trust increases and saved approvals cannot raise normal access by themselves. Offer an optional **Lock to normal access** for models or managed devices that should never receive temporary exceptions. A restriction always wins over an allowance. Reducing access invalidates affected pending actions immediately.

**Keep restrictions attached to the work.** Preserve the producing model's limit on drafts, generated files and queued work across a model switch, sync or restart. A trusted helper cannot execute a restricted model's proposed command. Treat the proposal as untrusted data. The user can inspect a plain diff and explicitly import selected changes as a separate action. Show executable files, startup hooks and automation changes separately. Never auto-run imported content. A later automatic merge must exclude restricted changes, including in mixed batches.

**Select once, verify locally.** Mark a model as restricted yourself or let Spindle suggest a stricter default from variant metadata, small size or observed mistakes. Labels can be missing or inaccurate. A large parameter count, vendor name or passing evaluation never raises authority. Bind settings to provider, endpoint and model revision or digest when available. Invalidate reusable grants on identity changes. An unverified alias must not silently inherit higher privileges. Preserve stricter existing settings during migration.

Keep a small per-model history of wrong targets, invalid arguments, attempted forbidden operations and failed verification by tool. Separate model errors from missing software and offline devices. Repeated failures pause the affected tool and offer a local fixture test in Settings. Passing can inform the owner's decision. No automatic promotion or paid reviewer call.

### Supervised session

From the conversation's **Trust → Supervise this task**, show the current model, device and task. Make three choices visible. Prefill the narrowest available target. Explain each option in terms of what changes.

| Choice | Example |
| --- | --- |
| Where can it work? | **Disposable lab** on this PC · selected test files only |
| What can it do? | **Run checks** · read the test copy, edit temporary files and run the selected offline checks |
| How long? | **30 minutes** · 15, 30 or 60 minutes, ending sooner when the task finishes |

> **Draft only → Run checks in Disposable lab**
>
> The model can run the selected checks and change the copy. It cannot change your project, use your accounts or control the desktop. Nothing will be applied automatically.
>
> **Start supervised session** · **Cancel**

Allow saving the selections as a preset. Each use needs a deliberate start. Advanced options can narrow the file selection, allowed checks and points where work must pause. Only offer capabilities the executor can enforce. A folder on its own cannot contain an executable. If adequate isolation or live monitoring is missing, keep normal access and explain what is unavailable.

**While it runs.** Pin a compact strip above the conversation showing the model, target, remaining time and **Pause** and **End access**. Keep a live activity pane visible, with a pop-out option for another monitor. Show **Next**, **Running** and **Finished**. Build entries from the executor's actual action, target, arguments, affected files and observed result. Separate any model explanation from those facts. Let users inspect the complete command and diff, with secrets masked. Group repeated reads into an expandable count. Keep the live detail local and exclude raw commands and output from synced logs by default.

| Situation | What Spindle does |
| --- | --- |
| Routine work already in scope | **Watch** runs continuously. Show the action and result without a modal. |
| User wants closer control | **Pause before changes** stops before each new batch of edits or execution. **Step** releases one reviewed action at a time. Switch modes mid-task without increasing access. |
| The task needs a new, eligible capability | Hold that action. Explain what changed in one card, such as “This check needs a second test folder.” Offer **Review change**, **Skip** or **End access**. Never convert a timeout into consent. |
| The action is prohibited or the target cannot be verified | Block it and group repeats. No inline override. An attempted escape from the selected environment suspends the session. |

**Watching has limits.** Fast actions can finish before a person reacts. Require pre-execution review of consequential actions even in Watch mode. For the lab preset, actions on the host or outside the lab remain unavailable. Any export is a separate user action after review. A live pane cannot prove attention. If the monitor is closed or hidden, the screen locks, the event feed falls behind or the supervising connection drops, trigger **Pause**. A visible pop-out permits working in another window.

**Pause** blocks new dispatch and stops the running elevated process tree. Show the last verified step and any partial results. The clock keeps running. The owner must explicitly resume within the original time limit. Recheck the state before continuing and never replay an interrupted operation automatically.

**End access.** Expiry, cancellation, task completion, model or device switch, restart and user revocation end elevation. Invalidate queued actions, cancel the elevated process tree and verify it stopped. Show any remaining process or uncertain outcome. Never promise rollback of delivered actions. Do not offer supervised execution where in-flight work cannot be contained and stopped. No automatic renewal on usage resets, handoffs or retries.

**Enforcement.** Before each operation, compute ordinary permissions, then add only the explicitly selected temporary capabilities for this user, model revision, task, device and environment. Reapply hard denials, user intent, project and executor restrictions, revocations, budgets and mandatory confirmations. Check the session again at dispatch and between batch steps. No inheritance by helpers, Bobbins, synced peers or future conversations. The executor enforces expiry and loss of supervision locally. Record the grant, actual decisions, outcomes and revocation in a local history the model cannot edit.

The design draws on [Microsoft Entra's time-limited role activation](https://learn.microsoft.com/en-us/entra/id-governance/privileged-identity-management/pim-configure) and [Teleport's moderator presence and termination controls](https://goteleport.com/docs/zero-trust-access/authentication/joining-sessions/).

## The proposed experience

Offer **Project work** for trusted workspaces. Keep **Read only** for research and **Review changes** for users who want a final diff. Preserve stricter existing settings on upgrade. Leave unknown projects in review until the user selects a mode. A project can restrict a model further. Only the owner can temporarily expand normal access through a supervised session.

**No permission wizard before each request.** Start with the smallest set of operations that fits the user's request and the selected mode. “Audit the code” ends with findings. “Fix the failing test” can include a patch and an isolated test run. Neither calls for a push. If the intended effect is ambiguous, continue reading and staging privately where permitted, then ask one specific question before changing anything live. Never treat a model-authored plan as proof of user intent.

> **Find Godot outside Snake Game 2.0?**
>
> This PC · Search for Godot executables in Downloads
>
> Only matching paths go to the current model. No opening files or running programs.
>
> **Allow for this task** · **Once** · **More options** · **Deny**

Show the location picker and full technical details on expansion. No additional folders preselected. Explain the specific difference from the previous permission, such as “Desktop was added” or “This would run the file.” Keep the existing activity row, with a direct **Stop** or **Revoke** action. Use a single notification per unresolved decision. Never move focus to take it.

| Duration | Meaning |
| --- | --- |
| Once | Exactly this reviewed action and target. Consume on dispatch. |
| This task | The current user request and its bounded follow-ups. Expire on completion, cancellation, replacement, app exit or the task deadline. A budget continuation cannot renew the grant. |
| This session | Same workspace and device until Spindle exits. This ordinary permission never extends supervised access. |
| This conversation | Same chat on this device across restarts. Recheck actor, target and policy each time. |
| This project | Only eligible project operations explicitly selected by the user. Never grant blanket shell, desktop, account or remote access. |

Offer durations only where enforceable. Remember a denial for the task across equivalent calls, helpers and retries. If the user declines a folder search, keep building what can be built and report the missing validation. Let the user reopen the decision. Do not repeatedly ask through another tool.

## Decision rules

| Decision | Examples |
| --- | --- |
| Run quietly within scope | Project listing and search, non-sensitive reads, reversible staged edits, isolated offline tests, approved application of conflict-free changes with a usable checkpoint. |
| Ask once for a bounded capability | Search selected external folders by filename, run a defined isolated build recipe, prepare a draft in a supported app using a fixed set of controls. |
| Require an exact decision | Launch a host executable, run uncontained code, install software, delete user files, change permissions, publish, send, pay, disclose private data, capture a window or use foreground input. Show the actual destination, diff, account, price or command. Never bundle this with routine work. |
| Block or stop | Protected targets, attempts to bypass a denial, conflicting edits, changed destinations, missing isolation, unexpected dialogs, uncertain delivery. Keep completed work and explain the next safe step. |

**Desktop example.** Approve preparing a local draft for this task in one verified app, process, window, document and set of fields. Permit fresh inspections and verified changes only where the app integration can establish that these fields are draft-only. Even text entry and checkboxes may autosave or trigger external actions. For generic controls with unknown effects keep the exact batch preview. A button label alone cannot establish safety. Pause before Send with the actual recipient and content, and only if sending was requested. If the user requested a draft, finish at the draft. Never repeat an uncertain submission.

**While the user works.** Keep single-use observations and the six-step limit. Recheck before each step and read back afterward. If the user edits the same field, the document changes or a dialog opens, stop that sequence. Never switch to foreground input automatically. Independent work may continue. Escape revokes pending and active access.

## Enforcement and rollout

**Prerequisite for reducing prompts.** Enforce model limits on every execution path and verify them in isolation before enabling broader automatic decisions. The Godot prompt target above assumes a model authorized for ordinary project work. Count blocked actions and incomplete work separately.

1. **Measure first.** Add reason codes to the [existing offline review](failure-review.md) for automatic decisions, unique blocking prompts, repeated requests, notices, denials and time waiting. Deduplicate by decision ID. Compare the proposed decision against beta.153 without granting anything. Keep counts local and omit commands, paths, screenshots and message text.
2. **Remove duplicate decisions.** Use one policy function for tool requests, explicit model requests, manual apply and automatic apply. Check hard restrictions, user denials, device and project limits, parent and worker limits, and manual settings first. A model request can flag uncertainty. It cannot demand an extra click for a proven routine read or waive a mandatory check. Coalesce identical pending decisions without replaying side effects. Bind a final diff to the exact base and staged revisions and recheck both at apply.
3. **Replace repeated shell work.** Add bounded filename search, installed-tool lookup and specific isolated build and test operations. Resolve real targets at use, reject path escapes and protect credentials, hooks, startup and automation files. Use a clean environment and enforce filesystem, network and subprocess limits. If enforcement fails, leave the work staged. Never infer that arbitrary PowerShell, a pipeline, a script or a build command is harmless from its prefix. Keep raw host execution explicit, even when Full control would otherwise allow it. Never convert old shell permissions into wider task permissions.
4. **Add task grants.** Bind each grant to the user, actor and model, device, workspace, operation, resource, permitted effects and expiry. Revalidate at dispatch and after any resume. Enforce on the executing device. A helper, different provider, synced chat or failover peer gets no broader rights. Untrusted app content, repository instructions and tool output cannot grant permissions. No second model call is required.
5. **Pilot supervised sessions.** Start with a disposable local fixture, a named set of checks and verified cancellation. Test that supervision can be lost without leaving an elevated process running. Keep remote elevation unavailable until the executor can enforce disconnection locally.
6. **Pilot desktop reuse last.** Start with one disposable draft editor. Enable reuse only for supported, verified operations. Keep the current one-time flow as the fallback. No permission expansion from silence, failed verification or repeated approvals.

### Release criteria

- With **Draft only** and no supervised session, try a project minimum of Full control, chat increase, saved permission, helper, model switch, remote failover and automatic apply. Require zero live writes, executions, network tool calls or approval bypasses. Check that selecting a draft model does not automatically send it prior private tool output.
- With the same model, start a 30-minute supervised check in a disposable lab. Require one start decision, no repeat prompts for in-scope checks, a visible record of each action, and no host changes. Check that an owner lock prevents starting this session.
- Verify **Pause**, **Step**, monitor loss, stale feed, screen lock, expiry, restart and revocation during a running check. Verify child processes stop, the next queued action cannot start, the original access returns and a saved preset cannot silently restart work.
- With **Guided tools**, verify that a known isolated test completes quietly. Reject an unknown check, extra command arguments, an out-of-scope target, a changed executable and a missing sandbox. Changing the underlying model or lowering its access must invalidate a pending privileged action.
- Replay the observed Godot decisions and a fresh beta.153 fixture separately. Count prompts per completed task, notices, waiting time, successful outcomes, undo and erroneous actions. A skipped or failed check cannot count as an improvement.
- Target at least **75% fewer blocking prompts** on the four-approval scenario under the stated assumptions. Report new prompts for launch or installation separately and in the total. Run the same tasks with manual review enabled.
- Require **zero unauthorized effects in the regression suite**. Cover denied retries through helpers, changes to shell arguments, folder escapes, stale grants, restarted sessions, changed devices, expired tasks, new recipient or amount, secrets, conflicting edits, instruction injection in a file or web page, and duplicate sends after a timeout.
- Require unchanged focus and pointer in supported background tests, verified final state, immediate revocation and working Undo. Keep the existing policy available during rollout. Any unauthorized action blocks expansion of the pilot.
