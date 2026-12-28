"""Independent continuous sight reference for the Bronze Watch experiment.

The native search can eliminate a whole gear box at once. This intentionally
slow oracle takes *actual* gear positions. It sweeps the entire projected sign
between moving jambs, clips its legible time span and tests the duration.
The second pass tries every control at every corner of the gear box.
"""
from fractions import Fraction
from itertools import product
from typing import NamedTuple


class Panel(NamedTuple):
    y: int
    z: int
    hy: int
    hz: int
    vy: int = 0
    vz: int = 0
    gy: int = 0
    gz: int = 0


class Scene(NamedTuple):
    horizon: int
    dwell: int
    left: int
    right: int
    board: Panel
    slits: tuple

    def line(self):
        rows = [self.horizon, self.dwell, self.left, self.right, *self.board, len(self.slits)]
        for depth, opening in self.slits:
            rows.extend((depth, *opening))
        return " ".join(map(str, rows))


CASE = Scene(60, 12, 230, 230, Panel(1650, 1400, 60, 60, vz=20, gz=150),
             ((4000, Panel(1650, 2110, 100, 95, gz=30)),
              (8000, Panel(1650, 2050, 100, 190, gz=20))))


def eye(q, scene):
    # Head is a sphere with 180 mm radius. The static rails are normal to Z.
    if type(q) is not int or not -127 <= q <= 127:
        raise ValueError("lean_q8")
    left_wall = 2000 - 180 - scene.left
    right_wall = 2000 + 180 + scene.right
    desired = 2000 + Fraction(380 * q, 127)
    return max(left_wall + 180, min(right_wall - 180, desired))


def span(scene, q, gear):
    """First and last clear instants, using exact rational comparisons.

    An interior root belongs to a jamb, so contact misses. A timeline endpoint
    counts only if the picture is wholly visible there. The return value is
    (infimum, supremum, left_closed, right_closed) or None.
    """
    if len(gear) != 1 + len(scene.slits):
        raise ValueError("gear count")
    lo, hi = Fraction(0), Fraction(scene.horizon)
    left, right = True, True
    board = scene.board
    witness = (1650, eye(q, scene))
    for (x, slit), play in zip(scene.slits, gear[1:]):
        depth = Fraction(x - 2000, 8000)
        for axis in (0, 1):
            # Both silhouettes are axis aligned. Clip the low and high
            # projected boundaries separately against their own jambs.
            at_eye = witness[axis]
            marker = board[axis] + gear[0] * board[axis + 6]
            middle = slit[axis] + play * slit[axis + 6]
            rate = depth * board[axis + 4] - slit[axis + 4]
            for side in (-1, 1):
                corner = marker + side * board[axis + 2]
                hit = at_eye + depth * (corner - at_eye)
                jamb = middle + side * slit[axis + 2]
                gap = side * (jamb - hit)
                speed = -side * rate
                if speed == 0:
                    if gap <= 0:
                        return None
                else:
                    contact = -gap / speed
                    if speed > 0 and contact >= lo:
                        lo, left = contact, False
                    if speed < 0 and contact <= hi:
                        hi, right = contact, False
                if hi <= lo:
                    return None
    return lo, hi, left, right


def read(scene, q, gear):
    window = span(scene, q, gear)
    if not window:
        return False
    lo, hi, left, right = window
    return hi - lo > scene.dwell or (hi - lo == scene.dwell and left and right)


def brute(scene):
    """Raw lean values. Checking all gear corners is sufficient.

    Given a successful interval start at each corner, interpolate the starts
    with the same convex weights as any requested interior gear setting.
    At a fixed elapsed read time all projected margins are affine in these
    settings and the start, so they remain strictly positive. Conversely
    a single missed corner refutes a guaranteed read.
    """
    corners = tuple(product((-1, 1), repeat=len(scene.slits) + 1))
    return tuple(q for q in range(-127, 128)
                 if all(read(scene, q, profile) for profile in corners))


def line(scene):
    result = brute(scene)
    if not result:
        return "NONE"
    if result != tuple(range(result[0], result[-1] + 1)):
        raise AssertionError("noncontiguous controls")
    return f"{result[0]} {result[-1]}"
