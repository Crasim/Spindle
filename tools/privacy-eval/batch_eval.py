"""Compare processing already-available synthetic history in independent Nano batches."""
import hashlib
import json
from time import perf_counter_ns

from blood_eval import (HERE, LAB, Native, checked, inputs, np, ort_session,
                        prepare_reference, stats)


def groups(rows, cap):
    group, size = [], 0
    for i, ids in enumerate(rows):
        if group and (len(group) == cap or size + len(ids) > 256):
            yield group
            group, size = [], 0
        group.append(i)
        size += len(ids)
    if group:
        yield group


def main():
    blob = checked("model_q4.onnx", "24b87d9933a0cbdb42b201b44488ad297f3d7fda000731c6683913d8e9af1360")
    one = Native(LAB/"rust_nano.dll", blob, "rust")
    many = Native(LAB/"rust_batch.dll", blob, "rust_batch")
    ref = ort_session(blob)
    sequences = list(inputs())
    expected = [one.prepare(s)().copy() for s in sequences]
    for ids, r in zip(sequences, expected, strict=True):
        baseline = prepare_reference(ref, ids)()
        if (not np.max(np.abs(r-baseline)) < 0.002 or
                not np.array_equal(r.argmax(-1), baseline.argmax(-1))):
            raise ValueError("Single-message Rust disagreed with ONNX Runtime")
    # Each probe occurs alone and between different neighbors, including an
    # exact 256-token group. Compare every logit, including the edges.
    for ids, r in zip(sequences, expected, strict=True):
        for first, last in ((sequences[-1], sequences[0]), ([0], [2]*(255-len(ids)))):
            full = many.prepare([first, ids, last])()
            if not np.array_equal(full[len(first):len(first)+len(ids)], r):
                raise ValueError("Batch neighbor changed a prediction")

    work = {}
    for cap in (1, 2, 4, 8, 16, 256):
        todo = []
        for indices in groups(sequences, cap):
            part = [sequences[i] for i in indices]
            f = one.prepare(part[0]) if cap == 1 else many.prepare(part)
            todo.append((f, np.concatenate([expected[i] for i in indices])))
        work[cap] = todo

    durations = {cap: [] for cap in work}
    caps = list(work)
    repeats = len(caps)*2
    for repeat in range(-1, repeats):
        start = repeat % len(caps)
        for cap in caps[start:]+caps[:start]:
            elapsed = 0
            for forward, correct in work[cap]:
                t = perf_counter_ns()
                result = forward()
                elapsed += perf_counter_ns() - t
                if not np.array_equal(result, correct):
                    raise ValueError(f"Batch size {cap} changed a prediction")
            if repeat >= 0:
                durations[cap].append(elapsed/1e6)

    data = {
        "case_hash": hashlib.sha256((HERE/"cases.json").read_bytes()).hexdigest(),
        "library_sha256": {k:hashlib.sha256((LAB/(k+".dll")).read_bytes()).hexdigest()
                           for k in ("rust_nano", "rust_batch")},
        "tokens": sum(map(len, sequences)), "cases": len(sequences), "passes": repeats,
        "neighbor_checks": 2*len(sequences),
        "results": {k:dict(stats(durations[k]), calls=len(v)) for k,v in work.items()}
    }
    print(json.dumps(data, indent=2))
    (LAB/"batch.json").write_text(json.dumps(data, indent=2)+"\n", encoding="utf8")


if __name__ == "__main__":
    main()
