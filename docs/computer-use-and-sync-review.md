# Computer use and data transfer review

## Computer use

**Beta.153 implementation** — see [App control](computer-use.md#app-control) for background delivery, one-shot control selection, readback, optional window screenshots, bounded batches and isolated tests. The table records the original recommendations.

Spindle already ties desktop actions to a selected window, checks focus and click position, offers an emergency release and checks a permission epoch. The implementation lives in [computer_use.rs](../src/computer_use.rs) and its platform modules. Retain these checks. Spindle can adopt ideas from [Cua's open source project](https://github.com/trycua/cua) without installing a second automation service.

| Priority | User benefit | Proposed change | Platforms and effort | Acceptance test |
| --- | --- | --- | --- | --- |
| 1 | Fewer clicks on stale controls | Combine one window image with a short accessibility tree. Bind element references to process, window, bounds, snapshot and approval epoch. Consume the snapshot once. | Windows UI Automation first, then Linux AT-SPI. Medium to high | A moved or replaced window refuses the original click. No user input lands elsewhere. |
| 2 | Fewer false reports of success | Report delivery separately from verified effects. Read back the target value, selection or dialog when possible. Recommend reinspection on ambiguity. | Windows and Linux. Medium | A swallowed click and a text field that rejects a change both remain unverified. No automatic second submission. |
| 3 | Keep typing while an assistant works | Try a targeted accessibility action in the background. On unsupported input, ask before switching focus. Retain the existing foreground fallback behind an explicit user choice. | Windows first, X11 and AT-SPI subject to session support. High | A covered window never steals focus or receives a blind foreground click. |
| 4 | Fewer approval interruptions | Preview a bounded, same-window sequence, with separate permission for submission, destructive actions, switches and other programs. Stop on a changed window, stale token, unexpected dialog or Escape. | Shared broker plus desktop drivers. Medium | A new modal after step two invalidates steps three and four. |
| 5 | Detect regressions | Use a disposable local app and fixtures with observable final state. Score wrong-window actions, verified results, duplicate submissions, prompts and latency. | Windows and Linux. Medium | A synthetic failure leaves the test document unchanged and is counted exactly once. |

The [driver design](https://cua.ai/docs/cua-driver/concepts/how-cua-driver-works) combines accessibility and screenshots, limits a batch to 12 operations and distinguishes delivery from observable outcomes. [Cua's Windows guidance](https://github.com/trycua/cua/blob/main/libs/cua-driver/rust/Skills/cua-driver/WINDOWS.md) describes when to refuse background input. [Cua Bench](https://cua.ai/docs/cua-bench) is a useful model for isolated scoring. These recommendations require platform tests before expanding permissions. Android remains a remote controller for these desktop workflows.

## Sync decisions

Spindle uses versioned, signed, encrypted records. Transport changes should keep record identities, permissions and conflict handling stable. See [transport](../src/sync/transport.rs), [adapter](../src/sync/adapter.rs), [hosted server](../src/sync/hosted.rs) and [chat history](../src/sync/chat.rs).

| Operation | Current path | Recommendation and cost |
| --- | --- | --- |
| Small chat edits and replies | Content-linked turns with changed metadata, compressed on compatible destinations. Hosted HTTP lists changes since a cursor. | Keep the delta path. Coalesce nearby metadata writes. Avoid a second listing when an item has nothing to publish. Low cost, no wire change. |
| First catch-up | Chat records split near 512 KiB. Transfer pages target 1 MiB or 100 records. A round targets 8 MiB or 400 records. | Keep byte limits and compression. Older peers retain small pages. Try concurrent fetching of two pages only after measuring memory and packet loss. |
| LAN and folders | Direct peer and shared folder transports list all IDs each round. This detects backups restored on another machine. | Add a negotiated generation plus cursor for large inventories. On restore or mismatch, reconcile the whole inventory. Medium cost. Never skip a missing parent because a cursor advanced. |
| Remote jobs and activity | Explicit host permissions, live thread messages and progress, plus durable records for longer lived work. Hosted store and relay serve different needs. | Keep job IDs and explicit acknowledgement. Reconnect to the same job before retrying. Prefer small activity notifications to polling full transcripts. Medium cost. |
| Project files and large media | Remote projects execute where the files live. Item sharing carries text. Ordinary messages may contain images. | Keep remote builds local to the host. For a future file transfer path, negotiate encrypted chunks and resumable manifests with content checks, quotas and an explicit destination. High cost. Never include an entire project in an item invitation. |
| Interrupted transfers and conflicts | Per-transport progress, missing-parent repair, branch preservation. An interrupted round may repeat a transfer. | Keep deduplication by record ID. Only advance after validated pages. Treat deletes and conflicting file edits as review events. Preserve both conversation branches. |
| Hosted sharing | Separate space and credentials per item. Store mode persists records while a device is offline. | Prefer HTTPS store mode for intermittent devices. A mailbox-only relay can expire before the recipient reconnects. Use a private destination. Do not trade access controls for transport speed. |

## Local measurements

Reproduce with `cargo test measure_item_sync -- --ignored --nocapture --test-threads=1`. The test uses an ephemeral loopback store and checks the complete destination transcript after every step. It generates 1,000 distinct but deliberately repetitive status messages, appends one, then checks the unchanged transcript. These are single debug-build observations on Windows.

| Update | Uncompressed record bytes | Compressed record bytes | Records sent | Sync time without / with compression | Build time without / with compression |
| --- | ---: | ---: | ---: | ---: | ---: |
| First 1,000 | 1,833,950 | 187,499 | 5 | 789 / 155 ms | 479 / 342 ms |
| One more | 2,481 | 939 | 1 | 20.5 / 18.7 ms | 8.9 / 8.6 ms |
| Idle | 0 | 0 | 0 | 6.3 / 5.3 ms | 4.6 / 4.0 ms |

Compression saved 89.8% of initial record bytes and 62.2% of append bytes. Sync time covers sender and receiver transport rounds. Record sizes exclude HTTP headers, list requests, outer wire encoding and TLS. Idle still costs two listings in this two-endpoint benchmark. The initial payload crosses a page boundary uncompressed. A single append fits in one upload and one download page. A one-record append therefore needs two listings plus two data requests in this test. At 100 ms per sequential request that is roughly 400 ms of latency alone. This is a latency estimate.

**Next measurements.** On two consenting devices collect 30 samples each for LAN, internet, mobile loss and reconnect. Record p50/p95 send-to-visible time, OS network bytes in both directions, request count, process CPU time, peak memory and battery delta against an idle baseline. Include a random binary attachment, a mid-page disconnect, duplicate delivery, backup restore and concurrent edits. Compare fresh and warmed connections. Minimize retained data to timings and counts. No physical network, power or battery conclusions follow from the loopback results.
