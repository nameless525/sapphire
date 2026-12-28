"""Audit the two frozen LC5 host reports offline. Timings confer no device price."""
from decimal import Decimal
from pathlib import Path
from typing import NamedTuple
import unittest


DESIGNS = Path(__file__).resolve().parents[1]
HERE = DESIGNS / "tools" / "locked_census"
PHASES = ("prepare", "fold")
WIDTHS = range(1, 5)
SCALAR = ("old-prepare", "old-fold")
COLUMN = ("column-prepare", "column-fold")
CONTROLS = ("canonical-prepare", "retained-prepare", "retained-fold")
AUX = ("column-import", "column-export", "staged-export",
       "full-certify", "hot-guard", "one-row-refresh")
ROUNDS, ITERATIONS = 31, 50_000


def partitions(rows):
    """Count ordered contiguous cuts independently for each phase."""
    ways = [1]
    for _ in range(rows):
        ways.append(sum(ways[-4:]))
    return ways[-1]


def schema():
    # A scalar ten-row pass always calls once per habitat, even when paired
    # with width four. The other arms pay for a final partial call in full.
    for scope in ("single", "ten"):
        for width in WIDTHS:
            for arm in SCALAR + CONTROLS + COLUMN:
                step = 1 if arm in SCALAR else width
                jobs = len(range(0, 10, step)) if scope == "ten" else 1
                yield (scope, str(width), arm), jobs
    for width in WIDTHS:
        for arm in (SCALAR if width == 1 else ()) + COLUMN:
            yield ("pooled", str(width), arm), 1
    for arm in AUX:
        yield ("ten", "-", arm), 1


class Timing(NamedTuple):
    median: Decimal
    p95: Decimal
    maximum: Decimal


