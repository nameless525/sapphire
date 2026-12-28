"""Fixed S108 owner projection. A run is one call to one bounded kernel.

The fixed inputs below stand for resolved, pinned prior work. In particular,
withdrawn is the P0 output, permit is the live corridor verdict and the two
post-growth adult rows belong to the locked bloom fixture. There is no new
lookup, harvest, route search, public write or reader between joined lanes.
The price per dispatch, including validation and receipt staging, is a trial
assumption. A missing price, live callback or different input needs repricing.
"""
from collections import Counter
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_owner_runs as owners, test_m7_culture_discovery as culture
    from . import test_m7_regional_ecology as eco, test_m7_native_life as life
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_owner_runs as owners
    import test_m7_culture_discovery as culture
    import test_m7_regional_ecology as eco
    import test_m7_native_life as life


# Only these adjacent boundaries are eligible. Both clinic bids always have
# their own dispatch, even when the caller offers no extra barrier.
JOINS = 0xef
TEMPLATE = owners.LOCKED
NAMES = tuple(v.item for v in TEMPLATE)
BOUND = tuple(v._replace(route=v.route._replace(realm=eco.ORCHARD_REALM,
                                                step=42, instant=(100, 0, 1))) for v in TEMPLATE)
PAIRS = tuple(owners.REQUEST.items())
WIDTHS = tuple(owners.WIDTH.items())
CALLS = (("SO3", "occasion", 2), ("CG2", "goal", 2), ("NV2", "objective", 2),
         ("OB1", "custody", 2), ("SO1", "recipient", 4))
CARE = (("ordinary sale", "SL3", 1), ("ordinary assessment", "SL5", 1))
# These terms accompany the incident's separate seal, P0 result, appointments,
# ORD1 lease, census, roster, service and buyer bindings. They grant no credit
# to the original 46-unit implementation or to any physical device.
Q = eco.Q
ROWS = ((9, 128, 129, 5*Q),)
BOWL = tuple(range(8))
MEETINGS = ((1, "player"), (2, "player"))
OBJECTIVES = (("Maren quest", "breakfast", 2), ("Kit quest", "lesson", 1))
LAND = ("ridge", 1, 6)  # site, accepted site revision, authorized spend
FOOD = (2, 1, False, 0)
RACE = ("Ada", "Ben")
REQUIRED = ("four leads", "corridor", "territory", "care")
WORKSHOP = ((1, "short", 1), (2, "short", 2), (3, "approve", 2), (4, "deliver", 2))


def terms():
    return ("valley-owner-run/1", TEMPLATE, PAIRS, WIDTHS, CALLS, JOINS, 1, CARE,
            ROWS, BOWL, MEETINGS, OBJECTIVES, LAND, FOOD, RACE, REQUIRED, WORKSHOP, owners.OPEN_STEPS,
            tuple(owners.services.ALL), tuple(owners.services.CARE.items()))


TERMS = terms()


class State(NamedTuple):
    care: owners.CareCut
    receipt: object = None
    lead: object = None
    passage: bool = False
    moved: int = 0
    scores: tuple = ()
    goals: tuple = ()
    objectives: tuple = ()
    custody: tuple = ()
    viewpoint: bool = False
    lease: tuple = ()
    facts: tuple = ()
    failed: tuple = ()
    grain: owners.arcs.Grain = owners.arcs.Grain(state="active")
    # Independent lot and fuel. The occupied slot and two loaves are retained.
    kitchen: tuple = FOOD
    booking: tuple = ("wash day", 1)
    topic: tuple = ("delivery", True)
    crew: tuple = ()
    site: tuple = (False, 0, 6, 2)


class Observation(NamedTuple):
    item: str
    value: object
    state: State


class Execution(NamedTuple):
    groups: tuple
    prefix: tuple
    result: State
    units: int
    calls: tuple


def exact(a, b):
    if type(a) is not type(b):
        return False
    if isinstance(b, tuple):
        return len(a) == len(b) and all(exact(x, y) for x, y in zip(a, b))
    return a == b


