"""D19 private command image and D11 tie order. Sequential handoffs, no DSP timing."""
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from .test_m7_audio_capacity import FULL, queue_size
    from .test_m7_audio_pages import align
    from .test_m7_memory import CAPACITY, MIB, PAGE, numbers, subsystem, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_audio_capacity import FULL, queue_size
    from test_m7_audio_pages import align
    from test_m7_memory import CAPACITY, MIB, PAGE, numbers, subsystem, table


# Byte indices, five u16s, sample low word, and unchanged opcode + args.
ROW = Struct("<BB5HI16s")
CONTEXT = Struct("<8Q")
SOURCE = Struct("<3Q")
HIGH = (1 << 64) - 1


def extent(count, contexts, sources):
    if (type(count) is not int or not 1 <= count <= 65535 or
            any(type(n) is not int or not 1 <= n <= 256 for n in (contexts, sources))):
        raise ValueError("slot or reference count width")
    return (align(count * ROW.size, 128) + 4 * align(count * 2, 128) + 8 * 128
            + align(contexts * CONTEXT.size, 128) + align(sources * SOURCE.size, 128)
            + align((contexts + sources) * 2, 128) + 128)


class Leases:
    """Only the producer touches counts. The reader sees immutable leased values."""
    def __init__(self, size, layout):
        self.layout = layout
        self.data = bytearray(size * layout.size)
        self.refs = memoryview(bytearray(size * 2)).cast("H")

    def offset(self, index):
        if type(index) is not int or not 0 <= index < len(self.refs):
            raise ValueError("invalid lease index")
        return index * self.layout.size

    def read(self, index):
        return self.layout.unpack_from(self.data, self.offset(index))

    def check(self, index, value):
        self.offset(index)
        if self.refs[index] and self.read(index) != value:
            raise ValueError("lease still in use")

    def retain(self, index, value):
        if not self.refs[index]:
            self.layout.pack_into(self.data, self.offset(index), *value)
        self.refs[index] += 1


class Image:
    """Preassigned indices, after reserving class credits. Publish a wave or none.

    The returned index lists and held set are oracle instrumentation standing in
    for the ready, heap and return arrays. Producer reclaims only acquired returns.
    """
    def __init__(self, count, contexts, sources):
        self.size = extent(count, contexts, sources)
        self.rows = bytearray(count * ROW.size)
        self.contexts = Leases(contexts, CONTEXT)
        self.sources = Leases(sources, SOURCE)
        self.free = list(range(count))
        self.held = set()
        self.return_head = 0

    def stage(self, context, source, raw):
        if not self.free or type(raw) is not bytes or len(raw) != FULL.size:
            raise ValueError("slot or command extent")
        if self.return_head + len(self.held) >= HIGH:
            raise ValueError("return cursor exhausted")
        epoch, sample, priority, rank, producer, seq, occ, run, roster, tick, ordinal, \
            handle, generation, permission, payload = FULL.unpack(raw)
        if max(priority, rank, ordinal) > 65535:
            raise ValueError("command outside profile")
        scope = (epoch, producer, run, roster, tick, sample >> 32, seq >> 16, occ >> 16)
        binding = (handle, generation, permission)
        self.contexts.check(context, scope)
        self.sources.check(source, binding)
        slot = self.free.pop()
        ROW.pack_into(self.rows, slot * ROW.size, context, source, priority, rank,
                      seq & 65535, occ & 65535, ordinal, sample & 0xffffffff, payload)
        self.contexts.retain(context, scope)
        self.sources.retain(source, binding)
        self.held.add(slot)
        return slot

    def publish(self, wave):
        ready = []
        try:
            for entry in wave:
                ready.append(self.stage(*entry))
        except Exception:
            for slot in reversed(ready):
                self._release(slot)
            raise
        return ready

    def reclaim(self, slot, cursor):
        """Acquire the next entry from this image's ordered single-writer return ring."""
        if type(cursor) is not int or cursor != self.return_head or cursor >= HIGH:
            raise ValueError("invalid return frontier")
        self._release(slot)
        self.return_head += 1

    def _release(self, slot):
        if type(slot) is not int or slot not in self.held:
            raise ValueError("unowned return")
        c, s = ROW.unpack_from(self.rows, slot * ROW.size)[:2]
        self.contexts.refs[c] -= 1
        self.sources.refs[s] -= 1
        self.held.remove(slot)
        self.free.append(slot)

    def read(self, slot):
        if type(slot) is not int or slot not in self.held:
            raise ValueError("unowned read")
        c, s, priority, rank, seq, occ, ordinal, sample, payload = ROW.unpack_from(
            self.rows, slot * ROW.size)
        epoch, producer, run, roster, tick, high, local, identity = self.contexts.read(c)
        order = (epoch, high << 32 | sample, priority, rank, producer,
                 local << 16 | seq, identity << 16 | occ)
        return order, FULL.pack(*order, run, roster, tick, ordinal, *self.sources.read(s), payload)

    def delivery_key(self, slot):
        """After same-occurrence cancellation. Synthetic opcode 0 releases and 1 starts."""
        order, raw = self.read(slot)
        opcode = raw[-16]
        if opcode not in (0, 1):
            raise ValueError("unclassified command")
        return order[:2] + (opcode,) + order[2:]


