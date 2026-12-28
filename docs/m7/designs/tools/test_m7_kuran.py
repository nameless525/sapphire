"""D34 exact rational control for ED9 preview and GP1 replay models."""
from fractions import Fraction
from itertools import product
from math import ceil
from pathlib import Path
import sys
import unittest

if __package__:
    from .experiments import society as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import society as s


def exact(t, p, coercion, armed, shock):
    pressure = Fraction(coercion, 2) if not armed else 0
    return min(65535, max(0, t * 256 + pressure - abs(p) - shock))


def apply_kuran_thresh_delta(threshold_u8, delta_i8):
    """Apply signed propaganda kuran_thresh_delta: i8 with saturating [0, 255] clamp (zero u8 wrap)."""
    if type(threshold_u8) is not int or not 0 <= threshold_u8 <= 255:
        raise ValueError("threshold_u8 out of range")
    if type(delta_i8) is not int or not -128 <= delta_i8 <= 127:
        raise ValueError("delta_i8 out of range")
    return max(0, min(255, threshold_u8 + delta_i8))


def can_skip_calm_polity(blocs, coercion, max_icdp_shock):
    """2x-safe ICDP slack gate safe on i16::MIN (-32,768) without signed-abs overflow.

    Computes min effective 2x threshold across eligible negative-sentiment blocs at shock=0,
    and allows skipping only when even the worst-case 2*max_icdp_shock cannot drop any
    eligible bloc's 2x threshold to or below 2*opened_clout.
    """
    if not (-32768 <= max_icdp_shock <= 32767):
        raise ValueError("shock out of i16 range")
    opened_clout = sum(b.clout for b in blocs if b.dissenting)
    eligible = [b for b in blocs if b.eligible and b.sentiment < 0 and not b.dissenting]
    if not eligible:
        return True
    # Widen i16 sentiment to i32 before abs() so i16::MIN (-32,768) never panics/wraps.
    min_x2_no_shock = min(
        s._kuran_x2(b.threshold, b.sentiment, coercion, b.armed, 0) for b in eligible
    )
    shock_margin = 2 * max(0, max_icdp_shock)
    return min_x2_no_shock - shock_margin > 2 * opened_clout


def preview(blocs, coercion, shock):
    """Recount open clout from scratch and compare to unrounded thresholds."""
    opened = {i for i, b in enumerate(blocs) if b.dissenting}
    waves = []
    while True:
        total = sum(blocs[i].clout for i in opened)
        wave = [i for i, b in enumerate(blocs)
                if i not in opened and b.eligible and b.sentiment < 0
                and total >= exact(b.threshold, b.sentiment, coercion, b.armed, shock)]
        if not wave:
            return waves
        opened.update(wave)
        waves.append(wave)


