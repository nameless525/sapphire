"""Packed D24 booking proposal for the two already-issued 25 × 32 waves.

Six 128-member packets replace 48 individual dispatches in the private
proposal only. The published D24 cost remains unchanged. No time, device,
throughput or WU qualification. The scalar decoder is a test oracle only.

Build the immutable plan before service. Each guard checks the live supply,
complete booking image and every due binding. Qualify plan construction, pinning,
both comparisons, packet consumers and rollback before changing any price.
If a caller needs scalar callbacks, use the original service and prices.
"""
from collections import Counter
from pathlib import Path
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_life_limits as limits
    from .experiments.world import _Appointments, _Rider, _Run
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_life_limits as limits
    from experiments.world import _Appointments, _Rider, _Run


JOINT = limits.Load(16, 49, 14)
# One checked host row per run AND per exception, in FIFO order. Role,
# original ID and ticket, occurrence, deadline, revision, predicate, rights,
# pure reservation with no intervening observer or revoking callback.
STAMP = Struct("<BIQQQQIIB")
CONTRACT = (7, 1200, 9, 31, 3, 1)
# First ID, full ticket base, ordinary winners and individual winners.
PACKET = Struct("<IQ16s16s")
EXCEPTIONS = sum(1 << i for i in range(0, 128, 32))
ALL = (1 << 128) - 1
ORDINARY = ALL ^ EXCEPTIONS
PACKETS = 6
PREFIX = 128 * PACKETS


def opening(offset, base=0, limit=25_000):
    """Move the complete issuance interval together for the carry test."""
    source = limits._wave(offset)
    return _Appointments([r._replace(ticket=base+r.ticket) for r in source.runs],
                         [r._replace(ticket=base+r.ticket) for r in source.riders.values()],
                         base + source.cursor, individual_limit=limit)


def stamps(queue):
    rows = bytearray()
    for r in queue.by_id:
        if r.venue != 1:
            continue
        rows.extend(STAMP.pack(0, r.first, r.ticket, *CONTRACT))
        for d in range(r.size):
            if r.holes >> d & 1:
                owner = queue.riders[r.first+d]
                rows.extend(STAMP.pack(1, owner.cit, owner.ticket, *CONTRACT))
    return bytes(rows)


def packet(out, index, base, seats):
    """Direct select on a dense union. Exactly four sparse rider positions."""
    start = index * 128
    low = (1 << max(0, min(128, seats-start))) - 1
    PACKET.pack_into(out, index*PACKET.size, start+1, base+start,
                     (low & ORDINARY).to_bytes(16, "little"),
                     (low & EXCEPTIONS).to_bytes(16, "little"))


def select(rank, rider):
    """Local zero-based rank in the four riders or 124 ordinary positions."""
    if type(rider) is not bool or type(rank) is not int or not 0 <= rank < (4 if rider else 124):
        raise ValueError("invalid packet rank")
    if rider:
        return 32*rank
    lane, index = divmod(rank, 31)
    return 32*lane + index + 1


def rank_before(position, rider):
    if type(rider) is not bool or type(position) is not int or not 0 <= position <= 128:
        raise ValueError("invalid packet position")
    count = (position + 31) // 32
    return count if rider else position - count


def spans(base, start, stop, seats):
    """One excluded rider at the start. Split only between ordinary rows."""
    n = stop-start
    run = _Run(start+1, n, base+start, holes=1)
    if start+1 < seats < stop:
        return ((run._replace(size=seats-start), True),
                (_Run(seats+1, stop-seats, base+seats), False))
    return ((run, seats >= stop),)


