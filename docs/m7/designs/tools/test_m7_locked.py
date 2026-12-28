"""S105/S108. Exact fixed commitments under a prospective data layout.

Tariffs are sensitivity inputs. These tests cannot approve one for a device.
"""
from copy import copy, deepcopy
from dataclasses import replace
import gc
from itertools import product
from pathlib import Path
import pickle
import random
import sys
import unittest
from unittest.mock import patch
from weakref import ref

if __package__:
    from . import m7_locked as model, m7_pressure as p
    from . import test_m7_regional_ecology as eco, test_m7_life_limits as gates
    from .test_m7_pressure import fixture
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_locked as model
    import m7_pressure as p
    import test_m7_regional_ecology as eco
    import test_m7_life_limits as gates
    from test_m7_pressure import fixture

ONE = (1, 1, 1, 1)
PACKET = model.Tariff(ONE, ONE)
Q = eco.Q
KEYS = tuple(range(128, 138))


def bloom(opening, assigned, *, staged_at=None, wide=False):
    """Independent single-feature specialization. Only a verified private bank.

    The typed orchard rule and absence of orders and disturbance are fixed
    here. Every opening row is validated, including the two-row tail.
    """
    if (type(opening) not in (tuple, list) or any(type(r) is not eco.Habitat for r in opening)
            or tuple(r.key for r in opening) != KEYS):
        raise ValueError("not the certified gather")
    if type(assigned) is not tuple or len(assigned) != 2:
        raise ValueError("missing pass")
    season, due = opening[0].season, opening[0].due
    if (season % 2 or season + 1 >= 2**32 or due != (season+1)*100 or due + 100 >= 2**64):
        raise ValueError("not an admitted bloom")
    if type(wide) is not bool:
        raise ValueError("invalid width profile")
    widths = (1, 2, 3, 4, 8) if wide else (1, 2, 3, 4)
    prep, folds = assigned
    for plan in (prep, folds):
        if type(plan) is not tuple or any(type(b) is not model.Block or len(b) != 3
                                          or any(type(x) is not int for x in b) or b.cost <= 0
                                          for b in plan):
            raise ValueError("unpriced block")
        if (not plan or plan[0].start != 0 or plan[-1].stop != len(KEYS)
                or any(a.stop != b.start for a, b in zip(plan, plan[1:]))
                or any(b.stop-b.start not in widths for b in plan)):
            raise ValueError("partial or duplicate job")
    p.integer(sum(b.cost for plan in assigned for b in plan))
    if staged_at is not None:
        p.integer(staged_at, 0, 10)
        if staged_at not in (0, *(b.stop for b in prep)):
            raise ValueError("a saved boundary cuts an unpaid packet")
    pending, totals = [], []
    for block in (*prep, None):
        if staged_at is not None and len(pending) == staged_at:
            # Save exactly the completed preparation prefix. Resume in fresh
            # banks. No pre-cut local pending list may serve a future read.
            staged, effects = {}, {}
            for i, row in enumerate(opening[:staged_at]):
                cover, success, ceiling = pending[i]
                mature = tuple((0, 0, v, 0) for v in totals[i])
                staged[row.key] = replace(row, season=season+1, due=due+100, lanes=mature,
                                          cover=cover, pollinated=success)
                effects[row.key] = (), ceiling
            blob = eco.checkpoint({h.key: h for h in opening}, staged, (), effects, {}, {},
                                  generation=19)
            staged.clear()
            effects.clear()
            totals.clear()
            pending.clear()
            published, ready, _, receipts, _, _ = eco.resume(
                blob, KEYS, season, staged=KEYS[:staged_at], generation=19)
            opening = tuple(published[k] for k in KEYS)
            for key in KEYS[:staged_at]:
                row = ready[key]
                totals.append(tuple(sum(lane) for lane in row.lanes))
                pending.append((row.cover, row.pollinated, receipts[key][1]))
            staged_at = None
        if block is None:
            break
        for row in opening[block.start:block.stop]:
            row.validate()
            if ((row.season, row.due, row.realm) != (season, due, 7) or
                    any(a or y for a, y, _, _ in row.lanes)):
                raise ValueError("specialization unavailable")
            mass = tuple(fa + fy for _, _, fa, fy in row.lanes)
            plant, moth = mass[:2]
            success = plant >= 4*Q and moth >= 3*Q
            cover = min(2, max(0, row.cover + (1 if plant >= 4*Q else -1)))
            totals.append(mass)
            pending.append((cover, success, plant // (2*Q) if success else 0))
    result = []
    for block in folds:
        for i in range(block.start, block.stop):
            mass = totals[i]
            cover, success, ceiling = pending[i]
            rates = (int(success), -1 if mass[0] < 4*Q else int(mass[1] < 3*Q), 0, 0)
            lanes = []
            for x, sign in zip(mass, rates):
                # Exact x/K in Q16.16 uses floor(x/8); floor the signed
                # product independently. Retain the old negative rounding.
                y = min(8*Q, max(0, x + (x * sign * (Q - x//8)) // Q))
                lanes.append((0, 0, min(x, y), max(0, y-x)))
            result.append((replace(opening[i], lanes=tuple(lanes), season=season+1, due=due+100,
                                   cover=cover, pollinated=success), (), ceiling))
    return tuple(result)


class LockedStep(unittest.TestCase):
    def setUp(self):
        self.image = replace(fixture(), realm=7)
        self.reader = model.Direct(self.image, model.canonical(self.image))

    def quote(self, tariff=PACKET, pre=0, fold=0, extra=0):
        return model.collision(self.image, self.reader, tariff, pre_cuts=pre,
                               fold_cuts=fold, extra=extra, guard=1)

    def test_checked_ordinals_all_layouts(self):
        payload = model.canonical(self.image)
        self.assertEqual(len(payload), 672)
        for shift in range(len(p.GROUPS)):
            img = replace(fixture(shift), realm=7)
            local = model.Direct(img, payload)
            for i in range(len(p.GROUPS)):
                self.assertEqual(local.get(img, i), p.read(img, None, i))
            with self.assertRaises(ValueError):
                self.reader.get(img, 0)
        for i in range(len(payload)):
            damaged = payload[:i] + bytes([payload[i] ^ 1]) + payload[i+1:]
            with self.assertRaises(ValueError):
                model.Direct(self.image, damaged)
        with self.assertRaises(TypeError):
            pickle.dumps(self.reader)
        with self.assertRaises(ValueError):
            self.reader.__init__(self.image, payload)
        self.image.__init__(**vars(fixture(1)))
        with self.assertRaises(ValueError):
            self.quote()

    def test_readers_cannot_substitute_a_different_bank(self):
        branch = model.Path("main", PACKET, 1, 0, 0, 0, 0)
        source = p._source(self.image)

        class Impostor(model.Direct):
            def _receipt(self):
                return source + (bytes(model.EXTENT),)

            def _payload(self, image):
                return bytes(model.EXTENT)

        payload = model.canonical(self.image)
        with self.assertRaises(ValueError):
            Impostor(self.image, payload)
        for reader in (object.__new__(model.Direct), object.__new__(Impostor)):
            with self.assertRaises(ValueError):
                reader.get(self.image, 3)
            with self.assertRaises(ValueError):
                reader.check(self.image)
            with self.assertRaises(ValueError):
                model.collision(self.image, reader, PACKET, pre_cuts=0, fold_cuts=0, extra=0, guard=1)
            with self.assertRaises(ValueError):
                model.common(self.image, reader, "MC", ("main",), (branch,))
        for clone in (copy, deepcopy):
            with self.assertRaises(TypeError):
                clone(self.reader)
        for protocol in range(pickle.HIGHEST_PROTOCOL + 1):
            with self.assertRaises(TypeError):
                pickle.dumps(self.reader, protocol)
        for other in (None, bytearray(payload), bytes(model.EXTENT)):
            with self.assertRaises(ValueError):
                model.Direct(self.image, other)

    def test_receipts_cannot_cross_reader_types(self):
        atlas = p.Atlas(self.image)
        offers = [p.Offer(k, v, True) for k, v in p.LIVE.items()]
        paths = [p.Path(7, 0, 2, 11, 5, 8)]
        witnesses = p.calendars(56, 10, 10, offers, paths, image=self.image, atlas=atlas)
        self.assertEqual(next(witnesses), ((), (0, 10)))
        object.__setattr__(atlas, "__class__", model.Direct)
        with self.assertRaises(ValueError):
            atlas.get(self.image, 0)
        with self.assertRaises(ValueError):
            next(witnesses)
        object.__setattr__(self.reader, "__class__", p.Atlas)
        with self.assertRaises(ValueError):
            p.read(self.image, self.reader, 0)
        with self.assertRaises(ValueError):
            p.price(self.image, self.reader)

    def test_approval_checks_the_source_even_with_a_replaced_local_pin(self):
        payload = model.canonical(self.image)
        for i in (0, 4, 31, 32, len(payload)-1):
            other = payload[:i] + bytes([payload[i]^1]) + payload[i+1:]
            reader = model.Direct(self.image, payload)
            references = p._source(self.image) + (other,)
            for field, value in (("_bytes", other), ("_source", references), ("_issued", references),
                                 ("_receipt", lambda: references), ("_payload", lambda image: other)):
                with self.assertRaises(AttributeError):
                    object.__setattr__(reader, field, value)
                with self.assertRaises(AttributeError):
                    object.__delattr__(reader, field)
            reader.check(self.image)
            with patch.object(model, "canonical", return_value=other) as rebuild:
                self.assertEqual(reader.get(self.image, 0), bytes(4))
                rebuild.assert_not_called()
                with self.assertRaisesRegex(ValueError, "layout"):
                    reader.check(self.image)
                with self.assertRaisesRegex(ValueError, "layout"):
                    model.collision(self.image, reader, PACKET, pre_cuts=0, fold_cuts=0,
                                    extra=0, guard=1)

    def test_direct_activation_expires_and_releases_its_source(self):
        image = fixture()
        reader = model.Direct(image, model.canonical(image))
        source = ref(image)
        image.__init__(**vars(fixture(1)))
        with self.assertRaises(ValueError):
            reader.get(image, 0)
        with self.assertRaises(ValueError):
            reader.check(image)
        with self.assertRaises(ValueError):
            reader.__init__(image, model.canonical(image))
        del image, reader
        gc.collect()
        self.assertIsNone(source())

    def test_same_due_cut_legacy_and_replacement(self):
        for reader, demand in ((None, 79), (p.Atlas(self.image), 59), (self.reader, 59)):
            work, *_ = model.collision(self.image, reader, None, pre_cuts=0, fold_cuts=0,
                                        extra=0, guard=0)
            self.assertEqual(work.total, demand)
        work, prep, fold = self.quote()
        self.assertEqual(tuple(work), (12, 26, 0, 1, 1, 3, 3, 0))
        self.assertEqual([b.stop-b.start for b in prep], [4, 4, 2])
        self.assertEqual(fold, prep)
        self.assertEqual(work.total, 46)
        cold, *_ = model.collision(self.image, None, PACKET, pre_cuts=0, fold_cuts=0, extra=0, guard=1)
        self.assertEqual(cold.total, 66)
        for limit in (48, 56):
            self.assertEqual(self.quote(extra=limit-46)[0].total, limit)
            self.assertGreater(self.quote(extra=limit-45)[0].total, limit)
        with self.assertRaises(ValueError):
            model.collision(self.image, self.reader, PACKET, pre_cuts=0, fold_cuts=0, extra=0, guard=0)
        for bad in (None, -1, 1.0, True, 2**64-1):
            with self.assertRaises(ValueError):
                self.quote(extra=bad)

    def test_width_histograms_against_every_raw_cut(self):
        # Generate legal partitions independently by placing breaks in
        # each of the nine gaps. Retain the longest-first legal permutation.
        valid = []
        for bits in range(512):
            ends = [0] + [i+1 for i in range(9) if bits & (1<<i)] + [10]
            lengths = tuple(b-a for a,b in zip(ends, ends[1:]))
            if max(lengths) <= 4:
                valid.append((bits, lengths, tuple(lengths.count(n) for n in range(1,5))))
        self.assertEqual(len(valid), 401)
        self.assertEqual(len(model._shapes(10, 0)), 23)
        for cuts in range(512):
            want = {}
            for breaks, lengths, counts in valid:
                if breaks & cuts == cuts:
                    want[counts] = max(lengths, want.get(counts, ()))
            self.assertEqual(dict(model._shapes(10, cuts)), want)
        self.assertLessEqual(model._shapes.cache_info().currsize, 2048)

    def test_all_cut_masks_against_boundary_oracle(self):
        counts = []
        for mask in range(512):
            starts = [0] + [i+1 for i in range(9) if mask & (1 << i)] + [10]
            wanted = sum((end-begin+3)//4 for begin, end in zip(starts, starts[1:]))
            price, blocks = model.partition(ONE, mask)
            self.assertEqual(price, wanted)
            self.assertEqual(tuple(i for b in blocks for i in range(b.start, b.stop)), tuple(range(10)))
            self.assertTrue(all(x in {b.start for b in blocks} for x in starts[:-1]))
            counts.append(price)
        self.assertEqual((min(counts), max(counts)), (3, 10))
        for pos in range(1, 10):
            cut = 1 << (pos-1)
            self.assertLessEqual(self.quote(pre=cut, fold=cut)[0].total, 48)
        self.assertEqual(self.quote(pre=511, fold=511)[0].total, 60)
        # Every extra mandatory barrier splits the relevant pass only.
        totals = [40+a+b for a, b in product(counts, repeat=2)]
        self.assertEqual(sum(w <= 48 for w in totals), 11_766)
        self.assertEqual(sum(w <= 56 for w in totals), 261_144)

    def test_tariffs_are_not_derived_from_packet_width(self):
        for a, b, total in ((ONE, (1, 1, 2, 2), 48), ((1, 1, 2, 2), (1, 1, 2, 2), 50),
                            ((1, 2, 3, 4), ONE, 53), ((1, 1, 1, None), (1, 1, 1, None), 48)):
            self.assertEqual(self.quote(model.Tariff(a, b))[0].total, total)
        for bad in ((None,)*4, (None, None, None, 1), (1, 1, True, 1), (1, 0, 1, 1)):
            with self.assertRaises(ValueError):
                self.quote(model.Tariff(bad, ONE))
        with self.assertRaises(ValueError):
            model.partition((2**64-1,)*4, 0)

    def test_common_plan_requires_all_targets_and_unseen_cuts(self):
        a = model.Path("main", PACKET, 1, 0, 0, 0, 0)
        b = a._replace(target="late", consumed=1, extra=1)
        def solve(*rows, profile="MC"):
            return model.common(self.image, self.reader, profile, ("main", "late"), iter(rows))
        self.assertEqual(solve(a, b), ((4,4,2), (4,4,2), {"main":46, "late":48}))
        self.assertEqual(solve(a,b), solve(b,a))
        with self.assertRaises(TypeError):
            solve(a, b)[2]["late"] = 0
        self.assertIsNone(solve(a, b._replace(extra=2)))
        for bad in ((a,), (a,a), (a, b._replace(guard=False)), (a, b._replace(extra=-1)),
                    (a, b._replace(prepare_cuts=512)), (a, b._replace(tariff=None))):
            with self.assertRaises(ValueError):
                solve(*bad)
        # Locally each continuation needs 48. There is no common shape
        # when one allows 2 and 4 only and the other allows 1 and 4 only.
        two = model.Tariff((None,1,None,1), (None,1,None,1))
        one = model.Tariff((1,None,None,1), (1,None,None,1))
        left, right = a._replace(tariff=two, extra=2), a._replace(target="late", tariff=one)
        for row in (left,right):
            local = model.common(self.image,self.reader,"MC",(row.target,),[row])
            self.assertEqual(local[2][row.target],48)
        self.assertIsNone(solve(left, right, profile="DA"))
        self.assertEqual(solve(a,right)[:2], ((4,4,1,1), (4,4,1,1)))
        self.assertIsNone(solve(a,right._replace(fold_cuts=4)))
        self.assertIsNotNone(solve(a,right._replace(fold_cuts=4),profile="DA"))

    def test_excluding_length_three_and_retained_layout(self):
        no_three = (1,1,None,1)
        independent = [model.partition(no_three,i)[0] for i in range(512)]
        shared = [model.partition((2,2,2,2),i)[0] for i in range(512)]
        all_pairs = [(40+independent[a]+independent[b],40+shared[a|b])
                     for a,b in product(range(512),repeat=2)]
        self.assertEqual([sum(x<=limit for x,_ in all_pairs) for limit in (48,56)], [2721,258476])
        self.assertEqual([sum(y<=limit for _,y in all_pairs) for limit in (48,56)], [1540,183412])
        self.assertEqual(self.quote(pre=3,fold=4)[0].total,47)
        self.assertEqual(40+shared[3|4],50)

    def test_all_service_limits_still_apply(self):
        self.assertEqual(self.quote()[0].total, 46)
        group = gates.Load(16, 49, 14)
        for peers, busy, allowed in ((("MH",), 48, True), (("DH", "MH"), 51, False),
                                     (("ML",), 33, False), (("DL",), 55, True)):
            cut = gates.FUNDED._replace(other=gates.Load(busy, 0, 0))
            self.assertIs(gates.fits(peers, 12, group, cut), allowed)
        self.assertFalse(gates.fits(("ML",), 12, group, gates.FUNDED._replace(held=1)))

    def test_tail_generation_and_explicit_payment(self):
        opening = [eco.Habitat(k) for k in KEYS]
        _, a, b = self.quote()
        for at in (0, -1):
            bad = opening.copy()
            bad[at] = replace(bad[at], lanes=((1, 0, 0, 0),) + bad[at].lanes[1:])
            with self.assertRaises(ValueError):
                bloom(bad, (a,b))
        for due in (1, 101, 1_000_000):
            with self.assertRaises(ValueError):
                bloom([replace(row, due=due) for row in opening], (a,b))
        for cost in (False, 0, -1, 1.0):
            with self.assertRaises(ValueError):
                bloom(opening, (a, b[:-1]+(b[-1]._replace(cost=cost),)))
        for fields in ((), (0, 4), (0, 4, 1, -99), (0, 4, 2**64-1)):
            block = tuple.__new__(model.Block, fields)
            with self.assertRaises(ValueError):
                bloom(opening, ((block,)+a[1:], b))
        for cut in (-1, True, 11):
            with self.assertRaises(ValueError):
                bloom(opening, (a,b), staged_at=cut)

    def test_exact_bloom_restore_and_post_growth_veto(self):
        rng = random.Random(7900)
        boundary = (0, 1, 3*Q-1, 3*Q, 4*Q-1, 4*Q, 4*Q+1, 8*Q-1, 8*Q)
        for run in range(128):
            opening = []
            for k in KEYS:
                lanes = []
                for j in range(4):
                    mass = (boundary[(k+run+j) % len(boundary)] if run < 18
                            else rng.randrange(8*Q+1))
                    young = rng.randrange(mass+1)
                    lanes.append((0, 0, mass-young, young))
                opening.append(eco.Habitat(k, tuple(lanes), cover=k%3))
            expected = tuple(eco.sweep(row, True) for row in opening)
            n = run % 11
            boundary_bit = 1 << (n-1) if 0 < n < len(KEYS) else 0
            _, a, b = self.quote(pre=boundary_bit | rng.randrange(512), fold=rng.randrange(512))
            got = bloom(opening, (a, b), staged_at=n)
            self.assertEqual(got, expected)
            frozen = eco.pin_routes({r.key:r for r in opening}, [(9, 128, 129, Q)], True)
            for permitted in (False, True):
                def settle(rows):
                    return eco.migrate({r.key:r for r, _, _ in rows}, [(9, 128, 129, permitted)],
                                       {}, (Q, 4*Q, eco.CAP), frozen=frozen)
                self.assertEqual(settle(got), settle(expected))
        _, base, _ = self.quote()
        with self.assertRaisesRegex(ValueError, "cuts"):
            bloom(opening, (base, base), staged_at=3)
        for row in (replace(opening[0], season=1), replace(opening[0], realm=8),
                    replace(opening[0], lanes=((1,0,0,0),)+opening[0].lanes[1:])):
            with self.assertRaises(ValueError):
                bloom([row]+opening[1:], (a, b))


if __name__ == "__main__":
    unittest.main()
