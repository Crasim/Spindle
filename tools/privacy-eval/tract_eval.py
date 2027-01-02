"""Try the original ONNX graphs, then a fixed-length copy without changing weights."""
import json
from pathlib import Path
import subprocess
from time import perf_counter
from blood_eval import inputs, ort_session, stats
import numpy as np
import onnx

ROOT = Path(__file__).resolve().parents[2]
LAB = ROOT / "target/privacy-lab"
EXE = LAB / "rust/release/tract-probe.exe"


def check(path, sequences, ref):
    text = "".join(json.dumps(ids)+"\n" for ids in sequences)*3
    p = subprocess.run([EXE, path], input=text, capture_output=True, text=True, timeout=180)
    if p.returncode:
        print(path.name, p.returncode, p.stderr[:350], flush=True)
        message = p.stderr.strip() or f"Process exited with {p.returncode}"
        return {"ok":False,"exit":p.returncode,"error":message.splitlines()[0][:120]}
    rows = [json.loads(line) for line in p.stdout.splitlines()]
    assert len(rows)==len(sequences)*3
    disagreements = 0
    total = 0
    max_abs = 0
    times = []
    for i,row in enumerate(rows):
        ids = sequences[i%len(sequences)]
        n = len(ids)
        feed={"input_ids":np.array([ids+[1]*(32-n)],np.int64),
              "attention_mask":np.array([[1]*n+[0]*(32-n)],np.int64)}
        start=perf_counter()
        correct=ref.run(None,feed)[0][0,:n]
        times.append((perf_counter()-start)*1000.)
        actual=np.array(row["logits"],np.float32).reshape(n,27)
        assert np.isfinite(correct).all() and np.isfinite(actual).all()
        max_abs=max(max_abs,float(np.max(np.abs(actual-correct))))
        diff = int(np.count_nonzero(actual.argmax(-1)!=correct.argmax(-1)))
        if i<len(sequences):
            disagreements+=diff
            total+=n
        elif diff:
            raise ValueError(f"{path.name} disagreed on repeat {i//len(sequences)}")
    result=dict(ok=True,tokens=total,disagreements=disagreements,max_abs=max_abs,
                tract=stats([r["ms"] for r in rows[len(sequences):]]),
                ort=stats(times[len(sequences):]))
    print(path.name,result,flush=True)
    return result


def main():
    report = {}
    sequences=list(inputs())
    assert max(map(len,sequences))<=32
    for name in ("nano", "small", "medium", "large"):
        original = ROOT/"assets/privacy/model_q4.onnx" if name=="nano" else LAB/f"{name}.onnx"
        fixed = LAB/f"probe-{name}-1x32.onnx"
        model = onnx.load(original)
        graph = model.graph
        # Remove stale inferred shapes and set the public input/output dimensions.
        del graph.value_info[:]
        for value in [*graph.input, *graph.output]:
            for dim in value.type.tensor_type.shape.dim:
                if dim.dim_param in ("b", "n"):
                    dim.dim_value = 1 if dim.dim_param=="b" else 32
        onnx.save(model, fixed)
        # Always compare with the original graph, even for a fixed-shape candidate.
        ref = ort_session(original.read_bytes())
        report[name] = {"original":check(original,sequences,ref), "fixed":check(fixed,sequences,ref)}
    (LAB/"tract.json").write_text(json.dumps(report, indent=2))
    loaded = [r for row in report.values() for r in row.values() if r["ok"]]
    return 0 if loaded and all(not r["disagreements"] and r["max_abs"] < 0.002 for r in loaded) else 1


if __name__=="__main__":
    raise SystemExit(main())
