"""Reproduce the optimization report without requiring an engine or Luau installation."""
from collections import Counter
from contextlib import redirect_stdout
from decimal import Decimal
from io import StringIO
import json
import os
from pathlib import Path
import re
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import check_links, m7_api, m7_experiments as bench, m7_reference
    from .experiments import deformation, world
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7_api
    import m7_experiments as bench
    import m7_reference
    from experiments import deformation, world


DESIGNS = Path(__file__).resolve().parents[1]


class WorkloadTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Evaluate all four cohorts once rather than 3-4x redundantly across test
        # methods. Use parallel workers only when not already inside a test pool.
        nested = bool(os.environ.get("SAPPHIRE_WORKER_NESTED"))
        jobs = 1 if nested else min(6, os.cpu_count() or 1)
        groups = bench._groups()
        package = (bench.__package__ + ".") if bench.__package__ else ""
        all_tasks = [(kind, name, package) for kind, (_, suites, _) in groups.items() for name in suites]
        by_key = bench._run_tasks(all_tasks, jobs=jobs)
        cohorts = {}
        for kind, (_, suites, _) in groups.items():
            rows = []
            for name in suites:
                rows.extend(by_key[(kind, name)])
            counts = bench.validate(rows, allow_zero=kind != "base")
            if kind != "base":
                if len({(r["name"], r["unit"]) for r in rows}) != len(rows):
                    raise ValueError("Duplicate paired metric label")
                rows.sort(key=bench._paired_sort_key)
            cohorts[kind] = (rows, counts)
        cls.rows, cls.counts = cohorts["base"]
        cls.follow_rows, cls.follow_counts = cohorts["follow"]
        cls.option_rows, cls.option_counts = cohorts["options"]
        cls.system_rows, cls.system_counts = cohorts["systems"]
        cls._cohorts = cohorts

    def test_reference_table(self):
        self.assertEqual({row["suite"] for row in self.rows}, set(bench.SUITES))
        body = bench.REPORT.read_text(encoding="utf-8")
        expected = bench.render(self.rows, self.counts)
        self.assertEqual(body, bench.replace_table(body, expected))
        self.assertEqual(len(self.rows), 92)
        self.assertEqual(self.counts, dict(reduced=82, at_least_70=67, unchanged=7, increased=3))

    def test_follow_up_replays_only_the_separate_report(self):
        data, counts = self.follow_rows, self.follow_counts
        expected = {"test_m7_" + k for k in bench.FOLLOW_SUITES}
        self.assertEqual({entry["suite"] for entry in data}, expected)
        report = bench.FOLLOW_REPORT.read_text(encoding="utf-8")
        self.assertNotEqual(bench.FOLLOW_REPORT, bench.REPORT)
        self.assertEqual(bench.replace_table(report, bench.render(data, counts, follow=True)), report)
        self.assertEqual(len(data), 61)
        self.assertEqual(counts, dict(reduced=51, at_least_70=48, unchanged=9, increased=1))

    def test_integrated_options_keep_all_counterexamples(self):
        rows, counts = self.option_rows, self.option_counts
        self.assertEqual({r["suite"] for r in rows}, {"test_m7_" + n for n in bench.OPTION_SUITES})
        self.assertTrue(set(bench.OPTION_SUITES).isdisjoint(bench.FOLLOW_SUITES))
        self.assertEqual(len(rows), 57)
        self.assertEqual(counts, dict(reduced=46, at_least_70=35, unchanged=11, increased=0))
        self.assertEqual([r["name"] for r in rows if r["optimized"] > r["baseline"]], [])
        body = bench.OPTIONS_REPORT.read_text(encoding="utf-8")
        self.assertEqual(bench.replace_table(body, bench.render(rows, counts, options=True)), body)
        with self.assertRaises(ValueError):
            bench.render(rows, counts, follow=True, options=True)
        sets = (self.rows, self.follow_rows, rows)
        all_rows = [r for group in sets for r in group]
        self.assertEqual(len(all_rows), 210)
        self.assertEqual(bench.validate(all_rows, allow_zero=True),
                         dict(reduced=179, at_least_70=150, unchanged=27, increased=4))
        line, = [line for line in check_links.prose_lines(body) if line.startswith("Across the **")]
        self.assertEqual(re.findall(r"\*\*(\d+)\*\*", line), ["210", "179", "150", "27", "4"])

    def test_routes_cover_the_fixed_comparisons_and_all_subsystem_checks(self):
        # Derive all pack IDs from the source, including D3 vs design D3.
        if __package__:
            from . import m7, m7_work
        else:
            import m7
            import m7_work
        index = m7_work.WorkIndex()
        ids = [*index.packages, *m7.PARTS, *m7.SLICES]
        sources = [index.source(k) for k in ids]
        linked = {d: bench._linked_trials(DESIGNS / d)
                  for d in {s["design"] for s in sources}}
        self.assertEqual(len(linked), 44)
        self.assertTrue(all(checks for _, checks in linked.values()))
        # No model compares two ways to play a scene. What one costs is counted, and timed once it's built.
        self.assertEqual([d.partition("/m7-")[2][:3] for d, (modules, _) in linked.items() if not modules], ["d2-"])
        modules = set().union(*(set(m) for m, _ in linked.values()))
        self.assertEqual(modules, set(bench.SUITES) |
                         {"test_m7_" + name for name in bench.FOLLOW_SUITES + bench.OPTION_SUITES + bench.SYSTEM_SUITES})
        self.assertEqual(len(modules), 49)
        self.assertIn("m7-d7-", index.source("D3")["design"])
        self.assertIn("m7-d3-", index.source("R3.mobile")["design"])
        self.assertIn("test_m7_deform_rigid", linked[index.source("L22")["design"]][0])
        self.assertIn("test_m7_recovery_cut", linked[index.source("AK16")["design"]][0])
        self.assertIn("test_m7_grid_transfer", linked[index.source("HI2")["design"]][0])

    def test_linked_projections_preserve_companions_and_avoid_double_counts(self):
        for empty_ids in ([], iter(())):
            with self.assertRaisesRegex(ValueError, "Request at least one work ID"):
                bench.for_work(empty_ids)
        result = bench.for_work(name for name in ("D3", "AN4", "AN1", "AN4"))
        self.assertEqual([s["id"] for s in result["work"]], ["D3", "AN4", "AN1", "AN4"])
        self.assertIn("test_m7_physics_core", result["work"][0]["modules"])
        self.assertIn("D7 late minimum", bench._show_work(result))
        with patch.object(bench, "_linked_trials", return_value=({}, {})):
            empty = bench.for_work(["D3"])
            self.assertFalse(empty["comparisons"])
            self.assertIn("No linked comparisons", bench._show_work(empty))
        result["work"][1]["check_sources"].clear()
        self.assertTrue(result["work"][-1]["check_sources"])
        actual = result["comparisons"]
        self.assertEqual(len(actual), 33)
        self.assertEqual([r for r in self.rows if r["suite"] in ("bind_groups", "rendering")],
                         [r for r in actual if r["suite"] in ("bind_groups", "rendering")])
        self.assertIn(("warm post keys", 1, 1),
                      [(r["unit"], r["baseline"], r["optimized"]) for r in actual])
        self.assertEqual(result["counts"], bench.validate(actual, allow_zero=True))
        with self.assertRaises(ValueError), patch.object(bench, "_baseline", side_effect=AssertionError):
            bench.for_work(["AN4", "R3.mobie"])

    def test_subset_rejects_stale_costs_and_broken_markers(self):
        rows = [r for r in self.rows if r["suite"] == "bind_groups"]
        counts = bench.validate(rows)
        body = bench.REPORT.read_text(encoding="utf-8")
        line = next(x for x in body.split(bench.START)[1].splitlines()
                    if "](tools/experiments/bind_groups.py)" in x)
        with TemporaryDirectory() as temp:
            path = Path(temp) / "base.md"
            for edited in (body.replace(line, ""), body.replace(line, line+"\n"+line),
                           body.replace(line, line+" extra"), body.replace(bench.END, ""),
                           "```\n" + body + "\n```"):
                path.write_text(edited, encoding="utf-8")
                with self.assertRaises(ValueError):
                    bench._check_subset(path, rows, counts)

    def test_source_links_are_a_filter_and_never_supply_import_paths(self):
        with TemporaryDirectory() as temp:
            path = Path(temp) / "sample.md"
            path.write_text(
                "`[code](../../tools/test_m7_pose_join.py)`\n"
                "<!-- [comment](../../tools/test_m7_recovery_cut.py) -->\n"
                "[other](../../tools/test_m7_new_module.py)\n"
                "[wrong](../../tools/test_m7_../../m7_check.py)\n"
                "[valid](../../tools/experiments/pose.py#L1)\n", encoding="utf-8")
            self.assertEqual(bench._linked_trials(path), ({"pose": 5}, {}))
            # A second selection in the same process must use the edited design.
            path.write_text("[updated](../../tools/test_m7_pose_join.py)\n", encoding="utf-8")
            self.assertEqual(bench._linked_trials(path), ({"test_m7_pose_join": 1}, {"test_m7_pose_join": 1}))

    def test_work_cli_is_read_only_and_validates_entire_batch_first(self):
        cmd = [sys.executable, "-ISB", str(bench.HERE / "m7_experiments.py"), "--work"]
        with TemporaryDirectory() as tmp:
            row = json.loads(subprocess.check_output([*cmd, "D3", "--json"], cwd=tmp))
            self.assertEqual(row["work"][0]["package"], "D3")
            self.assertTrue(row["work"][0]["check_sources"])
            self.assertEqual(len(row["comparisons"]), 5)
            repeated = json.loads(subprocess.check_output([*cmd, "D3", "--work", "D3", "--json"], cwd=tmp))
            self.assertEqual(repeated["work"], row["work"] * 2)
            self.assertEqual(repeated["comparisons"], row["comparisons"])
            for bad in (["unknown", "--work", "D3"], ["D3", "unknown"], ["D3", "--options"], ["D3", "--systems"],
                        ["D3", "--all"], ["D3", "--write"], []):
                p = subprocess.run([*cmd, *bad], capture_output=True, cwd=tmp)
                self.assertEqual((p.returncode, p.stdout), (2, b""))
                self.assertNotIn(b"Traceback", p.stderr)

    def test_all_four_reports_and_their_actual_denominators(self):
        # Reuse the four cohorts already executed in setUpClass while exercising
        # bench.combined()'s full inventory, publication-table and summary checks.
        with patch.object(bench, "measure", return_value=self._cohorts["base"]), \
                patch.object(bench, "follow_up", return_value=self._cohorts["follow"]), \
                patch.object(bench, "options", return_value=self._cohorts["options"]), \
                patch.object(bench, "systems", return_value=self._cohorts["systems"]):
            data = bench.combined()
        self.assertEqual([row["comparisons"] for row in data["reports"].values()], [92, 61, 57, 42])
        self.assertEqual(len(data["comparisons"]), 252)
        self.assertEqual(data["counts"], dict(reduced=216, at_least_70=184, unchanged=32, increased=4))
        stats = data["modules"]
        self.assertEqual({k: v for k, v in stats.items() if k != "by_module"},
                         dict(lower=49, target=49, higher=3, target_and_higher=3, new_costs=1))
        self.assertEqual(len(stats["by_module"]), 49)
        self.assertEqual(sum(v["metrics"] for v in stats["by_module"].values()), 252)
        for key, value in data["counts"].items():
            self.assertEqual(sum(v[key] for v in stats["by_module"].values()), value)
        # The generated regions contain detailed rows, not the handoff summary.
        summary = (DESIGNS / "m7-systems.md").read_text(encoding="utf-8")
        # A separate decision table can link other sections of these same
        # reports. Reconcile the totals only within the lead summary.
        ledger = summary.split("\n## ", 1)[0]
        for name, report in data["reports"].items():
            group = report["counts"]
            cells = [report["modules"], report["comparisons"], group["reduced"],
                     group["at_least_70"], group["unchanged"], group["increased"]]
            row, = [s for s in ledger.splitlines() if s.startswith("| [") and
                    (f"]({name}#" in s if name != "m7-systems.md" else "](#additional-subsystem-comparisons)" in s)]
            self.assertEqual([int(c) for c in row.split("|")[2:-1]], cells)
        self.assertIn("| **Total** | **49** | **252** | **216** | **184** | **32** | **4** |", summary)
        self.assertIn("3 of those 49", summary)
        self.assertEqual(data["reports"]["m7-systems.md"]["counts"],
                         dict(reduced=37, at_least_70=34, unchanged=5, increased=0))
        self.assertEqual({r["name"] for r in data["comparisons"]
                          if r["suite"] in {"test_m7_" + k for k in bench.SYSTEM_SUITES}
                          and r["optimized"] > r["baseline"]}, set())
        with self.assertRaises(ValueError):
            bench.render(self.rows, self.counts, systems=True, follow=True)
        with self.assertRaises(ValueError):
            bench.render(self.rows, self.counts, systems=True, options=True)

    def test_all_requires_complete_current_publications(self):
        rows = [r for r in self.rows if r["suite"] == "contact"]
        counts = bench.validate(rows)
        with TemporaryDirectory() as temp:
            report = Path(temp) / "control.md"
            report.write_text(bench.START + "\nold\n" + bench.END, encoding="utf-8")
            with patch.object(bench, "REPORT", report), patch.object(bench, "SUITES", ("contact",)), \
                    patch.object(bench, "measure", return_value=(rows, counts)):
                with self.assertRaisesRegex(ValueError, "changed workload rows"):
                    bench.combined()
        cmd = [sys.executable, "-ISB", str(bench.HERE / "m7_experiments.py"), "--all"]
        for option in ("--write", "--options", "--systems"):
            proc = subprocess.run([*cmd, option], capture_output=True)
            self.assertEqual((proc.returncode, proc.stdout), (2, b""))

    def test_new_charges_never_become_improvements(self):
        sample = dict(self.rows[0], baseline=0, optimized=0)
        with self.assertRaises(ValueError):
            bench.validate([sample])
        counts = bench.validate([sample], allow_zero=True)
        self.assertEqual(counts, dict(reduced=0, at_least_70=0, unchanged=1, increased=0))
        self.assertIn("| 0 | 0 | Equal |", bench.render([sample], counts, follow=True))
        sample["optimized"] = 2
        counts = bench.validate([sample], allow_zero=True)
        self.assertEqual(counts, dict(reduced=0, at_least_70=0, unchanged=0, increased=1))
        self.assertIn("| 0 | 2 | Added |", bench.render([sample], counts, follow=True))
        for value in (-1, False, 0.0):
            with self.assertRaises(ValueError):
                bench.validate([dict(sample, baseline=value)], allow_zero=True)

    def test_readme_summary_matches_workloads_and_proposed_writers(self):
        readme = (DESIGNS.parent / "README.md").read_text(encoding="utf-8")
        prose = " ".join(" ".join(check_links.prose_lines(readme)).split())
        manifest = json.loads((DESIGNS / "m7-manifest.json").read_text(encoding="utf-8"))
        source = manifest["m6_development_reference"]
        writers = source["proposed"]
        latest = source["line77"]["observed"]
        # Check only the numeric claims. Wrapping and surrounding prose may change.
        for pattern, values in (
            (r"(\d+) inherited cooked formats", (len(m7_reference.FORMATS),)),
            (r"standalone Material is (\d+)\. Reserve (\d+) for the first M7 writer",
             (latest["Material"], writers["Material"])),
            (r"planned Mesh (\d+) → (\d+) migration", (latest["Mesh"], writers["Mesh"])),
            (r"M7 writers use Zone (\d+) and Foliage (\d+) and retain Enemy (\d+)\.",
             (writers["Zone"], writers["Foliage"], writers["Enemy"])),
            (r"records `?(\d+)`? lower costs in `?(\d+)`? comparisons, including `?(\d+)`? reductions of at least (\d+)%",
             (self.counts["reduced"], len(self.rows), self.counts["at_least_70"], 70)),
            (r"records `?(\d+)`? ties and `?(\d+)`? increases", (self.counts["unchanged"], self.counts["increased"])),
        ):
            with self.subTest(claim=pattern):
                matches = [match.groups() for match in re.finditer(pattern, prose)]
                self.assertEqual(matches, [tuple(map(str, values))], "README.md summary drift")

    def test_handoff_links_the_ledger_and_names_one_denominator(self):
        # The outcome counts have one home, the summary table in m7-systems.md.
        report = " ".join((DESIGNS / "m7-results.md").read_text(encoding="utf-8").split())
        self.assertEqual(re.findall(r"The original group holds `?(\d+)`? \[fixed comparisons\]"
                                    r"\(m7-optimization\.md#workload-results\)", report), [str(len(self.rows))])
        self.assertIn("The [combined ledger](m7-systems.md) covers", report)

    def test_adverse_controls_remain_in_the_report(self):
        # Three rows cost more than their fair baseline. Every adverse control remains tracked.
        self.assertCountEqual([r["name"] for r in self.rows if r["optimized"] > r["baseline"]],
                              ["Cell digests single", "Cell digests scattered", "Incompressible regional fallback"])
        names = Counter(r["name"] for r in self.rows)
        for control in ("Crowd spacing coincident", "D32 ABI reset", "D32 transient reset",
                        "D33 obligation deadlines", "AN4 retained views", "AN4 lookup cost",
                        "R1 swept gather", "CB1 disjoint", "Field culling boundary",
                        "WS2 scan vs grouped tournament", "AN4 ring retained views",
                        "AN4 duplicate selector"):
            self.assertGreaterEqual(names[control], 1, control)
        self.assertGreaterEqual(names["D33 deadline directory"], 4)

    def test_dispatch_visits_include_dense(self):
        cases = [(r["baseline"], r["optimized"]) for r in self.rows if r["suite"] == "dispatch"]
        self.assertCountEqual(cases, [(224, 14), (224, 16), (224, 16),
                                      (448, 14), (448, 21), (448, 32), (2114, 256)])

    def test_output_sharing_boundary(self):
        row, = [r for r in self.rows if r["name"] == "L22 continuous motion with welds"]
        self.assertEqual(row["baseline"], 3515992)
        def required(pairs):
            return row["baseline"] + 128 * deformation.HEADER.size - 8 * pairs
        # Legacy welded-only placement boundary still holds on _Placement, while L6 v4.1
        # GPU-pull rest-pose + TRS bone palettes drops reserved Pool 2 bytes to 584,312 B,
        # with the 8,064 B rigid template.
        self.assertEqual(required(16000), deformation._Placement(True).reserved)
        self.assertEqual(deformation.LIMIT - required(16000), 17832)
        self.assertLessEqual(required(13772), deformation.LIMIT)
        self.assertGreater(required(13770), deformation.LIMIT)
        gpu_pool = deformation.GpuPullPlacement(True)
        self.assertEqual(row["optimized"], gpu_pool.reserved)
        self.assertEqual(row["optimized"], 584312)
        self.assertLess(gpu_pool.reserved, deformation.LIMIT)
        dense, = [r for r in self.rows if r["name"].endswith("without certified pairs")]
        self.assertEqual(dense["optimized"], 712216)
        self.assertEqual(dense["optimized"] - deformation.LIMIT, -2695656)

    def test_threshold_invalid_inputs_and_duplicates(self):
        sample = dict(self.rows[0], baseline=1000000, optimized=300000)
        self.assertEqual(bench.validate([sample])["at_least_70"], 1)
        self.assertEqual(bench.validate([dict(sample, optimized=300001)])["at_least_70"], 0)
        for invalid in (dict(baseline=0), dict(optimized=-1), dict(optimized=True),
                        dict(baseline=0.3), dict(name=""), dict(extra=1)):
            with self.subTest(invalid=invalid), self.assertRaises(ValueError):
                bench.validate([dict(sample, **invalid)])
        with self.assertRaises(ValueError):
            bench.validate([sample, dict(sample, optimized=0)])
        for malformed in ("", bench.END + bench.START, bench.START * 2 + bench.END):
            with self.assertRaises(ValueError):
                bench.replace_table(malformed, "ignored")

    def test_optimized_python_cannot_bypass_oracles(self):
        result = subprocess.run([sys.executable, "-BO", bench.__file__, "--json"],
                                capture_output=True, text=True, timeout=10)
        self.assertNotEqual(result.returncode, 0)
        self.assertIn("require assertions", result.stderr)
        self.assertFalse(result.stdout)