class Proposal(NamedTuple):
    """Compact private result. Keep split and spill patches outside the packets."""

    packed: bytes
    left: int
    split: tuple
    tail: tuple
    spill: object
    current: int

    @classmethod
    def build(cls, base, limit, seats, offset):
        data = bytearray(PACKET.size * PACKETS)
        for index in range(PACKETS):
            packet(data, index, base, seats)
        packed = bytes(data)
        left = max(0, seats - 800)
        # At most one packet can straddle the cutoff. The tail has a
        # separate, unchanged scalar price, including both interleavings.
        start = seats // 32 * 32
        split = spans(base, start, start+32, seats) if seats < PREFIX and seats-start > 1 else ()
        tail = []
        for a, b in (((768, 772), (772, 800)) if offset else ((768, 800),)):
            tail.append((_Rider(a+1, base+a), seats > a))
            tail.extend(spans(base, a, b, seats))

        # The idle 39 masks never move. Offset four creates one excess
        # mask. All unaffected packets have 31 ordinary members per run.
        # Compare the boundary prefix too. A tie spills the latest ticket.
        spill = None
        extra = 0
        if offset:
            candidates = [r for r, _ in tail if isinstance(r, _Run) and r.holes]
            if split:
                candidates.append(split[0][0])
            spill = min(candidates, key=lambda r: (r.size-1, -r.ticket, -r.first))
            population = spill.size-1
            # 64 pinned first riders plus the second rider at offset four.
            if 64 + 1 + population > limit:
                raise ValueError("individual backing")
            extra = max(1, population)-1

        # Pool, each original rider and span, capacity split, full tail,
        # and any expansion beyond the first paid spill operation.
        current = 1 + 8*PACKETS + int(bool(split)) + len(tail) + extra
        if current > 64:
            raise ValueError("split admission")

        return cls(packed, left, split, tuple(tail), spill, current)

    def lookup(self, index, local_rank, rider):
        """Read a single original owner, ticket and decision in constant work."""
        if type(index) is not int or not 0 <= index < PACKETS:
            raise ValueError("invalid packet index")
        bit = select(local_rank, rider)
        first, base, ordinary, individuals = PACKET.unpack_from(self.packed, index*PACKET.size)
        bits = int.from_bytes(individuals if rider else ordinary, "little")
        return first + bit, base + bit, bool(bits >> bit & 1)

    def trial(self, price, guard=1):
        """Hypothetical per packet, plus input and final validation separately."""
        if any(type(v) is not int or v < 1 for v in (price, guard)):
            raise ValueError("missing rank service tariff")
        return self.current + PACKETS*(price-8) + 2*guard


class Service:
    """Private one-shot experiment. Authority is external to the packed result."""

    def __init__(self, image, bindings):
        if type(image) is not bytes or type(bindings) is not bytes:
            raise ValueError("immutable opening required")
        queue = _Appointments.restore(image)
        if len(queue.runs) != 64 or queue.individuals:
            raise ValueError("unsupported opening")
        self.offset = 4 if queue.by_id[24].holes == 17 else 0
        expected = opening(self.offset, queue.by_id[0].ticket, queue.individual_limit)
        if expected.checkpoint() != image or bindings != stamps(expected):
            raise ValueError("unsupported opening")
        self.image, self.bindings = image, bindings
        self.base, self.limit = queue.by_id[0].ticket, queue.individual_limit
        self._pending = None
        self._closed = False

    def guard(self, image, bindings):
        if (type(image) is not bytes or image != self.image or
                type(bindings) is not bytes or bindings != self.bindings):
            raise ValueError("stale rank binding")

    def propose(self, seats, image, bindings):
        if self._closed or self._pending is not None:
            raise ValueError("duplicate service")
        if type(seats) is not int or seats < 0:
            raise ValueError("invalid seat count")
        self.guard(image, bindings)
        result = Proposal.build(self.base, self.limit, seats, self.offset)
        self._pending = result, seats
        return result

    def finish(self, proposal, image, bindings, *, seats):
        # A late veto consumes this attempt. No seats are published here.
        if self._pending is None or proposal is not self._pending[0]:
            raise ValueError("unissued proposal")
        _, original = self._pending
        self._pending, self._closed = None, True
        self.guard(image, bindings)
        # The seat pool can change independently of every booking row.
        # Pin the full supply even if both counts admit all 800 owners.
        if type(seats) is not int or seats != original:
            raise ValueError("stale seat supply")
        return proposal.current


