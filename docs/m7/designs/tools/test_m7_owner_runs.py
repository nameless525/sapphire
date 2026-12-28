"""Locked §9.5 coincidence. Test adjacent dispatches independently of LC5.

These are assumed owner visit widths, never measured production bounds. The
input is already in serial consumption order. A left-over lane is useful only
when a dispatch can end without a call out, reordering or a new nomination.
Both arms pay for the full contents of every visit. Any additional dispatch
inside a composite transaction invalidates this quote and needs repricing.
"""
from collections import Counter
from dataclasses import replace
from itertools import permutations
from math import comb, gcd
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import m7_pressure as pressure, test_m7_campaign_arcs as arcs
    from . import test_m7_life_limits as limits, test_m7_services as services
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_pressure as pressure
    import test_m7_campaign_arcs as arcs
    import test_m7_life_limits as limits
    import test_m7_services as services


class Route(NamedTuple):
    owner: str
    kernel: str
    phase: str
    realm: int = 0
    step: int = 9
    instant: tuple = (4, 1, 3)  # exact clock crossing
    generation: int = 1
    attempt: int = 0
    issuer: str = "native"
    barrier: int = 0
    world: int = 1
    branch: int = 1
    revision: int = 1


class Visit(NamedTuple):
    probe: int
    item: str
    route: Route


# D44 §§1–6, Native Life §§10–16. Labels identify the *part* of each
# transaction being visited. OB1 cannot process title disputes or promises,
# SO1 cannot inspect terrain, and an SL3 ticket cannot stand in for SL5 care.
# WS2 reachability is a test choice for the unspecified LC14 access path.
# Each diner has eight rules. The director inquiry and already accepted
# delivery concern distinct orders. No appointment moves to pay for a run.
def visits(owner, kernel, phase, *items):
    return tuple(Visit(probe, item, Route(owner, kernel, phase)) for probe, item in items)


LOCKED = (
    *visits("IM3", "inquiry", "8", (6, "four leads")),
    *visits("BS1", "veto", "12", (15, "corridor")),
    *visits("BS1", "capacity", "12", (15, "territory")),
    *visits("SO3", "occasion", "proposal", (1, "host"), (1, "guest")),
    *visits("CG2", "goal", "proposal", (4, "Maren"), (4, "Kit")),
    *visits("NV2", "objective", "4b", (4, "Maren quest"), (4, "Kit quest")),
    *visits("OB1", "custody", "4b", (3, "seal"), (11, "kettle")),
    *visits("WS2", "approach", "4b", (14, "overlook")),
    *visits("SL2", "tenure", "4b", (16, "lease")),
    *visits("SO1", "recipient", "4b", (1, "repair"), (3, "seam"), (3, "footing"),
            (10, "recognition")),
    *visits("SL3", "ticket", "4b", (2, "Ada"), (2, "Ben")),
    *visits("NV2", "delivery", "4b", (6, "freight")),
    *visits("OB2", "batch", "4b", (13, "bakery")),
    *visits("SL5", "treatment", "4b", (2, "care")),
    *visits("SL1", "booking", "4b", (11, "rebook")),
    *visits("NV1", "topic", "4b", (12, "interrupt")),
    *visits("SL3", "shift", "4b", (16, "crew")),
    *visits("PL4", "placement", "4b", (16, "site")),
)
REGISTRY = {v.item: v for v in LOCKED}
WIDTH = {(v.route.owner, v.route.kernel): 1 for v in LOCKED}
WIDTH.update({("SO3", "occasion"): 2, ("CG2", "goal"): 2, ("NV2", "objective"): 2,
              ("OB1", "custody"): 2, ("SL2", "tenure"): 2, ("SO1", "recipient"): 4,
              ("SL3", "ticket"): 4})

# Requests at these eleven boundaries in the given order. No SL2 unit or
# tenancy is specified for the approach. A grain objective receipt and an
# artisan batch are not documented D33 enterprise ServiceTickets.
TRIAL = (("host", "guest"), ("Maren", "Kit"), ("Maren quest", "Kit quest"),
         ("seal", "kettle"), ("overlook", "lease"), ("repair", "seam"),
         ("seam", "footing"), ("footing", "recognition"), ("Ada", "Ben"),
         ("Ben", "freight"), ("freight", "bakery"))
