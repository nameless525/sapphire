"""Offline PX1 authoring proof for a moving sign with intermittent light.

Hold one clipped lean through the pass. All motion and gear positions
continue unchanged during the known half-open blackout intervals. Only
the actual view and its owner can establish a receipt.
"""
from fractions import Fraction
from itertools import product
from typing import NamedTuple

if __package__:
    from .reference import CASE, Panel, Scene, eye, span
else:
    import sys
    from pathlib import Path
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from reference import CASE, Panel, Scene, eye, span


def _starts(scene, blackouts):
    """Closures of nonempty start intervals. All geometric tests are strict."""
    def integer(n, lo, hi):
        return type(n) is int and lo <= n <= hi

    def panel(p):
        return (type(p) is Panel and all(integer(x, -32768, 32767) for x in p)
                and p.hy > 0 and p.hz > 0)

    if (type(scene) is not Scene or not integer(scene.horizon, 1, 65535)
            or not integer(scene.dwell, 1, scene.horizon)
            or not all(integer(x, 0, 65535) for x in (scene.left, scene.right))
            or not panel(scene.board) or type(scene.slits) is not tuple or len(scene.slits) > 8):
        raise ValueError("unsupported sight geometry")
    last = 2000
    for row in scene.slits:
        if (type(row) is not tuple or len(row) != 2
                or not integer(row[0], last + 1, 9999) or not panel(row[1])):
            raise ValueError("aperture order or shape")
        last = row[0]
    if type(blackouts) is not tuple:
        raise ValueError("blackout list")
    slots = []
    cursor = 0
    for row in blackouts:
        if (type(row) is not tuple or len(row) != 2
                or not integer(row[0], cursor, scene.horizon)
                or not integer(row[1], row[0]+1, scene.horizon)):
            raise ValueError("blackout order or endpoints")
        off, on = row
        # A read ending exactly at off loses its last instant.
        if cursor + scene.dwell < off:
            slots.append((cursor, off-scene.dwell))
        cursor = on
    # The final instant belongs to the last lit interval.
    if cursor + scene.dwell <= scene.horizon:
        slots.append((cursor, scene.horizon-scene.dwell))
    return slots


class _Form(NamedTuple):
    """c + b*u + sum(e[k]*g[k]), in mm scaled by the fixed panel depths."""
    c: int
    b: int
    e: dict

    def scaled(self, scale, delta=0):
        return _Form(scale*self.c + delta, scale*self.b,
                     {i: scale*a for i, a in self.e.items()})

    def combine(self, x, other, y):
        e = {i: x*a for i, a in self.e.items()}
        for i, a in other.e.items():
            e[i] = e.get(i, 0) + y*a
        return _Form(x*self.c + y*other.c, x*self.b + y*other.b, e)

    def maximum(self):
        return self.c + sum(map(abs, self.e.values())), self.b


def _failures(s, slots):
    """Each yielded clause describes one possible miss, using weak >= 0."""
    moving = []
    for i, (x, p) in enumerate(s.slits, 1):
        d = x - 2000
        for k, viewer in enumerate((1650, 2000)):
            def diff(j):
                return d*s.board[j+k] - 8000*p[j+k]
            center = _Form((8000-d)*viewer + diff(0), k*(8000-d),
                           {0: d*s.board[k+6], i: -8000*p[k+6]})
            margin, speed = -diff(2), diff(4)
            if speed == 0:
                yield center.scaled(1, -margin), None
                yield center.scaled(-1, -margin), None
                continue
            # To read for D ticks, lower < |speed| * start < upper.
            sign = -1 if speed > 0 else 1
            v = abs(speed)
            lower = center.scaled(sign, -margin)
            upper = center.scaled(sign, margin-v*s.dwell)
            moving.append((lower, upper, v))
            yield lower.scaled(1, -slots[-1][1]*v), None
            yield upper.scaled(-1, slots[0][0]*v), None
    for lower, _, v in moving:
        for _, upper, w in moving:
            yield lower.combine(w, upper, -v), None
    for (_, before), (after, _) in zip(slots, slots[1:]):
        # The whole open geometric start interval can sit between two slots.
        for lower, _, v in moving:
            left = lower.scaled(1, -before*v)
            for _, upper, w in moving:
                yield left, upper.scaled(-1, after*w)


def _support(f, g):
    """All possible changes of slope of the support in nonnegative directions."""
    yield f.maximum()
    if g is not None:
        yield g.maximum()
        for i, a in f.e.items():
            b = g.e.get(i, 0)
            if a*b < 0:
                yield f.combine(abs(b), g, abs(a)).maximum()


