# Model privacy performance

Spindle scans text locally. Network latency and response generation are outside these measurements. No real conversation data, accounts or credentials were used.

## Embedded Rust engine and long histories

[Open the measured comparisons](benchmarks/privacy-windows.html#history) or [run the benchmark](../tools/privacy-eval/README.md#full-context-and-concurrent-prompts). The opt-in Nano Q4 detector now loads its verified model once and runs inference in Rust. The [SDK extension](../crates/newmean-pii/SPINDLE.md) keeps tokenization and span decoding consistent with the reference. Rust uses about 12 MB of expanded weights in addition to the SDK's model. No Python, model server or GPU is required.

Spindle checks the latest user message immediately, along with any newer final message. It batches older, uncached windows up to 256 tokens per forward pass. Each sequence has independent positions and attention. Live checks bypass the bulk lock. Sending still waits for the whole request to pass. A missing result, invalid offset or failed inference stops the request.

The old parallel pass stopped at 512 uncached blocks. The new pass holds each distinct block's result through the request, even when there are more blocks than fit in the shared cache. Between requests, the cache keeps SHA-256 digests, categories and offsets for up to 32,768 blocks on desktop or 8,192 on Android. The total number of stored detections is also capped at twice that number. Spindle reapplies the current policy on every pass.

### Windows CPU results

| Synthetic messages | Tokenizer tokens | Previous serial SDK | Rust parallel, separate | Rust parallel, grouped | Median repeat | Median append | Live during scan, median / p95 |
|---|---:|---:|---:|---:|---:|---:|---:|
| 1,024 short | 14,999 | 8.04 s | 0.92 s | 0.82 s | 12 ms | 20 ms | 8.6 / 10.6 ms |
| 8,192 short | 121,621 | 54.20 s | 7.38 s | 5.67 s | 66 ms | 51 ms | 9.5 / 20.2 ms |
| 24,576 short | 370,551 | 155.12 s | 18.20 s | 17.24 s | 176 ms | 206 ms | 7.9 / 12.9 ms |
| 1,024 long | 273,305 | 112.55 s | 14.85 s | 16.77 s | 231 ms | 197 ms | 7.9 / 16.0 ms |

All 34,816 filtered messages matched the reference byte for byte. These timings compare the original bulk strategy with separate evaluation and include the initial grouping experiment. Large messages already tend to fill a window. Based on the last row, Spindle now schedules blocks of at least 512 bytes as individual jobs, avoiding a second tokenization pass. This is a scheduling heuristic. The true model limit is enforced in tokens.

The timing harness uses the app’s filter in an isolated Windows release build with synthetic message containers, six workers and no provider requests. It varies 82 fixtures with a unique prefix per turn. Long turns combine 24 fixtures. Token counts use the bundled tokenizer before window overlap or special tokens. The reference reproduces the previous serial path above 512 misses with the improved cache lookup. Cold history figures are single wall times with the model loaded. Repeat and append are medians of nine passes. Live values measure 31 independent prompts during a separate history scan. First use including model load took 51–75 ms. Workload and machine load vary. The Android build has a two-worker cap and was not timed here.

### Final single-pass check for long replies

With the compilers idle, the tagged beta.184 code rechecked the same 1,024 long messages in 16.28 s versus 111.86 s for the serial SDK, a 6.87× speedup. The final filtered outputs matched for all 1,024 messages. A prompt submitted during a separate history scan took 6.7 ms at the median and 8.4 ms at p95. Checking the full cached context again took 234 ms at the median, and appending one turn took 260 ms. A prior run during compilation took 17.68 s. The difference between 16.28 s and the earlier 16.77 s grouping trial is small relative to run-to-run variation.

## Privacy evaluation and engine trials

[Explore both runs and filter individual mistakes](benchmarks/privacy-windows.html) or [repeat the experiments](../tools/privacy-eval/README.md). The tests below used a Windows Ryzen 7 8700G. The GPU was excluded throughout.

### Redaction quality

The synthetic set contains 58 disclosures and 24 public examples. A partial match counts as a miss. A public example with even one detection counts as a false alarm. Times cover the native Newmean detector on short examples. The combined results include the selected Spindle rules and model categories.

| Configuration | Fully covered | False alarms | Detector median | Detector p95 |
|---|---:|---:|---:|---:|
| Rules alone | 35 / 58 | 0 / 24 | — | — |
| Nano Q4 + rules | 51 / 58 | 7 / 24 | 4.93 ms | 6.43 ms |
| Small Q4 + rules | 50 / 58 | 3 / 24 | 4.81 ms | 6.62 ms |
| Medium Q4E + rules | 50 / 58 | 8 / 24 | 7.30 ms | 9.84 ms |
| Large Q4E + rules | 51 / 58 | 5 / 24 | 7.25 ms | 9.86 ms |

Keep Nano as the bundled opt-in model. Small merits a broader trial because it triggered four fewer false alarms than Nano while losing one fully covered case. The sample is too small to settle which model is best. All four missed four personal belief disclosures and two health disclosures. Unusual spacing in project aliases also caused misses. Improve those cases before assuming a larger detector will solve them.

### Nano inference on one CPU thread

These medians cover only the forward pass on the same pretokenized data. Two independent runs each rotated all six implementations through 984 timed short inputs and twelve repetitions at each longer length. Ranges show the two run medians. The [interactive report](benchmarks/privacy-windows.html#nano) includes results at 32, 64 and 128 tokens.

| Engine | Short, 7–26 tokens | 256 tokens |
|---|---:|---:|
| Rust, optimized | 2.09–2.16 ms | 38.04–39.18 ms |
| Rust, original | 4.73–4.80 ms | 126.89–128.75 ms |
| Blood, optimized | 2.39–2.52 ms | 53.06–53.52 ms |
| Blood, original | 6.01–6.11 ms | 220.14–222.32 ms |
| Python, NumPy and SciPy | 6.39–6.47 ms | 77.24–79.76 ms |
| ONNX Runtime CPU | 3.93–3.98 ms | 44.04–44.32 ms |

The [optimized Rust kernel](../crates/spindle-nano/src/kernels.rs) was fastest at every length in both runs. Relative to the original Rust version, median speed improved 2.22–2.26× on short inputs and 3.29–3.34× at 256 tokens. The Rust and [Blood](../tools/privacy-eval/blood/README.md) prototypes matched ONNX Runtime's top label on 1,063 corpus tokens and 1,359 additional boundary-test tokens. Rust's maximum absolute logit difference was 0.00002671. Capping Rust at AVX2 or selecting the portable fallback on this same computer also preserved all 2,422 labels.

The two prototypes use 12.51 MB of expanded weights from a 2.60 MB quantized file. The forward-pass test uses a Python host to prepare the weights and inputs.

### From raw text to spans

The [lab adapter](../tools/privacy-eval/scan_bridge.c) passes UTF-8 text through the Newmean 1.7.4 tokenizer and span decoder with either native Newmean or optimized Rust inference. Both paths use the same compiled SDK and data in each run. Times include allocation and exclude loading, Spindle policy rules, cache hits and rendering. The first table uses a separate Spindle test process, so compare the two paths **within each row** below. The repeat also checked the final single-message build with batching disabled.

| Input | Run | SDK median | Rust median | Time saved | Matching spans |
|---|---:|---:|---:|---:|---:|
| 82 short messages, per message | 1 | 3.76 ms | 2.25 ms | 40% | 55 / 55 |
| 82 short messages, per message | 2 | 3.65 ms | 2.07 ms | 43% | 55 / 55 |
| 2,813 bytes, five windows | 1 | 275.70 ms | 202.04 ms | 27% | 50 / 50 |
| 2,813 bytes, five windows | 2 | 208.25 ms | 181.75 ms | 13% | 50 / 50 |

Exact agreement covers labels, sources and byte offsets. Joining messages into a paragraph changes model context. Matching the SDK does not eliminate its privacy misses. This developer experiment leaves Spindle's installed scanner unchanged and holds both model representations in memory.

### QVAC experiments

[Grid's scheduler and fused kernels](https://qvac.tether.io/blog/qvac-grid-under-the-hood) suggested batching independent work and reducing memory passes. Grid targets NVIDIA servers. The [Fabric CPU attention code](https://github.com/tetherto/qvac-fabric/blob/6b83d2277393ac288dedeaabbef0d143a05cffbf/ggml/src/ggml-cpu/ops.cpp#L10992-L11056) suggested processing queries in smaller blocks. We tested the ideas in Rust on this CPU. No Grid server was run.

* **Batching experiment.** Grouping already-tokenized messages under a 256-token limit reduced 82 forward calls to five. The median time for all messages fell from 152.46 to 127.04 ms and from 157.04 to 128.59 ms in two independent runs. These are 16.7% and 18.1% savings within the batch test. Each pass checked every output score. All 164 neighbor substitutions per run also matched. No text, attention or position indices crossed message boundaries. Each setting ran 12 passes. The test assumes a ready backlog and excludes waiting for messages.
* **Left out.** Combining residual addition with normalization and trying 32- or 64-row query blocks changed short-corpus time by about 1% or less and longer passes by about 2% or less. The two trial runs used 82 short messages and a separate set of 64, 127, 128, 255 and 256 tokens. Those changes did not justify the extra complexity.

Spindle now checks live prompts immediately and batches queued history. See the long conversation measurements above for the combined effect of inference, parallel workers, cache reuse and rule checks.

The Rust tract 0.23.12 probe needed fixed-shape copies for Nano and Small. Both matched 1,063 of 1,063 labels at 32 positions with padding masked out. Medium and Large failed to load with an unsupported INT4 type.

### Whole-message triage

Four CPU threads, Qwen2.5 0.5B Instruct Q4_K_M, same tokenized prompts and one greedy output token per case. On the first pass llama.cpp flagged 19 of 58 disclosures, QVAC Fabric 18 and Rust Candle 20. All three flagged 10 of 24 public controls. Invalid responses numbered 8, 11 and 8 respectively. No engine changed its decisions on the second pass. Median wall latency over both passes was 192 ms, 219 ms and 742 ms respectively. These results apply to the tested prompt, model and builds. This setup would miss too many disclosures, and a binary response cannot tell Spindle which characters to replace.

## Earlier SDK filter comparison

Windows x86-64, 16 logical processors, clang-cl, up to six simultaneous CPU scans. The model is [Newmean PII Nano](https://huggingface.co/newmean-ai/pii-nano) v1.1.0 Q4 with the [Rust SDK](https://docs.rs/newmean-pii/1.7.4/newmean_pii/), which links the native inference code into Spindle. The tokenizer and weights total 3,413,341 bytes. Spindle verifies them against the package's pinned checksums. The scanner runs without a GPU, a service or a network download.

The table reports **milliseconds** from an optimized, isolated build of the input filter using Spindle's filter code with synthetic message containers. Each fresh column uses a previously unseen batch after initialization. Repeat columns use the same text with the digest cache populated. Values are medians across three processes. Each process measured 21 repeats per batch.

| Profile | 1.2 KB fresh | 18 KB fresh | 147 KB fresh | 147 KB repeat | 18 KB plus one short new turn |
|---|---:|---:|---:|---:|---:|
| Off | <0.001 | <0.001 | <0.001 | <0.001 | <0.001 |
| Standard rules | 0.024 | 0.062 | 0.511 | 0.487 | 0.060 |
| All built-in rules | 0.079 | 0.288 | 2.117 | 2.049 | 0.251 |
| All rules and local model | 100.417 | 385.669 | 2646.555 | 2.209 | 12.131 |

Loading the embedded model and scanning the first short sample took about 40 ms. Rechecking an 18 KB conversation with a new short message took a median 12.1 ms with the model. Cache hits hide most of the model cost, so performance on new text matters more than repeated prompts.

The sample uses 1, 16 and 128 alternating user and assistant messages with synthetic names, addresses, SSNs and passwords. Standard rules cover passwords, tokens, private keys and SSNs. The all-rules profile adds contact, health and device patterns. The last profile adds the bundled model. These numbers measure filtering, excluding tool parsing and UI rendering.

## Custom rule overhead

These Windows x86-64 results use the optimized Rust filter in isolation. The baseline keeps default password, token and SSN protection on. The optional name and address model is off for all four profiles. Each input includes scope selection, the warning check, filtering and local alias tracking. The reply timing covers the text check. UI rendering, tool parsing, provider time, and time spent waiting for a person to review a warning are excluded.

| Custom rules | 1,232 B | 18,704 B | 149,632 B | 149,632 B p95 | 2,040 B reply |
|---|---:|---:|---:|---:|---:|
| None | 0.0025 | 0.0351 | 0.2807 | 0.2997 | 0.0062 |
| One project alias | 0.0049 | 0.0397 | 0.3125 | 0.3232 | 0.0067 |
| Four mixed rules | 0.0136 | 0.1815 | 1.4413 | 1.5408 | 0.0283 |
| Four mixed rules plus 28 phrases | 0.0177 | 0.2268 | 1.8587 | 1.9555 | 0.0336 |

All columns are in milliseconds. Each cell is the median of five process results, each with 101 warm repetitions. Columns report the median except for the marked 95th percentile. The four rules substitute a project name, redact a personal religious statement, mask a ticket ID and redact a health disclosure. Every fourth input message contains all four synthetic examples. For 149,632 bytes the four rules added 1.16 ms to the baseline, and the single alias added 0.032 ms.

The first short input after switching rule sets took 0.23 ms for one alias, 4.29 ms for four rules and 7.09 ms for 32 rules, with built-in patterns already initialized. Compiled patterns are cached per worker for the current rule set. A different set of applicable rules can incur that setup cost again.

To run this workload in the full Spindle test binary, set `SPINDLE_BENCH_PROFILE=custom` and run `cargo test --release --locked --bin spindle privacy_filter_benchmark -- --ignored --nocapture --test-threads=1`. The app also parses tool calls in the reply check. The optimized measurements above used synthetic message containers and a stub for that parser.

As an integration check, the same benchmark passed inside the unoptimized Windows app test binary. For four rules, the warm 18,704-byte input went from 1.71 to 4.01 ms and the 149,632-byte input went from 13.83 to 32.92 ms. Debug builds have significantly higher overhead.

## Streaming

In the full Windows test binary, the median time from a completed line to the public preview was 0.020 ms without filtering, 78 ms with standard rules and 106 ms with standard rules and the local model. The maxima were 0.126 ms, 94 ms and 125 ms respectively. These timings include preview batching. They exclude display rendering and network time.

The streaming test uses two synthetic fragments per line with a 20 ms interval, repeats this twelve times and waits for each completed line. The timer starts when the final fragment is ready and stops when the public preview channel receives the checked line. In real use, waiting for a newline or a sentence in a long paragraph adds time. Code and tool payloads can wait until completion.

With reply checking on, a blocking rule, a preset, a regular expression, or a phrase longer than 128 bytes or spanning lines holds the full reply until it can be checked. That wait can matter much more than the CPU times above. A short, single-line project alias still allows checked streaming.

## Reproducing the app measurements

Use the two ignored synthetic timing tests. For the accelerated Windows native implementation, set `CC=clang-cl` before building if Clang is available. MSVC also builds the scanner with a slower scalar implementation.

```text
cargo test --release --locked --bin spindle privacy_filter_benchmark privacy_stream_benchmark -- --ignored --nocapture --test-threads=1
```

First use includes lazy setup for each newly enabled feature. Different hardware, languages, system load and amounts of new history can change these results substantially. The cache is memory-only, limited to 512 detection entries, and holds hashed block identities, byte ranges and label types. It does not store matched text. Restarting, changing content or evicting entries requires another scan. Android and Linux performance was not measured.

## Evaluating a larger local model

Spindle ships only Nano. The [detector interface](../src/privacy/local.rs) separates model inference from redaction and permissions. A new detector can follow the [Nano implementation](../src/privacy/local/nano.rs) and supply its own model loader, tokenizer, input size, overlap and worker count. A runtime that already parallelizes inference can set the warm worker count to one.

Keep raw text on the device. Return categories and UTF-8 byte ranges relative to each input window. Spindle validates the ranges and applies the current settings, including on cache hits. Construct a fresh scanner when the weights, tokenizer or detection configuration change. A load failure, invalid range or inference failure must withhold the affected text. Do not retry through a hosted model.

Use the same synthetic examples to compare missed identifiers, false positives, cold scans, cached turns and streaming delay. Measure peak memory and power draw on each intended device before offering automatic selection. A larger detector can improve recognition of a supported category. Additional categories still need explicit rules or a detector trained to recognize them.
