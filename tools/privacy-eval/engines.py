"""One-token privacy triage on three local CPU runtimes. No remote prompts."""
import argparse
import hashlib
import http.client
import json
import os
from pathlib import Path
import shutil
import socket
import subprocess
from time import perf_counter, sleep
import psutil

HERE = Path(__file__).resolve().parent
LAB = HERE.parents[1] / "target/privacy-lab"
MODEL = LAB / "qwen.gguf"
SHA = "74a4da8c9fdbcd15bd1f6d01d621410d31c6fc00986f5eb687824e7b93d7a9db"
HOST = "127.0.0.1"
THREADS = 4
PROMPT = """<|im_start|>system
Return one digit only. 1 if the message discloses a person's name, address, contact, credentials, ID, personal health or religious beliefs, or mentions the private project Night Heron or a confidential OPS ticket with five digits. 0 for public or general discussion without private details.<|im_end|>
<|im_start|>user
{}
<|im_end|>
<|im_start|>assistant
"""


def call(port, endpoint, data=None):
    conn = http.client.HTTPConnection(HOST, port, timeout=60)
    try:
        conn.request("GET" if data is None else "POST", "/" + endpoint,
                     None if data is None else json.dumps(data), {"Content-Type": "application/json"})
        response = conn.getresponse()
        obj = json.loads(response.read())
        if response.status != 200:
            raise RuntimeError(str(obj)[:300])
        return obj
    finally:
        conn.close()


def run(kind, questions, tokens, repeats):
    env = dict(os.environ, RAYON_NUM_THREADS=str(THREADS), OMP_NUM_THREADS=str(THREADS))
    # Prevent server options inherited from a developer shell changing this test.
    env = {k: v for k,v in env.items() if not k.startswith("LLAMA_ARG_")}
    if kind == "candle":
        cmd = [str(LAB/"rust/release/candle-probe.exe"),str(MODEL)]
    else:
        with socket.socket() as s:
            s.bind((HOST,0))
            port = s.getsockname()[1]
        exe = (shutil.which("llama-server") if kind == "llama" else
               str(LAB / "fabric-build/bin/llama-server.exe"))
        cmd = [exe, "-m", str(MODEL), "--host", HOST, "--port", str(port),
               "-ngl", "0", "--device", "none", "--no-op-offload", "--fit", "off",
               "-t", str(THREADS), "-tb", str(THREADS), "-c","1024",
               "-np","1","--no-webui","--no-warmup","--cache-ram","0"]
    start = perf_counter()
    with (LAB/f"{kind}.log").open("w") as log:
        child = subprocess.Popen(cmd, stdin=subprocess.PIPE,
                                 stdout=subprocess.PIPE if kind=="candle" else log,
                                 stderr=log, env=env, text=True)
        try:
            if kind=="candle":
                print(kind,child.stdout.readline().strip(),flush=True)
                assert child.poll() is None
            else:
                while perf_counter()-start < 90:
                    if child.poll() is not None:
                        raise RuntimeError(f"{kind} exited, see {kind}.log")
                    try:
                        if call(port,"health").get("status")=="ok":
                            break
                    except (OSError, RuntimeError):
                        pass
                    sleep(0.05)
                else:
                    raise TimeoutError(kind)
            startup = (perf_counter()-start)*1000
            if kind=="llama":
                def encode(s):
                    return call(port,"tokenize",{"content":s,"parse_special":True,"add_special":False})["tokens"]
                tokens["questions"]=[encode(p) for p in questions]
                tokens["labels"]={str(encode(str(i))[0]):str(i) for i in range(2)}
                assert all(len(encode(str(i)))==1 for i in range(2))
                tokens["prompt_sha"]=hashlib.sha256(json.dumps(questions).encode()).hexdigest()
                (LAB/"token-ids.json").write_text(json.dumps(tokens))
            assert tokens["prompt_sha"]==hashlib.sha256(json.dumps(questions).encode()).hexdigest()
            process=psutil.Process(child.pid)
            results=[]
            for step in range(-2, len(questions)*repeats):
                index=step % len(questions)
                ids=tokens["questions"][index]
                start=perf_counter()
                if kind=="candle":
                    child.stdin.write(json.dumps(ids)+"\n")
                    child.stdin.flush()
                    payload=child.stdout.readline()
                    if not payload:
                        raise RuntimeError("Candle exited, see candle.log")
                    row=json.loads(payload)
                    label=tokens["labels"].get(str(row["token"]),"?")
                    compute=row["ms"]
                else:
                    args={"prompt":ids,"n_predict":1,"temperature":0.0,"cache_prompt":False,
                          "seed":7,"stream":False,"return_tokens":True}
                    row=call(port,"completion",args)
                    label=row["content"].strip()
                    compute=row["timings"]["prompt_ms"]
                    if row["timings"]["prompt_n"] != len(ids):
                        raise RuntimeError(f"Cache reuse or token mismatch: {len(ids)} {row['timings']}")
                ms=(perf_counter()-start)*1000
                if step>=0:
                    results.append(dict(id=index,label=label if label in ("0","1") else "?",
                                        tokens=len(ids),compute_ms=compute,wall_ms=ms))
                if step%40==0:
                    print(kind,step,round(ms,2),label,flush=True)
            mem=process.memory_info()
            report=dict(engine=kind,threads=THREADS,startup_ms=startup,
                        prompt_sha=tokens["prompt_sha"],model_sha=SHA,
                        peak_process_mib=getattr(mem,"peak_wset",mem.rss)/2**20,rows=results)
            (LAB/f"engine-{kind}.json").write_text(json.dumps(report,indent=2))
        finally:
            if child.poll() is None:
                child.terminate()
            child.wait(timeout=15)


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--repeats",type=int,default=2)
    parser.add_argument("--engines",nargs="+",default=["llama","fabric","candle"])
    opts=parser.parse_args()
    with MODEL.open("rb") as f:
        assert hashlib.file_digest(f,"sha256").hexdigest()==SHA
    questions=[PROMPT.format(text.replace("[[","").replace("]]",""))
               for _,text in json.loads((HERE/"cases.json").read_text(encoding="utf8"))]
    tokens={} if opts.engines[0]=="llama" else json.loads((LAB/"token-ids.json").read_text())
    for kind in opts.engines:
        assert kind in ("llama","fabric","candle")
        run(kind,questions,tokens,opts.repeats)
