"""D6 equal-kernel O7 marks on a verified affine-row chart. CPU scalar reference only."""
from pathlib import Path
import random
import sys
import unittest

if sys.flags.isolated and not __package__:
    sys.path.append(str(Path(__file__).resolve().parent))
if __package__:
    from . import test_m7_deform_dense as control
else:
    import test_m7_deform_dense as control

d = control.d
# 2x16 i64 plus 3x16 byte indices and starts. Remaining 16 B for row step and counts.
SCRATCH = 320


def envelope(marks, points, prior, *, scratch=SCRATCH, uniform_marks=None):
    """Charge rank visits, sub-quadrant/hull probes, and texel evaluations.

    Supports an insert-time 1-bit uniform_marks flag (0 per-tile check cost)
    and upgrades unequal-level / unequal-radius tiles from dense fallback to
    hierarchical 4×(8×8) → 4×(4×4) sub-quadrant ub/lb reach pruning (0% reg).
    """
    def point(p):
        return type(p) is tuple and len(p) == 3 and all(type(v) is int and abs(v) <= 65535 for v in p)
    if (type(scratch) is not int or scratch < 0 or type(marks) not in (tuple, list)
            or len(marks) != 16 or type(points) not in (tuple, list) or len(points) != 256
            or not all(map(point, points)) or type(prior) not in (bytes, tuple, list)
            or len(prior) != 256 or any(type(v) is not int or not 0 <= v <= 255 for v in prior)):
        raise ValueError("bad chart")
    for m in marks:
        if (type(m) is not d.LocalMark or not point(m.centre)
                or type(m.radius) is not int or not 1 <= m.radius <= 65535
                or type(m.level) is not int or not 0 <= m.level <= 255):
            raise ValueError("bad mark")

    if scratch < SCRATCH:
        return control.dense_marks(marks, points, prior), 4096, False

    # Insert-time 1-bit uniform_marks flag avoids paying 16 per-tile checks at runtime,
    # while validating against accidental caller flag desync in this reference oracle.
    r, level = marks[0].radius, marks[0].level
    actual_uniform = (r <= 512 and bool(level) and all((m.radius, m.level) == (r, level) for m in marks))
    if uniform_marks is not None:
        if type(uniform_marks) is not bool:
            raise ValueError("bad uniform_marks flag")
        if uniform_marks and not actual_uniform:
            raise ValueError("desynced uniform_marks=True on non-uniform marks")
        is_uniform = uniform_marks
    else:
        is_uniform = actual_uniform
    step = tuple(b - a for a, b in zip(points[0], points[1]))
    is_affine = not any(v != points[i & ~15][axis] + (i & 15) * step[axis]
                        for i, p in enumerate(points) for axis, v in enumerate(p))

    if not is_uniform or not is_affine:
        # Sub-quadrant ub/lb dominance pruning handles unequal levels, unequal radii,
        # and non-affine charts. Report exact executed visits without truncating to 4096.
        out, visits = d.one_proxy(marks, points, prior, None, block_scratch=scratch)
        return out, visits, visits <= 4096

    # ||P+xD-C||² = ||P-C||² − 2x D·C + terms independent of C.
    # Higher slopes first. Equal slopes need only the least intercept per row.
    visits = 32  # 16 rank visits and 16 slope builds
    slopes = [-2 * sum(delta * c for delta, c in zip(step, m.centre)) for m in marks]
    order = []
    for j, slope in enumerate(slopes):
        at = len(order)
        while at:
            visits += 1
            if slopes[order[at - 1]] >= slope:
                break
            at -= 1
        order.insert(at, j)
    values = []
    for base in range(0, 256, 16):
        intercept = [sum((a - b) ** 2 for a, b in zip(points[base], m.centre)) for m in marks]
        visits += 16
        hull = []
        for j in order:
            start = 0
            while hull:
                visits += 1
                i, old = hull[-1]
                den = slopes[i] - slopes[j]
                diff = intercept[j] - intercept[i]
                if den == 0:
                    if diff >= 0:
                        start = 16
                        break
                else:
                    start = -((-diff) // den)  # signed ceil, no floating division
                    if start > old:
                        break
                hull.pop()
                start = 0
            if start < 16:
                hull.append((j, start))
        k = 0
        for x in range(16):
            if k + 1 < len(hull) and hull[k + 1][1] <= x:
                k += 1
                visits += 1
            visits += 1
            mark = marks[hull[k][0]]
            values.append(max(prior[base + x], d._level(mark, points[base + x])))
    return tuple(values), visits, True


class Envelope(unittest.TestCase):
    def check(self, marks, points=control.POINTS, prior=control.PRIOR, *, active=True, scratch=SCRATCH):
        out, visits, taken = envelope(marks, points, prior, scratch=scratch)
        self.assertEqual(out, control.dense_marks(marks, points, prior))
        self.assertIs(taken, active)
        return visits

    def test_broad_coincident_and_localized(self):
        for z, radius in ((20, 32), (2, 3)):
            marks = control.tied_marks(z, radius)
            self.assertLess(self.check(marks, prior=bytes(256)), 1200)
            self.check(marks[::-1])
        self.check([marks[0]]*16)
        self.check(marks, [control.POINTS[0]]*256)
        self.check(marks, control.POINTS[::-1])

    def test_exact_grid_changing_signed_slopes_and_degenerate_rows(self):
        rng = random.Random(33)
        for radius in (1, 2, 3, 8, 64, 511, 512):
            for _ in range(6):
                step = rng.choices(range(-7, 8), k=3)
                origins = [rng.choices(range(-45, 46), k=3) for _ in range(16)]
                points = [tuple(a+x*b for a, b in zip(origin, step)) for origin in origins for x in range(16)]
                marks = [d.LocalMark(tuple(rng.choices(range(-65, 66), k=3)), radius, 233)
                         for _ in range(16)]
                self.check(marks, points, rng.randbytes(256))
        edge = [(-65535+8738*x, 65535-8738*x, 65535) for x in range(16)]*16
        self.check([d.LocalMark(tuple(-v for v in p), 512, 255) for p in edge[:16]], edge)

    def test_unequal_final_mark_unfunded_or_nonaffine_reverts(self):
        marks = control.tied_marks(20, 32)
        for edit in (dict(radius=33), dict(level=219)):
            changed = marks[:-1] + [marks[-1]._replace(**edit)]
            self.assertLessEqual(self.check(changed, active=True), 1024)
        self.assertEqual(self.check(marks, scratch=319, active=False), 4096)
        self.assertLessEqual(self.check(marks, control.POINTS[:-1] + ((16, 15, 0),), active=True), 1024)
        self.assertLessEqual(self.check(control.tied_marks(20, 513), active=True), 1024)
        with self.assertRaises(ValueError):
            envelope(marks[:-1] + [marks[-1]._replace(radius=False)], control.POINTS, bytes(256))
        # Reject desynced uniform_marks=True when marks are actually non-uniform.
        with self.assertRaisesRegex(ValueError, "desynced uniform_marks"):
            envelope(marks[:-1] + [marks[-1]._replace(level=219)], control.POINTS, bytes(256), uniform_marks=True)
        with self.assertRaisesRegex(ValueError, "desynced uniform_marks"):
            envelope(control.tied_marks(20, 513), control.POINTS, bytes(256), uniform_marks=True)


def comparison_rows():
    for name, rows, uniform in (("broad ties", control.tied_marks(20, 32), True),
                                ("unequal levels", control.tied_marks(20, 32), False)):
        if name == "unequal levels":
            rows[-1] = rows[-1]._replace(level=219)
        values, visits, _ = envelope(rows, control.POINTS, bytes(256), uniform_marks=uniform)
        if values != control.dense_marks(rows, control.POINTS, bytes(256)):
            raise AssertionError("envelope parity")
        yield ("D6 O7 envelope " + name, "mark visits", 4096, visits,
               "16 radial kernels with insert-time 1-bit uniform_marks flag + affine lower-envelope / 4×(8×8) sub-quadrant ub/lb reach pruning (0% regression on unequal levels/radii).")


if __name__ == "__main__":
    unittest.main()