def groups_for(rows, mask):
    """Validate the entire appointment before executing even the first lane."""
    owners.pressure.integer(mask, 0, owners.ALL)
    rows = tuple(rows)
    if (len(rows) != len(TEMPLATE) or not exact(terms(), TERMS)
            or not exact(tuple(owners.REQUEST.items()), PAIRS)
            or not exact(tuple(owners.WIDTH.items()), WIDTHS)
            or not exact(tuple(owners.REGISTRY.values()), TEMPLATE)
            or not exact(owners.LOCKED, TEMPLATE)):
        raise ValueError("changed registration")
    opening = None
    for row, template in zip(rows, TEMPLATE):
        if (type(row) is not owners.Visit or len(row) != 3 or not exact(row[:2], template[:2])
                or type(row.route) is not owners.Route or len(row.route) != len(template.route)
                or not exact(row.route[:3], template.route[:3])):
            raise ValueError("changed order or binding")
        r = row.route
        identity = r.world, r.branch, r.realm, r.generation, r.step, owners.instant_key(r.instant), r.attempt
        if opening is None:
            opening = identity
        if not exact(identity, opening) or r.realm != eco.ORCHARD_REALM:
            raise ValueError("mixed opening")
    # No artificial barrier is needed. The eligible mask excludes SL3.
    groups = tuple(map(tuple, owners.chunks(rows, mask & JOINS)))
    if not exact(tuple(v for g in groups for v in g), rows):
        raise ValueError("lost or reordered occurrence")
    for group in groups:
        route = group[0].route
        if len(group) > 1:
            if (not any((owner, kernel) == route[:2] and len(group) <= width
                        for owner, kernel, width in CALLS)
                    or any(not exact(owners.route_key(v.route), owners.route_key(route)) for v in group)
                    or any(not (dict(PAIRS).get((a.item, b.item), 0) & mask & JOINS)
                           for a, b in zip(group, group[1:]))):
                raise ValueError("unapproved join")
    return groups


def occasions(group, state, take):
    # One SO3 invocation. Accumulate each participant's eight matched weights
    # independently. Keep all in the original order, including absent choices.
    totals = [0] * len(group)
    for weight in BOWL:
        for i, visit in enumerate(group):
            totals[i] += weight if visit.item == "host" else -weight
    for v, value in zip(group, totals):
        state = take(v, value, state._replace(scores=state.scores + ((v.item, value),)))
    return state


def goals(group, state, take):
    # Two witnessed, unassisted shifts on distinct dates in the opening ledger.
    # Kit independently received and witnessed the voluntary lesson.
    cover = len({day for day, _ in MEETINGS}) >= 2
    for v in group:
        if v.item == "Maren":
            value = "offer lesson" if cover else "shorter hours"
        else:
            value = "tutor" if cover else "sell"
        state = take(v, value, state._replace(goals=state.goals + ((v.item, value),)))
    return state


def objectives(group, state, take):
    # Advance each matching subscription exactly once, in order. These are
    # prior settled events, independent of today's goal reevaluation.
    for v in group:
        event = OBJECTIVES[1 if v.item == "Kit quest" else 0]
        if event[0] != v.item or event in state.objectives:
            raise ValueError("wrong quest activation")
        updated = state.objectives + (event,)
        state = take(v, len(updated), state._replace(objectives=updated))
    return state


def custody(group, state, take):
    # One OB1 call. The prior title decision, permit and funded loan terms are
    # already settled. Custody changes do not change the title of either object.
    for v in group:
        origin, title, target = (("alcove", "guild", "guild") if v.item == "seal"
                                 else ("lender", "lender", "borrower"))
        record = (v.item, title, origin, target)
        state = take(v, target, state._replace(custody=state.custody + (record,)))
    return state


def recipients(group, state, take):
    # One authorized observer, same audience barrier. A withdrawn root can
    # neither affect a later inference nor consume that observer's receipt.
    evidence = sum(1 << i for i, key in enumerate(("seam", "footing")) if key in state.facts)
    for v in group:
        bit = {"seam": 1, "footing": 2}.get(v.item, 0)
        prior = state
        state = take(v, (evidence | bit) == 3, state._replace(facts=state.facts + (v.item,)))
        if state is not prior:
            evidence |= bit
    return state


KERNELS = {"occasion": occasions, "goal": goals, "objective": objectives,
           "custody": custody, "recipient": recipients}


