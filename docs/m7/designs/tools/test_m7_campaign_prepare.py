"""S102 clinic control for sharing pure preparation inside one replay attempt.

Compare every prefix to the independent Clinic.fill oracle. Counters describe
three implementations of a synthetic recipe fold, not the oracle's internal
work, native allocations, governor charges or elapsed time. Inputs are already
decoded and resolve to one provider in one immutable Valley catalogue.
"""
from collections import Counter
from dataclasses import dataclass, replace
from itertools import product
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from . import test_m7_services as service
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_services as service


def mask(names):
    return sum(1 << service.ALL.index(name) for name in names)


HEAL, VISIT, PLAIN = "healing", service.VISIT, "ordinary care"
# Checked cook ordinals within this root. Each contribution is a required
# permission mask followed by price, PR1, catalyst and dressing per whole lot.
ROUTES = (HEAL, VISIT, PLAIN)
TREAT = (mask((HEAL,)), 3, 2, 1, 0)
RECIPES = ((TREAT,), (TREAT, (mask(("travel",)), 0, 1, 0, 0)), ((0, 4, 0, 0, 1),))

SPAN = 2048
CONTROL = Struct("<QII")  # tick, world mask, occupied entries
ENTRY = Struct("<7I4x")  # ordinal, required, admitted, price, PR1, catalyst, dressing
SLOTS = 2
SCRATCH = CONTROL.size + SLOTS * ENTRY.size
# Direct addressing is possible only in the small, fixed Valley fixture.
# Keep the full tick and eight-bit policy. A zero price marks an empty row.
SMALL_CONTROL = Struct("<QB")
SMALL_ENTRY = Struct("<5B")  # required, price, PR1, catalyst, dressing
SMALL_SCRATCH = SMALL_CONTROL.size + len(ROUTES) * SMALL_ENTRY.size


def narrow_enough(recipes):
    """Cook-time check over the complete input bounds, before selecting a layout."""
    if len(recipes) != len(ROUTES):
        return False
    for recipe in recipes:
        if not recipe or any(len(row) != 5 or any(type(v) is not int or not 0 <= v <= 255
                                                   for v in row) for row in recipe):
            return False
        if not sum(row[1] for row in recipe) or any(sum(col) > 255 for col in tuple(zip(*recipe))[1:]):
            return False
    return True


SMALL_OK = narrow_enough(RECIPES)


@dataclass(frozen=True)
class Request:
    approved: service.Ticket
    recipient: str = "Ada"
    disclose: bool = True
    confirmed: bool = True
    submitted: object = None
    before: object = None  # preceding ordered owner change, after static preparation

    def __post_init__(self):
        if type(self.confirmed) is not bool or type(self.disclose) is not bool:
            raise ValueError("invalid authorization")

    @property
    def ticket(self):
        return self.approved if self.submitted is None else self.submitted


def oracle(start, calls):
    """Reference grants and per-recipient reads, including denied and retry rows."""
    trace = []
    clinic = start
    for call in calls:
        if call.before:
            clinic = call.before(clinic)
        receipt = None
        if call.confirmed:
            clinic, receipt = clinic.fill(call.approved, call.submitted)
        view = receipt if call.disclose and call.recipient == call.approved.buyer else None
        trace.append((clinic, receipt, view))
    return trace


def prepare(ordinal, world, table, count):
    """No ticket, observation, reservation or mutable clinic state in a proposal."""
    if table is not None:
        count["probes"] += 1
        tick, policy, used = CONTROL.unpack_from(table)
        for i in range(used):
            entry = ENTRY.unpack_from(table, CONTROL.size + i * ENTRY.size)
            count["comparisons"] += 1
            if entry[0] == ordinal:
                count["hits"] += 1
                return entry

    count["builds"] += 1
    required = price = power = catalysts = dressings = 0
    for need, minor, pr1, catalyst, dressing in RECIPES[ordinal]:
        count["contributions"] += 1
        required |= need
        price += minor
        power += pr1
        catalysts += catalyst
        dressings += dressing
    entry = ordinal, required, int(required & world == required), price, power, catalysts, dressings
    if table is not None:
        if used == SLOTS:
            count["spills"] += 1
        else:
            count["inserts"] += 1
            ENTRY.pack_into(table, CONTROL.size + used * ENTRY.size, *entry)
            CONTROL.pack_into(table, 0, tick, policy, used + 1)
    return entry