REQUEST = {pair: 1 << i for i, pair in enumerate(TRIAL)}
ALL = (1 << len(TRIAL)) - 1
BLOCKED = (1 << 4) | (1 << 9) | (1 << 10)
FIXED = 5 + 10 + 10 + 1 + 7  # both backgrounds, LC5 prepare, fold, yield


def instant_key(instant):
    """A rational crossing can arrive from clocks with different rates."""
    if type(instant) is not tuple or len(instant) != 3:
        raise ValueError("invalid crossing")
    whole, a, rate = map(pressure.integer, instant)
    if a >= rate:
        raise ValueError("invalid crossing")
    if rate == 1:
        return instant
    scale = gcd(a, rate)
    return whole, a // scale, rate // scale


def route_key(route):
    at = instant_key(route.instant)
    return route if at == route.instant else route._replace(instant=at)


def chunks(rows, requested, widths=WIDTH):
    """A serial continuation may fill the current partial chunk only."""
    pressure.integer(requested, 0, ALL)
    groups = []
    for v in rows:
        original = REGISTRY.get(v.item)
        route = v.route
        if (original is None or type(v.probe) is not int or v.probe != original.probe
                or type(route) is not Route or route[:3] != original.route[:3]
                or type(route.issuer) is not str or not route.issuer):
            raise ValueError("unregistered visit")
        for n in (route.realm, route.step, route.generation,
                  route.attempt, route.barrier):
            pressure.integer(n)
        for n in (route.world, route.branch, route.revision):
            pressure.integer(n, 1)
        binding = route_key(route)
        key = route.owner, route.kernel
        width = pressure.integer(widths.get(key), 1, WIDTH[key])
        if groups:
            previous = groups[-1][-1]
            if (requested & REQUEST.get((previous.item, v.item), 0)
                    and route_key(previous.route) == binding and len(groups[-1]) < width):
                groups[-1].append(v)
                continue
        groups.append([v])
    return groups


OPEN_STEPS = 12


def clinic_for(groups):
    """Bind both bids and care to one clinic and the same physical opening."""
    routes = (v.route for group in groups for v in group if v.route.kernel in ("ticket", "treatment"))
    identities = {(r.world, r.branch, r.realm, r.generation, r.revision,
                   pressure.integer(r.step), instant_key(r.instant)) for r in routes}
    if len(identities) > 1:
        raise ValueError("mixed clinic openings")
    world, branch, realm, generation, revision, tick, instant = next(
        iter(identities), (1, 1, 0, 1, 1, 0, None))
    # Resolve a distinct provider opening for each exact crossing. Expiry
    # alone cannot distinguish two crossings within the same physical step.
    scope = services.Scope()
    scope = replace(scope, world=scope.world if world == 1 else f"world {world}",
                    branch=scope.branch if branch == 1 else f"branch {branch}",
                    realm=scope.realm if realm == 0 else f"realm {realm}",
                    provider=f"{scope.provider} at {instant}" if instant else scope.provider)
    return replace(services.Clinic.stocked(services.ALL), scope=scope, tick=tick, closes=tick+OPEN_STEPS,
                   generation=generation, revision=revision)


