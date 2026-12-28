"""Offline controls for the warm Luau recheck captures."""
from hashlib import sha256
from pathlib import Path
import re
import subprocess
import sys
import tempfile
import unittest

if __package__:
    from .luau_types import cost
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from luau_types import cost


HERE = Path(cost.__file__).parent


class TypeCost(unittest.TestCase):
    def test_archives_reproduce_published_medians_and_paired_savings(self):
        output = subprocess.check_output(
            [sys.executable, "-ISB", cost.__file__, "--check-captures"], text=True)
        rows = [line.split() for line in output.splitlines() if line.startswith(" ")]
        self.assertEqual(len(rows), 12)
        readme = (HERE / "README.md").read_text(encoding="utf-8")
        for a, b in zip(rows[:6], rows[6:]):
            self.assertEqual(a[0], b[0])
            cells = [f"{x} / {y}" for x, y in zip(a[1:5], b[1:5])]
            self.assertIn(f"| {a[0]} | " + " | ".join(cells) + " |", readme)
        self.assertEqual([r[-2] for r in rows], ["24/24"] * 12)
        self.assertEqual([r[-1] for r in rows], ["24/24"] + ["0/24"] * 5 + ["23/24"] + ["0/24"] * 5)

    def test_full_schedules_keep_public_calls_and_separate_archives(self):
        with tempfile.TemporaryDirectory() as name:
            work = Path(name)
            cost.scheduled(work)
            narrow, prior, current = [(work / f"{variant}.d.luau").read_text(encoding="utf-8")
                                      for variant in ("grouped", "pack", "private")]
            self.assertNotIn("type InspectRun<T>", narrow)
            self.assertIn("type Run<T, Self>", prior)
            self.assertIn("type InspectRun<T>", current)
            self.assertEqual(current.count("read run: Run<T>"), prior.count("read run: Run<T, Atomic<T>>"))
            for n in cost.SIZES:
                self.assertEqual((work / f"{n}.luau").read_bytes(), (work / f"private_{n}.luau").read_bytes())
        output = subprocess.check_output(
            [sys.executable, "-ISB", cost.__file__, "--scheduler", "--check-captures"], text=True)
        rows = [line.split() for line in output.splitlines() if line.startswith(" ")]
        self.assertEqual(len(rows), 12)
        readme = (HERE / "README.md").read_text(encoding="utf-8")
        for a, b in zip(rows[:6], rows[6:]):
            cells = [f"{x} / {y}" for x, y in zip(a[1:], b[1:])]
            self.assertIn(f"| {a[0]} | " + " | ".join(cells) + " |", readme)
        first = (HERE / "scheduler-1.csv").read_text(encoding="ascii")
        with self.assertRaisesRegex(ValueError, "header"):
            cost.samples(first)
        original = first.replace(",".join(cost.SCHEDULE_HEADER), ",".join(cost.HEADER))
        self.assertEqual(cost.schedule_csv(original), first)
        with self.assertRaises(ValueError):
            cost.schedule_csv(first)

    def test_mixed_sites_use_the_live_catalogue_and_identical_public_scripts(self):
        with tempfile.TemporaryDirectory() as name:
            work = Path(name)
            cost.scheduled(work, mixed=True)
            self.assertEqual(sha256(b"".join(f.read_bytes() for f in sorted(work.iterdir()))).hexdigest(),
                             "779a88915031ffe1f430e0386a375d8e2c1993faedb70c6175e95705fe2b25e1")
            repeated, shared, bound = [(work / f"{slot}.d.luau").read_text(encoding="utf-8")
                                       for slot in ("grouped", "pack", "private")]
            self.assertIn("type Run<T, Self>", repeated)
            self.assertIn("type InspectRun<T>", shared)
            self.assertEqual(bound.count(": Signal<Builder<"), 256)
            self.assertIn("(Signal<B, K, F...>, F...) -> B", bound)
            for n in cost.SIZES:
                script = (work / f"{n}.luau").read_text(encoding="utf-8")
                self.assertEqual(script, (work / f"private_{n}.luau").read_text(encoding="utf-8"))
                self.assertEqual(len(cost.CALL.findall(script)), n)
            extras = script.splitlines()[-250:]
            self.assertEqual(len(set(cost.CALL.findall("\n".join(extras)))), 8)
            subsets = set()
            for line in extras:
                subset = tuple(re.findall(r":(\w+)\(", line))
                self.assertEqual(subset[-1], "run")
                subsets.add(subset[:-1])
            self.assertEqual(len(subsets), 32)
            for key in ("quest_started", "quest_failed", "quest_completed"):
                self.assertIn(f'Signal<Builder<QuestEvent>, "{key}", {{key: "harbor_watch"}}?>', bound)
                self.assertIn(f'Rule.when(Events.{key}, {{key = "harbor_watch"}})', script)
                self.assertIn(f"Rule.when(Events.{key})", script)
            for key, value in (("mount_result", "take_saddle"), ("affordance_result", "use_bench")):
                self.assertIn(f'Rule.when(Events.{key}, {{key = "{value}"}})', script)
                self.assertNotIn(f"Rule.when(Events.{key})", script)

    def test_mixed_results_have_distinct_columns_and_reproduce_the_table(self):
        output = subprocess.check_output(
            [sys.executable, "-ISB", cost.__file__, "--mixed", "--check-captures"], text=True)
        rows = [line.split() for line in output.splitlines() if line.startswith(" ")]
        self.assertEqual(len(rows), 12)
        readme = (HERE / "README.md").read_text(encoding="utf-8")
        for a, b in zip(rows[:6], rows[6:]):
            cells = [f"{x} / {y}" for x, y in zip(a[1:], b[1:])]
            self.assertIn(f"| {a[0]} | " + " | ".join(cells) + " |", readme)
        with self.assertRaisesRegex(ValueError, "header"):
            cost.samples((HERE / "mixed-1.csv").read_text(encoding="ascii"), header=cost.SCHEDULE_HEADER)

    def test_changed_but_well_formed_capture(self):
        with tempfile.TemporaryDirectory() as tmp:
            (Path(tmp) / "paired.csv").write_bytes((HERE / "repeat.csv").read_bytes())
            with self.assertRaisesRegex(ValueError, "paired.csv SHA-256 mismatch"):
                cost.check_captures(Path(tmp))

    def test_exact_rows_trials_and_permutations(self):
        lines = (HERE / "paired.csv").read_text().splitlines()
        for bad in [lines[1:], lines[:-1], lines + lines[1:2], [*lines[:1], *lines[2:]],
                    [lines[0], lines[2], lines[1], *lines[3:]]]:
            with self.assertRaises(ValueError):
                cost.samples("\n".join(bad))
        for row in ["6,0,012,1,1,1", "1,1,012,1,1,1", "1,0,021,1,1,1", "1,0,012,1,1", "1,0,012,1,1,1,1"]:
            with self.subTest(row=row), self.assertRaises(ValueError):
                cost.samples("\n".join([lines[0], row, *lines[2:]]))

    def test_every_method_requires_finite_positive_times(self):
        lines = (HERE / "paired.csv").read_text().splitlines()
        for column in range(3, 6):
            for value in ["0", "-1", "inf", "nan", "", "abc"]:
                row = lines[1].split(",")
                row[column] = value
                with self.subTest(column=column, value=value), self.assertRaises(ValueError):
                    cost.samples("\n".join([lines[0], ",".join(row), *lines[2:]]))


if __name__ == "__main__":
    unittest.main()
