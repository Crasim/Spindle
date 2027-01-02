"""Interleave the same unpadded Nano sequences across CPU engines, checking each call."""
import argparse
import hashlib
import json
from pathlib import Path
from time import perf_counter_ns

# Import first so all libraries see the single-thread environment settings.
from blood_eval import (HERE, LAB, Native, checked, inputs, np, ort_session,
                        ort, parity, prepare_reference, stats)
from numpy_nano import NumpyNano
import scipy


def stress(sequences, lengths):
    # Reuse only synthetic content tokens, preserving a single pair of boundaries.
    stream = [t for ids in sequences for t in ids[1:-1]]
    bos, eos = sequences[0][0], sequences[0][-1]
    for n in lengths:
        yield [bos, *stream[:n-2], eos] if n > 1 else [bos]


def measure(builders, sequences, loops):
    calls = {k: [build(s) for s in sequences] for k, build in builders.items()}
    ref = [f().copy() for f in calls["ort"]]
    n = len(ref)
    results = {}
    for k, group in calls.items():
        if k != "ort":
            p = parity([(f, lambda r=r: r) for f, r in zip(group, ref, strict=True)])
            if p["argmax_differences"] or not p["max_abs_error"] < 0.002:
                raise ValueError(f"{k} failed parity on lengths {list(map(len,sequences))}: {p}")
            results[k] = {"parity": p}
        else:
            results[k] = {}
    times = {k: [] for k in calls}
    keys = list(calls)
    for repeat in range(loops):
        for i, expected in enumerate(ref):
            # Over a multiple of len(keys) repeats each engine goes first equally often.
            start = (i + repeat) % len(keys)
            for k in keys[start:] + keys[:start]:
                forward = calls[k][i]
                t0 = perf_counter_ns()
                output = forward()
                times[k].append((perf_counter_ns() - t0) / 1e6)
                # Test scratch-buffer reuse without charging validation to the engine.
                if (not np.max(np.abs(output - expected)) < 0.002 or
                        not np.array_equal(output.argmax(-1), expected.argmax(-1))):
                    raise ValueError(f"{k} changed predictions on repeat {repeat} row {i}")
    if loops:
        for k, values in times.items():
            results[k].update(stats(values), n=n * loops, ms_per_pass=sum(values)/loops)
    return results


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--baseline", type=Path, help="trusted previous Blood DLL for same-run A/B")
    cli.add_argument("--blood", type=Path, default=LAB/"nano-blood.dll")
    cli.add_argument("--rust", type=Path, default=LAB/"rust_nano.dll")
    cli.add_argument("--rust-baseline", type=Path, help="trusted original Rust library built with --cfg nano_reference")
    cli.add_argument("--loops", type=int, default=5)
    cli.add_argument("--output", type=Path, default=LAB/"nano-comparison.json")
    args = cli.parse_args()
    if args.loops < 1:
        cli.error("--loops must be positive")
    model = checked("model_q4.onnx", "24b87d9933a0cbdb42b201b44488ad297f3d7fda000731c6683913d8e9af1360")
    paths = {"blood": args.blood, "rust": args.rust}
    if args.rust_baseline:
        if args.rust_baseline.samefile(args.rust):
            cli.error("Select two different Rust builds")
        paths["rust_before"] = args.rust_baseline
    if args.baseline:
        if args.baseline.samefile(args.blood):
            cli.error("Select two different Blood builds")
        paths["before"] = args.baseline
    builders = {k: Native(path, model, "rust" if k.startswith("rust") else "blood").prepare
                for k, path in paths.items()}
    ref = ort_session(model)
    builders.update(numpy=NumpyNano(model).prepare, ort=lambda ids: prepare_reference(ref, ids))
    seq = list(inputs())
    data = {
        "versions": {"numpy": np.__version__, "scipy": scipy.__version__, "onnxruntime": ort.__version__},
        "library_sha256": {k: hashlib.sha256(path.read_bytes()).hexdigest() for k, path in paths.items()},
        "case_hash": hashlib.sha256((HERE/"cases.json").read_bytes()).hexdigest(),
        "loops": args.loops,
    }
    lengths = [*range(1, 18), 23, 31, 32, 33, 63, 64, 65, 127, 128, 129, 255, 256]
    data["stress"] = {"lengths": lengths, "results": measure(builders, list(stress(seq, lengths)), 0)}
    data["short"] = measure(builders, seq, args.loops)
    for name, r in data["short"].items():
        print(name, r["median_ms"], r["p95_ms"], round(r["ms_per_pass"], 2), flush=True)
    data["lengths"] = {}
    for ids in stress(seq, [32, 64, 128, 256]):
        rows = measure(builders, [ids], args.loops)
        data["lengths"][len(ids)] = rows
        print(len(ids), {k: round(v["median_ms"], 2) for k,v in rows.items()}, flush=True)
    args.output.write_text(json.dumps(data, indent=2) + "\n", encoding="utf8")


if __name__ == "__main__":
    main()
