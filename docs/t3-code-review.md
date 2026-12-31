# What Spindle can learn from T3 Code

**Design requirement — conversation sync must work without hosting.** Two authorized devices should be able to pair, share and catch up directly. No hosted account, central endpoint, shared folder, designated primary computer or always-on device is required. This applies to the full device pool, individual conversations and project chats.

This design review compares Spindle’s starting point at `4963e00` with [T3 Code at 333a8db2](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/01_architecture.md). The table describes the original comparison. See [implementation and traffic measurements](conversation-sync-verification.md) for the eight conversation changes and their limits. Direct single-item invitations and native CLI session continuation remain separate proposals.

## Eight proposals compared with current Spindle

T3 operates against an environment server. The last column describes adaptations for independent peers. No T3 service is needed.

| Proposal | What Spindle already does | What would change |
| --- | --- | --- |
| 1. Incremental updates | [Publishes only changed turns](../src/sync/adapter.rs#L1218-L1257). A clean append can still [replace the whole local message list](../src/sync/adapter.rs#L1956-L1980). | Borrow [bounded updates](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L40-L53). Append verified new turns to existing segments. Reconcile edits and forks separately. |
| 2. Active conversation priority | [Opening or sending triggers a sync](../src/sync/live.rs#L258-L269). The [transfer](../src/sync/transport.rs#L260-L343) still operates across the space and orders outgoing records by clock. | Borrow [separate thread loading](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/09_connection-runtime.md#L58-L73). Request the selected thread and missing dependencies first. Reserve bandwidth for other chats. |
| 3. Partial history | [Repairs missing parents](../src/sync/transport.rs#L269-L282). One missing parent anywhere can postpone applying other changes to that chat. | Adapt [visible history gaps](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L45-L53) to branches. Show a complete main branch while an alternative catches up. Preserve the last verified context when ancestry is uncertain. |
| 4. Per-conversation status | [Send already distinguishes gaps, separate replies and conflicts](../src/desktop/shared_history.rs#L39-L85). Pool health also affects its state. | Borrow [separate connection and history status](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/09_connection-runtime.md#L58-L84). Report which peer confirmed the selected thread and when. Keep other devices’ availability in the details. |
| 5. Reconnection | [Prefers the last verified address and tries alternate routes 100 ms apart](../src/sync/peer.rs#L434-L464). | Keep routing. Test [wake and network change recovery](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/09_connection-runtime.md#L7-L23) for live work. Probe the existing connection and resume watching if needed. Ordinary sync rounds do not require a permanent socket. |
| 6. Delivery receipts | [Remote starts have persisted IDs](../src/engine/remote_thread.rs#L269-L304). Other live inputs have [short-lived acknowledgements](../src/sync/thread_live.rs#L418-L479). | Adapt [durable command receipts](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/01_architecture.md#L32-L45). After restart, ask the executing device what it accepted. Expire stale decisions and avoid resubmitting uncertain work. |
| 7. Sidebar summaries | Local history is [paged](../src/state/pages.rs). A new peer still [imports conversation records](../src/sync/adapter.rs#L1853-L1943) to build the chat view. | Borrow [partial sidebar snapshots](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L61-L63). On first sync, show authorized titles and activity before all messages arrive. Continue downloading enabled history for offline reading. |
| 8. Attachment transfers | [Live uploads are chunked and acknowledged](../src/sync/thread_live.rs#L416-L444). A [stored chat turn](../src/sync/adapter.rs#L802-L836) can itself contain image data and text snapshots. | Keep the live transfer. Adapt [mobile queue recovery](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/composer.md#L54-L56) for restarts. Measure heavy chat payloads before considering separate retrieval of large stored attachments. |

### What travels with a file

- **Project folder.** The [original design](../SYNC-DESIGN.md#L86-L99) describes separate file switches. The [current engine](../src/engine.rs#L7824-L7828) and [test](../src/engine.rs#L8052-L8067) reject turning automatic project-file sync on. Project export can transfer a copy. Running a job on the desktop lets it use those files there.
- **Paired history.** A photo attached to a sent message can travel inside the message. [Pasted files and generated text artifacts](../src/state.rs#L1321-L1329) can travel as saved snapshots. The original file on disk remains separate. Changing that file later does not update the old message.
- **Live remote request.** Spindle tracks [96 KiB chunks in memory](../src/sync/thread_live.rs#L71-L115). Unacknowledged transfers can expire after a minute without progress. T3 [uploads separately and waits for completion before sending](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/composer.md#L19-L28). Its mobile queue survives restarts. A prompt that depends on an attachment should wait for that attachment even while unrelated messages keep syncing.
- **Single-item invitation.** [Only eligible message text and titles](../src/sync/item_share.rs#L120-L143) are shared. Attached images and separate file snapshots stay out. Text typed or pasted into the message itself remains visible.

Six additional local tests passed for file policy, scoped shares, preferred routes, route changes and live delivery of a text attachment over a folder transport. They do not establish cross-restart transfer recovery.

## How ad hoc sync should work

Write locally first. When two authorized devices meet on a LAN or reachable VPN, compare the latest records for each shared conversation, exchange missing changes and repair gaps. Keep concurrent edits as branches. Repeat on reconnect, app resume and new activity. A transfer interrupted halfway should resume from what the recipient actually saved.

For example, your phone syncs a conversation to your laptop at breakfast. The phone goes offline. Later the laptop meets the desktop and passes along the conversation. The desktop’s reply can return by the same path or directly to the phone. All three must belong to the same authorized share. None needs to stay online between visits. Until a route exists, changes stay local.

| Scope | Available today | Proposed behavior |
| --- | --- | --- |
| Paired devices | [Direct sync](projects-and-sync.md#sync-across-devices) with LAN discovery and saved addresses. [Peer tests](../src/sync/peer.rs#L947-L984) exercise separate visits and recovery. | Keep direct sync available even when another route fails. Prioritize open conversations. |
| One conversation or project’s chats | [Item invitations](../src/sync/item_share.rs#L285-L300) currently use a folder or hosted store. | Add **Share directly** using an invitation scoped to the selected item. Keep its membership, keys and records separate from the device pool. Never grant execution rights or forward into another share. |
| Optional hosting | An encrypted store or relay can carry records between networks. | Offer it for devices that seldom meet. Direct peers must still work during an outage or after disabling the service. Preserve existing local copies and clearly identify any changes still awaiting delivery. |

**Run on** selects the machine doing a job. Only that machine can confirm the status of its live process. Reading, writing and passing along saved conversation history work independently. Receiving history must never launch a job, replay an approval or change the selected machine.

## Which T3 ideas transfer to direct sync?

Start with the conversation the user is reading. Treat the sidebar, visible messages, model context and live job as separate kinds of information. Each can be ready at a different time.

### 1. Apply only the new part of a conversation

T3 [bounds the amount of history loaded for a view](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L40-L63). Spindle already sends changed turns, but its [receive path](../src/sync/adapter.rs#L1905-L1981) can build a new message list and reconstruct turn metadata for the whole selected branch when one reply arrives. The loopback benchmark below stops short of applying that update to the open chat.

For a verified continuation of the selected branch, retain the existing [history segments](../src/state/segments.rs#L51-L93) and append the new turns. Apply changes to older metadata separately. Preserve local undo information, the draft and the scroll anchor. Fall back to full reconciliation on a fork, deletion, conflicting edit or uncertain ancestry. Avoid rebuilding the full transcript to decide whether this shortcut applies.

### 2. Give the open thread priority on a short connection

T3 [loads a partial sidebar and tracks the open thread separately](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/09_connection-runtime.md#L58-L83). Spindle [shares a time budget across links](../src/sync/adapter.rs#L2363-L2381) and [sends outstanding records in clock order](../src/sync/transport.rs#L314-L340). A brief phone connection may be spent on unrelated older work.

Exchange a compact summary of the open thread’s known branch tips with authorized peers first. Fetch missing prerequisites, then recent changes. Give background transfers a guaranteed share so all enabled conversations remain readable offline. A partial listing cannot authorize deletion. Keep full inventory reconciliation for old peers and recovery. Prioritize within each authorized share without exposing thread titles to other shares.

### 3. Show exactly where history is missing

T3 [represents skipped ranges explicitly](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L45-L53) and limits the shortcut when forks complicate ancestry. Spindle’s [gap check](../src/sync/chat.rs#L199-L205) covers every turn. A missing parent anywhere can [defer the whole conversation update](../src/sync/adapter.rs#L1873-L1887).

For example, the desktop finishes a reply on the main branch while the laptop sends only half of an alternative. If the selected branch and its dependencies are complete, display the desktop reply now. Mark the alternative **Waiting for earlier messages** and request its missing records from any authorized peer. If ancestry is uncertain, retain the last verified view. Distinguish an older page available locally from a record missing on this device. Keep partial previews out of model context, and never silently switch branches.

### Measure what reaches the screen

Borrow T3’s [wire and client regression checks](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/16_performance-regressions.md#L24-L38). Compare 1,000 and 10,000 turns with one new reply, a sleeping peer and a backlog in another project. Record time to visible reply, rows rebuilt, peak memory, total bytes in both directions including inventories, and time until the selected branch is ready for model input. Compare with a full rebuild for identical history, summaries, permissions and local edits. Fail the test if the new reply moves a reader away from an older message.

Nine existing tests passed locally for incremental publication, pre-send reconciliation, partial contact, branch selection, edits, unread state and missing-parent repair. They do not establish performance on physical devices or cover the proposed partial-branch behavior.

## A phone reconnects while the desktop is working

Suppose you send a request from your phone, the desktop accepts it, and Wi-Fi drops before you see the reply. When you reconnect, Spindle should show **Running on Office PC** and catch up on the output. If the desktop cannot confirm what happened, show **Checking last request** and keep the draft. A sleeping laptop should only matter to this conversation if it could have changes or owns the run.

T3 Code’s server serializes commands and saves the resulting state, receipt and pending work together. Its clients can reconnect to that host. Spindle also lets several devices independently write history while offline. Preserve its [paged storage](../src/state/pages.rs), [segmented history](../src/state/segments.rs) and [branch reconciliation](../src/sync/chat.rs). Give the host authority over the individual run. A user can still write locally if the host disappears. See [T3’s transaction model](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/01_architecture.md#L32-L51).

| Priority | Where Spindle can improve | What to change |
| --- | --- | --- |
| 1. Remote actions | [Start receipts](../src/engine/remote_thread.rs#L263-L313) survive restart but are pruned on subsequent acceptance after two minutes. [Other live actions](../src/sync/thread_live.rs#L436-L476) rely on shorter-lived state. | Save an outgoing ID before transmission. Persist the host’s decision with sender, thread, run, action and payload digest before acknowledgement. Query by ID after a disconnect. Keep receipts through the retry window. Distinguish accepted, running, completed, rejected and unknown. |
| 2. Thread status | The [send indicator](../src/desktop/shared_history.rs#L39-L84) combines a real gap with pool-wide uncertainty, queued work and pending questions. | Compare local branches against the latest known records from authorized peers for this thread. Show **Saved here**, **Synced with laptop · 9:42**, **Missing messages** or **Branches differ**. Put other devices’ last contact in the tooltip. Never imply that an offline writer has no edits. |
| 3. Restore and reconnect | [Transport](../src/sync/transport.rs#L260-L320) already repairs missing parents and rechecks full inventories for peers and folders. The [optional hosted service](../src/sync/hosted.rs#L423-L454) returns a numeric position. | Commit progress with validated records per peer and share. For incremental routes, pair the position with a log identity that changes on restore or a digest of the prefix. On mismatch, reconcile IDs and reset delivery assumptions only for that route. Preserve local branches and support older peers. |

The indicator and [send check](../src/engine/preflight.rs#L7-L34) can disagree. One waiting peer can mark the indicator uncertain, while the send check looks for all links waiting. Use the same thread evidence for both. Measure the actual wait separately from the 750 ms ordinary and 3 s confirmation timeouts. Keep explicit conflict review.

For remote answers, approvals, edits and stops, recheck the originating run, still-open request and live device grant. Expire stale actions. When the host cannot establish whether an external action ran, reconcile its outcome before any retry. These are recovery risks identified in code review. The tests below did not demonstrate duplicate execution or data loss.

### 4. Keep the Send badge and change its evidence

Use the [existing shapes](../src/desktop/shared_history.rs#L91-L128), [hover text and accessible label](../src/desktop.rs#L2304-L2333). The badge answers one question about the selected branch. Does this device have the history it expects to send? It cannot certify what disconnected writers may have done. It says nothing about whether another machine received a task.

| Badge | Proposed meaning | Example detail |
| --- | --- | --- |
| Green check | The selected history matched a relevant peer at a recent exchange. No known gaps or unresolved conflicts affect it. | “Matched Office PC at 9:42. Laptop last seen yesterday.” |
| Hollow circle | No recent comparison, or local changes await exchange. | “Saved here. No peer has confirmed this version yet.” |
| Amber exclamation | A known gap, branch mismatch with the chosen execution device or conflict affects the next message. | “Desktop has a different version of this conversation. Review branches.” |

Keep local-only chats unmarked. A queued question, an unrelated sleeping peer or an incomplete alternative branch should not by itself change the badge. Retain any known warning until resolved. Provide the same explanation on long press with release consumed so it cannot send. An ordinary tap keeps its existing action. Preserve the existing confirmation preference and real conflict checks. Derive status from existing exchanges without polling each conversation.

### 5. Recover active work when the phone wakes or changes network

Spindle already [staggers alternate routes](../src/sync/peer.rs#L434-L463) and uses a [20-second lease for remote activity](../src/sync/thread_live.rs#L16-L19). A lease is a freshness threshold. It does not mean every reconnect takes 20 seconds.

On wake, foregrounding or a route change, coalesce duplicate signals and check the active device once if there is ongoing work or a pending delivery. Keep a healthy link. If it fails or stalls, try the existing LAN and VPN alternatives, authenticate the same device, then reconcile the run ID and selected branch. Refresh the latest output, questions and decisions before enabling remote controls. If the run finished, show the result. If the device is unavailable, retain the draft and last preview with its timestamp. Keep **Continue on this device** explicit and explain that the first job may still be running. Preserve paused sync, background settings and normal idle traffic.

### 6. Keep proof of a remote submission

The first version should cover remote starts and queued follow-ups, including those carrying attachments. Use the original request ID to look up a decision. A duplicate ID with different contents must be rejected. Two deliberate sends of identical text have different IDs.

1. The phone saves the pending submission locally before transmitting. It displays **Sending** on the outgoing message.
2. The desktop verifies permissions and the expected conversation. It commits acceptance, the queued job and their association together before replying. **Accepted** means the desktop saved the request. Only a confirmed start means **Running**.
3. If the reply is lost, the phone keeps its pending ID across restarts. It displays **Checking delivery** and includes the lookup in the next authenticated exchange with the original device. No other peer can authorize a second execution.
4. If accepted, rejoin the original job or show its result. If explicitly rejected, restore the draft and explain why. If the host lost its records or the receipt expired, keep the outcome **Unknown**. Never infer from an absent receipt that the task did not run.

Proposed retention is the active job’s lifetime plus seven days after a final decision, with the sender’s automatic recovery window no longer than the recipient's retention. Keep only scoped IDs, a content fingerprint, decision, timestamps and the job reference in the receipt. Keep the original text once in the protected draft or queue. Do not copy grants into the transcript. Piggyback checks on normal exchanges whenever possible.

For steering, approvals, answers and stops, reconcile status only against that original run and request. A queued correction is not proof the model used it. Never apply an old approval to a replacement question or send a stale stop to a new job. A receipt covers Spindle accepting a job. It cannot prove whether an external service completed an operation just before a crash.

**Failure test.** Cut the connection after the desktop queues an image request but before the phone receives the acknowledgement. Restart both apps, reconnect after the old receipt window and check for one queued job and one result. Repeat across an expired grant, a restored desktop and a crash during the external call. Unknown outcomes must stay visible without automatic repetition.

### 7. Preserve the current sidebar

Use summaries only to fill existing rows earlier during catch-up. Keep the same IDs, order rules, groups, pins, nesting, expansion, unread state, selection and scroll position. Arriving history alone must not duplicate, reorder or remove rows. Run a comparison against the existing sidebar across partial snapshots and reconnects before enabling the optimized path. Fall back to the existing list on mismatch. Treat visual redesign as separate work.

### Opening and finding conversations

T3 separates sidebar summaries from the open conversation, shares one live stream across viewers and retains a short cache on navigation. A missing row in a partial list is inconclusive. A cursor includes the log identity so a restored database can trigger a fresh snapshot. See the [connection lifecycle](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/09_connection-runtime.md#L58-L113).

Prioritize the visible conversation, then pending decisions, then background sync. Let the chat and Watch window share one subscription. Keep groups stable while work runs. For a separate sidebar design review, consider [T3’s collapsed status behavior](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/thread-sidebar.md#L62-L70) for Spindle’s nested helpers so a waiting question surfaces on the parent. On mobile a dot is enough. Tapping it should jump directly to the request.

## Continuing with Codex and Claude

Spindle’s [external helpers](../src/engine/cli_helpers.rs#L182-L244) use Codex `exec --ephemeral` and Claude `--no-session-persistence` in temporary workspaces. Spindle already keeps [public helper history](../src/engine/helper_session.rs#L347) and can replay it within a budget. Continuing the same visible conversation therefore can launch a fresh provider session. This finding concerns the CLI helpers. [Direct provider requests](../src/providers.rs) and [conversation imports](../src/conversation_import.rs) follow separate paths.

| Provider | T3 behavior | First useful Spindle change |
| --- | --- | --- |
| Codex | The [Codex adapter](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L4880) resumes threads, supports steering and forks, and consumes [account limit updates](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/apps/server/src/orchestration-v2/Adapters/CodexAdapter.ts#L6497-L6535). | Probe a compatible installed [Codex App Server](https://learn.chatgpt.com/docs/app-server) on the execution host. Start with read-only thread inspection and usage reports. Then add opt-in resume with `excludeTurns` and paged history, interrupt, steer and explicit fork. |
| Claude | The [Claude adapter](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.ts#L2033-L2057) supports native session continuation and [tool decisions and questions](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/apps/server/src/orchestration-v2/Adapters/ClaudeAdapter.ts#L16300-L16585). T3 also tracks [missed steering and usage holds](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/providers-claude.md#L40-L44). | Verify runtime, sign-in, cost and isolation on the host before offering [SDK resume or fork](https://code.claude.com/docs/en/agent-sdk/sessions). Route [tool and question events](https://code.claude.com/docs/en/agent-sdk/user-input) to Watch. If a correction demonstrably missed the turn, keep it visible for the next one. |

### One experience across providers

Start with a shared event format for the existing helpers. The [CLI usage parser](../src/engine/cli_helpers.rs#L389-L393) reads input and output and defaults missing counts to zero. [Direct requests](../src/providers.rs#L282-L302) already distinguish unknown cache reads from zero. Show the same distinction in Watch and project analytics. Today the Codex helper is blocked whenever a household reserve is enabled. Keep that protection until a compatible host can prove which account and limits apply.

1. **Reconnect** to the running host first. **Resume** only if the host, account, provider instance, workspace, branch and last confirmed turn match. Store native handles locally. If the user edits an earlier turn, fork at the matching point where supported.
2. **Hand off** when a native session is absent or incompatible and the destination is authorized. Preserve the full new prompt, original goal, constraints, recent exchanges, partial work and verified tool outcomes. Link to omitted history under the same access rules. Exclude private reasoning, credentials and raw tool state. Label the transition in **Run on**. See [T3’s portable handoff](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/portable-handoffs.md#L3-L13).
3. **Keep isolated helpers available by default.** Recheck [assignment approval](../src/engine/model_calls.rs#L285-L294) and [local ceilings](../src/engine/cli_helpers.rs#L121-L168). Combine equivalent decisions into one prompt only when the native permission precisely matches. Preserve provider choices and expiry. A resumed session cannot widen access or inherit another device’s grants. See [T3’s provider contract](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/internals/03_providers.md#L40-L74).
4. **Respect household reserves.** Record reported input, output, cache usage, account window and reset time separately. Distinguish missing reports from zero. Apply the [existing reserve checks](../src/providers/household.rs#L141) to fresh, account-matched evidence. Keep protected work paused if unverifiable. Avoid speculative [background summarization](https://github.com/pingdotgg/t3code/blob/333a8db24aba20f81d0c2dc60eb5188496b35970/docs/user/providers-claude.md#L29-L38) that can spend usage. Native resume alone guarantees no savings.

### What follows a provider switch

In T3's orchestration v2 code, the visible thread can outlive multiple native provider sessions. The [transition policy](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/ProviderSessionTransitionPolicy.ts#L29-L80) checks whether the driver and continuation identity are compatible. Switching to an incompatible driver starts another native session and hands off context. Returning to a known target can pass [only the intervening activity](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/ProviderTurnStartService.ts#L2748-L2898).

The strategy named `full_thread_summary` can be misleading. In this path [T3 selects and formats historical messages](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/ContextHandoffService.ts#L796-L850), including bounded command output and attachment excerpts. It can do this without asking a model to write a synopsis. Its [default handoff cap](https://github.com/pingdotgg/t3code/blob/main/packages/provider-core/src/server/handoffBudget.ts#L18-L23) is 16,000 tokens with a 64,000-byte ceiling. [Existing native context, new input and working space](https://github.com/pingdotgg/t3code/blob/main/packages/provider-core/src/server/handoffBudget.ts#L147-L195) can reduce the available space further.

The [delivery code](https://github.com/pingdotgg/t3code/blob/main/apps/server/src/orchestration-v2/ContextHandoffDelivery.ts#L80-L215) tries structured history injection when supported. Otherwise it can include the handoff in the next prompt. The coverage note tells the model how to request omitted items with `t3_thread_read`. For example, a return to Codex after using Claude may need just the Claude changes if Codex can resume its previous native thread.

In Spindle, linking projects organizes local source folders. A branch copies visible text into a separate working conversation. The optional [model-written summary](user-guide.md#rebuild-context-with-the-selected-model) lets a different model reread the saved transcript at explicit user request. These actions leave the native databases alone.

## Evidence and release checks

**28 targeted Spindle tests passed** covering remote threads, CLI helpers, merge, transport, send status and preflight. Two additional direct peer tests passed on loopback. They used temporary settings records to verify paired access, stranger rejection, delivery across separate visits and recovery after record loss. They do not exercise direct single-item invitations.

Ten runs of the existing `measure_item_sync` benchmark also passed. Windows debug build, local hosted loopback, synthetic repetitive text, medians in milliseconds. Payload bytes cover records only. Sync includes sender and receiver passes.

| Change | Records | Bytes plain → compressed | Preparation ms | Sync ms |
| --- | ---: | ---: | ---: | ---: |
| First 1,000 messages | 5 | 1,833,950 → 187,499 | 406.17 → 290.55 | 688.48 → 114.68 |
| One more message | 1 | 2,481 → 939 | 5.79 → 5.69 | 13.56 → 13.07 |
| Idle | 0 | 0 → 0 | 3.25 → 3.25 | 3.06 → 3.03 |

Reproduce with `cargo test --locked --bin spindle measure_item_sync -- --ignored --nocapture --test-threads=1`. The small increment favors measuring pre-send waits, inventory traffic and reconnect latency before changing protocols. No live provider calls, physical device trials or T3 timing comparisons were performed.

**Acceptance tests for the first implementation**

- With internet access disabled and no shared folder or server configured, pair two fresh installations over LAN. Exchange messages in both directions, first in a device pool and then with separate thread and project invitations. Check that unrelated data and grants stay private.
- Sync phone to laptop, shut down both, restart only the laptop and sync to desktop. Return an offline edit by a different route. Verify convergence without duplicates, lost branches or any provider calls.
- Enable optional hosting, take it offline and then remove it. Direct sharing must continue without waiting for that service or requiring users to pair again.
- Drop the acknowledgement after host acceptance. Restart the phone and host, wait past two minutes and reconnect. Verify one provider start and one outcome. Deliver a late approval to a different run and verify it expires.
- Let an unrelated peer sleep, then introduce an actual missing parent and an offline branch. Verify the three states remain distinguishable. Open Watch alongside chat and count subscriptions.
- Restore a hosted store to an earlier backup, then write different records up to the old sequence number. Verify both histories recover. Interrupt catch-up during persistence and retry with an older client.
- For each provider, exercise resume, fork, account change, lost session, unknown limits, expired grant and interruption. Verify no silent account switch, repeated side effects or reserve bypass. Measure approvals, billed usage when reported, and time to first visible update on desktop and phone.
