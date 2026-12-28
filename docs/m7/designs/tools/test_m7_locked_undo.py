"""D40 private writer for a fenced, predeclared union of physical writes.

Same trusted split reservation and atomic stripe conversions as the fixed-slot
writer. Charge one immutable pair of u32 endpoints per disjoint byte range
to the owner while stores are open. The rounded envelopes and bitmaps inside
the ring are capture bounds only. The oracle, fixtures and Python allocations
do not model native stack, timing or unrelated consumers.
"""
from pathlib import Path
import random
import struct
import sys
import unittest

if __package__:
    from .test_m7_dirty_writer import HEADER, ID_CODE, RESERVE, RING, SLOT, STRIPE, Writer, reference
    from .test_m7_locked_recovery import LOAD
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_dirty_writer import HEADER, ID_CODE, RESERVE, RING, SLOT, STRIPE, Writer, reference
    from test_m7_locked_recovery import LOAD


SIZES = (4096, 1024, 1024, 640, LOAD.causal * 8, LOAD.hooks * 32, LOAD.hooks * 128)
INTERVAL = struct.Struct('<II')


def intervals(ranges, extent):
    """Merge overlapping and touching declarations, preserving every byte gap."""
    previous = -1
    first = end = 0
    for start, stop in ranges:
        if (type(start) is not int or type(stop) is not int
                or start < previous or not 0 <= start < stop <= extent):
            raise ValueError("invalid write plan")
        previous = start
        if first == end or start > end:
            if first < end:
                yield first, end
            first = start
        end = max(end, stop)
    if first < end:
        yield first, end


def pieces(ranges, extent):
    """Stream sorted [start, stop) declarations, splitting at each stripe."""
    for start, stop in intervals(ranges, extent):
        while start < stop:
            stripe, offset = divmod(start, STRIPE)
            start = min(stop, (stripe + 1) * STRIPE)
            yield stripe, offset // 4, (start - stripe * STRIPE + 3) // 4


def windows(ranges, extent):
    """Single bounding window. Charge gaps within a stripe."""
    key = -1
    for stripe, lo, hi in pieces(ranges, extent):
        if key != stripe:
            if key >= 0:
                yield key, first, end
            key, first = stripe, lo
        end = hi
    if key >= 0:
        yield key, first, end


def span(first, end):
    # Mode 2 has one bit per word and at most this many explicit u32s.
    return ID_CODE + min(STRIPE, 16 + 4 * (end - first))


class GuardedWriter(Writer):
    """Use the same immutable owner plan for capture and write authorization."""

    def __init__(self, image, ring, start, free, ranges, *, guard_budget=None):
        super().__init__(image, ring, start, free, 64)
        self.raw = self.work = HEADER
        self.peak = HEADER + 64
        if guard_budget is not None and (type(guard_budget) is not int or guard_budget < 0):
            raise ValueError("invalid owner guard budget")

        def records():
            for count, pair in enumerate(intervals(ranges, len(image)), 1):
                if guard_budget is not None and count * INTERVAL.size > guard_budget:
                    raise BufferError("owner guard budget")
                yield INTERVAL.pack(*pair)

        self.guard = b''.join(records())

    def _reserve(self, start, stop):
        # A contiguous store must fit one merged interval in full. Reject
        # before its first byte, even for gaps inside one captured word.
        for lo, hi in INTERVAL.iter_unpack(self.guard):
            if start < lo:
                break
            if stop <= hi:
                return
        self.undo()
        raise BufferError("unplanned write")