def reference_lane(v, s):
    """Independent scalar definitions for the five packet-capable owners."""
    name, kernel = v.item, v.route.kernel
    if kernel == "occasion":
        value = sum(range(8)) * (1 if name == "host" else -1)
        return value, s._replace(scores=s.scores + ((name, value),))
    if kernel == "goal":
        inn = owners.arcs.Inn().morning(1).morning(2)
        value = inn.teaching() if name == "Maren" else inn.lesson(received=True, witnessed=True)[0]
        return value, s._replace(goals=s.goals + ((name, value),))
    if kernel == "objective":
        event, = (e for e in OBJECTIVES if e[0] == name)
        return len(s.objectives)+1, s._replace(objectives=s.objectives+(event,))
    if kernel == "custody":
        if name == "seal":
            won = culture.settle(culture.Seal(), [(1, "resident", "return", True, "guild", True)])
            row = ("seal", "guild", "alcove", won.location)
        else:
            row = ("kettle", "lender", "lender", "borrower")
        return row[-1], s._replace(custody=s.custody+(row,))
    if kernel == "recipient":
        facts = s.facts + (name,)
        proof = [culture.Record(key, trace) for key, trace in zip(("seam", "footing"), culture.TRACES)
                 if key in facts]
        _, _, inferred = culture.journal("resident", proof, {("resident", r) for r in proof})
        return "replacement" in inferred, s._replace(facts=facts)
    raise ValueError("unknown packet member")


def singleton(v, s, orders, permit, settle):
    """Unchanged scalar dispatches in both arms. All writes remain private."""
    name = v.item
    if name == "four leads":
        lead = owners.arcs.inquire(tuple((i, i == 3) for i in range(4)), deliberate=True)
        return lead, s._replace(lead=lead)
    if name == "corridor":
        return permit, s._replace(passage=permit)
    if name == "territory":
        if settle is not None:
            amount = settle(s.passage)
            if type(amount) is not int or amount != (2*Q if s.passage else 0):
                raise ValueError("different settlement")
            return amount, s._replace(moved=amount)
        # Isolated comparison using the two authenticated post-growth rows.
        banks = {k: eco.Habitat(k, lanes=((0, 0, n*Q, 0),) + (eco.EMPTY,)*3,
                                realm=v.route.realm) for k, n in ((128, 8), (129, 2))}
        _, moved, _ = eco.migrate(banks, [(9, 128, 129, s.passage)], {},
                                   (Q, 4*Q, 8*Q), frozen=ROWS)
        return moved[9], s._replace(moved=moved[9])
    if name == "overlook":
        paths, _ = culture.approach((), dry=False, legal=False, season=1,
                                     verdict=None, licensed=False, available=False, jammed=False)
        return "ridge" in paths, s._replace(viewpoint="ridge" in paths)
    if name == "lease":
        # Current private tenure check at the already permitted ridge site.
        allowed = s.viewpoint and LAND[1] == v.route.revision
        return allowed, s._replace(lease=LAND if allowed else ())
    if name in orders:
        clinic, receipt = s.care.clinic.fill(orders[name])
        return receipt, s._replace(care=s.care._replace(clinic=clinic),
                                   failed=s.failed + ((name,) if not receipt else ()))
    if name == "freight":
        grain = s.grain.settle(2, "delivery-1", sacks=2)
        return grain.read_account("delivery-1", {"delivery-1": "market"}), s._replace(grain=grain)
    if name == "bakery":
        flour, fuel, occupied, loaves = s.kitchen
        if occupied or flour < 2 or fuel < 1:
            return False, s
        return True, s._replace(kitchen=(flour-2, fuel-1, True, loaves+2))
    if name == "care":
        clinic = s.care.clinic
        tickets = tuple(r.ticket for r in clinic.history)
        patients = tuple(t.buyer for t in tickets)
        offer = None
        if s.failed:
            other, = s.failed
            offer = clinic.quote(other, 2, orders[other].slot, "ordinary care")
        return (patients, offer), s._replace(care=owners.CareCut(clinic, offer, tickets))
    if name == "rebook":
        # A voluntary loan permits a newly agreed return visit.
        accepted = any(record[0] == "kettle" for record in s.custody)
        return accepted, s._replace(booking=("wash day", 2) if accepted else s.booking)
    if name == "interrupt":
        subject, held = s.topic
        return held, s._replace(topic=(subject, False))
    if name == "crew":
        approved = s.lease == LAND and s.site[2] >= LAND[2]
        return approved, s._replace(crew=("builder", LAND[2]) if approved else ())
    if name == "site":
        # The prior two periods and vote are settled. The closing delivery
        # needs actual staff, available materials and lawful placement.
        site = life.workshop(WORKSHOP, funds=s.site[2], materials=s.site[3],
                             staff=bool(s.crew), land=s.lease == LAND, walkable=s.viewpoint)
        return site[0], s._replace(site=site)
    raise ValueError("unregistered single visit")


