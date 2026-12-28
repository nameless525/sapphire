"""D26 W7. Signed smoke transport through the existing Bronze Watch.

Use Python 3.9+ with -ISB. Optional --native PATH also checks a trusted
build of field_transport/main.rs byte for byte at every opening.
"""
import argparse
from pathlib import Path
from random import Random
import subprocess
import sys
import unittest

if __package__:
    from .field_transport.bronze import frames, owner, replay, seed, trace, worlds
    from .field_transport.test_forecast import Forecast, native
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from field_transport.bronze import frames, owner, replay, seed, trace, worlds
    from field_transport.test_forecast import Forecast, native


NATIVE = None
CALM = ((0, 0),)*256
DIAGONAL = ((64, 64),)*256


def compare(test, cases):
    expected = [trace(*case) for case in cases]
    if NATIVE:
        actual = frames(NATIVE, cases)
        for case, (a, b) in enumerate(zip(actual, expected)):
            test.assertEqual(len(a), len(b))
            for tick, (left, right) in enumerate(zip(a, b)):
                test.assertEqual(left, right, (case, tick))
        return actual
    return expected


def positive(plane):
    return sum(q for q in plane if q > 0)


class FieldTransport(unittest.TestCase):
    def test_field_readback(self):
        cases = [(seed(s), (DIAGONAL,)*4) for s in range(128)]
        successes = []
        for s, history in enumerate(compare(self, cases)):
            self.assertEqual(history[1][:3], (96, 31, max(s%2, s-62)))
            self.assertLess(sum(history[2][:3]), 128)
            for plane in history[2:]:
                self.assertLess(sum(plane[32:35]), 128)
            logs, plan = owner.replay(worlds(history))
            success = s <= 62 and s % 2 == 0
            self.assertEqual([sum(log) for log in logs], [14 if success else 0]*2)
            self.assertEqual(plan["guaranteed"], success)
            if success:
                for log in logs:
                    q, begin, end = log[owner.KIT]
                    self.assertEqual((q, end-begin), (47, 12))
                    self.assertTrue(1 <= begin < 33 < end)
                successes.append(s)
            else:
                self.assertEqual(plan["orders"], [])
        self.assertEqual(successes, list(range(0, 63, 2)))
        if NATIVE:
            self.assertEqual(native(NATIVE), (128, 41, 85))

    def test_stale_density_would_conjure_or_erase_the_read(self):
        bad, good = compare(self, [(seed(s), (DIAGONAL,)*4) for s in (1, 2)])
        stale = (good[0], good[0], *good[2:])
        early = (bad[0], bad[2], *bad[2:])
        self.assertFalse(owner.replay(worlds(stale))[1]["guaranteed"])
        self.assertTrue(owner.replay(worlds(early))[1]["guaranteed"])
        self.assertRaises(owner.Retry, owner.replay, worlds(good), cut=owner.Cut(field=12))
        self.assertRaises(ValueError, worlds, good[:-1])
        for p, remaining, success in ((0, 62, True), (2, 61, False), (4, 60, True)):
            planes, _, plan = replay(62, suppression=p, binary=NATIVE)
            self.assertEqual((planes[0][2], plan["guaranteed"]), (remaining, success))
        _, logs, plan = replay(62, suppression=2, stair=True, binary=NATIVE)
        self.assertEqual([sum(log) for log in logs], [0, 0])
        self.assertTrue(plan["guaranteed"])
        self.assertRaises(ValueError, replay, 62, flow=(65, 64))

    def test_uniform_sleep_and_permanent_obstruction(self):
        gust = list(DIAGONAL)
        gust[0] = (-127, 64)
        blocked, disturbed = compare(self, [([43]*1024, (DIAGONAL,)*4),
                                            ([40]*1024, (DIAGONAL, gust))])
        self.assertEqual(blocked, (blocked[0],)*5)
        self.assertFalse(owner.replay(worlds(blocked))[1]["guaranteed"])
        self.assertEqual(disturbed[0], disturbed[1])
        self.assertEqual(disturbed[2][66], 36)

    def test_signed_extremes_moving_wind_and_wrapping(self):
        rng = Random(0x26D)
        gusts = [list(CALM)]
        for _ in range(5):
            flow = [(rng.randint(-128, 127), rng.randint(-128, 127)) for _ in range(256)]
            gusts += [flow, flow]
        values = [rng.randint(-127, 127) for _ in range(1024)]
        pulse = [0]*1024
        pulse[-1] = 127
        a, b, corner, clamped = compare(self, [
            (values, gusts), ([-q for q in values], gusts),
            (pulse, (DIAGONAL,)*2), ([-128]*1024, (((-128, 127),)*256,))])
        self.assertEqual(corner[1][-1], 65)
        self.assertEqual((corner[1][0], corner[1][992], corner[1][31]), (0, 31, 31))
        self.assertGreater(corner[2][0], 0)
        self.assertEqual(clamped[1], (-127,)*1024)
        for side in (a, b):
            for prev, now in zip(side, side[1:]):
                self.assertEqual(sum(prev), sum(now))
                self.assertLessEqual(positive(now), positive(prev))
                self.assertLessEqual(max(map(abs, now)), 127)
        for plus, minus in zip(a, b):
            self.assertEqual(plus, tuple(-q for q in minus))

    def test_unaligned_and_incomplete_cases(self):
        if NATIVE:
            for data in (b"\0", b"\1", b"\1" + bytes(1024+511), b"\2" + bytes(1024+512)):
                result = subprocess.run([NATIVE, "--cases"], input=data,
                                        capture_output=True, timeout=10)
                self.assertNotEqual(result.returncode, 0)
        self.assertRaises(ValueError, frames, "", [([0]*1024, [])])
        self.assertRaises(ValueError, frames, "", [([0]*1024, [CALM[:-1]])])


if __name__ == "__main__":
    parser = argparse.ArgumentParser(allow_abbrev=False, add_help=False)
    parser.add_argument("--native", type=Path)
    args, rest = parser.parse_known_args()
    if args.native is not None:
        NATIVE = args.native.resolve(strict=True)
    unittest.main(argv=[sys.argv[0], *rest])
