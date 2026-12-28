"""Mobile asset admission contract. Synthetic allocation receipts, no device evidence."""

from __future__ import annotations

from collections import Counter, namedtuple
from dataclasses import dataclass, replace
from itertools import permutations
from pathlib import Path
from random import Random
from typing import NamedTuple
import unittest


MIB = 1 << 20
TEXTURE, MATERIAL, LEVEL, TILE, LAYERS = 2, 3, 26, 38, 39
# The implemented subset of AssetKind::may_depend_on. Terrain layer tables
# bind materials, not their textures directly.
CHILD = {LEVEL: TEXTURE, MATERIAL: TEXTURE, LAYERS: MATERIAL}
# Signed texture limits and the tighter of the process guard and hard ceiling.
TIERS = {"ML": (400 * MIB, 1536 * MIB), "MH": (600 * MIB, 2867 * MIB)}
BACKLOG = 64 * MIB
MAX_GENERATION = (1 << 64) - 1


@dataclass(frozen=True)
class Asset:
    key: str                    # includes content generation
    kind: int
    decoded: int
    allocations: tuple          # (identity including generation, committed bytes)
    dependencies: tuple = ()


def texture(key, size):
    return Asset(key, TEXTURE, size, ((key, size),))


# A caller can rerun Asset.__init__ even on a frozen instance. Only tuple
# records belong to a published epoch, including the nested dependencies.
_Charge = namedtuple("_Charge", Asset.__annotations__)


class Budget(NamedTuple):
    epoch: int
    tier: str
    override: int | None

    @property
    def cap(self):
        signed = TIERS[self.tier][0]
        return signed if self.override is None else min(signed, self.override)


class Lease(NamedTuple):
    assets: tuple
    reading: frozenset
    pins: frozenset
    retiring: bool = False
    waiting: frozenset = frozenset()
    staged: frozenset = frozenset()


def unique(rows):
    result = {}
    for key, value in rows:
        if result.setdefault(key, value) != value:
            raise ValueError("conflicting identity")
    return result


def _snapshot(asset, depth):
    if depth > 4 or type(asset) is not Asset:
        raise ValueError("invalid dependency")
    key, kind, decoded = asset.key, asset.kind, asset.decoded
    allocations, dependencies = asset.allocations, asset.dependencies
    if (type(kind) is not int or kind not in (TEXTURE, MATERIAL, LEVEL, TILE, LAYERS)
            or type(key) is not str or not key or type(allocations) is not tuple
            or type(dependencies) is not tuple):
        raise ValueError("invalid dependency")
    if type(decoded) is not int or decoded <= 0 or not allocations:
        raise ValueError("missing size or backing")
    if kind == LEVEL and (len(dependencies) != 1 or type(dependencies[0]) is not Asset):
        raise ValueError("missing tail")
    for row in allocations:
        if type(row) is not tuple or len(row) != 2:
            raise ValueError("missing backing")
        identity, amount = row
        if type(identity) is not str or not identity or type(amount) is not int or amount <= 0:
            raise ValueError("missing backing")
    children = tuple(_snapshot(dep, depth + 1) for dep in dependencies)
    if kind == LEVEL and children[0].kind != TEXTURE:
        raise ValueError("missing tail")
    if (any(a.kind != CHILD.get(kind) for a in children)
            or len({a.key for a in children}) != len(children)):
        raise ValueError("invalid dependency")
    # Count physical owners by asset generation, even when several of its
    # subresources name the same allocation. Conflicting sizes fail here.
    if len(allocations) > 1:
        allocations = tuple(unique(allocations).items())
    return _Charge(key, kind, decoded, allocations, children)


def closure(roots, depth=1):
    def walk(charge):
        for child in charge.dependencies:
            yield from walk(child)
        yield charge.key, charge

    for asset in roots:
        yield from walk(_snapshot(asset, depth))


def account(leases):
    """Independent full sweep for differential checks."""
    assets = unique((a.key, a) for lease in leases.values() for a in lease.assets)
    pools = Counter()
    for asset in assets.values():
        pools[TEXTURE if asset.kind == LEVEL else asset.kind] += asset.decoded
    backlog = sum(assets[key].decoded for lease in leases.values() for key in lease.reading)
    physical = unique(row for asset in assets.values() for row in asset.allocations)
    if any(type(n) is not int or n <= 0 for n in physical.values()):
        raise ValueError("missing backing")
    return pools, backlog, sum(physical.values())