def burst(n, contexts, sources):
    # Ten (or six) controls with eight producers, a storm and four reserves.
    # Independent 64-bit handles, interleaved arrivals, arbitrary 16-byte payloads.
    for i in range(n):
        control, ordinal = divmod(i, 384)
        c = control * 8 + ordinal % 8
        if i >= n - 296:
            c = contexts - 1 - min((n - i - 1) // 24, 4)
        s = (sources - 1 - i) % sources
        yield c, s, FULL.pack(HIGH, HIGH - (n - i) % 800, i % 4, i % 257, HIGH - c,
                              HIGH - i, HIGH - i, HIGH - 1, HIGH - 2, HIGH - c // 8,
                              ordinal, HIGH - s, HIGH - 3 * s, s,
                              (i << 110 | i).to_bytes(16, "little"))


class Commands(unittest.TestCase):
    def test_lifecycle_phase_between_time_and_priority(self):
        # At a shared sample a low-priority release precedes a high-priority
        # start. It cannot overtake a start at an earlier sample.
        rows = []
        for index, (sample, priority, opcode) in enumerate((
                (2**32, 0, 1), (2**32, 65535, 0), (2**32-1, 0, 1), (2**32, 5, 0))):
            raw = FULL.pack(1, sample, priority, 0, 1, index, 10+index, 1, 1, 1, index,
                            5, 4, 3, bytes([opcode])+bytes(15))
            rows.append((int(sample < 2**32), 0, raw))
        image = Image(4, 2, 1)
        slots = image.publish(rows)
        self.assertEqual(sorted(slots, key=image.delivery_key),
                         [slots[i] for i in (2, 3, 1, 0)])
        self.assertNotEqual(sorted(slots, key=lambda i: image.read(i)[0]),
                            sorted(slots, key=image.delivery_key))

    def test_byte_and_order_parity_under_hold(self):
        self.assertEqual((ROW.size, CONTEXT.size, SOURCE.size), (32, 64, 24))
        for n, contexts, sources in ((2600, 64, 96), (4136, 128, 192)):
            image = Image(n, contexts, sources)
            rows = list(burst(n, contexts, sources))
            indices = image.publish(rows[:-296])
            indices += image.publish(rows[-296:])
            self.assertEqual(len(image.held), n)
            self.assertRaises(ValueError, image.publish, rows[:1])
            # Full records and sort are the independent oracle within one phase.
            expected = sorted((row[2] for row in rows), key=lambda b: FULL.unpack(b)[:7])
            for cursor, (slot, raw) in enumerate(zip(sorted(indices, key=lambda j: image.read(j)[0]), expected)):
                self.assertEqual(image.read(slot), (FULL.unpack(raw)[:7], raw))
                image.reclaim(slot, cursor)
            self.assertEqual((sum(image.contexts.refs), sum(image.sources.refs)), (0, 0))
            self.assertEqual(len(set(image.free)), n)

    def test_ties_cross_word_boundaries_and_reverse_indices(self):
        image = Image(2, 256, 256)
        for field in range(7):
            left = [65535] * 14
            left[1] = 1 << 32
            left[5] = left[6] = 1 << 16
            right = left.copy()
            left[field] -= 1
            for later in range(field + 1, 7):
                right[later] = 0
            pair = [FULL.pack(*words, bytes(16)) for words in (left, right)]
            a, b = image.publish([(255, 255, pair[0]), (0, 0, pair[1])])
            self.assertLess(image.read(a)[0], image.read(b)[0])
            self.assertEqual([image.read(i)[1] for i in (a, b)], pair)
            image.reclaim(a, 2*field)
            image.reclaim(b, 2*field + 1)

    def test_old_return_cannot_retire_rebound_context(self):
        image = Image(1, 1, 1)
        sample = bytes(FULL.size)
        newer = FULL.pack(*range(14), bytes(16))
        slot, = image.publish([(0, 0, sample)])
        image.reclaim(slot, 0)
        reused, = image.publish([(0, 0, newer)])
        self.assertEqual(reused, slot)
        for wrong in (0, 2, True, 1.0, HIGH):
            self.assertRaises(ValueError, image.reclaim, slot, wrong)
            self.assertEqual(image.read(reused)[1], newer)
            self.assertEqual(image.return_head, 1)
        image.reclaim(reused, 1)
        image.return_head = HIGH - 1
        slot, = image.publish([(0, 0, sample)])
        image.reclaim(slot, HIGH - 1)
        self.assertRaises(ValueError, image.reclaim, slot, HIGH)
        self.assertRaises(ValueError, image.publish, [(0, 0, sample)])
        self.assertFalse(image.held)

    def test_no_early_rebind_or_partial_publish(self):
        image = Image(3, 2, 2)
        original = bytes(FULL.size)
        a, b = image.publish([(0, 0, original)] * 2)
        image.reclaim(a, 0)
        self.assertRaises(ValueError, image.reclaim, a, 1)
        for field in range(14):
            words = [0] * 14
            words[field] = HIGH
            invalid = FULL.pack(*words, bytes(16))
            self.assertRaises(ValueError, image.publish, [(1, 1, original), (0, 0, invalid)])
            self.assertEqual(image.read(b)[1], original)
            self.assertEqual(image.held, {b})
            for leases in (image.sources, image.contexts):
                self.assertEqual(list(leases.refs), [1, 0])
        for bad in (-1, True, 2, 256):
            self.assertRaises(ValueError, image.publish, [(bad, 0, original)])
            self.assertRaises(ValueError, image.publish, [(0, bad, original)])
        self.assertEqual(image.return_head, 1)  # Unwind never consumes a ring entry.
        image.reclaim(b, 1)
        slot, = image.publish([(0, 0, invalid)])
        self.assertEqual(image.read(slot)[1], invalid)
        for args in ((65536, 1, 1), (1, 257, 1), (1, 1, 257)):
            self.assertRaises(ValueError, extent, *args)

    def test_crossing_and_growth(self):
        rows = table(subsystem(19), "Context profile")
        self.assertEqual(len(rows), 2)
        for row, n, c, s in zip(rows, (2600, 4136), (64, 128), (96, 192)):
            full = align(n * FULL.size + 4 * align(n * 4, 128) + 8 * 128)
            prior = align(queue_size(n))
            used = extent(n, c, s)
            self.assertEqual([numbers(v)[0] for v in row],
                             [n, c, s, used, align(used) // PAGE, (full - align(used)) // PAGE])
        self.assertEqual((full, prior, used), (606208, 442368, 180224))
        self.assertEqual(align(extent(n, c + 1, s)), 12 * PAGE)
        self.assertEqual(align(extent(n + 1, c, s)), 12 * PAGE)
        # Replace the original queue once, leaving all unrelated backing charged.
        v4 = table(CAPACITY, "V4 ML textures / other")
        loaded, wrong = (int(numbers(row[1])[0]) - full + used for row in v4[1:])
        self.assertEqual((loaded, wrong - 1638 * MIB), (1517306330, 9454042))
        self.assertEqual(loaded + full, 1517912538)


if __name__ == "__main__":
    unittest.main()