def expand(queue, proposal):
    """Offline only. Rebuild each legacy receipt and the full successor image.

    Never call quote, _cut, _split or _stage to derive the candidate.
    """
    decisions = []
    for first, ticket, spans_raw, riders_raw in PACKET.iter_unpack(proposal.packed):
        ordinary = int.from_bytes(spans_raw, "little")
        riders = int.from_bytes(riders_raw, "little")
        if ordinary & EXCEPTIONS or riders & ORDINARY:
            raise ValueError("crossed packet owner")
        for d in range(0, 128, 32):
            decisions.append((_Rider(first+d, ticket+d), bool(riders >> d & 1)))
            run = _Run(first+d, 32, ticket+d, holes=1)
            if proposal.split and proposal.split[0][0].first == run.first:
                for part, ok in proposal.split:
                    mask = ((1 << part.size)-1) ^ part.holes
                    if ((ordinary >> (part.first-first)) & mask) != (mask if ok else 0):
                        raise ValueError("inconsistent split")
                decisions.extend(proposal.split)
            else:
                winners = (ordinary >> d) & 0xffffffff
                if winners not in (0, 0xfffffffe):
                    raise ValueError("missing split")
                decisions.append((run, bool(winners)))
    decisions.extend(proposal.tail)
    runs = [r for r in queue.runs if r.venue != 1]
    riders = queue.riders.copy()
    individual, output = [], []
    for part, ok in decisions:
        if part == proposal.spill:
            individual.append(riders.pop(part.first))
            for d in range(1, part.size):
                row = _Rider(part.first+d, part.ticket+d)
                individual.append(row)
                output.append((row, ok))
        else:
            if isinstance(part, _Run):
                runs.append(part)
            output.append((part, ok))
    staged = _Appointments(runs, riders.values(), queue.cursor, individuals=individual,
                           individual_limit=queue.individual_limit)
    return staged, output


