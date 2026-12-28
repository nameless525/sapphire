"""Paired generation bindings and a no-credit fallback. No hardware evidence."""
from collections import Counter
from copy import copy, deepcopy
from dataclasses import replace
import gc
from hashlib import sha256
from itertools import combinations, product
from pathlib import Path
import pickle
from struct import pack, unpack
import sys
import unittest
from unittest.mock import patch
from weakref import ref

if __package__:
    from . import m7_pressure as p, test_m7_campaign_prepare as clinic, test_m7_life_limits as limits
    from .test_m7_memory import CAPACITY, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_pressure as p
    import test_m7_campaign_prepare as clinic
    import test_m7_life_limits as limits
    from test_m7_memory import CAPACITY, table


def fixture(shift=0):
    # Same cooked constants, different offsets at each activation.
    raw, lookup = b"", []
    for i in range(len(p.GROUPS)):
        j = (i + shift) % len(p.GROUPS)
        key = p.GROUPS[j]
        if key == (2, "clinic"):
            values = clinic.TREAT
        elif key == (2, "ordinary"):
            values = clinic.RECIPES[2][0]
        else:
            values = tuple(j*8+n for n in range(1 + j % 8))
        body = pack("<%dI" % len(values), *values)
        lookup.append((*key, len(raw), len(body)))
        raw += body
    return p.Image(sha256(b"fixed source").digest(), 1, 0, 3, 7, tuple(lookup), raw)


def serial(n, second, branches, x):
    for b in branches:
        a, c = b.before+n-second+x, b.after+n+second-x
        yield a+c if b.together else max(a, c)


