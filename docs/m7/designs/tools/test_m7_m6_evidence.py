"""Synthetic M6 archives for the offline checker. No engine checkout required."""
from hashlib import sha256
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_m6_evidence as audit
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_m6_evidence as audit


def district(development):
    lines = ["# counts"]
    for tier, (size, prewarm) in audit.TIERS.items():
        walks = [tier + "-dusk", tier + "-night", "nature-" + tier + "-dusk"]
        if development:
            walks.append("nature-all-" + tier + "-dusk")
        for walk in walks:
            cells = dict.fromkeys([f"metric {i}" for i in range(399)], None)
            amount = size if development else size // 2
            draws = 1200 if walk.startswith("nature-all-") else 1140
            cells["probe key bytes"] = (amount,) * 3 + (amount * draws,) if walk.startswith("nature-") else None
            cells["pipelines prewarmed"] = (prewarm,) * 4
            cells["water frames under water"] = (0, 0, 1, 22)
            for key in ("precipitation drops", "fog volumes drawn", "dark fog volumes drawn"):
                cells[key] = (0, 0, 1, 2)
            cells["cover snow"] = cells["animation jobs"] = None
            if development:
                cells.update(dict.fromkeys(sorted(audit.ADDED)))
            for key, value in cells.items():
                text = "p50 %d p95 %d worst %d total %d" % value if value else "not exercised"
                lines.append(f"{walk} | {key} | {text}")
    return "\n".join(lines).encode()


def goldens(development):
    scenes = [f"scene-{i}" for i in range(681)]
    if development:
        scenes.extend(sorted(audit.SCENES))
    ron = "".join(f'            (\n                name: "{s}",\n            ),\n' for s in scenes)
    entries = [f"100644 blob {0:040x}\tscenes.ron\0"]
    for family, changed in audit.CHANGED.items():
        for i, scene in enumerate(scenes):
            oid = i + (1000 if development and i < changed else 1)
            entries.append(f"100644 blob {oid:040x}\t{scene}.{family}.png\0")
    return ron.encode(), "".join(entries).encode()


class ReferenceTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.old = district(False), *goldens(False)
        cls.new = district(True), *goldens(True)

    def verify(self, after):
        digest = sha256(b"\0".join(self.old + self.new)).hexdigest()
        with patch.object(audit, "snapshot", side_effect=(self.old, after)), patch.object(audit, "DIGEST", digest):
            audit.check("repo", "benchmark", "development")

    def test_valid_join_no_credit(self):
        with patch("builtins.print") as output:
            self.verify(self.new)
        self.assertIn("223 PNGs changed, 15 added", output.call_args.args[0])
        self.assertIn("No repricing credit", output.call_args.args[0])

    def test_incomplete_duplicate_malformed_and_misassigned_rows(self):
        data = self.new[0]
        first = data.splitlines()[1]
        for bad in (data.replace(first, b""), data + b"\n" + first,
                    data.replace(first, first.replace(b"dusk", b"night")),
                    data.replace(b"metric 3 |", b"other |", 1),
                    data.replace(b"total 22", b"total 22 |", 1),
                    data.replace(b"worst 1 total 22", b"worst 23 total 22", 1)):
            with self.assertRaises(ValueError):
                audit.counts(bad, True)

    def test_absent_controls_false_coverage_and_wrong_deltas(self):
        with self.assertRaisesRegex(ValueError, "missing nature walk controls"):
            audit.compare_counts(self.old[0].replace(b"cover snow", b"other"),
                                 self.new[0].replace(b"cover snow", b"other"))
        for key in (b"precipitation drops", b"dark fog volumes drawn", b"water frames under water"):
            row = next(line for line in self.new[0].splitlines()
                       if line.startswith(b"nature-all-") and key in line)
            with self.assertRaisesRegex(ValueError, "unexpected coverage"):
                audit.compare_counts(self.old[0], self.new[0].replace(
                    row, row.split(b"p50")[0] + b"p50 0 p95 0 worst 0 total 0"))
        for target, replacement in (
            (b"froxel frame lights", b"other"),
            (b"froxels lit | not exercised", b"froxels lit | p50 0 p95 0 worst 0 total 0"),
            (b"total 37748736000", b"total 35861299200"),
            (b"metric 0 | not exercised", b"metric 0 | p50 1 p95 1 worst 1 total 1"),
        ):
            with self.subTest(target=target), self.assertRaises(ValueError):
                audit.compare_counts(self.old[0], self.new[0].replace(target, replacement))

    def test_duplicate_scene_wrong_family_missing_path_and_symlink(self):
        _, manifest, tree = self.new
        for ron, entries in (
            (manifest.replace(b"scene-1\"", b"scene-0\""), tree),
            (manifest, tree.replace(b"scene-1.metal", b"scene-0.metal")),
            (manifest, tree.replace(b"scene-1.metal", b"scene-1.missing")),
            (manifest, tree.rsplit(b"\0", 2)[0] + b"\0"),
            (manifest, tree.replace(b"100644", b"120000", 1)),
        ):
            with self.assertRaises(ValueError):
                audit.golden(ron, entries, 686)

    def test_backend_and_blob_swaps(self):
        counts, ron, tree = self.new
        with self.assertRaisesRegex(ValueError, "by backend"):
            self.verify((counts, ron, tree.replace(b".metal.", b".other.").replace(
                b".dx12-warp.", b".metal.").replace(b".other.", b".dx12-warp.")))
        with self.assertRaisesRegex(ValueError, "blob identities"):
            self.verify((counts, ron, tree.replace(b"scene-0.", b"tmp.").replace(
                b"scene-1.", b"scene-0.").replace(b"tmp.", b"scene-1.")))

    def test_line77_sparse_table(self):
        # The current table has gaps, so only the pinned pairs may be absent.
        old = self.new
        gap = ("fight-effects-heavy-desktop-high-noon", "metric 7")
        names = sorted({name for _, name in audit.counts(old[0], True)[0]})
        added = b"".join(f"\n{gap[0]} | {name} | not exercised".encode() for name in names if name != gap[1])
        table = old[0].replace(b"metric 5 | not exercised", b"metric 5 | p50 1 p95 1 worst 1 total 1", 1) + added
        cells = 16 * len(names)
        pins = dict(LINE47_SCENES=686, LINE47_MOBILE_SCENES=0, LINE77_SCENES=687, LINE77_MOBILE_SCENES=0,
                    LINE77_PNGS=2061, LINE77_COUNTS=(17, len(names), cells + len(names) - 1), LINE77_CHANGED=1,
                    LINE77_ABSENT={gap})
        ron = old[1] + b'            (\n                name: "added",\n            ),\n'
        tree = old[2] + b"".join(f"100644 blob {1:040x}\tadded.{family}.png\0".encode() for family in audit.CHANGED)
        whole = table + f"\n{gap[0]} | {gap[1]} | not exercised".encode()
        row = f"\n{gap[0]} | {names[0]} | not exercised".encode()
        cases = ((table, None), (whole, "count table"), (table.replace(row, b""), "count table"),
                 (old[0] + added, "changed counters"))
        for data, error in cases:
            with self.subTest(error=error), patch.multiple(audit, **pins), patch("builtins.print"), \
                    patch.object(audit, "snapshot", side_effect=(old, (data, ron, tree))):
                if error is None:
                    audit.check_line77("repo", "a", "b")
                else:
                    with self.assertRaisesRegex(ValueError, error):
                        audit.check_line77("repo", "a", "b")

    def test_only_pinned_offline_git_reads(self):
        with patch.object(audit.subprocess, "check_output", return_value=b"") as git:
            with self.assertRaises(ValueError):
                audit.snapshot("engine", "HEAD")
            git.assert_not_called()
            audit.snapshot("engine", "a" * 40)
        self.assertEqual(git.call_count, 3)
        for call in git.call_args_list:
            self.assertEqual(call.args[0][:5], ["git", "--no-replace-objects", "--no-lazy-fetch", "-C", "engine"])
            self.assertIn(call.args[0][5], ("cat-file", "ls-tree"))
            self.assertTrue(call.args[0][-1].startswith("a" * 40 + ":tests/"))


if __name__ == "__main__":
    unittest.main()
