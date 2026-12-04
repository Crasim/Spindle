"""A fixed difficulty ladder. Build independent expected values from the task definitions."""

from fractions import Fraction
from itertools import combinations, groupby
import json
import re
import random

PREFIX = "SQLite table slots(room TEXT, crew TEXT, lo INTEGER, hi INTEGER) has non-null half-open bookings [lo,hi) with lo<hi and integer endpoints. "
LADDER = {
    "book1": (
        "code",
        PREFIX
        + "Return one SELECT giving each room, its earliest lo and latest hi. Ignore duplicates. SQL only.",
    ),
    "book2": (
        "code",
        PREFIX
        + "Return room, lo, hi for each maximal continuously occupied interval per room. Nesting, duplicate rows, overlaps and touching bookings occur. Merge touching intervals. SQL only.",
    ),
    "book3": (
        "code",
        PREFIX
        + "Return room, lo, hi for every maximal interval occupied by at least two DISTINCT crews simultaneously. Duplicate or overlapping bookings for the same crew count once. Merge touching qualifying segments even when the crews change. Endpoints can be billions apart. SQL only.",
    ),
    "urn1": (
        "math",
        "An urn contains three gold and six silver counters. Two are drawn uniformly without replacement. Give the probability both are gold as a reduced fraction only.",
    ),
    "urn2": (
        "math",
        "Choose urn A or B by a fair coin. A has three gold and six silver counters; B has six gold and three silver. Draw two uniformly without replacement. You learn that both were gold. Give the posterior probability of urn A as a reduced fraction only.",
    ),
    "urn3": (
        "math",
        "Choose urn A with probability one third, otherwise B. A has three gold and six silver counters; B has six gold and three silver. Draw three uniformly without replacement. A witness who sees k gold reports 'mixed' with probability k/3 if k is 1 or 2, and never otherwise. You hear 'mixed'. Give the posterior probability that the draw contained exactly one gold as a reduced fraction only.",
    ),
    "heat1": (
        "science",
        "In an insulated vessel at atmospheric pressure, mix 100 g of liquid water at 20 °C and 100 g at 60 °C. The vessel absorbs no heat; water's heat capacity is constant. At equilibrium give only JSON with temperature_c and ice_g, both numeric rounded to one decimal place.",
    ),
    "heat2": (
        "science",
        "In an insulated vessel at atmospheric pressure mix 200 g liquid water at 30 °C with 100 g ice at 0 °C. The vessel absorbs no heat. Water's specific heat is 4.20 J/(g °C), latent heat of fusion 334 J/g. At equilibrium give only JSON with temperature_c and ice_g, both numeric rounded to one decimal place.",
    ),
    "heat3": (
        "science",
        "In an insulated vessel at atmospheric pressure mix 200 g liquid water at 30 °C with 100 g ice at 0 °C. Wait for equilibrium, remove exactly half of the LIQUID mass without removing ice, then inject 10 g of saturated steam at 100 °C. The vessel absorbs no heat. Use 4.20 J/(g °C) for liquid water, 334 J/g for fusion and 2260 J/g for vaporization. After the second equilibrium give only JSON with temperature_c, ice_g and liquid_g, numeric rounded to one decimal place. Use unrounded values between stages.",
    ),
    "signal1": (
        "creative",
        "Write a 35–65 word scene on a deserted pier. A bell rings and a boat changes direction because of it. Finish with a visible action. No title.",
    ),
    "signal2": (
        "creative",
        "In exactly three sentences and 45–70 words, write a nighttime scene on a pier. A brass key is first mistaken for payment and then used to silence a bell. Make the reversal understandable through action, with no dialogue, no title and no explanation after the scene.",
    ),
    "signal3": (
        "creative",
        "Write a miniature mystery as four plain lines of a harbor log, 55–85 words total. The lines must begin, in order, with S, A, L and T. A brass key and a torn timetable should each serve as evidence for two initially plausible readings: a theft or a rescue. In the last line, an observable action settles what happened while leaving the actor's motive ambiguous. Never use the words theft, rescue, stole or saved. No heading, numbering or dialogue.",
    ),
}
PARALLEL = "Independently verify three harbor dispatch entries. A: shift intervals [start,end) in minutes are Arlo [0,8), Arlo [2,5), Bea [3,6), Bea [9,12), Cy [6,10). How many minutes have at least two DISTINCT people on shift? B: supplier A is chosen one third of the time, otherwise B. Each ships eight components, four defective for A and two defective for B. Two are drawn uniformly without replacement and both are defective. Find the posterior probability of supplier A as a reduced fraction. C: arrive at 23:58, allow at least eight minutes before boarding. Departures are 00:03, 00:07 and 00:12; the ride lasts 27 minutes. Find the earliest arrival. Return only JSON with keys minutes (integer), supplier_a (reduced fraction string), arrival (HH:MM string)."


