"""Scalar dated control only. The accepted step-42 incident cannot use these dates.

At 1x, step 35 ends at local 99 + 51/60. The bloom closes step 44.
All 20 locator jobs have a real earlier charge. Only frozen preparations
can cross from step 36. A loss mask discards named private preparations
before growth, with the immutable opening still pinned. It grants no edit
to that opening. Last-minute changes after growth need another quote.
"""
from collections import Counter
from dataclasses import fields, replace
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_locked_service as service, test_m7_native_fold as native
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_locked_service as service
    import test_m7_native_fold as native


eco, owners, model = service.eco, service.owners, service.model
KEYS = service.kernel.KEYS
DATES = (35, 36, 40, 44)
j, p = service.journal, model.pressure
IDENTITY = model.pin(service.IMAGE)[1:6]
REQUESTS = p.GROUPS
WORDS = tuple(service.READ.get(service.IMAGE, i) for i in range(len(REQUESTS)))
ORDER = j.scalar_order()
ROSTER = j.OWNER_TEMPLATES
RECIPE = native.Q, native.RATES, native.MATRIX, native.ROUTE, eco.Q, eco.CAP, eco.ZERO
CAPS = tuple(map(native.capacities, range(256)))
MASS = tuple(map(native.ordinary, range(256)))


@p._issued_reader
class ScalarLease:
    """Cold validation only. Discard the scratch index and retain the source pin."""
    __slots__ = ("__weakref__",)

    @staticmethod
    def _build(image):
        if not j.exact(model.pin(image)[1:6], IDENTITY) or not j.exact(p.GROUPS, REQUESTS):
            raise ValueError("wrong scalar generation")
        directory = p._build(image)
        for i, word in enumerate(WORDS):
            _, _, start, size = p.ENTRY.unpack_from(directory, p.HEADER.size+i*p.ENTRY.size)
            if not j.exact(image.data[start:start+size], word):
                raise ValueError("different scalar definition")


def current(pin):
    p._check_pin(service.IMAGE, pin)
    if (not j.current_contract() or not j.exact(pin[1:6], IDENTITY)
            or not j.exact((DATES, KEYS, service.kernel.KEYS, p.GROUPS),
                           ((35, 36, 40, 44), tuple(range(128, 138)), tuple(range(128, 138)), REQUESTS))
            or not j.exact((native.Q, native.RATES, native.MATRIX, native.ROUTE, eco.Q, eco.CAP, eco.ZERO),
                           RECIPE)
            or not j.current_owners()):
        raise ValueError("changed dated source, owner or growth recipe")


def definition(image, index, reader):
    """One actual typed search on the prevalidated source in either trial."""
    key = REQUESTS[index]
    owner, ordinal, start, size = p._descriptor(image, key)
    payload = image.data[start:start+size]
    if (not j.exact((owner, ordinal, payload), (key[0], index, WORDS[index]))
            or (type(reader) is model.Direct and not j.exact(reader.get(image, index), payload))):
        raise ValueError("wrong definition")
    return index, key, payload


class Branch(NamedTuple):
    lost: int = 0
    care: bool = False  # fresh ordinary approval after the contested sale
    permit: bool = False  # final route verdict, independent of growth
    other: tuple = (0, 0, 0, 0)  # disjoint service on these same steps


def demand(early, branch, background):
    """Use only the established one-row prices. No packet or owner joins."""
    a, b = background
    lost = bin(branch.lost & ((1 << early) - 1)).count("1")
    # 26 owner visits split 1 + 25. Yield follows the ten folds.
    due = (20, a + early, 1, b + 25 + 1 + 10 + (10 - early) + lost + 2 * branch.care)
    return tuple(model.integer(x+y) for x, y in zip(due, branch.other))


def solve(branches, *, widths=(32, 32), breaks=((), ()), profile="MC"):
    """Smallest common prefix feasible across the complete supplied coverage."""
    background = model.background(widths, breaks)
    cases = tuple(branches)
    if not cases or type(profile) is not str or profile not in ("MC", "DA"):
        raise ValueError("missing coverage or profile")
    for c in cases:
        if (type(c) is not Branch or len(c) != len(Branch._fields)
                or type(c.care) is not bool or type(c.permit) is not bool
                or type(c.other) is not tuple or len(c.other) != 4):
            raise ValueError("invalid branch")
        model.integer(c.lost, 0, 1023)
        for x in c.other:
            model.integer(x)
    cap = 48 if profile == "MC" else 56
    for n in range(11):
        peak = tuple(map(max, zip(*(demand(n, c, background) for c in cases))))
        if max(peak) <= cap:
            return n, peak
    return None


