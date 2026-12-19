# Long-thread performance on Windows

This report covers the initial rendering pass. See [paged conversation storage and incremental saves](paged-storage-performance.md) for the current disk format and [segmented in-memory history](segmented-history-performance.md) for the latest measurements.

December 18, 2026 · Spindle 0.3.0-beta.143 working tree · release profile

## What changed

* [Saved state and snapshots](../src/state.rs) share the message list, turn map and tool-result index between the engine and read-only views. A writer copies the changed collection and detaches edited records. Existing messages, images and turn details can remain shared across an append. Serialization still uses the original arrays, maps and message fields.
* [Transcript layout](../src/desktop.rs) tracks the heights of 64-row pages, including folded tool steps, and skips contiguous offscreen pages together. Progress text contributes its height. Hidden results contribute zero. Open groups, model changes, plan notes and compaction controls retain individual layout. Copy, edit and navigation targets remain reachable.
* An append reuses the unchanged prefix after checking the earlier turns and results. Changes to older turns still invalidate layout. Jumping prepares the destination and preceding page before computing the offset. The [prompt rail](../src/desktop/transcript_rail.rs) advances through the ordered tool-result index.
* The [session summary](../src/desktop/notes.rs) is built on demand. An unchanged transcript keeps its token estimate until the relevant history, turns or saved summary change.

## Results for 65,536 rows with tools

| Operation | Before | After | Speedup | p95 before → after |
| --- | ---: | ---: | ---: | ---: |
| First transcript frame | 20.84 ms | 10.33 ms | 2.02× | Single frame per run |
| Scrolling and tessellation | 10.994 ms | 0.177 ms | 62.1× | 12.406 → 0.244 ms |
| Clone, observe and drop an unchanged transcript | 46,332.7 µs | 0.8 µs | 57,916× | 54,943.9 → 1.3 µs |
| Append one user and assistant pair, then draw | 99.99 ms | 5.24 ms | 19.1× | 110.17 → 7.89 ms |

Only the **unchanged-history snapshot** exceeded 100× in the largest case. The overall application did not reach 100×. The three optimized medians for that step were 0.8, 0.8 and 0.9 µs. At that scale timer precision makes the exact ratio sensitive to rounding. The microsecond snapshot result measures a small function with a synthetic state. Extra projects, queues, plans, helper runs and other workspace data still affect a real snapshot. The first frame starts with a decoded conversation already in memory. Opening a workspace from disk, model inference, network latency, encryption, sync, GPU presentation and the full application event loop are outside those numbers.

## All workloads

The [per-run output](benchmarks/long-threads-windows.txt) includes each timing in execution order. For example, the three optimized append medians at 65,536 rows ranged from 4.52 to 7.34 ms.

Values show before → after. Each entry is the median of three runs. First frame has one sample per run. The remaining columns use each run’s median. The p95 column above uses the median of the three within-run p95 values. With eight append samples per run, that statistic is the slowest append in each run.

| History rows | First frame, ms | Scroll frame, ms | Snapshot, µs | Append + draw, ms |
| --- | ---: | ---: | ---: | ---: |
| 512 plain | 2.55 → 2.54 | 0.175 → 0.179 | 5.1 → 0.9 | 0.26 → 0.14 |
| 8,192 plain | 2.13 → 2.38 | 0.164 → 0.179 | 69.1 → 0.9 | 5.65 → 0.20 |
| 8,192 with tools | 4.56 → 2.86 | 0.768 → 0.177 | 6,683.1 → 0.9 | 12.91 → 0.37 |
| 32,768 with tools | 10.87 → 6.46 | 5.486 → 0.175 | 24,237.6 → 0.9 | 52.52 → 2.19 |
| 65,536 with tools | 20.84 → 10.33 | 10.994 → 0.177 | 46,332.7 → 0.8 | 99.99 → 5.24 |

## Separate disk check

The [Windows session writer benchmark](../src/state/writer.rs) uses a new temporary workspace, 1,024-byte messages, 11 samples per operation and one run per executable. A change to the workspace serial number forces a real save. The unchanged case still serializes and hashes the state before it can skip encryption and writing. The ordinary idle checkpoint skips the work when its revision has already been saved.

| Messages | Unchanged, ms | Changed, ms |
| --- | ---: | ---: |
| 500 | 0.58 → 0.68 | 4.38 → 3.91 |
| 5,000 | 6.39 → 6.73 | 17.34 → 18.41 |
| 20,000 | 25.92 → 28.54 | 61.26 → 63.70 |

The largest changed save measured about 4% slower. The sample cannot distinguish storage variation from a regression. Plain 8,192-row chats also had slightly slower first and scroll frames. The 512-row case runs first and can include process warm-up, so compare each row with its own baseline.

## Reproduce the measurement

Run these from the repository root on the same Windows computer, with other builds stopped.

```powershell
cargo test --release --locked --offline --bin spindle desktop::transcript_tests::performance::long_thread_profile -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle state::writer::tests::review_scale_session_saves -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle -- desktop::transcript_tests:: desktop::optional_tools:: state::writer:: sync::adapter::
```

The [benchmark](../src/desktop/transcript_tests/performance.rs) uses the existing headless egui conversation fixture, synthetic Markdown, a 1,150 × 760 viewport and no live providers. Tool-heavy runs mark three assistant calls and three corresponding user-role results out of every eight rows. After the first frame and nine warm-up frames it draws 32 wheel-scroll frames with CPU tessellation, takes 24 metadata-only snapshots toggling the held flag, then clones, appends and draws eight new message pairs. The first frame and append timings stop before tessellation. Snapshot timing includes dropping the clone. Full scale runs alternate baseline and updated executables. The baseline was built from the same working tree with the benchmark added before the optimizations.

The [cache regression cases](../src/desktop/transcript_tests/cached_pages.rs) exercise shared data isolation, saved layout, extending a folded run, changing an older turn during append, opening and closing a group across two pages, and jumping to its progress text.

## What remains expensive

In this first pass an append could still copy a vector of shared handles, clone a map of handles and compare an earlier prefix. Opening a thread built per-row indexes. Long expanded groups took the per-row path. Persistent storage still serialized the session at a durability barrier. The [follow-up](paged-storage-performance.md) addresses disk paging and repeated saves.