class Server:
    """One Stage ledger across all attached server incarnations.

    A new Server() models an independent process. Use apply(replace_server=True)
    for a replacement in this process, including its required load batch.
    """

    def __init__(self):
        # Local identity held by outstanding callbacks, including across a
        # server replacement that restarts both finite counters.
        self.incarnation = object()
        self.budget = None
        self.leases = {}
        self.serial = 0
        self.other = 0         # disjoint measured process backing
        self.pressure = 1 << 64
        self.assets, self.allocations = {}, {}
        self.holders, self.ready, self.owners = Counter(), Counter(), Counter()
        self.published = set()
        self.pools, self.backlog, self.physical = Counter(), 0, 0

    def _has_active_reader(self, key, epoch, incarnation):
        return any(
            not lease.retiring and (key in lease.reading or key in lease.staged)
            and ticket[2] is incarnation and ticket[0] == epoch
            for ticket, lease in self.leases.items()
        )

    def _is_reading_anywhere(self, key):
        return any(key in lease.reading for lease in self.leases.values())

    def fits_process(self, budget, physical):
        return (type(self.other) is int and self.other >= 0 and type(self.pressure) is int
                and physical + self.other <= min(TIERS[budget.tier][1], self.pressure))

    def apply(self, expected, *roots, tier=None, override=..., pins=(), replace_server=False,
              revive_retiring=False, coalesce_reads=False):
        if self.budget is not expected:
            raise ValueError("stale proposal")
        if type(replace_server) is not bool or (replace_server and expected is None):
            raise ValueError("invalid replacement")
        # Iterating caller-supplied pins can itself run a completion or a
        # second reservation. Finish that work before taking the snapshot.
        if isinstance(pins, str):
            raise ValueError("invalid pins")
        try:
            pins = tuple(pins)
        except TypeError as exc:
            raise ValueError("invalid pins") from exc
        if self.budget is not expected:
            raise ValueError("stale proposal")
        if pins and not roots:
            raise ValueError("invalid pins")
        changing = replace_server or tier is not None or override is not ...
        if expected is None and tier is None:
            raise ValueError("unsigned")
        requested = override if override is not ... else (expected.override if expected else None)
        if requested is not None and (type(requested) is not int or not 0 <= requested < 1 << 64):
            raise ValueError("invalid override")
        proposal = expected
        if changing:
            epoch = 0 if expected is None or replace_server else expected.epoch
            if epoch >= MAX_GENERATION:
                raise ValueError("epoch exhausted")
            proposal = Budget(epoch + 1,
                              tier if tier is not None else expected.tier, requested)
        if type(proposal.tier) is not str or proposal.tier not in TIERS:
            raise ValueError("unsigned")
        ticket = None
        incarnation, serial = (object(), 0) if replace_server else (self.incarnation, self.serial)
        pools, backlog, physical = self.pools.copy(), self.backlog, self.physical
        if roots:
            if serial >= MAX_GENERATION:
                raise ValueError("ticket exhausted")
            batch = unique(closure(roots))
            # Each reader or fence gets one distinct acknowledgement key.
            # Repeated callbacks must never release another holder.
            if (any(type(p) is not str or not p or p in ("complete", "retire") for p in pins)
                    or len(set(pins)) != len(pins)):
                raise ValueError("invalid pins")
            # Price only incoming identities against the current ledger.
            # A pin keeps an allocation charged even after its last ready user.
            reads = set()
            waiting = set()
            for key, asset in batch.items():
                if key in self.assets:
                    if self.assets[key] != asset:
                        raise ValueError("conflicting identity")
                    if not self.ready[key]:
                        if (revive_retiring and key in self.published
                                and not self._is_reading_anywhere(key)):
                            # Re-promote an already-published immutable retiring asset without drain stall.
                            pass
                        elif (coalesce_reads and not replace_server
                              and self._has_active_reader(key, proposal.epoch, incarnation)):
                            # Coalesce onto the active non-retiring in-flight read without duplicate backlog.
                            waiting.add(key)
                        else:
                            raise ValueError("await drain")
                else:
                    reads.add(key)
                    pools[TEXTURE if asset.kind == LEVEL else asset.kind] += asset.decoded
                    backlog += asset.decoded
            incoming = unique(row for k in reads for row in batch[k].allocations)
            for name, amount in incoming.items():
                if name not in self.allocations:
                    physical += amount
                elif self.allocations[name] != amount:
                    raise ValueError("conflicting identity")
            ticket = proposal.epoch, serial + 1, incarnation
            lease = Lease(tuple(batch.values()), frozenset(reads), frozenset(pins), False, frozenset(waiting))
        limits = {TEXTURE: proposal.cap, MATERIAL: 8 * MIB, TILE: 64 * MIB, LAYERS: 24 * MIB}
        if any(pools[k] > cap for k, cap in limits.items()):
            raise ValueError("pool")
        if backlog > BACKLOG:
            raise ValueError("backlog")
        if not self.fits_process(proposal, physical):
            raise ValueError("physical")
        # Price the overlap before retiring anything. Only replacement
        # requires a walk to close the outgoing incarnation's admissions.
        outgoing = ([t for t, row in self.leases.items()
                     if t[2] is self.incarnation and not row.retiring] if replace_server else ())
        # Serialized, callback-free commit. Native storage for all new
        # descriptors, holder counts and ticket rows must be prepaid.
        self.budget = proposal
        self.incarnation, self.serial = incarnation, serial
        if ticket:
            self.pools, self.backlog, self.physical = pools, backlog, physical
            self.leases[ticket] = lease
            self.allocations.update(incoming)
            for key, asset in batch.items():
                if key in reads:
                    self.assets[key] = asset
                    for name, _ in asset.allocations:
                        self.owners[name] += 1
                elif key not in waiting:
                    self.ready[key] += 1
                self.holders[key] += 1
            self.serial += 1
        # The incoming batch has acquired every reused ready dependency.
        # Cancel old work without acknowledging any worker, reader or fence.
        for old in outgoing:
            self.event(old, "retire")
        return ticket

    def _release(self, lease):
        for asset in lease.assets:
            key = asset.key
            self.holders[key] -= 1
            if self.holders[key]:
                continue
            del self.holders[key], self.assets[key]
            self.published.discard(key)
            pool = TEXTURE if asset.kind == LEVEL else asset.kind
            self.pools[pool] -= asset.decoded
            if not self.pools[pool]:
                del self.pools[pool]
            for name, _ in asset.allocations:
                self.owners[name] -= 1
                if not self.owners[name]:
                    self.physical -= self.allocations.pop(name)
                    del self.owners[name]

    def event(self, ticket, event):
        if (type(ticket) is not tuple or len(ticket) != 3 or type(ticket[2]) is not object
                or type(ticket[0]) is not int or type(ticket[1]) is not int or type(event) is not str):
            return False
        lease = self.leases.get(ticket)
        if not lease:
            return False
        previous = lease
        publish = False
        completed_reads = frozenset()
        if event == "complete":
            if not lease.reading:
                return False
            # Both OS pressure and unrelated commitments can change while the worker runs.
            can_publish = (ticket[2] is self.incarnation and ticket[0] == self.budget.epoch
                           and not lease.retiring and self.fits_process(self.budget, self.physical))
            for key in lease.reading:
                self.backlog -= self.assets[key].decoded
            if can_publish and not lease.waiting:
                publish = True
                completed_reads = lease.reading
                for key in lease.reading:
                    self.ready[key] += 1
                    self.published.add(key)
                lease = lease._replace(reading=frozenset(), retiring=False)
            elif can_publish and lease.waiting:
                # Defer publishing dependent assets until all coalesced prerequisite reads publish.
                lease = lease._replace(reading=frozenset(), staged=lease.staged | lease.reading,
                                       retiring=False)
            else:
                lease = lease._replace(reading=frozenset(), waiting=frozenset(),
                                       staged=frozenset(), retiring=True)
        elif event == "retire":
            if lease.retiring:
                return False
            lease = lease._replace(retiring=True, waiting=frozenset(), staged=frozenset())
        else:
            if event not in lease.pins:
                return False
            lease = lease._replace(pins=lease.pins - {event})
        if lease.retiring and not previous.retiring:
            for asset in previous.assets:
                if (asset.key not in previous.reading and asset.key not in previous.waiting
                        and asset.key not in previous.staged):
                    self.ready[asset.key] -= 1
                    if not self.ready[asset.key]:
                        del self.ready[asset.key]
        if lease.retiring and not lease.reading and not lease.pins:
            del self.leases[ticket]
            self._release(lease)
        else:
            self.leases[ticket] = lease
        if (event == "complete" and (publish or lease.retiring)) or (
                event == "retire" and (previous.reading or previous.staged)):
            # Fixed-point propagation across chained coalesced waiters (t1 -> t2 -> t3).
            if publish:
                pending_ok = set(completed_reads)
                pending_fail = set()
            else:
                pending_ok = set()
                pending_fail = set(previous.reading | previous.staged)
            while pending_ok or pending_fail:
                next_ok = set()
                next_fail = set()
                for waiter_ticket in tuple(self.leases):
                    waiter = self.leases.get(waiter_ticket)
                    if not waiter or not waiter.waiting:
                        continue
                    failed = waiter.waiting & pending_fail
                    if failed:
                        prev_waiter = waiter
                        next_fail.update(prev_waiter.reading | prev_waiter.staged)
                        waiter = waiter._replace(waiting=frozenset(), staged=frozenset(), retiring=True)
                        if not prev_waiter.retiring:
                            for asset in prev_waiter.assets:
                                if (asset.key not in prev_waiter.reading
                                        and asset.key not in prev_waiter.waiting
                                        and asset.key not in prev_waiter.staged):
                                    self.ready[asset.key] -= 1
                                    if not self.ready[asset.key]:
                                        del self.ready[asset.key]
                        if not waiter.reading and not waiter.pins:
                            del self.leases[waiter_ticket]
                            self._release(waiter)
                        else:
                            self.leases[waiter_ticket] = waiter
                        continue
                    matched = waiter.waiting & pending_ok
                    if not matched:
                        continue
                    waiter_valid = (not waiter.retiring
                                    and waiter_ticket[2] is self.incarnation
                                    and waiter_ticket[0] == self.budget.epoch
                                    and self.fits_process(self.budget, self.physical))
                    if waiter_valid:
                        for key in matched:
                            self.ready[key] += 1
                        remaining = waiter.waiting - matched
                        staged = waiter.staged
                        if not remaining and not waiter.reading and staged:
                            for key in staged:
                                self.ready[key] += 1
                                self.published.add(key)
                            next_ok.update(staged)
                            staged = frozenset()
                        self.leases[waiter_ticket] = waiter._replace(waiting=remaining, staged=staged)
                    else:
                        prev_waiter = waiter
                        next_fail.update(prev_waiter.reading | prev_waiter.staged)
                        waiter = waiter._replace(waiting=frozenset(), staged=frozenset(), retiring=True)
                        if not prev_waiter.retiring:
                            for asset in prev_waiter.assets:
                                if (asset.key not in prev_waiter.reading
                                        and asset.key not in prev_waiter.waiting
                                        and asset.key not in prev_waiter.staged):
                                    self.ready[asset.key] -= 1
                                    if not self.ready[asset.key]:
                                        del self.ready[asset.key]
                        if not waiter.reading and not waiter.pins:
                            del self.leases[waiter_ticket]
                            self._release(waiter)
                        else:
                            self.leases[waiter_ticket] = waiter
                pending_ok = next_ok
                pending_fail = next_fail
        return publish


