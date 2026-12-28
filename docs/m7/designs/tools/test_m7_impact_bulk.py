"""Independent release-order and bounded JSON delivery checks."""
from contextlib import redirect_stdout
from graphlib import CycleError, TopologicalSorter
from io import StringIO
import json
from pathlib import Path
import random
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7


class OrderedImpacts(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        packages, gates, scenarios, _, exits = m7.parse()
        edges, phase, *_ = m7.graph(packages, gates, scenarios)
        cls.args = edges, packages, scenarios, exits
        cls.phase = phase
        cls.keys = [*phase, *m7.SLICES, *sorted(m7.M6_IDS), *sorted(m7.supporting_inputs())]

    def test_every_source_and_mixed_releases(self):
        rng = random.Random(0x517)
        groups = [[key] for key in self.keys]
        groups.extend(rng.sample(self.keys, n) for n in (2, 5, 17, 75, 220) for _ in range(7))
        edges = m7.completion_dependencies(self.args[0])
        reports = m7.impact_reports(groups, *self.args)
        for group in groups:
            report = next(reports)
            seen = set(report["invalidate_consumers_first"])
            phases = {k: self.phase[k] for k in seen}
            joined = m7.release_barriers({k: edges[k] & seen for k in seen}, phases)
            ordered = TopologicalSorter({k: sorted(joined[k]) for k in sorted(joined)})
            order = list(ordered.static_order())
            self.assertEqual(report["requested"], sorted(group))
            self.assertEqual(report["invalidate_consumers_first"], [k for k in reversed(order) if k in seen])
            if "H" not in phases.values():
                order.remove("H.ready")
            self.assertEqual(report["retest_producers_first"], order)
        self.assertIsNone(next(reports, None))

    def test_rehearsal_changes_reach_their_live_scenarios(self):
        required = {
            "BI3": {"S18": ["R"], "S33": ["I", "S"], "S38": ["L", "Q", "R", "S"]},
            "VX4": {"S28": ["R"]}, "ED3": {"S28": ["R"]},
            "BI5": {"S32": ["I"]}, "HI9": {"S100": ["S"]},
            "AK16": {"S125": ["S", "final"]},
        }
        _, _, scenarios, _ = self.args
        for owner, rows in required.items():
            phases = next(m7.impact_reports([[owner]], *self.args))["scenario_phases"]
            for scenario, dates in rows.items():
                with self.subTest(owner=owner, scenario=scenario):
                    if owner != "AK16":  # AK16 reaches the joined run via S121.
                        self.assertIn(owner, scenarios[scenario]["extension_owners"])
                    self.assertTrue(set(dates).issubset(phases[scenario]))
            if owner == "HI9":
                self.assertNotIn("S98", phases)
            if owner == "AK16":
                self.assertNotIn("S108", phases)

    def test_partial_order_tie_breaks_and_cycles(self):
        # First reference to Z changes with the membership of the cut.
        graph = {"B": set(), "C": set(), "Z": set(), "A": {"Z"}, "D": {"C", "Z"}}
        phase = {k: "A" for k in graph}
        order = m7._batch_order(graph, phase)
        self.assertEqual(order(set(graph))[:3], ["Z", "B", "C"])
        self.assertEqual(order(set(graph)-{"A"})[:3], ["B", "C", "Z"])
        graph["Z"] = {"A"}
        with self.assertRaises(CycleError):
            m7._batch_order(graph, phase)(set(graph))

    def test_cli_replays_exact_rows_and_rejects_an_invalid_tail(self):
        names = ["UX5a", "UX5", "ED3.schema", "LC9", "Y1"] * 5
        expected = StringIO()
        m7._write_impact_array(m7.impact_reports(([key] for key in names), *self.args), expected)
        with patch.object(m7, "reachable", wraps=m7.reachable) as visits, \
                patch.object(m7, "graph", return_value=(self.args[0], self.phase, {}, set())), \
                redirect_stdout(StringIO()) as out:
            m7.main(["--impact-each", *names, "--json"])
            self.assertEqual(visits.call_count, len(set(names)))
            self.assertEqual(out.getvalue(), expected.getvalue())
        with redirect_stdout(StringIO()) as out, self.assertRaisesRegex(SystemExit, "unknown"):
            m7.main(["--impact-each", *names, "unknown", "other", "other", "--json"])
        self.assertFalse(out.getvalue())

    def test_invalid_impact_never_emits_preamble_or_starts_preflight(self):
        for extra in ([], ["--json"], ["--engine", "/unused"], ["--impact", "WS1"]):
            with self.subTest(options=extra), patch.object(m7, "verify_engine") as preflight, \
                    redirect_stdout(StringIO()) as out, self.assertRaisesRegex(SystemExit, "Invalid impact IDs"):
                m7.main(["--impact", "ED12", "no_such_work", *extra])
            preflight.assert_not_called()
            self.assertEqual(out.getvalue(), "")

    def test_replay_limit_keeps_the_most_repeated_ids(self):
        names = self.keys[:40] * 2 + self.keys[32:40]
        seen = []

        def encode(ids):
            for name in ids:
                seen.append(name)
                yield name

        self.assertEqual(list(m7.batch_text(names, encode)), names)
        self.assertEqual(len(seen), 40 + 8)
        for name in self.keys[32:40]:
            self.assertEqual(seen.count(name), 1)

    def test_large_batch_has_independent_deep_evidence_and_no_prevalidation_output(self):
        group = ["AK12", "LC9", "ED12", "A8"]
        expected = m7.impact_report(group, *self.args)
        count = 32
        reports = m7.impact_reports([group]*count, *self.args)
        first = next(reports)
        self.assertEqual(first, expected)
        first["fixture_runs"]["S125"]["S"][0]["fixtures"].append("stale")
        first["scenario_phases"]["S125"].clear()
        first["invariants"].clear()
        first["finish_joins"]["D3"]["requires"].clear()
        second = next(reports)
        self.assertEqual(second, expected)
        out = StringIO()
        m7._write_impact_array(reports, out)
        self.assertEqual(out.getvalue(), "[\n" + ",\n".join(
            [json.dumps(expected, ensure_ascii=False)]*(count-2)) + "\n]\n")
        out = StringIO()
        with self.assertRaises(SystemExit):
            m7._write_impact_array(m7.impact_reports([group]*count + [["missing"]], *self.args), out)
        self.assertEqual(out.getvalue(), "")


if __name__ == "__main__":
    unittest.main()