def _execute(groups, withdrawn, care, approval, permit, scalar_mode, boundary):
    withdrawn = tuple(withdrawn)
    if (type(care) is not bool or type(permit) is not bool or
            any(type(key) is not str or key not in NAMES or key in REQUIRED for key in withdrawn)
            or len(withdrawn) != len(set(withdrawn))):
        raise ValueError("unknown owner input")
    clinic = owners.clinic_for(groups)
    orders = {buyer: clinic.quote(buyer, 1, slot, "healing")
              for slot, buyer in enumerate(RACE)}
    state = State(owners.CareCut(clinic, None, ()))
    log, calls = [], []

    def take(v, value, staged):
        nonlocal state
        if v.item in withdrawn:
            value = None
        else:
            state = staged
        log.append(Observation(v.item, value, state))
        return state

    settle = None
    for group in groups:
        first = group[0]
        kernel = KERNELS.get(first.route.kernel)
        calls.append(tuple(v.item for v in group))
        if kernel is None:
            if len(group) != 1:
                raise ValueError("missing owner implementation")
            if first.item in withdrawn:
                take(first, None, state)
            else:
                take(first, *singleton(first, state, orders, permit, settle))
        elif scalar_mode:
            take(first, *reference_lane(first, state))
        else:
            kernel(group, state, take)
        if first.item == "four leads" and boundary is not None:
            # External BS1 work retains its own price in the caller. Never
            # move it across the inquiry, route veto or transfer.
            settle = boundary()
            if not callable(settle):
                raise ValueError("missing settlement")
        if first.item == "care" and care:
            # Explicitly reserve both operations even for a rejected request.
            # Publish neither if the assessment fails. No intervening observer.
            calls.append((CARE[0][0],))
            proposed, receipt = state.care.clinic, None
            if type(approval) is owners.services.Ticket and approval == state.care.offer:
                proposed, receipt = proposed.fill(approval)
            calls.append((CARE[1][0],))
            if receipt and receipt.ticket.buyer == "Ben" and "Ben" in state.failed:
                paid = state.care._replace(clinic=proposed,
                                           recovering=state.care.recovering+(receipt.ticket,))
                state = state._replace(care=paid, receipt=receipt)
    if tuple(row.item for row in log) != NAMES:
        raise ValueError("missing member result")
    return Execution(groups, tuple(log), state, len(calls), tuple(calls))


def run(rows, mask=JOINS, *, withdrawn=(), care=False, approval=None, permit=True, boundary=None):
    """Caller binds P0, service budget and peer approvals before using these results."""
    return _execute(groups_for(rows, mask), withdrawn, care, approval, permit, False, boundary)


def scalar(rows, *, withdrawn=(), care=False, approval=None, permit=True, boundary=None):
    return _execute(groups_for(rows, 0), withdrawn, care, approval, permit, True, boundary)


