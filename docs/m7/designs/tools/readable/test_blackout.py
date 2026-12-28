"""Disconnected visibility checks for the Bronze Watch. No engine writes."""
from fractions import Fraction
from itertools import product
from random import Random
import unittest

if __package__:
    from .blackout import counterexample, guaranteed, shutter
    from .reference import CASE, Panel, Scene, eye, span
else:
    import sys
    from pathlib import Path
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from blackout import counterexample, guaranteed, shutter
    from reference import CASE, Panel, Scene, eye, span


DARK = ((30, 31),)
ALL = ((-127, 127),)


def _reads(scene, q, gear, dark):
    """Clip actual continuous sight to each directly observed lit spell."""
    result = span(scene, q, gear)
    if result is None:
        return False
    a, b, left, right = result
    t = 0
    for off, on in (*dark, (scene.horizon, scene.horizon)):
        lo, hi = max(t, a), min(off, b)
        if hi-lo > scene.dwell:
            return True
        if (hi-lo == scene.dwell and (lo != a or left) and (hi != b or right)
                and (hi != off or off == scene.horizon)):
            return True
        t = on
    return False


def _edge_oracle(scene, q, dark):
    """Try all corners and exact contacts along every edge of the gear box.

    A miss within the time hull either fails at a corner or occurs where
    a lower bound has just reached a previous lamp-off time minus dwell.
    For the latter, maximize the other violated margin subject to this
    one half-space. The optimum is a corner or lies on such an edge.
    Project actual marker corners at those times, without support forms.
    """
    view = (1650, eye(q, scene))
    board = scene.board
    for gear in product((-1, 1), repeat=len(scene.slits)+1):
        if not _reads(scene, q, gear, dark):
            return False
        for off, _ in dark:
            t = off - scene.dwell
            if t < 0:
                continue
            for j, (x, p) in enumerate(scene.slits, 1):
                d = x - 2000
                for k, side in product((0, 1), (-1, 1)):
                    target = board[k] + side*board[k+2] + t*board[k+4]
                    frame = p[k] + side*p[k+2] + t*p[k+4]
                    c = (8000-d)*view[k] + d*target - 8000*frame
                    u, v = d*board[k+6], -8000*p[k+6]
                    for i, rate, bias in ((0, u, c+v*gear[j]), (j, v, c+u*gear[0])):
                        if gear[i] == -1 and rate and abs(bias) < abs(rate):
                            sample = list(gear)
                            sample[i] = Fraction(-bias, rate)
                            if not _reads(scene, q, sample, dark):
                                return False
    return True


def blackout_cases():
    """Validated profiles for the native differential, including u16 crossings."""
    for width in (130, 154, 155, 156, 170):
        s = shutter(width)
        for dark in ((), DARK, ((31, 32),), ((0, 12), (26, 27), (40, 41))):
            yield s, dark, guaranteed(s, dark)
    s = Scene(65535, 12, 65535, 0, Panel(1650, 2000, 1, 1),
              ((2001, Panel(1650, 2000, 32767, 32767)),))
    for dark in (((0, 65523),), ((0, 65524),), ((13, 14), (14, 65522))):
        yield s, dark, guaranteed(s, dark)
    rng = Random(44321)
    for index in range(72):
        # Correlated axes, clips, fixed and moving edges. The board gear
        # affects every opening. Each opening has one independent gear.
        marks = sorted(rng.sample(range(61), 2*(1 + index % 3)))
        dark = tuple(zip(marks[::2], marks[1::2]))
        depths = sorted(rng.sample(range(2001, 10000), 1 + index % 8))
        slits = tuple((x, Panel(rng.randint(1600, 1700), rng.randint(1850, 2150),
                                rng.randint(100, 280), rng.randint(180, 600),
                                rng.randint(-2, 2), rng.randint(-4, 4),
                                rng.randint(-40, 40), rng.randint(-90, 90)))
                      for x in depths)
        s = CASE._replace(slits=slits, left=rng.randint(0, 400), right=rng.randint(0, 400),
                          dwell=rng.randint(1, 14), board=CASE.board._replace(gy=35))
        yield s, dark, guaranteed(s, dark)


