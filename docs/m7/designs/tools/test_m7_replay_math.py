"""Independent checks for retained G1 and candidate query evidence."""
from collections import Counter
from fractions import Fraction
import math
from pathlib import Path
from statistics import median
import struct
import unittest

if __package__:
    from .glam import replay
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from glam import replay

TOOLS = Path(__file__).resolve().parent


class CombatWitness(unittest.TestCase):
    def test_equivalence_classes_and_event_deltas(self):
        data = replay.retained()
        self.assertEqual((data["ticks"], data["replays"]), (90558, 52))
        hashes = data["hashes"]
        self.assertNotEqual(hashes["stock"], hashes["full"])
        self.assertEqual({k for k, v in hashes.items() if v == hashes["full"]},
                         {"full", "cross", "inverse", "y"})
        self.assertEqual({k for k, v in hashes.items() if v == hashes["stock"]},
                         {"stock", "other", "passthrough", "forward", "xz", "observe"})
        self.assertEqual(data["observer_calls"], 62)
        by_name = Counter(row["replay"] for row in data["changes"])
        self.assertEqual(set(by_name), replay.m7_replays.DIFFERENCES)
        self.assertEqual(by_name["ward-whole-walk"], 3)
        fields = {}
        for row in data["changes"]:
            # Two of the affected ticks also contain an unchanged second contact.
            self.assertEqual(len(row["old"]), 2 if row["tick"] in (476, 480) else 1)
            self.assertEqual(row["old"][1:], row["new"][1:])
            old, new = row["old"][0], row["new"][0]
            self.assertEqual(len(old), len(new))
            self.assertEqual(old[:5], new[:5])
            fields[row["tick"]] = [i for i, (a, b) in enumerate(zip(old, new)) if a != b]
        self.assertEqual(fields, {480: [8, 9, 10, 11, 12], 476: [11, 12],
                                  5005: [6, 8, 10, 11, 12], 5106: [8, 11],
                                  9637: [5], 11526: [8, 12]})

    def test_checkpoint_validation_observes_only_archived_bits(self):
        files = {"checksums.test.txt": b"architecture test\nreplay run 2\n"
                 b"0 0000000000000001\n2 deadbeefdeadbeef 1234\n"}
        def check(first, mid, end):
            replay.check_trail(files, {"run": [first, mid, end]}, "test")
        end = 0xdeadbeefdeadbeef
        check(1, 0x1234, end)
        check(1, 0xbeef1234, end)
        for row in ((65537, 0x1234, end), (1, 0x1235, end), (1, 0x1234, end & 65535)):
            with self.assertRaises(ValueError):
                check(*row)

    def test_endpoint_uses_rounded_product(self):
        h, d = 0.001, -(2.0 ** -149)
        product, = struct.unpack("<f", struct.pack("<f", h * d))
        self.assertTrue(d < 0)
        self.assertEqual(math.copysign(1, product), -1.0)
        self.assertFalse(product < 0)
        self.assertFalse(-product > product)

    def test_endpoint_workloads(self):
        root = TOOLS / "jolt/support_y"
        expected = [[29.35, 37.21, 49.57, 28.05], [30.15, 36.87, 49.77, 27.72]]
        for run, name in enumerate(("first", "second")):
            lines = (root / (name + ".txt")).read_text().splitlines()
            self.assertIn("rows=425663", lines[0])
            self.assertIn("sign_only_errors_positive_h=621", lines[0])
            rows = [list(map(int, line.split(","))) for line in lines[2:]]
            self.assertEqual([row[:3] for row in rows],
                             [[n, i, 2**22] for n in (1, 4, 16, 64) for i in range(12)])
            for i in range(4):
                group = rows[12*i:12*i+12]
                self.assertTrue(all(a > 0 and b > 0 for *_, a, b in group))
                full = median(row[3] for row in group)
                axis = median(row[4] for row in group)
                self.assertEqual(round(100 * (1 - axis / full), 2), expected[run][i])

    def test_captured_gjk_support_and_timings(self):
        root = TOOLS / "jolt/support_y/gjk"
        for name, expected in (("first", (85.763, 79.114, 7.65)),
                               ("second", (85.548, 79.102, 7.53))):
            lines = (root / (name + ".txt")).read_text().splitlines()
            lengths = {2: 6693, 3: 45835, 4: 3635, 5: 4, 10: 2}
            count = sum(lengths.values())
            supports = sum(n * freq for n, freq in lengths.items())
            self.assertEqual(count, 9 + 21941 + 34219)
            self.assertEqual(lines[0], f"rows={count} inside=9 far=21941 proximity=0 closest=34219 "
                             f"mover_supports={supports} ties=46147 lengths={lengths} "
                             "native_diffs=9 closest_diffs=[7, 8, 9, 3]")
            pairs = [tuple(map(int, line.split(","))) for line in lines[2:]]
            self.assertEqual([x[:2] for x in pairs], [(i, count * 8) for i in range(16)])
            self.assertTrue(all(0 < axis < full for _, _, full, axis in pairs))
            full = median(a / n for _, n, a, _ in pairs)
            axis = median(b / n for _, n, _, b in pairs)
            gain = median(100 * (1 - b/a) for _, _, a, b in pairs)
            self.assertEqual((round(full, 3), round(axis, 3), round(gain, 2)), expected)

    def test_legacy_branch_and_modulo(self):
        lines = (TOOLS / "legacy_vm/numbers/result.txt").read_text().splitlines()
        self.assertIn("board1=3ff0000000000000", lines[0])
        for line, y in zip(lines[1:3], (-0.0, 0.0)):
            actual = dict(field.split("=") for field in line.split()[1:])
            angle, = struct.unpack(">f", struct.pack(">f", math.atan2(y, -1)))
            for field, value in (("y", y), ("angle", angle), ("board1", 1 if angle < 0 else 2)):
                self.assertEqual(actual[field], struct.pack(">d", value).hex())
        a, b = map(Fraction, (3.7, 1.11))
        q = a // b
        separated = struct.pack(">d", float(a) - float(q*b)).hex()
        fused = struct.pack(">d", float(a - q*b)).hex()
        self.assertNotEqual(separated, fused)
        self.assertEqual(lines[4], f"mod split={separated} fused={fused} vm={separated} fold={separated}")
        self.assertTrue(lines[5].startswith("literal Refused("))


if __name__ == "__main__":
    unittest.main()