def signed_jobs(*, widths=(32, 32), breaks=((), ())):
    """Derive the scalar injection from independent comparison occurrences."""
    for name, i in ORDER:
        if name in ("BS1a", "BS1b"):
            if i:
                continue
            half = int(name == "BS1b")
            stops = (0, *breaks[half], 128)
            rows = tuple(range(128*half, 128*(half+1)))
            number = 0
            for a, b in zip(stops, stops[1:]):
                for start in range(a, b, widths[half]):
                    yield service.Dispatch(((name, number),), 1, rows[start:min(start+widths[half], b)])
                    number += 1
        else:
            keys = (KEYS[i],) if name in ("prepare", "fold") else ()
            yield service.Dispatch(((name, i),), 1, keys)
            if name == "freeze":
                for k in range(20):
                    yield service.Dispatch((("lookup", k),))


def dated_jobs(early, branch, **native_limits):
    """Reconstruct every disjoint dispatch directly from the scalar injection."""
    days = {step: [] for step in DATES}
    issued = service.issued_jobs(None, None, **native_limits)
    if not j.exact(issued, tuple(signed_jobs(**native_limits))):
        raise ValueError("mispriced dated dispatch or changed occurrence")
    for job in issued:
        (name, i), = job.occurrences
        if name == "lookup":
            day = 35
        elif name in ("freeze", "BS1a"):
            day = 36
        elif name == "four leads":
            day = 40
        elif name == "prepare" and i < early:
            days[36].append(job)
            if not branch.lost >> i & 1:
                continue
            day = 44
        else:
            day = 44
        days[day].append(job)
        if name == "care" and branch.care:
            days[44].extend(service.Dispatch(((item, 0),)) for item in ("SL3 sale", "SL5 treatment"))
    return days


def approved_dates(early, branch, **native_limits):
    jobs = tuple(signed_jobs(**native_limits))
    def select(*names):
        return tuple(job for job in jobs if job.occurrences[0][0] in names)

    prep = select("prepare")
    remaining = tuple(job for i, job in enumerate(prep) if i >= early or branch.lost >> i & 1)
    tail = jobs[jobs.index(select("corridor")[0]):]
    if branch.care:
        after = tail.index(select("care")[0])+1
        care = tuple(service.Dispatch(((item, 0),)) for item in ("SL3 sale", "SL5 treatment"))
        tail = tail[:after]+care+tail[after:]
    return (select("lookup"), select("freeze", "BS1a")+prep[:early], select("four leads"),
            select("P0")+remaining+select("BS1b", "fold")+tail)


def bind(name, day):
    v = owners.REGISTRY[name]
    image = service.IMAGE
    instant = (99, 14, 15) if day == 40 else (100, 0, 1)
    return v._replace(route=v.route._replace(step=day, instant=instant, world=image.world,
                                            realm=image.realm, generation=image.generation))


def clinic_state(value):
    """Preserve the class and typed fields of every nested bid and receipt."""
    if isinstance(value, tuple):
        return type(value), tuple(map(clinic_state, value))
    if type(value) in (owners.services.Clinic, owners.services.Ticket, owners.services.Scope,
                       owners.services.Cost, owners.services.Receipt):
        return type(value), tuple(clinic_state(getattr(value, f.name)) for f in fields(value))
    if type(value) not in (int, bool, str, bytes, type(None)):
        raise ValueError("unknown clinic evidence")
    return value