class InterruptedExposure(unittest.TestCase):
    def test_every_sample_succeeds_but_one_exact_setting_fails(self):
        s = shutter()
        self.assertEqual(guaranteed(s), ALL)
        for k in range(-1000, 1001):
            self.assertTrue(_reads(s, 0, (Fraction(k, 1000), 0), DARK))
        play = counterexample(s, 0, DARK)
        self.assertEqual(play[0], Fraction(-1, 15))
        self.assertEqual(span(s, 0, play), (18, 43, False, False))
        self.assertFalse(_reads(s, 0, play, DARK))
        self.assertEqual(guaranteed(s, DARK), ((-127, -54), (47, 127)))
        self.assertEqual(guaranteed(shutter(156), DARK), ALL)

    def test_one_possible_time_for_each_play(self):
        # One setting permits only the early read and one only the late read.
        s = shutter(156)
        self.assertTrue(_reads(s, 0, (1, 0), ((30, 60),)))
        self.assertFalse(_reads(s, 0, (-1, 0), ((30, 60),)))
        self.assertFalse(_reads(s, 0, (1, 0), ((0, 31),)))
        self.assertTrue(_reads(s, 0, (-1, 0), ((0, 31),)))
        self.assertIsNone(counterexample(s, 0, DARK))

    def test_one_gear_controls_both_axes_of_a_shutter(self):
        target = Panel(1350, 1700, 60, 60, vy=10, vz=10)
        slide = Panel(1650, 2000, 55, 55, gy=40, gz=40)
        s = Scene(60, 8, 230, 230, target, ((6000, slide),))
        reverse = s._replace(slits=((6000, slide._replace(gz=-40)),))
        self.assertEqual(guaranteed(s), ((-6, 6),))
        self.assertEqual(guaranteed(reverse), ())
        # Each axis spans the same range in both scenes. Reversing just
        # one component changes which pairs of limits can coincide.
        self.assertEqual(guaranteed(s, DARK), ())
        self.assertFalse(_reads(s, 0, counterexample(s, 0, DARK), DARK))

    def test_two_outages_can_split_the_pose_set_twice(self):
        s = shutter(150)._replace(board=CASE.board._replace(gz=0))
        dark = ((22, 23), (38, 39))
        self.assertEqual(guaranteed(s, dark), ((-127, -61), (-53, 46), (54, 127)))
        # The side rails now stop the head inside each forbidden gap.
        clipped = s._replace(left=170, right=140)
        self.assertEqual(guaranteed(clipped, dark), ((-53, 46),))
        for q in range(-127, 128):
            self.assertEqual(_reads(clipped, q, (0, 0), dark), -53 <= q <= 46)

    def test_exclusive_and_terminal_boundaries(self):
        s = CASE._replace(slits=())
        self.assertEqual(guaranteed(s, ((12, 60),)), ())
        self.assertEqual(guaranteed(s, ((13, 60),)), ALL)
        self.assertEqual(guaranteed(s, ((0, 48),)), ALL)
        self.assertEqual(guaranteed(s, ((0, 49),)), ())
        self.assertEqual(guaranteed(s, ((0, 8), (8, 48))), ALL)
        self.assertEqual(counterexample(s, 0, ((0, 60),)), (0,))

    def test_lattice_holes_and_exact_gear_edge_replay(self):
        # Sweep every raw control on the tangent example. The physical
        # witness uses fractions and can fall between every sampled gear.
        for q in range(-127, 128):
            expected = q <= -54 or q >= 47
            play = counterexample(shutter(), q, DARK)
            self.assertEqual(play is None, expected)
            if play is not None:
                self.assertFalse(_reads(shutter(), q, play, DARK))
        for s, dark, bands in blackout_cases():
            if len(s.slits) > 2:
                continue
            for q in (-127, -54, -53, 0, 46, 47, 127):
                expected = any(lo <= q <= hi for lo, hi in bands)
                self.assertEqual(expected, _edge_oracle(s, q, dark), (s, q, dark))
                play = counterexample(s, q, dark)
                self.assertEqual(play is None, expected)
                if play is not None:
                    self.assertTrue(all(-1 <= g <= 1 for g in play))
                    self.assertFalse(_reads(s, q, play, dark))

    def test_malformed_profiles_and_unknown_coverage(self):
        for dark in (None, [(1, 2)], ((1,),), ((False, 3),), ((0, 1.5),),
                     ((1, 1),), ((-1, 1),), ((7, 61),), ((8, 12), (11, 13))):
            self.assertRaises(ValueError, guaranteed, CASE, dark)
        for s in (CASE._replace(dwell=0), CASE._replace(horizon=1 << 16),
                  CASE._replace(right=True), CASE._replace(slits=CASE.slits[::-1]),
                  CASE._replace(board=CASE.board._replace(vz=-32769))):
            self.assertRaises(ValueError, guaranteed, s)
        self.assertRaises(ValueError, counterexample, CASE, -128)


if __name__ == "__main__":
    unittest.main()
