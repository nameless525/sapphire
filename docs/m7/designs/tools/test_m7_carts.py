"""D44. Two sealed choices, including local information and clock failures."""
from collections import Counter, defaultdict
from itertools import combinations, product
from pathlib import Path
import sys
import unittest

if __package__:
    from .bells import carts as c
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from bells import carts as c


def scores(cases):
    """All 16 private card pairs. Check each by literal service at its source."""
    for a0, a1, b0, b1 in product((0, 1), repeat=4):
        yield sum(r.count for r in cases if None not in
                  c.serve(r.request, (a0, a1)[r.a], (b0, b1)[r.b]))


class Carts(unittest.TestCase):
    def test_crossing_summary(self):
        self.assertEqual(c.rows(), [
            dict(a=a, b=b, light=z, late=late, count=n, request=q)
            for a, b, z, late, n, q in (
                (1, 1, 0, 0, 97, 0),
                (0, 0, 0, 0, 84, 97),
                (1, 0, 0, 1, 84, 181),
                (0, 1, 1, 0, 504, 265),
                (1, 1, 1, 0, 85, 769))])
        self.assertLess(c.SEAL, 40 * 60)
        self.assertLess(c.CALLS[-1][0], c.day.START * 60)

    def test_calls_with_empty_carts_and_passes(self):
        for q, row in enumerate(c.day.supply()):
            late = 181 <= q <= 264
            self.assertEqual(late, row.stop[3] > 1296)
            self.assertEqual(row.light(), q >= 265)
            for a, b in product((0, 1, None), repeat=2):
                # A asks no later than B for any contested cart.
                cart_b = None if b is None else b ^ late
                self.assertEqual(c.serve(q, a, b), (a, None if cart_b == a else cart_b))

    def test_conflict_has_sources_and_every_proper_subset_works(self):
        cases = c.cases()
        for subset in combinations(cases, 3):
            self.assertEqual(max(scores(subset)), sum(r.count for r in subset))
        self.assertEqual(max(scores(cases)), 770)
        for readers in ("", "B"):
            a, b, cycle = c.solve(readers)
            self.assertFalse(a or b)
            self.assertEqual(len(cycle), 4)
            self.assertEqual(sum(1 - r.late for r in cycle) % 2, 1)
            self.assertTrue(all(r in cases for r in cycle))
            for keys in ([r.a for r in cycle],
                         [(r.b, r.light if readers else None) for r in cycle]):
                self.assertEqual(sorted(Counter(keys).values()), [2, 2])

    def test_signal_to_a_alone_suffices(self):
        for readers in ("A", "AB"):
            a, b, cycle = c.solve(readers)
            self.assertFalse(cycle)
            knows_a, knows_b = defaultdict(set), defaultdict(set)
            for q, row in enumerate(c.day.supply()):
                x, y, z = int(row.stop[0] <= 1752), int(row.stop[3] <= 1212), int(row.light())
                u, v = (x, z), (y, z if "B" in readers else None)
                knows_a[u].add(row.stop[3] > 1296)
                knows_b[v].add(row.stop[3] > 1296)
                self.assertNotIn(None, c.serve(q, a[u], b[v]))
                self.assertNotIn(None, c.serve(q, x | z, 1 - y))
            for views in (knows_a, knows_b):
                self.assertIn({True, False}, views.values())
        self.assertTrue(c.solve("AB", light=("launch", 4, 263)).conflict)

    def test_one_tick_can_change_the_problem(self):
        self.assertEqual(max(scores(c.cases(b=("stop", 4, 1295)))), 853)
        self.assertFalse(c.solve(b=("stop", 4, 1296)).conflict)
        # Reading one tick earlier aliases requests 96 and 181.
        bad = c.solve("AB", b=("stop", 4, 1211))
        self.assertEqual({r.request for r in bad.conflict}, {96, 181})

    def test_two_bells_on_one_clock(self):
        def bells(t):
            return dict(a=("launch", 1, t), b=("stop", 4, t), light=("stop", 3, t + 589))

        for t in range(1253 - 41, 1253 + 42):
            for r in c.cases(**bells(t)):
                self.assertNotIn(None, c.serve(r.request, r.a & r.light, 1 - (r.b & r.light)))
            for who in ("A", "B"):
                self.assertTrue(c.solve(who, **bells(t)).conflict)
        for t in (1211, 1295):
            self.assertTrue(c.solve("AB", **bells(t)).conflict)
        # Let just B's clock be a tick early and a normal input can mimic a late one.
        self.assertTrue(c.solve("AB", **dict(bells(1253), b=("stop", 4, 1252))).conflict)

    def test_independent_clock_errors(self):
        self.assertEqual(c.closest_pair(), (1008, 180, 181))
        for t in (1799, 1800):
            samples = dict(light=("stop", 4, t), error=503)
            cards = c.solve("AB", **samples)
            self.assertFalse(cards.conflict)
            for r in c.cases(**samples):
                self.assertEqual(r.light, 1 - r.late)
                self.assertNotIn(None, c.serve(r.request, cards.a[r.a, r.light], cards.b[r.b, r.light]))
        self.assertTrue(c.solve("AB", light=c.ROBUST, error=504).conflict)
        p, q = c.day.supply()[180:182]
        # Every permitted sample has a common answer on these runs.
        for x, y in zip(p.launch + p.stop, q.launch + q.stop):
            for t in range(504, c.SEAL - 504):
                self.assertFalse(min(x, y) <= t - 504 and max(x, y) > t + 504)

    def test_purses_and_lanterns_are_individual(self):
        for q, orders, sale in product((96, 181), ((0, 1), (0, 0)), (False, True)):
            loans = c.serve(q, *orders)
            for choices in product(("stars", "boat", None), repeat=2):
                if any(i is None and name == "stars" for i, name in zip(loans, choices)):
                    with self.assertRaisesRegex(ValueError, "lantern"):
                        c.play(q, orders, choices, sale=sale)
                    continue
                ends = c.play(q, orders, choices, sale=sale)
                for name, end in zip(choices, ends):
                    self.assertEqual(end, {None: None, "stars": c.day.End("stars", 2, False, 62),
                                           "boat": c.day.End("boat", 0, False, 69)}[name])

    def test_refuse_bad_observations_and_orders(self):
        for lamp in (("launch", 0, 1), ("stop", 1, c.SEAL), ("stock", 1, 0),
                     ("launch", True, 100), ("stop", 4, 1.0), None):
            with self.assertRaises(ValueError):
                c.solve(light=lamp)
        for opts in (dict(error=True), dict(error=-1), dict(error=265), dict(readers="BA")):
            with self.assertRaises(ValueError):
                c.solve(**opts)
        for args in ((False, 0, 1), (-1, 0, 0), (854, 1, 0), (44, False, 0), (181, 0, 2)):
            with self.assertRaises(ValueError):
                c.serve(*args)
        for orders, outings in (((0,), ("boat", None)), ((0, 1), ("tile", None))):
            with self.assertRaises(ValueError):
                c.play(0, orders, outings)


if __name__ == "__main__":
    unittest.main()
