"""Offline M6 ARM64 pose incidence. No Cargo, native runner or checkout needed."""
from collections import Counter
from contextlib import redirect_stderr
import gzip
from io import StringIO
from pathlib import Path
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_check
    from .jolt import poses
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_check
    from jolt import poses


COLD = b"a,1,6,8,1,1,0,cold,0,1,0\n"
SECOND = b"a,2,6,8,1,1,0,compare,2,1,2\n"


class PoseCapture(unittest.TestCase):
    def test_reference_coverage_and_bias(self):
        self.assertEqual(poses.INPUTS, m7_check.REPLAYS[m7_check.BENCHMARK])
        t = poses.verify()
        self.assertEqual((t["ticks"], t["max_actors"], t["live"]), (90558, 65, 502578))
        self.assertEqual((t["off_field"], t["no_controller"], t["nonlive_checks"]), (25000, 1791, 12543))
        self.assertEqual(t["live"] - t["off_field"] - t["no_controller"], t["rows"])
        self.assertEqual(t["comparable"] + t["cold_rows"] + t["command_rows"] + t["changed_roster_rows"],
                         t["rows"])
        self.assertEqual((t["guarded_skips"], t["rows"]), (225194, 475787))
        self.assertEqual(t["guarded_skips"] - t["defeated_skips"], 114428)
        self.assertEqual(t["nondefeated_reselected"], 114337)
        self.assertEqual(t["nondefeated_reselected"] - t["nondefeated_zero_reselected"], 102302)
        self.assertEqual(t["rows"] - t["defeated"] - t["nondefeated_zero"], 350128)

    def test_samples_cover_every_row_in_most_batches(self):
        ticks, rows, retained, excluded = Counter(), Counter(), Counter(), Counter()
        misses = lost = 0
        with gzip.open(poses.HERE / "pose_ticks.csv.gz", "rb") as trace:
            self.assertEqual(next(trace), poses.TICKS)
            for line in trace:
                name, _, size, _, _, _, _, gate, mask, _, _ = line.split(b",")
                n, eq = int(size), int(mask, 16)
                group = 4 if n <= 4 else 15 if n <= 15 else (name, n)
                ticks[group] += 1
                rows[group] += n
                if gate != b"compare":
                    excluded[gate] += 1
                samples = {0, n // 3, 2 * n // 3, n - 1}
                if any(eq & (1 << i) for i in samples):
                    retained[group] += bin(eq).count("1")
                elif eq:
                    misses += 1
                    lost += bin(eq).count("1")
        chase = (b"nav-chase", 65)
        self.assertEqual(ticks, {4: 63117, 15: 25743, chase: 1698})
        self.assertEqual(rows, {4: 126620, 15: 238797, chase: 110370})
        self.assertEqual(retained, {4: 60940, 15: 153171, chase: 11083})
        self.assertEqual(excluded, {b"cold": 52, b"command": 35, b"roster": 134})
        self.assertEqual((misses, lost), (1884, 3084))

    def test_selection_after_removing_defeated_can_gain_or_lose(self):
        # With six rows the samples are 0,2,4,5. Removing row 0 selects 1,2,4,5.
        # Tick 2 gains row 1. Tick 3 loses row 3 when defeated row 0 stops voting.
        raw = poses.TICKS + COLD + SECOND + b"a,3,6,8,1,1,0,compare,9,1,8\n"
        row, = poses.reconstruct(raw)
        self.assertEqual(row, ("a", 3, 6, 18, 3, 2, 2, 0, 24, 3, 3, 0, 12, 3, 1, 1, 2, 2, 1, 6, 0, 0))

    def test_high_bit_and_empty_filtered_roster(self):
        mask = b"1ffffffffffffffff"
        raw = (poses.TICKS + b"a,1,65,65,0,0,0,cold,0," + mask + b",0\n"
               + b"a,2,65,65,0,0,0,compare," + mask + b"," + mask + b",0\n")
        row, = poses.reconstruct(raw)
        self.assertEqual(row[4:8], (65, 65, 1, 1))
        self.assertEqual(row[13:16], (130, 65, 0))

    def test_corrupt_tick_records(self):
        good = poses.TICKS + COLD + SECOND
        for invalid in (good[1:], good[:-1], good + b"\n", good + COLD,
                        good + COLD.replace(b"a,", b"b,") + COLD,
                        good.replace(b",2,6", b",3,6"), good.replace(b"cold,0", b"cold,1"),
                        good.replace(b"cold,0", b"roster,0"), good.replace(b"compare", b"command"),
                        good.replace(b"compare,2,1", b"compare,2,2"),
                        good.replace(b"2,6,8", b"2,7,9"), good.replace(b"2,6,8", b"2,6,9"),
                        good.replace(b"0,cold", b"1,cold"), good.replace(b"compare,2", b"compare,40"),
                        good.replace(b"compare,2,1,2", b"compare,2,1,40")):
            with self.subTest(record=invalid), self.assertRaises(ValueError):
                list(poses.reconstruct(invalid))
        for bad in (b"+2", b"02", b" 2", b"2 ", b"0x2", b"2_0", b"F", b'"2"', b"2\r", b"2,0"):
            with self.subTest(value=bad), self.assertRaisesRegex(ValueError, "noncanonical"):
                list(poses.reconstruct(good[:-2] + bad + b"\n"))

    def test_input_and_fresh_comparison_fail_closed(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            with self.assertRaisesRegex(ValueError, "tests/replays SHA"):
                poses.check_inputs(root)
            trace = root / "pose_ticks.csv"
            trace.write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "fresh pose_ticks.csv"):
                poses.verify(root)
            self.assertEqual(trace.read_bytes(), b"changed")
            with redirect_stderr(StringIO()), self.assertRaises(SystemExit):
                poses.main(["--comp", tmp])

    def test_pins_cover_source_trace_and_summary(self):
        with TemporaryDirectory() as tmp:
            root = Path(tmp)
            for name in ("poses.rs", "poses.csv", "pose_ticks.csv.gz"):
                (root / name).write_bytes((poses.HERE / name).read_bytes())
            with patch.object(poses, "HERE", root):
                for name in ("poses.rs", "poses.csv", "pose_ticks.csv.gz"):
                    path = root / name
                    original = path.read_bytes()
                    path.write_bytes(gzip.compress(COLD) if name.endswith(".gz") else original[:-1])
                    with self.subTest(name=name), self.assertRaisesRegex(ValueError, "SHA-256"):
                        poses.verify()
                    path.write_bytes(original)
                path.write_bytes(original[:-1])
                with self.assertRaisesRegex(ValueError, "gzip"):
                    poses.verify()
                path.write_bytes(gzip.compress(bytes(1024)))
                with self.assertRaisesRegex(ValueError, "expanded"):
                    poses.read(path, 128, packed=True)


if __name__ == "__main__":
    unittest.main()
