"""Synthetic PII Nano forward-pass parity and timing. No models are downloaded."""
import argparse
import base64
import ctypes as C
import hashlib
import json
import os
from pathlib import Path
from time import perf_counter_ns

for key in ("OMP_NUM_THREADS", "OPENBLAS_NUM_THREADS", "MKL_NUM_THREADS"):
    os.environ[key] = "1"
os.environ["TOKENIZERS_PARALLELISM"] = "false"

import numpy as np
import onnx
from onnx import numpy_helper
import onnxruntime as ort
import tokenizers

HERE = Path(__file__).resolve().parent
ROOT = HERE.parents[1]
LAB = ROOT / "target" / "privacy-lab"
ASSETS = ROOT / "assets" / "privacy"


def checked(name, digest):
    blob = (ASSETS / name).read_bytes()
    if hashlib.sha256(blob).hexdigest() != digest:
        raise ValueError(f"{name} is not the tested Newmean Nano v1.1.0 asset")
    return blob


def inputs():
    spec = json.loads(checked("tokenizer.web.json",
                             "11838f41d00124e43170c8f4e6d025ac5ea301ffee40bc0508b1a412c4fbf11d"))
    scores = np.frombuffer(base64.b64decode(spec["scores"]), dtype="<f4").tolist()
    vocab = list(zip(spec["pieces"].split("\n"), scores, strict=True))
    tok = tokenizers.Tokenizer(tokenizers.models.Unigram(vocab, spec["unk_id"]))
    tok.normalizer = tokenizers.normalizers.Precompiled(base64.b64decode(spec["charsmap"]))
    tok.pre_tokenizer = tokenizers.pre_tokenizers.Sequence([
        tokenizers.pre_tokenizers.WhitespaceSplit(),
        tokenizers.pre_tokenizers.Metaspace(replacement="▁", prepend_scheme="always", split=True),
    ])
    tok.add_special_tokens([
        tokenizers.AddedToken(s["content"], lstrip=s["lstrip"], rstrip=s["rstrip"], special=True)
        for s in spec["special"]
    ])
    cases = json.loads((HERE / "cases.json").read_text(encoding="utf8"))
    for _, marked in cases:
        text = marked.replace("[[", "").replace("]]", "")
        yield [spec["bos_id"], *tok.encode(text).ids, spec["eos_id"]]


def pack(blob):
    """Decode Nano's fixed weights once. No host-side neural layers."""
    net = onnx.load_from_string(blob)
    initial = {w.name: numpy_helper.to_array(w) for w in net.graph.initializer}
    layers = [n.input for n in net.graph.node if n.op_type == "MatMulNBits"]
    if len(layers) != 26 or [x[1] for x in layers[1:-1]] != [x[1] for x in layers[1:7]] * 4:
        raise ValueError("Expected four passes through the same six projections")
    emb = "m.roberta.embeddings."
    block = "m.roberta.encoder.layer.0.block."
    chunks = []

    def embedding(key):
        stem = emb + key + ".weight_"
        return ((initial[stem + "quantized"].astype(np.float32) - initial[stem + "zero_point"])
                * initial[stem + "scale"])

    def linear(index, label):
        _, packed, scales = layers[index]
        values = initial[packed]
        # Two signed 4-bit values per byte, 32 consecutive weights per scale.
        n = values.shape[0]
        unpacked = np.stack((values & 15, values >> 4), axis=-1).astype(np.float32)
        w = ((unpacked - 8) * initial[scales][:, :, None, None]).reshape(n, -1)
        bias = initial[label + ".bias"] if label else np.zeros(n, dtype=np.float32)
        pad = (-n) % 16
        tiles = np.pad(w, ((0, pad), (0, 0))).reshape(-1, 16, w.shape[1]).transpose(0, 2, 1)
        chunks.append(np.concatenate((tiles.ravel(), np.pad(bias, (0, pad)))))

    def norm(key):
        chunks.append(np.concatenate((initial[key + ".weight"], initial[key + ".bias"])))

    chunks.append(embedding("word_embeddings.emb").ravel())
    linear(0, None)
    chunks.append((embedding("position_embeddings") + embedding("token_type_embeddings")).ravel())
    norm(emb + "LayerNorm")
    linear(1, block + "attention.self.query")
    linear(2, block + "attention.self.key")
    linear(3, block + "attention.self.value")
    linear(4, block + "attention.output.dense")
    norm(block + "attention.output.LayerNorm")
    linear(5, block + "intermediate.dense")
    linear(6, block + "output.dense")
    norm(block + "output.LayerNorm")
    linear(-1, "m.classifier")
    offsets = np.cumsum([0] + [x.size for x in chunks[:-1]], dtype=np.uint64)
    return np.ascontiguousarray(np.concatenate(chunks), dtype=np.float32), offsets


