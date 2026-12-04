"""Paired local Ollama trials. Standard library only. Writes answers and check outcomes."""

import argparse
import ast
import concurrent.futures
import hashlib
import json
import math
import os
import re
from pathlib import Path
from fractions import Fraction
import urllib.request
from collections import Counter

from cases import PROMPTS, SKILLS, EXAMPLES, EDGE, check, sql_check, SQL, uncode, words

ROOT = Path(__file__).resolve().parents[2]
LEGACY = (
    Path(__file__)
    .with_name("beta117-expansion.txt")
    .read_text(encoding="utf8")
    .rstrip("\n")
)
CONTRACT = """Prepare a brief for the answering model. Preserve the user's exact constraints, quantities, names and output form. Identify the one decision most likely to cause an error and propose an observable check. For creative work suggest one optional, reversible creative choice serving the user's intent. Avoid solving the task or asserting additional facts. Return JSON with one string field, brief."""
PLAN = """Prepare a short work plan for another model. Give the deliverable, its dependencies, distinct work packages and acceptance checks. Describe a check the solver can actually perform. Preserve the user's constraints. Only return the plan."""
SYSTEM = "You are Spindle. Answer the user's request in its requested form. No tools are available in this trial."
MAIN = ["direct", "legacy", "contract", "skill", "combined"]
EXTRAS = [
    "plan",
    "review",
    "worker",
    "team",
    "planned-team",
    "nested",
    "isolated",
    "vote-whole",
    "vote-fields",
    "worked",
    "worked-plus",
    "calculator",
    "route",
    "route-enum",
    "creative-check",
    "creative-variants",
    "counterexample",
    "worksheet",
    "worksheet-compatible",
]
URL = "http://127.0.0.1:11434"
JSON_BRIEF = {
    "type": "object",
    "properties": {"brief": {"type": "string"}},
    "required": ["brief"],
    "additionalProperties": False,
}
ROUTES = ("direct", "skill", "contract", "plan", "worker", "team")
ROUTE_FORMAT = {
    **JSON_BRIEF,
    "properties": {"brief": {"type": "string", "enum": list(ROUTES)}},
}


class IncompleteAnswer(ValueError):
    pass


# Fields and types are taken from the request. Workers see only their own clause.
FIELDS = {
    "dispatch3": [
        ("minutes", "integer"),
        ("supplier_a", "reduced fraction string"),
        ("arrival", "HH:MM string"),
    ],
    "handoff": [
        ("molarity", "number"),
        ("finish", "HH:MM string"),
        ("arrangements", "integer"),
    ],
    "audit": [
        ("dollars", "integer"),
        ("arrival", "HH:MM string"),
        ("silver", "reduced fraction string"),
    ],
}


def combine_direct_samples(samples, fields, by_field):
    """Combine answers without an oracle. The first submitted sample breaks ties."""
    names = {name for name, _ in fields}
    ballots = []
    for answer in samples:
        try:
            obj = json.loads(uncode(answer))
        except ValueError:
            continue
        if isinstance(obj, dict) and obj.keys() == names:
            ballots.append(obj)
    if not ballots:
        return samples[0]

    def vote(values):
        encoded = Counter(json.dumps(v, sort_keys=True) for v in values)
        return json.loads(encoded.most_common(1)[0][0])

    if by_field:
        return json.dumps({name: vote(b[name] for b in ballots) for name, _ in fields})
    return json.dumps(vote(ballots))


