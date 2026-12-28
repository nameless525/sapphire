"""D37 serial selection on one pinned, immutable quest opening.

The publisher checks owner uniqueness and pins the whole opening including
its run, manifest and generations. The fixture uses full u64 quest keys.
Rebuild on any publication. This control orders membership only. The caller
still captures each occurrence and rechecks every binding at consumption.

Logical layout on a 64-bit target, excluding Python and test instrumentation:
  * 16 B header (opening pin, exact ordinal, count, capacity) and one u16
    per possible row. The index follows the header in the same allocation.
  * Reserve 128 B of serial workspace for three aligned 24 B comparison
    keys, four 8 B references and twelve u16 scalars. Verify native stack
    separately. No recursion, scratch array or second position buffer.
  * Shared opening already held by the caller. Charge 16 B per block span
    and 16 B per slot (quest and activation) in addition to packed rows.
    Keep the enclosing pins and any overlapping versions funded separately.

Traffic counts logical table accesses including zero fill, validation, sort
and every walk. Scalar locals, pin management and settlement are outside it.
"""
from dataclasses import dataclass, replace
from pathlib import Path
from random import Random
from struct import Struct
import sys
import unittest

if __package__:
    from .test_m7_quest_join import FILL, SPLIT, SUB, Opening, build, dense, expected
else:
    if __name__ == "__main__" and sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from test_m7_quest_join import FILL, SPLIT, SUB, Opening, build, dense, expected


HEADER, POSITION = Struct("<QIHH"), Struct("<H")
SPAN, OWNER, WORKSPACE = 16, 16, 128


@dataclass
class Traffic:
    scans: int = 0
    owner_probes: int = 0
    resolves: int = 0
    positions_read: int = 0
    positions_written: int = 0
    blocks: int = 0
    walks: int = 0

    @property
    def read_bytes(self):
        # Check each owner and block once on entry. Each resolution then
        # loads its span, packed row and owner, even on a repeated lookup.
        return (self.blocks * (SPAN + 64 * OWNER) + self.scans * SUB.size + self.owner_probes * OWNER
                + self.resolves * (SPAN + SUB.size + OWNER)
                + self.positions_read * POSITION.size + self.walks * HEADER.size)

    @property
    def written_bytes(self):
        return HEADER.size + self.positions_written * POSITION.size


def ordinal(value):
    if type(value) is not int or not 0 <= value < 2**32:
        raise ValueError("event ordinal")
    return value


