# Local privacy evaluation

[Open the interactive Windows results](../../docs/benchmarks/privacy-windows.html) in a browser. The page works offline. The filters expose each miss, partial match and false alarm. Select an input length and run in section 3 to compare both versions of Rust and Blood with NumPy and ONNX Runtime.

This is a developer lab. All inputs come from [synthetic fixtures](cases.json). Do not put private prompts in this file. The report includes the complete examples. There are no changes to Spindle's default scanner or shipping inference dependencies.

## What is measured

* **Text redaction.** [Spindle's evaluation](../../src/privacy/local/evaluation.rs) removes the double brackets from each fixture before scanning. It scores a hit only if the union of detected ranges covers every marked byte. A single flag on any of the 24 unmarked controls counts as a false alarm. Over-redaction within a sensitive message is not penalized. The model-only view accepts every SDK label. The combined view uses Spindle's selected categories and rules, including a Night Heron alias, OPS ticket pattern and the health and personal faith presets. The numbers quantify detector coverage, not compliance or generalization to real user traffic.
* **Inference parity.** [Blood](blood/README.md), [Rust](rust_nano.rs), [NumPy](numpy_nano.py) and ONNX Runtime run Nano on identical unpadded token IDs. Native builds expand the same quantized weights once. See [the comparison driver](compare_nano.py) for the warmup, order rotation and output checks. The separate [tract](https://github.com/sonos/tract) probe tests the original graph and a 32-position copy against the original ONNX Runtime graph. The copy replaces symbolic batch/length dimensions with 1 and 32 and clears inferred shape hints. Its weights are unchanged. Timings with padding use different workloads from the unpadded comparison.
* **Whole-message triage.** [Qwen2.5 0.5B Instruct Q4_K_M](https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF) receives a single fixed question per example. [llama.cpp](https://github.com/ggml-org/llama.cpp) tokenizes once for all three runtimes. Each backend generates one greedy token with four CPU threads. Invalid answers are errors. A positive flag cannot identify a replacement span. Comparisons include local HTTP or process-pipe overhead and two warmup prompts per backend. Only the first pass contributes decisions to the table. Both passes contribute timing. The report records repeat disagreements.
* All timings come from one Windows x64 Ryzen 7 8700G. ONNX Runtime used CPUExecutionProvider, single-threaded. No GPU execution or network model endpoints were tested. Kernel throughput, detector latency including tokenization, and application filtering time answer different questions.

## Rust CPU implementation

The [optimized Rust code](../../crates/spindle-nano/src/kernels.rs) reuses 16 output weights across eight rows on AVX-512 and six on AVX2 with FMA. The generic path uses four rows. Partial tiles use smaller groups. The same routine computes both attention products after packing one head at a time into the idle feed-forward buffer. Padding is excluded from the softmax. The GELU approximation follows the Blood experiment. The x86-64 kernels check CPU features before using vector loads, stores and fused multiply-adds within 16-float tiles. The portable fallback uses checked slices. The [embedded engine](../../crates/spindle-nano/src/lib.rs) and laboratory ABI share the same arithmetic.

### Full context and concurrent prompts

Run the [long conversation benchmark](../../src/privacy/local/long_history.rs) on synthetic data. It compares the serial SDK path above the old 512-block threshold, separate parallel Rust calls and batched Rust. The test also times a separate prompt while scanning history and checks every filtered message. It uses the bundled Nano assets. No Python or server is required.

```powershell
$env:CC = "clang-cl"  # Windows with Clang available
New-Item -ItemType Directory -Force target/privacy | Out-Null
$env:SPINDLE_HISTORY_REPORT = "$PWD/target/privacy/long-history.json"
cargo test --locked -p spindle-nano
cargo test --locked --release --bin spindle privacy_long_history_benchmark -- --ignored --nocapture --test-threads=1
```

Running `report.py` with the other benchmark inputs includes that JSON in the offline report. Check `differences` and the test exit status before interpreting timings.

The original [Rust implementation](baseline/rust_cpu.rs) is available with `--cfg nano_reference`. Both builds share [one host interface](rust_nano.rs). The original benchmark uses `-C target-cpu=native`. The optimized one selects instructions at runtime. To test with fewer CPU features on x86-64, add either `--cfg nano_avx2_only` or `--cfg nano_portable` to the optimized build command. These settings never enable instructions the host lacks.

Run the arithmetic regression tests without model downloads or Python using Rust 1.98.1 as follows.

```powershell
New-Item -ItemType Directory -Force target/privacy-lab | Out-Null
rustc --edition=2024 --test -O tools/privacy-eval/rust_nano.rs -o target/privacy-lab/test_nano.exe
if ($LASTEXITCODE) { throw 'Rust test build failed' }
& .\target\privacy-lab\test_nano.exe
```

## Reproduce from the repository root

Use Python 3.11 with numpy 2.2.6, scipy 1.16.3, onnx 1.17.0, onnxruntime 1.26.0, tokenizers 0.22.1 and psutil. The probes require a Rust toolchain and the normal Windows Spindle build prerequisites. All output goes to the ignored `target/privacy-lab` directory. Only the explicit fetch step downloads model files. It checks pinned SHA-256 values. Omit `--qwen` to skip the 491 MB GGUF if running the redaction tests alone.

```powershell
python -B tools/privacy-eval/fetch.py --qwen
$env:CC = 'clang-cl'
$build = cargo test --locked --bin spindle --no-run --message-format=json-render-diagnostics
if ($LASTEXITCODE) { throw 'Spindle build failed' }
$exe = $build | ForEach-Object { $_ | ConvertFrom-Json } | Where-Object executable | Select-Object -ExpandProperty executable -Last 1
python -B tools/privacy-eval/newmean.py $exe
```

The [Newmean SDK](https://docs.rs/newmean-pii/1.7.4/newmean_pii/) uses optimized native inference in the debug test binary. Each tier starts in its own process. The short times cover 246 SDK detection calls. Batch times cover the parallel scanner on eight synthetic messages followed by nine cache lookups. Peak memory includes the whole test process.

Run the [Blood, Rust and Python steps](blood/README.md) before the next comparisons. Use the same optimized Rust DLL across all experiments so the report can verify its digest.

### Raw text and independent messages

The [scan adapter](scan_bridge.c) builds Newmean 1.7.4 from the vendored SDK source in a disposable lab library. It routes only the 256-token forward call through Rust, leaving tokenizer, thresholds, window merging and span decoding identical. The [driver](scan_eval.py) compares every window count, span byte range, source and label with native Newmean. It times the call from input bytes to output spans, including scratch allocation. Loading, Python unpacking of weights, application rules, cache lookup and copying the result to Python fall outside the timer. The SDK retains its compressed model and the adapter also holds the expanded Rust weights. This arrangement measures latency only.

The [batch experiment](batch_eval.py) uses a separate Rust entry point compiled with `--cfg nano_batch`. One batch contains at most 256 tokens, including boundaries. Position indices restart and attention is computed independently for each message. It tests every score against separate execution, including sequences that exactly fill a batch and changes to both neighbors. Inputs are already available, so this measurement excludes waiting, tokenization and forming the batch. Do not hold a live prompt to fill a batch.

```powershell
$lab = "$PWD\target\privacy-lab"
$core = (Resolve-Path "crates/newmean-pii/native-core").Path
$src = 'engine','onnx','tokenizer','util','sha256','models','lists' | ForEach-Object { "$core\src\$_.c" }
clang.exe -O3 -std=c11 -ffp-contract=off -DPII_BUILD_SHARED -I"$core" -I"$core\src" -shared tools/privacy-eval/scan_bridge.c $src -o "$lab\scan_bridge.dll"
if ($LASTEXITCODE) { throw 'Scan adapter build failed' }
python -B tools/privacy-eval/scan_eval.py
python -B tools/privacy-eval/scan_eval.py --output "$lab\scan-again.json"
rustc --edition=2024 --crate-type=cdylib -C opt-level=3 --cfg nano_batch tools/privacy-eval/rust_nano.rs -o "$lab\rust_batch.dll"
if ($LASTEXITCODE) { throw 'Batch build failed' }
python -B tools/privacy-eval/batch_eval.py
Copy-Item -LiteralPath "$lab\batch.json" -Destination "$lab\batch-first.json"
python -B tools/privacy-eval/batch_eval.py
```

### Other runtimes

The lab manifest pins tract 0.23.12 and [Candle](https://github.com/huggingface/candle) 0.11.1. Keep the target and compiler flags below scoped to the lab.

```powershell
$lab = "$PWD\target\privacy-lab"
$env:CARGO_TARGET_DIR = "$lab\rust"
$env:RUSTFLAGS = '-C target-cpu=native'
cargo build --locked --release --jobs 4 --manifest-path tools/privacy-eval/Cargo.toml --features candle,tract
python -B tools/privacy-eval/tract_eval.py
```

The GGUF test uses llama-server build 9002 (`457e2288c`) on PATH and the standalone server from [QVAC Fabric at the tested revision](https://github.com/tetherto/qvac-fabric/tree/6b83d2277393ac288dedeaabbef0d143a05cffbf). Place that source tree at `target/privacy-lab/fabric-source`. In a Visual Studio x64 developer shell with CMake and Ninja run the following.

```powershell
cmake -G Ninja -S "$lab\fabric-source" -B "$lab\fabric-build" -DCMAKE_BUILD_TYPE=Release -DCMAKE_TRY_COMPILE_CONFIGURATION=Release -DCMAKE_MSVC_DEBUG_INFORMATION_FORMAT=Embedded -DGGML_NATIVE=ON -DGGML_VULKAN=OFF -DGGML_CUDA=OFF -DLLAMA_OPENSSL=OFF -DLLAMA_CURL=OFF -DLLAMA_BUILD_TESTS=OFF -DLLAMA_BUILD_EXAMPLES=OFF -DLLAMA_BUILD_TOOLS=ON -DLLAMA_BUILD_SERVER=ON -DLLAMA_BUILD_UI=OFF -DLLAMA_USE_PREBUILT_UI=OFF -DLLAMA_CONNECT=OFF -DGGML_CCACHE=OFF
cmake --build "$lab\fabric-build" --parallel 5 --target llama-server
python -B tools/privacy-eval/engines.py
python -B tools/privacy-eval/report.py
```

The two servers use transient loopback ports and are stopped by the runner. The resulting `target/privacy-lab/report.html` is self-contained. To intentionally refresh the checked-in snapshot, pass `docs/benchmarks/privacy-windows.html` to `report.py` after all experiments. Keep each set of results from the same fixtures and prompt.