class LifePressure(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        rows = [(r, 2) for r in table(CAPACITY, "Campaign probe")[:-1]]
        rows.extend((r, 1) for r in table(CAPACITY, "Additional simultaneous action")[:-2])
        cls.gross, cls.counts = {}, {}
        for row, j in rows:
            tag = int(row[0].split()[0][2:])
            cls.gross[tag] = int(row[j])
            cls.counts[tag] = limits.Load(*map(int, row[j+1:j+4]))
        cls.world = fixture()
        cls.bound = p.Atlas(cls.world)

    def test_per_owner_decomposition_and_trial_layout(self):
        joined = Counter(owner for owner, _ in p.GROUPS)
        self.assertEqual(set(self.gross), set(p.LIVE) | {5})
        self.assertEqual(len(set(p.GROUPS)), 20)
        self.assertEqual(sum(p.LIVE.values()), 26)
        self.assertEqual((p.HEADER.size, p.ENTRY.size, len(self.bound.packed)), (64, 16, 384))
        self.assertEqual(self.gross[5], 11)
        for owner, cost in p.LIVE.items():
            self.assertEqual(self.gross[owner], cost + joined[owner])
        rows = table(CAPACITY, "Probe number")
        self.assertEqual([(int(r[0]), int(r[1]), int(r[2])) for r in rows],
                         [(k, joined[k], v) for k, v in p.LIVE.items()])

    def test_paired_reads_and_changed_physical_layout(self):
        for shift in range(len(p.GROUPS)):
            image = fixture(shift)
            bound = p.Atlas(image)
            expected = pack("<32s4Q", image.root, image.world, image.realm, image.generation, image.epoch)
            for i, key in enumerate(p.GROUPS):
                start, size = next(row[2:] for row in image.directory if row[:2] == key)
                expected += pack("<4I", key[0], i, start, size)
                direct = image.data[start:start+size]
                self.assertEqual(p.read(image, None, i), direct)
                self.assertEqual(p.read(image, bound, i), direct)
                self.assertEqual(direct, p.read(self.world, self.bound, i))
            self.assertEqual(bound.packed, expected)
            for other in (self.world, replace(image), replace(image, world=2), replace(image, realm=1),
                          replace(image, generation=4), replace(image, epoch=8)):
                with self.assertRaises(ValueError):
                    p.read(other, bound, 0)
                with self.assertRaises(ValueError):
                    p.price(other, bound)

    def test_schema_order_binds_reader_activation_and_calendar_resume(self):
        if __package__:
            from . import m7_locked
        else:
            import m7_locked
        image, atlas = self.world, self.bound
        direct = m7_locked.Direct(image, m7_locked.canonical(image))
        key = p.GROUPS.index((2, "clinic"))
        self.assertNotEqual(p.read(image, atlas, key), direct.get(image, key+1))
        offers = tuple(p.Offer(k, v, True) for k, v in p.LIVE.items())
        paths = (p.Path(7, 1, 4, 12, 5, 8),)
        changed = list(p.GROUPS)
        changed[key], changed[key+1] = changed[key+1], changed[key]
        for field, value in (("GROUPS", tuple(changed)), ("LIVE", {**p.LIVE, 2: 1})):
            dates = p.calendars(48, 10, 10, offers, paths, image=image, atlas=atlas)
            next(dates)
            with patch.object(p, field, value):
                for fn in (lambda: p.read(image, atlas, key), lambda: p.read(image, None, key),
                           lambda: p.Atlas(image), lambda: direct.get(image, key), lambda: next(dates)):
                    with self.assertRaisesRegex(ValueError, "registration changed"):
                        fn()
            self.assertEqual(p.read(image, atlas, key), direct.get(image, key))

    def test_pinned_registration_expires_on_in_place_remap(self):
        offers = [p.Offer(k, v, False) for k, v in p.LIVE.items()]
        paths = [p.Path(7, 1, 4, 12, 5, 8)]
        for replacement in (fixture(1), replace(self.world, epoch=8),
                            replace(self.world, data=bytes(len(self.world.data)))):
            image = fixture()
            atlas = p.Atlas(image)
            # A frozen dataclass still has a callable initializer. Reusing
            # the wrapper must never transfer credit to a replacement.
            image.__init__(**vars(replacement))
            with self.assertRaises(ValueError):
                p.read(image, atlas, 0)
            with self.assertRaises(ValueError):
                p.price(image, atlas)
            with self.assertRaises(ValueError):
                next(p.calendars(48, 10, 10, offers, paths, image=image, atlas=atlas))
            rebuilt = p.Atlas(image)
            self.assertEqual(p.read(image, rebuilt, 0), p.read(image, None, 0))
            self.assertEqual(next(p.calendars(48, 10, 10, offers, paths, image=image, atlas=rebuilt)),
                             ((), (6, 10)))

    def test_offsets_cannot_be_restored_or_replaced(self):
        atlas = p.Atlas(self.world)
        for protocol in range(pickle.HIGHEST_PROTOCOL + 1):
            with self.assertRaises(TypeError):
                pickle.dumps(atlas, protocol)
        for clone in (copy, deepcopy):
            with self.assertRaises(TypeError):
                clone(atlas)
        with self.assertRaises(TypeError):
            p.Atlas(self.world, atlas.packed)
        with self.assertRaises(ValueError):
            atlas.__init__(fixture(1))
        self.assertIs(atlas.lease, self.world)
        self.assertEqual(p.read(self.world, atlas, 0), pack("<I", 0))

        class Impostor(p.Atlas):
            pass

        with self.assertRaises(ValueError):
            Impostor(self.world)
        offers = [p.Offer(k, v, False) for k, v in p.LIVE.items()]
        paths = [p.Path(7, 1, 4, 12, 5, 8)]
        for invalid in (object.__new__(p.Atlas), object.__new__(Impostor), atlas._receipt()):
            with self.assertRaises(ValueError):
                p.read(self.world, invalid, 0)
            with self.assertRaises(ValueError):
                p.price(self.world, invalid)
            with self.assertRaises(ValueError):
                next(p.calendars(48, 10, 10, offers, paths, image=self.world, atlas=invalid))

    def test_substituted_offsets_cannot_attest_to_their_own_quote(self):
        atlas = p.Atlas(self.world)
        wrong = p.Atlas(fixture(1)).packed
        owner, ordinal, start, size = p.ENTRY.unpack_from(wrong, p.HEADER.size)
        self.assertEqual((owner, ordinal, self.world.data[start:start+size]), (1, 0, pack("<I", 155)))
        refs = p._source(self.world) + (wrong,)
        for name, value in (("packed", wrong), ("_pinned", refs), ("_issued", refs),
                            ("lease", fixture(1)), ("_receipt", lambda: refs)):
            with self.assertRaises(AttributeError):
                object.__setattr__(atlas, name, value)
            with self.assertRaises(AttributeError):
                object.__delattr__(atlas, name)
        self.assertEqual(p.read(self.world, atlas, 0), pack("<I", 0))
        self.assertEqual(p.price(self.world, atlas), p.Slice(5, 34, False))
        offers = [p.Offer(k, v, False) for k, v in p.LIVE.items()]
        paths = [p.Path(7, 1, 4, 12, 5, 8)]
        # A direct read must never rebuild or search the directory. An
        # independent off-step comparison must still reject disagreement.
        with patch.object(p, "_build", return_value=wrong) as build, patch.object(p, "_descriptor") as walk:
            self.assertEqual(p.read(self.world, atlas, 0), pack("<I", 0))
            build.assert_not_called()
            walk.assert_not_called()
            with self.assertRaisesRegex(ValueError, "directory differs"):
                p.price(self.world, atlas)
            with self.assertRaisesRegex(ValueError, "directory differs"):
                next(p.calendars(48, 10, 10, offers, paths, image=self.world, atlas=atlas))

    def test_last_reader_releases_registration(self):
        image = fixture()
        first, last = p.Atlas(image), p.Atlas(image)
        source, reader = ref(image), ref(first)
        del first, image
        gc.collect()
        self.assertIsNone(reader())
        self.assertIs(source(), last.lease)
        del last
        gc.collect()
        self.assertIsNone(source())

    def test_invalidated_handle_cannot_expose_old_offsets(self):
        image = fixture()
        atlas = p.Atlas(image)
        image.__init__(**vars(fixture()))
        for field in ("lease", "packed"):
            with self.assertRaisesRegex(ValueError, "reader lease"):
                getattr(atlas, field)
        with self.assertRaises(ValueError):
            atlas.__init__(image)
        fresh = p.Atlas(image)
        self.assertEqual(p.read(image, fresh, 0), pack("<I", 0))

    def test_calendar_cannot_resume_with_a_different_generation(self):
        paths = [p.Path(7, 1, 4, 12, 5, 8)]
        for linked in (False, True):
            image = fixture()
            costs = p.LIVE if linked else self.gross
            offers = [p.Offer(k, costs[k], True) for k in p.LIVE]
            witnesses = p.calendars(48, 10, 10, offers, paths, image=image,
                                    atlas=p.Atlas(image) if linked else None)
            next(witnesses)
            image.__init__(**vars(fixture(1)))
            with self.assertRaises(ValueError):
                next(witnesses)

    def test_remap_during_path_iteration_and_between_uniform_witnesses(self):
        path = p.Path(7, 0, 2, 11, 5, 8)
        offers = [p.Offer(k, v, True) for k, v in p.LIVE.items()]
        image = fixture()

        def remap():
            yield path
            image.__init__(**vars(fixture()))  # Equal bytes, new backing.

        with self.assertRaisesRegex(ValueError, "reader lease changed"):
            next(p.calendars(56, 10, 10, offers, remap(), image=image, atlas=p.Atlas(image)))
        for offset in (0, 1):
            witnesses = p.calendars(56, 10, 10, offers, [path], image=image, atlas=p.Atlas(image))
            for expected in ((), (1,))[:offset+1]:
                self.assertEqual(next(witnesses), (expected, (0, 10)))
            image.__init__(**vars(fixture()))
            with self.assertRaisesRegex(ValueError, "reader lease changed"):
                next(witnesses)

    def test_unpublishable_images_and_recovery(self):
        rows = self.world.directory
        for bad in (rows[1:], (rows[1],)+rows[1:], list(rows),
                    ((1, "missing", 0, 4),)+rows[1:],
                    ((True, "host", 0, 4),)+rows[1:],
                    ((1, "host", 4, 4),)+rows[1:],
                    ((1, "host", 0, 0),)+rows[1:],
                    ((1, "host", 1, 4),)+rows[1:],
                    ((1, "host", 2**32-4, 8),)+rows[1:]):
            malformed = replace(self.world, directory=bad)
            with self.assertRaises(ValueError):
                p.Atlas(malformed)
            with self.assertRaises(ValueError):
                p.read(malformed, None, 0)
        for image in (replace(self.world, data=bytearray(self.world.data)),
                      replace(self.world, root=bytes(32)), replace(self.world, realm=65535),
                      replace(self.world, epoch=True)):
            with self.assertRaises(ValueError):
                p.Atlas(image)
            with self.assertRaises(ValueError):
                p.read(image, None, 0)
        short = rows[:3] + ((*rows[3][:3], 4),) + rows[4:]
        for faulty in (short, ()):
            image = replace(self.world, directory=faulty)
            with self.assertRaises(ValueError):
                p.Atlas(image)
            with self.assertRaises(ValueError):
                p.price(image, None)
            with self.assertRaises(ValueError):
                p.read(image, None, 0)
        # The pinned reader keeps the old addresses after a failed edit.
        self.assertEqual(p.read(self.world, self.bound, 0), pack("<I", 0))

    def test_relocation_never_caches_a_decision(self):
        s = clinic.service
        start = s.Clinic.stocked(s.ALL).set_permits(s.ALL, s.ALL)
        for route, first, closed, revoked, disclose in product(
                (clinic.HEAL, clinic.PLAIN), ("Ada", "Ben"), (False, True), (False, True), (False, True)):
            calls = tuple(clinic.Request(start.quote(who, 1, i, route), who, disclose,
                          before=(lambda c: replace(c, online=not closed, licensed=not revoked))
                          if i == 0 else None) for i, who in enumerate((first, "Ben" if first == "Ada" else "Ada")))
            for binding in (None, self.bound):
                state, trace = start, []
                for call in calls + calls[:1]:
                    if call.before:
                        state = call.before(state)
                    idx = p.GROUPS.index((2, "clinic" if route == clinic.HEAL else "ordinary"))
                    need, *terms = unpack("<5I", p.read(self.world, binding, idx))
                    proposal = (clinic.ROUTES.index(route), need, int(need & clinic.mask(state.allowed) == need), *terms)
                    state, paid = clinic.settle(state, call, proposal)
                    trace.append((state, paid, paid if call.disclose else None))
                self.assertEqual(trace, clinic.oracle(start, calls + calls[:1]))

    def test_unchanged_deadlines_and_one_over(self):
        raw = p.price(self.world, None)
        linked = p.price(self.world, self.bound)
        self.assertEqual((raw.after+10, linked.after+10), (64, 44))
        self.assertEqual((sum(self.gross.values())+22, sum(p.LIVE.values())+33), (79, 59))
        for limit in (48, 56):
            for second in range(11):
                self.assertIsNone(p.window(limit, 10, second, [raw]))
                self.assertEqual(p.window(limit, 10, second, [linked]), (max(0, 44+second-limit), second))
                self.assertIsNone(p.window(limit, 10, second, [linked._replace(together=True)]))
                for extra in (limit-44, limit-43):
                    trial = p.price(self.world, self.bound, extra=extra)
                    self.assertEqual(p.window(limit, 10, second, [trial]),
                                     (second, second) if extra == limit-44 else None)

    def test_exact_common_frontier_vs_enumeration(self):
        for n in range(1, 11):
            for second, limit in product(range(n+1), (48, 56)):
                for a, b in product((0, 5, limit-n, limit-1), (0, 34, 54, limit-n, limit)):
                    for together in (False, True):
                        paths = (p.Slice(a, b, False), p.Slice(b, a, together))
                        good = [x for x in range(second+1) if max(serial(n, second, paths, x)) <= limit]
                        self.assertEqual(p.window(limit, n, second, iter(paths)),
                                         (good[0], good[-1]) if good else None)
        conflict = [p.Slice(41, 32, False), p.Slice(39, 36, False)]
        self.assertTrue(all(p.window(48, 10, 10, [b]) for b in conflict))
        self.assertIsNone(p.window(48, 10, 10, conflict))
        for branches in ([], [p.Slice(0, True, False)], [p.Slice(1, 1, 0)], [conflict[0], None]):
            with self.assertRaises(ValueError):
                p.window(48, 10, 10, branches)

    def test_calendar_search_vs_every_subset_and_early_count(self):
        # Exhaustive, independent control. Grant all appointments both
        # windows for this algebraic check only. No story eligibility credit.
        labels = tuple(p.LIVE)
        checked = witnesses = 0
        for atlas, costs in ((None, self.gross), (self.bound, p.LIVE)):
            offers = [p.Offer(k, costs[k], True) for k in labels]
            for limit, second, together in product((48, 56), (0, 3, 10), (True, False)):
                path = p.Path(7, 0, 2, 2 if together else 11, 5, 8)
                actual = list(p.calendars(limit, 10, second, reversed(offers), [path],
                                          image=self.world, atlas=atlas))
                expected = []
                for size in range(len(labels)+1):
                    for keys in combinations(labels, size):
                        checked += 1
                        if 7 + sum(costs[k] for k in keys) > limit:
                            continue
                        after = 8 + sum(costs[k] for k in labels if k not in keys)
                        good = []
                        for x in range(second+1):
                            a, b = 5+10-second+x, after+10+second-x
                            if (a+b if together else max(a, b)) <= limit:
                                good.append(x)
                        if good:
                            expected.append((keys, (good[0], good[-1])))
                self.assertEqual(expected, actual)
                witnesses += len(actual)
        self.assertEqual((checked, witnesses), (98_304, 76_380))

    def test_calendar_first_candidate_and_tight_price_gap(self):
        # Observe the tuples actually visited, independently of the output.
        visited = []

        def counted(labels, size):
            for moved in combinations(labels, size):
                visited.append(moved)
                yield moved

        def search(path, atlas, flexible):
            costs = p.LIVE if atlas else self.gross
            offers = [p.Offer(k, costs[k], k in flexible) for k in reversed(p.LIVE)]
            return p.calendars(48, 10, 10, offers, [path], image=self.world, atlas=atlas)

        shared = p.Path(7, 0, 2, 2, 5, 8)
        split = shared._replace(publication=11)
        with patch.object(p, "combinations", counted):
            self.assertEqual(next(search(split, self.bound, p.LIVE)), ((), (6, 10)))
            self.assertEqual(visited, [])
            first = (1, 2, 3, 4, 6, 10)
            self.assertEqual(next(search(shared, None, p.LIVE)), (first, (0, 10)))
            self.assertEqual(visited, [first])
            for atlas, keys in ((None, (1, 2, 4, 6, 11, 16)), (self.bound, (1, 4, 11, 16))):
                visited.clear()
                self.assertEqual(list(search(shared, atlas, keys)), [(keys, (0, 10))])
                self.assertEqual(visited, [keys])
            # Moving exactly two WU would fit both dates, but only one
            # and three are offered. Two appointments already cost four.
            visited.clear()
            gap = split._replace(other=46, after=14)
            self.assertEqual(list(search(gap, self.bound, (1, 10))), [])
            self.assertEqual(visited, [(1,), (10,)])
            tight = gap._replace(other=45, after=15)
            self.assertEqual(list(search(tight, self.bound, (1, 10))), [((1,), (10, 10))])

    def test_calendar_intersection_under_distinct_physical_clocks(self):
        labels = sorted(p.LIVE)
        offers = [p.Offer(k, p.LIVE[k], i < 6) for i, k in enumerate(labels)]
        for split, combined, background in product(range(7, 20, 3), (2, 9, 17), (0, 24, 43)):
            paths = (p.Path(background, 5, 6, 7, 37, split), p.Path(6, 5, 8, 8, 4, combined))
            actual = list(p.calendars(48, 10, 8, offers, paths, image=self.world, atlas=self.bound))
            expected = []
            for count in range(7):
                for moved in combinations(labels[:6], count):
                    early = sum(p.LIVE[k] for k in moved)
                    due = sum(p.LIVE.values())-early
                    allowed = [x for x in range(9)
                               if max(early+background, early+6, 37+2+x, split+due+18-x,
                                      4+combined+due+20) <= 48]
                    if allowed:
                        expected.append((moved, (min(allowed), max(allowed))))
            self.assertEqual(actual, expected)

    def test_no_credit_and_bound_appointments_with_full_carry(self):
        # All flexible appointments are unissued. Cover all ten preps on the
        # same step as publication, or on a different step, with ONE choice.
        paths = [p.Path(7, 1, 4, t, 5, 8) for t in (4, 12)]
        for linked, flexible, cost, steps, demand in (
                (False, (1, 2, 4, 6, 11, 16), 32, (39, 47), (12, 33, 9)),
                (True, (1, 4, 11, 16), 12, (19, 47), (8, 19, 5))):
            offers = tuple(p.Offer(k, v if linked else self.gross[k], k in flexible)
                           for k, v in p.LIVE.items())
            opts = dict(image=self.world, atlas=self.bound if linked else None)
            found = list(p.calendars(48, 10, 10, iter(offers), iter(paths), **opts))
            self.assertEqual(found, [(flexible, (0, 10))])
            self.assertEqual(sum(r.cost for r in offers if r.movable), cost)
            self.assertEqual((7+cost, 33+sum(r.cost for r in offers if not r.movable)), steps)
            self.assertEqual(sum(steps)+(len(p.GROUPS) if linked else 0), 79+7)
            # One revoked window certificate or already booked appointment must fail.
            for k in flexible:
                locked = [r._replace(movable=False) if r.label == k else r for r in offers]
                self.assertEqual(list(p.calendars(48, 10, 10, locked, paths, **opts)), [])
            groups = [limits.total(self.counts[k] for k in self.gross if (k in flexible) == first)
                      for first in (True, False)]
            self.assertEqual(groups[0], demand)
            self.assertEqual(limits.total(groups), (16, 49, 14))
            for peers, busy in ((("ML", "DH"), 32), (("MH",), 51)):
                cut = limits.FUNDED._replace(other=limits.Load(busy, 0, 0))
                for group in groups:
                    self.assertTrue(limits.fits(peers, 1, group, cut))
                    cut = cut._replace(held=group.hooks, last_use=(2,)*group.causal)

    def test_unlinked_schedule_survives_spill_and_whole_generation_loss(self):
        two = ((1, 2, 4, 6, 11, 16),)
        three = ((1, 2, 11), (4, 6, 16))
        for early in (two, three):
            tail = tuple(k for k in self.gross if all(k not in w for w in early))
            windows = early + (tail,)
            self.assertEqual(Counter(k for w in windows for k in w), Counter(self.gross.keys()))
            loads = [limits.total(self.counts[k] for k in w) for w in windows]
            self.assertEqual(limits.total(loads), (16, 49, 14))
            self.assertEqual([55+v.ws1 for v in loads],
                             [67, 59] if early == two else [61, 61, 59])
            busy = limits.FUNDED._replace(other=limits.Load(55, 0, 0))
            for index, demand in enumerate(loads):
                self.assertEqual(limits.fits(("MH",), index, demand, busy),
                                 index != 0 or early == three)
                busy = busy._replace(held=busy.held + demand.hooks,
                                     last_use=busy.last_use + (10,)*demand.causal)
            # Pin exactly the same dates with or without the optional binding table.
            for atlas in (None, self.bound):
                costs = self.gross if atlas is None else {**p.LIVE, 5: 11}
                steps = [7 + sum(costs[k] for k in w) for w in windows]
                steps[-1] += 15  # coincident b4 and ten preparations
                self.assertLessEqual(max(steps), 48)
                self.assertEqual(sum(steps) + (20 if atlas else 0), 79 + 7*len(early))
                if atlas is None:
                    self.assertEqual(steps, [39, 47] if early == two else [23, 23, 47])

    def test_four_offer_layout_cannot_switch_to_unlinked_on_a_miss(self):
        chosen = {1, 4, 11, 16}
        self.assertEqual(79-sum(self.gross[i] for i in chosen), 59)
        fixed = [p.Offer(i, self.gross[i], i in chosen) for i in p.LIVE]
        for limit in (48, 56):
            self.assertEqual(list(p.calendars(limit, 10, 10, fixed, [p.Path(7, 1, 4, 4, 5, 8)],
                                              image=self.world, atlas=None)), [])

    def test_prior_slot_is_neither_free_nor_automatic(self):
        opts = dict(image=self.world, atlas=self.bound)
        paths = [p.Path(7, 1, 4, 12, 5, 8)]
        free = [p.Offer(k, v, True) for k, v in p.LIVE.items()]
        self.assertEqual(next(p.calendars(48, 10, 10, free, paths, **opts)), ((), (6, 10)))
        self.assertEqual(list(p.calendars(48, 10, 10, free, [p.Path(48, 1, 4, 4, 5, 8)], **opts)), [])
        for bad in (free[:-1], free[1:] + [free[1]], [p.Offer(1, 1, False)] + free[1:],
                    [p.Offer(1, 8, False)] + free[1:], [p.Offer(1, 3, 1)] + free[1:]):
            with self.assertRaises(ValueError):
                list(p.calendars(48, 10, 10, bad, paths, **opts))
        collapsed = p.Path(7, 4, 4, 12, 5, 8)
        self.assertEqual(list(p.calendars(48, 10, 10, free, paths+[collapsed], **opts)),
                         [((), (6, 10))])
        for blocked in (collapsed._replace(publication=4), collapsed._replace(other=41)):
            self.assertEqual(list(p.calendars(48, 10, 10, free, paths+[blocked], **opts)), [])
        with self.assertRaises(ValueError):
            next(p.calendars(48, 10, 10, free, paths + [p.Path(7, 1, 5, 4, 5, 8)], **opts))
        with self.assertRaises(ValueError):
            next(p.calendars(48, 10, 10, free, paths, image=self.world, atlas=None))

    def test_calendar_requires_common_choice_and_exact_per_probe_price(self):
        locked = [p.Offer(k, v, False) for k, v in p.LIVE.items()]
        opts = dict(image=self.world, atlas=self.bound)
        # In one continuation at most seven preparations fit at freeze.
        # The other needs at least eight to meet publication.
        paths = [p.Path(7, 1, 4, 12, 41, 6), p.Path(7, 1, 4, 12, 39, 10)]
        for path, expected in zip(paths, ((4, 7), (8, 9))):
            self.assertEqual(list(p.calendars(48, 10, 10, locked, [path], **opts)),
                             [((), expected)])
        self.assertEqual(list(p.calendars(48, 10, 10, locked, paths, **opts)), [])
        # A matching total cannot hide a transfer of charges across probes.
        swapped = [p.Offer(1, 2, True), p.Offer(2, 4, False)] + locked[2:]
        with self.assertRaises(ValueError):
            next(p.calendars(48, 10, 10, swapped, paths, **opts))
        for invalid in ([], [paths[0], None], [paths[0]._replace(after=0)]):
            with self.assertRaises(ValueError):
                next(p.calendars(48, 10, 10, locked, invalid, **opts))


if __name__ == "__main__":
    unittest.main()
