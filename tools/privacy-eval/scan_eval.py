"""Time the Newmean 1.7.4 tokenizer, inference and span decoder as a unit. Lab only."""
import argparse
import ctypes as C
import hashlib
import json
from pathlib import Path
from time import perf_counter_ns

from blood_eval import HERE, LAB, checked, pack, stats


class Span(C.Structure):
    _fields_ = [(name, C.c_size_t) for name in
                ("start", "end", "cp_start", "cp_end", "u16_start", "u16_end")] + [
        ("label", C.c_int), ("label_name", C.c_char_p), ("source", C.c_int)]


class State(C.Structure):
    _fields_ = [("forward", C.c_void_p), ("weights", C.c_void_p), ("count", C.c_size_t),
                ("offsets", C.c_void_p), ("windows", C.c_size_t)]


def dll():
    lib = C.CDLL(str(LAB/"scan_bridge.dll"))
    lib.pii_model_load.argtypes = [C.c_char_p, C.c_size_t]*3
    lib.pii_model_load.restype = C.c_void_p
    lib.lab_detect.argtypes = [C.c_void_p, C.c_char_p, C.c_size_t, C.POINTER(State),
                               C.POINTER(C.POINTER(Span)), C.POINTER(C.c_size_t)]
    lib.lab_detect.restype = C.c_int
    lib.pii_spans_free.argtypes = [C.POINTER(Span)]
    lib.pii_model_free.argtypes = [C.c_void_p]
    lib.pii_spans_free.restype = lib.pii_model_free.restype = None
    return lib


def detect(lib, model, state, text):
    spans = C.POINTER(Span)()
    count = C.c_size_t()
    start = perf_counter_ns()
    code = lib.lab_detect(model, text, len(text), C.byref(state), C.byref(spans), C.byref(count))
    ms = (perf_counter_ns()-start)/1e6
    if code or state.windows == 0:
        raise RuntimeError(f"Scan failed ({code}, {state.windows} windows)")
    try:
        labels = [(s.start, s.end, s.label, s.source) for s in spans[:count.value]] if count.value else []
        return (state.windows, labels), ms
    finally:
        lib.pii_spans_free(spans)


def measure(lib, model, paths, samples, loops):
    reference = [detect(lib, model, paths["sdk"], text)[0] for text in samples]
    times = {k: [] for k in paths}
    names = list(paths)
    for run in range(-1, loops):
        for i, text in enumerate(samples):
            offset = (i+run) % len(names)
            for k in names[offset:]+names[:offset]:
                result, ms = detect(lib, model, paths[k], text)
                if result != reference[i]:
                    raise ValueError(f"{k} changed predicted spans on case {i}, pass {run}")
                if run >= 0:
                    times[k].append(ms)
    return dict(samples=len(samples), bytes=sum(map(len, samples)), repeats=loops,
                spans=sum(len(r[1]) for r in reference), windows=sum(r[0] for r in reference),
                timings={k: stats(ts) for k, ts in times.items()})


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--candidate", type=Path, help="additional trusted Rust variant")
    parser.add_argument("--output", type=Path, default=LAB/"scans.json")
    parser.add_argument("--smoke", action="store_true", help="validate first three inputs without saving")
    args = parser.parse_args()
    lib = dll()
    blob = checked("model_q4.onnx", "24b87d9933a0cbdb42b201b44488ad297f3d7fda000731c6683913d8e9af1360")
    tok = checked("tokenizer.web.json", "11838f41d00124e43170c8f4e6d025ac5ea301ffee40bc0508b1a412c4fbf11d")
    weights, offsets = pack(blob)
    libraries = {"rust": LAB/"rust_nano.dll"}
    if args.candidate:
        libraries["candidate"] = args.candidate
    # Keep libraries, expanded weights and offsets alive through all native calls.
    loaded = {name: C.CDLL(str(path.resolve())) for name, path in libraries.items()}
    calls = {"sdk": None, **{k: C.cast(d.spindle_nano, C.c_void_p) for k,d in loaded.items()}}
    states = {k: State(f, weights.ctypes.data, weights.size, offsets.ctypes.data, 0) for k,f in calls.items()}
    err = C.create_string_buffer(512)
    model = lib.pii_model_load(blob, len(blob), tok, len(tok), err, len(err))
    if not model:
        raise ValueError(err.value)
    try:
        raw = (HERE/"cases.json").read_bytes()
        texts = [s.replace("[[", "").replace("]]", "").encode() for _,s in json.loads(raw)]
        if args.smoke:
            print(measure(lib, model, states, texts[:3], 1))
            return
        output = {"case_hash": hashlib.sha256(raw).hexdigest(),
                  "library_sha256": {k:hashlib.sha256(v.read_bytes()).hexdigest() for k,v in libraries.items()}}
        for key, inputs, loops in (("short", texts, 6), ("paragraph", [b"\n".join(texts)], 12)):
            output[key] = measure(lib, model, states, inputs, loops)
            print(key, output[key], flush=True)
        args.output.write_text(json.dumps(output, indent=2)+"\n", encoding="utf8")
    finally:
        lib.pii_model_free(model)


if __name__ == "__main__":
    main()