class ReportPublicationTests(unittest.TestCase):
    def setUp(self):
        temp = TemporaryDirectory()
        self.addCleanup(temp.cleanup)
        self.report = Path(temp.name) / bench.REPORT.name
        self.prefix = ("# Notes · working copy\r\n\n" + bench.START).encode()
        self.suffix = (bench.END + "\r\nHand-edited ending.  ").encode()
        self.source = self.prefix + b"\r\nstale\r\n" + self.suffix
        self.report.write_bytes(self.source)
        self.rows = [dict(suite="world", name="test", unit="calls", fixture="sample", baseline=2, optimized=1)]
        self.counts = bench.validate(self.rows)

    def invoke(self, *args):
        with patch.object(bench, "REPORT", self.report), patch.object(sys, "argv", [bench.__file__, *args]), \
                patch.object(bench, "measure", return_value=(self.rows, self.counts)), redirect_stdout(StringIO()):
            return bench.main()

    def test_only_table_changes_and_repeat_preserves_file(self):
        with self.assertRaisesRegex(SystemExit, "Workload results changed"):
            self.invoke()
        self.assertEqual(self.report.read_bytes(), self.source)
        self.assertEqual(self.invoke("--write"), 0)
        table = bench.render(self.rows, self.counts).replace("\n", "\r\n").encode()
        self.assertEqual(self.report.read_bytes(), self.prefix + table + self.suffix)
        with patch.object(os, "replace") as replace:
            self.assertEqual(self.invoke(), 0)
            self.assertEqual(self.invoke("--write"), 0)
            replace.assert_not_called()

    def test_edit_between_read_and_staging_is_preserved(self):
        edited = self.source + b"New notes"
        render = bench.render

        def edit(*args):
            self.report.write_bytes(edited)
            return render(*args)

        with patch.object(bench, "render", side_effect=edit), self.assertRaisesRegex(SystemExit, "changed during"):
            self.invoke("--write")
        self.assertEqual(self.report.read_bytes(), edited)

    def test_failed_staging_retains_hand_edited_report(self):
        with patch.object(os, "fsync", side_effect=OSError("disk full")), self.assertRaisesRegex(SystemExit, "disk full"):
            self.invoke("--write")
        self.assertEqual(self.report.read_bytes(), self.source)
        self.assertEqual(list(self.report.parent.iterdir()), [self.report])

    def test_misplaced_delimiters_cannot_swallow_prose(self):
        source = self.prefix + b" keep this note\n" + self.suffix
        self.report.write_bytes(source)
        with self.assertRaisesRegex(SystemExit, "delimiters"):
            self.invoke("--write")
        self.assertEqual(self.report.read_bytes(), source)

    @unittest.skipUnless(os.name == "posix", "POSIX symlinks")
    def test_report_link_cannot_redirect_publication(self):
        target = self.report.with_name("other.md")
        self.report.rename(target)
        self.report.symlink_to(target)
        with self.assertRaisesRegex(SystemExit, "regular file"):
            self.invoke("--write")
        self.assertEqual(target.read_bytes(), self.source)
        self.assertTrue(self.report.is_symlink())


