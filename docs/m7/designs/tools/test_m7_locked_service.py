"""Fixed-price adversarial load, ordered value checks and separate dated controls.

The owner ledger below is a partial projection. Only named kernels with real
oracles run. Placeholders retain costs and occurrence order, never sign-off.
"""
from collections import Counter
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_locked as model, test_m7_locked as kernel
    from . import test_m7_locked_recovery as journal, test_m7_owner_runs as owners
    from . import test_m7_regional_ecology as eco
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_locked as model
    import test_m7_locked as kernel
    import test_m7_locked_recovery as journal
    import test_m7_owner_runs as owners
    import test_m7_regional_ecology as eco

Q = eco.Q
IMAGE = journal.IMAGE
READ = journal.READER


def quote(reader=READ, tariff=kernel.PACKET, *, pre_cuts=0, fold_cuts=0, **kw):
    return model.collision(IMAGE, reader, tariff, pre_cuts=pre_cuts, fold_cuts=fold_cuts,
                           guard=int(tariff is not None), extra=0, **kw)


def rows():
    # Peak source and low destination. Both end at cover 1. Include real
    # maturation, growth and mortality. No harvest or additional route charge.
    for i, key in enumerate(kernel.KEYS):
        def pair(x):
            return (0, 0, x-x//3, x//3)
        plant = (8, 2, 4, 3, 7)[i % 5]
        yield eco.Habitat(key, tuple(pair(x*Q) for x in (plant, 4-i%3, 2, 1)),
                          cover=0 if i % 2 == 0 else 2, realm=IMAGE.realm)


def settlement(frozen, grown, permit):
    # Recheck both ends after growth, using the original pre-growth pins.
    closed, moved, stocked = eco.migrate({v.key:v for v, _, _ in grown},
                                        [(9, 128, 129, permit)], {}, (Q, 4*Q, 8*Q), frozen=frozen)
    return (tuple((i, closed[i].save()) for i in kernel.KEYS), moved, stocked,
            tuple((h.key, receipts, ceiling) for h, receipts, ceiling in grown))


class Dispatch(NamedTuple):
    occurrences: tuple
    price: int = 1
    habitats: tuple = ()  # absolute BS1 IDs serviced by this dispatch


def issued_jobs(reader, tariff, *, widths=(32, 32), breaks=((), ()), pre_cuts=0, fold_cuts=0):
    """Independent physical order. Each packet has one debit at its full price.

    Include all native reservations, even for the ten detailed habitats whose
    fold may compute the integer result in the same implementation. Only the
    order and coverage of the other native habitats are modeled here.
    """
    work, prep, fold = quote(reader, tariff, widths=widths, breaks=breaks,
                             pre_cuts=pre_cuts, fold_cuts=fold_cuts)
    items = []

    def single(name, index=0):
        items.append(Dispatch(((name, index),)))

    def native(half, name):
        offset, index, start = half * 128, 0, 0
        for boundary in (*breaks[half], 128):
            while start < boundary:
                stop = min(start + widths[half], boundary)
                items.append(Dispatch(((name, index),), 1, tuple(range(offset+start, offset+stop))))
                start = stop
                index += 1

    def detail(name, blocks):
        for block in blocks:
            items.append(Dispatch(tuple((name, i) for i in range(block.start, block.stop)),
                                  block.cost, kernel.KEYS[block.start:block.stop]))

    single("P0")
    single("freeze")
    if reader is None:
        for i in range(len(model.pressure.GROUPS)):
            single("lookup", i)
    native(0, "BS1a")
    visits = iter(owners.LOCKED)
    single(next(visits).item)
    if tariff is not None:
        single("guard")
    detail("prepare", prep)
    native(1, "BS1b")
    detail("fold", fold)
    for name in (next(visits).item, next(visits).item, "publish", "yield", "fish"):
        single(name)
    for v in visits:
        single(v.item)
    if sum(item.price for item in items) != work.total:
        raise ValueError("missing or mispriced dispatch")
    return tuple(items)


def witnesses(dispatches):
    """The recovery journal models only one-WU jobs. Never flatten a larger price."""
    dispatches = tuple(dispatches)
    if any(type(item.price) is not int or item.price != 1 for item in dispatches):
        raise ValueError("journal needs one-unit dispatches")
    return tuple(item.occurrences for item in dispatches)


class FixedService(unittest.TestCase):
    def test_all_priced_paths_keep_the_same_physical_visits(self):
        for reader, tariff, total in ((None, None, 79), (READ, None, 59),
                                      (None, kernel.PACKET, 66), (READ, kernel.PACKET, 46)):
            tasks = witnesses(issued_jobs(reader, tariff))
            self.assertTrue(journal.exact(tasks, journal.plan(tariff, reader)))
            self.assertEqual(len(tasks), total)
            self.assertEqual(tuple(v for task in tasks for v in task
                                   if v[0] not in ("lookup", "guard")), journal.scalar_order())
            if reader is None:
                self.assertEqual(tasks[2:22], tuple((("lookup", i),) for i in range(20)))
            else:
                self.assertFalse(any(k == "lookup" for task in tasks for k, _ in task))

    def test_replacement_values_and_occurrences_before_resumption(self):
        first = tuple(rows())
        source = {v.key: v for v in first}
        route = ((9, 128, 129, 5*Q),)
        pins = eco.pin_routes(source, route, True)
        scalar = tuple(eco.sweep(h, True) for h in first)
        base = issued_jobs(None, None)
        self.assertEqual(len(base), 79)
        self.assertEqual(Counter(v.probe for v in owners.LOCKED), dict(model.pressure.LIVE))
        self.assertEqual([v.route.phase for v in owners.LOCKED[:3]], ["8", "12", "12"])
        for seal, prior, approvals in ((journal.Seal(), 2, journal.APPROVED[0]),
                                        (journal.DESKTOP, 10, journal.APPROVED[1])):
            for permit in (False, True):
                held = journal.Incident(seal, reader=None, tariff=None, paid=prior, retained=2)
                self.assertFalse(held.resume())
                self.assertEqual((seal.generation[2], seal.appointment[1:]),
                                 (first[0].realm, (first[0].due, 42, 13)))
                expected = settlement(pins, scalar, permit)
                self.assertEqual(expected[1], {9: 2*Q if permit else 0})
                readers = tuple(model.Direct(IMAGE, model.canonical(IMAGE)) for _ in seal.peers)
                for reader in readers:
                    for i in range(len(model.pressure.GROUPS)):
                        self.assertEqual(reader.get(IMAGE, i), model.pressure.read(IMAGE, None, i))
                    work, prep, fold = quote(reader)
                    candidate = issued_jobs(reader, journal.TARIFF)
                    self.assertEqual(len(candidate), work.total)
                    for jobs in (base, candidate):
                        names = [job.occurrences[0][0] for job in jobs]
                        self.assertEqual([x for x in names if x in owners.REGISTRY],
                                         [v.item for v in owners.LOCKED])
                        self.assertEqual(names[:2], ["P0", "freeze"])
                        self.assertLess(names.index("four leads"), names.index("prepare"))
                        self.assertLess(names.index("prepare"), names.index("BS1b"))
                        self.assertLess(names.index("BS1b"), names.index("fold"))
                        self.assertLess(names.index("fold"), names.index("corridor"))
                        self.assertEqual(names[names.index("territory")+1:][:3],
                                         ["publish", "yield", "fish"])
                    for cut in (0, 4, 8, 10):
                        # The bloom specialization verifies the private columns.
                        # Independently preserve the route proposal on the
                        # same materialized cut, including an empty prefix.
                        ready, effects = {}, {}
                        for h in first[:cut]:
                            ready[h.key], receipts, ceiling = eco.prepare(h, True)
                            effects[h.key] = receipts, ceiling
                        saved = eco.checkpoint(source, ready, (), effects, {}, {}, proposals=pins,
                                               generation=IMAGE.generation)
                        options = dict(staged=kernel.KEYS[:cut], generation=IMAGE.generation)
                        *_, restored = eco.resume(saved, kernel.KEYS, 0, routes=route, **options)
                        with self.assertRaises(ValueError):
                            eco.resume(saved, kernel.KEYS, 0, routes=((9, 128, 130, 5*Q),), **options)
                        actual = kernel.bloom(first, (prep, fold), staged_at=cut)
                        self.assertEqual(actual, scalar)
                        self.assertEqual(settlement(restored, actual, permit), expected)
                self.assertTrue(held.resume(switch=journal.Switch(approvals, readers)))
                self.assertTrue(journal.exact(tuple(r[-1] for r in held.private), witnesses(candidate)))
                self.assertEqual((held.spent, held.installed.calendar), (prior+46, (100, 13)))
                self.assertEqual(held.installed.witnesses, journal.scalar_order())

    def test_width_and_run_boundaries(self):
        fits = {48: [], 56: []}
        for width in range(1, 129):
            actual = quote(widths=(width, width))[0].total
            self.assertEqual(actual, 38+2*len(range(0, 128, width)))
            for cap, widths in fits.items():
                if actual <= cap:
                    widths.append(width)
        self.assertEqual([min(v) for v in fits.values()], [26, 15])
        self.assertEqual(model.background((32, 32)), (5, 7))
        self.assertEqual(quote(breaks=((1,), (1,)))[0].total, 48)
        self.assertEqual(quote(breaks=((1, 2), (1,)))[0].total, 49)
        for width, cuts in (((0, 32), ((), ())), ((True, 1), ((), ())),
                            ((32, 32), ((2, 1), ())), ((32, 32), ((128,), ())),
                            ((32, 32), ((33, 33), ())), ((32, 32), ((), (False,)))):
            with self.assertRaises(ValueError):
                quote(widths=width, breaks=cuts)
        a = model.Path("A", kernel.PACKET, 1, 0, 0, 0, 0)
        b = a._replace(target="B", widths=(24, 24))
        self.assertIsNone(model.common(IMAGE, READ, "MC", ("A", "B"), (a, b)))
        self.assertEqual(model.common(IMAGE, READ, "DA", ("A", "B"), (a, b))[2],
                         {"A":50, "B":50})
        # Only an independently known target can use its own native widths.
        self.assertEqual(model.common(IMAGE, READ, "DA", ("A", "B"), (a, b),
                                      native_known=True)[2],
                         {"A":46, "B":50})
        # Either branch fits alone at 48. Both halves must cover the union
        # of stops when no observation separates the paths before dispatch.
        paths = (a._replace(breaks=((1,), (1,))),
                 a._replace(target="B", breaks=((2,), (2,))))
        for path in paths:
            self.assertEqual(len(issued_jobs(READ, kernel.PACKET, breaks=path.breaks)), 48)
        shared = issued_jobs(READ, kernel.PACKET, breaks=((1, 2), (1, 2)))
        self.assertEqual(len(shared), 50)
        self.assertIsNone(model.common(IMAGE, READ, "MC", ("A", "B"), paths))
        self.assertEqual(model.common(IMAGE, READ, "DA", ("A", "B"), paths)[2],
                         {"A":50, "B":50})

    def test_native_coverage_and_mixed_packet_prices(self):
        tariff = model.Tariff((1, 1, 2, 2), (1, 1, 2, 2))
        jobs = issued_jobs(READ, tariff)
        self.assertEqual((len(jobs), sum(job.price for job in jobs)), (46, 50))
        with self.assertRaisesRegex(ValueError, "one-unit"):
            witnesses(jobs)
        for width in range(1, 129):
            # Price asymmetric capacities even at the single-row extremes.
            widths = (width, 129-width)
            cuts = ((1, 2, 127), (9, 10, 11, 12, 71))
            jobs = issued_jobs(READ, tariff, widths=widths, breaks=cuts,
                               pre_cuts=3, fold_cuts=4)
            for name, first, n, cap, stops in (
                    ("BS1a", 0, 128, widths[0], cuts[0]),
                    ("BS1b", 128, 128, widths[1], cuts[1]),
                    ("prepare", 128, 10, 4, (1, 2)),
                    ("fold", 128, 10, 4, (3,))):
                batches = [j.habitats for j in jobs if j.occurrences[0][0] == name]
                self.assertTrue(all(0 < len(batch) <= cap for batch in batches))
                self.assertEqual([i for batch in batches for i in batch], list(range(first, first+n)))
                self.assertTrue(set(stops) <= {batch[-1]-first+1 for batch in batches})

    def test_retained_dispatches_preserve_clinic_and_freight_order(self):
        # A retained prefix saves repeat work only on this exact implementation.
        # Replaying the projected owner log below is an offline equality check.
        jobs = issued_jobs(READ, journal.TARIFF)
        tasks = witnesses(jobs)
        names = [task[0][0] for task in tasks]
        for marker in ("Ben", "freight", "care", "site"):
            cut = names.index(marker)
            held = journal.Incident(paid=2)
            self.assertFalse(held.resume(stop=cut))
            prior = held.private
            self.assertTrue(journal.exact(tuple(r[-1] for r in prior), tasks[:cut]))
            # Swapping the competing bidders or replacing freight with a
            # second inquiry preserves cardinality but changes the promise.
            for left, right in (("Ada", "Ben"), ("four leads", "freight")):
                wrong = list(tasks)
                a, b = names.index(left), names.index(right)
                if right == "Ben":
                    wrong[a], wrong[b] = wrong[b], wrong[a]
                else:
                    wrong[b] = wrong[a]
                held.tasks = tuple(wrong)
                self.assertFalse(held.resume())
                self.assertEqual((held.spent, held.private, held.installed), (2+cut, prior, None))
            held.tasks = tasks
            self.assertEqual(held.drain(), ())
            self.assertTrue(held.resume())
            self.assertEqual((held.spent, held.private[:cut]), (48, prior))
            for withdrawn in ((), ("Ada",), ("Ben",), ("Ada", "Ben")):
                live = [owners.REGISTRY[name] for name, _ in held.installed.witnesses
                        if name in owners.REGISTRY]
                trace = owners.trace(((v,) for v in live), withdrawn)
                self.assertEqual(trace, owners.trace(((v,) for v in owners.LOCKED), withdrawn))
                patients, offer = next(r for v, r, *_ in trace if v.item == "care")
                eligible = tuple(b for b in ("Ada", "Ben") if b not in withdrawn)
                self.assertEqual(patients, eligible[:1])
                self.assertEqual(offer.buyer if offer else None, "Ben" if not withdrawn else None)
                _, _, clinic, grain, *_ = trace[-1]
                self.assertEqual((clinic.earnings, clinic.dressings), (3 if eligible else 0, 1))
                self.assertEqual((grain.source, grain.stock), (4, (2, 0)))

    def test_recovered_offer_needs_its_own_consent_and_remaining_credits(self):
        # Compare the approved incident with a separately priced continuation.
        # The journal itself neither authorizes nor installs the extra sale.
        for paid in (0, 1, 2):
            hold = journal.Incident(paid=paid)
            self.assertFalse(hold.resume(stop=hold.tasks.index((("care", 0),))))
            self.assertTrue(hold.resume())
            live = tuple(owners.REGISTRY[name] for name, _ in hold.installed.witnesses
                         if name in owners.REGISTRY)
            state = owners.primary(owners.chunks(live, 0))
            self.assertIsNotNone(state.offer)
            funded = owners.fits(journal.LOAD, "ML", hold.spent, (), extra_wu=(1, 1))
            self.assertEqual(funded, paid == 0)
            self.assertEqual(owners.ordinary(state, None, assessed="Ben", funded=funded),
                             (state, None))
            result, receipt = owners.ordinary(state, state.offer, assessed="Ben", funded=funded)
            self.assertEqual(receipt is not None, funded)
            self.assertEqual((result.clinic.earnings, result.clinic.dressings, len(result.recovering)),
                             (7, 0, 2) if funded else (3, 1, 1))
            self.assertEqual(hold.spent, 46 + paid)

    def test_disjoint_owner_opportunity_preserves_visits(self):
        # A further sensitivity only, never part of the prior approvals.
        # Match this incident's crossing, roster realm and generation.
        def bind(v):
            return v._replace(route=v.route._replace(
                realm=IMAGE.realm, step=journal.DUE, generation=IMAGE.generation,
                instant=(100, 0, 1)))
        visits = tuple(map(bind, owners.LOCKED))
        full = owners.chunks(visits, owners.ALL)
        self.assertEqual((len(visits), len(full)), (26, 18))
        self.assertEqual([v for group in full for v in group], list(visits))
        for withdrawn in ((), ("Ada", "seam")):
            self.assertEqual(owners.trace(full, withdrawn),
                             owners.trace(((v,) for v in visits), withdrawn))
        # Rebuild the entire price from disjoint jobs. Leave both census
        # passes untouched and retain the LC15 checks inside the visit list.
        for widths, minimum, maximum in ((32, 38, 46), (24, 42, 50), (16, 46, 54), (12, 52, 60)):
            work = quote(widths=(widths, widths))[0]
            fixed = work.background + work.yield_update + work.guard + work.prepare + work.fold
            self.assertEqual((fixed+len(full), fixed+len(visits)), (minimum, maximum))
            self.assertEqual(work.total, maximum)
        # Every break in the owner runs and every pair of census masks.
        counts = Counter(len(owners.chunks(visits, mask)) for mask in range(owners.ALL+1))
        self.assertEqual((min(counts), max(counts)), (18, 26))
        for prices, expected in (((1, 1, 1, 1), (261144, 262144)),
                                 ((1, None, None, 1), (70892, 262144)),
                                 ((1, 1, 2, 2), (257852, 262144))):
            cost = Counter(model.partition(prices, m)[0] for m in range(512))
            best = 12 + 1 + 1 + min(counts)
            self.assertEqual(tuple(sum(cx*cy for x,cx in cost.items() for y,cy in cost.items()
                                       if best+x+y <= cap) for cap in (48, 56)), expected)
        # Joining every compatible owner still cannot pay for cold lookup.
        self.assertEqual(quote(None)[0].total - len(visits) + len(full), 58)

    def test_macro_wheel_and_calendar_are_different_domains(self):
        for cycle in (16, 32):
            self.assertEqual([i % cycle for i in (36, 40, 44)], [4, 8, 12])
            self.assertEqual(journal.DUE % cycle, 10)
        # This is a separately authored control, not a way to rebook step 42.
        t = 99*60+51
        self.assertEqual([divmod(t + i - 35, 60) for i in (36, 40, 44)],
                         [(99, 52), (99, 56), (100, 0)])
        for reader, tariff, early, expected in (
                (None, None, False, (5, 3, 71)), (READ, None, False, (5, 1, 53)),
                (READ, None, True, (15, 1, 43)), (READ, kernel.PACKET, False, (5, 1, 40))):
            work = quote(reader, tariff)[0]
            # Only the lead inquiry and its two lookups are due at 40.
            before = 5 + (work.prepare if early else 0)
            inquiry = 1 + (2 if reader is None else 0)
            publish = (7 + work.live-1 + work.lookups-(inquiry-1) + work.guard +
                       (0 if early else work.prepare) + work.fold + work.yield_update)
            self.assertEqual((before, inquiry, publish), expected)
            self.assertEqual(sum(expected), work.total)

    def test_additional_load_is_not_absorbed_by_the_packet(self):
        clause = journal.LOAD
        for count in (1, 2, 8):
            cut = journal.limits.FUNDED._replace(other=journal.limits.Load(0, 0, count))
            for seal in (journal.Seal(), journal.DESKTOP):
                self.assertFalse(journal.Incident(seal, service=cut).resume())
        self.assertEqual(clause.hooks, 14)
        other = [(365*flow+59)//60 for flow in (1, 6, 30)]
        self.assertEqual([quote()[0].total + n for n in other], [53, 83, 229])
        # Disjoint, aligned full writes. The actual stripe union decides.
        full = (4096, 1024, 1024, 640, clause.causal*8, clause.hooks*32, clause.hooks*128)
        stripes = sum((size+511)//512 for size in full)
        self.assertEqual((stripes, 16+stripes*518-10240), (20, 136))


if __name__ == "__main__":
    unittest.main()