class OrderedPositions:
    """One owner, one ordinal. Low eight bits select a row within a block."""

    def __init__(self, opening, key, *, try_runs=False):
        self._key = ordinal(key)
        if (type(opening) is not Opening or type(opening.blocks) is not tuple
                or len(opening.blocks) not in (1, 8) or type(opening.owners) is not tuple
                or len(opening.owners) != 64 * len(opening.blocks)):
            raise ValueError("opening shape")
        for owner in opening.owners:
            if (type(owner) is not tuple or len(owner) != 2
                    or any(type(x) is not int or not 0 <= x < 2**64 for x in owner)):
                raise ValueError("immutable owner")
        self._opening = opening
        capacity = 256 * len(opening.blocks)
        self._data = memoryview(bytearray(capacity * POSITION.size))
        self.traffic = Traffic(blocks=len(opening.blocks), positions_written=capacity)
        count = start = 0
        checking = try_runs is True
        previous = descending = None
        for b, block in enumerate(opening.blocks):
            if (type(block) is not bytes or len(block) % SUB.size
                    or len(block) > 256 * SUB.size):
                raise ValueError("packed block")
            for row, (event, route) in enumerate(SUB.iter_unpack(block)):
                self.traffic.scans += 1
                if event != key:
                    continue
                if checking:
                    # Ascending objectives/subscriptions within each owner.
                    # Owners can arrive in either direction across blocks.
                    owner = opening.owners[64*b + (route & 63)]
                    self.traffic.owner_probes += 1
                    local = ((route >> 6) & 31, route >> 11)
                    if previous is not None:
                        if owner == previous:
                            checking = local >= last
                        else:
                            down = owner < previous
                            if descending is None:
                                descending = down
                            checking = down == descending
                            if checking and descending:
                                self._reverse(start, count)
                            start = count
                    previous, last = owner, local
                self._write(count, b << 8 | row)
                count += 1
        if checking:
            if descending:
                self._reverse(start, count)
                self._reverse(0, count)
        else:
            # Any earlier reversal only permuted the same selected positions.
            # A failed proof can still sort the entire in-place prefix.
            for root in range(count // 2 - 1, -1, -1):
                self._sift(root, count, self._read(root))
            for end in range(count - 1, 0, -1):
                tail = self._read(end)
                self._write(end, self._read(0))
                self._sift(0, end, tail)
        self._count = count
        self._data = self._data.toreadonly()

    @property
    def retained_bytes(self):
        return HEADER.size + self._data.nbytes

    def _read(self, i):
        self.traffic.positions_read += 1
        return POSITION.unpack_from(self._data, i * POSITION.size)[0]

    def _write(self, i, pos):
        POSITION.pack_into(self._data, i * POSITION.size, pos)
        self.traffic.positions_written += 1

    def _resolve(self, pos):
        b, row = divmod(pos, 256)
        self.traffic.resolves += 1
        _, route = SUB.unpack_from(self._opening.blocks[b], row * SUB.size)
        owner = self._opening.owners[64 * b + (route & 63)]
        return (*owner, route >> 6 & 31, route >> 11)

    def _reverse(self, start, end):
        while start + 1 < end:
            end -= 1
            a, b = self._read(start), self._read(end)
            self._write(start, b)
            self._write(end, a)
            start += 1

    def _sift(self, root, size, held):
        target = self._resolve(held)
        while 2 * root + 1 < size:
            child = 2 * root + 1
            winner = self._read(child)
            best = self._resolve(winner)
            if child + 1 < size:
                right = self._read(child + 1)
                other = self._resolve(right)
                if other > best:
                    child, winner, best = child + 1, right, other
            if target >= best:
                break
            self._write(root, winner)
            root = child
        self._write(root, held)

    def walk(self, opening, key):
        self.traffic.walks += 1
        if opening is not self._opening or ordinal(key) != self._key:
            raise ValueError("stale selection")
        return (self._resolve(self._read(i)) for i in range(self._count))


class QuestOrder(unittest.TestCase):
    def test_all_matches_and_repeated_visits(self):
        for blocks, build_cost in ((1, (143086, 5126)), (8, (1629582, 52866))):
            rows = tuple((FILL, *row[1:]) for row in dense(blocks))
            opening = build(blocks, rows)
            wanted = expected(opening, rows, FILL)
            order = OrderedPositions(opening, FILL)
            t = order.traffic
            self.assertEqual(order.retained_bytes + WORKSPACE, 144 + 512 * blocks)
            self.assertEqual(t.scans, 256 * blocks)
            self.assertGreater(t.resolves, len(rows))
            self.assertGreater(t.positions_written, 2 * len(rows))
            before = (t.read_bytes, t.written_bytes)
            self.assertEqual(before, build_cost)
            for _ in range(14):
                self.assertEqual(tuple(order.walk(opening, FILL)), wanted)
            self.assertEqual(t.read_bytes - before[0], 14 * (16 + 40 * len(rows)))
            self.assertEqual(t.written_bytes, before[1])

    def test_monotone_owners_and_late_failure_keep_every_occurrence(self):
        for blocks in (1, 8):
            rows = tuple((FILL, *row[1:]) for row in dense(blocks))
            full = build(blocks, rows)
            n = len(rows)
            first = OrderedPositions(full, FILL, try_runs=True)
            work = first.traffic
            self.assertEqual((work.owner_probes, work.resolves), (n, 0))
            self.assertEqual((work.positions_read, work.positions_written), (2*n, 4*n))
            self.assertEqual((work.read_bytes, work.written_bytes),
                             (7696, 2064) if blocks == 1 else (61568, 16400))
            self.assertEqual(tuple(first.walk(full, FILL)), expected(full, rows, FILL))
            ascending = replace(full, owners=full.owners[::-1])
            order = OrderedPositions(ascending, FILL, try_runs=True)
            self.assertEqual(order.traffic.positions_read, 0)
            self.assertEqual(tuple(order.walk(ascending, FILL)), expected(ascending, rows, FILL))
            # Break direction at the last owner or within the very last tie.
            changed = replace(full, owners=full.owners[:-2] + full.owners[-2:][::-1])
            local = rows[:-2] + rows[-2:][::-1]
            for opening, source in ((changed, rows), (build(blocks, local), local)):
                order = OrderedPositions(opening, FILL, try_runs=True)
                self.assertGreater(order.traffic.resolves, n)
                self.assertEqual(tuple(order.walk(opening, FILL)), expected(opening, source, FILL))

    def test_empty_single_duplicate_and_mixed(self):
        rng = Random(37)
        rows = [(rng.randrange(7), *row[1:]) for row in dense(8)]
        rng.shuffle(rows)
        last = (FILL, 511, 31, 31)
        for source in ((), (last,), (last, last), rows, rows[::-1]):
            opening = build(8, source)
            for key in (FILL, SPLIT, *range(7)):
                order = OrderedPositions(opening, key)
                checked = OrderedPositions(opening, key, try_runs=True)
                self.assertEqual(tuple(order.walk(opening, key)), expected(opening, source, key))
                self.assertEqual(tuple(checked.walk(opening, key)), expected(opening, source, key))
                if key == SPLIT:
                    self.assertEqual(order.traffic.written_bytes, 4112)
                    self.assertEqual(order.traffic.read_bytes, 8 * 1040 + 6 * len(source) + 16)

    def test_identical_bytes_renewed_activation_and_wrong_ordinal(self):
        rows = ((1, 511, 31, 31),)
        opening = build(8, rows)

        def restart(revision):
            return replace(opening, owners=opening.owners[:-1] + ((9489, revision),))

        old = restart(2**53 + 512)
        fresh = restart(2**53 + 513)
        order = OrderedPositions(old, 1)
        self.assertEqual(float(old.owners[-1][1]), float(fresh.owners[-1][1]))
        for stale in (replace(old), fresh):
            self.assertRaises(ValueError, order.walk, stale, 1)
        for bad in (True, 1.0, -1, 2**32):
            self.assertRaises(ValueError, OrderedPositions, old, bad)
            self.assertRaises(ValueError, order.walk, old, bad)
        self.assertRaises(ValueError, order.walk, old, 2)
        self.assertEqual(order.traffic.positions_read, 0)
        self.assertEqual(tuple(order.walk(old, 1)), expected(old, rows, 1))
        for current in (fresh, restart(0), restart(2**64 - 1)):
            trial = OrderedPositions(current, 1)
            self.assertEqual(tuple(trial.walk(current, 1)), expected(current, rows, 1))

    def test_refuse_mutable_or_unrepresentable_openings(self):
        opening = build(1, ())
        for block in (bytearray(), b"x", bytes(257 * 6)):
            self.assertRaises(ValueError, OrderedPositions, replace(opening, blocks=(block,)), 0)
        for owner in ([1, 2], (1, True), (1, 2**64)):
            changed = replace(opening, owners=opening.owners[:-1] + (owner,))
            self.assertRaises(ValueError, OrderedPositions, changed, 0)
        self.assertRaises(ValueError, OrderedPositions, build(9, ()), 0)


if __name__ == "__main__":
    unittest.main()