class TransitTests(unittest.TestCase):
    def test_fan_repairs_at_each_quota_and_restores_before_resuming(self):
        graph = [[] for _ in range(4096)]
        graph[0] = [(j, 1, j) for j in range(1, 4096)]
        slices = list(world._route_slices(graph, 1, True))
        self.assertEqual([(len(s.extracted), s.inspections, s.comparisons) for s in slices],
                         [(1, 1800, 1812), (0, 1800, 1816), (1, 495, 499)])
        self.assertEqual(world._compare(graph, 1), (4095, 4127))
        self.assertEqual(world._compare(graph, 1, checkpoint=1800), (4095, 4127 + 4095))
        # A checkpoint between quotas splits a dirty set, without resetting the budget.
        restored = list(world._route_slices(graph, 1, True, checkpoint=1799))
        self.assertEqual(restored[0].inspections, 1800)
        self.assertEqual(restored[0].comparisons, 1805 + 4095 + 16)
        self.assertEqual(restored[1:], slices[1:])

    def test_last_probe_changes_winner_and_reopening_abandons_old_search(self):
        graph = [[] for _ in range(16)]
        graph[0] = [(8, 5, 1801)]
        graph[8] = ([(2, 0, 1), (2, 2, 2)] + [(2, 100, i) for i in range(3, 1800)]
                    + [(1, 1, 1800)])
        # Count the blocked arc and all parallel non-improving probes. The
        # last probe wins only while edge 1 remains blocked.
        attempt = world._route_slices(graph, 1, True, blocked={1})
        first = next(attempt)
        self.assertEqual(first.inspections, 1800)
        self.assertEqual(first.extracted, [(0, 0, 0, 0), (5, 1, 1801, 8)])
        attempt.close()
        self.assertEqual(list(attempt), [])
        reopened, _ = world._route(graph, 1, True)
        self.assertEqual(reopened, world._heap_order(graph, 1))
        self.assertEqual(reopened[2], (5, 2, 1801, 2))
        closed = list(world._route_slices(graph, 1, True, blocked={1}, checkpoint=1800))
        self.assertEqual(closed[0].comparisons, first.comparisons + 15)
        self.assertEqual(closed[1].inspections, 1)
        self.assertEqual(closed[1].extracted, [(6, 2, 1801, 1)])

    def test_extraction_quota_and_capacity(self):
        graph = [[] for _ in range(2048)]
        graph[0] = [(j, 1, j) for j in range(1, 1800)]
        graph[1799] = [(1800, 1, 1800)]
        slices = list(world._route_slices(graph, 1800, True))
        self.assertEqual([(len(s.extracted), s.inspections) for s in slices],
                         [(1800, 1799), (1, 1)])
        self.assertEqual(slices[0].extracted + slices[1].extracted, world._heap_order(graph, 1800))
        self.assertEqual(slices[1].comparisons, 7 + 8)  # Only the new destination group.

    def test_full_bank_uses_all_twelve_steps(self):
        graph = [[] for _ in range(4096)]
        graph[0] = [(j, 1, j - 1) for j in range(1, 4096)] + [(1, 2, j) for j in range(4095, 16384)]
        slices = list(world._route_slices(graph, 4095, True))
        self.assertEqual([s.inspections for s in slices], [1800] * 9 + [184, 0, 0])
        self.assertEqual([len(s.extracted) for s in slices], [1] + [0] * 8 + [1800, 1800, 495])
        self.assertEqual([k for s in slices for k in s.extracted], world._heap_order(graph, 4095))
        graph[0].append((1, 1, 16384))
        with self.assertRaises(ValueError):
            world._route(graph, 4095, True)


