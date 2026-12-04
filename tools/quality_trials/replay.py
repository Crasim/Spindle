"""Repeat the published comparisons with the same model digests and no reference answers in prompts."""

import argparse
from collections import defaultdict
from pathlib import Path
import subprocess
import sys

from run import ROOT, transfer
from summarize import records


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--matrix",
        type=Path,
        default=Path(__file__).with_name("results") / "quality-2026-12-04.jsonl.gz",
    )
    parser.add_argument("--model", help="Run just this installed model")
    parser.add_argument("--out", type=Path, default=ROOT / "target/quality-replay")
    args = parser.parse_args()
    catalog = {m["name"]: m for m in transfer("/api/tags")["models"]}
    groups = defaultdict(list)
    for (model, seed, case, arm), record in records(args.matrix).items():
        if args.model and args.model != model:
            continue
        if model not in catalog or catalog[model]["digest"] != record["digest"]:
            parser.error(f"The recorded digest of {model} is not installed")
        groups[(model, seed, case, record.get("context", 16384))].append(arm)
    if not groups:
        parser.error("No matching model in this matrix")
    for (model, seed, case, window), arms in sorted(groups.items()):
        subprocess.run(
            [
                sys.executable,
                str(Path(__file__).with_name("run.py")),
                "--models",
                model,
                "--seeds",
                str(seed),
                "--cases",
                case,
                "--arms",
                *arms,
                "--out",
                str(args.out),
                "--context",
                str(window),
            ],
            check=True,
        )


if __name__ == "__main__":
    main()
