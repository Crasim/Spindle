"""Synthetic quality tasks. Only PROMPTS are visible to the answering model."""

import ast
import operator
import json
import re
import sqlite3
from contextlib import closing
from fractions import Fraction
from frontier_tasks import (
    LADDER,
    BOOKINGS,
    DEV_BOOKINGS,
    PARALLEL,
    booking_rows,
    frontier_check,
)

PROMPTS = {
    "latest": (
        "code",
        "In SQLite, readings(sensor TEXT, tick INTEGER, value REAL) has non-null sensor and tick. Return one SELECT for the newest non-null value for each sensor, larger value wins equal ticks, duplicates collapse. Output sensor, tick, value. SQL only.",
    ),
    "gaps": (
        "code",
        "In SQLite, visits(day INTEGER NOT NULL) contains integer day numbers and duplicates. Return one SELECT yielding start_day, end_day for every maximal run of consecutive distinct days, ordered by start_day. SQL only.",
    ),
    "draw": (
        "math",
        "A bag holds 5 red and 3 blue counters. Take two without replacement. You are told at least one is blue. What is the probability both are blue? Give only the reduced fraction.",
    ),
    "tank": (
        "math",
        "A tank starts one quarter full. Inlet A adds one sixth of a tank per hour and a drain removes one tenth per hour. Both run for two hours, then the drain closes and A continues. How many hours from the start until full? Return only a reduced fraction.",
    ),
    "pressure": (
        "science",
        "Two identical sealed syringes have freely sliding pistons and the same amount of ideal gas. A is slowly warmed from 300 K to 330 K under constant external pressure; B is warmed identically but its piston is locked. Compare A's final volume and pressure with their starting values, and likewise B's. Return a JSON object of final/initial ratios with keys a_volume, a_pressure, b_volume, b_pressure. Then give one sentence explaining the contrast.",
    ),
    "trial": (
        "science",
        "Moths in a bright room received feed X, moths in a dark room feed Y. Growth was higher in the bright room. The goal is to isolate feed effects and test whether light changes the feed effect. Pick all necessary design elements: A keep original groups and add replicates; B cross both feeds with both light levels; C randomize animals within matched blocks; D give only feed X in the dark; E use one room per light level and treat individual moths as independent light replicates; F independently replicate the light treatment across rooms. Return the chosen letters alphabetically, then one sentence explaining why the original comparison cannot identify the feed effect.",
    ),
    "ferry": (
        "creative",
        "Write a 45–65 word scene at the last ferry. Two estranged siblings reconcile without dialogue. A bent spoon must cause the turning point. End with an action the reader can see. No title.",
    ),
    "museum": (
        "creative",
        "Write a 45–65 word museum label for a future civilization that misidentifies a kitchen whisk. Keep the curator perfectly sincere. Give one visible feature that supports the mistaken interpretation and a second detail that lets the reader see the mistake. Never use the words whisk, kitchen, egg, or alien. No title.",
    ),
    "handoff": (
        "mixed",
        "Three independent entries in a lab handover need checking. A: 12 mL of 0.5 M salt solution is diluted to 60 mL; give the final molarity. B: a job starts at 23:48 and lasts 37 minutes; give the finish time in HH:MM. C: 3 identical red and 2 identical blue tiles in a row; give the number of distinct arrangements. Return only a JSON object with keys molarity (number), finish (string), arrangements (integer).",
    ),
    "audit": (
        "mixed",
        "Audit three independent dispatch records. A: invoice events (id, revision, dollars) are (p,2,7),(q,1,8),(p,1,12),(p,2,7),(r,4,0),(q,2,3). Sum each id's latest amount exactly once. B: a train arrives 23:58, and transfer requires at least 7 minutes. Departures are 00:03, 00:05 and 00:14; the ride takes 28 minutes. Find earliest destination arrival. C: choose two distinct tickets uniformly from four gold and three silver. Given that they have the same color, what is the probability of two silver? Return only JSON with keys dollars (integer), arrival (HH:MM string) and silver (reduced fraction string).",
    ),
    "outer": (
        "code",
        "SQLite tables teams(id INTEGER PRIMARY KEY) and runs(team_id INTEGER, status TEXT) track attempts. Return one SELECT yielding each team id and its number of successful attempts, including zero for teams with no successes or no attempts. A success is status 'ok'. SQL only.",
    ),
    "mix": (
        "math",
        "A club's junior group has 15 members averaging 8 points and its senior group has 9 averaging 12 points. Three seniors with a total of 42 points leave the club. What is the average for the remaining members? Return only a reduced fraction.",
    ),
    "pulse": (
        "science",
        "In a vacuum chamber a sensor is 600 m from a simultaneous light flash and sound pulse. Outside the chamber the same experiment is repeated in still air. Which pulse reaches the sensor first in each run, and does the other ever arrive? Use one sentence per run, with the medium's role clear.",
    ),
    "tram": (
        "creative",
        "Write 45–65 words of gentle comedy on a silent tram. A ticket punch must solve an argument between two strangers. Avoid dialogue and the word ticket. End on an observable action. No title.",
    ),
    "dial": (
        "python",
        "Write one Python integer expression using a, b and n for the shortest signed number of clicks from position a to position b on a circular dial of size n. Positions are 0 to n-1; increasing positions are positive. If both directions tie, choose positive. n can be odd or even, at least 2. Expression only.",
    ),
}
SKILLS = {
    "code": "SQLite query craft. Work from the supplied schema and SQLite dialect. Decide what one result row represents. Order filtering, grouping and tie handling to preserve that meaning. Trace a duplicate and two groups before returning the single query.",
    "math": "Quantitative problem solving. Identify the event or quantity requested and its units. Define the reference set or initial condition, keep intermediate quantities exact, and cross-check the final result by a second computation or boundary condition. Return only the requested form.",
    "science": "Experimental and physical reasoning. List what is held constant versus varied. Map each observation to the comparison it supports. Check conservation or variable control, replication and alternative explanations where applicable. State only the conclusions licensed by the setup.",
    "creative": "Short fiction and voice. Choose one precise physical detail that does narrative work. Let an observable action carry the change in relationship or meaning. Read the ending from the audience's perspective. Preserve the requested form, length, voice and exclusions.",
    "mixed": "For a handover, solve each independent entry using its own units, check arithmetic and boundary crossings, and then validate the requested field names and types.",
    "python": "Use the supplied interface exactly. Trace a small ordinary input, a boundary input and a tie before finalizing. Check language-specific integer behavior and the requested return type.",
}
# Tiny reference cards with examples from different situations. These deliberately
# supply reusable domain knowledge; they are distinct from the procedural guides.
EXAMPLES = {
    "code": """In SQLite a window function attaches a value to each row. To pick the first runner in each heat, compute ROW_NUMBER() OVER (PARTITION BY heat ORDER BY elapsed, bib) and filter rn = 1 in an outer query. Use a distinct subquery when duplicates change the definition of a row. With an outer join COUNT(right.non_null_key) counts matches and COUNT(*) counts the preserved left row too. Use only syntax supported by SQLite.""",
    "math": """For a conditional probability calculate count(target AND evidence)/count(evidence) using equally likely outcomes. If order is irrelevant count unordered pairs consistently. For rates keep the start, change and remaining quantity in the same units. Example: a 40 L vessel starting with 10 L, gaining 6 L and losing 2 L, ends with 14 L. For averages update the total and the population separately. Check bounds before formatting.""",
    "science": """Choose the governing principle before making a comparison. For a fixed amount of ideal gas PV/T stays constant with T in kelvin. Identify which of P and V can change in the stated apparatus. For causal experiments distinguish the subject measured from the unit assigned a treatment: plants sharing one lamp do not independently replicate that lamp. Factorial designs can distinguish main effects from interactions. Distinguish wave speed from whether the medium supports propagation at all.""",
    "creative": """For a tight word limit draft toward its midpoint in four or five sentences. Give the prop a physical affordance: for instance, a creased map could wedge a rattling window. Let a changed gesture reveal the relationship. For a fictional cataloguer, make an inference from one visible detail and let another detail quietly contradict it. Keep the explanation outside the finished piece. Check exclusions and the last image.""",
    "python": "Python floor division rounds down. For example -3//2 is -2 and -3%2 is 1. Prefer integer arithmetic when the interface promises an integer. Compare an odd and an even size before choosing the boundary convention.",
}
# Public smoke cases can inform repair. Other rows and expected answers stay with the evaluator.
SQL = {
    "latest": (
        "readings(sensor TEXT, tick INTEGER, value REAL)",
        [
            ([("a", 1, 9), ("a", 2, 3), ("b", 1, 4)], [("a", 2, 3), ("b", 1, 4)]),
            ([], []),
            ([("a", 2, None), ("a", 1, 3)], [("a", 1, 3)]),
            ([("x", 4, 6), ("x", 4, 6), ("x", 4, 3)], [("x", 4, 6)]),
            ([("b", 1, None)], []),
            ([("q", -2, 9), ("q", -1, -3), ("z", 3, 0)], [("q", -1, -3), ("z", 3, 0)]),
        ],
    ),
    "gaps": (
        "visits(day INTEGER NOT NULL)",
        [
            ([(1,), (2,), (4,)], [(1, 2), (4, 4)]),
            ([], []),
            ([(4,), (4,), (5,), (8,), (8,)], [(4, 5), (8, 8)]),
            ([(-2,), (0,), (-1,), (3,)], [(-2, 0), (3, 3)]),
            ([(8,)], [(8, 8)]),
            ([(9,), (3,), (11,), (10,), (4,), (7,)], [(3, 4), (7, 7), (9, 11)]),
        ],
    ),
}
OUTER = [
    ([1, 2], [(1, "ok"), (1, "ok")], [(1, 2), (2, 0)]),
    ([], [], []),
    ([1], [], [(1, 0)]),
    ([2], [(2, "bad"), (2, None)], [(2, 0)]),
    (
        [1, 3, 8],
        [(8, "ok"), (8, "ok"), (1, "bad"), (8, "bad"), (7, "ok")],
        [(1, 0), (3, 0), (8, 2)],
    ),
]