class AssetEpochTests(unittest.TestCase):
    def setUp(self):
        self.server = Server()

    def reserve(self, *assets, **options):
        return self.server.apply(self.server.budget, *assets, **options)

    def refused(self, reason, *assets, **options):
        s = self.server
        before = s.budget, s.incarnation, s.serial, s.leases.copy()
        with self.assertRaisesRegex(ValueError, reason):
            self.reserve(*assets, **options)
        self.assertIs(s.budget, before[0])
        self.assertEqual((s.budget, s.incarnation, s.serial, s.leases), before)
        self.verify_ledger()

    def verify_ledger(self):
        s = self.server
        self.assertEqual((dict(s.pools), s.backlog, s.physical), account(s.leases))
        held = [a for lease in s.leases.values() for a in lease.assets]
        self.assertEqual(s.assets, {a.key: a for a in held})
        self.assertEqual(dict(s.holders), Counter(a.key for a in held))
        self.assertEqual(dict(s.ready), Counter(a.key for lease in s.leases.values()
                                               if not lease.retiring for a in lease.assets
                                               if a.key not in lease.reading
                                               and a.key not in lease.waiting
                                               and a.key not in lease.staged))
        backing = [r for a in s.assets.values() for r in a.allocations]
        self.assertEqual(s.allocations, unique(backing))
        self.assertEqual(dict(s.owners), Counter(k for k, _ in backing))

    def test_material_edges_and_mobile_limit(self):
        self.reserve(tier="ML")
        tex = texture("albedo", 9)
        mat = Asset("paint", MATERIAL, 8 * MIB, (("mat", 16),), (tex,))
        terrain = Asset("hill", LAYERS, 1, (("gpu", 9),), (mat,))
        for invalid in (replace(terrain, dependencies=(tex,)),
                        replace(terrain, dependencies=(mat, mat)),
                        replace(tex, dependencies=(mat,)),
                        replace(mat, dependencies=(terrain,))):
            self.refused("invalid dependency", invalid)
        self.refused("pool", replace(terrain, dependencies=(replace(mat, decoded=8 * MIB + 1),)))
        self.refused("pool", terrain, override=8)
        self.load(terrain, override=9)
        self.verify_ledger()
        self.assertEqual(self.server.physical, 34)

    def test_replacement_restarts_counters_but_only_acknowledges_own_work(self):
        for order in permutations(("reader", "fence", "complete")):
            s = self.server = Server()
            pins = ("reader", "fence")
            old = self.reserve(texture("old", 8), tier="ML", pins=pins)
            old_budget = s.budget
            live = self.reserve(texture("new", 4), replace_server=True, pins=pins)
            self.assertEqual(old[:2], live[:2])
            self.assertIsNot(old[2], live[2])
            self.assertEqual(s.budget, old_budget)
            with self.assertRaisesRegex(ValueError, "stale proposal"):
                s.apply(old_budget, texture("late", 1))
            self.assertTrue(s.leases[old].retiring)
            self.assertEqual(s.backlog, 12)
            self.assertTrue(s.event(live, "complete"))
            for i, event in enumerate(order):
                for duplicate in ("retire", event, event):
                    self.assertFalse(s.event(old, duplicate))
                self.assertEqual(s.physical, 12 if i < 2 else 4)
                self.assertEqual(s.backlog, 8 if "complete" in order[i+1:] else 0)
                self.assertEqual(s.leases[live].pins, frozenset(pins))
                self.assertEqual(s.ready, {"new": 1})
                self.verify_ledger()
            for event in ("retire", *pins):
                s.event(live, event)
            self.verify_ledger()
            self.assertFalse(s.leases)

    def test_replacement_checks_combined_terrain_and_backlog_before_cancellation(self):
        s = self.server
        layers = Asset("west", LAYERS, 24 * MIB, (("W", 24 * MIB),))
        east = replace(layers, key="east", allocations=(("E", 24 * MIB),))
        old = self.reserve(layers, tier="ML", pins=("reader",))
        self.refused("pool", east, replace_server=True)
        self.assertTrue(s.event(old, "complete"))
        self.refused("pool", east, replace_server=True)
        self.reserve(replace_server=True)
        self.refused("pool", east)
        self.refused("await drain", layers)
        s.event(old, "reader")
        self.load(east)
        self.assertEqual(s.pools[LAYERS], 24 * MIB)
        first = self.reserve(texture("first", BACKLOG), pins=("fence",))
        second = texture("second", BACKLOG)
        self.refused("backlog", second, replace_server=True)
        s.event(first, "retire")
        self.refused("backlog", texture("one", 1), replace_server=True)
        self.reserve(replace_server=True)
        self.assertFalse(s.event(first, "complete"))
        self.reserve(second, replace_server=True)
        self.assertEqual((s.backlog, s.physical), (BACKLOG, 2 * BACKLOG))
        s.event(first, "fence")
        self.assertEqual(s.physical, BACKLOG)
        self.verify_ledger()

    def test_replacement_validates_whole_batch_then_acquires_ready_dependencies(self):
        s = self.server
        tail = Asset("tail", TEXTURE, 5, (("gpu", 16),))
        level = Asset("level", LEVEL, 3, tail.allocations, (tail,))
        old = self.load(tail, tier="MH", override=8, pins=("reader",))
        s.other, s.pressure = 1, 17
        self.refused("physical", level, texture("other", 1), override=9, replace_server=True)
        self.refused("pool", level, texture("other", 1), replace_server=True)
        self.refused("conflicting identity", level, replace(tail, key="alt", allocations=(("gpu", 1),)),
                     replace_server=True)
        self.refused("missing tail", level, replace(level, dependencies=()), replace_server=True)
        self.refused("invalid pins", level, pins=None, replace_server=True)
        self.refused("invalid replacement", level, replace_server=1)
        live = self.reserve(level, replace_server=True)
        self.assertEqual(s.ready, {"tail": 1})
        self.assertEqual(s.holders, {"tail": 2, "level": 1})
        self.assertEqual((s.backlog, s.physical), (3, 16))
        self.assertTrue(s.event(live, "complete"))
        s.event(old, "reader")
        self.assertEqual(s.owners, {"gpu": 2})
        self.verify_ledger()
        self.reserve(replace_server=True)
        self.assertFalse(s.leases)
        self.verify_ledger()

    def test_replacement_downgrade_requires_headroom_across_incarnations(self):
        self.reserve(tier="MH")
        for i in range(6):
            self.load(texture(str(i), BACKLOG), pins=("reader",))
        extra = self.load(texture("extra", 16*MIB + 1), pins=("fence",))
        self.refused("pool", tier="ML", replace_server=True)
        self.server.event(extra, "retire")
        self.refused("pool", tier="ML", replace_server=True)
        self.server.event(extra, "fence")
        self.load(texture("last", 16*MIB), tier="ML", replace_server=True)
        self.assertEqual(self.server.pools[TEXTURE], 400 * MIB)
        self.assertEqual(self.server.ready, {"last": 1})
        self.verify_ledger()

    def test_replacement_during_pin_collection_and_three_incarnations_at_capacity(self):
        s = self.server
        old = self.reserve(texture("old", BACKLOG//4), tier="ML")
        intermediate = []

        def replace_while_collecting():
            intermediate.append(self.reserve(texture("middle", BACKLOG//4), replace_server=True))
            yield "reader"

        with self.assertRaisesRegex(ValueError, "stale proposal"):
            self.reserve(texture("stale", 1), replace_server=True, pins=replace_while_collecting())
        middle, = intermediate
        self.refused("backlog", texture("new", BACKLOG//2 + 1), replace_server=True)
        live = self.reserve(texture("new", BACKLOG//2), replace_server=True)
        self.assertEqual(s.backlog, BACKLOG)
        for invalid in ((1, 1, object()), (1, 1, []), (True, 1, old[2]), old[:2]):
            self.assertFalse(s.event(invalid, "complete"))
            self.assertEqual(s.backlog, BACKLOG)
        self.assertFalse(s.event(middle, "complete"))
        self.assertTrue(s.event(live, "complete"))
        self.assertFalse(s.event(old, "complete"))
        self.assertEqual(s.ready, {"new": 1})
        self.assertEqual((s.physical, s.backlog), (BACKLOG//2, 0))
        self.verify_ledger()

    def test_last_generation_drains_without_counter_wrap_or_alias_overcharge(self):
        s = self.server
        s.budget = Budget(MAX_GENERATION - 1, "ML", None)
        s.serial = MAX_GENERATION - 1
        a = Asset("a", TEXTURE, 1, (("same", 16), ("same", 16)))
        self.refused("conflicting identity", replace(a, allocations=(("same", 16), ("same", 17))))
        t = self.reserve(a, override=1)
        self.assertEqual(t[:2], (MAX_GENERATION, MAX_GENERATION))
        self.assertEqual(s.owners, {"same": 1})
        self.refused("epoch exhausted", tier="MH")
        self.refused("ticket exhausted", a)
        self.assertTrue(s.event(t, "complete"))
        s.event(t, "retire")
        self.verify_ledger()
        self.assertFalse(s.leases)

    def test_retiring_tail_during_level_read(self):
        s = self.server
        tail = texture("tail", 5)
        level = Asset("level", LEVEL, 3, tail.allocations, (tail,))
        first = self.load(tail, tier="ML")
        pending = self.reserve(level, pins=("reader",))
        s.event(first, "retire")
        # The pending level holds an already published tail independently.
        shared = self.reserve(tail)
        self.assertFalse(s.leases[shared].reading)
        s.event(shared, "retire")
        s.pressure = 4
        self.assertFalse(s.event(pending, "complete"))
        self.refused("await drain", tail)
        s.event(pending, "reader")
        self.verify_ledger()
        self.assertFalse(s.assets)

    def test_shared_backing_event_differential(self):
        s = self.server
        self.reserve(tier="ML")
        rng = Random(41)
        tails = [Asset(str(i), TEXTURE, i+1, ((str(i//3), 16),)) for i in range(10)]
        levels = [Asset("level" + t.key, LEVEL, 2, t.allocations, (t,)) for t in tails]
        for _ in range(500):
            s.pressure = rng.choice((32, 64, 128))
            if not s.leases or rng.random() < 0.45:
                wanted = rng.sample(levels + tails, rng.randint(1, 3))
                try:
                    self.reserve(*wanted, pins=("gpu",))
                except ValueError as exc:
                    self.assertIn(str(exc), ("await drain", "physical"))
            elif rng.random() < 0.15:
                if s.physical <= s.pressure:
                    self.reserve(tier=rng.choice(("MH", "ML")))
            else:
                s.event(rng.choice(tuple(s.leases)), rng.choice(("retire", "complete", "gpu")))
            self.verify_ledger()
        for ticket in tuple(s.leases):
            for event in ("retire", "complete", "gpu", "gpu"):
                s.event(ticket, event)
                self.verify_ledger()
        self.assertFalse(s.leases)

    def test_admission_and_publication_visit_only_the_changed_ticket(self):
        class Visits(dict):
            count = 0

            def values(self):
                for lease in super().values():
                    self.count += 1
                    yield lease

        s = self.server
        self.reserve(tier="ML")
        s.leases = Visits()
        control = Visits()
        for i in range(256):
            ticket = self.reserve(texture(str(i), 1))
            control[ticket] = s.leases[ticket]
            self.assertEqual((s.pools, s.backlog, s.physical), account(control))
            self.assertTrue(s.event(ticket, "complete"))
            control[ticket] = s.leases[ticket]
            self.assertEqual((s.pools, s.backlog, s.physical), account(control))
        self.assertEqual((control.count, s.leases.count), (131584, 0))
        self.verify_ledger()

    def load(self, *assets, **options):
        ticket = self.reserve(*assets, **options)
        self.assertTrue(self.server.event(ticket, "complete"))
        return ticket

    def test_signed_boot_set_clear_and_fallback(self):
        s = self.server
        self.refused("unsigned", texture("first", 1))
        self.refused("unsigned", tier="mobile")
        self.reserve(tier="ML")
        first = s.budget
        self.assertEqual(first.cap, 400 * MIB)
        self.reserve(override=600 * MIB)
        self.assertEqual(s.budget.cap, 400 * MIB)
        self.reserve(override=None)
        self.assertEqual(s.budget, Budget(3, "ML", None))
        self.assertEqual(s.budget.cap, 400 * MIB)
        with self.assertRaisesRegex(ValueError, "stale proposal"):
            s.apply(first, tier="MH")
        self.reserve(override=0)
        self.refused("pool", texture("first", 1))
        self.reserve(tier="MH")
        self.assertEqual(s.budget.cap, 0)
        self.reserve(override=None)
        self.assertEqual(s.budget.cap, 600 * MIB)
        self.reserve(override=500 * MIB)
        self.reserve(tier="ML")
        self.assertEqual(s.budget.cap, 400 * MIB)

    def test_rejected_change_keeps_work_and_clear_invalidates_old_ticket(self):
        s = self.server
        first = self.reserve(texture("first", 8), tier="ML", override=16)
        self.refused("pool", override=7)
        self.assertTrue(s.event(first, "complete"))
        next_asset = texture("next", 8)
        stale = self.reserve(next_asset)
        self.reserve(override=None)
        self.refused("await drain", next_asset)
        self.assertFalse(s.event(stale, "complete"))
        current = self.reserve(next_asset)
        self.assertFalse(s.event(stale, "complete"))
        self.assertEqual(account(s.leases), ({TEXTURE: 16}, 8, 16))
        self.assertTrue(s.event(current, "complete"))
        self.assertEqual(s.budget.cap, 400 * MIB)

    def test_dependency_and_first_read_have_no_exception(self):
        self.reserve(tier="ML")
        self.refused("backlog", texture("huge", BACKLOG + 1))
        tail = texture("tail", 1)
        self.refused("missing size", replace(tail, allocations=()))
        level = Asset("level", LEVEL, BACKLOG, (("levels", BACKLOG),), (tail,))
        self.refused("backlog", level)
        self.refused("missing tail", replace(level, dependencies=()))
        self.load(tail)
        ticket = self.reserve(level)
        self.refused("backlog", texture("later", 1))
        self.assertTrue(self.server.event(ticket, "complete"))
        self.assertEqual(account(self.server.leases), ({TEXTURE: BACKLOG + 1}, 0, BACKLOG + 1))

    def test_tail_and_levels_share_one_cap_before_and_after_upload(self):
        self.reserve(tier="ML", override=12)
        tail = Asset("tail", TEXTURE, 4, (("gpu", 16384),))
        a = Asset("a", LEVEL, 3, tail.allocations, (tail,))
        b = Asset("b", LEVEL, 5, tail.allocations, (tail,))
        self.refused("pool", a, replace(b, decoded=6))
        ticket = self.reserve(a, b, tail)
        self.assertEqual(account(self.server.leases), ({TEXTURE: 12}, 12, 16384))
        self.assertTrue(self.server.event(ticket, "complete"))
        self.reserve(a)
        self.server.event(ticket, "retire")
        self.assertEqual(account(self.server.leases), ({TEXTURE: 7}, 0, 16384))

    def test_mh_to_ml_rejects_pins_and_incoming_then_retries_at_equality(self):
        s = self.server
        self.reserve(tier="MH")
        for i in range(6):
            self.load(texture(str(i), BACKLOG))
        old = self.load(texture("old", 16 * MIB + 1), pins=("reader", "fence"))
        s.event(old, "retire")
        self.refused("pool", tier="ML")
        s.event(old, "fence")
        self.refused("pool", tier="ML")
        s.event(old, "reader")
        self.refused("pool", texture("new", 16 * MIB + 1), tier="ML")
        self.load(texture("new", 16 * MIB), tier="ML")
        self.assertEqual(account(s.leases)[0][TEXTURE], 400 * MIB)
        self.refused("pool", texture("extra", 1))

    def test_old_worker_reader_fence_order_and_repeated_callback(self):
        for order in permutations(("reader", "fence", "complete")):
            s = Server()
            old = s.apply(None, texture("a:1", 8), tier="MH", pins=("reader", "fence"))
            s.apply(s.budget, tier="ML")
            new = s.apply(s.budget, texture("a:2", 4))
            s.pressure = 4
            for i, event in enumerate(order):
                self.assertFalse(s.event(old, event))
                self.assertEqual(account(s.leases)[2], 12 if i < 2 else 4)
            self.assertFalse(s.event(old, "complete"))
            self.assertTrue(s.event(new, "complete"))
            self.assertFalse(s.event(new, "complete"))
            self.assertEqual(account(s.leases), ({TEXTURE: 4}, 0, 4))

    def test_frozen_charges_and_independent_reader_receipts(self):
        s = self.server
        asset = texture("image", 8)
        self.refused("missing backing", replace(asset, allocations=(["image", 8],)), tier="ML")
        for pins in ("gpu", ("reader", "reader"), ("complete",), ("retire",)):
            self.refused("invalid pins", asset, tier="ML", pins=pins)
        ticket = self.load(asset, tier="ML", pins=("reader1", "reader2", "fence"))
        for event in ("retire", "reader1", "reader1", "fence"):
            self.assertFalse(s.event(ticket, event))
            self.assertEqual(account(s.leases)[2], 8)
        self.assertFalse(s.event(ticket, "reader2"))
        self.assertFalse(s.leases)

    def test_reinitializing_pinned_asset_cannot_free_pool_or_backing(self):
        s = self.server
        asset = texture("old", 8)
        old = self.load(asset, tier="ML", override=8, pins=("reader",))
        asset.__init__(**vars(texture("old", 1)))
        incoming = texture("new", 7)
        self.refused("pool", incoming)
        s.event(old, "retire")
        self.assertEqual(account(s.leases), ({TEXTURE: 8}, 0, 8))
        self.refused("pool", incoming)
        s.event(old, "reader")
        self.load(incoming)

    def test_nested_charges_and_published_budget_are_immutable(self):
        s = self.server
        tail = texture("tail", 7)
        level = Asset("level", LEVEL, 1, (("level", 1),), (tail,))
        ticket = self.reserve(level, tier="ML", override=8)
        tail.__init__(**vars(texture("tail", 1)))
        self.assertEqual(account(s.leases), ({TEXTURE: 8}, 8, 8))
        self.assertEqual(s.leases[ticket].assets[-1].dependencies[0].decoded, 7)
        s.budget.__init__(2, "MH", None)
        self.assertEqual(s.budget, Budget(1, "ML", 8))
        self.assertTrue(s.event(ticket, "complete"))
        self.refused("pool", texture("new", 1))

    def test_pin_collection_precedes_the_epoch_and_lease_snapshot(self):
        s = self.server
        self.reserve(tier="MH")
        original = s.budget
        self.refused("invalid pins", pins=("reader",))

        def change_tier():
            self.load(texture("first", 8), tier="ML", override=12)
            yield "reader"

        with self.assertRaisesRegex(ValueError, "stale proposal"):
            self.reserve(texture("late", 8), pins=change_tier())
        self.assertEqual(s.budget, Budget(2, "ML", 12))
        self.assertEqual(account(s.leases), ({TEXTURE: 8}, 0, 8))
        with self.assertRaisesRegex(ValueError, "stale proposal"):
            s.apply(original, texture("late", 8), pins=change_tier())

        def take_remaining_space():
            self.load(texture("second", 4))
            yield "fence"

        with self.assertRaisesRegex(ValueError, "pool"):
            self.reserve(texture("overflow", 1), pins=take_remaining_space())
        self.assertEqual(account(s.leases), ({TEXTURE: 12}, 0, 12))
        self.assertEqual(s.serial, 2)

    def test_physical_guard_survives_tiny_logical_requests(self):
        s = self.server
        self.reserve(tier="MH")
        small = Asset("small", TEXTURE, 1, (("gpu", 16384), ("host", 16384)))
        s.other = 1536 * MIB - 32768 + 1
        self.refused("physical", small, tier="ML")
        s.other -= 1
        self.load(small, tier="ML")
        self.refused("physical", texture("extra", 1))
        self.refused("conflicting identity", Asset("bad", TEXTURE, 1, (("gpu", 1),)))
        s.pressure = 1536 * MIB - 1
        self.refused("physical", tier="MH")
        self.assertEqual(account(s.leases), ({TEXTURE: 1}, 0, 32768))

    def test_publication_rechecks_pressure_and_tier_with_pins(self):
        for pressure, other in ((0, 0), (12, 12), (1 << 64, 1536 * MIB)):
            with self.subTest(pressure=pressure, other=other):
                s = Server()
                ticket = s.apply(None, texture("tiny", 1), tier="ML", pins=("reader", "fence"))
                s.pressure, s.other = pressure, other
                self.assertFalse(s.event(ticket, "complete"))
                self.assertEqual(account(s.leases), ({TEXTURE: 1}, 0, 1))
                self.assertTrue(s.leases[ticket].retiring)
                s.pressure, s.other = 1, 0
                self.assertFalse(s.event(ticket, "complete"))
                s.event(ticket, "reader")
                self.assertEqual(account(s.leases)[2], 1)
                s.event(ticket, "fence")
                self.assertFalse(s.leases)

    def test_return_to_original_tier_cannot_revive_stale_work(self):
        s = self.server
        old = self.reserve(texture("old", 1), tier="MH")
        self.reserve(tier="ML")
        self.refused("pool", tier="MH", override=0)
        new = self.reserve(texture("new", 2), tier="MH")
        self.assertFalse(s.event(old, "complete"))
        self.assertEqual(account(s.leases), ({TEXTURE: 2}, 2, 2))
        self.assertTrue(s.event(new, "complete"))

    def test_publication_counts_retiring_backing_and_accepts_exact_fit(self):
        s = self.server
        old = self.load(Asset("old", TEXTURE, 1, (("gpu", 16384),)), tier="ML", pins=("fence",))
        s.event(old, "retire")
        new = self.reserve(texture("new", 1))
        s.pressure = 16384
        self.assertFalse(s.event(new, "complete"))
        self.assertEqual(account(s.leases)[2], 16384)
        s.event(old, "fence")
        retry = self.reserve(texture("new", 1))
        s.other = 16383
        self.assertFalse(s.event(new, "complete"))
        self.assertTrue(s.event(retry, "complete"))

    def test_terrain_prefetch_cannot_borrow_tile_headroom(self):
        self.reserve(tier="ML")
        old = self.load(Asset("west", LAYERS, 24 * MIB, (("W", 24 * MIB),)))
        incoming = Asset("east", LAYERS, 24 * MIB, (("E", 24 * MIB),))
        self.refused("pool", incoming)
        self.server.event(old, "retire")
        self.load(incoming)
        self.load(Asset("tile", TILE, 64 * MIB, (("T", 64 * MIB),)))
        self.refused("pool", Asset("more", TILE, 1, (("U", 1),)))

    def test_bad_alias_cannot_hide_behind_an_equal_receipt(self):
        original = texture("asset", 1)
        ticket = self.load(original, tier="ML")
        for bad in (True, 1.0):
            self.refused("missing backing", replace(original, key="alias",
                                                    allocations=(("asset", bad),)))
            self.assertFalse(self.server.event((ticket[0], bad, ticket[2]), "retire"))
            self.assertIn(ticket, self.server.leases)
        self.refused("invalid dependency", replace(original, kind=2.0))
        self.refused("invalid dependency", replace(original, dependencies=[]))

    def test_retiring_immutable_revival_avoids_await_drain(self):
        # A -> B (retire A while pinned) -> A revival re-promotes the published immutable asset
        # without stalling on await drain or charging duplicate backlog/physical backing.
        s = self.server
        asset_a = texture("texA:v1", 16 * MIB)
        t1 = self.load(asset_a, tier="ML", pins=("gpu",))
        s.event(t1, "retire")
        self.assertEqual(s.ready, {})
        self.refused("await drain", asset_a)
        t2 = self.reserve(asset_a, revive_retiring=True)
        self.assertFalse(s.leases[t2].reading)
        self.assertEqual(s.ready, {"texA:v1": 1})
        self.assertEqual(s.holders, {"texA:v1": 2})
        self.assertEqual((s.backlog, s.physical), (0, 16 * MIB))
        self.verify_ledger()
        s.event(t1, "gpu")
        self.assertEqual(s.ready, {"texA:v1": 1})
        self.verify_ledger()
        # Negative control: an unpublished failed read must NEVER be revived.
        failed_asset = texture("texFail:v1", 8 * MIB)
        tf = self.reserve(failed_asset, pins=("gpu",))
        s.pressure = 16 * MIB
        self.assertFalse(s.event(tf, "complete"))
        s.pressure = 1 << 64
        self.refused("await drain", failed_asset, revive_retiring=True)
        s.event(tf, "gpu")
        s.event(t2, "retire")
        self.verify_ledger()
        self.assertFalse(s.leases)

    def test_inflight_shared_dep_read_coalescing(self):
        # Two concurrent materials sharing an in-flight texture coalesce onto the single read
        # instead of starving on await drain or double-charging backlog/physical backing.
        s = self.server
        self.reserve(tier="ML")
        shared_tex = texture("shared_albedo:v1", 16 * MIB)
        mat1 = Asset("mat1:v1", MATERIAL, 1 * MIB, (("m1", 1 * MIB),), (shared_tex,))
        mat2 = Asset("mat2:v1", MATERIAL, 1 * MIB, (("m2", 1 * MIB),), (shared_tex,))
        t1 = self.reserve(mat1)
        self.refused("await drain", mat2)
        t2 = self.reserve(mat2, coalesce_reads=True)
        self.assertEqual(s.leases[t2].reading, frozenset({"mat2:v1"}))
        self.assertEqual(s.leases[t2].waiting, frozenset({"shared_albedo:v1"}))
        self.assertEqual(s.backlog, 18 * MIB)  # shared_tex charged once!
        self.assertEqual(s.physical, 18 * MIB)
        self.verify_ledger()
        # mat2 finishes reading BEFORE leader tex publishes: publication MUST defer (staged, not ready!).
        self.assertFalse(s.event(t2, "complete"))
        self.assertEqual(s.ready, {})
        self.assertEqual(s.leases[t2].staged, frozenset({"mat2:v1"}))
        self.assertNotIn("mat2:v1", s.published)
        self.verify_ledger()
        # Once leader t1 completes, both t1 and deferred t2 publish atomically.
        self.assertTrue(s.event(t1, "complete"))
        self.assertEqual(s.ready, {"mat1:v1": 1, "mat2:v1": 1, "shared_albedo:v1": 2})
        self.assertFalse(s.leases[t2].waiting)
        self.assertFalse(s.leases[t2].staged)
        self.verify_ledger()
        s.event(t1, "retire")
        s.event(t2, "retire")
        self.verify_ledger()
        self.assertFalse(s.leases)
        # Failure propagation: if leader read fails under pressure, deferred waiter never publishes and retires cleanly.
        t3 = self.reserve(mat1)
        t4 = self.reserve(mat2, coalesce_reads=True)
        self.assertFalse(s.event(t4, "complete"))
        self.assertEqual(s.ready, {})
        s.pressure = 1 * MIB
        self.assertFalse(s.event(t3, "complete"))
        self.assertEqual(s.ready, {})
        self.verify_ledger()
        self.assertFalse(s.leases)
        # 3-lease chained waiters (t1 -> t2 -> t3): deferring t2 to staged must NOT retire t3,
        # and t1 completing must cascade publication through t2.staged into t3 (and cascade failure on error).
        s.pressure = 1 << 64
        layers = Asset("hill:v1", LAYERS, 1 * MIB, (("h1", 1 * MIB),), (mat2,))
        c1 = self.reserve(mat1)
        c2 = self.reserve(mat2, coalesce_reads=True)
        c3 = self.reserve(layers, coalesce_reads=True)
        self.assertEqual(s.leases[c3].waiting, frozenset({"shared_albedo:v1", "mat2:v1"}))
        self.assertFalse(s.event(c2, "complete"))
        self.assertIn(c3, s.leases)
        self.assertFalse(s.leases[c3].retiring)
        self.assertFalse(s.event(c3, "complete"))
        self.assertEqual(s.ready, {})
        self.assertTrue(s.event(c1, "complete"))
        self.assertEqual(s.ready, {"shared_albedo:v1": 3, "mat1:v1": 1, "mat2:v1": 2, "hill:v1": 1})
        self.verify_ledger()
        for t in (c1, c2, c3):
            s.event(t, "retire")
        self.verify_ledger()
        self.assertFalse(s.leases)
        # Chained failure cascade: leader fails -> retires both c2 and c3 cleanly.
        f1 = self.reserve(mat1)
        f2 = self.reserve(mat2, coalesce_reads=True)
        f3 = self.reserve(layers, coalesce_reads=True)
        self.assertFalse(s.event(f2, "complete"))
        self.assertFalse(s.event(f3, "complete"))
        s.pressure = 1 * MIB
        self.assertFalse(s.event(f1, "complete"))
        self.assertEqual(s.ready, {})
        self.verify_ledger()
        self.assertFalse(s.leases)

    def test_contract_caps(self):
        text = (Path(__file__).resolve().parents[1] / "m7-architecture.md").read_text(encoding="utf-8")
        section = text.split('id="asset-budget-epoch"', 1)[1].split("Freeze the descriptor", 1)[0]
        for tier, (cap, _) in TIERS.items():
            self.assertIn(f"{tier} {cap // MIB} MiB", section)
        self.assertIn(f"mobile {BACKLOG // MIB} MiB upload backlog", section)


if __name__ == "__main__":
    unittest.main()