def exact_fraction(expression, values=None, decimals=False):
    """Evaluate an arithmetic proposal. The calculator has no access to the oracle."""
    tree = ast.parse(expression.strip(), mode="eval")
    if len(list(ast.walk(tree))) > 100:
        raise ValueError("Expression too large")

    def calc(node):
        if decimals and isinstance(node, ast.Constant) and type(node.value) is float:
            literal = ast.get_source_segment(expression.strip(), node)
            if literal and re.fullmatch(r"\d{1,12}\.\d{1,12}", literal):
                return Fraction(literal)
        if isinstance(node, ast.Name) and values is not None and node.id in values:
            return values[node.id]
        if (
            isinstance(node, ast.Constant)
            and type(node.value) is int
            and abs(node.value) < 10**12
        ):
            return Fraction(node.value)
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.UAdd, ast.USub)):
            return calc(node.operand) * (1 if isinstance(node.op, ast.UAdd) else -1)
        if isinstance(node, ast.BinOp):
            a, b = calc(node.left), calc(node.right)
            if isinstance(node.op, ast.Add):
                return a + b
            if isinstance(node.op, ast.Sub):
                return a - b
            if isinstance(node.op, ast.Mult):
                return a * b
            if isinstance(node.op, ast.Div):
                return a / b
        if (
            isinstance(node, ast.Call)
            and isinstance(node.func, ast.Name)
            and not node.keywords
        ):
            args = [calc(x) for x in node.args]
            if node.func.id in ("min", "max") and args:
                return (min if node.func.id == "min" else max)(args)
            if node.func.id == "abs" and len(args) == 1:
                return abs(args[0])
            if (
                node.func.id == "comb"
                and len(args) == 2
                and all(x.denominator == 1 and 0 <= x <= 100 for x in args)
            ):
                return Fraction(math.comb(int(args[0]), int(args[1])))
        raise ValueError("Use integer literals, parentheses and + - * / only")

    result = calc(tree.body)
    if max(result.numerator.bit_length(), result.denominator.bit_length()) > 4096:
        raise ValueError("Value too large")
    return result


STEP = {
    "type": "object",
    "properties": {"name": {"type": "string"}, "expr": {"type": "string"}},
    "required": ["name", "expr"],
    "additionalProperties": False,
}
SHEET = {
    "type": "object",
    "properties": {
        k: {"type": "array", "items": STEP, "maxItems": 24}
        for k in ("steps", "outputs")
    },
    "required": ["steps", "outputs"],
    "additionalProperties": False,
}


def evaluate_sheet(raw, fields, as_fraction, compatible=False):
    sheet = json.loads(raw)
    values = {}
    outputs = {}
    aliases = {}
    for section in ("steps", "outputs"):
        if len(sheet[section]) > 24:
            raise ValueError("Too many expressions")
        for item in sheet[section]:
            name = item["name"]
            if compatible and isinstance(name, str) and 0 < len(name) <= 100:
                symbol = aliases.get(name, f"v{len(aliases)}")
            elif not re.fullmatch("[A-Za-z][A-Za-z0-9_]*", name):
                raise ValueError("Use a simple variable name")
            else:
                symbol = name
            if symbol in values and section == "steps":
                raise ValueError("Repeated variable")
            expression = item["expr"]
            if compatible:
                expression = expression.translate(
                    str.maketrans({"×": "*", "÷": "/", "−": "-"})
                )
                if aliases:
                    names = "|".join(
                        re.escape(k) for k in sorted(aliases, key=len, reverse=True)
                    )
                    expression = re.sub(
                        r"(?<!\w)(?:" + names + r")(?!\w)",
                        lambda m: aliases[m[0]],
                        expression,
                    )
                aliases[name] = symbol
            value = exact_fraction(expression, values, decimals=compatible)
            values[symbol] = value
            if section == "outputs":
                if name in outputs:
                    raise ValueError("Repeated output")
                outputs[name] = value
    if compatible and as_fraction and len(outputs) == 1:
        return str(next(iter(outputs.values())))
    if set(outputs) != set(fields):
        raise ValueError("Return exactly the requested output fields")
    if as_fraction:
        return str(outputs[fields[0]])
    return json.dumps({k: round(float(outputs[k]), 1) for k in fields})


def transfer(path, body=None):
    payload = json.dumps(body).encode() if body is not None else None
    request = urllib.request.Request(
        URL + path, payload, headers={"Content-Type": "application/json"}
    )
    with urllib.request.urlopen(request, timeout=1800) as reply:
        return json.load(reply)


