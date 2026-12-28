"""D27 frozen market intervals against independently rounded scalar steps."""
from itertools import product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import price_runs as market
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import price_runs as market

Q, LOW, HIGH, LAST = market.Q, market.LOW, market.HIGH, market.LAST


def scalar(p, q, w, n, threshold=None):
    for i in range(n):
        old = p
        p = ((Q - w) * p + w * q) // Q
        if threshold is not None and (old < threshold <= p or p <= threshold < old):
            return p, i + 1, True
    return p, n, False


class PriceRuns(unittest.TestCase):
    def test_costs_and_adverse_controls(self):
        self.assertEqual([(r["baseline"], r["optimized"]) for r in market.run()],
                         [(3600, 16), (3600, 3600), (3600, 3600)])
        self.assertEqual(market.advance(Q, 175505, 16, 0, 3600, budget=16),
                         market.Advance(128621, 3600, 16, False, 16))
        self.assertEqual(market.advance(175505, Q, 16, 0, 3600, budget=17).price, 110004)
        self.assertEqual(market.advance(LOW, HIGH, 16, 0, 3600, budget=16).last, 16)
        self.assertEqual(market.advance(Q, 175505, 16, 0, 3600, budget=16, observed=True),
                         market.Advance(65562, 1, 1, False, 0))

    def test_maximal_runs_in_both_directions(self):
        # Exhaust all Q16 residues at unit weight. At each sign the first
        # run has a closed length with the same increment up to its last step.
        for r in range(Q):
            up = market.advance(0, Q + r, 1, 0, Q + 1, budget=1)
            down = market.advance(0, r - Q, 1, 0, Q + 1, budget=1)
            if (up.price, up.last, down.price, down.last) != (r + 1, r + 1, r - Q, Q - r):
                self.fail((r, up, down))

    def test_extremes_fixed_points_and_long_horizons(self):
        prices = (LOW, -Q - 1, -1, 0, 1, Q + 1, HIGH)
        for p, q, w in product(prices, prices, (0, 1, 16, Q // 2, Q - 1, Q)):
            result = market.advance(p, q, w, LAST - 257, LAST, budget=257)
            self.assertEqual((result.price, result.last), (scalar(p, q, w, 257)[0], LAST))
        # A single power with rounding at the end would yield 1 after three.
        for p, q, w in ((0, 2, Q // 4), (HIGH, LOW, 0), (LOW, LOW, Q)):
            self.assertEqual(market.advance(p, q, w, 0, LAST, budget=1),
                             market.Advance(p, LAST, 1, False, 0))
        for p, q in ((LOW, HIGH), (HIGH, LOW)):
            self.assertEqual(market.advance(p, q, Q, 0, LAST, budget=2),
                             market.Advance(q, LAST, 2, False, 0))

    def test_first_threshold_even_if_a_step_jumps_past_it(self):
        rng = Random(0xD27)
        for i in range(1000):
            p, q = (rng.randint(LOW, HIGH) for _ in range(2))
            if i % 2:
                p, q = (rng.randint(-3 * Q, 3 * Q) for _ in range(2))
            w = rng.choice((1, 16, 255, rng.randint(0, Q)))
            t = rng.randint(min(p, q), max(p, q))
            n = rng.randrange(500)
            result = market.advance(p, q, w, 10, 10 + n, budget=n, threshold=t)
            self.assertEqual((result.price, result.last - 10, result.crossed),
                             scalar(p, q, w, n, t), (p, q, w, t, n))

    def test_scheduler_splits_cap_expiry_and_rollback(self):
        # D27 full-weight shock, then a cap that binds only on Bread.
        raw = tuple(market.advance(Q, q, Q, 0, 1, budget=1).price for q in (175505, 84476))
        self.assertEqual(raw, (175505, 84476))
        self.assertEqual(tuple(min(p, 100000) for p in raw), (100000, 84476))
        # A threshold changes demand. Expiry precedes a tied settlement
        # before step 301. A binding quote cap never changes the stored EMA.
        hit = market.advance(Q, 175505, 16, 0, 300, budget=8, threshold=70000)
        self.assertEqual((hit.price, hit.last, hit.crossed), (70020, 174, True))
        saved = market.advance(hit.price, 84476, 32, hit.last, 300, budget=126)
        self.assertEqual(saved.price, scalar(70020, 84476, 32, 126)[0])
        self.assertEqual(saved.last, 300)
        self.assertEqual(min(saved.price, 70000), 70000)
        self.assertGreater(saved.price, 70000)
        # Discard speculation on a successful fill. Expired terms leave
        # the old target in force and require replay from the saved price.
        stale = market.advance(saved.price, Q, Q, saved.last, 900, budget=600)
        replay = market.advance(saved.price, 84476, 32, saved.last, 900, budget=600)
        self.assertNotEqual(stale.price, replay.price)
        self.assertEqual(replay.price, scalar(hit.price, 84476, 32, 900 - hit.last)[0])

    def test_interval_and_numeric_bounds(self):
        args = [0, 1, 2, 3, 4]
        for index, limits in enumerate(((LOW - 1, HIGH + 1), (LOW - 1, HIGH + 1),
                                        (-1, Q + 1), (-1, 5), (2, LAST + 1))):
            for bad in (*limits, False, 0.5):
                invalid = args.copy()
                invalid[index] = bad
                with self.assertRaises(ValueError):
                    market.advance(*invalid, budget=1)
        for invalid in (dict(budget=-1), dict(budget=True), dict(budget=LAST + 1),
                        dict(threshold=HIGH + 1), dict(threshold=False), dict(observed=1)):
            with self.assertRaises(ValueError):
                market.advance(*args, **{"budget": 1, **invalid})
        for stop, budget in ((3, 1), (4, 0)):
            self.assertEqual(market.advance(0, 1, Q, 3, stop, budget=budget),
                             market.Advance(0, 3, 0, False, 0))

    def test_ob12_single_step_zero_division_and_q16_q32_fee_conservation(self):
        # OB-12: observed=True (or through - last == 1) single-step threshold crossing charges 0 divisions.
        hit_obs = market.advance(Q, 175505, 16, 0, 3600, budget=10, threshold=Q + 1, observed=True)
        self.assertEqual((hit_obs.crossed, hit_obs.last, hit_obs.length_divisions), (True, 1, 0))
        hit_one = market.advance(Q, 175505, 16, 0, 1, budget=10, threshold=Q + 1, observed=False)
        self.assertEqual((hit_one.crossed, hit_one.last, hit_one.length_divisions), (True, 1, 0))
        # Buyer-paid additive Q16/Q32 fee settlement: exact M2 conservation & zero cross-payer bleed.
        fee_rate = 3277  # ~5% in Q16
        b_solo, c_solo, s_solo, t_solo = 10_000_000, 0, 0, 0
        solo_fees = []
        for _ in range(100):
            b_solo, c_solo, s_solo, t_solo, fee = market.settle_fee_q16_q32(
                b_solo, c_solo, s_solo, t_solo, 1000, fee_rate
            )
            solo_fees.append(fee)
        self.assertEqual(b_solo + s_solo + t_solo, 10_000_000)
        self.assertEqual(s_solo, 100 * 1000)  # seller receives full goods_q16 (buyer pays fee!)
        self.assertEqual(t_solo, sum(solo_fees))
        self.assertEqual(b_solo, 10_000_000 - s_solo - t_solo)
        # Interleaving another buyer with different trade sizes never alters buyer 1's fee stream.
        b1, c1, b2, c2, seller, treasury = 10_000_000, 0, 10_000_000, 0, 0, 0
        inter_fees = []
        for _ in range(100):
            b1, c1, seller, treasury, f1 = market.settle_fee_q16_q32(
                b1, c1, seller, treasury, 1000, fee_rate
            )
            b2, c2, seller, treasury, _ = market.settle_fee_q16_q32(
                b2, c2, seller, treasury, 7777, fee_rate
            )
            inter_fees.append(f1)
        self.assertEqual(solo_fees, inter_fees)
        self.assertEqual(b1 + b2 + seller + treasury, 20_000_000)
        # Insufficient balance when buyer can cover goods but not goods + fee is rejected.
        with self.assertRaisesRegex(ValueError, "insufficient buyer balance"):
            market.settle_fee_q16_q32(1000, 0, 0, 0, 1000, 3277)


if __name__ == "__main__":
    unittest.main()
