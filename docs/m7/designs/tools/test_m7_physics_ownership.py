"""D1/D3/D7 solved-point ownership. Offline key comparisons, not native time."""
from itertools import product
from math import isfinite
from random import Random
import unittest


def orient(a, b, x, y):
    """Each endpoint includes the full leaf path, revision and generation."""
    if (a == b or any(type(key) is not tuple or len(key) != 4 or
                     any(type(v) is not int or not 0 <= v < 2**64 for v in key)
                     for key in (a, b))):
        raise ValueError("invalid leaf identity")
    if not all(isfinite(v) for v in (x, y)):
        raise ValueError("invalid witness")
    return ((a, b), x, y) if a < b else ((b, a), y, x)


def seal(taps, expected=None):
    """One group tick. Unique native constraint indices precede canonical sorting."""
    slots = bytearray(2 * 512)
    owners = [None] * len(slots)  # Oracle for the pinned native manifold map.
    points = []
    for step, manifold, lane, a, b, x, y, impulse in taps:
        if (not all(type(i) is int for i in (step, manifold, lane)) or
                not (0 <= step < 2 and 0 <= manifold < 512 and 0 <= lane < 4)):
            raise ValueError("tap capacity")
        if not isfinite(impulse) or impulse < 0:
            raise ValueError("invalid sample")
        slot = 512*step + manifold
        if slots[slot] & (1 << lane):
            raise ValueError("duplicate solved point")
        pair, u, v = orient(a, b, x, y)
        if owners[slot] is not None and owners[slot] != pair:
            raise ValueError("manifold changed leaf pair")
        owners[slot] = pair
        slots[slot] |= 1 << lane
        # Slot coordinates are private. Identical physical observations survive.
        points.append((step, pair, u, v, impulse))
    if expected is not None and slots != expected:
        raise ValueError("incomplete solved-point coverage")
    return sorted(points)


def report(points, contacts, merge):
    """Same point order, metric and tie rule. Count only whole leaf-pair comparisons."""
    rows = [(*orient(a, b, x, y), cid) for cid, a, b, x, y in contacts]
    checks = distances = 0
    order = []
    for i, row in enumerate(rows):
        pos = i
        if merge:
            while pos:
                checks += 1
                if rows[order[pos-1]][0] <= row[0]:
                    break
                pos -= 1
        order.insert(pos, i)

    result = []
    last = None
    for step, pair, x, y, impulse in points:
        if merge:
            if last != step:
                cursor = 0
                last = step
            while cursor < len(order):
                checks += 1
                if rows[order[cursor]][0] >= pair:
                    break
                cursor += 1
            start = cursor
        else:
            start = 0
        winner = None
        for j in range(start, len(order)):
            key, u, v, cid = rows[order[j]]
            checks += 1
            if key != pair:
                if merge:
                    break
                continue
            distances += 1
            rank = ((x-u)**2 + (y-v)**2, cid)
            if winner is None or rank < winner:
                winner = rank
        result.append((step, pair, x, y, impulse, None if winner is None else winner[1]))
    return result, checks, distances


class SolvedPointOwnership(unittest.TestCase):
    def test_lane_cannot_change_leaf_generation_inside_a_manifold(self):
        a, b = (1, 4, 3, 8), (2, 4, 2, 8)
        first = (0, 4, 0, a, b, 0, 1, 3)
        for changed in ((1, 4, 3, 9), (1, 4, 3, 8.0), (True, 4, 3, 8)):
            with self.assertRaises(ValueError):
                seal((first, (0, 4, 1, b, changed, 1, 0, 3)))
        # The allocator can recycle the same native ordinal on step two.
        second = (1, 4, 1, b, (1, 4, 3, 9), 1, 0, 3)
        points = seal((first, second))
        for merge in (False, True):
            for bad in ((7, a, b, float("nan"), 1), (7, (1, 4, 3, 8.0), b, 0, 1)):
                with self.assertRaises(ValueError):
                    report(points, [bad], merge)

    def test_source_identity_precedes_value_sort(self):
        a, b = (1, 4, 3, 8), (2, 4, 2, 8)
        one = (0, 4, 0, a, b, 0, 1, 3)
        other = (0, 4, 1, b, a, 1, 0, 3)
        expected = bytearray(1024)
        expected[4] = 3
        points = seal((one, other), expected)
        with self.assertRaisesRegex(ValueError, "coverage"):
            seal((one,), expected)
        self.assertEqual(len(points), 2)
        self.assertEqual(points[0], points[1])
        for bad in (one, (0, 4, 0, b, a, 1, 0, 8), (0, 512, 0, *one[3:]),
                    (0, -1, 0, *one[3:]), (0, 8, 4, *one[3:]), (*other[:-1], float("nan"))):
            with self.assertRaises(ValueError):
                seal((one, bad))
        stale = (1, 4, 3, 7)
        rows = [(1, stale, b, 0, 1), (7, b, a, 1, 0), (4, a, b, 0, 0), (5, a, b, 0, 1)]
        actual, _, _ = report(points, rows, True)
        self.assertEqual([row[-1] for row in actual], [5, 5])
        self.assertEqual(sum(row[-2] for row in actual), 6)

    def test_full_tap_and_dense_control(self):
        prop = (81, 2, 3, 1)
        for width in (32, 1):
            leaves = [(i % width, 2, 3, 1) for i in range(32)]
            rows = [(i, leaf, prop, i, -i) for i, leaf in reversed(list(enumerate(leaves)))]
            points = seal((k, m, j, prop, leaves[m % 32], -j, m % 5, 3)
                          for k, m, j in product(range(2), range(512), range(4)))
            flat, old, distances = report(points, rows, False)
            actual, new, count = report(points, rows, True)
            self.assertEqual(actual, flat)
            self.assertEqual(distances, count)
            self.assertEqual((old, distances), (131072, 131072//width))
            self.assertEqual(new, 12_718 if width == 32 else 135_199)

    def test_permuted_generation_and_unmatched_pairs(self):
        rng = Random(742)
        def leaf():
            return (rng.randrange(4), 2, rng.randrange(2), rng.randrange(2))
        prop = (9, 0, 0, 1)
        for n in (0, 1, 7, 32, 96):
            rows = [(i, leaf(), prop, i % 5, i % 3) for i in range(n)]
            taps = [(k, m, 0, prop, leaf(), m % 3, m % 7, m+1)
                    for k in range(2) for m in range(51)]
            expected, _, cost = report(seal(taps), rows, False)
            for _ in range(8):
                rng.shuffle(taps)
                rng.shuffle(rows)
                actual, _, distances = report(seal(taps), rows, True)
                self.assertEqual(actual, expected)
                self.assertEqual(distances, cost)
                self.assertEqual(sum(p[-2] for p in actual), sum(t[-1] for t in taps))


if __name__ == "__main__":
    unittest.main()
