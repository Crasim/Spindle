"""Build a portable, offline HTML report from a complete synthetic benchmark run."""
import hashlib
import json
import math
from pathlib import Path
import statistics
import sys

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LAB = ROOT/"target/privacy-lab"


def read(name):
    return json.loads((LAB/name).read_text(encoding="utf8"))


def summarize(values):
    return [round(statistics.median(values),3), round(sorted(values)[math.ceil(.95*len(values))-1],3)]


def collect():
    source=(HERE/"cases.json").read_bytes()
    cases=json.loads(source)
    n=len(cases)
    models={}
    rules=None
    for size in ("nano","small","medium","large"):
        report=read("eval-"+size+".json")
        rows=report.pop("rows")
        assert len(rows)==n and all(x["id"]==i and cases[i][0]==x["group"] for i,x in enumerate(rows))
        baseline=[x["rules"] for x in rows]
        assert rules is None or rules==baseline
        rules=baseline
        for k in ["native","combined"]:
            report[k]=[x[k] for x in rows]
        models[size]=report
    engines={}
    ids=read("token-ids.json")
    inputs=[len(t) for t in ids["questions"]]
    assert len(inputs)==n
    for name in ("llama","fabric","candle"):
        entry=read("engine-"+name+".json")
        rows=entry.pop("rows")
        assert entry.get("prompt_sha",ids["prompt_sha"])==ids["prompt_sha"]
        assert len(rows)%n==0 and len(rows)>0
        assert all(row["id"]==i%n and row["tokens"]==inputs[i%n] for i,row in enumerate(rows))
        entry["wall_ms"]=summarize([row["wall_ms"] for row in rows])
        entry["compute_ms"]=summarize([row["compute_ms"] for row in rows])
        entry["labels"]=[row["label"] for row in rows[:n]]
        entry["repeats"]=len(rows)//n
        entry["disagreement"]=sum(row["label"]!=rows[i%n]["label"] for i,row in enumerate(rows))
        engines[name]=entry
    kernels=read("nano-comparison.json")
    assert kernels["case_hash"]==hashlib.sha256(source).hexdigest()
    assert all(k=="ort" or r["parity"]["cases"]==n for k,r in kernels["short"].items())
    repeat=None
    if (LAB/"nano-repeat.json").exists():
        repeat=read("nano-repeat.json")
        for key in ("case_hash","library_sha256","versions","loops","stress"):
            assert repeat[key]==kernels[key], "Repeat differs from the primary run, rerun both"
    scans=read("scans.json")
    batch=read("batch.json")
    assert scans["case_hash"]==batch["case_hash"]==kernels["case_hash"]
    assert scans["library_sha256"]["rust"]==batch["library_sha256"]["rust_nano"]==kernels["library_sha256"]["rust"]
    assert scans["short"]["samples"]==batch["cases"]==n
    scan_repeat=read("scan-again.json") if (LAB/"scan-again.json").exists() else None
    batch_first=read("batch-first.json") if (LAB/"batch-first.json").exists() else None
    if scan_repeat:
        assert scan_repeat["case_hash"]==scans["case_hash"]
        assert scan_repeat["library_sha256"]["rust"]==scans["library_sha256"]["rust"]
    if batch_first:
        for key in ("case_hash","library_sha256","passes","neighbor_checks"):
            assert batch_first[key]==batch[key]
    history_file = ROOT/"target/privacy/long-history.json"
    history = json.loads(history_file.read_text(encoding="utf8")) if history_file.is_file() else []
    return dict(cases=cases,case_hash=hashlib.sha256(source).hexdigest(),models=models,rules=rules,history=history,
                engines=engines,kernels=kernels,repeat=repeat,tract=read("tract.json"),
                scans=scans,scan_repeat=scan_repeat,batch=batch,batch_first=batch_first)


if __name__=="__main__":
    dest=Path(sys.argv[1]) if len(sys.argv)>1 else LAB/"report.html"
    data=collect()
    page=(HERE/"report.html.in").read_text(encoding="utf8")
    payload=json.dumps(data,separators=(",",":")).replace("<",r"\u003c")
    dest.write_text(page.replace("__RECORDS__",payload), encoding="utf8")
    print(dest)
