# Paged conversation storage and incremental saves

See [segmented in-memory history](segmented-history-performance.md) for the next pass on appending, scrolling and saving.

Spindle · Windows release build · December 18, 2026

**On a 65,536-row tool-heavy thread, reopening improved 14.9×, appending and saving improved 21.6×, and saving a metadata change improved 63.1×.** Checking an unchanged save crossed 100×. No single speedup represents the entire interaction. Loading less up front moved about 0.11 ms into the first access to a previously unseen older page.

## What changed on disk

Once any thread exceeds 64 history rows, the next successful save converts the workspace. This includes prompts, assistant replies, tool calls and results. The local writer keeps the active chat and stored chats in the same transaction. Small workspaces keep the original format until they cross that threshold.

* **The manifest** in `session.json` contains the workspace settings, queues, chat metadata, journal generation and references to the latest committed indexes. The existing local vault wraps a random session key. The manifest, indexes and data use separate authenticated encryption contexts.
* **The journal** in `history-<generation>.pages` contains 64-row pages. Each page stores message bodies, images and corresponding turn records. An encrypted index covers 16 pages and includes role flags, byte counts, tool markers, work intervals and a bounded first-line label. Page references include their offset, length and nonce.
* **Opening** reads the manifest, lightweight indexes and newest active page. Message and turn handles share each decoded page. Navigation uses absolute row positions. Copy, search, export, an expanded session summary, model context and sync can load additional pages. Loaded pages stay available as long as their handles are retained.
* **Saving** uses the exact prior snapshot to skip an unchanged prefix. Arbitrary edits and coalesced updates compare shared record identities. An append rewrites the affected page and its index group, then publishes the new manifest. A metadata edit can skip the journal entirely. The manifest still includes non-transcript workspace state, so unusually large queues or other settings can increase save time.
* **Recovery** flushes the journal and the replacement manifest before atomic publication. An interrupted write cannot become visible through the old manifest. Unreferenced bytes after the committed end can be overwritten by a retry. After obsolete data exceeds both 16 MiB and the live size, the next save compacts into a new generation. Old readers keep their existing file handles. A missing or truncated committed journal blocks opening. Corruption discovered during a later page read blocks serialization and saving.
* **Backups** must include the whole state directory while the app is closed. The paged format requires this or a newer compatible build. Keep the pre-upgrade backup for older builds. The [user guide](user-guide.md#local-conversation-storage-and-backups) explains the change.

See the [page reader](../src/state/pages.rs), [journal writer](../src/state/pages/journal.rs), [ordered checkpoint queue](../src/state/writer.rs) and [storage regression tests](../src/state/pages/tests.rs).

## Disk measurements

The [new storage benchmark](../src/state/writer/scaling.rs) was added to the previous code before changing the writer. It uses an isolated temporary directory and synthetic tool-heavy history. Each run starts with an initial full save and then repeats seven cycles of reopening, accessing a previously unseen older page, saving with no changes, changing the serial number and saving, then appending a user and assistant pair and waiting for durable storage. Each cycle reopens the prior committed result. The first older read targets a different page in each cycle. The operating system can cache files between opens. Timings include application decoding and exclude GUI drawing, remote sync and inference.

### 65,536 starting rows

| Operation | Before, ms | After, ms | Relative speed |
| --- | ---: | ---: | ---: |
| First full save | 108.897 | 75.881 | 1.4× |
| Reopen and read newest exchange | 103.371 | 6.936 | 14.9× |
| First older-page access | 0.003 | 0.113 | 41.8× slower |
| Unchanged save | 57.928 | 0.088 | 656× |
| Metadata-only save | 111.634 | 1.769 | 63.1× |
| Append two rows and save | 113.420 | 5.259 | 21.6× |

### Scaling by starting length

| Rows | Reopen, ms | Unchanged save, ms | Metadata save, ms | Append and save, ms |
| --- | ---: | ---: | ---: | ---: |
| 1,024 | 7.557 → 5.503 | 0.898 → 0.047 | 4.287 → 1.654 | 4.358 → 2.106 |
| 20,000 | 31.569 → 5.725 | 18.697 → 0.053 | 37.307 → 1.653 | 37.691 → 2.948 |
| 65,536 | 103.371 → 6.936 | 57.928 → 0.088 | 111.634 → 1.769 | 113.420 → 5.259 |

### Bytes written by one new exchange

| Starting rows | Replacement manifest | Added journal bytes | Total bytes |
| ---: | ---: | ---: | ---: |
| 1,000 | 2,686 | 25,244 | 27,930 |
| 100,000 | 10,496 | 19,154 | 29,650 |

History increased 100× while bytes written increased 6.2%. The final pages had different amounts of free space. The larger history needed a bigger manifest and a smaller page rewrite.

These are logical bytes written by Spindle, measured from journal growth plus the replacement manifest. They exclude filesystem overhead. This fixture has one tool call per four rows, 320 bytes of repeated text per message plus its row label, and partially filled final pages. A large image or tool result on the same page can increase the cost of updating it.

### Previous session writer benchmark

The [original writer test](../src/state/writer.rs) uses 1,024-byte plain messages. An unchanged barrier still verifies the manifest. A changed barrier increments the workspace serial number and waits for durable storage.

| Rows | Unchanged, ms | Changed, ms | Changed speedup |
| --- | ---: | ---: | ---: |
| 500 | 0.681 → 0.014 | 4.302 → 1.604 | 2.7× |
| 5,000 | 7.128 → 0.011 | 18.667 → 1.808 | 10.3× |
| 20,000 | 29.163 → 0.018 | 159.580 → 1.722 | 92.6× |

## Desktop benchmark

These are the [same headless conversation tests](../src/desktop/transcript_tests/performance.rs) used in the [previous performance pass](long-thread-performance.md). The fixture starts in memory. It measures drawing and snapshot processing without disk reads. The separate [navigation test](../src/desktop/transcript_tests/cached_pages.rs) opens a real paged fixture and counts page reads.

| History | First frame, ms | Scroll, ms | Unchanged snapshot, µs | Append and draw, ms |
| --- | ---: | ---: | ---: | ---: |
| 512 plain | 2.56 → 2.59 | 0.184 → 0.184 | 0.9 → 0.8 | 0.13 → 0.13 |
| 8,192 plain | 2.55 → 2.07 | 0.173 → 0.168 | 0.9 → 0.8 | 0.21 → 0.20 |
| 8,192 with tools | 3.06 → 2.49 | 0.187 → 0.175 | 0.9 → 0.9 | 0.36 → 0.37 |
| 32,768 with tools | 5.95 → 4.60 | 0.176 → 0.163 | 0.9 → 0.8 | 1.18 → 1.84 |
| 65,536 with tools | 10.17 → 8.42 | 0.180 → 0.176 | 0.8 → 0.8 | 7.73 → 6.39 |

### Progress since the original desktop baseline

The first column uses the original measurements from before **both** passes. The disk tests above compare the two builds from this pass.

| Operation at 65,536 rows with tools | Original, ms | Current, ms | Relative speed |
| --- | ---: | ---: | ---: |
| First frame | 20.842 | 8.422 | 2.5× |
| Scrolling | 10.994 | 0.176 | 62.6× |
| Unchanged state update | 46.333 | 0.0008 | 57,916× |
| Append and draw | 99.986 | 6.389 | 15.6× |

**Costs and variation.** First access to an old page now includes authenticated decryption and parsing. The 32,768-row in-memory append went from 1.18 to 1.84 ms, even as the 65,536-row case improved. The 20,000-message changed-save baseline ranged from 64.72 to 169.09 ms across the three runs, compared with 1.67 to 1.83 ms after this pass. That makes the 92.6× median ratio sensitive to disk timing. The 65,536-row append-and-save test was steadier at 108.41–114.08 ms before and 5.21–5.59 ms after. The initial full save included a 245.64 ms outlier in the new build. Ratios use unrounded times.

**Remaining work after this pass.** The index and row handles still grew with history length. A new exchange could copy a vector of handles and a turn map. The [next pass](segmented-history-performance.md) addressed those copies. A large active session, search or export can still pull many pages into memory. Cleanup runs at a save boundary, so its cost can appear in an individual save. The benchmark does not measure a model provider, graphics presentation or network time.

**Validation.** On Windows, 207 selected Rust tests passed, including opt-in benchmarks, file history checks and a disposable KeePassXC test. Four tests used temporary file or loopback permissions outside the sandbox. Six Python import tests passed. The storage tests cover upgrading an encrypted session, interrupted publication, corrupt and missing pages, snapshot isolation, truncation, compaction, diagnostics and ordering between queued and mandatory saves. The desktop test checks that an indexed title and a session summary for recent work require only the newest page in the fixture. The Android target was not tested.

## Reproduction

All paired timings are medians of three runs of each release binary. The middle pair reverses execution order. Within each run, the disk test uses seven samples per operation, the original writer test uses eleven and the desktop test uses 32 scroll, 24 snapshot and eight append samples. Initial save and first frame each have one sample per run. The [raw results](benchmarks/paged-storage-windows.txt) show the individual measurements. Sub-microsecond ratios are sensitive to timer precision.

```powershell
cargo test --release --locked --offline --bin spindle -- state::pages:: state::writer:: desktop::transcript_tests:: sync::adapter::
cargo test --release --locked --offline --bin spindle state::writer::scaling::long_thread_disk -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle state::pages::tests::append_write_amplification -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle state::writer::tests::review_scale_session_saves -- --ignored --exact --nocapture
cargo test --release --locked --offline --bin spindle desktop::transcript_tests::performance::long_thread_profile -- --ignored --exact --nocapture
```
