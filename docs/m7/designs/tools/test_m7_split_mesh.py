"""Offline ML split-transfer byte oracle. The extra tails are synthetic opaque bytes.

Every draw waits for the complete preflight, writer join and checked readback.
No live GPU mapping, allocator savings, asset semantics or timing are inferred.
"""
from hashlib import shake_256
from pathlib import Path
import sys
import unittest

if __package__:
    from . import m7_transfer as m
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_transfer as m


IMAGE, TAIL, NARROW = m.v.IMAGE, m.r.TAIL, m.g.NARROW
CARRIERS = {"early": (0, 8, 13, 15, 34, 58), "fixed": (0, 7, 13, 14, 34, 58)}
LOCATIONS = tuple((slab, local) for slab, n in enumerate(m.BATCHES) for local in range(n))
# Each of the six destinations contains separate position, normal, surface
# and private tail regions. The seventh is the sole shared index binding.
EXTENTS = tuple((2*n+1)*IMAGE + n*TAIL for n in m.BATCHES) + (NARROW,)


def _tail(slot):
    return shake_256(b"mesh-tail" + bytes([slot])).digest(TAIL)


def _calendar(kind):
    """Independent slot counts. Nonempty frames may straddle a slab boundary."""
    if type(kind) is not str or kind not in CARRIERS:
        raise ValueError("unknown split schedule")
    first = 0
    for f in range(m.FRAMES):
        n = 2 if f >= 48 or f % 3 == 0 else 1
        if kind == "early" and f == 24:
            n = 1
        if f in ((10,) if kind == "early" else (5, 11)):
            n = 0
        size = n*m.STRIDE + (NARROW if f == 0 else 0)
        size += IMAGE*sum(first <= carrier < first+n for carrier in CARRIERS[kind])
        yield first, n, size
        first += n
    if first != m.g.SLOTS:
        raise ValueError("incomplete roster")


def _checked(kind, triples):
    calendar = tuple(_calendar(kind))
    if type(triples) is not tuple:
        raise ValueError("mutable schedule")
    expected = calendar if len(triples) == len(calendar) else tuple(r for r in calendar if r[1])
    if len(triples) != len(expected):
        raise ValueError("missing or extra frame")
    for item, wanted in zip(triples, expected):
        if (type(item) is not tuple or len(item) != 3 or any(type(x) is not int for x in item)
                or (item != wanted and not (wanted[1] == 0 and item == (-1, 0, 0)))):
            raise ValueError("invalid split frame")
    return calendar


def _stage(kind, calendar, indices, draws):
    """No caller-visible destination until slot 79 and all shared spans pass."""
    if type(indices) is not tuple or type(draws) is not tuple:
        raise ValueError("mutable roster")
    # The split schedule still uses BATCHES, even for the early surface plan.
    m.preflight(indices, draws, layout="original")
    storage = tuple(bytearray(n) for n in EXTENTS)
    spans = tuple([] for _ in storage)

    def write(buffer, offset, data):
        end = offset + len(data)
        if offset < 0 or end > EXTENTS[buffer] or not offset < end or (offset | end) % 4:
            raise ValueError("copy bounds")
        spans[buffer].append((offset, end))
        storage[buffer][offset:end] = data
        return len(data)

    for first, count, billed in calendar:
        emitted = 0
        for slot in range(first, first+count):
            slab, local = LOCATIONS[slot]
            width = m.BATCHES[slab]
            if slot == 0:
                # Consume each conversion span before its scratch is reused.
                m.t._verify_grid(indices[slot].wide, bytearray(m.g.WORK),
                                 lambda off, data: write(-1, off, data))
                emitted += sum(b-a for a, b in spans[-1])
            position, normal, surface = draws[slot].streams
            emitted += write(slab, local*IMAGE, position.data)
            emitted += write(slab, (width+local)*IMAGE, normal.data)
            if slot == CARRIERS[kind][slab]:
                emitted += write(slab, 2*width*IMAGE, surface.data)
            emitted += write(slab, (2*width+1)*IMAGE + local*TAIL, _tail(slot))
        if emitted != billed:
            raise ValueError("copy debit")
    return storage, spans


def _join(storage, spans, indices, draws):
    """Require exact cover before reading even the first logical vertex.

    Compare the three stream occurrences for each draw, including all original
    surface copies, by walking the physical buffers in plane-major order.
    """
    if len(storage) != len(EXTENTS) or len(spans) != len(storage):
        raise ValueError("missing binding")
    for buf, writes, extent in zip(storage, spans, EXTENTS):
        cursor = 0
        for start, end in sorted(writes):
            if type(start) is not int or type(end) is not int or start != cursor or end <= start:
                raise ValueError("gap or overlap")
            cursor = end
        if cursor != extent or len(buf) != extent:
            raise ValueError("incomplete binding")

    # All 80 wide grids were checked against the same exact lattice in
    # preflight. Independently compare both bytes of every converted word.
    narrow = memoryview(storage[-1])
    wide = memoryview(indices[0].wide)
    if (len(wide) != 2*len(narrow) or any(wide[2::4]) or any(wide[3::4])
            or narrow[::2] != wide[::4] or narrow[1::2] != wide[1::4]):
        raise ValueError("narrow index mismatch")

    first = 0
    for n, buf in zip(m.BATCHES, storage):
        batch = draws[first:first+n]
        cursor = 0
        for role in (0, 1):
            for row in batch:
                if not buf.startswith(row.streams[role].data, cursor, cursor+IMAGE):
                    raise ValueError("private plane mismatch")
                cursor += IMAGE
        for row in batch:
            if not buf.startswith(row.streams[2].data, cursor, cursor+IMAGE):
                raise ValueError("shared surface mismatch")
        cursor += IMAGE
        for slot in range(first, first+n):
            if not buf.startswith(_tail(slot), cursor, cursor+TAIL):
                raise ValueError("private tail mismatch")
            cursor += TAIL
        if cursor != len(buf):
            raise ValueError("unused slab bytes")
        first += n
    return sum(map(len, storage))