class Trial:
    def __init__(self, model, seed, path, digest, context=16384):
        self.model, self.seed, self.path, self.digest = model, seed, path, digest
        self.context = context

    def call(self, system, prompt, structured=False):
        body = dict(
            model=self.model,
            stream=False,
            messages=[
                dict(role="system", content=system),
                dict(role="user", content=prompt),
            ],
            options=dict(
                seed=self.seed, temperature=0.4, num_ctx=self.context, num_predict=-1
            ),
        )
        if structured:
            body["format"] = JSON_BRIEF if structured is True else structured
        key = hashlib.sha256(
            json.dumps([self.digest, body], sort_keys=True).encode()
        ).hexdigest()
        loc = self.path / "cache" / (key + ".json")
        if loc.is_file():
            return json.loads(loc.read_text(encoding="utf8"))["text"]
        reply = transfer("/api/chat", body)
        if "error" in reply:
            raise ValueError(reply["error"])
        text = reply["message"]["content"].strip()
        if not text or reply.get("done_reason") == "length":
            raise IncompleteAnswer(
                f"Incomplete public answer ({reply.get('done_reason', 'unknown stop')}, {reply.get('eval_count', 'unknown')} generated tokens)"
            )
        if structured is True or (
            isinstance(structured, dict) and "brief" in structured["properties"]
        ):
            try:
                text = json.loads(text)["brief"]
            except (ValueError, TypeError, KeyError) as error:
                raise IncompleteAnswer("Model returned an invalid brief") from error
            if not isinstance(text, str) or not text.strip():
                raise IncompleteAnswer("Model returned an empty brief")
        tmp = loc.with_suffix(f".{os.getpid()}.tmp")
        tmp.write_text(
            json.dumps(
                {
                    "text": text,
                    "output_tokens": reply.get("eval_count"),
                    "model_digest": self.digest,
                },
                ensure_ascii=False,
            ),
            encoding="utf8",
        )
        tmp.replace(loc)
        return text

    def run(self, case, arm):
        domain, original = PROMPTS[case]
        if arm in ("vote-whole", "vote-fields"):
            samples = []
            for offset in (0, 1000, 2000):
                trial = Trial(
                    self.model, self.seed + offset, self.path, self.digest, self.context
                )
                try:
                    samples.append(trial.run(case, "direct"))
                except IncompleteAnswer:
                    samples.append("")
            self.vote_samples = samples
            return combine_direct_samples(samples, FIELDS[case], arm == "vote-fields")
        if arm in ("worksheet", "worksheet-compatible"):
            fraction = domain == "math"
            fields = (
                ["value"]
                if fraction
                else ["temperature_c", "ice_g"]
                + (["liquid_g"] if case == "heat3" else [])
            )
            instructions = "Translate the problem into an executable calculation sheet. Put named intermediate quantities in steps and final named expressions in outputs. Only integer literals, earlier variable names, parentheses, +, -, *, /, min, max, abs and comb(n,k) are available. Write decimal constants as ratios of integers. Each expr is evaluated independently in order by an exact calculator. Choose meaningful variables that expose each stage and its physical or probabilistic condition. Only return the requested JSON."
            prompt = (
                original + "\nThe output field names are " + ", ".join(fields) + "."
            )
            for attempt in range(2):
                sheet = self.call(instructions, prompt, SHEET)
                try:
                    return evaluate_sheet(sheet, fields, fraction)
                except (
                    ArithmeticError,
                    ValueError,
                    TypeError,
                    KeyError,
                    SyntaxError,
                    RecursionError,
                ) as error:
                    if arm == "worksheet-compatible":
                        try:
                            return evaluate_sheet(
                                sheet, fields, fraction, compatible=True
                            )
                        except (
                            ArithmeticError,
                            ValueError,
                            TypeError,
                            KeyError,
                            SyntaxError,
                            RecursionError,
                        ):
                            pass
                    if attempt == 0:
                        prompt = (
                            original
                            + "\nRequired output fields: "
                            + ", ".join(fields)
                            + "\nPrevious proposed sheet: "
                            + sheet
                            + "\nThe calculator could not execute it: "
                            + str(error)[:180]
                            + ". Repair the sheet."
                        )
            return "[No executable worksheet]"
        if arm == "isolated":
            clauses = re.split(r"\b[ABC]: ", original.split("Return only")[0])[1:]

            def field(item):
                (name, kind), clause = item
                value = self.call(
                    "Solve this one item. Return JSON with one string field, brief, containing only the requested value.",
                    clause.strip() + "\nRequired value: " + kind,
                    True,
                )
                if kind in ("number", "integer"):
                    try:
                        value = json.loads(value)
                    except ValueError:
                        pass
                return name, value

            with concurrent.futures.ThreadPoolExecutor(
                max_workers=len(clauses)
            ) as pool:
                return json.dumps(
                    dict(pool.map(field, zip(FIELDS[case], clauses, strict=True)))
                )
        if arm in ("route", "route-enum"):
            instruction = """Choose the smallest workflow that can improve this answer. Use direct for a clear, self-contained request; skill for a domain technique; contract for a request whose form or acceptance conditions risk getting lost; plan for steps that depend on one another; worker for a single narrow issue that can be checked independently; team only for distinct, independently checkable outputs. The same model would staff all roles. Analyze dependencies and verification, not just the perceived difficulty. Return JSON with one string field, brief, containing exactly one workflow name."""
            choice = (
                self.call(
                    instruction, original, ROUTE_FORMAT if arm == "route-enum" else True
                )
                .strip()
                .lower()
            )
            self.route_fallback = choice not in ROUTES
            self.route = choice if not self.route_fallback else "direct"
            return self.run(case, self.route)
        skill = (
            "\n\nTask guide\n" + SKILLS[domain]
            if arm in ("skill", "combined", "worked", "worked-plus")
            else ""
        )
        if arm in ("worked", "worked-plus"):
            skill += "\n" + EXAMPLES[domain]

        def answer(material=""):
            return self.call(
                SYSTEM + skill,
                original
                + (
                    "\n\nOptional working material. The original request has priority.\n"
                    + material
                    if material
                    else ""
                ),
            )

        if arm in ("direct", "skill", "worked"):
            return answer()
        if arm == "creative-check":
            draft = answer()
            for _ in range(2):
                if check(case, draft):
                    break
                bans = {
                    "museum": ("whisk", "kitchen", "egg", "alien"),
                    "tram": ("ticket",),
                }.get(case, ())
                used = [w for w in bans if re.search(r"\b" + w + r"\b", draft, re.I)]
                count = len(words(draft))
                draft = answer(
                    f"Previous draft\n{draft}\nThe word counter found {count} words; 45–65 required. Prohibited words present: {', '.join(used) or 'none'}. Revise the draft, retaining its best images. Return only the finished piece."
                )
            return draft
        if arm == "creative-variants":
            drafts = [
                answer(),
                answer(
                    "Try building the scene or label around an unexpected physical use of the central object."
                ),
                answer(
                    "Try building the piece around a quiet visual contradiction the reader can discover."
                ),
            ]
            eligible = [d for d in drafts if check(case, d)] or drafts
            if len(eligible) == 1:
                return eligible[0]
            options = "\n\n".join(
                f"Option {i + 1}\n{d}" for i, d in enumerate(eligible)
            )
            picked = self.call(
                "Select the piece that best fulfills the user's purpose, voice, and concrete constraints. Return JSON with one string field, brief, containing the option number alone.",
                original + "\n\n" + options,
                True,
            )
            return (
                eligible[int(picked) - 1]
                if picked in {str(i + 1) for i in range(len(eligible))}
                else eligible[0]
            )
        if arm == "calculator":
            expr = self.call(
                "Translate the user's quantitative problem into one arithmetic expression that evaluates to the requested number. Model the conditions carefully. Use integer literals, parentheses, addition, subtraction, multiplication and division only. A separate exact calculator will evaluate the expression. Return JSON with one string field, brief, containing only the expression.",
                original,
                True,
            )
            try:
                return str(exact_fraction(expr))
            except (
                ValueError,
                TypeError,
                SyntaxError,
                ArithmeticError,
                RecursionError,
            ):
                return "[Calculator could not evaluate the proposed expression]"
        if arm in ("contract", "legacy", "combined", "worked-plus"):
            brief = self.call(
                LEGACY if arm == "legacy" else CONTRACT,
                "Current request\n" + original,
                True,
            )
            return answer(brief)

        def plan():
            return self.call(PLAN, original)

        if arm == "plan":
            return answer(plan())
        if arm in ("review", "tested", "counterexample"):
            draft = answer()
            if arm in ("tested", "counterexample"):
                ok, feedback = sql_check(
                    case, draft, smoke=True, edge=arm == "counterexample"
                )[0]
                if ok:
                    return draft
                notes = "Executed smoke check failed: " + feedback
                if arm == "counterexample":
                    notes += "\nFixture input: " + repr(EDGE[case][0])
            else:
                notes = self.call(
                    "Review the candidate against the original request. Identify material errors with a concrete reason. If sound, say KEEP. Give short feedback only.",
                    original + "\n\nCandidate\n" + draft,
                )
                if notes.strip().upper().rstrip(".") == "KEEP":
                    return draft
            return answer(
                "Previous answer\n"
                + draft
                + "\nReview evidence\n"
                + notes
                + "\nCorrect substantiated errors and preserve working parts."
            )
        outline = plan() if arm == "planned-team" else ""

        def worker(duty):
            return self.call(
                "You are one specialist advising a lead. Return only the concrete findings from your assignment. You have no tools or authority to act.",
                original
                + "\n\nAssignment\n"
                + duty
                + ("\nWork plan\n" + outline if outline else ""),
            )

        if case in FIELDS:
            duties = [
                "Solve and check entry A only.",
                "Solve and check entry B only.",
                "Solve and check entry C only.",
            ]
        else:
            duties = [
                "Propose a candidate solution focused on the core deliverable.",
                "Independently identify an edge case or a constraint the lead must verify.",
            ]
        if arm == "worker":
            duties = duties[:1]

        def execute(duty):
            if arm != "nested":
                return worker(duty)
            with concurrent.futures.ThreadPoolExecutor(max_workers=2) as children:
                findings = list(
                    children.map(
                        worker,
                        [
                            duty + " Calculate independently.",
                            duty + " Use an alternative check for this entry.",
                        ],
                    )
                )
            return self.call(
                "Reconcile the two findings for your assigned entry. Return its result with a check.",
                original
                + "\nAssignment\n"
                + duty
                + "\nFindings\n"
                + "\n".join(findings),
            )

        with concurrent.futures.ThreadPoolExecutor(max_workers=len(duties)) as pool:
            findings = list(pool.map(execute, duties))
        return answer(
            outline
            + "\n"
            + "\n".join(d + "\n" + f for d, f in zip(duties, findings))
            + "\nIndependently check the findings and integrate the final answer."
        )


