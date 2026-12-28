"""Independent collision controls for a replicated observation after preparation."""
from dataclasses import replace
from itertools import accumulate, product
from pathlib import Path
from random import Random
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_locked as model, test_m7_locked as locked
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_locked as model
    import test_m7_locked as locked


def matrix(platforms):
    return tuple(model.Horizon(p+c, p, c, c) for p, c in product(platforms, "AB"))


CELLS = matrix(("ML", "MH"))
ROWS = tuple(model.Path(c.target, locked.PACKET, 1, 0, 1, 0, 136 if c.tag == "A" else 34)
             for c in CELLS)
P = (4, 4, 2)
Q = (2, 4, 4)


def covers(rows, phase):
    """Try all nine separators, with no histogram or dominance pruning."""
    cuts = [r.prepare_cuts if phase == 0 else r.fold_cuts for r in rows]
    for bits in range(512):
        if any(mask & ~bits for mask in cuts):
            continue
        ends = [0] + [i for i in range(1, 10) if bits & (1 << (i-1))] + [10]
        widths = tuple(b-a for a, b in zip(ends, ends[1:]))
        if max(widths) > 4 or any(r.tariff[phase][w-1] is None for r in rows for w in widths):
            continue
        yield widths, tuple(sum(r.tariff[phase][w-1] for w in widths) for r in rows)


def brute(rows, limit):
    """Joint enumeration for two platforms, two tags, 128-wide unbroken halves."""
    best = None
    for (prep, pc), (a, ac), (b, bc) in product(
            covers(rows, 0), covers(rows[::2], 1), covers(rows[1::2], 1)):
        # 26 live, yield, selector, two native packets and four fixed native charges.
        loads = tuple(34 + r.guard + r.consumed + r.extra + x + y
                      for r, x, y in zip(rows, pc, (ac[0], bc[0], ac[1], bc[1])))
        if max(loads) > limit:
            continue
        plans = prep, a, b
        rank = (max(loads), sum(loads), sum(map(len, plans)),
                tuple((len(p), tuple(-w for w in p)) for p in plans))
        if best is None or rank < best:
            best = rank
            result = model.Policy(128, (), prep, {"A": model.Tail(128, (), a),
                                                   "B": model.Tail(128, (), b)},
                                  dict(zip((r.target for r in rows), loads)))
    return None if best is None else result


