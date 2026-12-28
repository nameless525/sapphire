"""D25/D32/D40 private undo writer. Logical byte bounds, not Python RSS or timing.

One serialized writer owns a split-capable ring reservation and a fenced, stable
registered image. Independent readers already captured their preimages. Other
owner metadata, call-local undo, header/queue credits and native stack must be
prepaid separately. Only fixed-width counters/offsets and a current word are
needed outside the byte workspace. The unbounded reference is test-only.

After range and capacity checks, a slot swap or one stripe conversion is a
non-failing primitive (no callbacks, allocations, cancellation or concurrent
mutation). Abort between primitives, including immediately before publication.
Recovery consumes only this writer's private trusted bytes. This does not model
a torn store, corruption, an untrusted frame decoder or crash persistence.
"""
from array import array
import random
import struct
import unittest


# RING (74,752 B) matches designs/tools/undo/writer.hpp's legacy C++ native control;
# CANONICAL_RING (81,920 B) is the part of the D40 DeltaRingV4 pool inside the 98,304 B NetRollbackRingV3. It holds
# eight full gameplay logs of 10,240 B when no physics delta is stored; the pool has no fixed slot per tick.
# Canonical NetRollbackRingV3 split: 84,992 B undo + 12,288 B transport + 1,024 B host = 98,304 B.
RING, RESERVE = 74752, 10240
CANONICAL_RING = 8 * RESERVE
NET_ROLLBACK_RING_V3 = 98304
UNDO_PARTITION, TRANSPORT_PARTITION, HOST_PARTITION = 84992, 12288, 1024
DIRTY_TRACKER_V3_ML_BYTES, DIRTY_TRACKER_V3_DA_BYTES = 1024, 4096
DIRTY_TRACKER_V3_COARSE_BLOCK = 8192  # 8 KiB coarse save-bitmap granularity covering 8 MiB ML / 32 MiB DA+UC
HEADER, ID_CODE, STRIPE = 16, 6, 512
SLOT = ID_CODE + STRIPE