def controls():
    """Immutable offline reference only. No scalar redispatch on the live path."""
    source = {h.key: h for h in service.rows()}
    opening = tuple((k, h.save()) for k, h in source.items())
    pins = eco.pin_routes(source, native.ROUTE, True)
    prepared = tuple(eco.prepare(h, True)[0].save() for h in source.values())
    grown = tuple(eco.sweep(h, True) for h in source.values())
    settlements = []
    for permit in (False, True):
        saved, moved, stocked, evidence = service.settlement(pins, grown, permit)
        settlements.append((saved, tuple(moved.items()), tuple(stocked.items()), evidence))
    ordinary = tuple((k, tuple(map(sum, eco.trophic(tuple((0, 0, v, 0) for v in MASS[k]),
                                                    native.RATES, CAPS[k], native.MATRIX))))
                     for k in range(256) if k not in KEYS)
    visits = tuple(bind(v.item, 40 if i == 0 else 44) for i, v in enumerate(ROSTER))
    first = owners.primary(((v,) for v in visits))
    both, _ = owners.ordinary(first, first.offer, assessed="Ben", funded=True)
    return (opening, pins, prepared, tuple(settlements), ordinary, visits,
            (clinic_state(first), clinic_state(both)))


OPENING, PINS, PREPARED, SETTLEMENTS, ORDINARY, VISITS, CLINICS = controls()


