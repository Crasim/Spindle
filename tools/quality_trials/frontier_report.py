"""Compare independently calibrated task difficulty with scheduled difficulty tiers."""

from pathlib import Path
import argparse
from collections import Counter, defaultdict
import json
import re

from cases import check, sql_check, uncode, final_fraction
from frontier_tasks import LADDER, heat_values, urn_probability
from summarize import records


def success(row):
    content = check(row["case"], row["answer"])
    if row["case"].startswith("signal"):
        if "creative_score" not in row:
            return None
        return content and row["creative_score"] == 3
    return content


def substantive_success(row):
    case, answer = row["case"], row["answer"]
    if case.startswith("signal"):
        return None if "creative_score" not in row else row["creative_score"] == 3
    if check(case, answer):
        return True
    if case.startswith("urn"):
        return final_fraction(answer) == urn_probability(int(case[-1]))
    if case.startswith("heat"):
        try:
            obj, _ = json.JSONDecoder().raw_decode(answer[answer.index("{") :])
            return check(case, json.dumps(obj))
        except (ValueError, TypeError):
            return False
    blocks = re.findall(
        r"\x60\x60\x60(?:sql|sqlite)?\s*\n(.*?)\x60\x60\x60", answer, re.I | re.S
    )
    return len(blocks) == 1 and check(case, blocks[0])


def component_score(row):
    """Partial credit, kept separate from delivering a completely correct answer."""
    case, answer = row["case"], row["answer"]
    if case == "dispatch3":
        try:
            obj = json.loads(uncode(answer))
        except ValueError:
            obj = {}
        expected = {"minutes": 6, "supplier_a": "3/4", "arrival": "00:34"}
        return sum(
            isinstance(obj, dict) and obj.get(k) == v for k, v in expected.items()
        ), len(expected)
    if case.startswith("book"):
        checks = sql_check(case, answer)
        return sum(passed for passed, _ in checks), len(checks)
    if case.startswith("heat"):
        expected = heat_values(int(case[-1]))
        try:
            obj = json.loads(uncode(answer))
        except ValueError:
            obj = {}
        obj = obj if isinstance(obj, dict) else {}
        return sum(
            type(obj.get(k)) in (int, float) and obj[k] == v
            for k, v in expected.items()
        ), len(expected)
    if case.startswith("signal"):
        return row.get("creative_score", 0) + int(check(case, answer)), 4
    return int(check(case, answer)), 1


def metrics(rows, measure=success):
    tier = defaultdict(Counter)
    transitions = defaultdict(Counter)
    for (model, seed, case, arm), row in rows.items():
        if case not in LADDER or seed not in (211, 307):
            continue
        current = measure(row)
        if current is None:
            continue
        tier[model, seed, int(case[-1]), arm]["pass"] += int(current)
        tier[model, seed, int(case[-1]), arm]["total"] += 1
        base = rows.get((model, seed, case, "direct"))
        if arm == "direct" or not base or measure(base) is None:
            continue
        direct = measure(base)
        outcome = (
            "rescue"
            if current and not direct
            else "regression"
            if direct and not current
            else "both pass"
            if direct
            else "both fail"
        )
        transitions[model, seed, "tier " + case[-1], arm][outcome] += 1
        calibration = [rows.get((model, s, case, "direct")) for s in (101, 149)]
        if all(c is not None and measure(c) is not None for c in calibration):
            band = f"baseline {sum(measure(c) for c in calibration)}/2"
            transitions[model, seed, band, arm][outcome] += 1
    return tier, transitions


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument(
        "--answers",
        type=Path,
        default=Path(__file__).with_name("results") / "frontier-2026-12-04.jsonl.gz",
    )
    parser.add_argument(
        "--strict", action="store_true", help="Also require the full delivery format"
    )
    parser.add_argument(
        "--reader",
        choices=("primary", "second"),
        default="primary",
        help="Choose the anonymous editorial assessment for the writing tasks",
    )
    parser.add_argument(
        "--components",
        action="store_true",
        help="Show partial checks for each held-out hard answer",
    )
    args = parser.parse_args()
    rows = records(args.answers)
    if args.reader == "second":
        for row in rows.values():
            if row["case"].startswith("signal"):
                if "creative_score_second" not in row:
                    parser.error(
                        "This archive has no second reading for every creative answer"
                    )
                row["creative_score"] = row["creative_score_second"]
    if args.components:
        for (model, seed, case, arm), row in sorted(rows.items()):
            if seed in (211, 307) and case.endswith("3"):
                passed, total = component_score(row)
                print(model, seed, case, arm, f"{passed}/{total}")
        return
    tier, transitions = metrics(rows, success if args.strict else substantive_success)
    for key, v in sorted(tier.items()):
        print(*key, f"{v['pass']}/{v['total']}")
    print(
        "\nmodel | test seed | difficulty | workflow | rescues | both pass | both fail | regressions"
    )
    for key, v in sorted(transitions.items()):
        print(
            *key,
            *(v[s] for s in ("rescue", "both pass", "both fail", "regression")),
            sep=" | ",
        )
    print("\nDecomposable dispatch control")
    for (model, seed, case, arm), row in sorted(rows.items()):
        if case == "dispatch3":
            fields, total = component_score(row)
            print(
                model,
                seed,
                arm,
                f"{fields}/{total} fields",
                f"full pass {check(case, row['answer'])}",
            )


if __name__ == "__main__":
    main()
