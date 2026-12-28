"""Late S108 incident with an actual saved locator prefix. Independent sensitivity.

Both peers pre-approve this exact build and retain the source, old receipt
bytes, private results, service cut and recovery space. A funded directory is
384 B per enabled peer. Per-peer logical query results occupy 332 B, before
identity metadata, alignment, reader pins, overlap and rollback. No ORD1
lease or new construction during recovery. Charge one additional WU for
selection and validation. An independent hypothetical scan tariff charges
one WU per 1–4 consecutive original D32 directory rows. No address table
or live owner joins follow from that permission. Private peer comparisons
also pin the ordinary growth recipe and full material projection against
off-step scalar controls. No device timing or deployment approval.
"""
from copy import deepcopy
from dataclasses import astuple, fields, replace
from pathlib import Path
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_prefix_resume as prefix, test_m7_owner_dispatch as dispatch
    from . import test_m7_native_fold as native
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_prefix_resume as prefix, test_m7_owner_dispatch as dispatch
    import test_m7_native_fold as native


j, owners, service = prefix.j, prefix.owners, prefix.service
p = j.locked.pressure
REQUESTS = p.GROUPS
ALL = (1 << len(REQUESTS)) - 1
SOURCE = j.locked.pin(j.IMAGE)
KERNELS = prefix.KERNELS
# Independent comparison bytes for the test, not an address table used by the
# implementation. The fixture places the definitions in exact request order.
EXPECTED = tuple(j.IMAGE.data[start:start+n] for _, _, start, n in j.IMAGE.directory)
RESULT_BYTES = sum(map(len, EXPECTED))
FULL = j.limits.FUNDED._replace(other=j.limits.Load(32, 15, 0), commands=32)
# P0 and freeze, one name walk, mixed validation, SL3 sale and SL5 assessment.
PRICES = (1, 1, 1, 1, 1, 1)
WORK, PREP, FOLD = service.quote(None, j.TARIFF)  # off-step, no active address credit
_COST_PIN = (WORK, PREP, FOLD, PRICES, prefix.OPERATIONS, prefix.EXTRA)


class Growth(NamedTuple):
    """Ordinary BS1 inputs on this build, including lanes with zero opening mass."""
    quantum: int
    rates: tuple
    interactions: tuple
    capacities: tuple