def trace(groups, withdrawn=()):
    """Prefix oracle for dispatch order. Use real scalar fixtures for the two
    contested clinic orders and freight. Other outputs are bounded stand-ins.
    The ledger and receipts are private to this attempt, never to a chunk.
    The care lane reads the sales and checks the ordinary option. No new
    service is authorized. If immediate treatment needs a separate dispatch
    between the tickets, the SL3 continuation must close there.
    """
    groups = tuple(tuple(group) for group in groups)
    withdrawn = frozenset(withdrawn)
    clinic = clinic_for(groups)
    orders = {buyer: clinic.quote(buyer, 1, slot, "healing")
              for slot, buyer in enumerate(("Ada", "Ben"))}
    failed = set()
    grain = arcs.Grain(state="active")
    inn = arcs.Inn().morning(1).morning(2)
    facts, custody, objectives = (), (), ()
    log = []
    for group in groups:
        for v in group:
            name, kernel = v.item, v.route.kernel
            result = None
            if name not in withdrawn:
                if kernel == "ticket":
                    clinic, result = clinic.fill(orders[name])
                    if result is None:
                        failed.add(name)
                elif kernel == "delivery":
                    grain = grain.settle(2, "delivery-1", sacks=2)
                    result = grain.read_account("delivery-1", {"delivery-1": "market"})
                elif kernel == "treatment":
                    patients = tuple(r.ticket.buyer for r in clinic.history)
                    # A withdrawal is not an unsuccessful bid. Do not offer
                    # care to a withdrawn or as-yet-unprocessed participant.
                    other = next((b for b in orders if b in failed and b not in patients), None)
                    offer = clinic.quote(other, 2, orders[other].slot, "ordinary care") if other else None
                    result = patients, offer
                elif kernel == "recipient":
                    facts += (name,)
                    result = "seam" in facts and "footing" in facts
                elif kernel == "custody":
                    destination = "guild" if name == "seal" else "borrower"
                    custody += ((name, destination),)
                    result = destination
                elif kernel == "objective":
                    objectives += (name,)
                    result = len(objectives)
                elif kernel == "goal":
                    result = (inn.teaching() if name == "Maren"
                              else inn.lesson(received=True, witnessed=True)[0])
                elif kernel == "occasion":
                    result = sum(range(8)) * (1 if name == "host" else -1)
                elif kernel == "inquiry":
                    result = arcs.inquire(tuple((i, i == 3) for i in range(4)), deliberate=True)
                else:
                    result = name
            log.append((v, result, clinic, grain, facts, custody, objectives))
    return log


def fits(load, profile, wu, issuer_records, cut=limits.FUNDED, extra_wu=()):
    """Other attempts, retries and immediate callbacks have separate WU.
    D35 counts physical records across issuers, even over a serial drain.
    """
    charged = pressure.integer(wu) + sum(pressure.integer(x, 1) for x in extra_wu)
    commands = pressure.integer(cut.commands) + sum(pressure.integer(n) for n in issuer_records)
    return (charged <= {"ML": 48, "DL": 56}[profile]
            and limits.fits((profile,), 12, load, cut._replace(commands=commands)))


class CareCut(NamedTuple):
    """After the primary race. One assessed condition per patient in this fixture."""
    clinic: services.Clinic
    offer: object
    recovering: tuple  # SL5 records bound to the settled ticket, no immediate cure


def primary(groups, withdrawn=()):
    """Extract the ordinary offer and model the winner's SL5 transition."""
    log = trace(groups, withdrawn)
    (patients, offer), = (result for v, result, *_ in log if v.item == "care")
    clinic = log[-1][2]
    tickets = tuple(r.ticket for r in clinic.history)
    if patients != tuple(t.buyer for t in tickets):
        raise ValueError("sale without care")
    return CareCut(clinic, offer, tickets)


def ordinary(state, approval, *, assessed, funded, echo=None):
    """One immediate transaction. An approved ticket is a fresh buyer input.

    SL3 stages a sale privately. SL5 verifies the assessed patient before
    publishing both results. A retry returns only the existing receipt.
    """
    offer = state.offer
    if (funded is not True or type(approval) is not services.Ticket or approval != offer
            or (echo is not None and type(echo) is not services.Ticket)):
        return state, None
    after, receipt = state.clinic.fill(approval, echo)
    if receipt is None:
        return state, None
    if after is state.clinic:
        if receipt.ticket not in state.recovering:
            raise ValueError("sale without care")
        return state, receipt
    if assessed != offer.buyer or any(t.buyer == assessed for t in state.recovering):
        return state, None
    return CareCut(after, offer, state.recovering + (offer,)), receipt


def separated(rows=LOCKED):
    """Keep a dispatch boundary across the two bids even on a withdrawn branch."""
    rows = tuple(rows)
    barriers = {v.route.barrier for v in rows if v.item == "Ada"}
    distinct = next(i for i in range(len(barriers) + 1) if i not in barriers)
    return tuple(v._replace(route=v.route._replace(barrier=distinct))
                 if v.item == "Ben" and v.route.barrier in barriers else v for v in rows)