class PlannedWriter(GuardedWriter):
    """Capture the entire plan before enabling stores. Fallback on any miss."""

    def __init__(self, image, ring, start, free, ranges, *, guard_budget=None):
        super().__init__(image, ring, start, free, ranges, guard_budget=guard_budget)
        for key, first, end in windows(INTERVAL.iter_unpack(self.guard), len(image)):
            slot = self.work
            self.work += span(first, end)
            self.peak = self.work + 64
            if self.peak > RESERVE:
                raise BufferError("lockstep")
            self.put(slot, key, 4)
            self.put(slot + 4, first)
            self.put(slot + 5, end)
            # A literal tie can write leading zeros before reading the first
            # changed word. In that case keep the preimage at natural offsets.
            bias = 0 if self.work - slot == SLOT else first * 4
            base = key * STRIPE
            for i in range(first * 4, min(end * 4, len(image) - base)):
                self.put(slot + ID_CODE + i - bias, image[base + i])
            self.count += 1
        self.capacity = self.count

    def _bounds(self, slot):
        first, end = self.get(slot + 4), self.get(slot + 5)
        return first * 4, end * 4, slot + span(first, end)

    def _ordered_slots(self):
        while self.raw < self.work:
            # Cache the bounds before the canonical code overwrites them.
            self.lo, self.hi, following = self._bounds(self.raw)
            self.bias = 0 if following - self.raw == SLOT else self.lo
            yield self.raw
            assert self.end <= following
            self.raw = following

    def _xor(self, raw, base, i):
        if i < self.lo or i >= self.hi or base + i >= len(self.image):
            return 0
        return self.get(raw + i - self.bias) ^ self.image[base + i]

    def _restore_raw(self):
        while self.raw < self.work:
            lo, hi, following = self._bounds(self.raw)
            bias = 0 if following - self.raw == SLOT else lo
            base = self.get(self.raw, 4) * STRIPE
            for i in range(lo, min(hi, len(self.image) - base)):
                self.image[base + i] = self.get(self.raw + ID_CODE + i - bias)
            self.raw = following


def masks(ranges, extent):
    """One transient 128-bit map in the 64 B control area during planning."""
    key = -1
    for stripe, lo, hi in pieces(ranges, extent):
        if key != stripe:
            if key >= 0:
                yield key, words, mask
            key, last, words, mask = stripe, 0, 0, 0
        # Disjoint byte ranges can round onto the same word.
        words += hi - max(last, lo)
        mask |= ((1 << (hi - lo)) - 1) << lo
        last = hi
    if key >= 0:
        yield key, words, mask


def masked_span(words):
    # Below 124 words, mode 2 strictly beats literal. Otherwise preserve
    # natural offsets so a literal can emit zeros ahead of the first word.
    data = 4 * words if words < 124 else STRIPE
    return ID_CODE + data + (16 if words < 128 else 0)