def direct(ordinal, world, table, count):
    """One probe per request. Only terms are reused, never an access decision."""
    offset = SMALL_CONTROL.size + ordinal * SMALL_ENTRY.size
    required, price, power, catalysts, dressings = SMALL_ENTRY.unpack_from(table, offset)
    count["probes"] += 1
    if not price:
        entry = prepare(ordinal, world, None, count)
        SMALL_ENTRY.pack_into(table, offset, entry[1], *entry[3:])
        count["inserts"] += 1
        return entry
    count["hits"] += 1
    return ordinal, required, int(required & world == required), price, power, catalysts, dressings


def settle(clinic, call, proposal):
    """Independent one-lot grant. Every retry and live check stays in input order."""
    t = call.ticket
    if not call.confirmed:
        return clinic, None
    call.approved.validate()
    if call.submitted is not None:
        t.validate()
    if t != call.approved or t.scope != clinic.scope:
        return clinic, None
    for prior in clinic.history:
        if t.key == prior.ticket.key:
            if prior.ticket != t:
                raise ValueError("ticket reused with different terms")
            return clinic, prior

    if proposal is None:
        raise ValueError("invalid request")
    ordinal, required, admitted, price, power, catalysts, dressings = proposal
    funds = dict(clinic.balances)
    if t.buyer not in funds or not 0 < t.sequence < 2**64 or not 0 <= t.slot < len(clinic.slots):
        raise ValueError("invalid request")
    if (not admitted or ROUTES[ordinal] != t.route or t.selection != clinic.allowed
            or t.generation != clinic.generation or t.revision != clinic.revision
            or t.expires != clinic.closes or clinic.tick >= t.expires or not clinic.online
            or (required and not clinic.licensed)
            or (t.route == VISIT and any(required & ~mask(p) for p in clinic.permits))
            or clinic.slots[t.slot] is not None or funds[t.buyer] < price
            or t.cost != service.Cost(price, power, catalysts, dressings)
            or power > clinic.pr1 or catalysts > clinic.catalysts or dressings > clinic.dressings):
        return clinic, None

    funds[t.buyer] -= price
    slots = list(clinic.slots)
    slots[t.slot] = t.key
    receipt = service.Receipt(t, price)
    return replace(clinic, revision=clinic.revision + 1, slots=tuple(slots),
                   balances=tuple(funds.items()), earnings=clinic.earnings + price,
                   pr1=clinic.pr1 - power, catalysts=clinic.catalysts - catalysts,
                   dressings=clinic.dressings - dressings,
                   passages=clinic.passages + ((t.key,) if t.route == VISIT else ()),
                   history=clinic.history + (receipt,)), receipt


def attempt(start, calls, *, grouped=True, staging=SPAN - SCRATCH, compact=False):
    """One tick and attempt. The caller prices all other staging including alignment.

    Only the packed table occupies incremental logical scratch. Traces and
    counters are external test instrumentation. Never return the table.
    """
    if type(staging) is not int or not 0 <= staging <= SPAN:
        raise ValueError("unfunded owner staging")
    world = mask(start.allowed)
    table = None
    if compact and grouped and SMALL_OK and staging + SMALL_SCRATCH <= SPAN:
        table = bytearray(SMALL_SCRATCH)
        SMALL_CONTROL.pack_into(table, 0, start.tick, world)
    elif not compact and grouped and staging + SCRATCH <= SPAN:
        table = bytearray(SCRATCH)
        CONTROL.pack_into(table, 0, start.tick, world, 0)
    counts = {route: Counter() for route in ROUTES}
    trace = []
    clinic = start
    for call in calls:
        route = call.ticket.route
        if route in ROUTES:
            count = counts[route]
            lookup = direct if compact and table is not None else prepare
            proposal = lookup(ROUTES.index(route), world, table, count)
        else:
            # Match the serial rejection path. An unrecognized echo has no ordinal.
            count = counts.setdefault(None, Counter())
            count["unresolved"] += 1
            proposal = None
        if call.before:
            clinic = call.before(clinic)
        if (clinic.scope, clinic.tick, clinic.generation, clinic.allowed) != (
                start.scope, start.tick, start.generation, start.allowed):
            raise ValueError("restart from a new cut")
        count["serial"] += 1
        clinic, receipt = settle(clinic, call, proposal)
        count["reads"] += 1
        visible = None
        if receipt and receipt.ticket.buyer == call.recipient and call.disclose:
            visible = receipt
        trace.append((clinic, receipt, visible))
    return trace, counts