def uncode(answer):
    m = re.fullmatch(r"```[^\n]*\n(.*?)\n?```", answer.strip(), re.S)
    return m[1].strip() if m else answer.strip()


PROMPTS["stock"] = (
    "code",
    "In SQLite ledger(sku TEXT NOT NULL, change INTEGER) contains signed stock movements. Each row counts, even exact duplicates. For each SKU whose total is strictly negative return sku and its positive deficit. Ignore missing movement amounts. Return one SELECT only.",
)
SQL["stock"] = (
    "ledger(sku TEXT NOT NULL, change INTEGER)",
    [
        ([("a", -2), ("b", 4)], [("a", 2)]),
        ([], []),
        ([("x", None)], []),
        ([("d", -3), ("d", -3), ("d", 1), ("k", -3), ("k", 3)], [("d", 5)]),
        ([("q", 2), ("q", -8), ("m", -1), ("z", 9), ("m", None)], [("q", 6), ("m", 1)]),
    ],
)

# Development counterexamples may be given to the solver. They never occur in the held-out score.
EDGE = {
    "latest": (
        [
            ("north", 8, 2),
            ("north", 9, None),
            ("south", 4, 7),
            ("south", 4, 7),
            ("south", 4, 3),
        ],
        [("north", 8, 2), ("south", 4, 7)],
    ),
    "gaps": ([(12,), (10,), (10,), (14,), (11,)], [(10, 12), (14, 14)]),
    "outer": (
        ([12, 15, 18], [(12, "bad"), (15, "ok"), (15, "ok")]),
        [(12, 0), (15, 2), (18, 0)],
    ),
    "stock": (
        [("r", -4), ("r", -4), ("r", 3), ("s", -1), ("s", 2), ("t", None)],
        [("r", 5)],
    ),
}


