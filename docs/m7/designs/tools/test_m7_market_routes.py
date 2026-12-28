"""D24/D27. One frozen oil purchase and one D33 ferry occurrence.

Fixture inputs represent pinned, already validated producer cuts. One lot per
seller, common travel rules, price and clock. Only seller 8 settles oil.
Wages and travel after boarding are outside this model.
"""
from heapq import heappop, heappush
from pathlib import Path
import sys
from typing import NamedTuple
import unittest

if __package__:
    from .experiments import world
    from . import test_m7_market_settlement as trade
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import world
    import test_m7_market_settlement as trade


class Seller(NamedTuple):
    owner: int
    node: int
    free_at: int = 0
    stock: int = 1


class Opening(NamedTuple):
    roads: tuple
    sellers: tuple
    closed: frozenset = frozenset()
    now: int = 0
    dusk: int = 10


def forward(cut, source):
    """Independent directed scalar solve to quay 0."""
    todo = [(0, 0, 0, source)]
    done = set()
    reads = 0
    while todo:
        cost, hops, first, node = heappop(todo)
        if node in done:
            continue
        done.add(node)
        if not node:
            return (cost, hops, first), reads
        for target, weight, edge in cut.roads[node]:
            reads += 1
            if edge not in cut.closed and target not in done:
                heappush(todo, (cost + weight, hops + 1, first if hops else edge, target))
    return None, reads


def scalar(cut):
    answers, reads = [], 0
    for seller in cut.sellers:
        if seller.stock and cut.now >= seller.free_at:
            label, count = forward(cut, seller.node)
            reads += count
            if label is not None and cut.now + label[0] < cut.dusk:
                answers.append((*label, seller.owner))
    return tuple(sorted(answers)[:4]), reads


def reverse(roads):
    """Cooked incoming CSR. Preserve edge IDs including dormant entries."""
    world._validate_arcs(roads)
    incoming = [[] for _ in roads]
    for source, row in enumerate(roads):
        for target, weight, edge in row:
            incoming[target].append((source, weight, edge))
    return tuple(map(tuple, incoming))


