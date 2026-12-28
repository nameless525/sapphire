"""WS2 fallback selection, MH seat ranks and CG6 packet reuse. No timing claims."""
from array import array
from bisect import bisect_right
from collections import deque, namedtuple
from dataclasses import dataclass, field
from heapq import heappop, heappush
from random import Random
from struct import Struct
from zlib import crc32


EMPTY = 0xFFFF
INF = ((1 << 64) - 1, EMPTY, EMPTY, EMPTY)
QUOTA = 1800
_Slice = namedtuple("_Slice", "extracted inspections comparisons")


@dataclass
class _MaskWork:
    """Extra operations in the optional packed selector, across the whole attempt."""
    discovery_checks: int = 0
    updates: int = 0
    leaf_reads: int = 0
    lane_visits: int = 0
    internal_pairs: int = 0
    restore_probes: int = 0


@dataclass
class _OrderWork(_MaskWork):
    """A single ordered interval per attempt, then normal packed repairs."""
    empty_checks: int = 0
    directory_probes: int = 0
    admissions: int = 0
    cursor_probes: int = 0
    cursor_updates: int = 0
    promotion_probes: int = 0
    fallbacks: int = 0


def _validate_capacity(graph):
    size = len(graph)
    if not (8 <= size <= 4096 and size & (size - 1) == 0):
        raise ValueError("invalid selector fixture")
    if sum(map(len, graph)) > 16384:
        raise ValueError("transit arc capacity")


def _validate_arcs(graph):
    _validate_capacity(graph)
    size = len(graph)
    if any(not (type(target) is int and type(weight) is int and type(edge) is int and
                0 <= target < size and 0 <= weight < 1 << 32 and 0 <= edge < EMPTY)
           for row in graph for target, weight, edge in row):
        raise ValueError("invalid transit arc")


@dataclass(frozen=True)
class _RouteOrder:
    """Cook at most nine multi-slice row proofs, bound to this exact immutable CSR.

    All destinations discovered by one expansion have the same hop count.
    At the source their first edges are the outgoing IDs. Later hops inherit
    one first edge, so the outgoing ID must not order those destinations.
    """
    graph: tuple
    sources: tuple = field(init=False)
    target_checks: int = field(init=False)
    rank_checks: int = field(init=False)

    def __post_init__(self):
        try:
            _validate_capacity(self.graph)
            graph = tuple(tuple(tuple(arc) for arc in row) for row in self.graph)
        except TypeError as error:
            raise ValueError("invalid transit row") from error
        _validate_arcs(graph)
        sources = []
        targets = ranks = 0
        for node, row in enumerate(graph):
            if len(row) <= QUOTA:
                continue
            for i in range(1, len(row)):
                a, cost_a, edge_a = row[i - 1]
                b, cost_b, edge_b = row[i]
                targets += 1
                if a >= b:
                    break
                ranks += 1
                if (cost_a, 0 if node else edge_a) > (cost_b, 0 if node else edge_b):
                    break
            else:
                sources.append(node)
        object.__setattr__(self, "graph", graph)
        object.__setattr__(self, "sources", tuple(sources))
        object.__setattr__(self, "target_checks", targets)
        object.__setattr__(self, "rank_checks", ranks)