PROMPTS.update(LADDER)
PROMPTS["dispatch3"] = ("mixed", PARALLEL)
for level in (1, 2, 3):
    name = f"book{level}"
    SQL[name] = (
        "slots(room TEXT, crew TEXT, lo INTEGER, hi INTEGER)",
        [(rows, booking_rows(level, rows)) for rows in BOOKINGS],
    )
    EDGE[name] = (DEV_BOOKINGS, booking_rows(level, DEV_BOOKINGS))


def sql_check(case, answer, smoke=False, edge=False):
    schema, examples = SQL.get(case, ("", []))
    if case == "outer":
        examples = [((teams, runs), expected) for teams, runs, expected in OUTER]
    query = uncode(answer)
    results = []
    fixtures = [EDGE[case]] if edge else examples[:1] if smoke else examples[1:]
    for data, expected in fixtures:
        with closing(sqlite3.connect(":memory:")) as db:
            if case == "outer":
                db.execute("CREATE TABLE teams(id INTEGER PRIMARY KEY)")
                db.execute("CREATE TABLE runs(team_id INTEGER,status TEXT)")
                db.executemany("INSERT INTO teams VALUES (?)", [(t,) for t in data[0]])
                db.executemany("INSERT INTO runs VALUES (?,?)", data[1])
            else:
                db.execute("CREATE TABLE " + schema)
            if case != "outer" and data:
                db.executemany(
                    "INSERT INTO "
                    + schema.split("(")[0]
                    + " VALUES ("
                    + ",".join("?" * len(data[0]))
                    + ")",
                    data,
                )
            db.execute("PRAGMA query_only=ON")
            db.setlimit(sqlite3.SQLITE_LIMIT_LENGTH, 1_000_000)

            def authorize(op, arg1, arg2, *_):
                if op == sqlite3.SQLITE_FUNCTION and arg2 not in (
                    "load_extension",
                    "readfile",
                    "writefile",
                ):
                    return sqlite3.SQLITE_OK
                return (
                    sqlite3.SQLITE_OK
                    if op
                    in (
                        sqlite3.SQLITE_SELECT,
                        sqlite3.SQLITE_READ,
                        sqlite3.SQLITE_RECURSIVE,
                    )
                    else sqlite3.SQLITE_DENY
                )

            db.set_authorizer(authorize)
            budget = iter(range(1000))
            db.set_progress_handler(lambda: next(budget, None) is None, 1000)
            try:
                rows = db.execute(query).fetchmany(len(expected) + 1)
                same = (
                    rows == expected
                    if case == "gaps"
                    else sorted(rows, key=repr) == sorted(expected, key=repr)
                )
                # SQLite may return 3 or 3.0. Tuple equality is numeric.
                results.append(
                    (same, "pass" if same else f"rows {rows!r}, expected {expected!r}")
                )
            except (ValueError, sqlite3.Error) as error:
                results.append((False, str(error)[:200]))
    return results


