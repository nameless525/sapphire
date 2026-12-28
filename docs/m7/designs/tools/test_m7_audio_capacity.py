"""D19 private command storage. Logical page counts, no native timing claims."""
from bisect import bisect_left
from pathlib import Path
from struct import Struct
import sys
import unittest

if __package__:
    from .test_m7_audio_lead import CONTROL, ceil_div, mixed_peak
    from .test_m7_audio_pages import align
    from .test_m7_memory import CAPACITY, MIB, PAGE, numbers, table
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_audio_lead import CONTROL, ceil_div, mixed_peak
    from test_m7_audio_pages import align
    from test_m7_memory import CAPACITY, MIB, PAGE, numbers, table


FULL = Struct("<7Q4Q3Q16s")
PRIVATE = Struct("<5B3x9Q16s")
# Audio epoch, priority, stable producer ID, run and roster epoch.
COLUMNS = (0, 2, 4, 7, 8)
LIMIT = 128
HEADER = 128
BOOK = HEADER + len(COLUMNS) * LIMIT * 8


def freeze(domains):
    """Preflight the complete allowed sets before activating this queue generation."""
    if len(domains) != len(COLUMNS):
        raise ValueError("missing domain")
    image = bytearray(BOOK)
    for i, domain in enumerate(domains):
        values = set()
        for value in domain:
            if type(value) is not int or not 0 <= value < 1 << 64:
                raise ValueError("invalid identity")
            values.add(value)
            if len(values) > LIMIT:
                raise ValueError("use full records")
        if not values:
            raise ValueError("empty domain")
        image[i] = len(values)
        # Host-private native unsigned words. Ordinals preserve numeric order.
        words = memoryview(image)[HEADER:].cast("Q")
        for j, value in enumerate(sorted(values)):
            words[i * LIMIT + j] = value
    return bytes(image)


def column(book, i):
    # Check the declared length before slicing. An oversized count would
    # otherwise expose the next identity domain as extra ordinals.
    if (type(book) is not bytes or len(book) != BOOK
            or type(i) is not int or not 0 <= i < len(COLUMNS)
            or not 1 <= book[i] <= LIMIT):
        raise ValueError("invalid frozen column")
    words = memoryview(book)[HEADER:].cast("Q")
    values = words[i * LIMIT:i * LIMIT + book[i]]
    if any(a >= b for a, b in zip(values, values[1:])):
        raise ValueError("unordered frozen column")
    return values


def offset(arena, slot):
    view = memoryview(arena)
    count, tail = divmod(view.nbytes, PRIVATE.size)
    if (not view.c_contiguous or tail or type(slot) is not int
            or not 0 <= slot < count <= 65536):
        raise ValueError("unbacked slot")
    return slot * PRIVATE.size


def store(book, arena, slot, command):
    """Producer only. Resolve every field before writing the private slot."""
    if memoryview(command).nbytes != FULL.size:
        raise ValueError("invalid command width")
    fields = FULL.unpack(command)
    codes = []
    for i, field in enumerate(COLUMNS):
        values = column(book, i)
        index = bisect_left(values, fields[field])
        if index == len(values) or values[index] != fields[field]:
            raise ValueError("outside frozen profile")
        codes.append(index)
    PRIVATE.pack_into(arena, offset(arena, slot), *codes, fields[1], fields[3],
                      fields[5], fields[6], *fields[9:])


def load(book, arena, slot):
    row = PRIVATE.unpack_from(arena, offset(arena, slot))
    identities = []
    for i, code in enumerate(row[:5]):
        values = column(book, i)
        if code >= len(values):
            raise ValueError("unknown command ordinal")
        identities.append(values[code])
    epoch, priority, producer, run, roster = identities
    return FULL.pack(epoch, row[5], priority, row[6], producer, row[7], row[8],
                     run, roster, *row[9:])


def order(arena, slot):
    # Compare the seven fields in D19 order within a lifecycle phase.
    row = PRIVATE.unpack_from(arena, offset(arena, slot))
    if max(row[:5]) >= LIMIT:
        raise ValueError("invalid command ordinal")
    return row[0], row[5], row[1], row[6], row[2], row[7], row[8]


def queue_size(count):
    if type(count) is not int or not 1 <= count <= 65536:
        raise ValueError("index width")
    return BOOK + align(count * PRIVATE.size, 128) + 4 * align(count * 2, 128) + 8 * 128