class Native:
    def __init__(self, path, blob, engine):
        self.lib = C.CDLL(str(path.resolve()))
        self.batched = engine == "rust_batch"
        self.forward = self.lib.spindle_nano_batch if self.batched else self.lib.spindle_nano
        self.forward.restype = C.c_int32
        self.forward.argtypes = [C.c_void_p, C.c_size_t] * (12 if self.batched else 11)
        self.engine = engine
        if engine == "blood":
            self.lib.blood_last_trap_msg.restype = C.c_char_p
        self.weights, self.offsets = pack(blob)
        self.workspace = {}

    def prepare(self, ids):
        if self.batched:
            lengths = np.array([len(row) for row in ids], np.uintp)
            if not lengths.size or not lengths.all():
                raise ValueError("Empty sequences cannot be batched")
            ids = [t for row in ids for t in row]
        n = len(ids)
        if not 0 < n <= 256 or any(t < 0 or t >= 35298 or t == 1 for t in ids):
            raise ValueError("Expected one unpadded Nano sequence of 1 to 256 tokens")
        if n not in self.workspace:
            self.workspace[n] = [np.empty((n, h), np.float32)
                                 for h in [384] * 6 + [1536, 32]]
        arrays = [np.asarray(ids, np.uint64), self.weights, self.offsets, *self.workspace[n]]
        if self.batched:
            arrays.append(lengths)
        args = [k for a in arrays for k in (a.ctypes.data, a.size)]

        def forward():
            ok = self.forward(*args)
            if self.engine == "blood":
                code = self.lib.blood_last_trap_code()
                if code:
                    raise RuntimeError(code, self.lib.blood_last_trap_msg())
            if ok != 1:
                raise ValueError(f"{self.engine} rejected the inputs")
            return arrays[10][:, :27]

        return forward


def ort_session(blob):
    opts = ort.SessionOptions()
    opts.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    opts.intra_op_num_threads = opts.inter_op_num_threads = 1
    opts.add_session_config_entry("session.intra_op.allow_spinning", "0")
    return ort.InferenceSession(blob, opts, providers=["CPUExecutionProvider"])


def prepare_reference(session, ids):
    a = np.asarray([ids], np.int64)
    feed = {"input_ids": a, "attention_mask": np.ones_like(a)}
    return lambda: session.run(None, feed)[0][0]


def stats(values):
    median, p95 = np.percentile(values, [50, 95])
    return {"median_ms": round(float(median), 5), "p95_ms": round(float(p95), 5)}


def parity(pairs):
    wrong = []
    absolute = []
    count = 0
    for i, (native, reference) in enumerate(pairs):
        actual, expected = native(), reference()
        if actual.shape != expected.shape or not np.isfinite(actual).all():
            raise ValueError(f"Invalid shape or non-finite logits for case {i}")
        count += len(actual)
        positions = np.flatnonzero(actual.argmax(-1) != expected.argmax(-1))
        wrong.extend((i, int(p)) for p in positions)
        absolute.append(np.abs(actual - expected))
    errors = np.concatenate(absolute)
    return {
        "cases": len(pairs), "tokens": count,
        "argmax_differences": len(wrong), "first_differences": wrong[:8],
        "mean_abs_error": float(errors.mean()), "max_abs_error": float(errors.max()),
        "p99_abs_error": float(np.percentile(errors, 99)),
    }


def benchmark(pairs, loops, engine):
    # Parity checking has warmed both engines. Alternate which runs first.
    times = {engine: [], "onnxruntime": []}
    for rep in range(loops):
        for index, pair in enumerate(pairs):
            order = (1, 0) if (rep + index) % 2 else (0, 1)
            for i in order:
                now = perf_counter_ns()
                pair[i]()
                elapsed = (perf_counter_ns() - now) / 1e6
                times[(engine, "onnxruntime")[i]].append(elapsed)
    return {name: dict(stats(t), n=len(t), ms_per_pass=sum(t)/loops) for name, t in times.items()}


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--library", "--dll", type=Path)
    cli.add_argument("--engine", choices=["blood", "rust"], default="blood")
    cli.add_argument("--output", type=Path, help="optional JSON report destination")
    cli.add_argument("--loops", type=int, default=0, help="timed passes after parity checking")
    args = cli.parse_args()
    if args.loops < 0:
        cli.error("--loops must be nonnegative")
    lib = args.library or LAB / ("nano-blood.dll" if args.engine == "blood" else "rust_nano.dll")
    model = checked("model_q4.onnx", "24b87d9933a0cbdb42b201b44488ad297f3d7fda000731c6683913d8e9af1360")
    native = Native(lib, model, args.engine)
    ref = ort_session(model)
    sequences = list(inputs())
    pairs = [(native.prepare(ids), prepare_reference(ref, ids)) for ids in sequences]
    report = {
        "parity": parity(pairs),
        "tokens_per_case": [min(map(len, sequences)), max(map(len, sequences))],
        "engine": args.engine,
        "weights_expanded_bytes": native.weights.nbytes,
        "versions": {"onnxruntime": ort.__version__, "onnx": onnx.__version__,
                     "tokenizers": tokenizers.__version__, "numpy": np.__version__},
    }
    p = report["parity"]
    if p["argmax_differences"] or not p["max_abs_error"] < 0.002:
        print(json.dumps(report, indent=2))
        raise SystemExit("PII Nano output failed parity check")
    if args.loops:
        report["timings"] = benchmark(pairs, args.loops, args.engine)
    result = json.dumps(report, indent=2)
    if args.output:
        args.output.write_text(result + "\n", encoding="utf8")
    print(result)


if __name__ == "__main__":
    main()