class _Winners:
    """Dirty groups of eight. Indices in this tree fit the 2,048 B WS2 reservation."""

    def __init__(self, labels, mask_work=None):
        self.labels = labels
        self.width = len(labels) // 8
        assert self.width and self.width & (self.width - 1) == 0
        self.comparisons = 0
        self.work = mask_work
        self.ordered_source = None
        self.position = 0
        self.live_count = 0
        # A packed leaf replaces its absolute winner with (lane << 8) | live_bits.
        # The known source is already extracted at the first repair.
        self.tree = array("H", [EMPTY]) * self.width
        self.tree.extend([0 if self.work is not None else EMPTY] * self.width)
        assert self.tree.itemsize == 2 and len(self.tree) <= 1024

    def toggle(self, node):
        # Only first discovery and extraction change membership. Strict
        # decreases of an existing label still mark the whole ancestor path.
        slot = self.width + node // 8
        bit = 1 << (node % 8)
        self.tree[slot] ^= bit
        if isinstance(self.work, _OrderWork):
            self.live_count += 1 if self.tree[slot] & bit else -1
        self.work.updates += 1

    @classmethod
    def restore(cls, labels, mask_work):
        queue = cls(labels, mask_work)
        if mask_work is not None:
            mask_work.restore_probes += len(labels)
            queue._load_masks()
        queue.repair((1 << queue.width) - 1)
        return queue

    def _load_masks(self):
        for node, key in enumerate(self.labels):
            if key[0] != INF[0]:
                self.toggle(node)

    def promote(self):
        """Overwrite the old derived tree in place. Only leaf words need clearing."""
        self.work.fallbacks += 1
        self.work.promotion_probes += len(self.labels)
        self.ordered_source = None
        self.live_count = 0
        for slot in range(self.width, 2 * self.width):
            self.tree[slot] = 0
        self._load_masks()
        self.repair((1 << self.width) - 1)

    def _packed_child(self, slot):
        value = self.tree[slot]
        if slot < self.width:
            return value
        return 8 * (slot - self.width) + (value >> 8) if value else EMPTY

    def _packed_leaf(self, slot, first):
        self.work.leaf_reads += 1
        mask = live = self.tree[slot] & 255
        best = None
        while live:
            lane = (live & -live).bit_length() - 1
            live &= live - 1
            self.work.lane_visits += 1
            candidate = self.labels[first + lane]
            if best is None:
                best = candidate
            else:
                self.comparisons += 1
                best = min(best, candidate)
        return mask | ((best[3] % 8) << 8) if best is not None else 0

    def _packed_parent(self, slot):
        self.work.internal_pairs += 1
        a, b = self._packed_child(2 * slot), self._packed_child(2 * slot + 1)
        if a == EMPTY:
            return b
        if b == EMPTY:
            return a
        self.comparisons += 1
        return a if self.labels[a] <= self.labels[b] else b

    def _key(self, node):
        return INF if node == EMPTY else self.labels[node]

    def repair(self, dirty):
        if self.ordered_source is not None:
            # At a partial yield an empty prefix must not advance beyond
            # a future discovery. After the source finishes, only deletions
            # can retain this mode. Every skipped position is final.
            if not self.live_count:
                return EMPTY
            while True:
                self.work.cursor_probes += 1
                if self.labels[self.position][0] != INF[0]:
                    return self.position
                self.position += 1
        level = self.width
        while dirty:
            parents = 0
            while dirty:
                bit = dirty & -dirty
                i = bit.bit_length() - 1
                dirty ^= bit
                slot = level + i
                if self.work is not None:
                    winner = (self._packed_leaf(slot, 8 * i) if level == self.width
                              else self._packed_parent(slot))
                elif level == self.width:
                    first = 8 * i
                    winner = min(self.labels[i] for i in range(first, first + 8))[3]
                    self.comparisons += 7
                else:
                    a, b = self.tree[slot * 2:slot * 2 + 2]
                    winner = a if self._key(a) <= self._key(b) else b
                    self.comparisons += 1
                self.tree[slot] = winner
                # An in-place decrease of the same node can change the parent.
                if level > 1:
                    parents |= 1 << (i // 2)
            dirty = parents
            level //= 2
        return self.tree[1] if self.work is None else self._packed_child(1)


def _route_slices(graph, goal, indexed, *, checkpoint=None, blocked=(), mask_work=None):
    """One frozen attempt. Close the iterator on a relevant edit and start fresh."""
    proof = None
    if type(graph) is _RouteOrder:
        # All selectors may share this validated input for matched trials.
        # Only the optional order counters enable the specialized repairs.
        if isinstance(mask_work, _OrderWork):
            proof = graph
        graph = graph.graph
    else:
        _validate_arcs(graph)
    size = len(graph)
    if type(goal) is not int or not 0 <= goal < size:
        raise ValueError("invalid selector fixture")
    if checkpoint is not None and (type(checkpoint) is not int or not 1 <= checkpoint <= 16384):
        raise ValueError("invalid route checkpoint")
    blocked = tuple(blocked)
    if any(type(edge) is not int or not 0 <= edge < EMPTY for edge in blocked):
        raise ValueError("invalid closure")
    blocked = frozenset(blocked)
    # Node is the label's implicit bank index. The empty u16 winner has no
    # backing row, even before the first repair and after the last settlement.
    labels = [INF] * size
    settled = bytearray(size)
    if mask_work is not None and not indexed:
        raise ValueError("packed leaves require the tournament")
    queue = _Winners(labels, mask_work) if indexed else None
    node = edges = 0
    labels[node] = (0, 0, 0, node)
    key = None
    while node != EMPTY:
        extracted = []
        inspections = comparisons = 0
        while node != EMPTY and len(extracted) < QUOTA and inspections < QUOTA:
            dirty = 0
            if key is None:
                key = labels[node]
                extracted.append(key)
                if node == goal:
                    node = EMPTY
                    break
                settled[node] = 1
                if mask_work is not None and node:
                    if queue.ordered_source is None:
                        queue.toggle(node)
                    else:
                        queue.live_count -= 1
                        queue.position = node + 1
                        mask_work.cursor_updates += 1
                if proof is not None and len(graph[node]) > QUOTA:
                    # An empty frontier admits exactly one certified row.
                    # Never repeat the promotion charge in this attempt.
                    mask_work.empty_checks += 1
                    if not queue.live_count:
                        for source in proof.sources:
                            mask_work.directory_probes += 1
                            if source == node:
                                queue.ordered_source = node
                                mask_work.admissions += 1
                                proof = None
                                break
                labels[node] = INF
                dirty = 1 << (node // 8)
                cursor = 0
            row = graph[node]
            while cursor < len(row) and len(extracted) < QUOTA and inspections < QUOTA:
                target, weight, edge_id = row[cursor]
                cursor += 1
                inspections += 1
                edges += 1
                if edge_id not in blocked and not settled[target]:
                    proposed = (key[0] + weight, key[1] + 1, key[2] if node else edge_id, target)
                    if proposed < labels[target]:
                        if mask_work is not None:
                            if queue.ordered_source is not None and queue.ordered_source != node:
                                # This distinct hop may change the ordering.
                                # Include the new label in the single rebuild.
                                labels[target] = proposed
                                queue.promote()
                                dirty = 0
                            elif queue.ordered_source is not None:
                                # Strictly increasing targets cannot repeat.
                                queue.live_count += 1
                                mask_work.cursor_updates += 1
                                labels[target] = proposed
                            else:
                                mask_work.discovery_checks += 1
                                if labels[target][0] == INF[0]:
                                    queue.toggle(target)
                                labels[target] = proposed
                                dirty |= 1 << (target // 8)
                        else:
                            labels[target] = proposed
                            dirty |= 1 << (target // 8)
                if indexed and edges == checkpoint:
                    # Save only after repairing. Rebuild the derived tree before
                    # the next probe, preserving the settled source key and cursor.
                    queue.repair(dirty)
                    dirty = 0
                    comparisons += queue.comparisons
                    # Never trust an ordered-mode flag from a checkpoint.
                    # Resume with packed comparisons, no new admission.
                    proof = None
                    queue = _Winners.restore(labels, mask_work)
            if indexed:
                winner = queue.repair(dirty)
            if cursor == len(row):
                # A partial expansion may have a different winner after resuming.
                key = None
                if indexed:
                    node = winner
                else:
                    node = min(labels)[3]
                    comparisons += size - 1
        if indexed:
            comparisons += queue.comparisons
            queue.comparisons = 0
            # A promotion and an off-step restore may coincide. Count the
            # root once per repair batch, even for many dirty groups.
            bound = 63_992 if isinstance(mask_work, _OrderWork) and checkpoint else 61_695
            assert comparisons <= bound
        yield _Slice(extracted, inspections, comparisons)


def _route(graph, goal, indexed, *, checkpoint=None, blocked=()):
    """All comparisons for selection, including leaf scans, maintenance and rebuilds."""
    order = []
    comparisons = 0
    for step in _route_slices(graph, goal, indexed, checkpoint=checkpoint, blocked=blocked):
        order.extend(step.extracted)
        comparisons += step.comparisons
    return order, comparisons


def _heap_order(graph, goal):
    """Independent, lazy path enumeration with settled-set pruning."""
    todo = [(0, 0, 0, 0)]
    seen = set()
    order = []
    while todo:
        cost, hops, first, node = heappop(todo)
        if node in seen:
            continue
        seen.add(node)
        order.append((cost, hops, first, node))
        if node == goal:
            break
        for other, weight, edge in graph[node]:
            if other not in seen:
                heappush(todo, (cost + weight, hops + 1, first if hops else edge, other))
    return order


def _compare(graph, goal, checkpoint=None):
    reference = _heap_order(graph, goal)
    baseline, scans = _route(graph, goal, False)
    proposed, repairs = _route(graph, goal, True, checkpoint=checkpoint)
    if baseline != reference or proposed != reference:
        raise AssertionError("transit settlement order or full route key differs")
    return scans, repairs


def _compare_ordered(graph, goal, checkpoint=None):
    """Compare flat scan against the verified _RouteOrder + _OrderWork packed tournament.

    Preserves QUOTA=1800 time-slicing, checkpoint/restore verification, and the
    <=2,048 B WS2 array('H') reservation while eliminating dense-fan boundary repairs.
    """
    reference = _heap_order(graph, goal)
    baseline, scans = _route(graph, goal, False)
    csr = _RouteOrder(graph)
    work = _OrderWork()
    slices = list(_route_slices(csr, goal, True, checkpoint=checkpoint, mask_work=work))
    proposed = [key for step in slices for key in step.extracted]
    ordered_cmps = sum(step.comparisons for step in slices)
    if baseline != reference or proposed != reference:
        raise AssertionError("ordered packed tournament settlement order or key differs")
    return scans, ordered_cmps


def _district_slice(visible, first, width, frozen):
    """One byte field, validated cut. Keep only this service slice's wide sums."""
    sums = list(visible[first:first + width])
    for district, delta in frozen:
        lane = district - first
        if 0 <= lane < width:
            sums[lane] += delta
    return tuple(min(255, max(0, value)) for value in sums)


def _split(length, holes, seats):
    """First excluded suffix by rank, with an explicit invalid tail mask."""
    for start in range(0, length, 64):
        mask = (1 << min(length - start, 64)) - 1
        eligible = mask & ~(holes >> start)
        count = bin(eligible).count("1")
        if seats < count:
            for _ in range(seats):
                eligible &= eligible - 1
            return start + (eligible & -eligible).bit_length() - 1, 0
        seats -= count
    return length, seats


_Run = namedtuple("_Run", "first size ticket venue holes", defaults=(1, 0))
_Rider = namedtuple("_Rider", "cit ticket venue pending", defaults=(1, True))


def _reserve(cursor, size):
    """Next-free cursor is itself persisted as a u64. Never wrap to zero."""
    if not (type(cursor) is int and type(size) is int and
            0 <= cursor and 1 <= size <= 1024 and cursor + size < 1 << 64):
        raise ValueError("ticket reservation")
    return cursor + size


def _venue_id(venue):
    # Ven6 slot zero denotes absence. It cannot own a booking or pool.
    return type(venue) is int and 0 < venue < 1 << 16


def _validate_rider(rider):
    if (type(rider) is not _Rider or len(rider) != len(_Rider._fields) or
            type(rider.cit) is not int or type(rider.ticket) is not int or
            not _venue_id(rider.venue) or type(rider.pending) not in (int, bool) or
            rider.pending not in (0, 1)):
        raise ValueError("invalid individual booking")


def _cut(run, offset):
    if not 0 < offset < run.size:
        raise ValueError("empty split")
    left = run._replace(size=offset, holes=run.holes & ((1 << offset) - 1))
    right = _Run(run.first + offset, run.size - offset, _reserve(run.ticket, offset),
                 run.venue, run.holes >> offset)
    return left, right


class _Appointments:
    """Private rank/ownership projection for one occurrence. No grants published.

    A rider masks a run member. A standalone individual owns its ID outright.
    Each paid individual row includes its own venue link and full ticket.
    """
    __slots__ = ("runs", "cursor", "individual_limit", "by_id", "starts",
                 "riders", "individuals", "_validated")

    def __init__(self, runs, riders, cursor, *, individuals=(), individual_limit=25_000):
        self.runs = tuple(runs)
        self.cursor = cursor
        self.individual_limit = individual_limit
        # Opening and restored states must already fit. book() plans any
        # overflow before constructing the replacement state.
        if len(self.runs) > 1024:
            raise ValueError("descriptor, venue link or exception map capacity")
        if type(cursor) is not int or not 0 <= cursor < 1 << 64:
            raise ValueError("ticket cursor")
        if type(individual_limit) is not int or not 0 <= individual_limit <= 25_000:
            raise ValueError("MH individual backing")
        individuals = tuple(individuals)
        if len(individuals) > individual_limit:
            raise ValueError("MH individual backing")
        for rider in individuals:
            _validate_rider(rider)
        for r in self.runs:
            if (type(r) is not _Run or len(r) != len(_Run._fields) or
                    not _venue_id(r.venue) or type(r.first) is not int or type(r.holes) is not int
                    or type(r.ticket) is not int or type(r.size) is not int):
                raise ValueError("invalid run fields")
        if sum(bool(r.holes) for r in self.runs) > 64:
            raise ValueError("descriptor, venue link or exception map capacity")
        intervals = [(r.ticket, r.size) for r in self.runs]
        intervals.extend((r.ticket, 1) for r in individuals)
        previous = 0
        for ticket, size in sorted(intervals):
            end = _reserve(ticket, size)
            if ticket < previous or end > cursor:
                raise ValueError("overlapping or unissued ticket range")
            previous = end
        self.by_id = sorted(self.runs, key=lambda r: r.first)
        self.starts = [r.first for r in self.by_id]
        previous = 1
        for r in self.by_id:
            end = r.first + r.size  # widened exclusive end, before exclusions
            if (r.first < previous or end > 0xffffffff or
                    r.first < 0x80000000 < end or
                    r.first >= 0x80000000 and r.first >> 15 != (end - 1) >> 15):
                raise ValueError("overlap or invalid raw ID range")
            if r.holes >> r.size:
                raise ValueError("exception outside run")
            previous = end
        self.riders = {}
        for rider in riders:
            _validate_rider(rider)
            run = self._owner(rider.cit)
            if (not run or rider.cit in self.riders or
                    not (run.holes >> (rider.cit - run.first)) & 1 or
                    rider.ticket != run.ticket + (rider.cit - run.first)):
                raise ValueError("invalid exception owner or ticket")
            self.riders[rider.cit] = rider
        if len(self.riders) != sum(bin(r.holes).count("1") for r in self.runs):
            raise ValueError("missing exception owner")
        self.individuals = {}
        for rider in individuals:
            if (not 1 <= rider.cit < 0xffffffff or self._owner(rider.cit) or
                    rider.cit in self.individuals):
                raise ValueError("invalid individual owner")
            self.individuals[rider.cit] = rider
        if len(self.riders) + len(self.individuals) > individual_limit:
            raise ValueError("MH individual backing")
        # Encoding uses by_id, whereas dispatch reads runs. Keep both views
        # tied to the validated rows, even when a caller holds the projection.
        self._validated = (self.runs, tuple(self.by_id), tuple(self.riders.values()),
                           tuple(self.individuals.values()), cursor, individual_limit)

    def _owner(self, cit):
        i = bisect_right(self.starts, cit) - 1
        if i >= 0 and cit < self.starts[i] + self.by_id[i].size:
            return self.by_id[i]

    def venue(self, cit):
        if type(cit) is not int or not 1 <= cit < 0xffffffff:
            return None
        if cit in self.individuals:
            return self.individuals[cit].venue
        if cit in self.riders:
            return self.riders[cit].venue
        run = self._owner(cit)
        if run and not (run.holes >> (cit - run.first)) & 1:
            return run.venue

    # Test-only projection. Rebuild all derived indices from the decoded rows.
    _header = Struct("<QIIII")
    _run = Struct("<IHHII128s")
    _rider = Struct("<IQHB")

    def _unchanged(self, pin):
        """Recheck every mutable view against a previously verified, retained pin."""
        runs, ordered, riders, individuals, cursor, limit = pin
        # Deleted fields must take the same refusal and undo path as a swap.
        if (any(not hasattr(self, name) for name in self.__slots__)
                or self._validated is not pin or self.runs is not runs
                or type(self.cursor) is not int or self.cursor != cursor
                or type(self.individual_limit) is not int or self.individual_limit != limit
                or type(self.by_id) is not list or type(self.starts) is not list
                or len(self.by_id) != len(ordered) or len(self.starts) != len(ordered)
                or any(row is not saved or type(first) is not int or first != saved.first
                       for row, saved, first in zip(self.by_id, ordered, self.starts))):
            return False
        for live, saved in ((self.riders, riders), (self.individuals, individuals)):
            if (type(live) is not dict or len(live) != len(saved)
                    or any(type(key) is not int for key in live)
                    or any(live.get(row.cit) is not row for row in saved)):
                return False
        return True

    def _pin(self):
        """The local witness is replaceable. Establish its invariants before reuse."""
        pin = getattr(self, "_validated", None)
        if (type(pin) is not tuple or len(pin) != 6
                or any(type(rows) is not tuple for rows in pin[:4])):
            raise ValueError("changed booking projection")
        runs, ordered, riders, individuals, cursor, limit = pin
        if (getattr(self, "runs", None) is not runs or len(runs) != len(ordered)
                or len(riders) + len(individuals) > 25_000):
            raise ValueError("changed booking projection")
        # Reuse the constructor's strict types, interval, ticket, mask and
        # unique rider checks. The ID sort must recover every *same* object
        # from dispatch exactly once, even if both local tuples were replaced.
        checked = _Appointments(runs, riders, cursor, individuals=individuals,
                                individual_limit=limit)
        if (any(a is not b for a, b in zip(checked.by_id, ordered))
                or not self._unchanged(pin)):
            raise ValueError("changed booking projection")
        return pin

    def checkpoint(self):
        self._pin()
        data = bytearray(self._header.pack(self.cursor, len(self.runs), len(self.riders),
                                           len(self.individuals), self.individual_limit))
        for r in self.by_id:
            data.extend(self._run.pack(r.first, r.size, r.venue, r.ticket & 0xffffffff,
                                       r.ticket >> 32, r.holes.to_bytes(128, "little")))
        for group in (self.riders, self.individuals):
            for cit in sorted(group):
                data.extend(self._rider.pack(*group[cit]))
        return bytes(data)

    @classmethod
    def restore(cls, data):
        if not isinstance(data, (bytes, bytearray, memoryview)) or len(data) < cls._header.size:
            raise ValueError("short checkpoint")
        if isinstance(data, memoryview):
            data = data.tobytes()
        cursor, count, n, detached, limit = cls._header.unpack_from(data)
        end = cls._header.size + count * cls._run.size
        if count > 1024 or n + detached > 25_000 or len(data) != end + (n + detached) * cls._rider.size:
            raise ValueError("checkpoint extent")
        runs = [_Run(first, size, (hi << 32) | lo, venue, int.from_bytes(mask, "little"))
                for first, size, venue, lo, hi, mask in cls._run.iter_unpack(data[cls._header.size:end])]
        middle = end + n * cls._rider.size
        result = cls(runs, map(_Rider._make, cls._rider.iter_unpack(data[end:middle])), cursor,
                     individuals=map(_Rider._make, cls._rider.iter_unpack(data[middle:])),
                     individual_limit=limit)
        # Construction accepts arbitrary arrival order. The checkpoint has
        # exactly one wire order, even for riders now detached by a spill.
        if (runs != result.by_id or any(list(rows) != sorted(rows)
                                        for rows in (result.riders, result.individuals))):
            raise ValueError("noncanonical booking checkpoint")
        return result

    def book(self, capacity, venue=1):
        return self.quote(capacity, venue)[:3]

    def quote(self, capacity, venue=1):
        """Preflight a booking and return its full operator charge, including unlinks."""
        if type(capacity) is not int or capacity < 0 or not _venue_id(venue):
            raise ValueError("MH service admission")
        due = [r for r in self.runs if r.venue == venue]
        others = [r for r in self.runs if r.venue != venue]
        riders = [r for group in (self.riders, self.individuals)
                  for r in group.values() if r.venue == venue]
        operators = 1 + len(due) + len(riders)  # pool, all runs and all exceptions
        if operators > 64:
            raise ValueError("MH service admission")
        riders.sort(key=lambda r: (r.ticket, r.cit))
        decisions = [(r, False) for r in riders if not r.pending]
        pending = deque(r for r in riders if r.pending)

        def interval(run):
            nonlocal capacity
            available = run.size - bin(run.holes).count("1")
            if 0 < capacity < available:
                cutoff, _ = _split(run.size, run.holes, capacity)
                left, right = _cut(run, cutoff)
                decisions.extend(((left, True), (right, False)))
            else:
                decisions.append((run, 0 < available <= capacity))
            capacity = max(0, capacity - available)

        for run in sorted(due, key=lambda r: (r.ticket, r.first)):
            while pending and pending[0].ticket < run.ticket + run.size:
                rider = pending.popleft()
                if rider.ticket > run.ticket:
                    left, run = _cut(run, rider.ticket - run.ticket)
                    interval(left)
                decisions.append((rider, capacity > 0))
                capacity = max(0, capacity - 1)
            interval(run)
        for rider in pending:
            decisions.append((rider, capacity > 0))
            capacity = max(0, capacity - 1)
        staged, expanded, operators = self._stage(others, decisions)
        return staged, expanded, capacity, operators

    def _stage(self, others, decisions):
        # Pin other venues. Keeping the largest ordinary populations minimizes
        # new individual rows and operators. Ties use the complete FIFO key.
        masks = 64 - sum(bool(r.holes) for r in others)
        masked = [r for r, _ in decisions if isinstance(r, _Run) and r.holes]
        ordinary = {r: r.size - bin(r.holes).count("1") for r in masked}
        masked.sort(key=lambda r: (-ordinary[r], r.ticket, r.first))
        spill = set(masked[masks:])
        extra = sum(ordinary[r] for r in spill)
        # Charge at least one operator per fragment, even for a fully
        # excluded range whose only remaining work is unlinking it.
        operators = 1 + len(decisions) + sum(max(0, ordinary[r] - 1) for r in spill)
        if operators > 64:
            raise ValueError("MH split admission")
        if len(self.riders) + len(self.individuals) + extra > self.individual_limit:
            raise ValueError("MH individual backing")
        parts = [r for r, _ in decisions if isinstance(r, _Run) and r not in spill]
        if len(others) + len(parts) > 1024:
            raise ValueError("descriptor or venue link capacity")
        riders = self.riders.copy()
        individuals = list(self.individuals.values())
        expanded = []
        for part, accepted in decisions:
            if part not in spill:
                expanded.append((part, accepted))
                continue
            for offset in range(part.size):
                cit = part.first + offset
                if (part.holes >> offset) & 1:
                    # The original owner retains its pending state, venue and
                    # any separate decision already made in this occurrence.
                    individuals.append(riders.pop(cit))
                else:
                    row = _Rider(cit, part.ticket + offset, part.venue)
                    individuals.append(row)
                    expanded.append((row, accepted))
        staged = _Appointments(others + parts, riders.values(), self.cursor,
                               individuals=individuals, individual_limit=self.individual_limit)
        return staged, expanded, operators


class _Occurrence:
    """One MH occurrence within a single gameplay step. Charges survive restore."""

    def __init__(self, projection, charges=()):
        if type(projection) is not _Appointments:
            raise ValueError("invalid occurrence projection")
        self.projection = projection
        self.charges = {}
        for venue, count in charges:
            if (not _venue_id(venue) or venue in self.charges or
                    type(count) is not int or not 1 <= count <= 64):
                raise ValueError("invalid occurrence charge")
            self.charges[venue] = count
        if sum(self.charges.values()) > 64:
            raise ValueError("MH occurrence admission")
        if self.charges:
            self._check_charges()
        self._paid = self._snapshot()

    def _check_charges(self):
        # Each serviced pool paid for its surviving runs and every due
        # individual. A later spill at another venue may detach a rider,
        # but cannot change its venue or count it a second time.
        remaining = {venue: cost - 1 for venue, cost in self.charges.items()}
        for rows in (self.projection.runs, self.projection.riders.values(),
                     self.projection.individuals.values()):
            for row in rows:
                if row.venue in remaining:
                    remaining[row.venue] -= 1
        if any(value < 0 for value in remaining.values()):
            raise ValueError("undercharged occurrence")
        # Only fully excluded spills can leave no row for an operator.
        # Each required a saturated mask table and detached at least one
        # original rider. Keep the recorded charge, including these unlinks.
        unlinks = sum(remaining.values())
        if unlinks:
            masked = [r.venue for r in self.projection.runs if r.holes]
            if (len(masked) != 64 or unlinks > len(self.projection.individuals) or
                    any(n and venue not in masked for venue, n in remaining.items())):
                raise ValueError("invalid occurrence unlink charge")

    def publish(self, capacity, venue=1):
        self.checkpoint()
        if not _venue_id(venue):
            raise ValueError("MH service admission")
        if venue in self.charges:
            raise ValueError("already served")
        staged, decisions, remaining, cost = self.projection.quote(capacity, venue)
        if sum(self.charges.values()) + cost > 64:
            raise ValueError("MH occurrence admission")
        self.projection = staged
        self.charges[venue] = cost
        self._paid = self._snapshot()
        return decisions, remaining

    def _snapshot(self):
        if (type(self.projection) is not _Appointments or type(self.charges) is not dict
                or any(not _venue_id(venue) or type(cost) is not int
                       for venue, cost in self.charges.items())):
            raise ValueError("invalid occurrence state")
        return self.projection.checkpoint(), tuple(sorted(self.charges.items()))

    def checkpoint(self):
        if self._snapshot() != self._paid:
            raise ValueError("changed occurrence state")
        return self._paid

    @staticmethod
    def _fields(checkpoint):
        if type(checkpoint) is not tuple or len(checkpoint) != 2:
            raise ValueError("invalid occurrence checkpoint")
        data, charges = checkpoint
        if (type(charges) is not tuple or len(charges) > 64 or
                any(type(row) is not tuple or len(row) != 2 or type(row[1]) is not int
                    for row in charges)):
            raise ValueError("invalid occurrence charges")
        if any(not _venue_id(row[0]) or (i and charges[i-1][0] >= row[0])
               for i, row in enumerate(charges)):
            raise ValueError("noncanonical occurrence charges")
        return data, charges

    @classmethod
    def restore(cls, checkpoint):
        """Structural checks for a checkpoint from a trusted occurrence."""
        data, charges = cls._fields(checkpoint)
        return cls(_Appointments.restore(data), charges)

    @classmethod
    def restore_pinned(cls, checkpoint, expected):
        """Match the decoded result to an independently retained complete cut.

        The caller supplies the immutable checkpoint for this exact occurrence.
        An omitted pool or empty unlink cannot be inferred from surviving rows.
        """
        data, _ = cls._fields(expected)
        if type(data) is not bytes:
            raise ValueError("mutable occurrence pin")
        candidate = cls.restore(checkpoint)
        if candidate.checkpoint() != expected:
            raise ValueError("occurrence pin mismatch")
        return candidate


def _qualify_city():
    """Independently issue tickets, then compare every restored queue decision."""
    blocks = [(base + i, min(1024, size - i))
              for base, size in ((1, 25_000), (0x80000000, 75_000))
              for i in range(0, size, 1024)]
    assert len(blocks) == 99 and sum(n for _, n in blocks) == 100_000
    order = list(range(len(blocks)))
    rng = Random(26)
    rng.shuffle(order)
    # Place the low-word carry inside the partial booking of wave two.
    edge = [i for i in order if i % 4 == 1][11]
    cursor = (1 << 32) - 256 - sum(blocks[i][1] for i in order[:order.index(edge)])
    issued = {}
    for row in order:
        first, size = blocks[row]
        issued[row] = _Run(first, size, cursor, 1 + row % 4)
        cursor = _reserve(cursor, size)
    rng.shuffle(order)  # independent arrival order
    synchronized = _Appointments([r._replace(venue=1) for r in issued.values()], [], cursor)
    try:
        synchronized.book(1)
    except ValueError:
        pass
    else:
        raise AssertionError("MH accepted a synchronized city")
    for phase, capacity in enumerate((0, 11_711, 24_419, 30_000), 1):
        runs, riders, scalar = [], [], []
        for row in order:
            run = issued[row]
            if run.venue == phase:
                offset = 255 if row == edge else (row * 73 + 63) % run.size
                # One delayed promotion competes in its original position.
                # Other exceptions cancel the booking but stay individually live.
                pending = row == edge
                riders.append(_Rider(run.first + offset, run.ticket + offset, phase, pending))
                scalar.extend((run.ticket + i, run.first + i, i != offset or pending)
                              for i in range(run.size))
                run = run._replace(holes=1 << offset)
            runs.append(run)
        wire = _Appointments(runs, riders, cursor).checkpoint()
        queue = _Appointments.restore(wire)
        staged, decisions, remaining = queue.book(capacity, phase)
        assert staged.cursor == cursor
        expanded = []
        for part, accepted in decisions:
            if isinstance(part, _Rider):
                expanded.append((part.ticket, part.cit, accepted))
            else:
                expanded.extend((part.ticket + i, part.first + i, accepted)
                                for i in range(part.size) if not (part.holes >> i) & 1)
        winners = sorted((t, cit) for t, cit, eligible in scalar if eligible)[:capacity]
        grants = set(winners)
        if ([(t, cit) for t, cit, ok in expanded if ok] != winners or
                sorted(expanded) != sorted((t, cit, (t, cit) in grants) for t, cit, _ in scalar)):
            raise AssertionError("cohort promotion/capacity rank drift")
        assert remaining == capacity - len(winners)
        if phase == 2:
            assert 1 + len(decisions) == 53
            assert len(staged.runs) == 101  # a promotion break and a capacity split
            assert any(1 << 32 <= r.ticket < issued[edge].ticket + issued[edge].size
                       for r in staged.runs)


def _qualify_policy():
    """Exercise one pure 64-row bucket with adversarial hash aliases.

    The test head is a deterministic integer projection. It isolates the
    grouping/scatter contract and is not an implementation of the MLP.
    """
    def logits(row):
        return tuple(sum(row[ch::4]) for ch in range(4))

    def choose(scores, actor):
        # Each actor has a distinct exclusion even on identical observations.
        return max((score, -k) for k, score in enumerate(scores) if k != actor % 4)

    rows = [bytes([i % 32] * 127 + [i // 32]) for i in range(64)]
    for packet in (rows, rows[:8] * 8, rows[:1] * 63 + [bytes(127) + b"\x01"]):
        raw = [logits(row) for row in packet]
        oracle = [choose(scores, i) for i, scores in enumerate(raw)]
        for digest in (crc32, lambda row: 0):
            direct = bytearray([255]) * 64
            source = bytearray(64)
            outputs = [None] * 64
            for i, row in enumerate(packet):
                slot = digest(row) & 63
                old = direct[slot]
                if old != 255 and packet[old] == row:
                    source[i] = old
                else:
                    if old == 255:
                        direct[slot] = i
                    source[i] = i
                    outputs[i] = logits(row)
            # Actor 63 excludes channel 3, exactly where the final byte
            # contributes. A decision-only check would miss a false alias.
            if [outputs[j] for j in source] != raw:
                raise AssertionError("inference reuse changed raw logits")
            actual = [choose(outputs[j], i) for i, j in enumerate(source)]
            if actual != oracle:
                raise AssertionError("inference reuse changed a private activation")


def run():
    _qualify_policy()
    _qualify_city()
    rng = Random(2301)
    for length in (1, 63, 64, 65, 248, 1023, 1024):
        for holes in (0, (1 << length) - 1, rng.getrandbits(length + 64)):
            eligible = [i for i in range(length) if not (holes >> i) & 1]
            for seats in (0, 1, len(eligible) // 2, len(eligible), length + 1):
                cut, left = _split(length, holes, seats)
                assert [i for i in eligible if i < cut] == eligible[:seats]
                assert left == max(0, seats - len(eligible))
    for size in (8, 16, 64, 128):
        for _ in range(8):
            graph = [[(rng.randrange(size), rng.choice((0, 1, 2, 65535, 1 << 24)),
                       i * 8 + j) for j in range(rng.randrange(8))]
                     for i in range(size)]
            goal = rng.randrange(size)
            _compare(graph, goal, checkpoint=7)
            _compare_ordered(graph, goal, checkpoint=7)
    # Structural gap, duplicate edges, equal cost, hop and first-edge ties.
    graph = [[] for _ in range(16)]
    graph[0] = [(1, 2, 8), (1, 2, 3), (2, 1, 4), (3, 3, 6)]
    graph[1] = [(3, 1, 9), (4, 1, 7)]
    graph[2] = [(4, 2, 2)]
    _compare(graph, 15, checkpoint=2)
    _compare_ordered(graph, 15, checkpoint=2)
    size = 4096
    corridor = [[((i + delta) % size, delta, 4 * i + j)
                 for j, delta in enumerate((9, 3, 2, 1))] for i in range(size)]
    fan = [[] for _ in range(size)]
    fan[0] = [(j, 1, j) for j in range(1, size)]
    results = []
    for graph, goal, title in (
        (corridor, size - 1, "4,096 nodes, 16,384 arcs, long detour"),
        (fan, 1, "4,096 nodes, dense fan-out, first neighbor wins"),
    ):
        baseline, optimized = _compare_ordered(graph, goal)
        results.append(dict(name="WS2 scan vs grouped tournament", unit="label comparisons",
                            fixture=title + ". Packed leaf masks + cooked row-order proof (QUOTA=1800, <=2,048 B).",
                            baseline=baseline, optimized=optimized))
    _compare(fan, 1, checkpoint=1800)
    _compare_ordered(fan, 1, checkpoint=1800)
    return results


if __name__ == "__main__":
    print(run())