class AudioCapacityTests(unittest.TestCase):
    def test_held_generation_preserves_every_command_and_sort_key(self):
        high = (1 << 64) - 1
        # Use every ordinal, reversed declarations, tied samples and wide IDs.
        domains = [tuple(high - (j << (i + 32)) for j in range(LIMIT))
                   for i in range(len(COLUMNS))]
        book = freeze(domains)
        self.assertEqual((len(book), FULL.size, PRIVATE.size), (5248, 128, 96))
        for count in (2600, 4136):
            arena = bytearray(count * PRIVATE.size)
            commands = []
            for i in range(count):
                epoch, priority, producer, run, roster = (
                    values[(i * (2 * k + 1) + i // LIMIT) % LIMIT]
                    for k, values in enumerate(domains))
                command = FULL.pack(epoch, 800 + i % 3, priority, high - i % 5, producer,
                                    high - i // 2, i, run, roster, high - i // 384, i % 384,
                                    high - i, i // 24, high - i % 7, i.to_bytes(16, "big"))
                commands.append(command)
                store(book, arena, i, command)
            # Sorting and the full command list are independent test instrumentation.
            expected = sorted(commands, key=lambda b: FULL.unpack(b)[:7])
            actual = sorted(range(count), key=lambda i: order(arena, i))
            self.assertEqual([load(book, arena, i) for i in actual], expected)
            self.assertEqual(len(set(actual)), count)
        # Force ties up to each position, with every later field reversed.
        for decisive in range(7):
            left = [high] * 14
            right = left.copy()
            for field in range(decisive, 7):
                lower = domains[COLUMNS.index(field)][1] if field in COLUMNS else 0
                (left if field == decisive else right)[field] = lower
            for index, fields in enumerate((left, right)):
                store(book, arena, index, FULL.pack(*fields, bytes(16)))
            self.assertLess(order(arena, 0), order(arena, 1))

    def test_unknown_scope_does_not_overwrite_a_slot(self):
        domains = [(0,)] * len(COLUMNS)
        book = freeze(domains)
        original = bytes(FULL.size)
        arena = bytearray(PRIVATE.size)
        store(book, arena, 0, original)
        for slot in (True, -1, 1):
            self.assertRaises(ValueError, store, book, arena, slot, original)
            self.assertRaises(ValueError, load, book, arena, slot)
        for i, field in enumerate(COLUMNS):
            widened = domains.copy()
            widened[i] = range(LIMIT + 1)
            self.assertRaises(ValueError, freeze, widened)
            fields = list(FULL.unpack(original))
            fields[field] = 1 << 63
            self.assertRaises(ValueError, store, book, arena, 0, FULL.pack(*fields))
            self.assertEqual(load(book, arena, 0), original)
        for invalid in (True, -1, 1 << 64):
            self.assertRaises(ValueError, freeze, [(invalid,)] + domains[1:])
        self.assertRaises(ValueError, queue_size, 65537)

    def test_column_limits_and_invalid_commands_preserve_the_held_slot(self):
        book = freeze([(0, 1)] * len(COLUMNS))
        command = FULL.pack(*([1] * 14), bytes(16))
        arena = bytearray(PRIVATE.size)
        store(book, arena, 0, command)
        for invalid in (book[:-8], book + bytes(8), bytearray(book),
                        bytes([LIMIT + 1]) + book[1:], bytes([0]) + book[1:],
                        book[:HEADER] + bytes(16) + book[HEADER + 16:]):
            self.assertRaises(ValueError, store, invalid, arena, 0, bytes(FULL.size))
            self.assertRaises(ValueError, load, invalid, arena, 0)
        for malformed in (command[:-1], command + b"0"):
            self.assertRaises(ValueError, store, book, arena, 0, malformed)
        for invalid in (arena + b"0", memoryview(arena * 2)[::2]):
            self.assertRaises(ValueError, load, book, invalid, 0)
            self.assertRaises(ValueError, store, book, invalid, 0, command)
        self.assertEqual(load(book, arena, 0), command)
        for i in range(len(COLUMNS)):
            damaged = arena.copy()
            damaged[i] = 2
            self.assertRaises(ValueError, load, book, damaged, 0)
            damaged[i] = LIMIT
            self.assertRaises(ValueError, order, damaged, 0)
        # The entire queue must fit u16, even when addressing its first slot.
        oversize = bytearray(65537 * PRIVATE.size)
        self.assertRaises(ValueError, store, book, oversize, 0, command)
        limit = memoryview(oversize)[:-PRIVATE.size]
        store(book, limit, 65535, command)
        self.assertEqual(load(book, limit, 65535), command)

    def test_replace_only_the_mixer_in_the_save_crossing(self):
        primed = ceil_div(mixed_peak(40, jitter=22), CONTROL)
        self.assertEqual(primed, 4)
        for prime, expected in ((0, (2600, 276864, 17, 6)), (primed, (4136, 436608, 27, 10))):
            count = (prime + 4 + 2) * 2 * 192 + 200 + 4 * 24
            baseline = count * FULL.size + 4 * align(4 * count, 128) + 8 * 128
            trial = queue_size(count)
            saved = align(baseline) - align(trial)
            self.assertEqual((count, trial, align(trial) // PAGE, saved // PAGE), expected)
        # Keep the touched input, recovery, projection, decode and callback leases.
        rows = table(CAPACITY, "V4 ML textures / other")
        normal, loaded, wrong = [int(numbers(r[1])[0]) - saved for r in rows]
        self.assertEqual((normal, loaded, wrong), (1288978906, 1517568474, 1727283674))
        self.assertEqual(wrong - 1638 * MIB, 9716186)
        pressure = int(numbers(table(CAPACITY, "ML campaign placement")[3][1])[0])
        self.assertEqual(pressure - saved - (1638 * MIB * 17 // 20), 19094606)
        # An undrained old queue still owns its slots and its immutable tables.
        self.assertEqual(loaded + align(baseline), 1_518_174_682)
        self.assertEqual(loaded + align(trial), 1_518_010_842)


if __name__ == "__main__":
    unittest.main()
