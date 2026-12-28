"""Independent controls for D35 line review and S71 finite-corpus arithmetic."""
from hashlib import sha256
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import m7_authoring as bench
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_authoring as bench


class PublishedExamples(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.source = bench.m7_api.D35.read_text(encoding="utf-8")
        cls.report = bench.review(cls.source)

    def test_all_six_fences_once_including_helpers_and_full_cook(self):
        tasks = self.report["tasks"]
        self.assertEqual([t["id"] for t in tasks], [f"B{i}" for i in range(1, 9)])
        self.assertEqual([(t["intent"], t["loc"]) for t in tasks],
                         [(7, 11), (12, 14), (16, 23), (3, 4), (3, 4), (9, 15), (11, 15), (12, 13)])
        self.assertEqual([t["lines"][0]["text"].split("(")[0] for t in tasks[3:6]],
                         ["Stage.ui.bind_target", "Stage.foley.bind_receipt", "Stage.events.tick_receipts"])
        api = bench.m7_api
        blocks = api.examples()
        cook, = [s for s in blocks if s.startswith("--!strict\n--@cook\n")]
        test, = [s for s in blocks if s.startswith("--!strict\n--@test\n")]
        sources = [api.starter("sim"), api.surge_example(blocks), api.quest_example(blocks),
                   api.receipt_example(blocks), cook, test]
        expected = []
        for body in sources:
            start = self.source.count("\n", 0, self.source.index(body)) + 1
            expected.extend((sha256(body.encode()).hexdigest(), start, i, line)
                            for i, line in enumerate(body.splitlines()[2:], start + 2) if line.strip())
        self.assertEqual([(t["block_sha256"], t["block_start"], r["line"], r["text"])
                          for t in tasks for r in t["lines"]], expected)

    def test_each_mark_has_an_independent_source_witness(self):
        _, index = bench.m7_api.inventory()
        for task in self.report["tasks"]:
            for row in task["lines"]:
                text, kind = row["text"].strip(), row["kind"]
                with self.subTest(line=text):
                    if kind == "-":
                        self.assertRegex(text, r"^(end|[}]|local function |if .* then return end$)")
                    elif kind == "P":
                        self.assertEqual(text, "return ev.phase == 1 and ev.health > 0")
                    elif kind == "F":
                        self.assertRegex(text, r"^(?:\{ )?[\w.]+ \+?= ")
                    else:
                        calls = re.findall(r"(?:\b[A-Z]\w*(?:\.\w+)+|\btx?:\w+|:\w+)\(", text)
                        self.assertTrue(calls)
                        names = [index[call[:-1].lower()]["canonical_member"] for call in calls]
                        if all(name.startswith(("Test.", "t:")) for name in names):
                            self.assertEqual(kind, "T")
                        elif all(name in (":atomic", ":run", ":where", ":each", "Tx.run") for name in names):
                            self.assertEqual(kind, "B")
                        else:
                            self.assertEqual(kind, "D")

    def test_edits_cannot_inherit_an_old_review(self):
        knell = bench.m7_api.starter("sim")
        fence = "```luau\n" + knell + "```"
        for changed in (f"<!--\n{fence}\n-->", fence + "\n" + fence, fence.replace(" > 0", " < 0"),
                        fence.replace("--@sim", "--@stage"), fence.replace(" then return", " then\nreturn")):
            with self.assertRaisesRegex(ValueError, "B1"):
                bench.review(self.source.replace(fence, changed))

    def test_integer_threshold_and_sensitivity_to_presentation(self):
        totals = self.report["totals"]
        self.assertEqual((totals["intent"], totals["loc"], totals["min_intent"]), (73, 99, 68))
        self.assertEqual(totals["without_wiring_or_test_only"], 55)
        expanded = totals["expanded_guards"]
        self.assertEqual((expanded["intent"], expanded["loc"], expanded["min_intent"]), (73, 109, 75))
        self.assertFalse(expanded["at_least_68_4_percent"])
        self.assertFalse(bench.targets(152, 103)["at_least_68_4_percent"])
        self.assertTrue(bench.targets(152, 104)["at_least_68_4_percent"])
        self.assertFalse(bench.targets(153, 153)["within_152"])


class PairedCounts(unittest.TestCase):
    def setUp(self):
        self.rows = [[case, trial, "pass"] for case in range(1, 501) for trial in range(1, 11)]
        for row in self.rows[:17]:
            row[2:] = ["fail", "pass"]
        self.rows[17][2:] = ["fail", "timeout"]
        self.rows[18][2:] = ["timeout"]

    def test_exact_boundary_and_each_independent_veto(self):
        result = bench.tally(self.rows[::-1])
        self.assertTrue(result["meets_counts_and_safety"])
        self.assertEqual((result["first"], result["cumulative"]), (4981, 4998))
        self.assertEqual(result["first_failures"], [r[:2] for r in self.rows[:19]])
        self.assertEqual(result["cumulative_failures"], [[2, 8], [2, 9]])
        for i, outcomes in [(19, ["fail", "pass"]), (0, ["fail"]), (0, ["unsafe", "pass"]),
                            (17, ["fail", "unsafe"])]:
            changed = self.rows.copy()
            changed[i] = self.rows[i][:2] + outcomes
            self.assertFalse(bench.tally(changed)["meets_counts_and_safety"])

    def test_reject_incomplete_or_unpaired_evidence(self):
        for row in ([1, 2, "pass"], [True, 1, "pass"], [1, 0, "pass"], [501, 1, "pass"],
                    [1, 1, "skip"], [1, 1, "pass", "pass"], [1, 1, "fail", "fail", "pass"]):
            with self.assertRaises(ValueError):
                bench.tally([row] + self.rows[1:])
        with self.assertRaisesRegex(ValueError, "4999"):
            bench.tally(self.rows[:-1])

    def test_cli_distinguishes_no_run_from_a_supplied_miss(self):
        cmd = [sys.executable, "-IB", bench.__file__, "--json"]
        with tempfile.TemporaryDirectory() as temp:
            report = json.loads(subprocess.check_output(cmd, cwd=temp))
            self.assertIn("Provisional", report["status"])
            self.assertIsNone(report["s71"]["tally"])
            self.rows[0][2:] = ["unsafe", "pass"]
            path = Path(temp) / "synthetic.json"
            path.write_text(json.dumps(self.rows), encoding="utf-8")
            run = subprocess.run([*cmd, "--trials", path], cwd=temp, capture_output=True)
            self.assertEqual(run.returncode, 1, run.stderr)
            self.assertEqual(json.loads(run.stdout)["s71"]["tally"]["unsafe"], [[1, 1]])


if __name__ == "__main__":
    unittest.main()
