"""Offline controls for native scorecards. No compilers, timing gates or process launches."""
from collections import Counter
import copy
from pathlib import Path
import re
import sys
import unittest

if __package__:
    from . import m7_fieldbook as f, m7_kernel_delta as d, m7_kernels as k
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_kernel_delta as d
    import m7_kernels as k
    import m7_fieldbook as f


class KernelEvidenceTests(unittest.TestCase):
    def test_published_pair(self):
        raw = k.TOOLS / "kernel_evidence/arm64.json"
        md = k.TOOLS.parent / "m7-kernel-evidence.md"
        data = k.load(raw)
        self.assertEqual(k.render(data).encode(), md.read_bytes())
        data["sha256"] = "invalid"
        with self.assertRaisesRegex(ValueError, "checksum"):
            k.check(data)

    def test_current_suite_summaries(self):
        # These four summaries publish all eight current pairs. Round 6 in
        # m7-optimization.md deliberately preserves the original measurements.
        aliases = {tag: name for name, (title, *_) in k.SUITES.items() for tag in (title, name + ".rs")}
        suite = re.compile("|".join(map(re.escape, aliases)))
        pair = re.compile(r"\b(\d+) (?:Rust )?tests(?:,| and) (?:overall )?digest (0x[0-9a-f]{16})\b")
        for doc in ("../README.md", "m7-results.md", "m7-integrated-review.md", "m7-five-rounds.md"):
            seen = set()
            for number, line in enumerate((k.TOOLS.parent / doc).read_text(encoding="utf-8").splitlines(), 1):
                text = line.replace("`", "").replace("*", "")
                for match in pair.finditer(text):
                    names = suite.findall(text, 0, match.start())
                    self.assertTrue(names, f"{doc}:{number}")
                    key = aliases[names[-1]]
                    self.assertEqual((int(match[1]), match[2]), k.CORE[key], f"{doc}:{number} {key}")
                    seen.add(key)
            self.assertEqual(seen, k.CORE.keys(), doc)

    def test_source_coverage(self):
        files = k.sources(k.RENDER)
        self.assertIn("wgsl_gate_cases.txt", files)  # include_str! only in --test
        self.assertIn("graphics/src/overlay.wgsl", files)  # file opened at runtime
        self.assertIn("transfer/src/bin/glyphs/filter.wgsl", files)
        world = k.sources("world_render_core_v2")
        self.assertIn("water/phase.rs", world)  # normalized ../ path
        self.assertIn("hearing/tests.rs", world)  # child of mod.rs
        self.assertEqual(k.flags("x86_64")[-2:], ["-C", "target-feature=-fma"])
        self.assertNotIn("target-feature=-fma", k.flags("arm64"))

    def test_paired_delta_is_not_ratio_of_medians(self):
        row = dict(us=[[1, 1], [2, 4], [8, 4]], baseline="standard: test", id="A",
                   work=[10, 2], bytes=[10, 1], labels=["meets target", "below target", "below target"])
        self.assertEqual(k.change(row), 0)
        self.assertIn("2.00 (1.00) | 4.00 (0.00)", k.table_row(row))
        self.assertIn("1/3 meet", k.table_row(row))
        row.update(baseline="uncached", labels=["no fair baseline"] * 3)
        self.assertNotIn("%", k.table_row(row))

    def test_native_adapters_and_repeat_identity(self):
        for name, (_, schema, _, _) in k.SUITES.items():
            with self.subTest(name=name):
                items = []
                for pin in k.pins(name):
                    row = {key: val for key, val in pin.items() if key not in ("work", "bytes")}
                    row.update(name="fixture", invariant_ok=True, passed=True, savings=(
                        "below target" if k.fair(pin) else "no fair baseline"))
                    if pin["work"]:
                        row["baseline_work"], row["optimized_work" if name == k.PHYSICS else "v2_work"] = pin["work"]
                        if name == k.VM:
                            row.update(scalar_us=2, vm_w1_us=1, vm_w8_us=3, ml_radix_design_estimate_pct=99)
                        elif name == k.PHYSICS:
                            row.update(baseline_us=2, optimized_us=1)
                        elif name == k.RENDER:
                            row.update(baseline_us=2, opt_us=1)
                        else:
                            row.update(baseline_us=2, v2_us=1)
                    if pin["bytes"]:
                        if name == k.PHYSICS:
                            row["mem_baseline_bytes"], row["mem_optimized_bytes"] = pin["bytes"]
                        else:
                            row["baseline_bytes"], row["v2_bytes"] = pin["bytes"]
                    items.append(row)
                _, digest = k.CORE[name]
                report = dict(suite=name, schema_version=schema, all_passed=True, savings_target_pct=70.0,
                              overall_state_digest=digest, state_digest=digest)
                report["gates" if name == k.VM else "kernels"] = items
                if name == k.RENDER:
                    report["wgsl_contracts"] = [
                        dict(name=k.relative(p).replace("/src/bin/", "/").replace("/src/", "/"),
                             bytes=p.stat().st_size) for p in k.shaders()]
                suite = dict(rows=[])
                k.record(name, suite, report)
                k.record(name, suite, report)
                self.assertEqual(suite["rows"][0]["us"], [[2, 1], [2, 1]])
                self.assertNotIn("estimate", k.encode(suite))
                if name == k.VM:
                    self.assertEqual([len(row["us"]) for row in suite["rows"]], [2, 0, 2, 0, 0, 0])
                items[0]["baseline_work"] += 1
                with self.assertRaisesRegex(ValueError, "changed"):
                    k.record(name, suite, report)
                items[0]["invariant_ok"] = False
                with self.assertRaises(ValueError):
                    k.record(name, suite, report)

    def test_offline_rejections(self):
        name = k.VM
        tests, digest = k.CORE[name]
        suite = dict(rows=k.pins(name), sources=k.sources(name), tests=tests, digest=digest,
                     abi="Sapphire M7 SimKernelVM ABI & Scratch Proofs: PASS")
        for row in suite["rows"]:
            row.update(name=row["id"], us=[[3, 2]] if row["work"] else [],
                       labels=["below target" if k.fair(row) else "no fair baseline"])
        k.check_suite(name, suite, 1)
        for change in (dict(tests=0), dict(digest=""), dict(abi="ABI failed"), dict(sources={})):
            with self.assertRaises(ValueError):
                k.check_suite(name, dict(suite, **change), 1)
        for change in (dict(id="K2"), dict(digest_4051=""), dict(work=[0, 0]), dict(bytes=[1, 2]),
                       dict(labels=["no fair baseline"]), dict(labels=["meets target"]), dict(baseline="synthetic"),
                       dict(us=[]), dict(us=[[True, 1]]), dict(us=[[float("nan"), 2]])):
            changed = copy.deepcopy(suite)
            changed["rows"][0].update(change)
            with self.assertRaises(ValueError):
                k.check_suite(name, changed, 1)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            k.decode('{"runs":1,"runs":2}')


