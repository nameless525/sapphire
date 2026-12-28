"""D17 VX4 sparse full-rate trial for the fixed ML boot.

Run python3 -ISB designs/tools/test_m7_thermal_scissors.py. This is an
offline cover planner and sample oracle. It does not measure GPU work.
Keep both ordered projections. Reissue the original quad under disjoint
scissors, with no vertex/UV changes and no additional immutable state.
"""
from functools import lru_cache
from itertools import combinations, product
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_thermal_steps as steps
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_thermal_steps as steps


def area(box):
    x, y, u, v = box
    return (u-x)*(v-y)


def cost(plan, draw, state):
    """Fees in cell areas. The unchanged draw pays neither extra fee."""
    if not plan:
        raise ValueError("measure the full fallback separately")
    return sum(map(area, plan)) + (len(plan)-1)*draw + (len(plan)+1)*state


def plan(width, height, cells, *, limit=4, draw=0, state=0):
    """Cook an exact guillotine cover on a uniform grid of even-size cells.

    Input is the UNION across both projections and every reachable variant,
    rounded OUTWARD to whole blocks. A missing or empty proof keeps the
    full draw. Bound optimization to 4 leaves. Never run this in Step 15.
    """
    if (any(type(v) is not int or v < 0 for v in (width, height, limit, draw, state))
            or not 1 <= width <= 16 or not 1 <= height <= 8 or not 1 <= limit <= 4):
        raise ValueError("invalid grid, command cap or fee")
    if cells is None:
        return ()
    if (type(cells) is not frozenset or any(type(c) is not tuple or len(c) != 2
            or any(type(n) is not int for n in c)
            or not 0 <= c[0] < width or not 0 <= c[1] < height for c in cells)):
        raise ValueError("bad support proof")
    if not cells:
        return ()

    @lru_cache(None)
    def solve(points, cap):
        xs, ys = zip(*points)
        box = min(xs), min(ys), max(xs)+1, max(ys)+1
        best = (box,)
        if cap > 1 and area(box) > len(points) + draw + state:
            for axis, keys in enumerate((xs, ys)):
                for cut in sorted(set(keys))[1:]:
                    left = frozenset(p for p in points if p[axis] < cut)
                    for k in range(1, cap):
                        pair = solve(left, k) + solve(points-left, cap-k)
                        best = min(best, pair, key=lambda p: (cost(p, draw, state), len(p), p))
        return best

    candidate = solve(cells, limit)
    solve.cache_clear()
    return candidate if cost(candidate, draw, state) < width*height else ()


def issued(width, height, rectangles):
    return rectangles or ((0, 0, width, height),)


def verify(width, height, rectangles, required):
    """Every required grid cell must be reached exactly once. No overlap."""
    if type(rectangles) is not tuple or len(rectangles) > 4:
        raise ValueError("unfunded command count")
    left = set(required)
    prior = []
    for box in issued(width, height, rectangles):
        if type(box) is not tuple or len(box) != 4 or any(type(i) is not int for i in box):
            raise ValueError("nonintegral scissor")
        x, y, u, v = box
        if (not 0 <= x < u <= width or not 0 <= y < v <= height
                or any(x < c and a < u and y < d and b < v for a, b, c, d in prior)):
            raise ValueError("invalid or overlapping draws")
        left = {(i, j) for i, j in left if not (x <= i < u and y <= j < v)}
        prior.append(box)
    if left:
        raise ValueError("missing coverage")


# Static world-space cue, axis-aligned and integral. Its 8x4 grid fits all
# three ML sizes with even cell lengths. Four corners force a full convex
# hull. The second pose extends one arm of each bracket to the next cell.
# The original fragment program discards off support, independent of all
# destination values. A blend with nominal zero inputs is insufficient.
CORNERS = frozenset(product((0, 7), (0, 3)))
ARMS = frozenset(product((1, 6), (0, 3)))
BRACKETS = CORNERS | ARMS