def reference(before, after):
    """Independent canonical SZV-512 oracle, including omitted zero stripes."""
    entries = []
    for start in range(0, len(before), STRIPE):
        delta = bytes(x ^ y for x, y in zip(before[start:start + STRIPE],
                                            after[start:start + STRIPE])).ljust(STRIPE, b'\0')
        if not any(delta):
            continue
        words = struct.unpack('<128I', delta)
        values = [w for w in words if w]
        byte_map = sum(1 << i for i, b in enumerate(delta) if b).to_bytes(64, 'little')
        word_map = sum(1 << i for i, w in enumerate(words) if w).to_bytes(16, 'little')
        packed = [w.to_bytes((w.bit_length() + 7) // 8, 'little') for w in values]
        codes = sum((len(w) - 1) << (2 * i) for i, w in enumerate(packed))
        modes = [delta, byte_map + bytes(filter(None, delta)),
                 word_map + struct.pack(f'<{len(values)}I', *values),
                 word_map + codes.to_bytes((len(values) + 3) // 4, 'little') + b''.join(packed)]
        mode = min(range(4), key=lambda m: len(modes[m]))
        entries.append(struct.pack('<IH', start // STRIPE, mode << 14 | len(modes[mode]))
                       + modes[mode])
    body = b''.join(entries)
    first = int.from_bytes(body[:4], 'little')
    return struct.pack('<4I', first, len(entries), len(body), len(before)) + body


class Writer:
    def __init__(self, image, ring, start, free, scratch):
        if (type(image) is not bytearray or type(ring) is not bytearray or image is ring
                or any(type(x) is not int for x in (start, free, scratch))
                or not 0 <= start < len(ring) or not RESERVE <= free <= len(ring)
                or scratch not in (64, 512)):
            raise BufferError("lockstep")
        if (len(image) + STRIPE - 1) // STRIPE * SLOT > 0xffffffff:
            raise BufferError("unrepresentable raw extent")
        self.image, self.ring, self.start = image, ring, start
        self.capacity = (RESERVE - HEADER - scratch) // SLOT
        self.work = HEADER + SLOT * self.capacity
        self.peak = self.work + scratch
        self.staged = scratch == STRIPE
        self.count = self.done = 0
        self.end = HEADER
        self.phase = 'open'

    def get(self, pos, width=1):
        assert 0 <= pos and pos + width <= self.peak
        value = 0
        for j in range(width):
            value |= self.ring[(self.start + pos + j) % len(self.ring)] << (8 * j)
        return value

    def put(self, pos, value, width=1):
        assert 0 <= pos and pos + width <= self.peak
        for j in range(width):
            self.ring[(self.start + pos + j) % len(self.ring)] = value & 255
            value >>= 8
        assert value == 0

    def store(self, start, data):
        """Reserve every destination before a bulk store. Linear search needs no directory."""
        if self.phase != 'open':
            raise RuntimeError("closed writer")
        # Reserve bytes, even for multi-byte and multidimensional exporters.
        # Capturing a preimage can itself overwrite a source alias of the ring.
        try:
            if type(data) not in (bytes, bytearray, memoryview):
                raise ValueError("invalid source")
            data = memoryview(data).cast("B")
            # A foreign exporter can itself be a view of the ring. Identity
            # with the wrapper is insufficient proof of separate storage.
            if type(data.obj) not in (bytes, bytearray, array) or data.obj is self.ring:
                raise ValueError("unproven undo source")
        except (TypeError, ValueError) as exc:
            self.undo()
            raise ValueError("invalid undo source") from exc
        if type(start) is not int:
            self.undo()
            raise IndexError("unregistered destination")
        stop = start + len(data)
        if not 0 <= start <= stop <= len(self.image):
            self.undo()
            raise IndexError("unregistered destination")
        if not data:
            return
        self._reserve(start, stop)
        memoryview(self.image)[start:stop] = data

    def _reserve(self, start, stop):
        for key in range(start // STRIPE, (stop - 1) // STRIPE + 1):
            slot = HEADER + SLOT * self.count
            if any(self.get(p, 4) == key for p in range(HEADER, slot, SLOT)):
                continue
            if self.count == self.capacity:
                self.undo()
                raise BufferError("lockstep")
            self.put(slot, key, 4)
            self.put(slot + 4, 0, 2)
            for i in range(STRIPE):
                j = key * STRIPE + i
                self.put(slot + ID_CODE + i, self.image[j] if j < len(self.image) else 0)
            self.count += 1

    def _ordered_slots(self):
        # Selection sort keeps swaps bounded by count - 1. Swap one byte at a time.
        for a in range(HEADER, HEADER + SLOT * self.count, SLOT):
            b = min(range(a, HEADER + SLOT * self.count, SLOT), key=lambda p: self.get(p, 4))
            if a != b:
                for i in range(SLOT):
                    temp = self.get(a + i)
                    self.put(a + i, self.get(b + i))
                    self.put(b + i, temp)
        return range(HEADER, HEADER + SLOT * self.count, SLOT)

    def _xor(self, raw, base, i):
        return self.get(raw + i) ^ (self.image[base + i] if base + i < len(self.image) else 0)

    def _encode(self, slot):
        key = self.get(slot, 4)
        raw, base = slot + ID_CODE, key * STRIPE
        nonzero = words = minimal = 0
        for i in range(0, STRIPE, 4):
            width = 0
            for j in range(4):
                if self._xor(raw, base, i + j):
                    nonzero += 1
                    width = j + 1
            if width:
                words += 1
                minimal += width
        if not nonzero:
            return
        controls = (words + 3) // 4
        sizes = (512, 64 + nonzero, 16 + 4 * words, 16 + controls + minimal)
        mode = min(range(4), key=sizes.__getitem__)
        size = sizes[mode]
        prefix = (0, 64, 16, 16 + controls)[mode]
        for j in range(prefix):
            self.put(self.work + j, 0)
        dest = self.end + ID_CODE
        # Staged path builds one complete payload. Small path packs values
        # *without* prefix into the destination, always behind the read head.
        cursor = self.work + prefix if self.staged else dest
        unit = 1 if mode < 2 else 4
        rank = 0
        for i in range(0, STRIPE, unit):
            value = 0
            for j in range(unit):
                value |= self._xor(raw, base, i + j) << (8 * j)
            if mode and not value:
                continue
            width = unit
            if mode:
                bit = i // unit
                p = self.work + bit // 8
                self.put(p, self.get(p) | (1 << (bit % 8)))
                if mode == 3:
                    width = (value.bit_length() + 7) // 8
                    p = self.work + 16 + rank // 4
                    self.put(p, self.get(p) | ((width - 1) << (2 * (rank % 4))))
                rank += 1
            assert self.staged or cursor + width <= raw + i + unit
            self.put(cursor, value, width)
            cursor += width
        assert cursor == (self.work + size if self.staged else dest + size - prefix)
        assert dest + size <= slot + SLOT
        if not self.staged and prefix:
            for j in reversed(range(size - prefix)):
                self.put(dest + prefix + j, self.get(dest + j))
        for j in range(size if self.staged else prefix):
            self.put(dest + j, self.get(self.work + j))
        self.put(self.end, key, 4)
        self.put(self.end + 4, mode << 14 | size, 2)
        self.end = dest + size

    def seal(self, fail_after=None):
        if self.phase != 'open':
            raise RuntimeError("closed writer")
        changed = 0
        for slot in self._ordered_slots():
            if self.done == fail_after:
                self.undo()
                raise BufferError("cancelled")
            previous = self.end
            self._encode(slot)
            changed += self.end != previous
            self.done += 1
        self.put(0, self.get(HEADER, 4) if changed else 0, 4)
        self.put(4, changed, 4)
        self.put(8, self.end - HEADER, 4)
        self.put(12, len(self.image), 4)
        if self.done == fail_after:
            self.undo()
            raise BufferError("publication denied")
        self.phase = 'sealed'
        return self.end  # only the compact prefix stays pinned

    def undo(self):
        """XOR the completed prefix, copy the untouched raw suffix. Ignore the gap."""
        if self.phase == 'retired':
            raise RuntimeError("undo consumed")
        pos = HEADER
        while pos < self.end:
            base = STRIPE * self.get(pos, 4)
            code = self.get(pos + 4, 2)
            mode = code >> 14
            mask = pos + ID_CODE
            pos = mask + (code & 0x3fff)
            unit = 1 if mode < 2 else 4
            cursor = mask + (0, 64, 16, 16)[mode]
            if mode == 3:
                words = sum(bin(self.get(mask + i)).count("1") for i in range(16))
                cursor += (words + 3) // 4
            rank = 0
            if mode == 0:
                for j in range(min(STRIPE, len(self.image) - base)):
                    self.image[base + j] ^= self.get(cursor + j)
                cursor += STRIPE
            else:
                for group in range(STRIPE // (8 * unit)):
                    bits = self.get(mask + group)
                    while bits:
                        bit = (bits & -bits).bit_length() - 1
                        bits &= bits - 1
                        width = unit
                        if mode == 3:
                            if rank % 4 == 0:
                                control = self.get(mask + 16 + rank // 4)
                            width = 1 + ((control >> (2 * (rank % 4))) & 3)
                        at = base + (group * 8 + bit) * unit
                        for j in range(min(width, len(self.image) - at)):
                            self.image[at + j] ^= self.get(cursor + j)
                        cursor += width
                        rank += 1
            assert cursor == pos
        self._restore_raw()
        self.phase = 'retired'

    def _restore_raw(self):
        for i in range(self.done, self.count):
            slot = HEADER + i * SLOT
            base = STRIPE * self.get(slot, 4)
            for j in range(min(STRIPE, len(self.image) - base)):
                self.image[base + j] = self.get(slot + ID_CODE + j)


class DirtyWriterTests(unittest.TestCase):
    def test_nested_exporter_cannot_read_the_ring_during_capture(self):
        from ctypes import c_ubyte
        for scratch in (64, 512):
            ring = bytearray(RING)
            image = bytearray(2 * STRIPE)
            writer = Writer(image, ring, 0, RESERVE, scratch)
            writer.store(0, b'X')
            view = memoryview((c_ubyte * 4).from_buffer(ring, HEADER + SLOT))
            self.assertIsNot(view.obj, ring)
            with self.assertRaisesRegex(ValueError, "invalid undo source"):
                writer.store(STRIPE, view)
            self.assertEqual(image, bytes(2 * STRIPE))
            self.assertEqual(writer.phase, 'retired')

    def test_sparse_undo_reads_each_bitmap_byte_once_per_pass(self):
        class Visits(Writer):
            reads = 0

            def get(self, pos, width=1):
                self.reads += width
                return super().get(pos, width)

        for mode, payload, old, new in (
                (1, b'\0\0\0\x80' * 128, 512 + 128, 64 + 128),
                (2, b'\xff' * 16, 128 + 16, 16 + 16),
                (3, b'\1', 16 + 128 + 1 + 1, 16 + 16 + 1 + 1)):
            image, ring = bytearray(STRIPE), bytearray(RING)
            writer = Visits(image, ring, RING - 25, RESERVE, 64)
            writer.store(0, payload)
            size = writer.seal()
            expected = reference(bytes(STRIPE), image)
            self.assertEqual(ring[-25:] + ring[:size-25], expected)
            self.assertEqual(expected[HEADER+5] >> 6, mode)
            writer.reads = 0
            writer.undo()
            self.assertEqual(image, bytes(STRIPE))
            self.assertEqual(writer.reads, ID_CODE + new)
            self.assertLess(writer.reads, ID_CODE + old)

    def test_typed_bulk_reserves_bytes_before_crossing_a_stripe(self):
        before = bytes(2 * STRIPE)
        raw = memoryview(b'abcd').cast('I')
        for scratch in (64, 512):
            image = bytearray(before)
            writer = Writer(image, bytearray(RING), RING - 1, RESERVE, scratch)
            writer.store(STRIPE - 1, raw)
            self.assertEqual((len(image), writer.count), (len(before), 2))
            self.assertEqual(image[STRIPE - 1:STRIPE + 3], b'abcd')
            writer.seal()
            writer.undo()
            self.assertEqual(image, before)
            ring = bytearray(RING)
            for offset, source in ((len(image) - 1, raw), (False, raw), (1, raw.cast('B')[::2]),
                                   (0, memoryview(ring)[:1]), (0, [1])):
                writer = Writer(image, ring, 0, RESERVE, scratch)
                writer.store(0, b'x')
                with self.assertRaises((ValueError, IndexError)):
                    writer.store(offset, source)
                self.assertEqual(image, before)
                self.assertEqual(writer.phase, 'retired')

    def test_reject_invalid_reservation_before_capture(self):
        ring = bytearray(RING)
        for start, free, scratch in ((-1, RESERVE, 64), (RING, RESERVE, 64), (False, RESERVE, 64),
                                     (0, float('inf'), 64), (0, RESERVE, 64.0)):
            with self.assertRaises(BufferError):
                Writer(bytearray(1), ring, start, free, scratch)
        with self.assertRaises(BufferError):
            Writer(ring, ring, 0, RESERVE, 64)

    def test_peak_and_split_wrap(self):
        self.assertEqual((RESERVE - HEADER) // (STRIPE + SLOT), 9)
        self.assertEqual(HEADER + 10 * (STRIPE + SLOT), 10316)
        self.assertEqual(HEADER + 19 * SLOT + STRIPE, 10370)
        for scratch, cap, peak in ((512, 18, 9852), (64, 19, 9922)):
            before = bytes([0x71]) * (STRIPE * (cap + 1))
            for free in (RING - 65862, RESERVE - 1):
                with self.assertRaises(BufferError):
                    Writer(bytearray(before), bytearray(RING), 0, free, scratch)
            # Split the header, ID, code, literal, and reservation tail.
            for tail in (1, 18, 21, 277, peak - scratch + 1):
                ring = bytearray([0xCC]) * RING
                image = bytearray(before)
                writer = Writer(image, ring, RING - tail, RESERVE, scratch)
                self.assertEqual((writer.capacity, writer.peak), (cap, peak))
                writer.store(0, bytes(STRIPE * cap))
                used = writer.seal()
                self.assertEqual(used, HEADER + SLOT * cap)
                self.assertEqual((ring[-tail:] + ring[:peak-tail])[:used],
                                 reference(before, image))
                self.assertEqual(ring[peak-tail:-tail], bytes([0xCC]) * (RING - peak))
                # Return and overwrite unused credit immediately.
                for p in range(used, RESERVE):
                    ring[(p - tail) % RING] = 0xFD
                writer.undo()
                self.assertEqual(image, before)

    def test_repeated_and_excess_bulk(self):
        for scratch in (512, 64):
            before = random.Random(32).randbytes(21 * STRIPE)
            image = bytearray(before)
            writer = Writer(image, bytearray(RING), RING - 77, RESERVE, scratch)
            for i in reversed(range(writer.capacity - 1)):
                writer.store(i * STRIPE, b'A')
                writer.store(i * STRIPE, b'B')
            self.assertEqual(writer.count, writer.capacity - 1)
            # Last available slot followed by a new stripe, all or nothing.
            with self.assertRaises(BufferError):
                writer.store(writer.capacity * STRIPE - 1, b'ab')
            with self.assertRaises(RuntimeError):
                writer.seal()
            self.assertEqual(image, before)

    def test_split_bitmap_and_discard(self):
        for scratch in (512, 64):
            image = bytearray(STRIPE)
            ring = bytearray(RING)
            work = HEADER + ((RESERVE - HEADER - scratch) // SLOT) * SLOT
            writer = Writer(image, ring, RING - work - 37, RESERVE, scratch)
            writer.store(0, b'\0\0\0\x80' * 128)
            used = writer.seal()
            self.assertEqual(ring[-work-37:-work-37+used], reference(bytes(STRIPE), image))
            with self.assertRaises(RuntimeError):
                writer.store(0, b'a')
            writer.undo()
            with self.assertRaises(RuntimeError):
                writer.undo()
            self.assertEqual(image, bytes(STRIPE))

    def test_mixed_modes_recovery_at_every_cut(self):
        # Exercise overlap after a one-byte shrink, then a wide gap.
        stripes = [b'\xff' * 512, b'\0\xff\xff\xff' * 65 + b'\xff' * 252, b'\xff' * 512,
                   bytes(512), b'\0\0\0\x80' * 128, b'\xff' * 16 + bytes(496),
                   b'\1\0\0\0' * 128, b'\xff' * 496 + bytes(16),
                   b'\xff' * 15 + b'\0' + bytes(496), b'\1']
        delta = b''.join(stripes)
        before = random.Random(40).randbytes(len(delta))
        after = bytes(a ^ b for a, b in zip(before, delta))
        expected = reference(before, after)
        modes = []
        p = HEADER
        while p < len(expected):
            key, code = struct.unpack_from('<IH', expected, p)
            modes.append((key, code >> 14))
            p += ID_CODE + (code & 0x3fff)
        self.assertEqual(modes, [(0, 0), (1, 1), (2, 0), (4, 1), (5, 2),
                                 (6, 3), (7, 0), (8, 2), (9, 3)])
        for scratch in (512, 64):
            for cut in [None, *range(len(stripes) + 1)]:
                ring = bytearray(RING)
                image = bytearray(before)
                writer = Writer(image, ring, RING - 1234, RESERVE, scratch)
                for start in reversed(range(0, len(image), STRIPE)):
                    writer.store(start, b'a')
                    writer.store(start, after[start:start + STRIPE])
                self.assertEqual(image, after)
                if cut is None:
                    used = writer.seal()
                    self.assertEqual((ring[-1234:] + ring[:used-1234]), expected)
                    writer.undo()
                else:
                    with self.assertRaises(BufferError):
                        writer.seal(cut)
                    self.assertEqual(writer.done, cut)
                self.assertEqual(image, before)

    def test_differential(self):
        rng = random.Random(25)
        for scratch in (512, 64):
            for size in (0, 1, 512, 1991, 18 * 512):
                before = rng.randbytes(size)
                image = bytearray(before)
                ring = bytearray(RING)
                writer = Writer(image, ring, 0, RESERVE, scratch)
                for start in range(0, size, STRIPE):
                    last = min(start + STRIPE, size)
                    writer.store(start, b'x')
                    writer.store(start, before[start:last])
                if size <= STRIPE:
                    self.assertEqual(writer.count, int(size > 0))
                else:
                    for start in range(STRIPE, size, STRIPE):
                        density = rng.random()
                        end = min(start + STRIPE, size)
                        writer.store(start, bytes(rng.randrange(256) if rng.random() < density
                                                  else before[i] for i in range(start, end)))
                used = writer.seal()
                self.assertEqual(ring[:used], reference(before, image))
                writer.undo()
                self.assertEqual(image, before)

    def test_da_full_guest_coverage(self):
        # Isolate the old stress subtotal before charging D35. No contacts
        # or metadata here. The second control adds only the counter floor.
        bits = 4096 * 8
        per_guest = 65536 // STRIPE
        maps = 32 * (64 + 24 * 64) // STRIPE
        counters = 32 * 64 * 8 // STRIPE
        self.assertEqual((maps, counters), (100, 32))
        for extra, old in ((0, 60), (136, 26)):
            base = (427 + 348 + 13 + extra) * (16384 // STRIPE)
            # The canonical 348-page Pool 5 is over by one page at the old
            # subtotal. One page less uses every bit before the host maps.
            self.assertEqual(base + old * per_guest, bits + per_guest)
            for charge, whole, shortage in ((maps, 2, 228), (maps + counters, 3, 260)):
                remaining = bits - base - charge
                self.assertEqual(remaining // per_guest, old - whole)
                self.assertEqual(old * per_guest - remaining, shortage)
                # First 24 stripes per guest less one partially persistent board.
                self.assertEqual((old + 1) * per_guest - 3 * 23 - remaining, charge + 187)

    def test_rebalanced_delta_ring_v4_partition(self):
        # Canonical D40 NetRollbackRingV3 (98,304 B): Undo 84,992 (8x128 hdr + 81,920 DeltaRingV4
        # + 2,048 taint block) + Transport 12,288 + Host 1,024 = 98,304 B exact.
        self.assertEqual((UNDO_PARTITION, TRANSPORT_PARTITION, HOST_PARTITION), (84992, 12288, 1024))
        self.assertEqual(UNDO_PARTITION + TRANSPORT_PARTITION + HOST_PARTITION, NET_ROLLBACK_RING_V3)
        self.assertEqual(UNDO_PARTITION - 8 * 128 - 2048, CANONICAL_RING)
        self.assertEqual(CANONICAL_RING, 81920)
        self.assertEqual(CANONICAL_RING % RESERVE, 0)
        # DirtyStripeTrackerV3 fits inside exact 1,024 B ML / 4,096 B DA while covering
        # <= 8 MiB ML / <= 32 MiB DA+UC (up to 512 B stripe 65,535) via 8 KiB coarse save bitmap.
        for budget, coarse_bytes, max_mib in (
            (DIRTY_TRACKER_V3_ML_BYTES, 128, 8),
            (DIRTY_TRACKER_V3_DA_BYTES, 512, 32),
        ):
            coarse_bits = coarse_bytes * 8
            self.assertEqual(coarse_bits * DIRTY_TRACKER_V3_COARSE_BLOCK, max_mib * 1024 * 1024)
            # Remainder funds exact 512 B L1/L0 rollback dirty tracking without growing Pool 5 Slice 18.
            self.assertGreater(budget - coarse_bytes, 0)
        # Without physics deltas, eight full gameplay logs of 10,240 B fit the in-ring part. With deltas, the pool
        # may hold fewer than eight ticks.
        ring = bytearray(CANONICAL_RING)
        before = bytes([0x3A]) * (19 * STRIPE)
        image = bytearray(before)
        writers = []
        free = CANONICAL_RING
        cursor = 0
        for tick in range(8):
            w = Writer(image, ring, cursor, free, 64)
            w.store(0, bytes([(tick + 1) & 255]) * (19 * STRIPE))
            used = w.seal()
            self.assertLessEqual(used, RESERVE)
            cursor = (cursor + RESERVE) % CANONICAL_RING
            free -= RESERVE
            writers.append(w)
        self.assertEqual((cursor, free), (0, 0))
        for w in reversed(writers):
            w.undo()
        self.assertEqual(image, before)


if __name__ == '__main__':
    unittest.main()