class Kuran(unittest.TestCase):
    def check_threshold(self, *fields):
        target = exact(*fields)
        doubled = s._kuran_x2(*fields)
        self.assertEqual(doubled, 2 * target)
        self.assertEqual(s._kuran_key(doubled, 31), 32 * ceil(target) + 31)

    def test_coercion_and_packed_endpoints(self):
        for c in range(65536):
            self.check_threshold(1, -256, c, False, 0)
        for fields in product((0, 1, 128, 255), (-32768, -256, -1, 0, 1, 32767),
                              (0, 1, 2, 65534, 65535), (False, True),
                              (-32768, -1, 0, 1, 32767)):
            self.check_threshold(*fields)
        self.assertEqual(s._kuran_key(131069, 31), 0x001FFFFF)
        self.assertEqual(s._kuran_key(131070, 31), 0x001FFFFF)

    def check_replay(self, blocs, coercion, shock, expected):
        self.assertEqual(preview(blocs, coercion, shock), expected)
        restored = list(blocs)
        for cut in range(len(expected) + 1):
            for cursor in (False, True):
                actual = s._kuran_waves(restored, coercion, shock, cursor=cursor)
                self.assertEqual(actual, expected[cut:])
            if cut < len(expected):
                for i in expected[cut]:
                    restored[i] = restored[i]._replace(dissenting=True)

    def test_half_steps_and_all_wave_cuts(self):
        chain = [s._Bloc(1, i - 256, 1) for i in range(32)]
        self.check_replay(chain, 1, 0, [])
        self.check_replay(chain, 1, 1, [[i] for i in range(32)])
        self.check_replay(chain, 0, 0, [[i] for i in range(32)])
        self.check_replay(chain, 0, -1, [])

    def test_unsigned_ties_and_frozen_sum(self):
        # Clamped max, half-step below max and lower values all qualify.
        # Slot order must survive the different threshold order and zero clout.
        blocs = [s._Bloc(255, -1, 0), s._Bloc(0, -32768, 0, True),
                 s._Bloc(255, -2, 0), s._Bloc(0, 1, 65535, dissenting=True),
                 s._Bloc(0, 0, 1), s._Bloc(0, -1, 1, eligible=False)]
        self.check_replay(blocs, 511, -1, [[0, 1, 2]])
        blocs[3] = blocs[3]._replace(clout=65534)
        self.check_replay(blocs, 511, -1, [[1]])
        blocs += [s._Bloc(255, 1, 65535, dissenting=True)] * 26
        self.check_replay(blocs, 511, -1, [[0, 1, 2]])

    def test_reject_before_narrowing(self):
        for index, bad in enumerate(((-1, 256), (-32769, 32768), (-1, 65536),
                                     (0, 2), (-32769, 32768))):
            for value in bad:
                fields = [0, -1, 0, False, 0]
                fields[index] = value
                with self.assertRaises(ValueError):
                    s._kuran_x2(*fields)
        for key in ((-1, 0), (131071, 0), (0, -1), (0, 32)):
            with self.assertRaises(ValueError):
                s._kuran_key(*key)
        with self.assertRaises(ValueError):
            s._kuran_waves([s._Bloc(0, -1, 0)] * 33, 0, 0, cursor=True)

    def test_kuran_thresh_delta_clamping_and_i16_min_calm_skip(self):
        # Propaganda kuran_thresh_delta: i8 must clamp to [0, 255] with zero u8 wraparound.
        self.assertEqual(apply_kuran_thresh_delta(10, -50), 0)
        self.assertEqual(apply_kuran_thresh_delta(0, -128), 0)
        self.assertEqual(apply_kuran_thresh_delta(240, 50), 255)
        self.assertEqual(apply_kuran_thresh_delta(255, 127), 255)
        self.assertEqual(apply_kuran_thresh_delta(100, -30), 70)
        # Verify clamped T=10 + delta=-50 -> 0 triggers cascade immediately rather than wrapping to 216!
        eff_t = apply_kuran_thresh_delta(10, -50)
        self.assertEqual(eff_t, 0)
        blocs_prop = [s._Bloc(eff_t, -1, 10)]
        self.check_replay(blocs_prop, 0, 0, [[0]])
        # i16::MIN (-32,768) sentiment must widen safely without panic/overflow, and the
        # 2x ICDP calm-polity skip gate must NEVER falsely skip a polity triggered by shock!
        blocs_min = [
            s._Bloc(129, -32768, 100),        # x2(shock=0) = 129*512 - 65536 = 512
            s._Bloc(10, 1, 100, dissenting=True),  # 2 * opened_clout = 200
        ]
        # At max_icdp_shock = 100, 512 - 200 = 312 > 200 -> truly calm, safe to skip!
        self.assertTrue(can_skip_calm_polity(blocs_min, 0, 100))
        self.assertEqual(s._kuran_waves(blocs_min, 0, 100, cursor=True), [])
        # At max_icdp_shock = 156, 512 - 312 = 200 <= 200 -> NOT calm! (Legacy 1x shock gate falsely skipped!)
        self.assertFalse(can_skip_calm_polity(blocs_min, 0, 156))
        self.assertEqual(s._kuran_waves(blocs_min, 0, 156, cursor=True), [[0]])
        # At shock = 32767 (i16::MAX) and p = -32768 (i16::MIN), zero overflow and wave fires cleanly.
        self.assertFalse(can_skip_calm_polity(blocs_min, 0, 32767))
        self.assertEqual(s._kuran_waves(blocs_min, 0, 32767, cursor=True), [[0]])


if __name__ == "__main__":
    unittest.main()