class LockedCapture(unittest.TestCase):
    def setUp(self):
        self.readme = (HERE / "README.md").read_text(encoding="utf-8")
        self.sample = self.capture("sample.txt")
        self.repeat = self.capture("repeat.txt")

    def capture(self, name):
        lines = (HERE / name).read_text(encoding="ascii").splitlines()
        cuts = partitions(10)
        header = [
            "Darwin 27.0.0 arm64",
            "Apple clang version 17.0.0 (clang-1700.6.3.2)",
            "clang++ -O3 -std=c++17 -Wall -Wextra -Werror -ffp-contract=off bloom.cpp",
            "Python D44 parity for 10 locked rows, staged and final, including ceilings",
            "Python LC15 post-growth parity for route 9 blocked/open, moved 0/65536 raw",
            f"independent column partitions {cuts} x {cuts} passed",
            "parity 10001 x 10 rows, widths 2/3/4, 4 profile rejects",
            f"{ROUNDS} shuffled rounds x {ITERATIONS} iterations, ns/iteration (one job or all ten habitats)",
            "scope  N arm                jobs  median     p95      max",
        ]
        self.assertEqual(lines[:len(header)], header, name)
        rows = {}
        for number, line in enumerate(lines[len(header):], len(header) + 1):
            where = f"{name}:{number}"
            fields = line.split()
            self.assertEqual(len(fields), 7, where)
            key = tuple(fields[:3])
            self.assertNotIn(key, rows, where)
            for value in fields[4:]:
                self.assertRegex(value, r"^[0-9]+\.[0-9]{3}$", where)
            timing = Timing(*map(Decimal, fields[4:]))
            self.assertTrue(0 < timing.median <= timing.p95 <= timing.maximum, where)
            rows[key] = fields[3], timing
        self.assertEqual({key: jobs for key, (jobs, _) in rows.items()},
                         {key: str(jobs) for key, jobs in schema()}, name)
        return {key: timing for key, (_, timing) in rows.items()}

    def test_wide_capture_keeps_controls_and_separate_phases(self):
        lines = (HERE / "wide.txt").read_text(encoding="utf8").splitlines()
        self.assertIn("37 packet boundaries, 406 staged exports, 406 x 406 independent cuts passed", lines)
        expected = {}
        for phase in PHASES:
            for width in (1, 2, 3, 4, 8):
                for start in range(11-width):
                    expected[str(width), start, phase] = 1
            for start in range(3):
                expected["4/4", start, phase] = 2
            for cut in ("4/4/2", "8/2", "2/8", "1/8/1", "1/1/8", "8/1/1"):
                expected[cut, 0, phase] = len(cut.split("/"))
        rows = {}
        header, = (i for i, row in enumerate(lines) if row.split()[:2] == ["cut", "offset"])
        for line in lines[header+1:]:
            cut, index, phase, entries, *values = line.split()
            key = cut, int(index), phase
            self.assertEqual(int(entries), expected.pop(key))
            t = Timing(*map(Decimal, values))
            self.assertTrue(0 < t.median <= t.p95 <= t.maximum)
            rows[key] = t
        self.assertFalse(expected)
        self.assertEqual(len(rows), 92)
        for phase in PHASES:
            self.assertLess(rows["8/2", 0, phase].median, rows["4/4/2", 0, phase].median)
        self.assertGreater(rows["8", 1, "fold"].median, rows["4/4", 1, "fold"].median)
        self.assertGreater(rows["2/8", 0, "fold"].p95, rows["4/4/2", 0, "fold"].p95)

    def test_capture_scope_and_independent_partitions(self):
        cuts = partitions(10)
        for claim in (f"{10_001*10:,} rows", f"All {cuts} possible contiguous partitions",
                      f"all {cuts} fold partitions", f"{ITERATIONS:,} calls or ten-row passes",
                      "256 warmups", f"{ROUNDS} rounds", "steady clock on one warm arm64 host",
                      "no governor price or release credit", "They do not bound individual job latency"):
            self.assertIn(claim, self.readme)

    def test_readme_tables_distinguish_ten_row_passes_from_calls_across_offsets(self):
        def row(label, scope, width, arms):
            cells = [label]
            for arm in arms:
                t = self.sample[scope, str(width), arm]
                pair = t[:2] if scope == "ten" else t[1:]
                cells.append(" / ".join(map(str, pair)))
            return cells

        actual = [[cell.strip() for cell in line.strip("|").split("|")]
                  for line in self.readme.split("## Separate eight-row experiment", 1)[0].splitlines()
                  if line.startswith("|") and "---" not in line]
        self.assertEqual(actual, [
            ["All ten rows", "Preparation median / p95", "Fold median / p95"],
            row("Old scalar paired with width four", "ten", 4, SCALAR),
            row("Column, ten single calls", "ten", 1, COLUMN),
            row("Column, 3/3/3/1", "ten", 3, COLUMN),
            row("Column, 4/4/2", "ten", 4, COLUMN),
            ["One call across offsets", "Preparation p95 / max", "Fold p95 / max"],
            row("Old, one habitat", "pooled", 1, SCALAR),
            *(row(f"Column, {word}", "pooled", n, COLUMN)
              for n, word in enumerate(("one", "two", "three", "four"), 1)),
        ])

    def test_four_habitat_capture_keeps_all_replay_pairs(self):
        lines = (HERE / "growth.txt").read_text(encoding="utf8").splitlines()
        self.assertIn("Each replay visits 256 habitats, 1024 lane steps, 10 preparations and 10 folds.", lines)
        self.assertEqual(sum(line.startswith("31 shuffled rounds x 1024 calls, 64 warmups,")
                             for line in lines), 6)
        runs = []
        for line in lines:
            fields = line.split()
            if fields == ["phase", "median", "p95", "max"]:
                runs.append({})
            elif len(fields) == 4 and runs and fields[1].replace(".", "").isdigit():
                name = fields[0]
                self.assertNotIn(name, runs[-1])
                for value in fields[1:]:
                    self.assertRegex(value, r"^[0-9]+\.[0-9]{3}$")
                timing = Timing(*map(Decimal, fields[1:]))
                self.assertTrue(0 < timing.median <= timing.p95 <= timing.maximum)
                runs[-1][name] = timing
        self.assertEqual(len(runs), 6)
        self.assertEqual(sum("-DM7_PORTABLE_GROWTH" in line for line in lines), 3)

        def comparison(label, original, candidate, results):
            times = [(sample[original].median, sample[candidate].median) for sample in results]
            gains = [100*(a-b)/a for a, b in times]
            extent = "–".join(dict.fromkeys(f"{x:.1f}" for x in (min(gains), max(gains))))
            return [label, *(f"{n:,.3f}" for n in times[0]), extent+"%"]

        section = self.readme.split("### Four habitats per growth vector\n", 1)[1].split("\n### ", 1)[0]
        table = [[cell.strip() for cell in line.strip("|").split("|")]
                 for line in section.splitlines() if line.startswith("|") and "---" not in line]
        pairs = (("BS1a", "BS1a", "simd-BS1a"), ("BS1b", "BS1b", "simd-BS1b"),
                 ("Directory and scalar preparation/fold", "scalar-directory", "simd-scalar"),
                 ("ORD1 and 4/4/2", "442-ORD1", "simd-442-ORD1"),
                 ("Original five scans and 4/4/2", "442-exact-5x4", "simd-442-exact"))
        self.assertEqual(table, [
            ["Same work in each pair", "Scalar median ns, first run", "Vector median ns, first run",
             "Median time reduction over three runs"],
            *(comparison(*pair, runs[:3]) for pair in pairs)])
        for pair in pairs:
            portable = comparison(*pair, runs[3:])
            if pair == pairs[2]:
                self.assertIn("Directory replay medians fell "+portable[-1], section)
        self.assertEqual(sum(r["simd-442-ORD1"].maximum > r["442-ORD1"].maximum for r in runs[3:]), 1)

    def test_excluded_controls_and_separate_costs(self):
        canonical, retained, old = (self.sample["single", "4", arm].median
                                    for arm in (*CONTROLS[:2], "old-prepare"))
        self.assertIn("Both are excluded alternatives", self.readme)
        self.assertIn(f"preparation medians were {canonical} and {retained} ns against {old} ns",
                      self.readme)
        self.assertIn("320 B reserved, 96 B touched at 4/4/2", self.readme)
        load, save, stage, full, hot, dirty = (self.sample["ten", "-", arm].median for arm in AUX)
        self.assertIn(f"certification took {hot}, {dirty} and {full} ns", self.readme)
        self.assertIn(f"detail import and export took {load} and {save} ns", self.readme)
        self.assertIn(f"pre-growth export took {stage} ns including private totals", self.readme)
        locked = (DESIGNS / "m7-locked.md").read_text(encoding="utf-8")
        self.assertIn(f"median clean check takes {hot} ns against {full} ns", locked)
        self.assertIn(f"Import and export alone take {load} and {save} ns", locked)

    def test_partial_packet_tails_and_repeat(self):
        prep, fold = (self.repeat["ten", "4", arm].median for arm in COLUMN)
        self.assertIn(f"(repeat.txt) measured {prep} and {fold} ns", self.readme)
        self.assertIn("partial-packet maxima varied between runs", self.readme)
        # Describe only these observations. Avoid treating any sample as a
        # latency bound or requiring the repeat to reproduce the same tails.
        exceeded = set()
        for phase in PHASES:
            old = self.sample["pooled", "1", "old-" + phase]
            by_width = {n: self.sample["pooled", str(n), "column-" + phase] for n in WIDTHS}
            self.assertEqual(max(by_width, key=lambda n: by_width[n].p95), 3)
            for n, timing in by_width.items():
                if timing.maximum > old.maximum:
                    exceeded.add((n, phase))
                if n in (2, 3):
                    other = self.repeat["pooled", str(n), "column-" + phase]
                    self.assertNotEqual(timing.maximum, other.maximum)
        self.assertEqual(exceeded, {(2, "prepare"), (2, "fold"), (3, "prepare")})
        self.assertIn("slowest p95 occurs at three rows", self.readme)
        self.assertIn("two-row preparation and fold maxima and the three-row preparation maximum "
                      "exceeded their scalar counterparts", self.readme)

    def test_summary_uses_paired_host_medians_only(self):
        old = [self.sample["ten", "4", arm].median for arm in SCALAR]
        new = [self.sample["ten", "4", arm].median for arm in COLUMN]
        locked = (DESIGNS / "m7-locked.md").read_text(encoding="utf-8")
        self.assertIn(f"preparation fell from {old[0]} to {new[0]} ns and fold from "
                      f"{old[1]} to {new[1]} ns", locked)
        self.assertIn("They do not price a WU", locked)
        report = (DESIGNS / "m7-results.md").read_text(encoding="utf-8")
        prep, fold = (round(100 * (a-b) / a) for a, b in zip(old, new))
        self.assertIn(f"{partitions(10)**2:,} combinations of packet boundaries", report)
        self.assertIn(f"fell by about {prep}% and {fold}% on the host", report)
        self.assertIn("measurements are separate from the ledger comparisons", report)
        self.assertIn("For ten already resident bloom rows in groups of 4/4/2", report)


if __name__ == "__main__":
    unittest.main()