def batch(cut):
    """One reverse WS2 attempt. Yield private work only at quota boundaries."""
    incoming = reverse(cut.roads)
    labels = [world.INF]*len(incoming)
    queue = world._Winners(labels)
    # A validated source index is a separate prerequisite of this path.
    by_node = {}
    for seller in cut.sellers:
        by_node.setdefault(seller.node, []).append(seller)
    settled = set()
    best = []
    labels[0] = (0, 0, 0, 0)
    node = reads = pops = 0
    while node != world.EMPTY:
        cost, hops, first, _ = labels[node]
        settled.add(node)
        for seller in by_node.get(node, ()):
            if not seller.stock or cut.now < seller.free_at or cut.now + cost >= cut.dusk:
                continue
            candidate = cost, hops, first, seller.owner
            if len(best) < 4:
                best.append(candidate)
            elif candidate < best[-1]:
                best[-1] = candidate
            else:
                continue
            best.sort()
        labels[node] = world.INF
        dirty = 1 << (node // 8)
        pops += 1
        if pops == world.QUOTA:
            queue.repair(dirty)
            yield reads, pops, queue.comparisons
            reads = pops = dirty = queue.comparisons = 0
        for source, weight, edge in incoming[node]:
            reads += 1
            if source not in settled and edge not in cut.closed:
                # Prepending replaces the first witness, including on ties.
                key = (cost + weight, hops + 1, edge, source)
                if key < labels[source]:
                    labels[source] = key
                    dirty |= 1 << (source // 8)
            if reads == world.QUOTA:
                queue.repair(dirty)
                yield reads, pops, queue.comparisons
                reads = pops = dirty = queue.comparisons = 0
        node = queue.repair(dirty)
    if reads or pops:
        yield reads, pops, queue.comparisons
    return tuple(best)


def solve(cut):
    work, attempt = [], batch(cut)
    while True:
        try:
            work.append(next(attempt))
        except StopIteration as result:
            return result.value, tuple(work)


def district():
    # Two zero-cost first hops lead to equally fast quay roads. The
    # lowest last edge points the wrong way for a forward first-hop tie.
    roads = ((), ((2, 0, 9), (3, 0, 7)), ((0, 1, 1),), ((0, 1, 3),),
             ((0, 4, 4),), ((0, 5, 5),), ((0, 6, 6),), ((0, 7, 8),))
    return Opening(roads, tuple(Seller(i, i) for i in range(4, 8)) + (Seller(8, 1, 2),))


def pressure():
    roads = [[] for _ in range(4096)]
    for node in range(1, 257):
        roads[node].append((257, 1, node))
    for node in range(258, 4096):
        roads[257].append((node, 1, node))
        roads[node].append((0, 1, 4096 + node))
    return Opening(tuple(map(tuple, roads)), tuple(Seller(i, i) for i in range(1, 257)))


def oil(book, command, approved, current, arrival):
    """Only a new, authorized object delivery at the quay can settle here.

    Both checkpoints include the complete graph and supplier cut. Any replay
    of a paid command goes to the ledger, outside this fresh delivery path.
    """
    if approved != current:
        raise ValueError("supply cut")
    ranked, _ = solve(current)
    if not ranked or ranked[0][-1] != command.terms.seller[0]:
        raise ValueError("unreachable")
    if (type(arrival) is not int or not current.now + ranked[0][0] <= arrival < current.dusk
            or command.count != 1 or book.stock != 1):
        raise ValueError("late or missing oil")
    return trade.decide(book, command, arrival, (8, 90))


def bookings():
    # A 128-person waitlist. The rest of the city belongs to other pools.
    ticket = (1 << 32) - 23
    runs = [world._Run(1, 128, ticket, 1, 7 << 22)]
    riders = (world._Rider(23, ticket+22, 1, False),   # cancelled
              world._Rider(24, ticket+23, 1),          # quest courier
              world._Rider(25, ticket+24, 1))          # dinner guest
    cursor = ticket + 128
    for start, end in ((129, 25_001), (1 << 31, (1 << 31) + 75_000)):
        for first in range(start, end, 1024):
            size = min(1024, end - first)
            runs.append(world._Run(first, size, cursor, len(runs)+1))
            cursor = world._reserve(cursor, size)
    return world._Occurrence(world._Appointments(runs, riders, cursor))


class MarketRoutes(unittest.TestCase):
    def test_unselected_oil_lot_changes_without_a_road_edit(self):
        before = district()
        stale, _ = solve(before)
        self.assertEqual([r[-1] for r in stale], [4, 5, 6, 7])
        after = before._replace(now=2)
        self.assertEqual(before.sellers, after.sellers)
        sold = before._replace(sellers=before.sellers[:-1]+(Seller(8, 1, stock=0),))
        restocked = before._replace(sellers=before.sellers[:-1]+(Seller(8, 1),))
        self.assertEqual(solve(sold)[0], stale)
        for opening in (after, restocked):
            ranked, _ = solve(opening)
            self.assertEqual(ranked, scalar(opening)[0])
            self.assertEqual(ranked, ((1, 2, 7, 8), *stale[:3]))
            self.assertEqual(opening.roads, before.roads)
            self.assertEqual(opening.sellers[:4], before.sellers[:4])
            self.assertNotEqual(ranked, stale)
        # A negative cache must expire too, even with no selected suppliers.
        empty = before._replace(sellers=before.sellers[-1:])
        self.assertFalse(solve(empty)[0])
        self.assertEqual(solve(empty._replace(now=2))[0], ((1, 2, 7, 8),))

    def test_all_road_cuts_and_exclusive_dusk(self):
        cut = district()._replace(now=2)
        edges = [e for row in cut.roads for _, _, e in row]
        for mask in range(1 << len(edges)):
            closed = frozenset(e for i, e in enumerate(edges) if mask >> i & 1)
            for dusk in (3, 4, 10):
                opening = cut._replace(closed=closed, dusk=dusk)
                winners = solve(opening)[0]
                self.assertEqual(winners, scalar(opening)[0])
                if dusk == 3:
                    self.assertFalse(winners)

    def test_one_attempt_for_the_same_quay(self):
        one = district()._replace(sellers=(Seller(4, 4),))
        ranked, work = solve(one)
        self.assertEqual(scalar(one), (ranked, 1))
        self.assertEqual(sum(row[0] for row in work), 8)
        cut = pressure()
        winners, work = solve(cut)
        self.assertEqual(scalar(cut), (winners, 256 * 7677))
        self.assertEqual(winners, tuple((3, 3, i, i) for i in range(1, 5)))
        self.assertEqual(sum(row[0] for row in work), 7932)
        self.assertEqual(sum(row[1] for row in work), 4096)
        self.assertEqual((len(work), max(w[2] for w in work)), (5, 28800))
        for reads, pops, tests in work:
            self.assertLessEqual(max(reads, pops), world.QUOTA)
            self.assertLessEqual(tests, 61_695)
        # An interrupted partial search has no publishable list.
        attempt = batch(cut)
        self.assertEqual(next(attempt), work[0])
        attempt.close()
        self.assertEqual(solve(cut), (winners, work))
        edited = cut._replace(closed=frozenset({1}))
        self.assertEqual(solve(edited)[0], tuple((3, 3, i, i) for i in range(2, 6)))

    def test_late_sailing_on_a_loaded_calendar(self):
        cut = district()._replace(now=2, dusk=4)
        outage = cut._replace(closed=frozenset({1, 3}))
        saved = bookings().checkpoint()
        roster = bookings().projection.runs
        self.assertEqual((len(roster), sum(r.size for r in roster)), (100, 100_000))
        book = trade.Ledger(terms=trade.Terms(expiry=4, base=4, multiplier=trade.Q), stock=1)
        cmd = trade.quote(book)
        with self.assertRaisesRegex(ValueError, "supply cut"):
            oil(book, cmd, cut, outage, 3)
        with self.assertRaisesRegex(ValueError, "unreachable"):
            oil(book, cmd, outage, outage, 3)
        for arrival in (2, 4):
            with self.assertRaisesRegex(ValueError, "late or missing"):
                oil(book, cmd, cut, cut, arrival)
        bought, receipt = oil(book, cmd, cut, cut, 3)
        self.assertEqual((receipt.goods, bought.stock), (4, 0))
        self.assertEqual(dict(bought.balances)[90], 96)
        self.assertEqual(trade.decide(trade.restart(bought), cmd, 5, (90,)), (bought, receipt))
        for opening, lit, ledger, seats in (
                (cut, True, book, 23),       # uninterrupted
                (cut, False, book, 0),       # quote alone
                (outage, False, book, 0),    # no route
                (cut, False, bought, 23)):   # fresh, settled replacement
            offer, _ = solve(opening)
            self.assertEqual(bool(offer), opening == cut)
            delivered = ledger.window == (receipt,)
            service = world._Occurrence.restore_pinned(saved, saved)
            decisions, left = service.publish(23 if lit or delivered else 0)
            self.assertEqual(service.charges, {1: 7})
            self.assertEqual(left, 0)
            actual = []
            for row, ok in decisions:
                if type(row) is world._Rider:
                    actual.append((row.cit, row.ticket, ok))
                else:
                    actual.extend((row.first+i, row.ticket+i, ok) for i in range(row.size)
                                  if not row.holes >> i & 1)
            eligible = [i for i in range(1, 129) if i != 23]
            self.assertEqual(sorted(actual), [(i, (1 << 32)-24+i, i in eligible[:seats])
                                              for i in range(1, 129)])
            self.assertEqual([r for r in service.projection.by_id if r.venue != 1],
                             list(roster[1:]))
            self.assertEqual(service.projection.cursor, (1 << 32) - 23 + 100_000)
            paid = service.checkpoint()
            replay = world._Occurrence.restore_pinned(paid, paid)
            with self.assertRaisesRegex(ValueError, "already served"):
                replay.publish(23)
            self.assertEqual(replay.checkpoint(), paid)


if __name__ == '__main__':
    unittest.main()