def run(early, branches, branch, *, profile="MC", reader=service.READ, cut=service.journal.limits.FUNDED,
        **native_limits):
    """Projection of one admitted branch. Hold the published rows through the fold.

    Direct source comparisons and trace collection are offline diagnostics.
    Assumes exclusive private banks, a live source and no suspension costs.
    """
    model.integer(early, 0, len(KEYS))
    branches = tuple(branches)
    plan = solve(branches, profile=profile, **native_limits)
    if not plan or plan[0] != early or not any(service.journal.exact(branch, b) for b in branches):
        raise ValueError("unfunded continuation")
    if type(reader) not in (model.Direct, ScalarLease):
        raise ValueError("missing or invalid lookup lease")
    pin = model.pin(service.IMAGE)
    current(pin)
    if type(reader) is ScalarLease:
        p._check_pin(service.IMAGE, ScalarLease._receipt(reader))
    # Conservative independent check. Reserve the entire service envelope
    # on each involved step. This fixture adds no new successor hook.
    peers = ("ML",) if profile == "MC" else ("DL",)
    if not all(service.journal.limits.fits(peers, t, service.journal.LOAD, cut) for t in DATES):
        raise ValueError("unfunded owner service")
    days = dated_jobs(early, branch, **native_limits)
    background = model.background(native_limits.get("widths", (32, 32)),
                                  native_limits.get("breaks", ((), ())))
    if (type(days) is not dict or not j.exact(tuple(days), DATES)
            or any(type(days[t]) is not list for t in DATES)
            or not j.exact(tuple(tuple(days[t]) for t in DATES),
                           approved_dates(early, branch, **native_limits))
            or tuple(len(days[t])+n for t, n in zip(DATES, branch.other)) != demand(early, branch, background)):
        raise ValueError("mispriced dated dispatch")
    # Freeze the exact approved days before the first observable callback.
    dates = tuple(tuple(days[t]) for t in DATES)
    if type(reader) is model.Direct:
        reader.check(service.IMAGE)
        if not j.exact(model.Direct._receipt(reader)[-1], j.CONTENT):
            raise ValueError("wrong approved content")
    rows = tuple(service.rows())
    if not j.exact(tuple((h.key, h.save()) for h in rows), OPENING):
        raise ValueError("wrong opening")
    opening = {h.key: h for h in rows}
    staged, grown, effects, ceilings, ordinary = {}, {}, {}, {}, {}
    resolved = []
    visits, owner_visits, prep = [], [], []
    for day, jobs in zip(DATES, dates):
        # Check this date's immutable receipt even on dates with no lookup jobs.
        current(pin)
        if type(reader) is model.Direct:
            reader._payload(service.IMAGE)
        if day == 44:
            # The clinic's twelve-step opening starts on this gameplay step.
            clinic = owners.clinic_for(((bind(k, day),) for k in ("Ada", "Ben", "care")))
            bids = {k: clinic.quote(k, 1, index, "healing") for index, k in enumerate(("Ada", "Ben"))}
        for job in jobs:
            (name, i), = job.occurrences
            if name == "lookup":
                p._check_pin(service.IMAGE, pin)
                resolved.append(definition(service.IMAGE, i, reader))
            elif name == "freeze":
                pins = eco.pin_routes(opening, native.ROUTE, True)
                if not j.exact(pins, PINS):
                    raise ValueError("changed route")
            elif name == "prepare":
                key, = job.habitats
                h, effects[key], ceilings[key] = eco.prepare(opening[key], True)
                staged[key] = h.save()
                if not j.exact(staged[key], PREPARED[i]):
                    raise ValueError("changed preparation")
                prep.append((day, key))
            elif name in ("BS1a", "BS1b"):
                for key in job.habitats:
                    visits.append((day, key))
                    if key in opening:
                        # D28 owns growth, even when the first slice was early.
                        row = eco.restore(key, *staged[key], clock=(1, 200))
                        grown[key] = eco.finish(row, True)
                    else:
                        x, caps = native.ordinary(key), native.capacities(key)
                        if not j.exact((x, caps), (MASS[key], CAPS[key])):
                            raise ValueError("wrong growth inputs")
                        ordinary[key] = tuple(eco.step(x[j], native.RATES[j],
                                                     caps[j], native.MATRIX[j], x)
                                              for j in range(4))
            elif name == "fold":
                key, = job.habitats
                grown[key].save()  # materialize and validate the canonical partition
            elif name == "P0":
                # The retained proof can survive or be vetoed without a
                # replacement route. Discard affected private rows before
                # consuming any of them, without refunding step 36.
                verdict = branch.permit
                for i, key in enumerate(KEYS[:early]):
                    if branch.lost >> i & 1:
                        del staged[key], effects[key], ceilings[key]
            elif name == "publish":
                closed, moved, paid = eco.migrate(grown, [(9, 128, 129, verdict)], {},
                                                  (eco.Q, 4*eco.Q, eco.CAP), frozen=pins)
                current(pin)
            elif name in ("Ada", "Ben"):
                clinic, _ = clinic.fill(bids[name])
            elif name == "care":
                offer = clinic.quote("Ben", 2, bids["Ben"].slot, "ordinary care")
                state = owners.CareCut(clinic, offer, tuple(r.ticket for r in clinic.history))
            elif name == "SL3 sale":
                approval = state.offer
            elif name == "SL5 treatment":
                state, _ = owners.ordinary(state, approval, assessed="Ben", funded=True)
            if name in owners.REGISTRY:
                owner_visits.append(bind(name, day))
        current(pin)
        if (not j.exact(tuple((k, row.save()) for k, row in opening.items()), OPENING)
                or not j.exact(tuple(resolved), tuple((i, key, WORDS[i]) for i, key in enumerate(REQUESTS)))):
            raise ValueError("changed opening or definition receipt")
        if day == 36:
            if grown:
                raise ValueError("early growth")
            early_rows = staged.copy()
    settlement = (tuple((key, h.save()) for key, h in closed.items()),
                  tuple(moved.items()), tuple(paid.items()),
                  tuple((key, effects[key], ceilings[key]) for key in KEYS))
    if (not j.exact(tuple(visits), tuple((36 if k < 128 else 44, k) for k in range(256)))
            or not j.exact(tuple(ordinary.items()), ORDINARY)
            or not j.exact(settlement, SETTLEMENTS[branch.permit])
            or not j.exact(tuple(owner_visits), VISITS)
            or not j.exact(clinic_state(state), CLINICS[branch.care])):
        raise ValueError("different dated result")
    current(pin)
    return (visits, prep, early_rows, ordinary, closed, moved, paid, ceilings, owner_visits, state)


