"""Summarize matched cells and prepare anonymous creative and science review packets."""

import argparse
import collections
import hashlib
import gzip
import json
from pathlib import Path
from cases import PROMPTS, check
from run import MAIN, ROOT


def blind_id(row):
    cell = [row[k] for k in ("model", "seed", "case", "arm")]
    return hashlib.sha256(json.dumps(cell).encode()).hexdigest()[:8]


def records(path):
    source = (
        gzip.open(path, "rt", encoding="utf8")
        if path.suffix == ".gz"
        else path.open(encoding="utf8")
    )
    with source:
        return index_records(source)


def index_records(source):
    result = {}
    for line in source:
        row = json.loads(line)
        cell = tuple(row[k] for k in ("model", "seed", "case", "arm"))
        if cell in result:
            previous = result[cell]
            if (
                previous["digest"] != row["digest"]
                or previous["answer"] != row["answer"]
            ):
                raise ValueError(f"Conflicting repetitions for cell {cell}")
            continue
        result[cell] = row
    return result


def automatic_grade(row):
    return check(row["case"], row["answer"])


def paired(rows, base, other, cases, model=None, seeds=None, grade=automatic_grade):
    change = collections.Counter()
    for (m, seed, case, arm), row in rows.items():
        if (
            arm != base
            or case not in cases
            or (model and m != model)
            or (seeds and seed not in seeds)
        ):
            continue
        target = rows.get((m, seed, case, other))
        if target is None:
            continue
        a, b = map(grade, (row, target))
        if a is None or b is None:
            continue
        change["win" if b > a else "loss" if b < a else "tie"] += 1
    return tuple(change[k] for k in ("win", "tie", "loss"))


CORE = ("latest", "gaps", "draw", "tank", "pressure", "trial", "ferry", "museum")
TRANSFER = ("outer", "mix", "pulse", "tram")


def comparison_report(rows):
    for model in sorted({k[0] for k in rows}):
        print("\n" + model)
        core = [
            r
            for r in rows.values()
            if r["model"] == model and r["case"] in CORE and r["seed"] in (17, 43)
        ]
        for arm in MAIN + ["worked", "worked-plus"]:
            group = [r for r in core if r["arm"] == arm]
            print(
                f"  {arm:12s} {sum(check(r['case'], r['answer']) for r in group)}/{len(group)}"
            )

        def report(label, cases, seeds, pairs, grade=None):
            print(label + " (wins / ties / losses for the second workflow)")
            for base, alternative in pairs:
                score = paired(
                    rows,
                    base,
                    alternative,
                    cases,
                    model,
                    seeds,
                    grade or automatic_grade,
                )
                if sum(score):
                    print(
                        f"  {base:12s} -> {alternative:14s} {score[0]:2d} / {score[1]:2d} / {score[2]:2d}"
                    )

        contrasts = [("direct", a) for a in MAIN[1:]] + [
            ("skill", "combined"),
            ("contract", "combined"),
            ("skill", "worked"),
            ("worked", "worked-plus"),
        ]
        report("Primary", CORE, (17, 43), contrasts)

        def grade(row):
            if row["case"] == "pulse":
                return row.get("science_pass")
            return check(row["case"], row["answer"])

        report("Transfer", TRANSFER, (91,), contrasts, grade)
        report(
            "Science content and explanation",
            ("pressure", "trial", "pulse"),
            None,
            contrasts,
            lambda r: r.get("science_pass"),
        )
        report(
            "Creative quality",
            ("ferry", "museum", "tram"),
            None,
            contrasts,
            lambda r: r.get("creative_score"),
        )
        report(
            "Creative interventions, format",
            ("ferry", "museum", "tram"),
            (91,),
            [("direct", "creative-check"), ("direct", "creative-variants")],
        )
        report(
            "Creative interventions, quality",
            ("ferry", "museum", "tram"),
            (91,),
            [("direct", "creative-check"), ("direct", "creative-variants")],
            lambda r: r.get("creative_score"),
        )
        report(
            "Planning and delegation",
            ("latest", "tank", "handoff", "audit"),
            (17, 43),
            [
                ("direct", a)
                for a in (
                    "plan",
                    "review",
                    "tested",
                    "worker",
                    "team",
                    "planned-team",
                    "nested",
                    "isolated",
                )
            ],
        )
        report(
            "Calculator", ("tank", "draw", "mix"), (17, 43), [("direct", "calculator")]
        )
        report(
            "Routing",
            TRANSFER + ("audit",),
            (91,),
            [("direct", "route"), ("direct", "route-enum"), ("route", "route-enum")],
            grade,
        )
        report(
            "SQL repair",
            ("latest", "gaps", "outer", "stock"),
            (91,),
            [
                ("direct", "tested"),
                ("direct", "counterexample"),
                ("tested", "counterexample"),
            ],
        )
        report("Python property test", ("dial",), (17, 43), contrasts)


if __name__ == "__main__":
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument(
        "--answers", type=Path, default=ROOT / "target/quality-trials/answers.jsonl"
    )
    p.add_argument("--blind", nargs="+", choices=PROMPTS)
    p.add_argument("--model")
    args = p.parse_args()
    rows = records(args.answers)
    if args.blind:
        for r in sorted(rows.values(), key=blind_id):
            if r["case"] in args.blind and (not args.model or r["model"] == args.model):
                print(
                    json.dumps(
                        {"id": blind_id(r), "task": r["case"], "answer": r["answer"]},
                        ensure_ascii=True,
                    )
                )
    else:
        comparison_report(rows)