Q16 = 1 << 16
GROWTH = Growth(
    Q16, (Q16//2, -Q16//4, Q16//8, -Q16//16),
    ((0, -971, 0, 0), (243, 0, -333, 0), (0, 147, 0, -129), (0, 0, 151, 0)),
    tuple((6*Q16, 4*Q16, 3*Q16, 2*Q16 if key % 11 else 0) for key in range(256)))
# Only the typed data cross peers. The local implementation pin is checked
# separately and each live capacity is checked when its row is dispatched.
_CAPACITY = native.capacities
_GROWTH_PIN = GROWTH


class Terms(NamedTuple):
    slot: int
    seal: j.Seal
    epoch: int
    requests: tuple
    prefix_ops: tuple
    live: tuple
    tariff: tuple
    prices: tuple
    joins: int
    eligible: int
    directory_bytes: int
    result_bytes: int
    growth: Growth = GROWTH


class Binding(NamedTuple):
    terms: tuple
    readers: tuple  # machine-local, never a serialized grant


def provision(seal, masks, joins):
    """Independent off-step authority fixture, before any old dispatch."""
    records = tuple(Terms(slot, seal, prefix.EPOCH, REQUESTS, prefix.OPERATIONS,
                          dispatch.TERMS, j.TARIFF, PRICES, joins, mask,
                          384 if mask else 0, RESULT_BYTES)
                    for (slot, _), mask in zip(seal.peers, masks))
    return Binding(records, tuple(p.Atlas(j.IMAGE) if mask else None for mask in masks))


# Disjoint eligibility failures on the last two keys. The common continuation
# must actually perform both walks. Zero eligibility buys no address table.
MIXED = ALL ^ (1 << 18), ALL ^ (1 << 19)
LINKS = ((0, 0), (ALL, ALL), MIXED)
APPROVED = {(s, pair, mask): provision(s, pair, mask) for s in prefix.SOURCES
            for pair in LINKS for mask in (0, dispatch.JOINS)}
PACKED = {reader: reader.packed for grant in APPROVED.values()
          for reader in grant.readers if reader is not None}


class Lookup(NamedTuple):
    ordinal: int
    key: tuple
    mode: str
    payload: bytes


def current():
    return (prefix.original() and j.exact(p.GROUPS, REQUESTS) and j.exact(prefix.KERNELS, KERNELS)
            and GROWTH is _GROWTH_PIN and native.capacities is _CAPACITY
            and j.exact((native.Q, native.RATES, native.MATRIX, prefix.eco.Q,
                         prefix.eco.CAP, prefix.eco.ZERO),
                        (GROWTH.quantum, GROWTH.rates, GROWTH.interactions,
                         Q16, 8*Q16, ((0,)*4,)*4))
            and j.exact((WORK, PREP, FOLD, PRICES, prefix.OPERATIONS, prefix.EXTRA), _COST_PIN)
            and all(a is b for a, b in zip(j.locked.pin(j.IMAGE), SOURCE))
            and j.current_owners())


class ScanPermit(NamedTuple):
    terms: Terms
    kernel: str
    phase: str
    width: int
    cost: int


class ScanGrant(NamedTuple):
    peers: tuple

    @property
    def terms(self):
        return tuple(peer.terms for peer in self.peers)


def directory_row(image, i):
    """One physical directory position. Never search or repair its order."""
    row = image.directory[i]
    if type(row) is not tuple or len(row) != 4 or not j.exact(row[:2], REQUESTS[i]):
        raise ValueError("unexpected directory row")
    start = p.integer(row[2], 0, 2**32 - 1)
    size = p.integer(row[3], 4, 32)
    if (start % 4 or size % 4 or start + size > min(len(image.data), 2**32)
            or (row[:2] in ((2, "clinic"), (2, "ordinary")) and size != 20)):
        raise ValueError("invalid directory extent")
    return start, size


def activate_scan(seal):
    """Off-step verification of the original immutable generation, no index."""
    image = j.IMAGE
    if (not current() or not any(j.exact(seal, s) for s in prefix.SOURCES)
            or type(image.directory) is not tuple or type(image.data) is not bytes
            or len(image.directory) != 20 or len(REQUESTS) != 20):
        raise ValueError("missing ordered generation")
    cursor = 0
    for i in range(20):
        start, size = directory_row(image, i)
        if start != cursor:
            raise ValueError("unexpected payload layout")
        cursor += size
    if cursor != len(image.data):
        raise ValueError("unexpected payload length")
    return ScanGrant(tuple(ScanPermit(
        Terms(slot, seal, image.epoch, REQUESTS, prefix.OPERATIONS, dispatch.TERMS,
              j.TARIFF, PRICES, dispatch.JOINS, 0, 0, RESULT_BYTES),
        "D32/ordered-scan-v1", "after freeze before BS1a", 4, 1)
        for slot, _ in seal.peers))


_SCAN_PINS = tuple(activate_scan(s) for s in prefix.SOURCES)
SCANS = dict(zip(prefix.SOURCES, _SCAN_PINS))


def scan(image, first, count):
    """Single reader invocation for a bounded consecutive directory slice."""
    p.integer(first, 0, 19)
    p.integer(count, 1, min(4, 20 - first))
    if not all(a is b for a, b in zip(j.locked.pin(image), SOURCE)):
        raise ValueError("stale ordered reader")
    results = []
    for i in range(first, first + count):
        start, size = directory_row(image, i)
        results.append(Lookup(i, REQUESTS[i], "scan", image.data[start:start+size]))
    return tuple(results)


def common(seal, grant):
    """Match independently provisioned grants, even if the widths happen to tie."""
    if type(grant) is ScanGrant:
        if not current() or not any(j.exact(grant, g) for g in _SCAN_PINS):
            raise ValueError("missing scan permission")
        for (slot, _), terms in zip(seal.peers, grant.terms):
            if not j.exact((slot, seal, j.IMAGE.epoch, REQUESTS, prefix.OPERATIONS,
                            dispatch.TERMS, j.TARIFF, PRICES, dispatch.JOINS), terms[:9]):
                raise ValueError("changed scan qualification")
        return 0
    if (type(grant) is not Binding or len(grant) != 2 or not current()
            or not any(j.exact(grant, approved) for approved in APPROVED.values())):
        raise ValueError("missing activation")
    eligible = ALL
    for (slot, _), terms, reader in zip(seal.peers, grant.terms, grant.readers):
        if (not j.exact((slot, seal, j.IMAGE.epoch, REQUESTS, prefix.OPERATIONS,
                         dispatch.TERMS, j.TARIFF, PRICES), terms[:8])
                or terms.result_bytes < RESULT_BYTES):
            raise ValueError("changed qualification")
        if reader is not None:
            if type(reader) is not p.Atlas:
                raise ValueError("unfunded directory")
            p._qualify(j.IMAGE, reader)
            if PACKED.get(reader) is not reader.packed or len(reader.packed) > terms.directory_bytes:
                raise ValueError("unfunded directory")
        eligible &= terms.eligible
    return eligible


def visits(seal):
    return tuple(v for v, in prefix.bind_visits(seal, (v.item for v in j.OWNER_TEMPLATES)))


class Record(NamedTuple):
    kind: str
    values: tuple


def freeze(value):
    """Private test evidence. Preserve type distinctions through every owner write."""
    kind = type(value)
    if kind in (int, bool, bytes, str, type(None)):
        return value
    if kind is dict:
        if not all(type(k) is int and type(v) is int for k, v in value.items()):
            raise ValueError("invalid transfer or stock result")
        return Record("map", tuple(sorted(value.items())))
    if kind is tuple:
        return tuple(map(freeze, value))
    if kind in (dispatch.Observation, dispatch.State, owners.CareCut):
        return Record(kind.__name__, tuple(map(freeze, value)))
    if kind in (owners.services.Clinic, owners.services.Ticket, owners.services.Scope,
                owners.services.Cost, owners.services.Receipt, owners.arcs.Grain):
        return Record(kind.__name__, tuple(freeze(getattr(value, f.name)) for f in fields(value)))
    raise ValueError("unregistered material field")


class Material(NamedTuple):
    bank: tuple
    settlement: tuple
    observations: tuple
    final: Record


def scalar_census(permit):
    """Independent off-step control. Read all lanes from the saved opening."""
    eco = prefix.eco
    mass, detail, pins = prefix.FROZEN
    grown = tuple(eco.sweep(h, True) for h in prefix.restore_rows(mass, detail))
    closed, moved, stocked = eco.migrate(
        {h.key: h for h, _, _ in grown}, [(9, 128, 129, permit)], {},
        (Q16, 4*Q16, 8*Q16), frozen=pins)
    saved = tuple((key, closed[key].save()) for key in sorted(closed))
    effects = tuple((h.key, receipts, ceiling) for h, receipts, ceiling in grown)
    habitat = saved, moved, stocked, effects
    totals = dict(saved)
    bank = []
    for key in range(256):
        if key in totals:
            bank.append(totals[key][0])
            continue
        opening = prefix.TOTAL.unpack_from(mass, key*prefix.TOTAL.size)
        lanes = tuple((x, 0, 0, 0) for x in opening)
        result = eco.trophic(lanes, GROWTH.rates, GROWTH.capacities[key], GROWTH.interactions)
        bank.append(tuple(map(sum, result)))
    return tuple(bank), freeze(habitat)


def scalar_controls():
    """Built before the incident. A resume never redispatches a scalar job."""
    if not j.exact(tuple(map(_CAPACITY, range(256))), GROWTH.capacities):
        raise ValueError("unqualified capacity schedule")
    census = {permit: scalar_census(permit) for permit in (False, True)}
    offers, outputs, calls = {}, {}, {}
    for seal in prefix.SOURCES:
        rows = visits(seal)
        bid = owners.primary(((v,) for v in rows), prefix.WITHDRAWN[1]).offer
        offers[seal] = freeze(bid)
        for permit in (False, True):
            for paid in (False, True):
                control = dispatch.scalar(rows, withdrawn=prefix.WITHDRAWN[1], care=True,
                                          approval=bid if paid else None, permit=permit)
                outputs[seal, permit, paid] = Material(
                    *census[permit], freeze(control.prefix), freeze(control.result))
        for mask in (0, dispatch.JOINS):
            groups = dispatch.groups_for(rows, mask)
            names = tuple(tuple(v.item for v in group) for group in groups)
            cut = names.index(("care",)) + 1
            schedule = names[:cut] + tuple((name,) for name, _ in prefix.EXTRA) + names[cut:]
            calls[seal, mask] = groups, schedule, len(schedule)
    return offers, outputs, calls


_OFFERS, _OUTPUTS, _CALLS = scalar_controls()


def reference(seal, permit, ticket):
    # A stale but well-formed bid cannot activate ordinary treatment.
    paid = ticket is not None and j.exact(freeze(ticket), _OFFERS[seal])
    return _OUTPUTS[seal, permit, paid]


def dispatched(seal, joins, applied):
    return (type(applied) is dispatch.Execution and j.exact(
        (applied.groups, applied.calls, applied.units), _CALLS[seal, joins]))


_PAID_WALK = object()


def query(index, readers):
    """No implicit scalar fallback if either of the two paid bindings vanishes."""
    p.integer(index, 0, len(REQUESTS)-1)
    if readers is _PAID_WALK:
        mode = "walk"
        values = []
        for _ in range(2):
            owner, ordinal, start, length = p._descriptor(j.IMAGE, REQUESTS[index])
            if not j.exact((owner, ordinal), (REQUESTS[index][0], index)):
                raise ValueError("wrong lookup")
            values.append(j.IMAGE.data[start:start+length])
    else:
        if (type(readers) is not tuple or len(readers) != 2
                or any(type(reader) is not p.Atlas for reader in readers)):
            raise ValueError("missing bound reader")
        mode = "bound"
        values = [p.read(j.IMAGE, reader, index) for reader in readers]
    if not all(j.exact(value, EXPECTED[index]) for value in values):
        raise ValueError("different definition")
    return Lookup(index, REQUESTS[index], mode, values[0])


def checked_lookup(index, readers):
    item = query(index, readers)
    mode = "walk" if readers is _PAID_WALK else "bound"
    if not j.exact(item, Lookup(index, REQUESTS[index], mode, EXPECTED[index])):
        raise ValueError("incorrect lookup receipt")
    return item


def suffix(seal, old, joins, permit, approval):
    """Run both native halves with the old freeze and exactly one migration."""
    withdrawal, (mass, detail, pins) = old
    rows = prefix.restore_rows(mass, detail)
    staged, grown, bank = {}, [], []
    steps = [("P0", 0), ("freeze", 0)]
    habitat = None
    eco = prefix.eco

    def half(start):
        for base in range(start, start + 128, 32):
            steps.append(("BS1b" if start else "BS1a", (base - start)//32))
            for key in range(base, base + 32):
                x = prefix.TOTAL.unpack_from(mass, key * prefix.TOTAL.size)
                if key in staged:
                    h = staged[key][0]
                    rates = (eco.Q if h.pollinated else 0,
                             -eco.Q if x[0] < 4*eco.Q else eco.Q if x[1] < 3*eco.Q else 0, 0, 0)
                    caps, matrix = (eco.CAP,)*4, eco.ZERO
                else:
                    rates, caps, matrix = native.RATES, native.capacities(key), native.MATRIX
                    if not j.exact((rates, caps, matrix),
                                   (GROWTH.rates, GROWTH.capacities[key], GROWTH.interactions)):
                        raise ValueError("changed ordinary growth inputs")
                bank.append(tuple(eco.step(x[i], rates[i], caps[i], matrix[i], x) for i in range(4)))

    def after_inquiry():
        # Preparation never loses a disjoint tail. Fold only after BS1b.
        steps.append(("four leads", 0))
        for block in PREP:
            for row in rows[block.start:block.stop]:
                steps.append(("prepare", row.key - 128))
                staged[row.key] = eco.prepare(row, True)
        half(128)
        for block in FOLD:
            for row in rows[block.start:block.stop]:
                steps.append(("fold", row.key - 128))
                h, receipts, ceiling = staged[row.key]
                lanes = tuple((0, 0, min(a[2], b), max(0, b - a[2]))
                              for a, b in zip(h.lanes, bank[row.key]))
                grown.append((replace(h, lanes=lanes), receipts, ceiling))
        return settle

    def settle(passage):
        nonlocal habitat
        if habitat is not None or len(bank) != 256 or len(grown) != 10:
            raise ValueError("missing or repeated phase")
        habitat = service.settlement(pins, grown, passage)
        # Never use returned row IDs as offsets or transfer keys until the
        # private result, including the fourth receipts/ceilings column, agrees.
        if not j.exact(freeze(habitat), _OUTPUTS[seal, permit, False].settlement):
            raise ValueError("different settlement")
        for k, (total, _) in habitat[0]:
            bank[k] = total
        return habitat[1][9]

    half(0)
    applied = dispatch.run(visits(seal), joins, withdrawn=withdrawal[1], care=True,
                           approval=approval, permit=permit, boundary=after_inquiry)
    if not dispatched(seal, joins, applied):
        raise ValueError("changed owner dispatch")
    calls = tuple((name, 0) for group in applied.calls for name in group)
    if habitat is None or calls[:3] != (("four leads", 0), ("corridor", 0), ("territory", 0)):
        raise ValueError("missing migration")
    steps.extend(calls[1:3])
    steps.extend((("publish", 0), ("yield", 0), ("fish", 0)))
    steps.extend(calls[3:])
    return tuple(bank), habitat, applied, tuple(steps)


class Quote(NamedTuple):
    spent: int
    validation: int
    walks: tuple
    remaining_native: int
    owners: int
    care: int

    @property
    def total(self):
        return (self.spent + self.validation + len(self.walks)*PRICES[2] +
                self.remaining_native + self.owners + self.care)


class Incident:
    """One writer. Import real prior results, never a caller's number of credits."""

    def __init__(self, seal, completed, *, cut=FULL, permit=True, approval=None):
        p.integer(completed, 0, len(REQUESTS))
        if not current() or not any(j.exact(seal, s) for s in prefix.SOURCES):
            raise ValueError("unrecognized source")
        if type(permit) is not bool:
            raise ValueError("invalid corridor")
        if approval is not None:
            if type(approval) is not owners.services.Ticket:
                raise ValueError("invalid approval")
            approval.validate()
        self.seal, self.cut, self.permit, self.approval = seal, cut, permit, approval
        control = j.Incident(seal, reader=None, tariff=None, service=cut)
        material = reference(seal, permit, approval)
        self.roots = tuple((slot, s, self.inputs(), material,
                            pre._replace(witnesses=prefix.with_care(pre.witnesses)),
                            post._replace(witnesses=prefix.with_care(post.witnesses)))
                           for slot, s, pre, post in control.roots)
        self.delivered = control.delivered
        self.pending = self.result = ()
        self.spent = 0
        self.installed = None
        self.opening = j.TRACE[-1]
        self.old = ()
        for kernel, operation in zip(prefix.KERNELS, prefix.OPERATIONS):
            self.spent += operation.cost
            result = kernel(prefix.OPENING)
            if not j.exact(result, operation.output):
                raise ValueError("changed early operation")
            self.old += (result,)
        # Both peers already paid for these matched scalar walks under the
        # original kernel. Later availability can never change their price.
        self.paid = ()
        for i in range(completed):
            self.spent += PRICES[2]
            self.paid += (checked_lookup(i, _PAID_WALK),)
        if not current():
            raise ValueError("changed original dispatch")
        self._pin = self.progress()

    def inputs(self):
        ticket = self.approval
        # astuple recursively erases dataclass identity. Validate nested
        # scope and cost records again before comparing their fields.
        if ticket is not None:
            if type(ticket) is not owners.services.Ticket:
                raise ValueError("changed approval")
            ticket.validate()
        return (self.cut, self.permit, GROWTH, ticket is not None,
                astuple(ticket) if type(ticket) is owners.services.Ticket else None)

    def progress(self):
        return (self.seal, self.cut, self.opening, self.spent, self.old, self.paid, self.installed,
                self.inputs(), self.roots, self.delivered, self.pending)

    def quote(self, grant):
        if not j.exact(self.progress(), self._pin) or self.installed is not None:
            raise ValueError("stale incident")
        mask = common(self.seal, grant)
        width = grant.peers[0].width if type(grant) is ScanGrant else 1
        walks = tuple(i for i in range(len(self.paid), len(REQUESTS), width) if not (mask >> i & 1))
        # Enumerate remaining native calls directly. P0 and freeze really
        # finished. The 20 locator charges are handled entirely in spent/walks.
        remaining = 4 + 4 + WORK.guard + WORK.prepare + WORK.fold + 1 + WORK.yield_update + 1
        groups = dispatch.groups_for(visits(self.seal), grant.terms[0].joins)
        return Quote(self.spent, PRICES[3], walks, remaining, len(groups), sum(PRICES[4:]))

    def resume(self, grant, *, saved=j.PINNED, roots=j.PINNED, spool=4):
        if type(spool) is not int or spool < 4:
            return False
        roots = self.roots if roots is j.PINNED else roots
        try:
            price = self.quote(grant)
            if saved is not j.PINNED and not j.exact(saved, self._pin):
                return False
        except ValueError:
            return False
        peers = tuple(tier for _, tier in self.seal.peers)
        limit = 48 if self.seal.profile[0] == "MC" else 56
        if (price.total > limit or not j.exact(j.replay(self.seal), j.TRACE)
                or not j.limits.fits(peers, j.DUE, j.LOAD, self.cut, frozen=self.seal.profile)):
            return False
        prior = self._pin
        debit = prior[3]

        def charge(amount):
            nonlocal debit
            if not j.exact(self.spent, debit):
                raise ValueError("changed debit")
            debit += amount
            self.spent = debit

        results = self.paid
        paid_count = len(results)
        try:
            charge(price.validation)
            if type(grant) is ScanGrant:
                for i in price.walks:
                    charge(grant.peers[0].cost)
                    count = min(grant.peers[0].width, len(REQUESTS) - i)
                    a, b = (scan(j.IMAGE, i, count) for _ in grant.peers)
                    if not j.exact(a, b) or not j.exact(a, tuple(
                            Lookup(k, REQUESTS[k], "scan", EXPECTED[k]) for k in range(i, i+count))):
                        raise ValueError("different ordered scan")
                    results += a
            else:
                for i in range(len(results), len(REQUESTS)):
                    readers = grant.readers
                    if i in price.walks:
                        charge(PRICES[2])
                        readers = _PAID_WALK
                    results += (checked_lookup(i, readers),)
            # Consume all immutable requests in the approved order. The
            # campaign inputs are supported only for this exact definition set.
            def mode(i):
                if i < paid_count:
                    return "walk"
                if type(grant) is ScanGrant:
                    return "scan"
                return "walk" if i in price.walks else "bound"

            if not current() or not j.exact(results, tuple(
                    Lookup(i, k, mode(i), EXPECTED[i]) for i, k in enumerate(REQUESTS))):
                raise ValueError("invalid resolved requests")
            # Reserve and charge the remaining atomic service group in full.
            # Do not refund the group on a later failed comparison.
            charge(price.remaining_native + price.owners + price.care)
            bank, habitat, applied, steps = suffix(self.seal, self.old, grant.terms[0].joins,
                                                   self.permit, self.approval)
            if (not dispatched(self.seal, grant.terms[0].joins, applied)
                    or applied.units != price.owners + price.care or self.spent != price.total):
                raise ValueError("changed live price")
            common(self.seal, grant)
            material = Material(bank, freeze(habitat), freeze(applied.prefix), freeze(applied.result))
            if not j.exact(material, reference(self.seal, self.permit, self.approval)):
                raise ValueError("different scalar result")
            # Detach test readback from the buyer's reinitializable dataclasses
            # and the service's mutable transfer maps. Keep paid lookups by identity.
            result = results, bank, *deepcopy((habitat, applied))
            close = j.advance(self.opening, self.seal, j.J, self.seal.rows[-1])
            pre = close._replace(witnesses=steps)
            post = pre._replace(reset=self.seal.activation, grant=False, exit_due=True)
            if (not j.exact(self.progress(), prior[:3] + (price.total,) + prior[4:])
                    or not j.exact(roots, self.roots) or
                    not j.exact(roots, tuple((s, self.seal, self.inputs(), material, pre, post)
                                             for s, _ in self.seal.peers))):
                raise ValueError("unconfirmed roots")
        except ValueError:
            # Failed work advances the debit only. Re-sealing a live
            # projection here could authorize a mid-read replacement.
            self.spent = debit
            self._pin = prior[:3] + (debit,) + prior[4:]
            return False
        self.pending = tuple(post.effects[len(seen):] for seen in self.delivered)
        self.result = result
        self.installed = post
        self._pin = self.progress()
        return True


class MaterialChecks(unittest.TestCase):
    def setUp(self):
        self.seal = j.Seal()
        self.bid = owners.primary(((v,) for v in visits(self.seal)), ("seam",)).offer
        self.grant = APPROVED[self.seal, LINKS[1], dispatch.JOINS]

    def opening(self):
        return Incident(self.seal, 6, approval=self.bid)

    def assert_unpublished(self, hold, spent):
        self.assertEqual((hold.spent, hold.installed, hold.pending, hold.result),
                         (spent, None, (), ()))

    def test_changed_growth_recipe_fails_before_more_work(self):
        hold = self.opening()
        # Zeroing interactions leaves these sparse ordinary rows unchanged.
        # That coincidence cannot qualify a new coefficient matrix.
        for field, changed in (("RATES", (0,)*4), ("MATRIX", prefix.eco.ZERO),
                               ("capacities", lambda _: (0,)*4), ("Q", float(Q16))):
            with patch.object(native, field, changed):
                self.assertFalse(hold.resume(self.grant))
                self.assert_unpublished(hold, 8)
        a, b = self.grant.terms
        # Change just one zero-capacity lane. Equality with False is not a pin.
        first = GROWTH.capacities[0]
        changed = GROWTH._replace(capacities=(first[:-1] + (False,),) + GROWTH.capacities[1:])
        self.assertEqual(changed, GROWTH)
        self.assertFalse(hold.resume(self.grant._replace(terms=(a, b._replace(growth=changed)))))
        self.assert_unpublished(hold, 8)
        self.assertTrue(hold.resume(self.grant))
        self.assertEqual(hold.spent, 48)

    def test_dropped_receipts_and_changed_balances_keep_failed_debit(self):
        original = service.settlement
        for change in (lambda h: (*h[:3], ()), lambda h: h[:3],
                       lambda h: (h[0], {9: float(h[1][9])}, *h[2:]),
                       lambda h: (*h[:2], {129: 1}, h[3]),
                       lambda h: (((256, h[0][0][1]), *h[0][1:]), *h[1:])):
            hold = self.opening()
            with patch.object(service, "settlement", lambda *args: change(original(*args))):
                self.assertFalse(hold.resume(self.grant))
            self.assert_unpublished(hold, 48)
            self.assertFalse(hold.resume(self.grant))

    def test_valid_looking_ordinary_row_and_owner_changes_cannot_install(self):
        original = suffix
        for field in ("mass", "prefix", "final", "groups"):
            def corrupt(*args):
                bank, habitat, applied, steps = original(*args)
                if field == "mass":
                    # Neither row has an orchard extension. Keep cardinality,
                    # all witnesses, packet prices and the full owner result.
                    bank = bank[:190] + (bank[189],) + bank[191:]
                elif field == "prefix":
                    first = applied.prefix[0]._replace(value=False)
                    applied = applied._replace(prefix=(first, *applied.prefix[1:]))
                elif field == "final":
                    # A numerically equal field of the wrong type inside a receipt.
                    receipt = replace(applied.result.receipt, paid=4.0)
                    applied = applied._replace(result=applied.result._replace(receipt=receipt))
                else:
                    applied = applied._replace(groups=applied.groups[::-1])
                return bank, habitat, applied, steps

            hold = self.opening()
            with patch.object(sys.modules[__name__], "suffix", corrupt):
                self.assertFalse(hold.resume(self.grant))
            self.assert_unpublished(hold, 48)

    def test_private_peers_compare_material_even_with_the_same_witnesses(self):
        hold = self.opening()
        first, second = hold.roots
        other = Incident(self.seal, 6, permit=False, approval=self.bid)
        self.assertEqual(second[-2:], other.roots[1][-2:])
        self.assertNotEqual(second[-3], other.roots[1][-3])
        mixed = (*second[:-3], other.roots[1][-3], *second[-2:])
        self.assertFalse(hold.resume(self.grant, roots=(first, mixed)))
        self.assert_unpublished(hold, 48)

    def test_original_jobs_match_committed_bank_with_no_second_live_migration(self):
        jobs = service.issued_jobs(None, None)
        self.assertEqual(len(jobs), 79)
        for permit in (False, True):
            hold = Incident(self.seal, 6, permit=permit, approval=self.bid)
            with patch.object(dispatch, "scalar", side_effect=AssertionError("extra dispatch")), \
                    patch.object(prefix.eco, "sweep", side_effect=AssertionError("extra sweep")), \
                    patch.object(prefix.eco, "migrate", wraps=prefix.eco.migrate) as moved:
                self.assertTrue(hold.resume(self.grant))
            self.assertEqual((moved.call_count, hold.spent), (1, 48))
            _, bank, habitat, applied = hold.result
            # The packed-bank control normally seeds denser ordinary cells.
            # Load this incident's opening exactly before replaying the 79 jobs.
            cells = native.Banks(prefix.ROWS)
            for k in range(256):
                native.write(cells.mass[0], k, prefix.TOTAL.unpack_from(prefix.NATIVE, k*16))
            seen, transfer, stock, yields = native.run(cells, jobs, permit)
            self.assertEqual(seen, list(range(256)))
            self.assertEqual(bank, tuple(native.totals(cells.mass[1], k) for k in seen))
            self.assertEqual((transfer, stock), habitat[1:3])
            self.assertEqual(yields, {k: ceiling for k, _, ceiling in habitat[3]})
            for key, (_, record) in habitat[0]:
                self.assertEqual(bytes(cells.detail(1)[native.span(key)]), record)
            self.assertEqual(applied.result.receipt.paid, 4)
            self.assertIsNot(applied.result.receipt.ticket, self.bid)


class LateRecovery(unittest.TestCase):
    def test_failed_reader_cannot_lower_the_charge_on_retry(self):
        seal = j.Seal()
        grant = APPROVED[seal, LINKS[1], dispatch.JOINS]
        for n in (0, 4, 6):
            hold = Incident(seal, n)

            def fail(*args):
                hold.spent = 0
                raise ValueError("reader failure")

            with patch.object(p, "read", fail):
                self.assertFalse(hold.resume(grant))
            self.assertEqual((hold.spent, hold.installed, hold.result), (n+3, None, ()))
            self.assertEqual(hold.resume(grant), n < 6)
            self.assertEqual(hold.spent, n+43 if n < 6 else 9)

    def test_original_inputs_and_full_lookup_receipts(self):
        seal = j.Seal()
        grant = APPROVED[seal, LINKS[1], dispatch.JOINS]
        hold = Incident(seal, 6)
        rights = prefix.OPENING
        with patch.object(prefix, "OPENING", (rights[0], rights[1][::-1], *rights[2:])):
            self.assertRaises(ValueError, Incident, seal, 6)
            self.assertFalse(hold.resume(grant))
        self.assertEqual(hold.spent, 8)
        original = query
        for change in (dict(mode="bound"), dict(ordinal=False), dict(key=REQUESTS[1]),
                       dict(payload=bytearray(EXPECTED[0]))):
            with patch.object(sys.modules[__name__], "query",
                              lambda *args: original(*args)._replace(**change)):
                self.assertRaisesRegex(ValueError, "lookup receipt", Incident, seal, 1)
        # A missing reader cannot turn a free binding into a real scalar walk.
        for fault in (lambda i, readers: original(i, (None, None)),
                      lambda i, readers: original(i, readers)._replace(mode="walk")):
            hold = Incident(seal, 6)
            with patch.object(sys.modules[__name__], "query", fault), \
                    patch.object(p, "_descriptor", side_effect=AssertionError("unpaid search")):
                self.assertFalse(hold.resume(grant))
            self.assertEqual((hold.spent, hold.installed, hold.pending, hold.result), (9, None, (), ()))
        hold = Incident(seal, 4)
        with patch.object(sys.modules[__name__], "query",
                          lambda *args: original(*args)._replace(mode="bound")), \
                patch.object(p, "_descriptor", wraps=p._descriptor) as walks:
            self.assertFalse(hold.resume(APPROVED[seal, MIXED, dispatch.JOINS]))
        self.assertEqual((walks.call_count, hold.spent, hold.installed), (2, 8, None))

    def test_competing_service_cannot_be_reclassified(self):
        seal = j.Seal()
        grant = APPROVED[seal, LINKS[1], dispatch.JOINS]
        for cut, edit in (
                (FULL._replace(other=j.limits.Load(33, 15, 0)), dict(LOAD=j.LOAD._replace(ws1=15))),
                (FULL._replace(other=j.limits.Load(32, 16, 0)), dict(LOAD=j.LOAD._replace(causal=48))),
                (FULL._replace(held=1), dict(LOAD=j.LOAD._replace(hooks=13))),
                (FULL._replace(last_use=(42,)), dict(DUE=43))):
            hold = Incident(seal, 6, cut=cut)
            self.assertFalse(hold.resume(grant))
            with patch.multiple(j, **edit):
                self.assertFalse(hold.resume(grant))
            self.assertEqual((hold.spent, hold.pending, hold.installed), (8, (), None))

    def test_nested_approval_types_and_unpriced_dispatches_fail_before_issue(self):
        seal = j.Seal()
        bid = owners.primary(((v,) for v in visits(seal)), ("seam",)).offer
        hold = Incident(seal, 4, approval=bid)
        grant = APPROVED[seal, MIXED, dispatch.JOINS]
        saved = hold.progress()
        for field in ("cost", "scope"):
            alias = replace(bid, **{field: astuple(getattr(bid, field))})
            self.assertEqual(astuple(alias), astuple(bid))
            with patch.object(hold, "approval", alias):
                self.assertFalse(hold.resume(grant, saved=saved))
        for field, value in (("WORK", WORK._replace(guard=0)), ("PREP", PREP[::-1]),
                             ("FOLD", FOLD[:-1]), ("PRICES", (1,)*5 + (True,))):
            with patch.object(sys.modules[__name__], field, value):
                self.assertFalse(hold.resume(grant, saved=saved))
        self.assertEqual((hold.spent, hold.installed, hold.pending), (6, None, ()))
        self.assertTrue(hold.resume(grant, saved=saved))
        self.assertEqual(hold.result[-1].result.receipt.paid, 4)

    def test_failed_read_cannot_reseal_a_concurrent_change(self):
        seal = j.Seal()
        hold = Incident(seal, 4)
        grant = APPROVED[seal, LINKS[1], dispatch.JOINS]
        def changed(*args):
            hold.permit = False
            raise ValueError("late failure")
        with patch.object(p, "read", side_effect=changed):
            self.assertFalse(hold.resume(grant))
        self.assertEqual((hold.spent, hold.pending, hold.result), (7, (), ()))
        self.assertFalse(hold.resume(grant))
        self.assertEqual(hold.spent, 7)
        hold.permit = True
        self.assertTrue(hold.resume(grant))
        self.assertEqual(hold.spent, 47)

    def test_ordered_scan_frontier_and_material_parity(self):
        for seal, maximum in zip(prefix.SOURCES, (1, 12)):
            grant = SCANS[seal]
            bid = owners.primary(((v,) for v in visits(seal)), ("seam",)).offer
            for n in range(21):
                options = dict(permit=bool(n % 2), approval=bid if n % 3 else None)
                trial = Incident(seal, n, **options)
                price = trial.quote(grant)
                starts = tuple(range(n, 20, 4))
                self.assertEqual((price.walks, price.total), (starts, 42+n+(23-n)//4))
                with patch.object(p, "_descriptor", side_effect=AssertionError("name walk")), \
                        patch.object(p, "_build", side_effect=AssertionError("index")), \
                        patch.object(p, "read", side_effect=AssertionError("Atlas")), \
                        patch.object(j.locked.Direct, "get", side_effect=AssertionError("ORD1")), \
                        patch.object(sys.modules[__name__], "scan", wraps=scan) as called:
                    self.assertEqual(trial.resume(grant), n <= maximum)
                if n > maximum:
                    self.assertEqual((called.call_count, trial.spent, trial.installed), (0, n+2, None))
                    continue
                self.assertEqual([c.args[1:] for c in called.call_args_list],
                                 [(i, min(4, 20-i)) for i in starts for _ in grant.peers])
                self.assertEqual(trial.spent, price.total)
                resolved = trial.result[0]
                self.assertTrue(all(a is b for a, b in zip(trial.paid, resolved)))
                self.assertEqual(tuple(r.mode for r in resolved), ("walk",)*n + ("scan",)*(20-n))
                reference = Incident(seal, n, **options)
                self.assertTrue(reference.resume(APPROVED[seal, MIXED, dispatch.JOINS]))
                self.assertEqual(tuple(r.payload for r in resolved), EXPECTED)
                self.assertEqual((trial.result[1:], trial.installed, trial.pending),
                                 (reference.result[1:], reference.installed, reference.pending))
                self.assertFalse(trial.resume(grant))

    def test_scan_rejects_unapproved_order_or_stale_generation(self):
        seal = j.Seal()
        grant = SCANS[seal]
        a, b = grant.peers
        trial = Incident(seal, 1)
        for invalid in (None, SCANS[j.DESKTOP], ScanGrant((a,)), ScanGrant((a, a)),
                        ScanGrant((a, b._replace(width=5))), ScanGrant((a, b._replace(cost=True))),
                        ScanGrant((a, b._replace(kernel="new"))), ScanGrant((b, a)),
                        ScanGrant((a, b._replace(phase="other"))),
                        ScanGrant((a, b._replace(terms=b.terms._replace(requests=REQUESTS[::-1]))))):
            self.assertFalse(trial.resume(invalid))
        rows = j.IMAGE.directory
        for bad in (rows[1], (True, "host", 0, 4), (1, "host", False, 4), (1, "host", 1, 4),
                    (1, "host", 0, 0), (1, "host", 0, 36), (1, "host", 332, 4)):
            altered = replace(j.IMAGE, directory=(bad,) + rows[1:])
            with self.assertRaises(ValueError):
                directory_row(altered, 0)
            with patch.object(j, "IMAGE", altered):
                self.assertFalse(trial.resume(grant))
                with self.assertRaises(ValueError):
                    activate_scan(seal)
        for i, count in ((0, 5), (1, 0), (19, 2), (True, 1), (-1, 4)):
            with self.assertRaises(ValueError):
                scan(j.IMAGE, i, count)
        self.assertEqual(trial.spent, 3)
        old = trial.progress()
        first = scan(j.IMAGE, 1, 4)
        with patch.object(sys.modules[__name__], "scan", side_effect=(first, first[::-1])):
            self.assertFalse(trial.resume(grant))
        self.assertEqual((trial.spent, trial.installed, trial.pending), (5, None, ()))
        self.assertFalse(trial.resume(grant, saved=old))
        self.assertEqual(trial.quote(grant).total, 50)
        self.assertFalse(trial.resume(grant))

    def test_confirmed_inputs_distinguish_turnout_and_treatment(self):
        seal = j.Seal()
        bid = owners.primary(((v,) for v in visits(seal)), ("seam",)).offer
        grant = APPROVED[seal, MIXED, dispatch.JOINS]
        for other in (dict(permit=False, approval=bid), dict(approval=None),
                      dict(approval=bid, cut=FULL._replace(commands=31))):
            hold = Incident(seal, 4, approval=bid)
            foreign = Incident(seal, 4, **other)
            self.assertFalse(hold.resume(grant, roots=(hold.roots[0], foreign.roots[1])))
            self.assertEqual((hold.installed, hold.pending), (None, ()))

    def test_each_paid_prefix_and_cold_lower_bound(self):
        self.assertEqual((len(REQUESTS), RESULT_BYTES), (20, 332))
        for seal, cap in zip(prefix.SOURCES, (48, 56)):
            for n in range(21):
                trial = Incident(seal, n)
                for masks, missing in zip(LINKS, (20, 0, 2)):
                    for joins, live in ((0, 26), (dispatch.JOINS, 19)):
                        grant = APPROVED[seal, masks, joins]
                        price = trial.quote(grant)
                        # P0, freeze, eight native chunks, publication, fish,
                        # guard, six packets, yield, live calls, fallback, check.
                        expected = 20 + live + 2 + 1 + min(20, n + missing)
                        self.assertEqual(price.total, expected)
                        if expected > cap:
                            self.assertFalse(trial.resume(grant))
                            self.assertEqual(trial.spent, n + 2)
                self.assertEqual(trial.quote(APPROVED[seal, LINKS[0], dispatch.JOINS]).total, 62)
            for masks, maximum in ((MIXED, cap-44), (LINKS[1], cap-42)):
                for n in (maximum, maximum+1):
                    trial = Incident(seal, n)
                    self.assertEqual(trial.resume(APPROVED[seal, masks, dispatch.JOINS]), n == maximum)
                    self.assertEqual(trial.spent, cap if n == maximum else n+2)

    def test_exact_payloads_material_growth_and_one_confirmed_cut(self):
        for seal, n in zip(prefix.SOURCES, (4, 12)):
            grant = APPROVED[seal, MIXED, dispatch.JOINS]
            rows = visits(seal)
            ticket = owners.primary(((v,) for v in rows), ("seam",)).offer
            for permit in (False, True):
                trial = Incident(seal, n, permit=permit, approval=ticket)
                saved = trial.progress()
                self.assertEqual(trial.quote(grant).walks, (18, 19))
                walk = patch.object(p, "_descriptor", wraps=p._descriptor)
                migrate = patch.object(prefix.eco, "migrate", wraps=prefix.eco.migrate)
                with patch.object(p, "_build", side_effect=AssertionError("cold build")), \
                        patch.object(j.locked.Direct, "get", side_effect=AssertionError("ORD1")), \
                        walk as walked, migrate as migrated, patch.object(p, "read", wraps=p.read) as reads:
                    self.assertTrue(trial.resume(grant, saved=saved))
                    self.assertEqual(migrated.call_count, 1)
                    self.assertEqual([c.args[1] for c in walked.call_args_list],
                                     [REQUESTS[i] for i in (18, 18, 19, 19)])
                    self.assertEqual([c.args[2] for c in reads.call_args_list],
                                     [i for i in range(n, 18) for _ in range(2)])
                resolved, bank, habitat, result = trial.result
                self.assertEqual(tuple(r.payload for r in resolved), EXPECTED)
                self.assertTrue(all(old is kept for old, kept in zip(trial.paid, resolved)))
                expected = service.settlement(prefix.ROUTES,
                    tuple(prefix.eco.sweep(row, True) for row in prefix.ROWS), permit)
                self.assertEqual(habitat, expected)
                self.assertEqual(len(bank), 256)
                settled = dict(habitat[0])
                for key, actual in enumerate(bank):
                    if key in settled:
                        self.assertEqual(actual, settled[key][0])
                    else:
                        x = prefix.TOTAL.unpack_from(prefix.NATIVE, key * 16)
                        lanes = tuple((a, 0, 0, 0) for a in x)
                        after = prefix.eco.trophic(lanes, native.RATES, native.capacities(key), native.MATRIX)
                        self.assertEqual(actual, tuple(map(sum, after)))
                scalar = dispatch.scalar(rows, withdrawn=("seam",), care=True,
                                         approval=ticket, permit=permit)
                self.assertEqual((result.prefix, result.result), (scalar.prefix, scalar.result))
                self.assertEqual((result.units, result.result.receipt.paid), (21, 4))
                self.assertEqual(trial.installed, trial.roots[0][-1])
                self.assertEqual((trial.installed.reset, trial.installed.grant, trial.installed.exit_due),
                                 ((61, 9), False, True))
                for prior, owed in zip(trial.delivered, trial.pending):
                    self.assertEqual(prior + owed, trial.installed.effects)
                self.assertFalse(trial.resume(grant, saved=saved))

    def test_wrong_key_reader_credit_source_and_disclosure(self):
        seal = j.Seal()
        trial = Incident(seal, 4)
        grant = APPROVED[seal, MIXED, dispatch.JOINS]
        first, second = grant.terms
        start = trial.progress()
        for change in (dict(requests=REQUESTS[::-1]), dict(epoch=prefix.EPOCH+1),
                       dict(eligible=ALL), dict(prices=(1, 1, 0, 1, 1, 1)),
                       dict(result_bytes=331), dict(directory_bytes=383), dict(joins=owners.ALL)):
            altered = grant._replace(terms=(first, second._replace(**change)))
            self.assertFalse(trial.resume(altered))
        for bad in (None, grant._replace(readers=grant.readers[:1]),
                    grant._replace(readers=grant.readers[::-1]),
                    grant._replace(terms=(first, first)), APPROVED[j.DESKTOP, MIXED, dispatch.JOINS]):
            self.assertFalse(trial.resume(bad))
        old = trial.paid
        for bad in (old[::-1], old + old[:1], old[:1]*4,
                    (old[0]._replace(payload=b""),) + old[1:]):
            with patch.object(trial, "paid", bad):
                self.assertFalse(trial.resume(grant, saved=trial.progress()))
        for changes in (dict(world=2), dict(epoch=99), dict(generation=2), dict(realm=5)):
            with patch.object(j, "IMAGE", replace(j.IMAGE, **changes)):
                self.assertFalse(trial.resume(grant))
        with patch.object(trial, "permit", False):
            self.assertFalse(trial.resume(grant))
        self.assertFalse(trial.resume(grant, spool=3))
        self.assertEqual(trial.progress(), start)
        self.assertTrue(trial.resume(grant))
        self.assertIsNone(trial.result[-1].result.receipt)

    def test_retry_keeps_failed_debits_and_other_reservations(self):
        seal = j.Seal()
        grant = APPROVED[seal, MIXED, dispatch.JOINS]
        for cut in (FULL._replace(other=j.limits.Load(33, 15, 0)), FULL._replace(commands=33),
                    FULL._replace(held=1), FULL._replace(other=j.limits.Load(32, 16, 0))):
            hold = Incident(seal, 4, cut=cut)
            self.assertFalse(hold.resume(grant))
            self.assertEqual(hold.spent, 6)
        hold = Incident(seal, 4)
        old = hold.progress()
        with patch.object(p, "read", return_value=b"edited"):
            self.assertFalse(hold.resume(grant))
        self.assertEqual(hold.spent, 7)
        self.assertFalse(hold.resume(grant, saved=old))
        self.assertFalse(hold.resume(grant))
        self.assertTrue(hold.resume(APPROVED[seal, LINKS[1], dispatch.JOINS]))
        self.assertEqual(hold.spent, 47)
        hold = Incident(seal, 4)
        self.assertFalse(hold.resume(grant, roots=hold.roots[:1]))
        self.assertEqual((hold.spent, hold.installed, hold.pending), (48, None, ()))
        self.assertFalse(hold.resume(grant))


if __name__ == "__main__":
    unittest.main()