class DatedLedger(unittest.TestCase):
    def test_separate_scalar_lease_keeps_every_search_without_a_live_index(self):
        case = Branch(care=True, permit=True)
        baseline = run(7, (case,), case)
        self.assertEqual((len(WORDS), sum(map(len, WORDS))), (20, 332))
        for shift in range(20):
            source = replace(j.fixture(shift), realm=7)
            with patch.object(service, "IMAGE", source):
                direct = model.Direct(source, model.canonical(source))
                self.assertEqual(run(7, (case,), case, reader=direct), baseline)
                with patch.object(model.Direct, "get", side_effect=AssertionError("ORD1")), \
                        patch.object(p, "read", side_effect=AssertionError("live index")), \
                        patch.object(p, "_descriptor", wraps=p._descriptor) as walks, \
                        patch.object(p, "_entry", wraps=p._entry) as checks:
                    scalar = ScalarLease(source)
                    self.assertIsNone(ScalarLease._receipt(scalar)[-1])
                    self.assertEqual(run(7, (case,), case, reader=scalar), baseline)
                # One cold scalar validation, one independent full quote, twenty searches.
                self.assertEqual(checks.call_count, 60)
                self.assertEqual(tuple(c.args[1] for c in walks.call_args_list), REQUESTS)

    def test_equal_prices_do_not_replace_order_coverage_or_visitor_identity(self):
        case = Branch(care=True)
        jobs = service.issued_jobs(None, None)
        index = {job.occurrences[0]: i for i, job in enumerate(jobs)}
        for item, other in ((("lookup", 19), ("lookup", 0)), (("BS1a", 1), ("BS1a", 0)),
                            (("fold", 9), ("fold", 0)), (("site", 0), ("crew", 0)),
                            (("yield", 0), ("fish", 0)), (("Ben", 0), ("Ada", 0))):
            wrong = list(jobs)
            wrong[index[item]] = jobs[index[other]]
            with patch.object(service, "issued_jobs", return_value=tuple(wrong)):
                self.assertRaisesRegex(ValueError, "mispriced dated", run, 7, [case], case)
        days = dated_jobs(7, case)
        days[44][-2:] = days[44][-2:][::-1]
        with patch.object(sys.modules[__name__], "dated_jobs", return_value=days):
            self.assertRaisesRegex(ValueError, "mispriced dated", run, 7, [case], case)
        with patch.dict(owners.REGISTRY, {"site": owners.REGISTRY["crew"]}):
            self.assertRaises(ValueError, run, 7, [case], case)

    def test_activation_is_pinned_through_the_last_private_cut(self):
        case = Branch()
        for edit in (dict(world=2), dict(realm=8), dict(generation=4), dict(epoch=8),
                     dict(root=b"x"*32), dict(data=b"\x01"+service.IMAGE.data[1:])):
            source = replace(service.IMAGE, **edit)
            self.assertRaises(ValueError, ScalarLease, source)
            with patch.object(service, "IMAGE", source):
                direct = model.Direct(source, model.canonical(source))
                self.assertRaises(ValueError, run, 5, [case], case, reader=direct)
        migrate = eco.migrate
        for scalar in (False, True):
            source = replace(service.IMAGE)
            reader = ScalarLease(source) if scalar else model.Direct(source, j.CONTENT)

            def remap(*args, **kwargs):
                source.__init__(**vars(replace(source, data=memoryview(source.data).tobytes())))
                return migrate(*args, **kwargs)

            with patch.object(service, "IMAGE", source), patch.object(eco, "migrate", remap):
                self.assertRaisesRegex(ValueError, "reader lease", run, 5, [case], case, reader=reader)

    def test_material_projection_and_even_inactive_coefficients_are_pinned(self):
        case = Branch(care=True)
        for edit in (dict(RATES=(0,)*4), dict(MATRIX=eco.ZERO), dict(capacities=lambda k: (0,)*4),
                     dict(ordinary=lambda k: MASS[1])):
            with patch.multiple(native, **edit):
                self.assertRaises(ValueError, run, 7, (case,), case)
        with patch.object(owners, "ordinary", lambda state, *a, **kw: (state, None)):
            self.assertRaisesRegex(ValueError, "dated result", run, 7, (case,), case)
        migrate = eco.migrate
        with patch.object(eco, "migrate", lambda *a, **kw: (migrate(*a, **kw)[0], {9: False}, {})):
            self.assertRaisesRegex(ValueError, "dated result", run, 7, (case,), case)

    def test_one_cold_comparison_and_a_lease_check_at_every_date(self):
        case = Branch()
        with patch.object(model, "canonical", wraps=model.canonical) as cold:
            run(5, (case,), case)
        self.assertEqual(cold.call_count, 1)
        original = model.Direct._payload
        # Initial approval, four dates, plus 20 reads just after the first date's guard.
        for late, remap in product((2, 23, 24, 25), (False, True)):
            source = replace(service.IMAGE)
            local = model.Direct(source, model.canonical(source))
            count = 0

            def check(reader, image):
                nonlocal count
                count += 1
                if count == late:
                    if not remap:
                        raise ValueError("retired lease")
                    # Equal bytes with a different backing invalidate this lease.
                    image.__init__(**vars(replace(image, data=memoryview(image.data).tobytes())))
                return original(reader, image)

            with patch.object(service, "IMAGE", source), patch.object(model.Direct, "_payload", check):
                message = "reader lease changed" if remap else "retired lease"
                with self.assertRaisesRegex(ValueError, message):
                    run(5, (case,), case, reader=local)
                self.assertEqual(count, late)

    def test_reconcile_each_issued_price_before_first_appointment(self):
        jobs = service.issued_jobs(None, None)
        case = Branch()
        for bad in (jobs[:-1], jobs + jobs[-1:], (jobs[0]._replace(price=True), *jobs[1:]),
                    (jobs[0]._replace(price=0), jobs[1]._replace(price=2), *jobs[2:])):
            with patch.object(service, "issued_jobs", return_value=bad):
                with self.assertRaisesRegex(ValueError, "mispriced dated"):
                    run(5, (case,), case)

    def test_dates_and_unmoved_negative_controls(self):
        self.assertEqual([divmod(99*60+51+t-35, 60) for t in DATES],
                         [(99, 51), (99, 52), (99, 56), (100, 0)])
        for wheel in (16, 32):
            self.assertEqual([t % wheel for t in DATES[1:]], [4, 8, 12])
            self.assertEqual(42 % wheel, 10)
        for reader, needed in ((None, 79), (service.READ, 59)):
            self.assertEqual(service.quote(reader, None)[0].total, needed)
            self.assertGreater(needed, 56)
        self.assertEqual(solve([Branch()]), (5, (20, 10, 1, 48)))
        self.assertEqual(solve([Branch()], profile="DA"), (0, (20, 5, 1, 53)))
        self.assertIsNone(solve([Branch(other=(29, 0, 0, 0))]))
        self.assertIsNone(solve([Branch(other=(0, 0, 48, 0))]))
        # Each path alone fits. No common prefix can both fit at 36
        # and keep the promise on the other continuation at 44.
        branches = (Branch(other=(0, 38, 0, 0)), Branch(care=True))
        self.assertEqual([solve([b])[0] for b in branches], [5, 7])
        self.assertIsNone(solve(branches))

    def test_minimum_prefix_conserves_the_scalar_dispatches(self):
        original = Counter(service.issued_jobs(None, None))
        for care, early in ((False, 5), (True, 7)):
            cases = tuple(Branch(care=care, permit=p) for p in (False, True))
            expected = original.copy()
            if care:
                expected.update(service.Dispatch(((s, 0),)) for s in ("SL3 sale", "SL5 treatment"))
            for case in cases:
                days = dated_jobs(early, case)
                self.assertEqual(Counter(j for day in days.values() for j in day), expected)
                self.assertEqual(tuple(map(len, days.values())), (20, 5 + early, 1, 48))
                result = run(early, cases, case)
                self.assertEqual(result[1], [(36 if i < early else 44, k) for i, k in enumerate(KEYS)])
                self.assertEqual(tuple(result[2]), KEYS[:early])
                self.assertEqual(result[5], {9: 2 * eco.Q if case.permit else 0})

    def test_desktop_needs_no_staging_and_keeps_its_own_service_limit(self):
        case = Branch()
        limits = service.journal.limits
        busy = limits.FUNDED._replace(other=limits.Load(80, 207, 0))
        desktop = run(0, [case], case, profile="DA", cut=busy)
        mobile = run(5, [case], case)
        self.assertEqual(desktop[2], {})
        self.assertEqual(desktop[3:], mobile[3:])
        with self.assertRaisesRegex(ValueError, "owner service"):
            run(5, [case], case, profile="MC", cut=busy)

    def test_every_lost_subset_with_and_without_the_second_treatment(self):
        # Independent inverse. Select the fifth (or seventh) surviving
        # prepared key in stable order. Losing a later unprepared key is free.
        for care, lost in product((False, True), range(1024)):
            positions = [i+1 for i in range(10) if not lost >> i & 1]
            needed = 7 if care else 5
            expected = positions[needed-1] if len(positions) >= needed else None
            got = solve([Branch(lost, care, permit) for permit in (True, False)])
            self.assertEqual(got and got[0], expected)
        for care, limit in ((False, 5), (True, 3)):
            cases = [Branch(m, care) for m in range(1024) if bin(m).count("1") <= limit]
            self.assertEqual(solve(cases), (10, (20, 15, 1, 48)))
            self.assertIsNone(solve(cases + [Branch((1 << (limit+1))-1, care)]))

    def test_partial_rebuild_closure_and_hard_dispatch_cuts(self):
        # One compulsory cut per half. Two interrupted early rows can
        # still be rebuilt alongside both treatments. A third fails MC.
        limits = dict(breaks=((1,), (1,)))
        cases = [Branch(m, care, permit) for m, care, permit in
                 product((0, 0b101, 0b1000000001), (True, False), (True, False))]
        early, peak = solve(cases, **limits)
        self.assertEqual((early, peak), (10, (20, 16, 1, 48)))
        self.assertIsNone(solve(cases + [Branch(7, True)], **limits))
        source = {h.key: h for h in service.rows()}
        for case in cases:
            days = dated_jobs(early, case, **limits)
            self.assertEqual(tuple(sum(j.price for j in day) for day in days.values()),
                             demand(early, case, model.background((32, 32), **limits)))
            visits, prepared, staged, ordinary, closed, moved, paid, caps, live, clinic = run(
                early, cases, case, **limits)
            self.assertEqual(visits, [(36 if k < 128 else 44, k) for k in range(256)])
            self.assertEqual(set(ordinary), set(range(256)) - set(KEYS))
            self.assertEqual(staged, {k: eco.prepare(h, True)[0].save() for k, h in source.items()})
            self.assertEqual(prepared, [(36, k) for k in KEYS] +
                             [(44, k) for i, k in enumerate(KEYS) if case.lost >> i & 1])
            self.assertEqual([v.item for v in live], [v.item for v in owners.LOCKED])
            self.assertEqual([(v.route.step, v.route.instant) for v in live],
                             [(40, (99, 14, 15))] + [(44, (100, 0, 1))]*25)
            self.assertEqual({(v.route.world, v.route.realm, v.route.generation) for v in live},
                             {(service.IMAGE.world, service.IMAGE.realm, service.IMAGE.generation)})
            self.assertEqual(len(clinic.recovering), 1 + case.care)
            self.assertEqual((clinic.clinic.tick, clinic.offer.expires), (44, 56))
            self.assertEqual(clinic.recovering[0].generation, service.IMAGE.generation)
            self.assertEqual(clinic.offer.scope.realm, f"realm {service.IMAGE.realm}")
            self.assertEqual(clinic.clinic.earnings, 7 if case.care else 3)
            reference = tuple(eco.sweep(h, True) for h in source.values())
            control = service.settlement(eco.pin_routes(source, native.ROUTE, True), reference,
                                         case.permit)
            self.assertEqual((tuple((k, h.save()) for k, h in closed.items()), moved, paid),
                             control[:3])
            self.assertEqual(caps, {k: c for k, _, c in control[3]})
            self.assertEqual(moved, {9: 2*eco.Q if case.permit else 0})

    def test_reject_malformed_masks_stale_leases_and_overfull_restarts(self):
        for bad in (Branch(-1), Branch(1024), Branch(True), Branch(care=1), Branch(permit=1),
                    Branch(other=(1, 2)), Branch(other=(0, 0, 0, -1))):
            with self.assertRaises(ValueError):
                solve([bad])
        branch = Branch()
        other = model.Direct(replace(service.IMAGE), model.canonical(service.IMAGE))
        for invalid in (other, None):
            with self.assertRaises(ValueError):
                run(5, [branch], branch, reader=invalid)
        with self.assertRaisesRegex(ValueError, "continuation"):
            run(5, [branch], Branch(permit=True))
        with self.assertRaisesRegex(ValueError, "continuation"):
            run(5, [branch, Branch(1)], branch)
        limits = service.journal.limits
        with self.assertRaisesRegex(ValueError, "owner service"):
            run(5, [branch], branch, cut=limits.FUNDED._replace(other=limits.Load(0, 0, 1)))
        self.assertIsNone(solve([Branch(1023)]))


if __name__ == "__main__":
    unittest.main()