def urn_probability(level):
    numerator = denominator = Fraction(0)
    draw = 3 if level == 3 else 2
    urns = (
        [(3, Fraction(1))]
        if level == 1
        else [
            (3, Fraction(1, 3) if level == 3 else Fraction(1, 2)),
            (6, Fraction(2, 3) if level == 3 else Fraction(1, 2)),
        ]
    )
    for gold, prior in urns:
        samples = list(combinations(range(9), draw))
        for hand in samples:
            k = sum(i < gold for i in hand)
            weight = prior / len(samples)
            if level == 2:
                weight *= int(k == 2)
            if level == 3:
                weight *= Fraction(k, 3) if k in (1, 2) else 0
            denominator += weight
            if (
                (level == 1 and k == 2)
                or (level == 2 and gold == 3)
                or (level == 3 and k == 1)
            ):
                numerator += weight
    return numerator / denominator


def heat_values(level):
    capacity = Fraction(42, 10)
    ice = 100 - 200 * capacity * 30 / 334
    if level == 1:
        return {"temperature_c": 40.0, "ice_g": 0.0}
    if level == 2:
        return {"temperature_c": 0.0, "ice_g": round(float(ice), 1)}
    mass = (300 - ice) / 2 + ice + 10
    # Relative to all remaining water at 0 C. There is enough heat to melt the ice,
    # and insufficient heat to reach boiling; the condensate also cools from 100 C.
    energy = 10 * (2260 + capacity * 100) - ice * 334
    return {
        "temperature_c": round(float(energy / (mass * capacity)), 1),
        "ice_g": 0.0,
        "liquid_g": round(float(mass), 1),
    }


BOOKINGS = [
    [("h", "a", 1, 4), ("h", "b", 2, 5)],
    [],
    [("z", "a", -2, 0), ("z", "a", 0, 5), ("z", "b", -1, 1)],
    [
        ("a", "r", 1, 9),
        ("a", "r", 2, 3),
        ("a", "r", 1, 9),
        ("a", "s", 4, 8),
        ("a", "t", 8, 11),
        ("b", "q", 0, 1),
    ],
    [
        ("x", "r", 1, 4),
        ("x", "s", 2, 3),
        ("x", "t", 4, 8),
        ("x", "u", 3, 5),
        ("x", "v", 8, 10),
    ],
    [
        ("x", "q", -1000000000, 1000000000),
        ("x", "z", -3, 3),
        ("y", "a", 0, 8),
        ("y", "a", 1, 7),
    ],
    [
        ("d", "x", 1, 9),
        ("d", "y", 2, 3),
        ("d", "z", 5, 7),
        ("f", "a", 0, 2),
        ("f", "a", 7, 9),
    ],
]


def generated_bookings(seed):
    rng = random.Random(seed)
    result = []
    for _ in range(14):
        lo = rng.randrange(-10, 11)
        booking = (
            rng.choice(("a", "b")),
            rng.choice(("u", "v", "w")),
            lo,
            lo + rng.randrange(1, 7),
        )
        result.append(booking)
        if rng.randrange(4) == 0:
            result.append(booking)
    return result


BOOKINGS.extend(generated_bookings(i) for i in range(12))
DEV_BOOKINGS = [
    ("dock", "one", 1, 6),
    ("dock", "one", 2, 3),
    ("dock", "two", 4, 7),
    ("dock", "three", 6, 8),
]


def booking_rows(level, rows):
    result = []
    for room, local in groupby(sorted(rows), key=lambda r: r[0]):
        bookings = list(local)
        edges = sorted({n for _, _, a, b in bookings for n in (a, b)})
        if level == 1:
            result.append((room, edges[0], edges[-1]))
            continue
        for a, b in zip(edges, edges[1:]):
            crews = {c for _, c, lo, hi in bookings if lo <= a < hi}
            if len(crews) < level - 1:
                continue
            if result and result[-1][0] == room and result[-1][2] == a:
                result[-1] = (room, result[-1][1], b)
            else:
                result.append((room, a, b))
    return result


def frontier_check(case, text, word_count, bare_fraction):
    level = int(case[-1])
    if case.startswith("urn"):
        return bare_fraction(text) == str(urn_probability(level))
    if case.startswith("heat"):
        try:
            obj = json.loads(text)
        except ValueError:
            return False
        return (
            isinstance(obj, dict)
            and all(type(v) in (int, float) for v in obj.values())
            and obj == heat_values(level)
        )
    if case.startswith("signal"):
        if level == 1:
            return 35 <= word_count <= 65
        if level == 2:
            return (
                45 <= word_count <= 70 and len(re.findall(r"[.!?]+(?=\s|$)", text)) == 3
            )
        lines = [x.strip() for x in text.splitlines() if x.strip()]
        return (
            55 <= word_count <= 85
            and "".join(x[0] for x in lines) == "SALT"
            and not re.search(r"\b(theft|rescue|stole|saved)\b", text, re.I)
        )
    raise ValueError(case)