class Observed(unittest.TestCase):
    def setUp(self):
        self.image = replace(locked.fixture(), realm=7)
        self.reader = model.Direct(self.image, model.canonical(self.image))

    def solve(self, rows=ROWS, cells=CELLS, profile="MC", selector=1):
        return model.observed(self.image, self.reader, profile, cells, rows, selector=selector)

    def test_observation_changes_only_the_tail(self):
        names = tuple(c.target for c in CELLS)
        self.assertIsNone(model.common(self.image, self.reader, "MC", names, ROWS))
        work, _, fold = model.collision(self.image, self.reader, locked.PACKET, pre_cuts=0,
                                        fold_cuts=136|34, guard=1, extra=1)
        self.assertEqual((work.total, tuple(b.stop-b.start for b in fold)), (49, (2,)*5))
        plan = self.solve()
        self.assertEqual(plan, model.Policy(32, (), P, {"A": model.Tail(32, (), P),
                                                       "B": model.Tail(32, (), Q)},
                                            dict.fromkeys(names, 48)))
        self.assertEqual(self.solve(reversed(ROWS), CELLS[1:]+CELLS[:1]), plan)
        hidden = tuple(c._replace(tag="unknown") for c in CELLS)
        self.assertIsNone(self.solve(cells=hidden))
        cheaper = tuple(r._replace(widths=(64, 32)) for r in ROWS)
        self.assertEqual(self.solve(cheaper, hidden).loads, dict.fromkeys(names, 48))
        self.assertIsNone(self.solve(tuple(r._replace(prepare_cuts=r.fold_cuts, fold_cuts=0)
                                           for r in ROWS)))
        for key in ("guard", "consumed", "extra"):
            late = ROWS[-1]._replace(**{key: getattr(ROWS[-1], key)+1})
            self.assertIsNone(self.solve(ROWS[:-1]+(late,)))
        self.assertIsNone(self.solve(selector=2))

    def test_same_scalar_result_after_the_observation_checkpoint(self):
        def blocks(lengths):
            return tuple(model.Block(end-w, end, 1) for w, end in zip(lengths, accumulate(lengths)))

        q = locked.Q
        opening = [locked.eco.Habitat(k, ((0, 0, 4*q+i%3-1, 0), (0, 0, 3*q-1, i%2),
                                          (0, 0, 0, i), (0, 0, i, 0)), cover=i%3)
                   for i, k in enumerate(locked.KEYS)]
        expected = tuple(locked.eco.sweep(r, True) for r in opening)
        plan = self.solve()
        for tail in plan.tails.values():
            assignment = blocks(plan.prepare), blocks(tail.fold)
            self.assertEqual(locked.bloom(opening, assignment, staged_at=10), expected)

    def test_bound_quote_cannot_swap_tails_or_discount_a_path(self):
        plan = self.solve()
        with self.assertRaises(TypeError):
            plan.tails["A"] = plan.tails["B"]
        with self.assertRaises(TypeError):
            plan.loads["MLA"] = 0
        # No output may be carried into a new activation by editing the
        # physical payload and its local pin to agree with each other.
        payload = bytes(model.EXTENT)
        references = model.pin(self.image) + (payload,)
        for name, value in (("_bytes", payload), ("_source", references), ("_issued", references)):
            with self.assertRaises(AttributeError):
                object.__setattr__(self.reader, name, value)
        self.assertEqual(self.solve(), plan)

        # Inject the old, internally consistent but wrong receipt at either
        # approval boundary. Both independent source comparisons must catch it.
        issued = self.reader._receipt()
        for replies in ((references,), (issued, references)):
            with patch.object(model.Direct, "_receipt", side_effect=replies) as get:
                with self.assertRaisesRegex(ValueError, "layout"):
                    self.solve()
                self.assertEqual(get.call_count, len(replies))

        # A genuine replacement is still valid only against its own backing.
        changed = replace(self.image, data=(155).to_bytes(4, "little") + self.image.data[4:])
        self.reader = model.Direct(changed, model.canonical(changed))
        self.assertEqual(self.reader.get(changed, 0), (155).to_bytes(4, "little"))
        with self.assertRaisesRegex(ValueError, "reader lease changed"):
            self.solve()

    def test_native_prefix_shared_but_suffix_local_to_tag(self):
        rows = list(ROWS)
        rows[0] = rows[0]._replace(widths=(128, 64), breaks=((32,), ()))
        rows[1] = rows[1]._replace(widths=(64, 128), breaks=((), (32,)))
        rows[2] = rows[2]._replace(widths=(128, 128))
        rows[3] = rows[3]._replace(widths=(128, 128))
        plan = self.solve(rows)
        self.assertEqual((plan.width, plan.breaks), (64, (32,)))
        self.assertEqual(plan.tails, {"A": model.Tail(64, (), P), "B": model.Tail(128, (32,), Q)})
        self.assertEqual(set(plan.loads.values()), {45})

    def test_minimize_sum_under_global_worst(self):
        # A pins the global maximum at 48. For B, 4411 costs (6,8) locally
        # but 433 costs (4,9), saving one unit at the same global maximum.
        prices = ((3,)*4, (1, 1, 1, 2), (3,)*4, (1, 3, 3, 3))
        rows = tuple(r._replace(fold_cuts=0, widths=(128, 128), tariff=model.Tariff(locked.ONE, p))
                     for r, p in zip(ROWS, prices))
        local = self.solve(rows[1::2], CELLS[1::2])
        self.assertEqual(local.tails["B"].fold, (4, 4, 1, 1))
        plan = self.solve(rows)
        self.assertEqual(plan.tails["B"].fold, (4, 3, 3))
        self.assertEqual(plan.loads, {"MLA": 48, "MHA": 48, "MLB": 43, "MHB": 48})

    def test_joint_enumeration(self):
        rng = Random(442244)
        def mask():
            return sum(1 << i for i in rng.sample(range(9), 5))

        successes = 0
        for n in range(24):
            profile, limit = ("DA", 56) if n%2 else ("MC", 48)
            cells = matrix(("DL", "DH")) if n%2 else CELLS
            prefix, a, b = mask(), mask(), mask()
            rows = []
            for i, cell in enumerate(cells):
                options = (1,) if n % 4 == 0 else (1, 1, 1, 2, None if n % 4 == 1 else 2)
                tariff = model.Tariff(*(tuple(rng.choice(options) for _ in range(4)) for _ in range(2)))
                rows.append(model.Path(cell.target, tariff, 1, n%2, i%2, prefix, (a, b)[i%2],
                                       widths=(128, 128)))
            result = brute(rows, limit)
            successes += result is not None
            with self.subTest(n=n):
                self.assertEqual(self.solve(reversed(rows), cells, profile), result)
        self.assertTrue(0 < successes < 24)

    def test_platforms_match_the_frozen_profile(self):
        for platform in ("ML", "MH", "unknown"):
            cells = matrix(("DH", platform))
            rows = tuple(r._replace(target=c.target) for r, c in zip(ROWS, cells))
            with self.assertRaisesRegex(ValueError, "platform"):
                self.solve(rows, cells, "DA")
            if platform == "unknown":
                with self.assertRaisesRegex(ValueError, "platform"):
                    self.solve(rows, cells)
            else:
                self.assertEqual(set(self.solve(rows, cells).loads.values()), {48})

    def test_refuse_invalid_evidence_even_for_late_paths(self):
        for cells, rows in ((CELLS[:-1], ROWS[:-1]), (CELLS, ROWS[:-1]),
                            (CELLS, ROWS[:-1]+ROWS[:1]), ((), ())):
            with self.assertRaises(ValueError):
                self.solve(rows, cells)
        for c in (CELLS[-1]._replace(tag="device"), CELLS[-1]._replace(platform="ML"),
                  CELLS[-1]._replace(continuation=" "), CELLS[-1]._replace(target=True)):
            with self.assertRaises(ValueError):
                self.solve(cells=CELLS[:-1]+(c,))
        for selector in (0, True, 1.0, -1, 2**64):
            with self.assertRaises(ValueError):
                self.solve(selector=selector)
        unsupported = ROWS[0]._replace(tariff=model.Tariff(locked.ONE, (None,)*4))
        rows = (unsupported,)+ROWS[1:]
        self.assertIsNone(self.solve(rows))
        for bad in (dict(guard=0), dict(fold_cuts=512), dict(widths=(32, False)),
                    dict(tariff=model.Tariff(locked.ONE, (1, 1, 1, 0)))):
            with self.assertRaises(ValueError):
                self.solve(rows[:-1]+(ROWS[-1]._replace(**bad),))
        self.assertIsNone(model.observed(self.image, None, "MC", CELLS, ROWS, selector=1))
        with self.assertRaises(ValueError):
            model.observed(replace(self.image), self.reader, "MC", CELLS, ROWS, selector=1)


if __name__ == "__main__":
    unittest.main()
