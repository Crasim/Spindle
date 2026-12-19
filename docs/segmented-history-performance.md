# Segmented in-memory conversation history

Spindle 0.3.0-beta.143 · Windows release profile · December 18, 2026

**Appending and drawing a reply crossed the 100× goal. Scrolling reached 60.9×.** At 65,536 rows the new median append and draw took 147.6 µs, down from 8,041.9 µs in the [paged build](paged-storage-performance.md) and 107,580 µs in a fresh run of the original build. Saving an appended exchange to encrypted storage took 2.39 ms.

## Implementation

* [History](../src/state/segments.rs) shares a directory of 64-row message blocks. A snapshot shares the whole directory. On the first append to a shared history the writer copies the directory of handles and detaches at most the partially filled tail block. At an exact boundary it starts a fresh block. Older messages, images and turn data remain shared.
* Turns and tool-result markers use ordered, sparse blocks covering 256 absolute row numbers. Inserts and individual edits detach the affected block. Bulk operations such as retaining or mutating every turn can still touch every block. Copying a directory costs time proportional to its block count.
* [Journal loading and saving](../src/state/pages/journal.rs) use the same message boundaries as the in-memory blocks. A page can be borrowed for encryption without building a whole transcript. Existing flat JSON, encrypted sessions, chat ordering and message indices stay compatible. Compaction, export, sync and project history can iterate across blocks. A branch that needs its own owned transcript still materializes one.
* [Scrolling](../src/desktop/transcript_heights.rs) uses a second total for each 32 complete pages, so a single skip can cover 2,048 rows. A page that needs individual layout disables its group total. Selection, editing, jump targets and the viewport still stop a skip. Row measurements, expanding a tool run, width changes and truncation update or invalidate totals.
* A first prototype spent time resolving skipped rows on every frame. The final version seeks to the requested index before reading the message. The prompt rail and layout estimates start at the first unindexed row.

## Desktop results at 65,536 rows with tools

Times are milliseconds. Each speedup is relative to the named earlier build. A ratio below 1× means the new build took longer.

| Operation | Original | Paged | Segmented | vs. paged | vs. original |
| --- | ---: | ---: | ---: | ---: | ---: |
| Append and draw, median | 107.580 | 8.042 | 0.148 | 54.5× | 728.9× |
| Append and draw, p95 | 117.391 | 8.715 | 0.538 | 16.2× | 218.3× |
| Scroll and tessellate, median | 11.025 | 0.188 | 0.181 | 1.04× | 60.9× |
| Scroll and tessellate, p95 | 13.532 | 0.283 | 0.263 | 1.07× | 51.4× |
| First frame | 22.589 | 10.692 | 12.568 | 0.85× | 1.80× |
| Unchanged snapshot, median | 45.790 | 0.0008 | 0.0009 | 0.89× | 50878.0× |

At 100× the rerun baseline, the budgets are 1.076 ms for append and draw and 0.110 ms for scrolling. The scroll frame would need another 39% reduction in CPU time, about 71 µs. Using the [original published figures](long-thread-performance.md) of 99.986 ms and 10.994 ms gives 677.4× for append and 60.7× for scrolling.

### Medians at each thread length in milliseconds

| Rows | Tools | Original append | Paged append | Segmented append | Original scroll | Paged scroll | Segmented scroll |
| ---: | --- | ---: | ---: | ---: | ---: | ---: | ---: |
| 512 | No | 0.275 | 0.130 | 0.129 | 0.174 | 0.173 | 0.180 |
| 8,192 | No | 6.334 | 0.218 | 0.138 | 0.167 | 0.163 | 0.174 |
| 8,192 | Yes | 14.241 | 0.346 | 0.128 | 0.803 | 0.176 | 0.166 |
| 32,768 | Yes | 52.375 | 1.922 | 0.137 | 5.578 | 0.172 | 0.165 |
| 65,536 | Yes | 107.580 | 8.042 | 0.148 | 11.025 | 0.188 | 0.181 |

### Trade-offs

* The long-thread scroll median improved by 6.9 µs versus the paged build. Individual runs overlap. Plain 512-row and 8,192-row threads were 7–11 µs slower to scroll. With 512 rows and 65,536 rows now taking almost the same time to scroll, a useful next measurement is to separate visible Markdown layout, interactive controls and tessellation.
* The 65,536-row first frame rose from 10.69 ms to 12.57 ms. The in-memory index still covers every row on initial layout. The three segmented scroll medians were 181.1, 171.2 and 220.6 µs. First-frame and sub-microsecond snapshot timings are particularly sensitive to run-to-run variation.

## Encrypted storage

Each pair shows the paged build followed by the segmented build, in milliseconds. The last column compares the two append-and-save medians. The original desktop baseline predates the storage benchmark.

| Rows | Reopen | First older page | Metadata save | Append and save | Speedup |
| ---: | ---: | ---: | ---: | ---: | ---: |
| 1,024 | 5.484 → 5.365 | 0.105 → 0.104 | 1.772 → 1.572 | 2.281 → 2.039 | 1.12× |
| 20,000 | 5.971 → 6.033 | 0.103 → 0.088 | 2.000 → 1.812 | 3.646 → 2.206 | 1.65× |
| 65,536 | 7.941 → 8.680 | 0.123 → 0.117 | 1.924 → 1.919 | 5.255 → 2.387 | 2.20× |

Reopening 65,536 rows took 0.74 ms longer in this run. Initial full saves took 80.76 ms with paging and 77.91 ms with segmentation. The separate write-volume test reported 27,929 bytes for the new manifest plus appended journal data at 1,000 starting rows and 29,668 bytes at 100,000.

## How to interpret the numbers

The [desktop benchmark](../src/desktop/transcript_tests/performance.rs) uses a synthetic 1150 × 760 egui viewport. Messages contain Markdown with headings, links, lists and code. The tool-heavy fixture has three calls and three results per eight rows. The first draw starts with a populated in-memory state. The warm scroll sample includes layout and CPU tessellation for 32 wheel frames. The snapshot sample clones, observes and drops the state 24 times. Each of eight append samples clones the state, adds a user message, an assistant reply and a turn record, updates the view and draws. Append timing excludes tessellation. With eight samples the reported append p95 is the maximum of each run.

The [disk benchmark](../src/state/writer/scaling.rs) uses an isolated temporary directory. It measures seven reopen, random-access and save cycles after the initial full save. Each appended pair is durably saved, without drawing. The OS may cache files. Neither benchmark measures model generation, networking, GPU presentation or end-to-end application latency.

Three runs per Windows release test executable, with the order reversed in round two. Tables use the median of the three reported values for each column. First frame and initial save have one sample per run. Ratios use unrounded times. Sub-microsecond snapshot ratios are sensitive to timer resolution. The [raw measurements](benchmarks/segmented-history-windows.txt) show all runs.

## Verification

The Windows release build passed 227 selected Rust tests, including six opt-in performance tests. Four checks used temporary Windows files or loopback peers outside the sandbox. The six Python import tests passed. The tests cover partial and full blocks, forward and reverse seeks, sparse ranges and edits, snapshot isolation, legacy serialization, encrypted page reads and saves, tool groups across page boundaries, jumps, selection, compaction, sync and export. Android and a real provider were outside this run.

```powershell
cargo test --release --locked --offline --bin spindle -- state::segments:: state::pages:: desktop::transcript_tests:: desktop::transcript_heights:: compaction::tests:: sync::adapter::tests::
cargo test --release --locked --offline --bin spindle desktop::transcript_tests::performance::long_thread_profile -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle state::writer::scaling::long_thread_disk -- --ignored --exact --nocapture
```