class RankServiceTests(unittest.TestCase):
    def check_case(self, queue, image, pins, seats):
        service = Service(image, pins)
        proposed = service.propose(seats, image, pins)
        self.assertEqual(service.finish(proposed, image, pins, seats=seats), proposed.current)
        self.assertEqual(len(proposed.packed), 264)
        # Compare every scalar owner in FIFO order, including new individual
        # transfers, against the unfragmented 800-ticket issuance interval.
        staged, rows = expand(queue, proposed)
        actual = []
        for row, ok in rows:
            if isinstance(row, _Rider):
                self.assertTrue(row.pending)
                actual.append((row.cit, row.ticket, row.venue, ok))
            else:
                actual.extend((row.first+d, row.ticket+d, row.venue, ok)
                              for d in range(row.size) if not row.holes >> d & 1)
        base = queue.by_id[0].ticket
        self.assertEqual(actual, [(i+1, base+i, 1, i < seats) for i in range(800)])
        self.assertEqual(sum(bool(r.holes) for r in staged.runs), 64)
        # Independent service and checkpoint implementation including masks,
        # rider/individual ownership, idle venues, cursor and charge.
        legacy, ordered, left, cost = queue.quote(seats)
        self.assertEqual((ordered, left, cost), (rows, proposed.left, proposed.current))
        self.assertEqual(legacy.checkpoint(), staged.checkpoint())
        return proposed

    def test_all_cutoffs_and_separate_prices(self):
        for offset, expected in ((0, {51: 51, 52: 750}), (4, {54: 26, 55: 79, 56: 696})):
            queue = limits._wave(offset)
            image, pins = queue.checkpoint(), stamps(queue)
            # Bytes compared by EACH guard, excluding the immutable plan
            # and independent output storage. Neither comparison is free.
            self.assertEqual((len(image), len(pins)), (10215, 2346) if offset else (10200, 2300))
            current, trial, over = Counter(), Counter(), 0
            guard_limit = 3 if offset else 5
            max_guarded = max_over = 0
            for seats in range(801):
                result = self.check_case(queue, image, pins, seats)
                current[result.current] += 1
                trial[16+result.trial(3)] += 1
                over += 16+result.trial(4) > 48
                max_guarded = max(max_guarded, 16+result.trial(3, guard_limit))
                max_over = max(max_over, 16+result.trial(3, guard_limit+1))
                for ops, fits in ((result.current, False), (result.trial(3), True)):
                    cut = limits.FUNDED._replace(other=limits.Load(ops, 0, 0))
                    self.assertEqual(limits.fits(("DH", "ML"), 17, JOINT, cut), fits)
            self.assertEqual(current, expected)
            self.assertEqual(trial, {k-12: count for k, count in expected.items()})
            self.assertEqual(over, 0 if not offset else 775)
            self.assertEqual((max_guarded, max_over), (48, 50))
            self.assertEqual(queue.checkpoint(), image)

    def test_direct_rank_select_carry_and_restore(self):
        base = (1 << 32)-35
        for offset in (0, 4):
            queue = _Appointments.restore(opening(offset, base).checkpoint())
            image, pins = queue.checkpoint(), stamps(queue)
            for seats in (0, 1, 34, 35, 36, 127, 128, 129, 767, 768, 771, 776, 777, 801):
                result = self.check_case(queue, image, pins, seats)
                for i in range(PREFIX):
                    group, bit = divmod(i, 128)
                    rider = bit % 32 == 0
                    rank = rank_before(bit, rider)
                    self.assertEqual(result.lookup(group, rank, rider), (i+1, base+i, i < seats))
        for invalid in (True, -1, 1.0, 4):
            with self.assertRaises(ValueError):
                result.lookup(0, invalid, True)
        with self.assertRaises(ValueError):
            result.lookup(0, 124, False)

    def test_changed_ticket_owner_or_predicate_never_qualifies(self):
        queue = opening(4)
        image, pins = queue.checkpoint(), stamps(queue)
        for baseline in (opening(1), opening(13), limits._wave(0, due=23)):
            with self.assertRaises(ValueError):
                Service(baseline.checkpoint(), stamps(baseline))
        for cit in (33, 773):
            for fields in (dict(pending=False), dict(venue=2)):
                changed = queue.riders.copy()
                changed[cit] = changed[cit]._replace(**fields)
                other = _Appointments(queue.runs, changed.values(), queue.cursor)
                with self.assertRaises(ValueError):
                    Service(other.checkpoint(), stamps(other))
        # Valid identities and masks but tickets exchanged between two
        # runs. A newly stamped image cannot bypass FIFO qualification.
        def exchange(row):
            return row._replace(ticket=row.ticket ^ 32) if row.ticket < 64 else row

        swapped = _Appointments(map(exchange, queue.runs), map(exchange, queue.riders.values()), queue.cursor)
        with self.assertRaisesRegex(ValueError, "unsupported"):
            Service(swapped.checkpoint(), stamps(swapped))
        # Crossing any field of an individual approval vetoes the whole
        # packet, even if counts and the final capacity are unchanged.
        for i in range(STAMP.size):
            changed = bytearray(pins)
            changed[STAMP.size+i] ^= 1
            with self.assertRaises(ValueError):
                Service(image, bytes(changed))
        for changed in (pins[:-STAMP.size], pins + pins[:STAMP.size],
                        pins[:STAMP.size] + pins[:STAMP.size] + pins[2*STAMP.size:]):
            with self.assertRaises(ValueError):
                Service(image, changed)

    def test_late_supply_change_consumes_offer_without_installing(self):
        for offset in (0, 4):
            queue = opening(offset)
            image, pins = queue.checkpoint(), stamps(queue)
            for original, live in ((776, 775), (776, 777), (801, 802), (1, True), (1, 1.0)):
                service = Service(image, pins)
                result = service.propose(original, image, pins)
                with self.assertRaisesRegex(ValueError, "stale seat supply"):
                    service.finish(result, image, pins, seats=live)
                with self.assertRaisesRegex(ValueError, "unissued"):
                    service.finish(result, image, pins, seats=original)
                with self.assertRaisesRegex(ValueError, "duplicate"):
                    service.propose(live, image, pins)
                self.assertEqual(queue.checkpoint(), image)

    def test_late_veto_exhaustion_and_duplicate_offer(self):
        queue = opening(4)
        image, pins = queue.checkpoint(), stamps(queue)
        for other, live in ((opening(4, 1).checkpoint(), pins), (image, pins[:-1])):
            service = Service(image, pins)
            with self.assertRaisesRegex(ValueError, "stale"):
                service.propose(776, other, live)
            result = service.propose(776, image, pins)
            with self.assertRaisesRegex(ValueError, "unissued"):
                service.finish(result._replace(current=0), image, pins, seats=776)
            with self.assertRaisesRegex(ValueError, "stale"):
                service.finish(result, other, live, seats=776)
            with self.assertRaisesRegex(ValueError, "unissued"):
                service.finish(result, image, pins, seats=776)
        service = Service(image, pins)
        for bad in (-1, 1.0, True):
            with self.assertRaises(ValueError):
                service.propose(bad, image, pins)
            with self.assertRaises(ValueError):
                result.trial(bad)
            with self.assertRaises(ValueError):
                result.trial(3, bad)
        result = service.propose(800, image, pins)
        service.finish(result, image, pins, seats=800)
        with self.assertRaisesRegex(ValueError, "duplicate"):
            service.propose(800, image, pins)
        short = opening(4, limit=67)
        with self.assertRaisesRegex(ValueError, "backing"):
            Service(short.checkpoint(), pins).propose(800, short.checkpoint(), pins)
        self.assertEqual(image, queue.checkpoint())


if __name__ == "__main__":
    unittest.main()