def words(answer):
    return re.findall(r"\b[^\W_]+(?:[’'-][^\W_]+)*\b", answer)


def dial_check(answer):
    binary = {
        ast.Add: operator.add,
        ast.Sub: operator.sub,
        ast.Mult: operator.mul,
        ast.Mod: operator.mod,
        ast.FloorDiv: operator.floordiv,
        ast.Div: operator.truediv,
    }
    compare = {
        ast.Eq: operator.eq,
        ast.NotEq: operator.ne,
        ast.Gt: operator.gt,
        ast.GtE: operator.ge,
        ast.Lt: operator.lt,
        ast.LtE: operator.le,
    }

    def value(node, env):
        if isinstance(node, ast.Name):
            return env[node.id]
        if (
            isinstance(node, ast.Constant)
            and type(node.value) is int
            and abs(node.value) < 1000
        ):
            return node.value
        if isinstance(node, ast.BinOp):
            return binary[type(node.op)](value(node.left, env), value(node.right, env))
        if isinstance(node, ast.UnaryOp) and isinstance(node.op, (ast.UAdd, ast.USub)):
            return value(node.operand, env) * (
                1 if isinstance(node.op, ast.UAdd) else -1
            )
        if isinstance(node, ast.Compare) and len(node.ops) == 1:
            return compare[type(node.ops[0])](
                value(node.left, env), value(node.comparators[0], env)
            )
        if isinstance(node, ast.IfExp):
            return value(node.body if value(node.test, env) else node.orelse, env)
        if (
            isinstance(node, ast.Call)
            and isinstance(node.func, ast.Name)
            and not node.keywords
        ):
            return {"min": min, "max": max, "abs": abs, "int": int}[node.func.id](
                *(value(arg, env) for arg in node.args)
            )
        raise ValueError("Outside the supported arithmetic subset")

    try:
        expr = ast.parse(uncode(answer).strip("`"), mode="eval").body
        if len(list(ast.walk(expr))) > 100:
            return False
        for n in range(2, 18):
            for a in range(n):
                for b in range(n):
                    got = value(expr, dict(a=a, b=b, n=n))
                    f = (b - a) % n
                    if type(got) is not int or got != (f if f <= n - f else f - n):
                        return False
        return True
    except (KeyError, ValueError, SyntaxError, ArithmeticError, TypeError):
        return False