class MaskedWriter(GuardedWriter):
    """Exact union at word granularity, including multiple runs per stripe."""

    def __init__(self, image, ring, start, free, ranges, *, guard_budget=None):
        super().__init__(image, ring, start, free, ranges, guard_budget=guard_budget)
        for key, words, mask in masks(INTERVAL.iter_unpack(self.guard), len(image)):
            slot = self.work
            self.work += masked_span(words)
            self.peak = self.work + 64
            if self.peak > RESERVE:
                raise BufferError("lockstep")
            self.put(slot, key, 4)
            self.put(slot + 4, words, 2)
            if words < 128:
                self.put(self.work - 16, mask, 16)
            for source, dest in self._indices(slot, words):
                self.put(dest, image[source])
            self.count += 1
        self.capacity = self.count

    def _has(self, slot, words, word):
        return words == 128 or bool(self.get(slot + masked_span(words) - 16 + word // 8)
                                    & (1 << (word % 8)))

    def _indices(self, slot, words):
        base = self.get(slot, 4) * STRIPE
        rank = 0
        for word in range(128):
            if self._has(slot, words, word):
                offset = 4 * (rank if words < 124 else word)
                for i in range(min(4, len(self.image) - base - 4 * word)):
                    yield base + 4 * word + i, slot + ID_CODE + offset + i
                rank += 1
        assert rank == words

    def _ordered_slots(self):
        while self.raw < self.work:
            self.words = self.get(self.raw + 4, 2)
            following = self.raw + masked_span(self.words)
            yield self.raw
            assert self.end <= following
            self.raw = following

    def _xor(self, raw, base, i):
        # Both encoder scans visit each byte in order. Emitting the values
        # uses at most four bytes per covered word. The map at the tail is
        # therefore intact until the prefix shift, after the final read.
        if i == 0:
            self.rank = 0
        if i % 4 == 0:
            self.present = self._has(self.raw, self.words, i // 4)
            self.rank += self.present
        if not self.present or base + i >= len(self.image):
            return 0
        offset = 4 * (self.rank - 1) + i % 4 if self.words < 124 else i
        return self.get(raw + offset) ^ self.image[base + i]

    def _restore_raw(self):
        while self.raw < self.work:
            words = self.get(self.raw + 4, 2)
            for dest, source in self._indices(self.raw, words):
                self.image[dest] = self.get(source)
            self.raw += masked_span(words)


def layout(sizes=SIZES, shift=0):
    """Separate aligned regions with a spare stripe between successive owners."""
    result = []
    base = shift
    for size in sizes:
        result.append((base, base + size))
        base += ((size + STRIPE - 1) // STRIPE + 1) * STRIPE
    return result


class LockedUndo(unittest.TestCase):
    def roundtrip(self, ranges, tail=1, cut=None, sparse=False, writer=PlannedWriter):
        # Starts are ordered, but a final nested range may end before its parent.
        extent = max((stop for _, stop in ranges), default=0)
        rng = random.Random(407)
        before = rng.randbytes(extent)
        image = bytearray(before)
        ring = bytearray([0xCC]) * RING
        w = writer(image, ring, RING - tail, RESERVE, iter(ranges))
        for a, b in reversed(ranges):
            w.store(a, b'x')
            if sparse:
                w.store(a, before[a:b])
                if a % 3:
                    w.store(b - 1, bytes([before[b - 1] ^ 1]))
            else:
                w.store(a, bytes(x ^ 255 for x in before[a:b]))
        expected = reference(before, image)
        if cut is None:
            used = w.seal()
            physical = ring[-tail:] + ring[:-tail]
            self.assertEqual(physical[:used], expected)
            self.assertEqual(physical[w.peak:], bytes([0xCC]) * (RING - w.peak))
            for pos in range(used, RESERVE):
                ring[(pos - tail) % RING] = 0xFD
            w.undo()
        else:
            with self.assertRaises(BufferError):
                w.seal(cut)
            self.assertEqual(w.done, cut)
        self.assertEqual(image, before)
        return w.count, w.peak, len(expected)

    def test_locked_union_and_exact_thresholds(self):
        self.assertEqual((sum(SIZES), HEADER + 20 * SLOT), (9416, 10376))
        self.assertEqual(self.roundtrip(layout()), (20, 9680, 9616))
        self.assertEqual(self.roundtrip(layout(SIZES + (512,)), 21), (21, 10198, 10134))
        exact = SIZES + (512, 20)
        self.assertEqual(self.roundtrip(layout(exact), 10190), (22, RESERVE, 10176))
        for sizes in (SIZES + (512, 21), (512,) * 20):
            ranges = layout(sizes)
            image = bytearray([0x42]) * ranges[-1][1]
            before = bytes(image)
            with self.assertRaises(BufferError):
                PlannedWriter(image, bytearray(RING), 0, RESERVE, ranges)
            self.assertEqual(image, before)
        self.assertEqual(len(reference(bytes(10240), b'\xff' * 10240)), 10376)

    def test_independent_alignment_envelope(self):
        # Separate physical stripes make the seven costs additive. Check all
        # residues of each owner independently and exhibit a common extremum.
        maxima = []
        for size in SIZES:
            maxima.append(max(sum(span(lo, hi) for _, lo, hi in windows(
                [(offset, offset + size)], offset + size)) for offset in range(STRIPE)))
        self.assertEqual(maxima, [4186, 1078, 1078, 694, 440, 496, 1858])
        self.assertEqual(HEADER + sum(maxima) + 64, 9910)
        self.assertEqual(self.roundtrip(layout(shift=385), 9873), (27, 9910, 9844))
        # Disjoint bytes may share stripes. Leave a 128 B gap after each
        # 64 B-aligned extent and charge the holes inside each word window.
        ranges = []
        start = 64
        for size in SIZES:
            ranges.append((start, start + size))
            start += ((size + 63) // 64) * 64 + 128
        image = bytearray(ranges[-1][1])
        peak = HEADER + 64 + sum(span(lo, hi) for _, lo, hi in windows(ranges, len(image)))
        self.assertEqual(peak, 10478)
        with self.assertRaises(BufferError):
            PlannedWriter(image, bytearray(RING), RING - 5, RESERVE, ranges)
        self.assertEqual(image, bytes(len(image)))
        # Same seven destinations and gaps, now pricing only occupied words.
        # Split the first bitmap across the physical end of the ring.
        self.assertEqual(self.roundtrip(ranges, 478, writer=MaskedWriter), (21, 9750, 9686))
        for cut in range(22):
            self.roundtrip(ranges, 478, cut, sparse=bool(cut % 2), writer=MaskedWriter)
        extra = ranges + [(10752, 10752 + 468)]
        self.assertEqual(self.roundtrip(extra, 10239, writer=MaskedWriter), (22, RESERVE, 10176))
        for plan in (ranges + [(10752, 10752 + 469)], [(0, 20 * STRIPE)]):
            before = bytearray(plan[-1][1])
            with self.assertRaises(BufferError):
                MaskedWriter(before, bytearray(RING), 0, RESERVE, plan)
            self.assertEqual(before, bytes(len(before)))

    def test_mask_union_bound_all_alignments_including_shared_stripes(self):
        # Below full coverage cost is monotone. Two partial sets can cover
        # at most their sum in words. Check full coverage separately because
        # that representation needs no bitmap.
        self.assertEqual(sorted(map(masked_span, range(1, 128))),
                         list(map(masked_span, range(1, 128))))
        for left in range(1, 129):
            for right in range(1, 129):
                worst = masked_span(min(127, left + right))
                if left + right >= 128:
                    worst = max(worst, masked_span(128))
                self.assertLessEqual(worst, masked_span(left) + masked_span(right))
        maxima = []
        witness = []
        for key, size in enumerate(SIZES):
            costs = [sum(masked_span(n) for _, n, _ in masks([(i, i + size)], i + size))
                     for i in range(STRIPE)]
            maxima.append(max(costs))
            start = key * 10 * STRIPE + costs.index(max(costs))
            witness.append((start, start + size))
        self.assertEqual(maxima, [4202, 1094, 1094, 704, 440, 496, 1868])
        self.assertEqual(HEADER + sum(maxima) + 64, 9978)
        self.assertEqual(self.roundtrip(witness, 9977, writer=MaskedWriter)[1], 9978)

    def test_bitmap_rounded_union_and_gap_rejection(self):
        ranges = [(1, 2), (3, 5), (8, 10), (8, 9), (16, 17), (508, 522)]
        self.assertEqual(list(masks(ranges, 522)),
                         [(0, 5, (1 << 127) | 0b10111), (1, 3, 7)])
        self.roundtrip(ranges, 49, writer=MaskedWriter)
        before = random.Random(17).randbytes(522)
        for plan, bad in ((ranges, 11), ([(4, 512)], 3), ([(0, 508)], 507)):
            image = bytearray(before)
            w = MaskedWriter(image, bytearray(RING), RING - 7, RESERVE, plan)
            w.store(plan[0][0], b'x')
            with self.assertRaises(BufferError):
                w.store(bad, b'xx')
            self.assertEqual((image, w.phase), (before, 'retired'))
        for n in (1, 123, 124, 125, 126, 127, 128):
            self.roundtrip([(STRIPE - n * 4, STRIPE)], 25, writer=MaskedWriter)

    def test_fragmented_preimages_allow_every_canonical_mode(self):
        # Isolated high bytes favor the byte map, low bytes the packed words.
        before = random.Random(35).randbytes(STRIPE * 4)
        image, ring = bytearray(before), bytearray(RING)
        ranges = [(0, STRIPE)]
        for key in (1, 2, 3):
            ranges.extend((a, a + 4) for a in range(key * STRIPE, (key + 1) * STRIPE, 8))
        writer = MaskedWriter(image, ring, 0, RESERVE, ranges)
        for a, b in reversed(ranges):
            pattern = (b'\xff', b'\0\0\0\xff', b'\xff', b'\xff\0\0\0')[a // STRIPE]
            writer.store(a, bytes(before[i] ^ pattern[i % len(pattern)] for i in range(a, b)))
        expected = reference(before, image)
        self.assertEqual(ring[:writer.seal()], expected)
        pos = HEADER
        for mode in range(4):
            code = writer.get(pos + 4, 2)
            self.assertEqual(code >> 14, mode)
            pos += ID_CODE + (code & 0x3fff)
        self.assertEqual(pos, len(expected))
        writer.undo()
        self.assertEqual(image, before)

    def test_restore_all_conversion_boundaries_and_wrap(self):
        ranges = layout(shift=9)
        count, peak, _ = self.roundtrip(ranges, 19)
        self.assertGreater(count, 20)
        for cut in range(count + 1):
            self.roundtrip(ranges, peak - 33, cut, sparse=True)
        # 123 words: packed literal impossible. 124 words: literal wins tie.
        self.roundtrip([(20, 512), (528, 1024), (1027, 1041)], 23)

    def test_differential_across_mode_and_extent_boundaries(self):
        rng = random.Random(40721)
        for count in (0, 1, 8, 19):
            ranges = []
            for key in range(count):
                first = key * STRIPE + rng.randrange(0, STRIPE - 1)
                ranges.append((first, rng.randrange(first + 1, (key + 1) * STRIPE + 1)))
            before = rng.randbytes(count * STRIPE)
            image = bytearray(before)
            ring = bytearray(RING)
            w = PlannedWriter(image, ring, 0, RESERVE, ranges)
            for i, (a, b) in enumerate(ranges):
                data = bytearray(before[a:b])
                for j in range(len(data)):
                    if (j % 4 == i % 4 or rng.random() < i / count):
                        data[j] ^= rng.randrange(256)
                w.store(a, data)
            expected = reference(before, image)
            self.assertEqual(ring[:w.seal()], expected)
            w.undo()
            self.assertEqual(image, before)

    def test_overlapping_declarations_and_fenced_store(self):
        self.assertEqual(self.roundtrip([]), (0, HEADER + 64, HEADER))
        nested = [(0, 512), (100, 101)]
        self.assertEqual(self.roundtrip(nested), (1, HEADER + SLOT + 64, HEADER + SLOT))
        self.roundtrip(nested, cut=0)
        ranges = [(4, 400), (4, 9), (300, 480), (504, 508), (512, 527)]
        self.assertEqual(list(windows(ranges, 528)), [(0, 1, 127), (1, 0, 4)])
        self.roundtrip(ranges)
        before = random.Random(17).randbytes(1024)
        for start, data in ((3, b'x'), (507, b'xx'), (527, b'xx'), (512, bytes(17))):
            image = bytearray(before)
            w = PlannedWriter(image, bytearray(RING), 0, RESERVE, ranges)
            w.store(4, bytes(476))
            with self.assertRaises(BufferError):
                w.store(start, data)
            self.assertEqual((image, w.phase), (before, 'retired'))
        for bad in ([(3, 7), (2, 9)], [(0, 0)], [(0, 1025)], [(False, 4)], [(0, 4.0)]):
            with self.assertRaises(ValueError):
                PlannedWriter(bytearray(before), bytearray(RING), 0, RESERVE, bad)

    def test_exact_byte_guard_precedes_every_bulk_store(self):
        before = random.Random(37).randbytes(1024)
        for writer in (PlannedWriter, MaskedWriter):
            for ranges, start, size in (([(1, 2)], 0, 1), ([(1, 2)], 2, 1),
                                        ([(0, 4), (508, 512)], 100, 1),
                                        ([(4, 480), (504, 508)], 4, 500),
                                        ([(0, 1), (2, 4)], 0, 4),
                                        ([(508, 512), (513, 516)], 511, 3)):
                image = bytearray(before)
                plan = [list(pair) for pair in ranges]
                w = writer(image, bytearray(RING), RING - 1, RESERVE, iter(plan))
                plan[0][0], plan[0][1] = 0, len(image)
                w.store(ranges[0][0], b'x')
                with self.assertRaisesRegex(BufferError, "unplanned write"):
                    w.store(start, bytes(size))
                self.assertEqual((image, w.phase), (before, 'retired'))
            image = bytearray(before)
            w = writer(image, bytearray(RING), 0, RESERVE,
                       [(509, 512), (510, 511), (511, 513), (513, 516)], guard_budget=8)
            self.assertEqual(len(w.guard), 8)
            w.store(509, b'1234567')
            w.seal()
            w.undo()
            self.assertEqual(image, before)

    def test_byte_guard_has_independent_owner_credit(self):
        for writer in (PlannedWriter, MaskedWriter):
            image, ring = bytearray(16384), bytearray(RING)
            with self.assertRaisesRegex(BufferError, "owner guard budget"):
                writer(image, ring, 0, RESERVE, layout(), guard_budget=55)
            self.assertEqual((image, ring), (bytes(len(image)), bytes(RING)))
            w = writer(image, ring, 0, RESERVE, layout(), guard_budget=56)
            self.assertEqual((len(w.guard), w.peak), (56, 9680))


if __name__ == "__main__":
    unittest.main()