class OwnerDispatch(unittest.TestCase):
    def test_equivalent_instants_preserve_visits_and_clinic_identity(self):
        mixed = tuple(v._replace(route=v.route._replace(instant=(100, 0, n)))
                      for n, v in enumerate(BOUND, 1))
        self.assertEqual(run(mixed).prefix, run(BOUND).prefix)
        self.assertEqual(run(mixed).calls, run(BOUND).calls)
        self.assertEqual(tuple(v for g in run(mixed).groups for v in g), mixed)
        for changed in ((100, 1, 65536), (100, False, 1), (100, 0, 0)):
            with self.assertRaises(ValueError):
                run((mixed[0]._replace(route=mixed[0].route._replace(instant=changed)), *mixed[1:]))

    def test_every_requested_edge_and_scalar_prefix(self):
        # All 2,048 masks including each combination of the four forbidden
        # requests. One authority withdrawal remains visible at its own lane.
        rows = owners.separated(BOUND)
        reference = scalar(rows, withdrawn=("seam",))
        self.assertEqual(reference.units, 26)
        self.assertEqual(JOINS, owners.ALL ^ owners.BLOCKED ^ owners.REQUEST["Ada", "Ben"])
        distribution = Counter()
        for mask in range(owners.ALL + 1):
            candidate = run(rows, mask, withdrawn=("seam",))
            self.assertEqual(candidate.prefix, reference.prefix)
            self.assertEqual(candidate.result, reference.result)
            self.assertEqual(tuple(v.item for g in candidate.groups for v in g), NAMES)
            self.assertEqual(candidate.units, 26 - bin(mask & JOINS).count("1"))
            distribution[candidate.units] += 1
        self.assertEqual(distribution, {19:16, 20:112, 21:336, 22:560, 23:560, 24:336, 25:112, 26:16})

    def test_one_call_per_run_and_no_scalar_lane_dispatch(self):
        calls = []

        def count(kernel):
            def invoke(group, state, take):
                calls.append(tuple(v.item for v in group))
                return kernel(group, state, take)
            return invoke

        traced = {k: count(f) for k, f in KERNELS.items()}
        with patch.dict(KERNELS, traced), patch.object(sys.modules[__name__], "reference_lane",
                                                        side_effect=AssertionError("scalar loop")):
            result = run(BOUND, owners.ALL)
        self.assertEqual(calls, [("host", "guest"), ("Maren", "Kit"),
                                 ("Maren quest", "Kit quest"), ("seal", "kettle"),
                                 ("repair", "seam", "footing", "recognition")])
        self.assertEqual(len(result.calls), 19)
        self.assertEqual(tuple(item for group in result.calls for item in group), NAMES)
        self.assertIn(("Ada",), result.calls)
        self.assertIn(("Ben",), result.calls)

    def test_typed_inputs_and_mandatory_barriers(self):
        for i, v in enumerate(BOUND[:-1]):
            pair = v.item, BOUND[i+1].item
            if not owners.REQUEST.get(pair, 0) & JOINS:
                continue
            # Change the entire suffix so only the requested boundary is new.
            for key, value in (("barrier", 9),
                               ("issuer", "other"), ("revision", 2)):
                rows = BOUND[:i+1] + tuple(w._replace(route=w.route._replace(**{key: value}))
                                               for w in BOUND[i+1:])
                result = run(rows)
                self.assertEqual(result.units, 20)
                self.assertEqual(result.prefix, scalar(rows).prefix)
        first, *tail = BOUND
        for key, value in (("instant", (101, 0, 1)), ("generation", 2), ("world", 3), ("branch", 4),
                           ("realm", 5), ("attempt", 1), ("step", 10), ("barrier", True)):
            with self.assertRaises(ValueError):
                run((first._replace(route=first.route._replace(**{key: value})), *tail))
        for bad in (BOUND[:-1], BOUND[::-1], (first, first, *tail),
                    (first._replace(probe=6.0), *tail), (first._replace(item="host"), *tail)):
            with self.assertRaises(ValueError):
                run(bad)
        for bad in (True, -1, owners.ALL+1):
            with self.assertRaises(ValueError):
                run(BOUND, bad)
        with patch.dict(owners.WIDTH, {("SO1", "recipient"): 5}):
            with self.assertRaisesRegex(ValueError, "registration"):
                run(BOUND)
        with patch.dict(owners.REQUEST, {("Ada", "Ben"): 1}):
            with self.assertRaisesRegex(ValueError, "registration"):
                run(BOUND)

    def test_census_and_clinic_order_are_not_retimed(self):
        first = run(BOUND)
        self.assertEqual((first.result.care.clinic.tick, first.result.care.offer.expires), (42, 54))
        tomorrow = tuple(v._replace(route=v.route._replace(step=43)) for v in BOUND)
        later = run(tomorrow, care=True, approval=first.result.care.offer)
        self.assertIsNone(later.result.receipt)
        self.assertEqual(later.result.care.offer.expires, 55)
        for instant in ((101, 0, 1), (100, 1, 3)):
            shifted = tuple(v._replace(route=v.route._replace(instant=instant)) for v in BOUND)
            for dispatch in (run, scalar):
                stale = dispatch(shifted, care=True, approval=first.result.care.offer).result
                self.assertIsNone(stale.receipt)
                self.assertEqual((stale.care.clinic.earnings, stale.care.offer.expires), (3, 54))
                fresh = dispatch(shifted, care=True, approval=stale.care.offer).result
                self.assertEqual(fresh.receipt.ticket, stale.care.offer)
                self.assertEqual(fresh.care.clinic.earnings, 7)
        for name, second in (("Ada", 101), ("Ben", 99)):
            bad = tuple(v._replace(route=v.route._replace(instant=(second, 0, 1)))
                        if v.item == name else v for v in BOUND)
            with self.assertRaisesRegex(ValueError, "mixed opening"):
                run(bad)
        for name in REQUIRED:
            with self.assertRaisesRegex(ValueError, "owner input"):
                run(BOUND, withdrawn=(name,))
        for permit in (False, True):
            seen = []
            def boundary():
                seen.append("growth")
                def settle(granted):
                    seen.append(("settle", granted))
                    return 2*Q if granted else 0
                return settle
            impl = sys.modules[__name__]
            real = singleton
            def record(v, *args):
                seen.append(v.item)
                return real(v, *args)
            with patch.object(impl, "singleton", record):
                actual = run(BOUND, permit=permit, boundary=boundary)
            self.assertEqual(seen[:5], ["four leads", "growth", "corridor", "territory", ("settle", permit)])
            self.assertEqual(actual.prefix, scalar(BOUND, permit=permit).prefix)
        with self.assertRaisesRegex(ValueError, "different settlement"):
            run(BOUND, permit=False, boundary=lambda: lambda p: 2*Q)

    def test_recovery_binds_legacy_results_and_separate_care_dispatches(self):
        if __package__:
            from . import test_m7_prefix_resume as prefix
        else:
            import test_m7_prefix_resume as prefix
        for seal in prefix.SOURCES:
            groups = prefix.bind_visits(seal, NAMES)
            rows = tuple(group[0] for group in groups)
            offer = owners.primary(groups).offer
            for withdrawn in ((), prefix.WITHDRAWN[1], ("Ada",), ("Ben",), RACE):
                base = owners.primary(groups, withdrawn)
                log = owners.trace(groups, withdrawn)
                for booked, approval in ((False, offer), (True, None), (True, offer),
                                         (True, owners.primary(((v,) for v in BOUND)).offer)):
                    options = dict(withdrawn=withdrawn, care=booked, approval=approval)
                    ref = scalar(rows, **options)
                    candidate = run(rows, **options)
                    self.assertEqual((candidate.prefix, candidate.result), (ref.prefix, ref.result))
                    self.assertEqual((ref.units, candidate.units), (26+2*booked, 19+2*booked))
                    state = candidate.result
                    self.assertEqual((state.care, state.receipt),
                                     owners.ordinary(base, approval, assessed="Ben", funded=booked))
                    self.assertEqual(state.care.clinic.earnings, 7 if booked and approval == offer
                                     and not set(RACE).intersection(withdrawn) else (0 if withdrawn == RACE else 3))
                    for observation, (v, value, _, grain, facts, custody_rows, active) in zip(candidate.prefix, log):
                        if v.route.kernel in KERNELS or v.item in ("Ada", "Ben", "care", "four leads", "freight"):
                            self.assertEqual(observation.value, value)
                        prior = observation.state
                        self.assertEqual((prior.grain, prior.facts), (grain, facts))
                        self.assertEqual(tuple((k, dst) for k, _, _, dst in prior.custody), custody_rows)
                        self.assertEqual(tuple(key for key, _, _ in prior.objectives), active)
                    if booked:
                        i = candidate.calls.index(("care",)) + 1
                        self.assertEqual(candidate.calls[i:i+2], (("ordinary sale",), ("ordinary assessment",)))
                    # No additional credit for validation, approvals or fanout.
                    self.assertEqual(owners.packet_charge(32, JOINS) - 2 + 2*booked, 20+candidate.units)

    def test_proofs_and_ordered_dependencies(self):
        for withdrawn in ((), ("seam",), ("footing",), ("seam", "footing"), ("guest",),
                          ("Maren", "Kit quest"), ("kettle",), ("lease",), ("crew",), ("overlook",)):
            for permit in (False, True):
                candidate = run(BOUND, withdrawn=withdrawn, permit=permit)
                reference = scalar(BOUND, withdrawn=withdrawn, permit=permit)
                self.assertEqual(candidate.prefix, reference.prefix)
                observed = {r.item: r.value for r in candidate.prefix}
                self.assertEqual(observed["recognition"], not {"seam", "footing"}.intersection(withdrawn))
                self.assertEqual(observed["territory"], 2*Q if permit else 0)
                self.assertEqual(observed["rebook"], "kettle" not in withdrawn)
                opened = not {"lease", "crew", "overlook"}.intersection(withdrawn)
                state = candidate.result
                self.assertEqual(state.site, (True, 6, 0, 0) if opened else (False, 0, 6, 2))
                self.assertEqual(state.topic, ("delivery", False))
                self.assertEqual(state.kitchen, (0, 0, True, 2))
                self.assertEqual((state.grain.source, state.grain.stock), (4, (2, 0)))
                self.assertEqual(state.scores[0], ("host", 28))
                self.assertEqual(len(state.scores), 1 if "guest" in withdrawn else 2)


if __name__ == "__main__":
    unittest.main()
