"""Keep the human navigation index in sync with the package and authoring registries."""
from collections import Counter
import json
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from . import check_links, m7_api, m7_context, m7_work
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import check_links
    import m7_api
    import m7_context
    import m7_work

TOOLS = Path(__file__).resolve().parent
D = TOOLS.parent
INDEX = (D.parent / "README.md").read_text(encoding="utf-8")


class NavigationTests(unittest.TestCase):
    def test_handoff_scope_and_calendar_match_both_price_models(self):
        manifest = json.loads((D / "m7-manifest.json").read_text(encoding="utf-8"))
        report = (D / "m7-results.md").read_text(encoding="utf-8")
        self.assertEqual([int(x) for x in re.findall(r"^\| (\d+) · ", report, re.M)],
                         list(range(1, 11)))
        edges = sum(map(len, manifest["prerequisites"].values()))
        self.assertIn(f"{edges:,} unique scheduling edges", report)
        direct = manifest["m6_consumers"]
        links = sum(map(len, direct.values()))
        owners = {k for consumers in direct.values() for k in consumers}
        support = manifest["m6_support"]
        extra = sum(len(v["consumers"]) for v in support.values())
        for doc in (INDEX, report):
            self.assertIn(f"{links} declared links from {len(direct)} M6 inputs", doc)
            self.assertIn(f"{len(support)} additional", doc)
        self.assertIn(f"reach {len(owners)} packages or interfaces directly", report)
        self.assertIn(f"Another {extra} links", report)
        self.assertIn(f"{extra} review links", INDEX)
        for key, unit in (("parts", "early interfaces"), ("spikes", "spikes"),
                          ("scenarios", "scenarios"), ("invariants", "invariants"), ("exits", "exits")):
            self.assertIn(f"{len(manifest[key])} {unit}", report)
        for model in ("five_owner_parent_schedule", "five_owner_priced_schedule"):
            stats = manifest[model]
            gap = stats["optimized_days"] - stats["lower_bound_days"]
            self.assertLessEqual(gap, 0.5)
            self.assertEqual(stats["elapsed_optimum_proven"], gap == 0)
            self.assertIn(f'{stats["lower_bound_days"]:g}-day lower bound', report)
            self.assertIn(f'{stats["optimized_weeks"]:g} weeks', report)
            self.assertIn(f'R receipt on day {stats["phase_receipts"]["R"]["receipt_ready_day"]:g}', report)
        self.assertIn(f'{stats["interface_owner_days"]:g} days from parents', report)

    def test_discovery_does_not_count_migration_keys_as_new_api(self):
        domains, names = m7_api.inventory()
        canonical = {entry["canonical_member"] for entry in names.values() if "canonical_member" in entry}
        report = (D / "m7-results.md").read_text(encoding="utf-8")
        self.assertIn(f"{len(domains)} domain rows", report)
        self.assertIn(f"{len(canonical):,} canonical member names", report)
        self.assertIn(f"{len(names):,} discovery keys", report)
        self.assertIn(f"{len(m7_api.STARTERS)} starters", report)

    def test_design_index_covers_each_package_once(self):
        packages = json.loads((D / "m7-manifest.json").read_text(encoding="utf-8"))["packages"]
        owners = m7_work.WorkIndex().designs
        designs = set()
        assigned = Counter()
        for line in INDEX.splitlines():
            if not line.startswith("| [D") or "](designs/subsystems/" not in line:
                continue
            link, ranges, _ = map(str.strip, check_links.split_table_cells(line))
            code = re.fullmatch(r"\[D(\d+)\]\(designs/subsystems/[^/]+/m7-d\1-[^/]+\.md\)", link)
            self.assertIsNotNone(code, link)
            self.assertNotIn(code[1], designs)
            designs.add(code[1])
            for span in ranges.split(", "):
                part = re.fullmatch(r"`([A-Z]+)(\d+)`(?:–`\1(\d+)`)?", span)
                self.assertIsNotNone(part, span)
                lo, hi = int(part[2]), int(part[3] or part[2])
                self.assertLessEqual(lo, hi)
                for i in range(lo, hi + 1):
                    name = part[1] + str(i)
                    self.assertIn(name, packages)
                    self.assertEqual(part[1], packages[name]["track"])
                    self.assertEqual(link, f"[D{code[1]}](designs/{owners[name]['path']})")
                    assigned[name] += 1
        self.assertEqual(designs, {str(i) for i in range(1, 45)})
        self.assertEqual(assigned, Counter(packages.keys()))

    def test_expanded_track_briefs_preserve_work_and_navigation(self):
        plan = (D / "m7-plan.md").read_text(encoding="utf-8")
        packages = json.loads((D / "m7-manifest.json").read_text(encoding="utf-8"))["packages"]
        by_track = {}
        for key, row in packages.items():
            by_track.setdefault(row["track"], set()).add(key)
        index, register = plan.split("## Package briefs\n", 1)
        quick_links = index.split('<a id="packages"></a>', 1)[1].split("<details>", 1)[0]
        jumps = re.findall(r"\[([A-Z]+)\]\(#track-([a-z]+)\)", quick_links)
        self.assertCountEqual(jumps, [(code, code.lower()) for code in by_track])
        sections = re.split(r'<a id="track-([a-z]+)"></a>', register)
        self.assertCountEqual(sections[1::2], [code.lower() for code in by_track])
        for anchor, block in zip(sections[1::2], sections[2::2]):
            track = anchor.upper()
            with self.subTest(track=track):
                self.assertEqual(block.count("<details>"), 1)
                self.assertTrue(block.strip().endswith("</details>"))
                self.assertIn(f"<summary><strong>{track}</strong>", block)
                self.assertIn(f"· {len(by_track[track])} package", block.split("</summary>")[0])
                self.assertIn("[Index](#packages)", block)
                # Parse visible Markdown rather than counting IDs inside opaque HTML.
                keys = []
                for line in check_links.prose_lines(block):
                    match = re.match(r"^\| \*\*([A-Z]+[0-9]+)\*\* \|", line)
                    if match:
                        keys.append(match[1])
                        self.assertIn(f'<a id="pkg-{match[1].lower()}"></a>', line)
                self.assertCountEqual(keys, by_track[track])

    def test_published_coverage_and_context_size(self):
        guide = (D / "luau/README.md").read_text(encoding="utf-8")
        report = (D / "m7-optimization.md").read_text(encoding="utf-8")
        for doc in (INDEX, guide):
            self.assertIn(f"`{len(m7_api.STARTERS)}` starters", doc)
        self.assertIn(f"`{len(m7_api.RUNTIME_STARTERS)}` Sim and Stage examples", INDEX)
        sizes = {k: len(v) for k, v in m7_context.packs().items()}
        name = max(sizes, key=sizes.get)
        self.assertIn(f"The {name} extract is the largest at {sizes[name]:,} B", report)

    def test_direct_entry_points_from_an_unrelated_directory(self):
        with tempfile.TemporaryDirectory() as work:
            for command in ("m7", "m7_reference", "m7_experiments", "m7_dispatch", "m7_staffing"):
                with self.subTest(command=command):
                    run = subprocess.run([sys.executable, "-ISB", TOOLS / (command + ".py"), "--help"],
                                         cwd=work, capture_output=True)
                    self.assertEqual(run.returncode, 0, run.stderr.decode())
                    self.assertIn(b"usage:", run.stdout)


if __name__ == "__main__":
    unittest.main()