def main():
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument("--models", nargs="+", required=True)
    p.add_argument("--seeds", nargs="+", type=int, default=[17, 43])
    p.add_argument("--cases", nargs="+", choices=PROMPTS, default=list(PROMPTS))
    p.add_argument(
        "--arms", nargs="+", choices=MAIN + EXTRAS + ["tested"], default=MAIN
    )
    p.add_argument("--out", type=Path, default=ROOT / "target/quality-trials")
    p.add_argument(
        "--context",
        type=int,
        default=16384,
        help="Ollama context window for every arm in this output directory",
    )
    args = p.parse_args()
    (args.out / "cache").mkdir(parents=True, exist_ok=True)
    out = args.out / "answers.jsonl"
    seen = set()
    for line in out.read_text(encoding="utf8").splitlines() if out.exists() else []:
        r = json.loads(line)
        if r.get("context", 16384) != args.context:
            p.error("Choose a separate output directory for each context window")
        seen.add((r["model"], r["seed"], r["case"], r["arm"]))
    catalog = {m["name"]: m for m in transfer("/api/tags")["models"]}
    for model in args.models:
        m = catalog[model]
        if "cloud" in model.lower() or m.get("remote_model") or m.get("remote_host"):
            raise ValueError("Choose an installed local model")
        for seed in args.seeds:
            trial = Trial(model, seed, args.out, m["digest"], args.context)
            for i, case in enumerate(args.cases):
                arms = (
                    args.arms[(i + seed) % len(args.arms) :]
                    + args.arms[: (i + seed) % len(args.arms)]
                )
                for arm in arms:
                    if (
                        (model, seed, case, arm) in seen
                        or (
                            arm in ("tested", "counterexample")
                            and case not in (*SQL, "outer")
                        )
                        or (arm == "calculator" and PROMPTS[case][0] != "math")
                        or (
                            arm in ("worksheet", "worksheet-compatible")
                            and PROMPTS[case][0] != "math"
                            and not case.startswith("heat")
                        )
                        or (
                            arm in ("isolated", "vote-whole", "vote-fields")
                            and case not in FIELDS
                        )
                        or (
                            arm.startswith("creative-")
                            and PROMPTS[case][0] != "creative"
                        )
                        or (
                            arm in ("worked", "worked-plus")
                            and PROMPTS[case][0] not in EXAMPLES
                        )
                    ):
                        continue
                    try:
                        result = trial.run(case, arm)
                        failure = None
                    except IncompleteAnswer as error:
                        result = ""
                        failure = str(error)
                    record = dict(
                        model=model,
                        digest=m["digest"],
                        context=args.context,
                        seed=seed,
                        case=case,
                        arm=arm,
                        answer=result,
                        passed=check(case, result),
                    )
                    if failure:
                        record["failure"] = failure
                    if arm in ("route", "route-enum") and not failure:
                        record["route"] = trial.route
                        record["route_fallback"] = trial.route_fallback
                    if arm == "vote-whole" and not failure:
                        record["samples"] = trial.vote_samples
                    with out.open("a", encoding="utf8") as f:
                        print(json.dumps(record, ensure_ascii=True), file=f)
                    print(model, seed, case, arm, record["passed"], flush=True)


if __name__ == "__main__":
    main()