class AuthoringTests(unittest.TestCase):
    def test_authority_inventory_and_search(self):
        rows = m7_api.catalog()
        self.assertEqual(Counter(r["mode"] for r in rows),
                         dict(sim=29, stage=21, cook=2, test=1, dev=2, legacy=1))
        self.assertEqual(sum(r["wasm"] for r in rows), 29)
        self.assertEqual([(r["namespace"], r["modules"]) for r in
                          m7_api.search("Combat.force_move", "sim")], [("sapphire.combat", ["Combat"])])
        self.assertFalse(list(m7_api.search("Combat.force_move", "stage")))
        self.assertEqual([r["namespace"] for r in m7_api.search("bind_target", "stage")], ["Stage.ui"])

    def test_public_names_prefer_the_owning_domain(self):
        for query, owner in [("Ai", "sapphire.ai"), ("Quest", "sapphire.quest"),
                             ("Ai.set_brain", "sapphire.ai"), ("Events.phase", "sapphire.events"),
                             ("tx:check", "sapphire.events"), ("Rule.when", "sapphire.flow"),
                             ("Stage.ui", "Stage.ui"), ("stage.ui.bind_target", "Stage.ui"),
                             ("sapphire.combat.force_move", "sapphire.combat")]:
            with self.subTest(query=query):
                self.assertEqual([r["namespace"] for r in m7_api.search(query)], [owner])
        self.assertFalse(list(m7_api.search("Stage.ui", "sim")))
        self.assertFalse(list(m7_api.search("Stage.unknown")))
        self.assertFalse(list(m7_api.search("Ai.")))

    def test_exact_published_sources(self):
        guide = (m7_api.PILOT / "README.md").read_text(encoding="utf-8")
        design = m7_api.D35.read_text(encoding="utf-8")
        for name, spec in m7_api.STARTERS.items():
            with self.subTest(name=name):
                source = m7_api.starter(name).rstrip()
                if name in ("sim", "stage", "witness"):
                    self.assertIn(source, guide)
                    self.assertIn(source, design)
                self.assertIn(source, spec.source.read_text(encoding="utf-8"))
                fixture = m7_api.assemble(name)
                self.assertEqual(fixture.count(source.split("\n", 2)[2]), 1)
                self.assertNotIn("-- <author>", fixture)

    def test_invalid_symbol_mutates_author_only(self):
        good = m7_api.assemble("sim")
        bad = m7_api.assemble("sim", mutation=('"phase_shift"', '"not_a_move"'))
        self.assertIn('Combat.force_move(ev.actor, "not_a_move")', bad)
        self.assertEqual(good, bad.replace('"not_a_move"', '"phase_shift"'))
        with self.assertRaises(ValueError):
            m7_api.assemble("sim", mutation=("type Actor =", "type Bogus ="))