def commands(packet, rectangles):
    """Replace just the protected cue *in place* on both ordered lists."""
    verify(8, 4, rectangles, BRACKETS)
    for key, name, width, height in packet.draws:
        if name != "cue" or not rectangles:
            yield key, name, (0, 0, width, height)
            continue
        if width % 16 or height % 8:
            raise ValueError("uncertified size")
        for x, y, u, v in rectangles:
            yield key, name, (x*width//8, y*height//4, u*width//8, v*height//4)


def census(packet, rectangles):
    draws = tuple(commands(packet, rectangles))
    splits = len(draws)-len(packet.draws)
    # Always restore the prior scissor, including after the final draw.
    return (sum(area(r) for _, _, r in draws), len(draws), 6*len(draws),
            splits + 4 if rectangles else 0)


class SparseTrial(unittest.TestCase):
    def test_every_small_mask_against_unrestricted_disjoint_covers(self):
        # Independent oracle. Enumerate all sets of <=3 disjoint rectangles,
        # including non-tight ones. Propagate superset costs to every subset.
        pairs = tuple(combinations(range(4), 2))
        points = tuple(product(range(3), repeat=2))
        boxes = tuple(sum(1 << k for k, (i, j) in enumerate(points)
                          if x <= i < u and y <= j < v)
                      for (x, u), (y, v) in product(pairs, repeat=2))
        for draw, state in ((0, 0), (1, 0), (0, 1), (2, 3)):
            oracle = [9]*512
            for n in (1, 2, 3):
                for group in combinations(boxes, n):
                    if any(x & y for x, y in combinations(group, 2)):
                        continue
                    union = sum(group)
                    fee = (n-1)*draw + (n+1)*state
                    oracle[union] = min(oracle[union], bin(union).count("1")+fee)
            for bit in range(9):
                for mask in range(512):
                    oracle[mask] = min(oracle[mask], oracle[mask | (1 << bit)])
            for mask in range(1, 512):
                cells = frozenset(p for i, p in enumerate(points) if mask & (1 << i))
                result = plan(3, 3, cells, limit=3, draw=draw, state=state)
                verify(3, 3, result, cells)
                self.assertEqual(cost(result, draw, state) if result else 9, oracle[mask])

    def test_unchanged_draw_order_and_per_sample_ownership(self):
        rectangles = plan(8, 4, BRACKETS)
        self.assertEqual((len(rectangles), sum(map(area, rectangles))), (4, 8))
        verify(8, 4, rectangles, BRACKETS)
        # Include both reserve and ordinary-floor rungs and the full-size
        # controls. All runs retain the complete prewarmed VX4 descriptor.
        for rung, reserve in ((0, False), (1, False), (2, False), (2, True),
                              (3, False), (3, True)):
            packet = steps.frame(steps.Policy(rung, reserve))
            old = tuple(commands(packet, ()))
            new = tuple(commands(packet, rectangles))
            for key, name, (x, y, u, v) in new:
                self.assertTrue(all(q % 2 == 0 for q in (x, y, u, v)))
                self.assertEqual(steps.PROGRAMS[key].samples, 4)
                self.assertFalse(steps.PROGRAMS[key].depth[-1])
            # Four-bit surviving samples after depth and discard. Mask-only
            # arms witness a black additive term discarded on the RGB list.
            for i, j in product(range(8), range(4)):
                masks = (5, 5) if (i, j) in CORNERS else (0, 10) if (i, j) in ARMS else (0, 0)
                def survivors(rows):
                    w, h = packet.draws[0][2:]
                    # Uniform per cell. Check both extremes of each axis.
                    return tuple((key, name, sample)
                                 for key, name, (x, y, u, v) in rows
                                 if x <= i*w//8 < (i+1)*w//8 <= u
                                 and y <= j*h//4 < (j+1)*h//4 <= v
                                 for sample in range(4)
                                 if name != "cue" or masks["mask" in key[1]] & (1 << sample))
                self.assertEqual(survivors(old), survivors(new))
        self.assertRaises(ValueError, verify, 8, 4, plan(8, 4, CORNERS), BRACKETS)
        self.assertRaises(ValueError, verify, 8, 4, rectangles+rectangles[:1], BRACKETS)
        self.assertRaises(ValueError, verify, 8, 4, (rectangles[0], (0, 0, 8, 4)), BRACKETS)

    def test_greedy_first_cut_loses(self):
        # The unique best first split isolates the rightmost point, costing
        # nine cells. Its two children can only reach eight with one more cut.
        cells = frozenset(((0, 0), (0, 1), (0, 2), (1, 0), (1, 3), (3, 0)))
        best_pair = ((0, 0, 2, 4), (3, 0, 4, 1))
        self.assertEqual(plan(4, 4, cells, limit=2), best_pair)
        greedy = (best_pair[1],) + plan(4, 4, cells-{(3, 0)}, limit=2)
        exact = plan(4, 4, cells, limit=3)
        for rects, n in ((greedy, 8), (exact, 7)):
            verify(4, 4, rects, cells)
            self.assertEqual(sum(map(area, rects)), n)

    def test_unchanged_adaptive_hour(self):
        # Repeat the four 900 s controls including the initial two seconds
        # of serious heat before the reserve opens. Freeze one scissor
        # plan per supported size, indexed by the current validated view.
        outputs = [0]*4
        baseline = [0]*4
        gov = steps.Governor()
        rectangles = plan(8, 4, BRACKETS)
        for heat in (.72, .75, .81, .88):
            for _ in range(900):
                packet = steps.frame(gov.step(heat))
                for totals, cuts in ((baseline, ()), (outputs, rectangles)):
                    for i, v in enumerate(census(packet, cuts)):
                        totals[i] += 30*v
        self.assertEqual(baseline, [33356113920, 864000, 5184000, 0])
        self.assertEqual(outputs, [27751138560, 1512000, 9072000, 1080000])

    def test_costs_and_denials(self):
        rects = plan(8, 4, BRACKETS)
        reference = steps.frame(steps.Policy(0, False))
        hot = steps.frame(steps.Policy(3, True))
        self.assertEqual(census(reference, ()), (614400, 12, 72, 0))
        self.assertEqual(census(reference, rects), (537600, 18, 108, 10))
        self.assertEqual(census(hot, ()), (50176, 2, 12, 0))
        self.assertEqual(census(hot, rects), (12544, 8, 48, 10))
        for proof in (None, frozenset(), frozenset(product(range(8), range(4)))):
            self.assertEqual(plan(8, 4, proof), ())
        self.assertEqual(plan(8, 4, BRACKETS, limit=1), ())
        pair = plan(8, 4, BRACKETS, limit=2)
        verify(8, 4, pair, BRACKETS)
        self.assertEqual((len(pair), sum(map(area, pair))), (2, 16))
        self.assertEqual(len(plan(8, 4, BRACKETS, draw=3)), 4)
        self.assertEqual(len(plan(8, 4, BRACKETS, draw=4)), 2)
        self.assertEqual(len(plan(8, 4, BRACKETS, draw=5)), 2)
        self.assertEqual(plan(8, 4, BRACKETS, draw=16), ())
        self.assertEqual(plan(8, 4, BRACKETS, state=6), ())
        for bad in ((False, 3), (8, 3), (0, -1)):
            self.assertRaises(ValueError, plan, 8, 4, frozenset({bad}))


if __name__ == "__main__":
    unittest.main()
