"""S11 integer contact schedules and S16 wardrobe handoff vectors."""

from fractions import Fraction
from math import gcd
from pathlib import Path
import re
import struct
import unittest

DESIGNS = Path(__file__).resolve().parents[1] / "subsystems" / "01-character-and-physics"
D1 = (DESIGNS / "m7-d1-contact-posing.md").read_text(encoding="utf-8")
FULL = int(re.search(r"FULL = (\d+)", D1)[1])
STEP = int(re.search(r"STEP = (\d+)", D1)[1])


def f32(x):
    return struct.unpack("<f", struct.pack("<f", x))[0]


def quantize(x):
    if not 0 <= x <= 1:
        raise ValueError
    if x == 0 or x < 0.5 / FULL:
        return 0
    if x == 1:
        return FULL
    return min(FULL - 1, max(1, round(x * FULL)))


def limit(previous, target):
    return min(previous + STEP, max(previous - STEP, target))


def fixed(a, b, requested):
    distance = abs(b - a)
    ticks = max(1, requested, (distance + STEP - 1) // STEP)
    return [a + (1 if b >= a else -1) * (j * distance // ticks)
            for j in range(ticks + 1)]


def supports(rows, required):
    # effector, units, eligible (met, on-patch and load-bearing)
    return len({key for key, units, valid in rows if valid and units == FULL}) >= required


def kept_interval(pin, previous, target, *, cast_swap=False):
    """Necessary scalar interval for a kept grip, one movable endpoint, fixed normal.

    This control uses exact nonnegative millimetres, no absorption, and only
    the solver correction moves the endpoint since the previous sample.
    """
    def valid(x):
        if type(x) is int:
            return x >= 0
        if type(x) is not Fraction:
            return False
        n, d = getattr(x, "numerator", None), getattr(x, "denominator", None)
        return type(n) is int and type(d) is int and n >= 0 and d > 0 and gcd(n, d) == 1

    if type(cast_swap) is not bool or not all(map(valid, (pin, previous, target))):
        raise ValueError("invalid lock evidence")
    drift = 15 if cast_swap else 10
    lower = max(0, pin - drift, previous - 25, target - 5)
    upper = min(pin + drift, previous + 25, target + 5)
    return (lower, upper) if lower <= upper else None


class ContactLoads(unittest.TestCase):
    def test_wire_and_exact_step_rejection(self):
        def accepted(old, data):
            if len(data) != 4:
                return False
            units, = struct.unpack("<I", data)
            return units <= FULL and abs(units - old) * 6 <= FULL

        for old in (0, FULL):
            sign = 1 if old == 0 else -1
            for delta in (STEP - 1, STEP, STEP + 1):
                packed = struct.pack("<I", old + sign * delta)
                self.assertEqual(accepted(old, packed), delta <= STEP)
        for data in (b"", b"\x00\x00", struct.pack("<I", FULL + 1),
                     struct.pack("<I", 0xffffffff), struct.pack("<f", 1.0)):
            self.assertFalse(accepted(FULL, data))

    def test_unit_scale_and_normalized_inputs(self):
        self.assertIn("pub weight: ContactLoad", D1)
        self.assertIn("pub struct ContactLoad(u32)", D1)
        self.assertEqual(FULL, 65532)
        self.assertEqual(Fraction(STEP, FULL), Fraction(1, 6))
        self.assertGreater(Fraction(STEP + 1, FULL), Fraction(1, 6))
        self.assertEqual(struct.calcsize("<4H") * 96, 768)
        for invalid in (-0.01, 1.01, float("inf"), float("nan")):
            with self.assertRaises(ValueError):
                quantize(invalid)
        # Two exact half-integer ties, a subnormal (flushed to 0 per D1:100/D2:92) and the float before one.
        self.assertEqual([quantize(x) for x in (0, 2**-149, 0.49 / FULL, 1 / FULL, 1/8, 3/8, 1-2**-24, 1)],
                         [0, 0, 0, 1, 8192, 24574, FULL - 1, FULL])
        for units in range(FULL + 1):
            self.assertEqual(quantize(f32(units / FULL)), units)

    def test_six_ticks_both_ways(self):
        up = fixed(0, FULL, 6)
        self.assertEqual(up, list(range(0, FULL + 1, STEP)))
        self.assertEqual(fixed(FULL, 0, 6), up[::-1])
        self.assertEqual(fixed(0, FULL, 0), up)
        rounded = [Fraction(f32(v / FULL)) for v in up]
        self.assertGreater(max(b - a for a, b in zip(rounded, rounded[1:])),
                           Fraction(1, 6))
        self.assertEqual(6 * Fraction(3, 60) * Fraction(8, 5), Fraction(48, 100))

    def test_partial_release_retarget_and_long_ramps(self):
        for a, b in [(0, FULL), (FULL, 0), (STEP + 1, 0), (FULL, FULL - 1),
                     (17, STEP + 17), (17, STEP + 18), (42, 42)]:
            for request in (0, 5, 6, 9, 12, 65535):
                path = fixed(a, b, request)
                self.assertEqual(len(path)-1, max(1, request, -(-abs(a-b)//STEP)))
                self.assertEqual((path[0], path[-1]), (a, b))
                if a != b:
                    self.assertNotEqual(path[-2], b)
                self.assertTrue(all(limit(x, y) == y for x, y in zip(path, path[1:])))
        kept = fixed(0, FULL, 9)[4]
        self.assertEqual(fixed(kept, 0, 0), [29125, 19417, 9709, 0])

    def test_catch_up_and_curved_release(self):
        def replay(batches):
            w = FULL
            states = [w]
            for count in batches:
                for _ in range(count):
                    phase = min(1, len(states) / 6)
                    target = quantize(f32(1 - phase**2 * (3 - 2 * phase)))
                    w = limit(w, target)
                    states.append(w)
            return states

        values = replay([1] * 7)
        self.assertEqual(values, replay([0, 4, 0, 3]))
        self.assertGreater(values[6], 0)
        self.assertEqual(values[7], 0)
        self.assertLessEqual(max(a-b for a, b in zip(values, values[1:])), STEP)

    def test_support_handoff_checks_each_candidate(self):
        left = ("left", FULL, True)
        self.assertFalse(supports([left, left, ("right", FULL, False),
                                   ("palm", FULL-1, True), ("knee", 1, True)], 2))
        # A palm takes over from a right foot, with the left foot kept.
        # Releasing the foot one tick earlier leaves both partial on tick 5.
        def can_transfer(release_tick):
            palm, right = 0, FULL
            for tick in range(1, 12):
                palm = limit(palm, FULL)
                if tick >= release_tick:
                    right = limit(right, 0)
                if not supports([left, ("palm", palm, True), ("right", right, True)], 2):
                    return False
            return True

        self.assertFalse(can_transfer(5))
        self.assertTrue(can_transfer(6))

    def test_same_effector_release_before_new_generation(self):
        def transfer(active, next_generation):
            generation, weight = active
            if generation == next_generation:
                return generation, limit(weight, FULL)
            if weight:
                return generation, limit(weight, 0)
            return next_generation, limit(0, FULL)

        active = (41, FULL)
        rows = [active]
        for tick in range(1, 13):
            candidate = transfer(active, 42)
            # Abandon and replay the same uncommitted tick at the seam.
            if tick == 6:
                self.assertEqual(active, (41, STEP))
                self.assertEqual(transfer(active, 42), candidate)
            rows.append(candidate)
            active = candidate
        self.assertEqual(rows[:7], [(41, x) for x in fixed(FULL, 0, 6)])
        self.assertEqual(rows[7:], [(42, x) for x in fixed(0, FULL, 6)[1:]])


class RequestedFit(unittest.TestCase):
    @staticmethod
    def replay(rows):
        # Grounding remains valid. The required touch has a 5 mm gate.
        # Each row is (contact generation, final requested error, commit).
        severe = recovery = misses = 0
        previous = None
        unfit = False
        history = []
        for generation, error, commit in rows:
            if not commit:
                continue
            if generation != previous:
                recovery = misses = 0
            previous = generation
            accepted = error if error <= 5 else 0
            severe = min(15, severe + 1) if error > 20 else 0
            # D1:172 clears GroupUnfit strictly below 2x Met (< 10 mm gap), matching test_m7_contacts.py:187.
            recovery = min(30, recovery + 1) if error < 10 else 0
            if severe == 15:
                unfit = True
            elif recovery == 30:
                unfit = False
            before = misses
            misses = min(30, misses + 1) if error > 5 else 0
            history.append((error, accepted, unfit, before < 30 == misses))
        return history

    def test_substitution_preserves_requested_faults(self):
        fail = [(8, 21, True)]
        rows = fail * 14 + [(8, 21, False)] * 3 + fail * 17
        history = self.replay(rows)
        self.assertEqual(len(history), 31)
        for tick, record in enumerate(history, start=1):
            self.assertEqual(record, (21, 0, tick >= 15, tick == 30))
        clean = [(8, 0, True)]
        history = self.replay(rows + clean * 30)
        self.assertTrue(history[-2][2])
        self.assertFalse(history[-1][2])

    def test_independent_thresholds_and_generation_reset(self):
        for error in (5, 6, 20):
            history = self.replay([(8, error, True)] * 30)
            self.assertFalse(any(row[2] for row in history))
            self.assertEqual(history[-1][3], error > 5)
        rows = [(8, 21, True)] * 14 + [(9, 21, True)] * 30
        history = self.replay(rows)
        self.assertTrue(history[14][2])  # One continuous group fault.
        self.assertEqual([i+1 for i, row in enumerate(history) if row[3]], [44])
        rows = [(8, 21, True)] * 29 + [(8, 5, True)] + [(8, 21, True)] * 29
        self.assertFalse(any(row[3] for row in self.replay(rows)))
        # D1:172 recovery clears GroupUnfit strictly below 2x Met (< 10 mm) after 30 ticks, not at 10 mm.
        unfit_seed = [(8, 21, True)] * 15
        rec_9 = self.replay(unfit_seed + [(8, 9, True)] * 30)
        self.assertTrue(rec_9[-2][2])
        self.assertFalse(rec_9[-1][2])
        rec_10 = self.replay(unfit_seed + [(8, 10, True)] * 30)
        self.assertTrue(rec_10[-1][2])


class WardrobeHandoff(unittest.TestCase):
    def test_kept_lock_has_one_continuous_reference(self):
        self.assertEqual(kept_interval(2, 2, 14), (9, 12))
        self.assertEqual(kept_interval(14, 14, 2), (4, 7))
        # Even a prior accepted move cannot advance the original pin.
        self.assertEqual(kept_interval(2, 12, 17), (12, 12))
        self.assertIsNone(kept_interval(2, 12, 17 + Fraction(1, 10**30)))
        self.assertIsNone(kept_interval(2, 12, 22))
        self.assertEqual(kept_interval(2, 12, 22, cast_swap=True), (17, 17))
        # At the opposite extremes of a cast swap, the 25 mm correction
        # can veto a move that would meet both gap and kept drift.
        self.assertEqual(kept_interval(20, 5, 35, cast_swap=True), (30, 30))
        self.assertIsNone(kept_interval(20, 5, 36, cast_swap=True))
        damaged = Fraction(2)
        damaged._denominator = 0
        for bad in (True, -1, 2.0, None, float("nan"), damaged):
            with self.assertRaises(ValueError):
                kept_interval(2, 2, bad)

    def test_kept_lock_matches_every_feasible_integer_position(self):
        for cast in (False, True):
            drift = 15 if cast else 10
            for pin in (2, 20, 40):
                for previous in range(max(0, pin-drift), pin+drift+1):
                    for target in range(65):
                        points = [x for x in range(70) if abs(x-pin) <= drift
                                  and abs(x-previous) <= 25 and abs(x-target) <= 5]
                        expected = (points[0], points[-1]) if points else None
                        self.assertEqual(kept_interval(pin, previous, target, cast_swap=cast), expected)

    def test_reserve_before_marker_and_publish_once(self):
        # One changed endpoint, zero gap and absorption. The accepted tick
        # record contains outfit, thickness in mm and the last occurrence.
        def candidate(previous, event, free_bytes, commit=True):
            key, outfit, thickness = event
            if key <= previous[2] or free_bytes < 100:
                return previous, None
            staged = (outfit, thickness, key)
            target = staged[1]
            return (staged if commit else previous), target

        old = ("thin", 2, 7)
        swap = (8, "thick", 14)
        self.assertEqual(candidate(old, swap, 99), (old, None))
        self.assertEqual(candidate(old, swap, 100, commit=False), (old, 14))
        new, target = candidate(old, swap, 100)
        self.assertEqual((new, target), (("thick", 14, 8), 14))
        self.assertEqual(abs(old[1] - target), 12)
        self.assertGreater(abs(old[1] - target), 5)
        # A failed presentation still has the old displayed history.
        displayed = old
        self.assertEqual(candidate(new, swap, 100), (new, None))
        self.assertNotEqual(displayed, new)
        back, target = candidate(new, (9, "thin", 2), 100)
        self.assertEqual((back, target), (("thin", 2, 9), 2))
        self.assertEqual(candidate(back, swap, 100), (back, None))

    def test_smooth_axes_read_previous_settled_tick(self):
        settled = 2
        solves = []
        for current in (5, None, 9, 14, 14):
            if current is None:  # redraw
                continue
            solves.append(settled)
            if abs(current - settled) <= 5:
                settled = current
        self.assertEqual(solves, [2, 5, 9, 14])


if __name__ == "__main__":
    unittest.main()
