"""Run the same offline Spindle test in fresh processes and collect Windows peak RSS."""
import json
import os
from pathlib import Path
import subprocess
import sys
import time

import psutil

ROOT = Path(__file__).resolve().parents[2]
LAB = ROOT / "target/privacy-lab"


def run(exe, size):
    env = dict(os.environ, SPINDLE_PRIVACY_SIZE=size, SPINDLE_PRIVACY_LAB=str(LAB))
    cmd = [exe, "privacy_evaluate_newmean", "--ignored", "--nocapture", "--test-threads=1"]
    peak = 0
    with subprocess.Popen(cmd, env=env, cwd=ROOT) as child:
        proc = psutil.Process(child.pid)
        while child.poll() is None:
            try:
                usage = proc.memory_info()
                peak = max(peak, getattr(usage, "peak_wset", usage.rss))
            except psutil.NoSuchProcess:
                break
            time.sleep(0.02)
        if child.returncode:
            raise RuntimeError(f"Spindle probe failed on {size}")
    path = LAB / f"eval-{size}.json"
    data = json.loads(path.read_text())
    assert len(data["rows"]) == len(json.loads(Path(__file__).with_name("cases.json").read_text(encoding="utf8")))
    data["peak_process_mib"] = round(peak / 2**20, 2)
    path.write_text(json.dumps(data, indent=2))
    print({k:v for k,v in data.items() if k!="rows"},flush=True)


if __name__ == "__main__":
    for tier in ("nano", "small", "medium", "large"):
        run(sys.argv[1], tier)
