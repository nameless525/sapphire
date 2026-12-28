"""Numerical controls for tail coverage, evidence growth and matched soak checkpoints."""
from fractions import Fraction
from math import comb
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_handoff import ROOT, LIMIT, Control, batch, frame, ZERO
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_handoff import ROOT, LIMIT, Control, batch, frame, ZERO


ACCEPTANCE = (ROOT / "m7-acceptance.md").read_text(encoding="utf-8")
CAPACITY = (ROOT / "m7-capacity.md").read_text(encoding="utf-8")


def iid_tail_leq(n, misses, tail, alpha):
    """Exact lower tail at the null miss probability, for independent trials only."""
    a, b = tail.numerator, tail.denominator
    mass = sum(comb(n, i) * a ** i * (b - a) ** (n - i) for i in range(misses + 1))
    return mass * alpha.denominator <= b ** n * alpha.numerator


def slope(epochs):
    """Point estimate, pooling within-epoch changes with an intercept per epoch."""
    top, bottom = Fraction(0), Fraction(0)
    for epoch in epochs:
        x, y = zip(*epoch)
        n = len(epoch)
        top += Fraction(n * sum(a * b for a, b in epoch) - sum(x) * sum(y), n)
        bottom += Fraction(n * sum(a * a for a in x) - sum(x) ** 2, n)
    return top / bottom


class EvidenceTests(unittest.TestCase):
    def test_tail_power(self):
        for denominator, level, need in [(20, 20, 59), (100, 20, 299), (1000, 20, 2995), (20, 40, 72)]:
            p, alpha = Fraction(1, denominator), Fraction(1, level)
            self.assertFalse(iid_tail_leq(need-1, 0, p, alpha))
            self.assertTrue(iid_tail_leq(need, 0, p, alpha))
            self.assertFalse(iid_tail_leq(need, 1, p, alpha))
            self.assertIn(f"{need:,}", ACCEPTANCE.split("**Tail evidence.**")[1].split("####", 1)[0])
        self.assertEqual(f"{.94 ** 20:.2%}", "29.01%")
        self.assertLess(Fraction(1, 20), Fraction(4998, 5000) ** 5000)

    def test_segment_floor_matches_serializer(self):
        row = Control(0, ((0, 0),))
        self.assertEqual(len(batch(row)), 31)
        one = frame(0, ZERO, 1, ZERO, [row], [0, 0], None, 0)
        last = frame(0, ZERO, 1, ZERO, [], [0], (), 0)
        self.assertEqual((len(one), len(last)), (188 + 43, 188 + 12))
        for hours in (6, 365 * 24 * 10, 365 * 24 * 40):
            n = hours * 3600 * 60
            total = n * 43 + ((n + LIMIT - 1) // LIMIT) * 188 + 12
            self.assertIn(f"{total:,}", ACCEPTANCE)
        self.assertIn(f"{64 * 40 * 365 * 86400 * 60:,}", ACCEPTANCE)

    def test_unadjusted_level_can_hide_a_leak(self):
        epochs = [[(2 * epoch + t, t) for t in (0, 1, 2)] for epoch in range(3)]
        self.assertLess(slope([sum(epochs, [])]), Fraction(1, 2))
        self.assertEqual(slope(epochs), 1)
        # Exact equality is outside the strict limit.
        self.assertEqual(slope([[(0, 0), (2, 1), (4, 2), (6, 3)]]), Fraction(1, 2))
        with self.assertRaises(ZeroDivisionError):
            slope([[(0, 0)], [(3, 1)]])

    def test_sustained_slot_counts(self):
        expected = tuple(f"{3600 * rate:,}" for rate in (60, 40, 30))
        self.assertIn(f"{expected[0]}, {expected[1]} or {expected[2]} scheduled", CAPACITY)
        self.assertIn("216,000 unit-rate controls", CAPACITY)


if __name__ == "__main__":
    unittest.main()