def _band(scene, f, g):
    """Raw leans where one setting can make f and (when present) g nonnegative."""
    lo, hi = -127, 127
    for a, b in _support(f, g):
        if b == 0:
            if a < 0:
                return None
            continue
        # For b<0 solve in the mirrored coordinate and negate the result.
        left, right = (scene.left, scene.right) if b > 0 else (scene.right, scene.left)
        position = -((127*a)//abs(b))  # required displacement in 1/127 mm
        if position > min(380, right)*127:
            return None
        if position <= -min(380, left)*127:
            continue
        first = -((-position)//380)
        if b > 0:
            lo = max(lo, first)
        else:
            hi = min(hi, -first)
        if lo > hi:
            return None
    return lo, hi


def guaranteed(scene, blackouts=()):
    """Inclusive raw lean bands supporting a continuous lit read for every play."""
    slots = _starts(scene, blackouts)
    if not slots:
        return ()
    mask = (1 << 255) - 1
    for f, g in _failures(scene, slots):
        blocked = _band(scene, f, g)
        if blocked:
            lo, hi = blocked
            mask &= ~(((1 << (hi-lo+1)) - 1) << (lo+127))
            if not mask:
                return ()
    bands = []
    first = None
    for q in range(-127, 129):
        if mask & (1 << (q+127)):
            if first is None:
                first = q
        elif first is not None:
            bands.append((first, q-1))
            first = None
    return tuple(bands)


def counterexample(scene, q, blackouts=()):
    """An exact physical play defeating q, or None if the pose is guaranteed."""
    slots = _starts(scene, blackouts)
    u = eye(q, scene) - 2000
    zero = (0,) * (1 + len(scene.slits))
    if not slots:
        return zero
    for f, g in _failures(scene, slots):
        band = _band(scene, f, g)
        if band is None or not band[0] <= q <= band[1]:
            continue
        # Maximize g subject to f>=0 over the active gear box. A vertex
        # is a corner or one new cut point along a box edge.
        if g is None:
            g = f
        active = sorted(f.e.keys() | g.e.keys())
        for signs in product((-1, 1), repeat=len(active)):
            play = list(zero)
            for i, sign in zip(active, signs):
                play[i] = sign
            def value(row):
                return row.c + row.b*u + sum(play[i]*x for i, x in row.e.items())
            a, b = value(f), value(g)
            if a >= 0 and b >= 0:
                return tuple(play)
            if a < 0:
                for i, x in f.e.items():
                    step = -2*play[i]
                    if a + step*x >= 0:
                        change = Fraction(-a, x)
                        if b + change*g.e.get(i, 0) >= 0:
                            play[i] += change
                            return tuple(play)
        raise AssertionError("missing physical witness")
    return None


def shutter(half_width=155):
    return CASE._replace(slits=((6000, Panel(1650, 2000, 100, half_width)),))


def _report(width, travel, q, dark):
    scene = shutter(width)._replace(board=CASE.board._replace(gz=travel))
    bands = guaranteed(scene, dark)
    play = counterexample(scene, q, dark)
    ranges = " or ".join(f"[{lo}, {hi}]" for lo, hi in bands)
    yield f"At {width} mm half-width, reliable lean codes span {ranges}." if bands else (
        f"At {width} mm half-width, no lean is reliable.")
    if play is None:
        yield f"At lean {q} every setting permits a lit read."
        return
    position = f"{travel*play[0]} mm" + (f" (gear {play[0]})" if travel else "")
    yield f"At lean {q} the read fails with a board offset of {position}."
    view = span(scene, q, play)
    if view is None:
        yield "The full marker never clears the opening for a positive time."
        return
    lo, hi, left, right = view
    last = hi - scene.dwell
    if lo > last or (lo == last and not (left and right)):
        yield "The full marker clears the opening too briefly."
        return
    starts = f"{'[' if left else '('}{lo}, {last}{']' if right else ')'}"
    yield f"Every read starting in {starts} includes time in the dark."


def main():
    import argparse

    parser = argparse.ArgumentParser(description="Try one opening from the Bronze Watch.")
    parser.add_argument("--half-width", type=int, help="half-width in mm, default compares 155 and 156")
    parser.add_argument("--lean", type=int, default=0, help="raw PX1 control from -127 to 127")
    parser.add_argument("--play", type=int, default=150, help="board travel tolerance in mm")
    lighting = parser.add_mutually_exclusive_group()
    lighting.add_argument("--steady", action="store_true", help="keep the lamp lit")
    lighting.add_argument("--dark", type=int, nargs=2, action="append", metavar=("OFF", "ON"),
                          help="blackout at ticks [OFF,ON), repeat in order, default [30,31)")
    args = parser.parse_args()
    if not 0 <= args.play <= 32767:
        parser.error("play must be in 0..32767 mm")
    widths = (155, 156) if args.half_width is None else (args.half_width,)
    dark = () if args.steady else tuple(map(tuple, args.dark or [(30, 31)]))
    try:
        for width in widths:
            print(*_report(width, args.play, args.lean, dark), sep="\n")
    except ValueError as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
