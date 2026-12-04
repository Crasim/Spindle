"""Run pre-specified difficulty strata on local models with held-out evaluation seeds."""

import argparse
from pathlib import Path
import subprocess
import sys

from frontier_tasks import LADDER
from run import ROOT


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--models", nargs="+", required=True)
    parser.add_argument("--out", type=Path, default=ROOT / "target/quality-frontier")
    parser.add_argument(
        "--phase", choices=("calibrate", "compare", "replicate", "all"), default="all"
    )
    args = parser.parse_args()
    hard = [c for c in LADDER if c.endswith("3")]
    for model in args.models:

        def run(seeds, cases, arms):
            subprocess.run(
                [
                    sys.executable,
                    str(Path(__file__).with_name("run.py")),
                    "--models",
                    model,
                    "--seeds",
                    *[str(i) for i in seeds],
                    "--cases",
                    *cases,
                    "--arms",
                    *arms,
                    "--out",
                    str(args.out),
                ],
                check=True,
            )

        if args.phase in ("all", "calibrate"):
            run([101, 149], LADDER, ["direct"])
        if args.phase in ("all", "compare"):
            run([211], LADDER, ["direct", "combined", "planned-team"])
            run([211], hard, ["contract", "skill", "plan"])
            run([211], ["book1", "book2", "book3"], ["counterexample"])
            run(
                [211],
                [c for c in LADDER if c.startswith(("urn", "heat"))],
                ["worksheet", "worksheet-compatible"],
            )
        if args.phase in ("all", "replicate"):
            run([307], hard, ["direct", "combined", "planned-team"])
            run([307], ["urn3", "heat3"], ["worksheet", "worksheet-compatible"])
            run(
                [211, 307],
                ["dispatch3"],
                ["direct", "plan", "team", "planned-team", "nested", "isolated"],
            )


if __name__ == "__main__":
    main()
