"""Explicit, optional downloads for the lab. Never runs from the app or the tests."""
import argparse
import hashlib
import os
from pathlib import Path
import subprocess
import tempfile

OUT = Path(__file__).resolve().parents[2] / "target/privacy-lab"
MODELS = {
    "small": ("q4", "1cbd7e8e4d840db3d919838fc9dc4496a324af40016508faf71ba2d001ad9e4d"),
    "medium": ("q4e", "a84ba05d2e98e51c6d1a10cc898285862e98c02e1c5604f0a1be0e367e46c6ad"),
    "large": ("q4e", "576a030d803517d21423a2dc97d7a83fcb68563eec768ee7fbb0d95da91def40"),
}


def verify(path, digest):
    with path.open("rb") as f:
        if hashlib.file_digest(f,"sha256").hexdigest() != digest:
            raise ValueError(f"Unexpected SHA-256 for {path.name}")


def fetch(name, url, digest):
    OUT.mkdir(parents=True,exist_ok=True)
    path = OUT / name
    if not path.exists():
        with tempfile.TemporaryDirectory(dir=OUT) as staging:
            dst = Path(staging)/name
            subprocess.run(["curl","--proto","=https","--proto-redir","=https",
                            "-fsSL","--retry","2","--max-time","360","-o",str(dst),url],check=True)
            verify(dst, digest)
            os.replace(dst,path)
    verify(path,digest)
    print(name,"verified")


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("--qwen",action="store_true",help="Also fetch the 491 MB shared GGUF")
    args=parser.parse_args()
    for tier,(variant,digest) in MODELS.items():
        fetch(tier+".onnx",f"https://huggingface.co/newmean-ai/pii-{tier}/resolve/v1.1.0/onnx/model_{variant}.onnx",digest)
    if args.qwen:
        from engines import SHA
        fetch("qwen.gguf","https://huggingface.co/Qwen/Qwen2.5-0.5B-Instruct-GGUF/resolve/9217f5db79a29953eb74d5343926648285ec7e67/qwen2.5-0.5b-instruct-q4_k_m.gguf",SHA)