def verify(kind, triples):
    """Check full or nonempty-only (first slot, count, mesh bytes) frame tuples."""
    calendar = _checked(kind, triples)
    indices, draws = m.roster()
    storage, spans = _stage(kind, calendar, indices, draws)
    return _join(storage, spans, indices, draws)


class SplitMesh(unittest.TestCase):
    def test_carrier_dates_complete_readback_and_one_narrow_image(self):
        self.assertEqual((m.BATCHES, TAIL, IMAGE, NARROW),
                         ((7, 6, 1, 18, 24, 24), 32768, 262144, 638976))
        for kind, dates in (("early", (0, 6, 9, 12, 27, 45)), ("fixed", (0, 6, 10, 12, 27, 45))):
            plan = tuple(_calendar(kind))
            slots = [f for f, (_, n, _) in enumerate(plan) for _ in range(n)]
            self.assertEqual(tuple(slots[i] for i in CARRIERS[kind]), dates)
            nonempty = tuple(row for row in plan if row[1])
            self.assertEqual(_checked(kind, nonempty), plan)
            self.assertEqual(verify(kind, nonempty if kind == "early" else plan), 46776320)
            self.assertEqual(sum(size for _, _, size in plan), 80*m.STRIDE+6*IMAGE+NARROW)

    def test_edited_last_source_and_stale_generation_reject_before_join(self):
        indices, draws = m.roster()
        calendar = tuple(_calendar("early"))
        last = draws[-1]
        # Both a late non-carrier and every possible carrier must match the
        # complete original class, even for an otherwise valid color edit.
        for i in sorted({79, *CARRIERS["early"], *CARRIERS["fixed"]}):
            surface = draws[i].streams[2]
            edit = surface.data[:-2] + bytes([surface.data[-2]^1, surface.data[-1]])
            changed = draws[i]._replace(streams=draws[i].streams[:2]+(surface._replace(data=edit),))
            with self.assertRaisesRegex(ValueError, "surface"):
                _stage("early", calendar, indices, draws[:i]+(changed,)+draws[i+1:])
        for row in (last._replace(generation=10),
                    last._replace(streams=tuple(s._replace(device_epoch=2) for s in last.streams))):
            with self.assertRaises(ValueError):
                _stage("early", calendar, indices, draws[:-1]+(row,))
        wide = indices[-1].wide
        for row in (indices[-1]._replace(wide=wide[:-1]+bytes([wide[-1]^1])),
                    indices[-1]._replace(topology_generation=6)):
            with self.assertRaises(ValueError):
                _stage("early", calendar, indices[:-1]+(row,), draws)

    def test_missing_overlapping_or_corrupt_destination(self):
        indices, draws = m.roster()
        storage, spans = _stage("fixed", tuple(_calendar("fixed")), indices, draws)
        for index in (-1, 0, 1, 2, 3, 4, 5):
            end = spans[index].pop()
            with self.assertRaises(ValueError):
                _join(storage, spans, indices, draws)
            spans[index].extend((end, end))
            with self.assertRaisesRegex(ValueError, "overlap"):
                _join(storage, spans, indices, draws)
            spans[index].pop()
        n = m.BATCHES[-1]
        for buf, end, error in ((storage[-1], NARROW, "index"),
                                (storage[-2], n*IMAGE, "plane"),
                                (storage[-2], 2*n*IMAGE, "plane"),
                                (storage[-2], (2*n+1)*IMAGE, "surface"),
                                (storage[-2], len(storage[-2]), "tail")):
            buf[end-1] ^= 1
            with self.assertRaisesRegex(ValueError, error):
                _join(storage, spans, indices, draws)
            buf[end-1] ^= 1

    def test_order_gaps_and_wrong_carrier_cost(self):
        plan = tuple(_calendar("early"))
        for bad in (plan[:-1], plan + plan[-1:], list(plan), tuple(_calendar("fixed")),
                    (plan[1],) + plan[1:], (plan[0],) + plan[2:]):
            with self.assertRaises(ValueError):
                _checked("early", bad)
        for item in ((False, 2, plan[0][2]), (0, 2., plan[0][2]), (0, 2, plan[0][2]-1)):
            with self.assertRaises(ValueError):
                _checked("early", (item,) + plan[1:])
        # Move one surface debit back to the first slot of the fifth slab.
        wrong = list(plan)
        for f, sign in ((25, 1), (27, -1)):
            first, n, size = plan[f]
            wrong[f] = first, n, size+sign*IMAGE
        with self.assertRaises(ValueError):
            _checked("early", tuple(wrong))


if __name__ == "__main__":
    unittest.main()