def packet_charge(width, mask, *, cold=False):
    """Replace only the 26 named visits in the existing locked packet price.
    Reserve the distinct new SL3 and SL5 calls even when the offer may lapse.
    """
    # The recovery journal itself uses the registered order above.
    if __package__:
        from . import test_m7_locked_recovery as journal
    else:
        import test_m7_locked_recovery as journal
    work, _, _ = journal.locked.collision(
        journal.IMAGE, None if cold else journal.READER, journal.TARIFF,
        pre_cuts=0, fold_cuts=0, guard=1, extra=0, widths=(width, width))
    if work.live != len(LOCKED):
        raise ValueError("owner quote changed")
    return work.total - work.live + len(chunks(separated(), mask)) + 2


class OwnerRuns(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        # Use the same reservations as the unlinked and linked §9.5 controls.
        costs = ((limits.table(limits.CAPACITY, "Campaign probe")[:-1], 3),
                 (limits.table(limits.CAPACITY, "Additional simultaneous action")[:-2], 2))
        cls.load = limits.total(limits.Load(*map(int, row[j:j+3]))
                                for rows, j in costs for row in rows)

    def test_locked_control_default_and_false_joins(self):
        self.assertEqual(Counter(v.probe for v in LOCKED), dict(pressure.LIVE))
        self.assertEqual(len(REGISTRY), 26)
        self.assertEqual(self.load, (16, 49, 14))
        self.assertEqual(len(chunks(LOCKED, 0)), 26)
        self.assertEqual((len(pressure.GROUPS) + FIXED + 26, FIXED + 26), (79, 59))
        self.assertEqual(chunks(LOCKED, BLOCKED), chunks(LOCKED, 0))
        self.assertEqual(chunks(LOCKED, ALL), chunks(LOCKED, ALL ^ BLOCKED))
        self.assertEqual(len(chunks(LOCKED, ALL)), 18)
        for i, (left, right) in enumerate(TRIAL):
            self.assertEqual(len(chunks(LOCKED, 1 << i)), 26 if 1 << i & BLOCKED else 25)
            self.assertEqual(REGISTRY[left].route == REGISTRY[right].route,
                             not bool(1 << i & BLOCKED))

    def test_clock_aliases_keep_one_clinic_and_original_occurrences(self):
        mixed = tuple(v._replace(route=v.route._replace(instant=(4, n, 3*n)))
                      for n, v in enumerate(LOCKED, 1))
        groups = chunks(mixed, ALL)
        self.assertEqual(tuple(v for g in groups for v in g), mixed)
        self.assertEqual(len(groups), len(chunks(LOCKED, ALL)))
        self.assertEqual(clinic_for(groups), clinic_for(chunks(LOCKED, ALL)))
        self.assertEqual(instant_key((99, 56, 60)), (99, 14, 15))
        self.assertEqual(instant_key((100, 0, 65536)), (100, 0, 1))
        for malformed in ((0, 0, 0), (1, 6, 5), (1, -1, 2), (1, True, 3),
                          (1, 2, 3.0), (1, 2), [1, 2, 3]):
            with self.assertRaises(ValueError):
                instant_key(malformed)

    def test_every_boundary_pattern_and_prefix(self):
        scalar = trace((v,) for v in LOCKED)
        ideal, checked = Counter(), Counter()
        for mask in range(ALL + 1):
            groups = chunks(LOCKED, mask)
            self.assertEqual(trace(groups), scalar)
            self.assertEqual(len(groups), 26 - bin(mask & ~BLOCKED).count("1"))
            ideal[59 - bin(mask).count("1")] += 1
            checked[FIXED + len(groups)] += 1
        self.assertEqual(ideal, {59-i: comb(11, i) for i in range(12)})
        self.assertEqual(checked, {59-i: 8 * comb(8, i) for i in range(9)})
        for counts, expected in ((ideal, (1, 1981)), (checked, (0, 1752))):
            self.assertEqual(tuple(sum(n for cost, n in counts.items() if cost <= cap)
                                   for cap in (48, 56)), expected)

    def test_every_route_change_and_intervening_call_ends_a_run(self):
        changes = dict(world=2, branch=2, revision=2, realm=1, step=10, instant=(4, 2, 5), generation=2,
                       attempt=1, issuer="guest", barrier=1)
        for left, right in TRIAL:
            a, b = REGISTRY[left], REGISTRY[right]
            for key, value in changes.items():
                changed = b._replace(route=b.route._replace(**{key: value}))
                self.assertEqual(chunks((a, changed), ALL), [[a], [changed]])
            between = REGISTRY["interrupt"]
            self.assertEqual(chunks((a, between, b), ALL), [[a], [between], [b]])
        for bad in (a._replace(item="unknown"), a._replace(probe=42),
                    a._replace(route=a.route._replace(phase="4a")),
                    a._replace(route=a.route._replace(branch=True)),
                    a._replace(route=a.route._replace(realm=False)),
                    a._replace(route=a.route._replace(instant=(4, 1, 0))),
                    a._replace(route=a.route._replace(owner="SL3")),
                    a._replace(route=a.route._replace(kernel="ticket"))):
            with self.assertRaises(ValueError):
                chunks((bad,), ALL)
        for mask in (True, -1, ALL + 1):
            with self.assertRaises(ValueError):
                chunks(LOCKED, mask)

    def test_serial_competition_retry_and_corrected_replay(self):
        for withdrawn, winner in (((), "Ada"), (("Ada", "seam"), "Ben")):
            rows = LOCKED + (REGISTRY[winner], REGISTRY["freight"])
            log = trace(chunks(rows, ALL), withdrawn)
            self.assertEqual(log, trace(((v,) for v in rows), withdrawn))
            self.assertEqual(len(chunks(rows, ALL)), 20)
            outcomes = {v.item: result for v, result, *_ in log}
            patients, alternative = outcomes["care"]
            self.assertEqual(patients, (winner,))
            if withdrawn:
                self.assertIsNone(alternative)
            else:
                self.assertEqual(alternative.cost.minor, 4)
                self.assertNotEqual(alternative.buyer, winner)
            self.assertEqual(outcomes["footing"], "seam" not in withdrawn)
            _, _, clinic, grain, *_ = log[-1]
            self.assertEqual((len(clinic.history), clinic.catalysts, clinic.earnings), (1, 0, 3))
            self.assertEqual((grain.source, grain.stock), (4, (2, 0)))
            self.assertEqual(log[-2][1], clinic.history[0])
        # A different input order must change the winning ticket.
        rows = REGISTRY["Ben"], REGISTRY["Ada"]
        self.assertEqual(trace(chunks(rows, ALL))[-1][2].history[0].ticket.buyer, "Ben")

    def test_registered_width_and_callback_boundaries(self):
        key = "SO1", "recipient"
        for width, cost in ((1, 54), (2, 52), (3, 52), (4, 51)):
            table = {**WIDTH, key: width}
            self.assertEqual(FIXED + len(chunks(LOCKED, 0, table)), 59)
            self.assertEqual(FIXED + len(chunks(LOCKED, ALL, table)), cost)
        for width in (None, True, 0, 5):
            with self.assertRaises(ValueError):
                chunks(LOCKED, ALL, {**WIDTH, key: width})
        # Simulate the existing SL5 consumer required between the tickets.
        # It closes the SL3 run even when all candidate bits are set.
        before = (REGISTRY["Ada"], REGISTRY["care"], REGISTRY["Ben"])
        self.assertEqual(len(chunks(before, ALL)), 3)
        callback = REGISTRY["interrupt"]
        at = LOCKED.index(REGISTRY["guest"])
        rows = LOCKED[:at] + (callback,) + LOCKED[at:]
        # Pay both the callback dispatch and the lost partial chunk.
        self.assertEqual(FIXED + len(chunks(rows, ALL)), 53)
        self.assertEqual(trace(chunks(rows, ALL)), trace((v,) for v in rows))

    def test_losing_buyer_accepts_fresh_ordinary_terms_only_with_separate_credit(self):
        i = LOCKED.index(REGISTRY["Ada"])
        for first, second in permutations(("Ada", "Ben")):
            bids = REGISTRY[first], REGISTRY[second]
            rows = separated(LOCKED[:i] + bids + LOCKED[i+2:])
            for withdrawn in ((), (first,), (second,), (first, second)):
                state = primary(chunks(rows, ALL), withdrawn)
                self.assertEqual(state, primary(chunks(rows, 0), withdrawn))
                present = [b for b in (first, second) if b not in withdrawn]
                self.assertEqual([t.buyer for t in state.recovering], present[:1])
                self.assertEqual(state.clinic.earnings, 3 if present else 0)
                self.assertEqual(state.clinic.dressings, 1)
                if withdrawn:
                    self.assertIsNone(state.offer)
                    continue
                order = state.offer
                self.assertEqual((order.buyer, order.sequence, order.route, order.cost.minor),
                                 (second, 2, "ordinary care", 4))
                wrong = replace(order, buyer=first)
                for approval, patient, echo in ((None, second, None), (wrong, second, None),
                                                 (order, second, wrong), (order, first, None),
                                                 (order, None, None)):
                    self.assertEqual(ordinary(state, approval, assessed=patient, funded=True, echo=echo),
                                     (state, None))
                after, receipt = ordinary(state, order, assessed=second, funded=True)
                self.assertEqual(receipt, services.Receipt(order, 4))
                self.assertEqual(after.recovering, state.recovering + (order,))
                self.assertEqual((after.clinic.earnings, after.clinic.dressings,
                                  after.clinic.catalysts, after.clinic.pr1), (7, 0, 0, 3))
                self.assertEqual(dict(after.clinic.balances), {first: 7, second: 6})
                self.assertEqual(after.clinic.history, state.clinic.history + (receipt,))
                self.assertEqual(ordinary(after, order, assessed=None, funded=True), (after, receipt))
                with self.assertRaisesRegex(ValueError, "without care"):
                    ordinary(after._replace(recovering=state.recovering), order,
                             assessed=second, funded=True)

    def test_clinic_changes_after_quote_never_undo_winner_or_start_unpaid_care(self):
        state = primary(chunks(separated(), 0))
        clinic, order, _ = state
        for changed in (clinic.set_online(False), clinic.set_online(False).set_online(True),
                        replace(clinic, dressings=0), replace(clinic, tick=order.expires),
                        replace(clinic, balances=(("Ada", 7), ("Ben", 3))),
                        replace(clinic, slots=(clinic.slots[0], ("other", 1)))):
            current = state._replace(clinic=changed)
            self.assertEqual(ordinary(current, order, assessed="Ben", funded=True), (current, None))
            self.assertEqual(changed.history, clinic.history)

    def test_fallback_keeps_its_opening_and_single_pass_withdrawals(self):
        rows = separated()
        local = primary(chunks(rows, ALL))
        for field in ("world", "branch", "realm", "generation", "revision", "step"):
            changed = tuple(v._replace(route=v.route._replace(**{field: 2})) for v in rows)
            other = primary(chunks(changed, ALL))
            self.assertNotEqual(other.offer, local.offer)
            self.assertEqual(ordinary(other, local.offer, assessed="Ben", funded=True), (other, None))
            paid, receipt = ordinary(other, other.offer, assessed="Ben", funded=True)
            self.assertIsNotNone(receipt)
            self.assertEqual(ordinary(paid, local.offer, assessed="Ben", funded=True), (paid, None))
            mixed = tuple(v if v.item != "care" else REGISTRY["care"] for v in changed)
            with self.assertRaisesRegex(ValueError, "mixed clinic"):
                primary(chunks(mixed, ALL))
        for withdrawn in (("Ada",), ("Ben",), ("Ada", "Ben")):
            state = primary(((v,) for v in rows), iter(withdrawn))
            self.assertEqual(state, primary(chunks(rows, ALL), withdrawn))
            self.assertIsNone(state.offer)

    def test_ticket_separation_preserves_existing_boundaries(self):
        a, b = REGISTRY["Ada"], REGISTRY["Ben"]
        for barrier in (0, 1, 2):
            left = a._replace(route=a.route._replace(barrier=barrier))
            for right in (b, b._replace(route=b.route._replace(barrier=barrier))):
                rows = separated((left, right))
                self.assertEqual(len(chunks(rows, ALL)), 2)
                self.assertEqual(separated(rows), rows)
                if left.route.barrier != right.route.barrier:
                    self.assertEqual(rows, (left, right))

    def test_full_packet_with_fallback_reserves_each_limit_before_mutation(self):
        state = primary(chunks(separated(), 0))
        price = packet_charge(32, 0)
        self.assertEqual(price, 48)
        full = (8, 8, 8, 7, 1)
        cut = limits.FUNDED._replace(other=limits.Load(32, 15, 0))
        funded = fits(self.load, "ML", price, full, cut)
        self.assertTrue(funded)
        after, receipt = ordinary(state, state.offer, assessed="Ben", funded=funded)
        self.assertEqual(receipt, services.Receipt(state.offer, 4))
        self.assertEqual(after.clinic.earnings, 7)
        for records, charges, extra in (
                (full, cut, (1,)), (full + (1,), cut, ()),
                (full, cut._replace(other=limits.Load(33, 15, 0)), ()),
                (full, cut._replace(other=limits.Load(32, 16, 0)), ()),
                (full, cut._replace(other=limits.Load(32, 15, 1)), ()),
                (full, cut._replace(held=1), ()), (full, cut._replace(staging=1791), ())):
            funded = fits(self.load, "ML", price, records, charges, extra)
            self.assertFalse(funded)
            self.assertEqual(ordinary(state, state.offer, assessed="Ben", funded=funded), (state, None))
        # Two units already spent in the separate recovery incident leave no
        # room for this extra sale on MC. Do not erase that prefix on restart.
        for tier, prior in (("ML", 2), ("DL", 10)):
            self.assertTrue(fits(self.load, tier, price - 2, full, extra_wu=(prior,)))
            self.assertFalse(fits(self.load, tier, price, full, extra_wu=(prior,)))
            two = REQUEST["host", "guest"] | REQUEST["Maren", "Kit"]
            self.assertTrue(fits(self.load, tier, packet_charge(32, two), full, extra_wu=(prior,)))

    def test_no_ticket_join_in_the_accepted_continuation(self):
        rows = separated()
        forced = BLOCKED | REQUEST["Ada", "Ben"]
        scalar = trace(chunks(rows, 0))
        counts = Counter()
        for mask in range(ALL + 1):
            groups = chunks(rows, mask)
            self.assertEqual(trace(groups), scalar)
            self.assertEqual(len(groups), 26 - bin(mask & ~forced).count("1"))
            counts[len(groups)] += 1
        self.assertEqual(counts, {26-i: 16 * comb(7, i) for i in range(8)})
        for width, low, high in ((32, 41, 48), (24, 45, 52), (16, 49, 56), (12, 55, 62)):
            self.assertEqual((packet_charge(width, ALL), packet_charge(width, 0)), (low, high))
        self.assertEqual(packet_charge(32, ALL, cold=True), 61)
        # A single proven non-clinic join could pay one extra callback at width 32.
        self.assertEqual(packet_charge(32, REQUEST["host", "guest"]) + 1, 48)
        self.assertEqual(packet_charge(32, REQUEST["Ada", "Ben"]) + 1, 49)

    def test_extra_work_and_live_reservations(self):
        wu = FIXED + len(chunks(LOCKED, ALL))
        self.assertEqual(wu, 51)
        for profile in ("ML", "DL"):
            self.assertFalse(fits(self.load, profile, 59, ()))
        self.assertFalse(fits(self.load, "ML", wu, ()))
        issuers = (8, 8, 8, 8)
        full = limits.FUNDED._replace(other=limits.Load(80, 207, 0), held=1, retiring=(0,))
        self.assertTrue(fits(self.load, "DL", wu, issuers, full, (2, 3)))
        self.assertFalse(fits(self.load, "DL", wu, issuers, full, (2, 3, 1)))
        self.assertFalse(fits(self.load, "DL", wu, issuers + (1,), full))
        for overflow in (full._replace(other=limits.Load(81, 207, 0)),
                         full._replace(other=limits.Load(80, 208, 0)),
                         full._replace(other=limits.Load(80, 207, 1)),
                         full._replace(retiring=()), full._replace(staging=1791)):
            self.assertFalse(fits(self.load, "DL", wu, issuers, overflow))


if __name__ == "__main__":
    unittest.main()
