"""D9 L35 synthetic switch bounds. Exact millimetres, no GPU or scanout evidence."""
from dataclasses import dataclass
from fractions import Fraction as F
from itertools import product
from pathlib import Path
import sys
import unittest

if __package__:
    from .test_m7_carrier import ONE, Placement, bus
    from .test_m7_post import Center, Primary
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_carrier import ONE, Placement, bus
    from test_m7_post import Center, Primary


LIMIT = F(1, 2)
FOUR_TICK_LIMIT = F(15, 8)


def qualifies(bounds):
    """Each row bounds a decoded vertex over a reachable interval, including holds.

    Use absolute component bounds for x_tet - p_tier1 at matched time.
    The last column reserves arithmetic error in the switch contribution.
    """
    if not bounds:
        return False
    for weight, xyz, error in bounds:
        if not (0 <= weight <= 1 and 0 <= error <= LIMIT):
            return False
        if len(xyz) != 3 or not weight**2 * sum(x*x for x in xyz) <= (LIMIT - error)**2:
            return False
    return True


@dataclass(frozen=True)
class Ramp:
    """One prewarmed transition after dwell, in committed group crossings."""
    binding: int = 1
    tick: int = 0
    reverse: bool = False

    def advance(self, binding, ticks):
        if binding != self.binding or len(ticks) > 4:
            raise ValueError("stale binding or excess crossings")
        k = self.tick
        for tick in ticks:
            if tick != k + 1:
                raise ValueError("missing or repeated crossing")
            k = tick
        return Ramp(binding, k, self.reverse)

    def sample(self, alpha=F(1)):
        # Interpolate the last two committed endpoints without mutating them.
        prev, curr = min(15, max(0, self.tick - 1)), min(15, self.tick)
        b = (prev + alpha * (curr - prev)) / 15
        return 1 - b if self.reverse else b


class TissueVisibility(unittest.TestCase):
    def test_lost_four_then_four_in_either_direction(self):
        for reverse in (False, True):
            start = Ramp(reverse=reverse)
            lost = start.advance(1, range(1, 5))
            shown = lost.advance(1, range(5, 9))
            for a, b in ((start, lost), (lost, shown)):
                self.assertEqual(abs(a.sample() - b.sample()) * FOUR_TICK_LIMIT, LIMIT)
            delta = abs(shown.sample() - start.sample())
            self.assertEqual(delta * FOUR_TICK_LIMIT, 1)
            self.assertFalse(qualifies([(1, (FOUR_TICK_LIMIT, 0, 0), 0)]))

    def test_every_weld_and_interpolant_needs_full_jump_headroom(self):
        # A half-weight 3-4-5 vector exactly meets the bound.
        edge = (F(1, 2), (F(3, 5), F(4, 5), 0), 0)
        rounded = (1, (F(49, 100), 0, 0), F(1, 100))
        self.assertTrue(qualifies([edge, rounded]))
        self.assertFalse(qualifies([]))
        self.assertFalse(qualifies([(1, (0, float("nan"), 0), 0)]))
        self.assertFalse(qualifies([(*edge[:2], F(1, 10000))]))
        # Equal endpoint magnitudes do not bound an intermediate bulge.
        for peak in (F(501, 1000), FOUR_TICK_LIMIT):
            middle = (1, (peak, 0, 0), 0)
            self.assertFalse(qualifies([edge, middle, edge]))
            self.assertFalse(qualifies([edge, rounded, middle]))  # edit after tick 15

    def test_actual_visibility_with_unknown_receipts_and_repeated_catch_up(self):
        # Unknown feedback has two possible physical outcomes. Neither can
        # change the ramp. Finish with a confirmed image after saturation.
        outcomes = (("shown", True), ("lost", False), (None, True), (None, False))
        worst = set()
        for reverse, attempts in product((False, True), product(outcomes, repeat=4)):
            ramp = Ramp(reverse=reverse)
            initial = (1, 1, "game", 0)
            view = Primary(Center(initial, 0, 0., 1., 0., None))
            accepted = initial
            visible = known = ramp.sample()
            for seq, (receipt, seen) in enumerate((*attempts, ("shown", True)), 1):
                start = ramp.tick + 1
                ramp = ramp.advance(1, range(start, start + 4))
                blend = ramp.sample(F(1, 2) if seq == 2 else F(1))
                key = (1, 1, "game", seq)
                view.select_and_present(key, seq, seq / 15, None)
                self.assertFalse(view.receipt((1, 1, "inset", seq), "shown"))
                self.assertFalse(view.receipt((1, 1, "game", seq - 1), "shown"))
                if receipt:
                    self.assertTrue(view.receipt(key, receipt))
                if seen:
                    # Compare both blends at the new pose. Comparing positions
                    # across poses would also charge ordinary actor motion.
                    tier1 = 20 * seq
                    cage = tier1 + (-1)**seq
                    current = tier1 + (cage - tier1) * blend / 2
                    previous = tier1 + (cage - tier1) * visible / 2
                    self.assertLessEqual(abs(current - previous), LIMIT)
                    if abs(current - previous) == LIMIT:
                        worst.add(reverse)
                    if seq == 2 and attempts[0] == (None, True):
                        self.assertEqual(abs(blend - visible) * FOUR_TICK_LIMIT, F(7, 16))
                        self.assertEqual(abs(blend - known) * FOUR_TICK_LIMIT, F(15, 16))
                    visible = blend
                if receipt == "shown":
                    accepted, known = key, blend
                self.assertEqual(view.accepted.key, accepted)
                if seq == 4:
                    self.assertEqual(blend, int(not reverse))
            self.assertEqual(visible, int(not reverse))
        self.assertEqual(worst, {False, True})

    def test_rollback_rebind_and_retry_do_not_rewrite_visible_history(self):
        checkpoint = Ramp().advance(1, (1, 2, 3, 4))
        visible = checkpoint.sample(F(1, 2))
        private = checkpoint.advance(1, (5, 6, 7, 8))
        replay = checkpoint.advance(1, (5, 6)).advance(1, ()).advance(1, (7, 8))
        self.assertEqual(replay, private)
        self.assertEqual(abs(replay.sample() - visible) * FOUR_TICK_LIMIT, F(9, 16))
        with self.assertRaises(ValueError):
            replay.advance(1, (5, 6, 7, 8))
        rebound = Ramp(binding=2)
        with self.assertRaises(ValueError):
            rebound.advance(1, (1,))
        self.assertEqual(abs(rebound.sample() - visible) * LIMIT, F(7, 60))

    def test_coupled_group_owns_crossings_independently_of_other_groups(self):
        # The carrier fixture has two coupled actors. Two 2x receipts fill a
        # pump. The other group at 200 per mille owes just one tick in four.
        for factor, expected in ((ONE, [4, 8]), (ONE // 5, [0, 1]), (0, [0, 0])):
            stage, ramp = Placement(), Ramp()
            for pump, count in enumerate(expected):
                begin = len(stage.solves)
                for i in range(2*pump, 2*pump + 2):
                    stage.release(512, lambda u, i=i: bus(i + u), factor=factor)
                ticks = [row[0] for row in stage.solves[begin:]]
                ramp = ramp.advance(1, ticks)
                self.assertEqual(ramp.tick, count)
                self.assertEqual([ramp.sample() for _ in range(16)], [F(count, 15)] * 16)
                self.assertEqual(ramp.advance(1, ()), ramp)
        with self.assertRaises(ValueError):
            Ramp().advance(1, range(1, 6))


if __name__ == "__main__":
    unittest.main()
