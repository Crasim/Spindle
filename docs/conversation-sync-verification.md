# Conversation sync verification

**One new message in each of 1,000 short conversations took 13 requests across three rounds.** The same batch count held when the reader changed conversations after round one. The last conversation caught up in round two, ahead of the remaining backlog. No host service was configured.

## Direct peer traffic

The Windows debug benchmark paired two temporary identities over encrypted loopback TCP. The initial 34,000 messages were split across 1,000 four-message chats and three 10,000-message chats. A desktop published synthetic, compressible text. A second peer pulled the changes. Every round opened a fresh connection.

The baseline is a run with counters added before the sync changes. The updated columns use the median total of three runs. Upload and download are from the receiving peer’s perspective. Requests count application operations. All byte columns include frame lengths, handshakes, inventories, records and replies. Dashes indicate scenarios added after recording the baseline.

| Scenario | Rounds | Requests | Prior bytes | Up | Down | Total bytes | Reduction |
| --- | ---: | ---: | ---: | ---: | ---: | ---: | ---: |
| Initial sync | 3 | 14 → 15 | 3,044,569 | 73,003 | 2,842,101 | 2,915,104 | 4.3% |
| Idle after initial sync | 1 | 1 → 1 | 68,711 | 1,756 | 417 | 2,173 | 96.8% |
| One addition to a 10,000-message thread | 1 | 2 → 2 | 70,135 | 1,893 | 3,847 | 5,740 | 91.8% |
| One addition to each of 1,000 short chats | 3 | 13 → 13 | 1,637,154 | 72,968 | 1,298,567 | 1,371,535 | 16.2% |
| Idle after those additions | 1 | 1 → 1 | 135,778 | 1,756 | 417 | 2,173 | 98.4% |
| One addition to the selected short chat | 1 | 2 | — | 1,936 | 5,846 | 7,782 | — |
| Idle with that chat selected | 1 | 1 | — | 1,799 | 417 | 2,216 | — |
| Switch chats during another 1,000 updates | 3 | 13 | — | 73,112 | 1,384,553 | 1,457,665 | — |

Three new sidebar headers increased the initial record count from 1,014 to 1,017. In this workload the first sync needed an extra page request. The idle request now sends a larger summary upstream in return for a much smaller reply. With at least 128 known IDs, compatible direct peers compare 32 groups of record IDs in one list request. The reply includes changed groups and a mask for the rest. Single-message totals vary because record IDs determine group membership. A changed group can include unrelated IDs. Spindle fetches the records missing locally. Earlier versions can still exchange the full list.

These are per-exchange payload measurements. They exclude TCP/IP headers, retransmissions, discovery, separate live work heartbeats and other applications. The results do not estimate hourly background usage or latency over Wi-Fi, VPN or mobile data. The measured reduction was in bytes. In this debug run the median 1,000-chat update took 1.96 seconds on loopback compared with 1.41 seconds in the single baseline run. The final burst uses a longer synthetic message than the first burst. Compare request counts across those two rows. This run did not simulate physical phone wake, physical roaming, image-heavy history or an actual provider outage.

**136 targeted tests passed.** The regression selection covered sync, remote threads, pre-send checks, draft handling, Send status, project file policy, thread transfers and sidebar behavior. Four manual tests were excluded from the regression count. The traffic benchmark was run separately three times.

## What changed

1. Spindle verifies **appended messages** by checking the new chain of turns before extending the open conversation. Old pages, local edits and undo information stay in place. An edit, fork, changed metadata or uncertain parent falls back to reconciliation.
2. To **prioritize the open conversation**, Spindle sends its opaque tag in the existing authenticated inventory request. Device and project records take precedence. Compatible direct peers can reorder outstanding records when the selection changes. A missing ordering hint falls back to the normal inventory. No new timer runs per chat.
3. A missing parent on a **separate branch** no longer hides a verified extension of the displayed one. Uncertain ancestry keeps the last verified view. Incomplete alternatives stay outside model context.
4. Hover or long press on **Send** shows the explanation. A recent successful exchange that covered the open chat supplies the destination and time. A local history change invalidates the match. The check expires after 150 seconds. A disconnected writer can still have newer work.
5. On **reconnect**, returning to the foreground prompts a fresh check when watching a job or recovering a delivery. During active viewing a failed connection probe can reopen a route with a read-only frame. The last preview remains visible while reconnecting.
6. **Delivery receipts** use durable IDs for starts and queued follow-ups, including attachments. The sender saves the pending submission before dispatch. The recipient checks the sender and payload fingerprint and saves the decision with the job before acknowledgement. On recovery, a possibly delivered request gets a status lookup. The decision concerns acceptance only. A restored job can be paused. A missing decision leaves delivery unconfirmed. Receipts last seven days and are refreshed for active jobs. Steering, approvals, answers and stops stay transient.
7. New histories larger than roughly 512 KiB with more than four turns can publish early metadata as an ordinary encrypted record. The **existing sidebar** uses the same local chat ID as history arrives. A placeholder cannot republish an empty history. No new sidebar layout, sorting rules or controls were introduced.
8. For **attachments**, the sender retains the pending body locally. Before the final chunk can have been sent, the receiver’s acknowledged offset allows a restart from its last retained 96 KiB chunk. If the receiver lost the partial upload it can request the beginning. Once the last chunk may have arrived, the sender checks the receipt. Project files stay separate.

## Reproduction

Run the [benchmark](../src/sync/peer/chatter.rs) alone with loopback TCP available. It creates temporary paired identities, checks record counts after every phase, checks for unresolved predecessors and verifies the last message hash of every conversation.

```sh
cargo test --locked --bin spindle measure_conversation_chatter -- --ignored --nocapture --test-threads=1
```

To run the surrounding regression selection on Windows, use a disposable Spindle data directory and run the following command from the repository root.

```sh
cargo test --locked --bin spindle -- "sync::" "engine::remote_thread::" "desktop::shared_history::" "engine::preflight::" "desktop::submission::" "unsupported_sync_file_switches_leave_project_policy_unchanged" "desktop::thread_view::" "threads::tests::" --test-threads=1
```

The [delivery test](../src/engine/remote_thread/delivery_tests.rs) uses encrypted live frames and reopened local stores. It interrupts a 260,000-byte text attachment, drops an acknowledgement, reopens both stores, verifies the same queued job on hold, then checks a queued follow-up and a restored host missing its receipt. It does not run a provider job. The [history tests](../src/sync/adapter/conversation_tests.rs) cover page reuse, edit invalidation, priority, partial branches and a pinned sidebar entry that fills in under the same ID.
