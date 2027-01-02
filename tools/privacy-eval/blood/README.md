# Blood engine experiment

This standalone CPU prototype runs the forward pass of the exact Newmean PII Nano v1.1.0 Q4 asset embedded in Spindle. It leaves the shipped executable and all user settings unchanged. The harness reads only the bundled model, tokenizer and synthetic test cases. It performs no downloads.

## Observed correctness

On Windows x86-64, optimized Blood 0.0.30 matched the top label of single-thread ONNX Runtime 1.26.0 for **1,063 of 1,063 tokens** in 82 synthetic examples. Each input contained 7–26 tokens including sentence boundaries, with no padding. Mean absolute logit error was 0.00000190, p99 was 0.00000834 and maximum was 0.00003052. It also matched 1,359 of 1,359 tokens across 29 additional lengths from 1 to 256. These numbers measure arithmetic agreement. Both engines can make identical privacy mistakes.

The runner rebuilds the tokenizer from the bundled vocabulary, scores, precompiled character map and special tokens. It applies whitespace splitting and metaspace, then adds the beginning and end IDs. An independent check against the C tokenizer in newmean-pii 1.7.4 produced exactly the same IDs for all 82 examples. The fixture's double brackets are removed before tokenization.

## What changed

The [original Blood kernel](../baseline/kernels.blood) and [original Rust reference](../baseline/rust_cpu.rs) both accumulate 16 output channels per input row. The [NumPy reference](../numpy_nano.py) uses blocked BLAS matrix multiplication, combines the query, key and value projections and batches attention by head. Blood keeps the existing packed layout and borrows the reuse across rows without materializing a full attention matrix.

* One load of 16 weights now feeds eight input rows through fused multiply-add operations. Four-row tiles handle the remainder. Inactive rows repeat a valid input and write back the same result. We tested 4, 6 and 8 rows plus tail variants.
* Each head keeps its query and weighted values in four eight-lane vectors. A shared reciprocal normalizes the row.
* Rust's scalar approximation for the GELU activation was slower here. Blood instead evaluates a polynomial approximation of the complementary error function in eight lanes. This changes rounding and slightly increases the largest observed logit error, from 0.00002968 to 0.00003052.

See [the interactive benchmark](../../../docs/benchmarks/privacy-windows.html#nano) for the six-way comparison by length. All runs are CPU-only. NumPy uses OpenBLAS with SciPy's erf, while the Python ONNX Runtime binding executes the original quantized graph.

## Build and run

Use the [official Windows x86-64 Blood 0.0.30 release](https://github.com/anomalyco/blood/releases/tag/v0.0.30) extracted under `target/privacy-lab/blood`. The Windows ZIP's published SHA-256 was `cd2afe5aeeb4a63d72cf7800b27bb349a99b069ddbae7592852778dbf9fddbec`. The build uses Clang and lld-link on PATH. From the repository root in PowerShell, with the Python dependencies already installed (tested with Python 3.11, numpy 2.2.6, onnx 1.17.0, onnxruntime 1.26.0 and tokenizers 0.22.1) run the following.

```powershell
$lab = "$PWD\target\privacy-lab"
$env:Path = "$lab\blood\bin;$env:Path"
$env:BLOOD_CACHE_DIR = "$env:TEMP\spindle-lab-blood-0030"
$env:BLOOD_STD_STORE = "$lab\blood\share\blood\std-store"
$env:BLOOD_TOOLCHAIN = 'local'
$env:BLOOD_CPU = 'native'
$env:BLOOD_JOBS = '3'
$env:BLOOD_CC = (Get-Command clang.exe).Source
foreach ($variant in 'baseline', 'blood') {
    $name = if ($variant -eq 'blood') { 'nano-blood' } else { 'nano-before' }
    Push-Location "tools/privacy-eval/$variant"
    try {
        blood.exe build scanner --emit cdylib --offline --release -o "$lab\$name.dll" --emit-header "$lab\$name.h"
        if ($LASTEXITCODE) { throw 'Blood build failed' }
    } finally {
        Pop-Location
    }
}
rustc --edition=2024 --crate-type=cdylib -C opt-level=3 -C target-cpu=native --cfg nano_reference tools/privacy-eval/rust_nano.rs -o "$lab\rust_reference.dll"
if ($LASTEXITCODE) { throw 'Rust reference build failed' }
rustc --edition=2024 --crate-type=cdylib -C opt-level=3 tools/privacy-eval/rust_nano.rs -o "$lab\rust_nano.dll"
if ($LASTEXITCODE) { throw 'Rust build failed' }
$env:PYTHONPATH = "$lab\python;$env:PYTHONPATH"
python -B tools/privacy-eval/compare_nano.py --baseline "$lab\nano-before.dll" --rust-baseline "$lab\rust_reference.dll" --loops 12
python -B tools/privacy-eval/compare_nano.py --baseline "$lab\nano-before.dll" --rust-baseline "$lab\rust_reference.dll" --loops 12 --output "$lab\nano-repeat.json"
```

The comparison needs SciPy 1.16.3 and writes `target/privacy-lab/nano-comparison.json` and `nano-repeat.json`. It rotates execution order over twelve repetitions. For a quick two-engine check without SciPy use `python -B tools/privacy-eval/blood_eval.py --engine blood --loops 5`. That runner also supports `--engine rust`, `--dll PATH` and validation only by omitting `--loops`. The harness accepts only the pinned model and tokenizer digests. Only run trusted libraries. A native build may use CPU instructions that other devices lack.

## What the comparison includes

- Python reads the frozen ONNX tensors, expands 4-bit weight blocks to contiguous FP32 tiles and combines the two constant position and token-type tables once. It prepares unpadded IDs, buffer pointers and scratch arrays before measurement.
- A single call to `spindle_nano` performs the embedding lookup, projection, layer normalization, four shared transformer passes with 12-head attention, residual additions, GELU feed-forward blocks, and the final classifier. Blood uses 8-lane SIMD for the dense projections. Output rows are padded to 32 floats for tiling. Only the first 27 columns are real label logits.
- Validation checks all logits for finiteness and requires both exact argmax agreement and maximum absolute error below 0.002. Validation also warms the engines. Timed runs rotate their order and include the host call and output handling. The APIs allocate differently. The Blood runner reuses caller-owned buffers. ONNX Runtime returns an output array per call.
- The JSON report gives median and p95 latency per short case and average time per whole corpus pass. These measurements exclude model loading, preprocessing, tokenization, span merging, masking, caching and application UI. Timing results should be compared within a run on an idle machine.
- The prepacked FP32 weights occupy 12,508,544 bytes plus offsets and scratch space. The original model file occupies 2,602,752 bytes. Deployment would require a native weight loader, tokenizer, validated span decoding, pooling and integration with Spindle's disclosure policy. This prototype accepts one unpadded Nano sequence at a time, up to 256 tokens. It is specific to these weights and architecture.

The bundled weights and SDK attribution are documented in [the privacy asset notice](../../../assets/privacy/NOTICE).