class PairedRevisionTests(unittest.TestCase):
    def test_complete_balance_including_neighbors(self):
        names = k.SUITES.keys()
        n = len(names)
        plan = d.schedule(2 * n)
        self.assertEqual(len(plan), 2 * n)
        ranks = Counter()
        neighbors = Counter()
        for row in plan:
            self.assertEqual(dict(row).keys(), names)
            ranks.update((i, suite, arm) for i, (suite, arm) in enumerate(row))
            neighbors.update((a[0], b[0]) for a, b in zip(row, row[1:]))
        self.assertEqual(ranks, Counter((i, s, a) for s in names for i in range(n) for a in (d.OLD, d.NEW)))
        self.assertEqual(neighbors, Counter({(a, b): 2 for a in names for b in names if a != b}))
        self.assertEqual(d.schedule(4 * n), 2 * plan)
        for invalid in (-2, 0, False, 2 * n - 1, 2 * n + 1):
            with self.assertRaises(ValueError):
                d.schedule(invalid)

    def test_different_comparators_are_not_speedups(self):
        x = dict(name="fixed", digest="a", baseline="m6: plain", work=[71, 38], bytes=[109, 55],
                 us=[[9, 4], [9, 2], [9, 3], [9, 2]])
        y = dict(x, us=[[9, 2], [9, 2], [9, 1], [9, 4]])
        orders = [d.OLD, d.NEW, d.OLD, d.NEW]
        tag, values, result = d.compare(x, y, orders)
        self.assertEqual((tag, result[:2]), ("same", (2, 1)))
        self.assertEqual(values[2:], ["-25.0%", "-58.3% / +50.0%"])
        self.assertEqual(d.category(x, dict(y, bytes=[109, 41])), "recounted")
        for fields in (dict(id="other"), dict(name="other"), dict(baseline="m6: new"), dict(digest="b"),
                       dict(work=[20, 38]), dict(bytes=[]), dict(digest_multi10="b")):
            tag, values, result = d.compare(x, dict(y, **fields), orders)
            self.assertEqual((tag, values[-2:], result), ("changed", ["—", "—"], None))
        self.assertIsNone(d.compare(dict(x, us=[]), dict(y, us=[]), [])[2])
        self.assertEqual(d.counts([300, 121], [300, 121]), "121")
        self.assertEqual(d.counts([200, 180], [200, 120]), "180 → 120")

    def test_frozen_kit(self):
        with d.original() as start:
            self.assertEqual(len(start.core), 8)
            self.assertEqual(sum(n for n, digest in start.core.values()), 999)
            self.assertEqual(sum(len(k.pins(s, start)) for s in k.SUITES), 108)
            self.assertNotEqual(k.sources(k.PHYSICS, start), k.sources(k.PHYSICS))
            self.assertEqual({k.relative(p, start) for p in k.shaders(start)},
                             {k.relative(p) for p in k.shaders()})
        self.assertFalse(start.tools.exists())

    def test_current_and_frozen_bindings(self):
        pair = d.read(d.EVIDENCE / "before-after.json")
        current = d.read(d.EVIDENCE / "arm64.json")
        edited = copy.deepcopy(pair)
        edited["order"][0][0][1] = d.NEW
        self.assertNotEqual(edited["order"], pair["order"])
        with self.assertRaisesRegex(ValueError, "comparison checksum"):
            d.check(edited, current)
        edited["sha256"] = k.fingerprint(edited)
        with self.assertRaisesRegex(ValueError, "execution schedule"):
            d.check(edited, current)
        with self.assertRaisesRegex(ValueError, "different second capture"):
            d.check(pair, dict(current, sha256="another capture"))
        edited = copy.deepcopy(pair)
        before = edited["before"]
        before["suites"][k.PHYSICS]["sources"].popitem()
        before["sha256"] = k.fingerprint(before)
        edited["sha256"] = k.fingerprint(edited)
        with self.assertRaisesRegex(ValueError, "source set"):
            d.check(edited, current)
        for fields in (dict(schema=True), dict(runs=0), dict(schema=1.0)):
            with self.assertRaisesRegex(ValueError, "schema or runs"):
                k.check(dict(current, **fields))


