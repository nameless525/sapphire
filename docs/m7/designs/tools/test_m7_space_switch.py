"""AK14 offline control for a matched switch between moving rigid frames.

Exact mm and rational ticks. Each sampled motion reports derivatives in its
own clock and world axes. This tests control conversion, not the IK solver.
"""
from fractions import Fraction as F
from typing import NamedTuple
import unittest


ZERO = (0, 0, 0)
I = ((1, 0, 0), (0, 1, 0), (0, 0, 1))


class Switch(NamedTuple):
    master: F = F(4, 3)
    path: tuple = ("first", "pass")
    take: int = 3
    epoch: int = 9
    revision: int = 12


class Motion(NamedTuple):
    pin: Switch = Switch()
    position: tuple = ZERO
    rotation: tuple = I
    velocity: tuple = ZERO
    spin: tuple = ZERO
    rate: F = 1  # source ticks per master tick


def difference(a, b):
    return tuple(x-y for x, y in zip(a, b))


def scale(k, a):
    return tuple(k*x for x in a)


def cross(a, b):
    x, y, z = a
    u, v, w = b
    return y*w-z*v, z*u-x*w, x*v-y*u


def rotate(rows, vector):
    return tuple(sum(x*y for x, y in zip(row, vector)) for row in rows)


def validate(motion):
    pin = motion.pin
    if (type(pin) is not Switch or type(pin.master) not in (int, F) or type(pin.path) is not tuple
            or not pin.path or any(type(p) is not str or not p for p in pin.path)
            or any(type(x) is not int or x < 0 for x in (pin.take, pin.epoch, pin.revision))):
        raise ValueError("invalid switch identity")
    rows = motion.rotation
    if (len(rows) != 3 or any(len(v) != 3 or any(type(x) not in (int, F) for x in v)
                             for v in (*rows, motion.position, motion.velocity, motion.spin))
            or tuple(rotate(rows, row) for row in rows) != I or cross(*rows[:2]) != rows[2]):
        raise ValueError("need exact rigid motion")


def compensate(target, frame, slope):
    """Return one side's pose and its derivatives in destination source ticks."""
    if target.pin != frame.pin:
        raise ValueError("cut or different occurrence, time or revision")
    validate(target)
    validate(frame)
    if any(type(k) not in (int, F) or k < 0 for k in (target.rate, frame.rate, slope)):
        raise ValueError("invalid clock")
    axes = tuple(zip(*frame.rotation))
    arm = difference(target.position, frame.position)
    omega = scale(frame.rate, frame.spin)
    velocity = difference(scale(target.rate, target.velocity), scale(frame.rate, frame.velocity))
    relative = difference(velocity, cross(omega, arm))
    spin = difference(scale(target.rate, target.spin), omega)
    if slope == 0 and (relative != ZERO or spin != ZERO):
        raise ValueError("held layer cannot match")
    factor = F(1, slope) if slope else 0
    rotation = tuple(zip(*(rotate(axes, column) for column in zip(*target.rotation))))
    return Motion(target.pin, rotate(axes, arm), rotation, scale(factor, rotate(axes, relative)),
                  scale(factor, rotate(axes, spin)), slope)


def split(points, parameter, master):
    """Check an exact inverse witness and subdivide a weighted (time, value) cubic."""
    if (len(points) != 4 or type(parameter) is not F or not 0 < parameter < 1
            or type(master) not in (int, F)
            or any(len(p) != 2 or any(type(x) not in (int, F) for x in p) for p in points)
            or any(a[0] >= b[0] for a, b in zip(points, points[1:]))):
        raise ValueError("unproved monotone split")
    left, right = [], []
    while points:
        left.append(points[0])
        right.append(points[-1])
        points = tuple(tuple(x + parameter*(y-x) for x, y in zip(a, b))
                       for a, b in zip(points, points[1:]))
    if left[-1][0] != master:
        raise ValueError("wrong inverse")
    return tuple(left), tuple(reversed(right))


def bernstein(points, u):
    a, b = 1-u, u
    return tuple(a**3*p + 3*a*a*b*q + 3*a*b*b*r + b**3*s for p, q, r, s in zip(*points))