def bare_fraction(text):
    """Ignore display markup around a lone fraction, while preserving reduction and format."""
    s = text.strip()
    for left, right in (
        ("**", "**"),
        ("\x60", "\x60"),
        ("$$", "$$"),
        ("$", "$"),
        (r"\(", r"\)"),
        (r"\[", r"\]"),
    ):
        if s.startswith(left) and s.endswith(right):
            s = s[len(left) : -len(right)].strip()
    boxed = re.fullmatch(r"\\boxed\{(.+)\}", s, re.S)
    if boxed:
        s = boxed[1].strip()
    tex = re.fullmatch(r"\\(?:d?frac|tfrac)\s*\{(-?\d+)\}\s*\{(\d+)\}", s)
    if tex:
        return f"{tex[1]}/{tex[2]}"
    return re.sub(r"\s*[/⁄]\s*", "/", s)


def final_fraction(text):
    """Recognize an explicit final numeric answer even when surrounding prose violates the format."""
    numeric = re.sub(r"\\(?:d?frac|tfrac)\s*\{(-?\d+)\}\s*\{(\d+)\}", r"\1/\2", text)
    matches = list(re.finditer(r"(?<![\d./])(-?\d+)\s*[/⁄]\s*(\d+)(?![\d/])", numeric))
    if not matches:
        return None
    last = matches[-1]
    # Exclude an intermediate fraction followed by another number, calculation or claim.
    suffix = numeric[last.end() :]
    suffix = re.sub(
        r"\\(?:right|end|boxed|mathrm|text)|(?:hours?|points?|probability|of the time|therefore|exactly)",
        "",
        suffix,
        flags=re.I,
    )
    if re.search(r"[a-zA-Z0-9=+*/]", suffix):
        return None
    try:
        return Fraction(int(last[1]), int(last[2]))
    except ZeroDivisionError:
        return None


def check(case, answer):
    s = uncode(answer)
    if case == "dial":
        return dial_check(s)
    if case in SQL or case == "outer":
        return all(ok for ok, _ in sql_check(case, answer))
    if case in LADDER:
        return frontier_check(case, s, len(words(s)), bare_fraction)
    if case in ("tank", "draw", "mix"):
        expected = {
            "tank": Fraction(2)
            + (1 - Fraction(1, 4) - 2 * (Fraction(1, 6) - Fraction(1, 10))) * 6,
            "mix": Fraction(15 * 8 + 9 * 12 - 42, 15 + 9 - 3),
            "draw": Fraction(3, 28 - 10),
        }[case]
        return bare_fraction(s) == str(expected)
    if case in ("pressure", "handoff", "audit", "dispatch3"):
        try:
            pos = s.index("{")
            obj, n = json.JSONDecoder().raw_decode(s[pos:])
            if not isinstance(obj, dict) or any(
                isinstance(v, bool) for v in obj.values()
            ):
                return False
            if case in ("handoff", "audit", "dispatch3"):
                target = {
                    "handoff": {"molarity": 0.1, "finish": "00:25", "arrangements": 10},
                    "audit": {"dollars": 10, "arrival": "00:33", "silver": "1/3"},
                    "dispatch3": {
                        "minutes": 6,
                        "supplier_a": "3/4",
                        "arrival": "00:34",
                    },
                }[case]
                return s[:pos].strip() == s[pos + n :].strip() == "" and obj == target
            return obj == {
                "a_volume": 1.1,
                "a_pressure": 1,
                "b_volume": 1,
                "b_pressure": 1.1,
            }
        except (ValueError, TypeError):
            return False
    if case == "trial":
        return (
            re.match(
                r"^[\s*\x60\[]*B[\s,;]*C[\s,;]*(?:and\s+)?F\b"
                r"(?![\s,;]+(?:and\s+)?[A-F]\b)",
                s,
            )
            is not None
        )
    if case == "pulse":
        return None  # Needs a semantic grade for both media, see the blind review.
    return (
        45 <= len(words(s)) <= 65
        and (
            case != "museum"
            or not re.search(r"\b(?:whisk|kitchen|egg|alien)\b", s, re.I)
        )
        and (case != "tram" or not re.search(r"\bticket\b", s, re.I))
    )