class FieldbookTests(unittest.TestCase):
    def test_local_evidence_only(self):
        for bad in ("//other", "https://other/x", "./m7-plan.md", "tools/../m7-plan.md",
                    "tools//m7.py", "m7-plan.md#other", "m7-valley-lab.html#",
                    "m7-valley-lab.html#absent", "m7-valley-lab.html#hook#hook"):
            with self.subTest(bad=bad), self.assertRaises(ValueError):
                f.target(bad)

    def test_all_designs_and_studies(self):
        cards = f.entries.CARDS
        rows = f.catalog(cards)
        self.assertEqual({row["id"] for row in rows}, set(range(1, 45)))
        self.assertEqual(Counter(row["pillar"] for row in rows), {1: 11, 2: 9, 3: 15, 4: 5, 5: 4})
        self.assertEqual(len({x["href"] for x in f.studies()}), 12)
        for bad in (cards[1:], cards + cards[:1],
                    [(*cards[0][:-1], {"First": "m7-plan.md", "Second": "m7-plan.md"})] + cards[1:]):
            with self.assertRaises(ValueError):
                f.catalog(bad)

    def test_every_edit_matches_the_impact_register(self):
        # The browser traverses the published links. Compare the node sets,
        # including indirect users and finish joins, not just their sizes.
        m7 = f.m7_work.m7
        data = {r["id"]: r for r in f.work_catalog()}
        packages, gates, scenarios, _, exits = m7.parse()
        edges, phase, _, _ = m7.graph(packages, gates, scenarios)
        self.assertEqual(data.keys(), phase.keys())
        self.assertEqual({s: key for key, row in data.items() for s in row["slices"]}, m7.SLICES)
        self.assertEqual(data["D3"]["design"], 7)
        self.assertEqual(data["D3"]["finish"], ["ED12", "ED13", "ED14"])
        self.assertIn("S107.Q", data["LC17"]["gates"])
        self.assertNotIn("S107.Q", data["LC0"]["gates"])
        queries = [[k] for k in data]
        reports = m7.impact_reports(queries, edges, packages, scenarios, exits)
        visited = set()
        for (key, row), report in zip(data.items(), reports):
            visited.add(key)
            self.assertEqual(report["requested"], [key])
            self.assertEqual({name for name, _ in row["before"]}, edges[key])
            todo = [key] + [k for k, x in data.items() if k != key and x["owner"] == key]
            seen = set()
            while todo:
                item = todo.pop()
                if item not in seen:
                    seen.add(item)
                    todo.extend(data[item]["after"])
            self.assertEqual(seen, set(report["invalidate_consumers_first"]), key)
            self.assertEqual(row["impact"], dict(nodes=len(seen), packages=len(seen & packages.keys()),
                                                 scenarios=len(report["scenario_phases"]),
                                                 exits=len(report["scenario_exits"])), key)
        self.assertEqual(visited, data.keys())

    def test_report_and_fieldbook_agree(self):
        # Rebuild both reports, including the starting tree checks, before the browser data.
        raw = f.source()
        self.assertEqual(f.OUTPUT.read_bytes(), raw)
        data = k.decode(raw.decode("ascii").split("window.sapphireFieldbook=", 1)[1].rstrip(";\n"))
        rows = [r for suite in data["suites"] for r in suite["rows"]]
        self.assertEqual(len(rows), 108)
        self.assertEqual(sum(r["times"] is None for r in rows), 4)
        for row in rows:
            if row["pins"] == "changed" or not row["times"]:
                self.assertIsNone(row["wins"])
                self.assertIsNone(row["delta"])
            else:
                self.assertLessEqual(sum(row["wins"]), data["runs"])
                self.assertEqual(len(row["mad"]), 2)
        self.assertNotIn(b"<", f.render({"title": "</script>"}))


if __name__ == "__main__":
    unittest.main()