class SpaceSwitch(unittest.TestCase):
    def test_fixed_grip_requires_translation_even_when_pose_matches(self):
        grip = Motion(position=(100, 0, 0))
        frame = Motion(position=(30, 0, 0), velocity=(4, 0, 0), rate=2)
        key = compensate(grip, frame, F(1, 2))
        self.assertEqual((key.position, key.velocity), ((70, 0, 0), (-16, 0, 0)))
        for dt in (0, F(1, 2)):
            frozen = 30 + 8*dt + key.position[0]
            self.assertEqual(frozen-100, 0 if dt == 0 else 4)
            self.assertEqual(frozen + key.velocity[0]*key.rate*dt, 100)

    def test_weighted_subframe_split_and_both_retimed_sides(self):
        # Nonuniform handle times. The switch is at 1/3 of the parameter
        # interval but 2/9 of the elapsed master duration.
        curve = ((0, 10), (1, 18), (3, -2), (6, 40))
        pin = Switch()
        cut = F(1, 3)
        before, after = split(curve, cut, pin.master)
        self.assertEqual(before[-1], after[0])
        self.assertEqual(before[-1], bernstein(curve, cut))
        # t = 3u + 3u², x = 10 + 24u - 84u² + 90u³.
        target = Motion(position=(before[-1][1], 0, 0), velocity=(-2, 0, 0), rate=F(1, 5))
        pieces = []
        for left, span, origin, speed, slope in (
                (True, before, 11, -3, F(3, 2)), (False, after, -5, 8, F(1, 4))):
            frame = Motion(position=(origin, 0, 0), velocity=(speed, 0, 0))
            key = compensate(target, frame, slope)
            # Translate the two remote controls directly. Write the knot and
            # its facing handle from the local position and derivative alone.
            local = [(slope*(t-pin.master), x-origin-speed*(t-pin.master)) for t, x in span]
            knot, handle = (3, 2) if left else (0, 1)
            local[knot] = (0, key.position[0])
            ds = local[handle][0]
            local[handle] = (ds, key.position[0] + ds*key.velocity[0])
            pieces.append((local, slope, origin, speed))
            for i in range(33):
                v = F(i, 32)
                u = cut*v if left else cut + (1-cut)*v
                s, value = bernstein(local, v)
                dt = s/slope
                self.assertEqual((pin.master+dt, origin+speed*dt+value), bernstein(curve, u))
        # Both endpoints above serve the audit. Only the incoming local key
        # belongs to playback at the switch, even for repeated shutter reads.
        self.assertNotEqual(pieces[0][0][-1][1], pieces[1][0][0][1])
        epsilon = F(1, 2**64)
        for u, owner in ((cut+epsilon, 1), (cut, 1), (cut-epsilon, 0), (cut, 1)):
            t, expected = bernstein(curve, u)
            side = 0 if t < pin.master else 1
            self.assertEqual(side, owner)
            local, slope, origin, speed = pieces[side]
            v = u/cut if side == 0 else (u-cut)/(1-cut)
            s, value = bernstein(local, v)
            self.assertEqual((s, origin+speed*(t-pin.master)+value), (slope*(t-pin.master), expected))
        with self.assertRaisesRegex(ValueError, "wrong inverse"):
            split(curve, pin.master/6, pin.master)
        with self.assertRaisesRegex(ValueError, "monotone"):
            split((curve[0], curve[2], curve[1], curve[3]), cut, pin.master)

    def test_rotating_parent_noncommuting_orientation_and_pole(self):
        # Parent turns about world z, with a quarter turn already applied.
        frame = Motion(position=(10, 12, 6), rotation=((0, -1, 0), (1, 0, 0), (0, 0, 1)),
                       velocity=(2, -1, F(3, 2)), spin=(0, 0, 1), rate=2)
        # The local grip (2+6t, -3+8t, 5-4t) has world derivative
        # (4-4-8, -2+6+6, 3-4). Local spin (1,2,3) adds (-2,1,3).
        grip = Motion(position=(13, 14, 11), rotation=((0, 0, 1), (1, 0, 0), (0, 1, 0)),
                      velocity=(-16, 20, -2), spin=(-4, 2, 10), rate=F(1, 2))
        key = compensate(grip, frame, F(2, 3))
        self.assertEqual(key.position, (2, -3, 5))
        self.assertEqual(key.rotation, ((1, 0, 0), (0, 0, -1), (0, 1, 0)))
        self.assertEqual(key.velocity, (9, 12, -6))
        self.assertEqual(key.spin, (F(3, 2), 3, F(9, 2)))
        pole = compensate(grip._replace(position=(10, 12, 9)), frame, F(2, 3))
        self.assertEqual((pole.position, pole.velocity), ((0, 0, 3), (18, 18, -6)))

    def test_correct_tangent_alone_cannot_certify_rotating_span(self):
        grip = Motion(position=(10, 0, 0))
        key = compensate(grip, Motion(spin=(0, 0, 2)), 1)
        self.assertEqual(key.velocity, (0, -20, 0))
        # A frame turning through 2 atan(t) has rate 2 at zero. At t=1/2
        # a linear continuation of the exact local tangent misses the pin.
        x, y, _ = (p + F(1, 2)*v for p, v in zip(key.position, key.velocity))
        world = (F(3*x-4*y, 5), F(4*x+3*y, 5), 0)
        self.assertEqual(difference(world, grip.position), (4, 2, 0))

    def test_hold_requires_zero_relative_linear_and_angular_rates(self):
        for frame in (Motion(velocity=(8, 0, 0)), Motion(spin=(0, 0, 2))):
            with self.assertRaisesRegex(ValueError, "held layer"):
                compensate(Motion(), frame, 0)
            self.assertEqual(compensate(frame, frame, 0), Motion(rate=0))
            self.assertEqual(compensate(Motion(), frame._replace(rate=0), 0), Motion(rate=0))
            self.assertNotEqual(compensate(Motion(), frame, 1), Motion())

    def test_refuse_cut_mixed_clocks_and_nonrigid_bases(self):
        pin = Switch()
        for change in (dict(path=("repeat", "pass")), dict(take=4), dict(epoch=10),
                       dict(master=pin.master+F(1, 2**64)), dict(revision=13)):
            with self.assertRaisesRegex(ValueError, "cut"):
                compensate(Motion(), Motion(pin=pin._replace(**change)), 1)
        with self.assertRaisesRegex(ValueError, "identity"):
            compensate(Motion(), Motion(pin=pin._replace(take=3.0)), 1)
        for row in (ZERO, (-1, 0, 0), (2, 0, 0), (1, 1, 0)):
            with self.assertRaisesRegex(ValueError, "rigid"):
                compensate(Motion(), Motion(rotation=(row, *I[1:])), 1)
        for rate in (-1, True, 0.5):
            with self.assertRaisesRegex(ValueError, "clock"):
                compensate(Motion(), Motion(), rate)


if __name__ == "__main__":
    unittest.main()