class CampaignPreparation(unittest.TestCase):
    def setUp(self):
        self.start = service.Clinic.stocked(service.ALL).set_permits(service.ALL, service.ALL)
        self.a = Request(self.start.quote("Ada", 1, 0, VISIT))
        self.b = Request(self.start.quote("Ben", 1, 1, VISIT), "Ben")

    def compare(self, calls, start=None, staging=SPAN - SCRATCH):
        start = start or self.start
        expected = oracle(start, calls)
        scalar, old = attempt(start, calls, grouped=False, staging=staging)
        grouped, new = attempt(start, calls, staging=staging)
        compact, _ = attempt(start, calls, staging=staging, compact=True)
        self.assertEqual(scalar, expected)
        self.assertEqual(grouped, expected)
        self.assertEqual(compact, expected)
        for route in ROUTES:
            n = sum(c.ticket.route == route for c in calls)
            self.assertEqual(old[route]["builds"], n)
            for counts in old, new:
                self.assertEqual((counts[route]["serial"], counts[route]["reads"]), (n, n))
                self.assertEqual(counts[route]["hits"] + counts[route]["builds"], n)
        return grouped, old, new

    def test_competing_tickets_and_four_cold_corrections(self):
        for winner, other in ((self.a, self.b), (self.b, self.a)):
            for confirmed in True, False:
                calls = (replace(winner, confirmed=confirmed), other)
                trace, old, new = self.compare(calls)
                expected = winner if confirmed else other
                end = trace[-1][0]
                self.assertEqual((end.pr1, end.catalysts, end.passages, end.earnings),
                                 (2, 0, (expected.ticket.key,), 3))
                self.assertEqual(end.history, (service.Receipt(expected.ticket, 3),))
                self.assertEqual(old[VISIT], Counter(builds=2, contributions=4, serial=2, reads=2))
                self.assertEqual(new[VISIT], Counter(probes=2, comparisons=1, inserts=1, hits=1,
                                                      builds=1, contributions=2, serial=2, reads=2))
        self.assertEqual(self.start.history, ())

    def test_all_world_masks_and_transitive_inputs(self):
        for bits in range(256):
            allowed = tuple(p for i, p in enumerate(service.ALL) if bits & (1 << i))
            start = service.Clinic.stocked(allowed).set_permits(allowed, allowed)
            for route in ROUTES:
                t = replace(self.start.quote("Ada", 1, 0, route), selection=allowed,
                            revision=start.revision)
                trace, _, new = self.compare((Request(t, confirmed=False), Request(t)), start)
                self.assertEqual(bool(trace[-1][1]), service.requires(route) <= set(allowed))
                self.assertEqual(new[route]["hits"], 1)

    def test_late_change_invalidates_grant_even_on_hit(self):
        # Hold the revision constant for individual checks, then test a
        # closed-and-reopened provider whose terms look identical.
        for change in (lambda c: replace(c, permits=(service.ALL, service.SELECTIVE)),
                       lambda c: replace(c, permits=(service.SELECTIVE, service.ALL)),
                       lambda c: c.set_online(False).set_online(True),
                       lambda c: replace(c, licensed=False), lambda c: replace(c, pr1=2),
                       lambda c: replace(c, catalysts=0), lambda c: replace(c, slots=(None, ("Ada", 7))),
                       lambda c: replace(c, balances=(("Ada", 10), ("Ben", 2)))):
            calls = replace(self.a, confirmed=False), replace(self.b, before=change)
            trace, _, new = self.compare(calls)
            self.assertEqual(trace[-1], (change(self.start), None, None))
            self.assertEqual(new[VISIT]["hits"], 1)
        expired = replace(self.start, tick=self.a.ticket.expires)
        self.assertEqual(self.compare((self.a, self.b), expired)[0][-1], (expired, None, None))

    def test_corrected_winner_replaces_effects_and_replays_following_tick_cold(self):
        # Both inputs were present in prediction. A correction withdraws
        # Ada's approval. Replay Ben's retry and Ada's next grant from scratch.
        predicted, _, _ = self.compare((self.a, self.b))
        old = replace(predicted[-1][0], tick=1)
        trial, _, _ = self.compare((self.b,), old)
        self.assertIsNone(trial[-1][1])
        corrected, _, _ = self.compare((replace(self.a, confirmed=False), self.b))
        restored = replace(corrected[-1][0], tick=1)
        ordinary = Request(restored.quote("Ada", 2, 0, PLAIN))
        final, _, counts = self.compare((self.b, ordinary), restored)
        self.assertEqual(counts[VISIT]["builds"], 1)
        self.assertEqual(final[0][1], corrected[-1][1])
        end = final[-1][0]
        self.assertEqual(end.history, (service.Receipt(self.b.ticket, 3),
                                       service.Receipt(ordinary.ticket, 4)))
        self.assertEqual((end.passages, end.slots, end.earnings),
                         ((self.b.ticket.key,), (ordinary.ticket.key, self.b.ticket.key), 7))

    def test_conflicting_retries_and_malformed_tickets_fail_even_on_hit(self):
        for ticket in (replace(self.a.ticket, slot=1), replace(self.a.ticket, sequence=True),
                       replace(self.b.ticket, route="missing"), replace(self.a.ticket, route="missing"),
                       replace(self.b.ticket, slot=-1), replace(self.b.ticket, sequence=0)):
            calls = self.a, Request(ticket)
            self.reject(calls)
        # A well-typed echo must not normalize a malformed prior approval.
        self.reject((self.a, Request(replace(self.a.ticket, sequence=True), submitted=self.a.ticket)))
        for flag in ("confirmed", "disclose"):
            with self.assertRaisesRegex(ValueError, "authorization"):
                replace(self.a, **{flag: "no"})
        self.assertEqual(self.start.history, ())

    def reject(self, calls):
        with self.assertRaises(ValueError) as expected:
            oracle(self.start, calls)
        for grouped, compact in ((False, False), (True, False), (True, True)):
            with self.assertRaisesRegex(ValueError, str(expected.exception)):
                attempt(self.start, calls, grouped=grouped, compact=compact)

    def test_new_scope_aborts_the_attempt_and_foreign_retry_is_silent(self):
        for field in ("world", "branch", "realm", "provider"):
            scope = replace(self.start.scope, **{field: "other"})
            foreign = Request(replace(self.a.ticket, scope=scope))
            trace, _, _ = self.compare((foreign, self.a, foreign))
            self.assertEqual(trace[0], (self.start, None, None))
            self.assertEqual(trace[2], (trace[1][0], None, None))
            with self.assertRaisesRegex(ValueError, "new cut"):
                attempt(self.start, (replace(self.a, before=lambda c: replace(c, scope=scope)),))
        echo = replace(self.a, submitted=replace(self.a.ticket, route="missing"))
        trace, _, counts = self.compare((echo, self.a))
        self.assertEqual(trace[0], (self.start, None, None))
        self.assertEqual(counts[None], Counter(unresolved=1, serial=1, reads=1))

    def test_retry_rechecks_recipient_and_does_not_reissue(self):
        calls = (self.a, replace(self.a, recipient="Ben"), replace(self.a, disclose=False),
                 replace(self.a, before=lambda c: c.set_online(False)),
                 replace(self.a, submitted=self.b.ticket))
        trace, _, _ = self.compare(calls)
        paid = service.Receipt(self.a.ticket, 3)
        self.assertEqual([view for _, _, view in trace], [paid, None, None, paid, None])
        self.assertEqual(trace[-1][0].history, (paid,))
        self.assertEqual(trace[-1][0].passages, (self.a.ticket.key,))

    def test_distinct_and_full_table_does_not_evict_or_drop(self):
        heal = Request(self.start.quote("Ada", 1, 0, HEAL))
        care = Request(self.start.quote("Ben", 2, 1, PLAIN))
        for calls in ((heal, self.b), (heal, self.b, care, care)):
            _, old, new = self.compare(calls)
            total = sum(new.values(), Counter())
            n = len(calls)
            self.assertEqual(total, Counter(builds=n, contributions=n + 1, serial=n, reads=n,
                                            probes=n, comparisons=1 + 2 * (n - 2), inserts=2,
                                            **({"spills": 2} if n == 4 else {})))
            self.assertEqual(new[PLAIN]["builds"], old[PLAIN]["builds"])
        # Bring the third key back with fresh, explicitly accepted ordinary terms.
        after, _ = self.start.fill(heal.ticket)
        fresh = Request(after.quote("Ben", 3, 1, PLAIN), "Ben")
        trace, _, new = self.compare((heal, self.b, care, fresh, heal))
        self.assertEqual((trace[-1][0].earnings, trace[-1][0].dressings), (7, 0))
        self.assertEqual((new[PLAIN]["spills"], new[HEAL]["hits"]), (2, 1))

    def test_ordered_route_sequences_and_scratch_boundaries(self):
        self.assertEqual((CONTROL.size, ENTRY.size, SCRATCH, SPAN - SCRATCH), (16, 32, 80, 1968))
        for routes in product(ROUTES, repeat=4):
            calls = tuple(Request(self.start.quote(("Ada", "Ben")[i % 2], i + 1, i % 2, r))
                          for i, r in enumerate(routes))
            self.compare(calls)
        for staging in (1969, 2048):
            _, old, new = self.compare((self.a, self.b), staging=staging)
            self.assertEqual(old, new)
        with self.assertRaisesRegex(ValueError, "unfunded"):
            attempt(self.start, (self.a,), staging=2049)
        for change in (lambda c: replace(c, tick=c.tick + 1), lambda c: c.migrate(service.SELECTIVE)):
            with self.assertRaisesRegex(ValueError, "new cut"):
                attempt(self.start, (self.a, replace(self.b, before=change)))
        self.assertEqual(self.start.history, ())

    def test_direct_layout_preserves_every_route_and_checks_bounds_before_use(self):
        self.assertTrue(SMALL_OK)
        self.assertEqual((SMALL_SCRATCH, SPAN - SMALL_SCRATCH), (24, 2024))
        self.assertEqual(10 * SMALL_SCRATCH, 3 * SCRATCH)
        for total in (255, 256):
            for field in range(1, 5):
                extra = [0] * 5
                extra[field] = total - TREAT[field]
                self.assertEqual(narrow_enough(((TREAT, extra), *RECIPES[1:])), total == 255)
        for bad in ((256, 1, 1, 0, 0), (0, 0, 1, 0, 0), (0, 1, -1, 0, 1), (0, True, 1, 1, 1)):
            self.assertFalse(narrow_enough(((bad,), *RECIPES[1:])))
        calls = tuple(Request(self.start.quote("Ada", i+1, 0, route))
                      for i, route in enumerate(ROUTES)) * 4
        expected = oracle(self.start, calls)
        for compact, staging, builds in ((False, 1968, 6), (True, 2024, 3), (True, 2025, 12)):
            trace, counts = attempt(self.start, calls, compact=compact, staging=staging)
            self.assertEqual(trace, expected)
            total = sum(counts.values(), Counter())
            self.assertEqual((total["builds"], total["serial"], total["reads"]), (builds, 12, 12))


if __name__ == "__main__":
    unittest.main()