class ProjectionTests(unittest.TestCase):
    def test_release_and_development_are_separate(self):
        manifest = json.loads((DESIGNS / "m7-manifest.json").read_text(encoding="utf-8"))
        ref = manifest["m6_development_reference"]
        self.assertEqual(ref["revision"], "b04f89ad8e1fe7f6fb8923bb4ec8050885b7c98d")
        self.assertEqual(ref["observed"], dict(Zone=31, Foliage=7, Enemy=2))
        self.assertEqual(ref["writer_reference"]["revision"], "185b06b484655979c4fe93ca5cab5c281037c3d1")
        self.assertEqual(ref["writer_reference"]["observed"],
                         dict(Zone=31, Foliage=8, Enemy=2, Material=19, Mesh=18))
        current = ref["line47"]
        self.assertEqual(current["revision"], "4aee1aaee375e10e34b6fc1e17b08b90ef66b5fb")
        self.assertEqual(current["previous"], ref["writer_reference"]["revision"])
        self.assertEqual(current["observed"], dict(ref["writer_reference"]["observed"], TerrainLayers=4))
        self.assertEqual(current["retained"], {"TerrainLayers": 4})
        self.assertEqual((current["mesh_hang_byte"], current["mesh_cooker"],
                          current["checker"], current["weather_document"]), (5, 8, 6, 5))
        latest = ref["line77"]
        self.assertEqual((latest["revision"], latest["previous"]),
                         ("08a7245043f33f74bcdf5e78e7fb7412a2870211", current["revision"]))
        self.assertEqual(latest["observed"], dict(Zone=33, Foliage=8, Enemy=2, Material=20, Mesh=19,
                                                  TerrainLayers=5, WaterMesh=5))
        self.assertEqual((latest["retained"], latest["mesh_cooker"], latest["checker"], list(latest["closed"])),
                         ({"TerrainLayers": 5}, 8, 9, ["N14"]))
        self.assertEqual(ref["proposed"], dict(Zone=34, Foliage=9, Enemy=2, Material=21, Mesh=20, WaterMesh=6))
        self.assertEqual((ref["input_review"], ref["pending"]), ("W10", ["N14"]))
        registry = (DESIGNS / "m7-architecture.md").read_text(encoding="utf-8")
        recook = manifest["scenarios"]["S28"]["checks"]
        self.assertIn("Recook from the line 77 writers (" + ", ".join(
            f"`{name} v{latest['observed'][name]}`" for name in ("Zone", "Foliage", "Material")) + ")", recook)
        self.assertIn(f"from the older [M6 `Zone v{ref['observed']['Zone']}`]", recook)
        self.assertIn(f"{ref['revision']}/crates/sapphire_zone/src/cooked.rs", recook)
        self.assertIn("Zone v29/v30/v31/v32/v33", recook)
        self.assertIn("ZoneSimulation v5", recook)
        self.assertIn(f"Reject truncated Zone v{ref['proposed']['Zone']}", recook)
        for record in (".szone v33→34/35", ".sfoliage v8→9", ".senemy v2", ".smat v20→21", ".smesh v19→20", ".swater v5→6"):
            self.assertIn(record, registry)

    def test_whole_step_ceiling_from_capacity(self):
        def table(path, header):
            lines = iter(path.read_text(encoding="utf-8").splitlines())
            next(line for line in lines if line.startswith("| " + header))
            next(lines)
            for line in lines:
                if not line.startswith("|"):
                    break
                yield [s.strip(" `*") for s in line.strip("|").split("|")]
        ledger = list(table(DESIGNS / "m7-capacity.md", "# | Fixed-step workload"))
        report = list(table(bench.REPORT, "Active row"))
        self.assertEqual([r[0].split()[0] for r in report], ["R4", "R9", "R14", "R18", "R19"])
        for label, tick, physics, floor, fixed, limit, target in report:
            i = int(label.split()[0][1:])
            src = ledger[i - 1]
            t, w, f = map(Decimal, [src[8].split("/")[-1], src[3], src[2]])
            self.assertEqual((t, w, f), tuple(map(Decimal, [tick, physics, floor])))
            self.assertEqual(fixed, f"{100 * (1 - w / t):.2f}%")
            self.assertEqual(limit, f"{100 * (1 - f / t):.2f}%")
            self.assertEqual(Decimal(target), Decimal("0.30") * t)
            self.assertLess(Decimal(target), f)


if __name__ == "__main__":
    unittest.main()
