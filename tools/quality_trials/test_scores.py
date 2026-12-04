import unittest
from unittest.mock import patch
from pathlib import Path

from cases import PROMPTS, check, sql_check
from run import (
    combine_direct_samples,
    exact_fraction,
    evaluate_sheet,
    Trial,
    ROUTE_FORMAT,
)
from summarize import paired
from frontier_tasks import booking_rows, DEV_BOOKINGS
from frontier_report import substantive_success, success


class ScoreTests(unittest.TestCase):
    def test_votes_share_samples_and_break_ties_in_sample_order(self):
        import json

        fields = [("x", "integer"), ("y", "integer"), ("z", "integer")]
        samples = ['{"x":0,"y":1,"z":1}', '{"x":1,"y":0,"z":1}', '{"x":1,"y":1,"z":0}']
        self.assertEqual(
            json.loads(combine_direct_samples(samples, fields, True)),
            dict(x=1, y=1, z=1),
        )
        self.assertEqual(
            json.loads(combine_direct_samples(samples, fields, False)),
            json.loads(samples[0]),
        )
        self.assertEqual(
            combine_direct_samples(["invalid", "{}", ""], fields, True), "invalid"
        )

    def test_experimental_design_letter_list(self):
        for choices in ("BCF", "B, C, F", "B, C, and F"):
            self.assertTrue(check("trial", choices + ". Light confounds feed."))
        self.assertFalse(check("trial", "B, C, F, and D. Light confounds feed."))

    def test_correct_reasoning_separate_from_requested_format(self):
        row = {
            "case": "urn3",
            "answer": r"After conditioning, the final probability is $\frac{3}{11}$.",
        }
        self.assertTrue(substantive_success(row))
        self.assertFalse(success(row))
        row["answer"] = "An intermediate probability is 3/11, so the final answer is 0."
        self.assertFalse(substantive_success(row))

    def test_route_selection_and_fallback(self):
        trial = Trial("unused", 17, Path("."), "unused")
        with patch.object(
            trial, "call", side_effect=["not a route", "original answer"]
        ) as calls:
            self.assertEqual(trial.run("draw", "route"), "original answer")
            self.assertTrue(trial.route_fallback)
            self.assertEqual(calls.call_count, 2)
        with patch.object(
            trial, "call", side_effect=["skill", "guided answer"]
        ) as calls:
            self.assertEqual(trial.run("draw", "route-enum"), "guided answer")
            self.assertFalse(trial.route_fallback)
            self.assertEqual(calls.call_args_list[0].args[2], ROUTE_FORMAT)
            self.assertIn("Task guide", calls.call_args_list[1].args[0])

    def test_frontier_reference_values(self):
        for case, fraction in (("urn1", "1/12"), ("urn2", "1/6"), ("urn3", "3/11")):
            self.assertTrue(check(case, fraction))
        self.assertTrue(check("heat2", '{"temperature_c":0.0,"ice_g":24.6}'))
        self.assertTrue(
            check("heat3", '{"temperature_c":25.7,"ice_g":0,"liquid_g":172.3}')
        )
        self.assertFalse(
            check("heat3", '{"temperature_c":25.7,"ice_g":0,"liquid_g":160}')
        )
        self.assertEqual(booking_rows(3, DEV_BOOKINGS), [("dock", 4, 7)])
        self.assertEqual(
            booking_rows(
                3,
                [
                    ("x", "a", 0, 8),
                    ("x", "a", 0, 8),
                    ("x", "b", 0, 1),
                    ("x", "c", 7, 9),
                ],
            ),
            [("x", 0, 1), ("x", 7, 8)],
        )
        self.assertTrue(
            check("book1", "SELECT room,MIN(lo),MAX(hi) FROM slots GROUP BY room")
        )

    def test_newest_non_null_then_tie(self):
        query = """WITH ranked AS (
        SELECT sensor, tick, value, ROW_NUMBER() OVER (
          PARTITION BY sensor ORDER BY tick DESC, value DESC) AS n
        FROM readings WHERE value IS NOT NULL)
        SELECT sensor, tick, value FROM ranked WHERE n=1"""
        self.assertTrue(check("latest", query))
        weak = "SELECT sensor, MAX(tick), value FROM readings GROUP BY sensor"
        self.assertTrue(sql_check("latest", weak, smoke=True)[0][0])
        self.assertFalse(sql_check("latest", weak, edge=True)[0][0])
        self.assertTrue(sql_check("latest", query, edge=True)[0][0])
        self.assertFalse(check("latest", weak))
        self.assertFalse(check("latest", "DELETE FROM readings"))

    def test_ordered_runs_and_zero_counts(self):
        self.assertTrue(
            check(
                "gaps",
                """WITH v AS (SELECT DISTINCT day FROM visits),
          t AS (SELECT day, day-ROW_NUMBER() OVER (ORDER BY day) AS grp FROM v)
          SELECT MIN(day), MAX(day) FROM t GROUP BY grp ORDER BY MIN(day)""",
            )
        )
        self.assertTrue(
            check(
                "outer",
                """SELECT t.id,COUNT(r.team_id) FROM teams t
          LEFT JOIN runs r ON r.team_id=t.id AND r.status='ok' GROUP BY t.id""",
            )
        )
        stock = "SELECT sku,-SUM(change) FROM ledger GROUP BY sku HAVING SUM(change)<0"
        self.assertTrue(check("stock", stock))
        self.assertTrue(sql_check("stock", stock, edge=True)[0][0])

    def test_python_expression_without_running_model_code(self):
        self.assertTrue(check("dial", "((b-a+(n-1)//2)%n)-(n-1)//2"))
        self.assertFalse(check("dial", "(b-a)%n"))
        self.assertFalse(check("dial", "open('test')"))

    def test_calculator_and_math_format(self):
        self.assertEqual(
            evaluate_sheet(
                '{"steps":[{"name":"pairs","expr":"comb(5,2)"}],"outputs":[{"name":"value","expr":"3/pairs"}]}',
                ["value"],
                True,
            ),
            "3/10",
        )
        with self.assertRaises(ValueError):
            evaluate_sheet(
                '{"steps":[],"outputs":[{"name":"unrequested","expr":"1"}]}',
                ["value"],
                True,
            )
        self.assertEqual(str(exact_fraction("2+(1-1/4-2*(1/6-1/10))*6")), "57/10")
        with self.assertRaises(ValueError):
            exact_fraction("open('file')")
        for case, fraction in {"tank": "57/10", "draw": "1/6", "mix": "62/7"}.items():
            self.assertTrue(check(case, fraction))
            self.assertFalse(check(case, "The result is " + fraction))
        self.assertTrue(check("mix", r"$\frac{62}{7}$"))
        self.assertFalse(check("mix", "124 / 14"))

    def test_separate_automatic_and_semantic_scores(self):
        self.assertIsNone(check("pulse", "A different medium."))
        self.assertFalse(check("trial", "B C F A"))
        self.assertTrue(check("trial", "B, C, F. Both factors were changed."))
        self.assertTrue(
            check("audit", '{"dollars":10,"arrival":"00:33","silver":"1/3"}')
        )

    def test_paired_wins_and_losses_omit_unmatched_answers(self):
        rows = {
            ("local", 1, "draw", "direct"): {"answer": "1/2"},
            ("local", 1, "draw", "skill"): {"answer": "1/6"},
            ("local", 2, "draw", "skill"): {"answer": "1/6"},
            ("local", 1, "tank", "direct"): {"answer": "57/10"},
            ("local", 1, "tank", "skill"): {"answer": "1/6"},
        }
        for (_, _, case, _), row in rows.items():
            row["case"] = case
        self.assertEqual(paired(rows, "direct", "skill", PROMPTS), (1, 0, 1))


if __name__ == "__main__":
    unittest.main()
