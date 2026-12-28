"""D20/D41. A Studio review set covers local signatures, never every joint case."""
from collections import Counter
from dataclasses import replace
from itertools import combinations, product
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_valley
    from .valley import coverage as c, review, start
    from .test_m7_valley_lab import expected
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import m7_valley
    from valley import coverage as c, review, start
    from test_m7_valley_lab import expected


class Signatures(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.projection = c.project()
        cls.cover = cls.projection.cover()
        cls.masks = tuple(row.support for row in cls.projection.cells)
        cls.domain = cls.projection.survey.cube.full

    def test_minimum_supplement_for_the_fixed_cover(self):
        report = m7_valley.run(m7_valley.parse(["cover", "--contrasts"]))
        self.assertEqual(report["cases"], self.cover.cases)
        plan = report["contrasts"]
        self.assertEqual((plan["fixed_count"], plan["minimum_added"], plan["total"]), (78, 16, 94))
        self.assertEqual(plan["missing_directions"], 13)
        chosen = set(report["cases"]) | set(plan["added"])
        self._check_contrasts(plan, chosen)
        for edited in (c._EXTRA[1:], c._EXTRA + (0,), c._EXTRA + (False,)):
            with patch.object(c, "_EXTRA", edited):
                self.assertRaises(ValueError, c.contrasts, self.projection.survey, self.cover.cases)

    def test_global_joint_minimum_and_every_selected_replay(self):
        report = m7_valley.run(m7_valley.parse(["cover", "--joint"]))
        self.assertEqual(report["cases"], self.cover.cases)
        plan = report["joint"]
        chosen = set(plan["cases"])
        self.assertEqual((plan["count"], plan["lower_bound"], len(chosen)), (82, 82, 82))
        proof = plan["proof"]
        self.assertEqual((proof["disjoint_rows"], proof["erased"], proof["forced_duplicates"]),
                         (78, ("delivered", "kept_seat"), 2))
        self.assertEqual(proof["choices"], (6, 6, 18))
        self.assertTrue(all(m & sum(1 << x for x in chosen) for m in self.masks))
        self._check_contrasts(plan, chosen)
        for x in chosen:
            runner = start(review.case(x), reference=True)
            self.projection.observe(x, tuple(runner.advance(day) for day in range(1, 11)))
        for edited in ((), c._JOINT_SEED + (False,), c._JOINT_SEED + (0,)):
            with patch.object(c, "_JOINT_SEED", edited):
                self.assertRaises(ValueError, c.joint, self.projection)

    def _check_contrasts(self, plan, chosen):
        outcomes = [expected(i) for i in range(8192)]
        patterns = {tuple(k for k, v in zip(review.GOALS, row) if v) for row in outcomes}
        self.assertEqual({entry["goals"] for entry in plan["endings"]}, patterns)
        self.assertEqual(len(patterns), 12)
        for entry in plan["endings"]:
            self.assertIn(entry["case"], chosen)
            self.assertEqual(tuple(k for k, v in zip(review.GOALS, outcomes[entry["case"]]) if v),
                             entry["goals"])
        possible = set()
        for i, name in enumerate(review.NAMES):
            for a in range(8192):
                b = a | (1 << i)
                if outcomes[a][0] != outcomes[b][0]:
                    possible.add((name, "gain" if outcomes[b][0] else "loss"))
        self.assertEqual(len(possible), 15)
        for item in plan["effects"]:
            a, b = item["low"], item["high"]
            self.assertTrue({a, b} <= chosen)
            self.assertEqual(b - a, 1 << review.NAMES.index(item["factor"]))
            self.assertEqual(a ^ b, b - a)
            self.assertNotEqual(outcomes[a][0], outcomes[b][0])
            self.assertEqual(item["effect"], "gain" if outcomes[b][0] else "loss")
            possible.remove((item["factor"], item["effect"]))
        self.assertFalse(possible)

    def test_independent_rule_and_axis_binding(self):
        p = self.projection
        self.assertFalse(p.survey.checked)
        self.assertEqual(Counter(cell.stage for cell in p.cells), dict(oil=8, mail=16, council=64, delivery=32))
        for i in range(8192):
            self.assertEqual(tuple(bool(t & (1 << i)) for t in p.survey.tables), expected(i))
        for stage, inputs, outputs, fn in c.STAGES:
            rows = [cell for cell in p.cells if cell.stage == stage]
            self.assertEqual(sum(x.support for x in rows), self.domain)
            self.assertTrue(all(not a.support & b.support for a, b in combinations(rows, 2)))
            self.assertEqual(len(rows), len(set(c._typed(x.inputs) for x in rows)))
            for row in rows:
                self.assertEqual(row.output, fn(*row.inputs))
                self.assertEqual(len(row.output), len(outputs))

    def test_minimum_certificate_and_every_selected_replay(self):
        p, proof = self.projection, self.cover
        self.assertEqual((len(proof.cases), len(proof.disjoint), proof.optimal), (78, 78, True))
        self.assertEqual(Counter(p.cells[j].stage for j in proof.disjoint), {"council": 62, "delivery": 16})
        # A direct lower bound, independent of the greedy packing heuristic.
        # Each of the 62 council rows with no workshop requires one history.
        # The 16 delivery rows with capacity require a workshop, so no one
        # of them can share any of those histories or another delivery row.
        bound = [j for j, cell in enumerate(p.cells)
                 if (cell.stage == "council" and not cell.output[0])
                 or (cell.stage == "delivery" and any(cell.inputs[1]))]
        self.assertEqual(len(bound), 78)
        self.assertTrue(all(not self.masks[a] & self.masks[b] for a, b in combinations(bound, 2)))
        # An independent verifier uses Python sets of case IDs.
        supports = [{i for i in range(8192) if m & (1 << i)} for m in self.masks]
        lower = [supports[j] for j in proof.disjoint]
        self.assertTrue(all(a.isdisjoint(b) for a, b in combinations(lower, 2)))
        self.assertTrue(all(len(w & set(proof.cases)) == 1 for w in lower))
        self.assertTrue(all(w.intersection(proof.cases) for w in supports))
        for i in proof.cases:
            control = start(review.case(i), reference=True)
            p.observe(i, tuple(control.advance(d) for d in range(1, 11)))
            self.assertTrue(any(w.intersection(proof.cases) == {i} for w in supports))

    def test_goal_parity_does_not_hide_a_changed_wage_or_stage_input(self):
        i = 1014
        control = start(review.case(i))
        days = tuple(control.advance(d) for d in range(1, 11))
        p = self.projection
        p.observe(i, days)
        cell = next(r for r in p.cells if r.stage == "mail" and r.support & (1 << i))
        for invalid in (cell._replace(output=cell.output[:-1] + (77,)),
                        cell._replace(inputs=(int(cell.inputs[0]),) + cell.inputs[1:]),
                        cell._replace(support=cell.support ^ (1 << i))):
            changed = replace(p, cells=tuple(invalid if r is cell else r for r in p.cells))
            self.assertRaises(ValueError, changed.observe, i, days)
        self.assertRaises(ValueError, p.observe, i ^ 1, days)
        self.assertRaises(ValueError, p.observe, i, days[:-1])
        self.assertRaises(ValueError, p.observe, i, days[:2] + days[3:4] + days[3:])

    def test_cover_rejects_incomplete_or_aliased_proofs(self):
        proof = self.cover
        for bad in (replace(proof, cases=proof.cases[1:]), replace(proof, cases=(True,) + proof.cases),
                    replace(proof, cases=proof.cases * 2), replace(proof, disjoint=proof.disjoint * 2),
                    replace(proof, disjoint=(False,)), replace(proof, disjoint=(-1,))):
            self.assertRaises(ValueError, bad.check, self.masks, self.domain)
        for bad in ((1, 0), (True, 2), (3, 4), (3.0,), (), (3,) * 513):
            self.assertRaises(ValueError, c.make_cover, bad, 3)

    def test_dated_provenance_survives_endpoint_parity(self):
        for i, kind in ((511, "late"), (3062, "missed"), (1012, "expired"), (1023, "acknowledgement")):
            runner = start(review.case(i))
            days = tuple(runner.advance(day) for day in range(1, 11))
            self.projection.observe(i, days)
            def damage(row):
                return replace(row, kind="omitted") if row.kind == kind else row
            changed = tuple(replace(d, history=tuple(map(damage, d.history))) for d in days)
            self.assertEqual(c._observed(days), c._observed(changed))
            self.assertRaisesRegex(ValueError, "freight evidence", self.projection.observe, i, changed)
        # Alter one prefix of an otherwise valid replay. Even if the last
        # day and the goal tables agree, none of these prefixes can be real.
        cut = days[6]
        s = cut.state
        for state in (replace(s, letter=replace(s.letter, split=(3, 3))),
                      replace(s, arrival=None), replace(s, acknowledgement=replace(s.acknowledgement, day=5)),
                      replace(s, mode="porter"),
                      replace(s, agreement=replace(s.agreement, fills=s.agreement.fills[:-1]))):
            changed = days[:6] + (replace(cut, state=state),) + days[7:]
            self.assertEqual(c._observed(days), c._observed(changed))
            self.assertRaisesRegex(ValueError, "day 7", self.projection.observe, i, changed)
        # Valid, earlier parent IDs are necessary but insufficient.
        changed = tuple(replace(d, history=tuple(
            replace(row, parents=(0,)) if row.kind == "fill" and row.day == 6 else row
            for row in d.history)) for d in days)
        self.assertRaisesRegex(ValueError, "freight parent", self.projection.observe, i, changed)

    def test_tiny_domains_against_every_choice_of_histories(self):
        for masks in product(range(1, 8), repeat=3):
            proof = c.make_cover(masks, 7)
            optimum = min(bin(choice).count("1") for choice in range(1, 8)
                          if all(choice & mask for mask in masks))
            self.assertLessEqual(len(proof.disjoint), optimum)
            self.assertLessEqual(optimum, len(proof.cases))
        self.assertFalse(c.make_cover((3, 5, 6), 7).optimal)  # any two overlap, but none hits all

    def test_partition_algebra_and_resource_refusal(self):
        self.assertEqual(c._column(3, [(True, 1), (1, 2)]), ((True, 1), (1, 2)))
        self.assertEqual(len(c._column(3, [((1,), 1), ((True,), 2)])), 2)
        self.assertEqual(c._column(3, [(1, 1), (1, 2)]), ((1, 3),))
        for rows in ([(4, 4)], [(5, 1)], [(1, 1), (1, 3)], [(1.0, 3)], [(1, True)], [([], 3)]):
            self.assertRaises(ValueError, c._column, 3, rows)
        with self.assertRaises(c.ProjectionLimit):
            c.project(limit=63)
        self.assertRaises(ValueError, c.project, limit=True)
        self.assertEqual(c.project(limit=64), self.projection)
        # Only a declared workspace limit can fall back. Never mask an owner failure.
        with patch.object(c, "project", side_effect=c.ProjectionLimit()), \
                patch.object(review, "sweep", return_value=self.projection.survey) as replay:
            self.assertIn("edits", m7_valley.run(m7_valley.parse(["why", "1012"])))
            replay.assert_called_once_with(expanded=True, verify=False)
        with patch.object(c, "project", side_effect=OverflowError("owner")):
            self.assertRaises(OverflowError, m7_valley.run, m7_valley.parse(["why", "1012"]))

    def test_studio_evidence_distinguishes_offers_from_use_and_expiry(self):
        def trace(i):
            return m7_valley.run(m7_valley.parse(["why", str(i), "--evidence"]))["evidence"]

        self.assertNotIn("evidence", m7_valley.run(m7_valley.parse(["why", "2290"])))
        self.assertEqual(trace(5119)["courier"]["margin"], -1)
        self.assertEqual(trace(1012)["courier"]["outcome"], "expired on day 5")
        mixed = trace(2290)
        self.assertIsNone(mixed["courier"]["rank"])
        self.assertEqual(mixed["workshop"]["first_fitting"], "mismatched")
        self.assertEqual([r["outcome"] for r in mixed["freight"]],
                         ["no service", "market", "foundry", "cutoff"])
        self.assertEqual(mixed["freight"][-1]["offered"], ["workshop"])
        self.assertIsNone(mixed["freight"][-1]["used"])
        self.assertEqual(mixed["sacks_left"], 2)
        hired = trace(4086)
        self.assertEqual([r["used"] for r in hired["freight"]], ["porter"] + ["workshop"] * 3)
        self.assertEqual(hired["freight"][1]["offered"], ["workshop", "porter"])
        self.assertEqual(hired["porter"]["paid"], 4)
        self.assertEqual(trace(1535)["porter"]["returned"], 1)
        # Never attach evidence for an assignment that contradicts the survey.
        s = self.projection.survey
        wrong = replace(s, tables=(s.tables[0] ^ (1 << 2290),) + s.tables[1:])
        self.assertRaisesRegex(ValueError, "disagrees", c.freight_evidence, 2290, wrong)

    def test_readable_report(self):
        result = m7_valley.run(m7_valley.parse(["cover", "--proof"]))
        self.assertEqual((result["lower_bound"], result["count"], result["inputs"]), (78, 78, 120))
        self.assertEqual(tuple(result["cases"]), self.cover.cases)
        for row in result["rows"]:
            self.assertIn(row["witness"], self.cover.cases)
            self.assertTrue(self.masks[row["id"]] & (1 << row["witness"]))


if __name__ == "__main__":
    unittest.main()
