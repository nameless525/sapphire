"""D4/D9 migration edge cases. The full pinned replay is in d4_skin.rs."""
from fractions import Fraction as F
from math import prod
import unittest


def determinant(points):
    """Signed 6V from delivered grid codes in the same positive scale."""
    u, v, w = [tuple(x - y for x, y in zip(p, points[0])) for p in points[1:]]
    return sum(u[i] * (v[(i + 1) % 3] * w[(i + 2) % 3] -
                       v[(i + 2) % 3] * w[(i + 1) % 3]) for i in range(3))


def status(neutral, target, base_u, target_u):
    """Independent exact-domain comparisons. U is the inverse QR diagonal."""
    a, b = determinant(neutral), determinant(target)
    if min(a, b, *base_u, *target_u) <= 0:
        return "reject"
    ratio = min(F(b, a), F(prod(base_u), prod(target_u)))
    if ratio < F(15, 100):
        return "reject"
    return "refit" if ratio < F(1, 4) else "candidate"


def tet(height):
    return ((0, 0, 0), (200, 0, 0), (0, 200, 0), (0, 0, height))


class TransferTests(unittest.TestCase):
    def test_packed_metric_and_nodes_have_independent_limits(self):
        for height, expected in [(0, "reject"), (-50, "reject"), (149, "reject"),
                                 (150, "refit"), (249, "refit"), (250, "candidate")]:
            with self.subTest(height=height):
                self.assertEqual(status(tet(1000), tet(height), (1, 1, 1), (1, 1, 4)), expected)
                self.assertEqual(status(tet(1000), tet(250), (1, 1, height), (1, 1, 1000)), expected)
        self.assertEqual(status(tet(0), tet(250), (1, 1, 1), (1, 1, 1)), "reject")
        self.assertEqual(status(tet(1000), tet(250), (1, 1, 1), (1, 1, 0)), "reject")

    def test_intermediate_refit_cannot_change_the_denominator(self):
        a, b, c = (tet(h) for h in (1000, 500, 200))
        u, v, w = (1, 1, 1), (1, 1, 2), (1, 1, 5)
        self.assertEqual(status(a, b, u, v), "candidate")
        self.assertEqual(status(b, c, v, w), "candidate")
        self.assertEqual(status(a, c, u, w), "refit")

    def test_pruning_before_overlap_and_clamping_lose_geometry(self):
        def encode(x):
            if not 0 <= x <= 65535:
                raise ValueError("new box required")
            return int(x + F(1, 2))

        for base, step in ((103, F(3, 8)), (103, -F(3, 8))):
            a = encode(base + step)
            self.assertEqual(a, base)
            self.assertNotEqual(encode(a + step), encode(base + step + step))
        for x in (F(-1, 8), 65535 + F(1, 8)):
            with self.assertRaises(ValueError):
                encode(x)


if __name__ == "__main__":
    unittest.main()
