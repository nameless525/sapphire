"""D19 immutable name directory for a validated, resolved Stage generation."""
from random import Random
from struct import Struct
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_cues_dense as dense
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_cues_dense as dense


MISSING = dense.cue.MISSING
# Native, host-private name and source row ordinals: {no side, Ours, Theirs} by
# {Light, Medium, Heavy, no weight}. The columns are those of cue.Routes.
RECORD = Struct("=Q12H")
U64 = (1 << 64) - 1
MULTIPLIER = 0x9e3779b97f4a7c15
BOUND = 8


def home(name, shift):
    return ((name * MULTIPLIER) & U64) >> shift


class Directory:
    """First source name in record zero. No deletion, eviction or partial publication."""
    __slots__ = ("generation", "slots", "names", "ordinals", "shift")

    def __init__(self, generation, rows, credit):
        if (generation is None or type(rows) is not tuple or len(rows) > MISSING
                or type(credit) is not int or credit < 0):
            raise ValueError("invalid cue profile")
        size = 1 << (2 * len(rows) - 1).bit_length() if rows else 0
        if 2 * size > credit:
            raise BufferError("unfunded directory")
        shift = 64 - (size.bit_length() - 1) if size else 0
        slots = memoryview(bytearray(b"\xff\xff" * size)).cast("H")
        data = bytearray()
        for ordinal, row in enumerate(rows):
            name, col = dense.cue._row(row)
            if name == rows[0][0]:
                record = 0
            else:
                slot = home(name, shift)
                for _ in range(BOUND):
                    record = slots[slot]
                    if record == MISSING:
                        record = len(data) // RECORD.size
                        slots[slot] = record
                        break
                    if RECORD.unpack_from(data, record * RECORD.size)[0] == name:
                        break
                    slot = (slot + 1) & (size - 1)
                else:
                    raise BufferError("use the sorted or scan profile")
            offset = record * RECORD.size
            if offset == len(data):
                if 2 * size + offset + RECORD.size > credit:
                    raise BufferError("unfunded record")
                data.extend(RECORD.pack(name, *([MISSING] * dense.cue.SELECTORS)))
            _, *selectors = RECORD.unpack_from(data, offset)
            if selectors[col] != MISSING:
                raise ValueError("duplicate selector")
            selectors[col] = ordinal
            RECORD.pack_into(data, offset, name, *selectors)

        # Wait for all exact rows before expanding the fallbacks.
        for offset in range(0, len(data), RECORD.size):
            name, *selectors = RECORD.unpack_from(data, offset)
            dense.cue.fill_selectors(selectors, MISSING)
            RECORD.pack_into(data, offset, name, *selectors)
        image = memoryview(bytes(data))
        self.slots = memoryview(bytes(slots)).cast("H")
        self.names, self.ordinals = image.cast("Q"), image.cast("H")
        self.generation, self.shift = generation, shift

    @property
    def size(self):
        return self.names.nbytes + self.slots.nbytes

    def find(self, generation, name, weight, side=None, reads=None):
        """Called after receipt validation. Optional instrumentation counts slot loads."""
        if generation is not self.generation:
            raise ValueError("stale directory")
        if not self.names:
            return None, 0
        probes = 1
        record = 0
        if self.names[0] != name:
            slot = home(name, self.shift)
            for _ in range(BOUND):
                if reads is not None:
                    reads[0] += 1
                record = self.slots[slot]
                if record == MISSING:
                    return None, probes
                probes += 1
                if self.names[4 * record] == name:
                    break
                slot = (slot + 1) & (len(self.slots) - 1)
            else:
                # Every insertion succeeded in this same bounded window.
                return None, probes
        ordinal = self.ordinals[16 * record + 4 + dense.cue.column(weight, side)]
        return (None if ordinal == MISSING else ordinal), probes


def mixes():
    distinct, first, tiny = dense.workloads()
    yield distinct
    yield first
    yield tiny
    _, rows, hot = first
    events = distinct[2]
    yield "alternating", rows, [e if i % 2 else hot[i] for i, e in enumerate(events)]
    rng = Random(19)
    yield "missing", rows, [(a, rng.randrange(1 << 64), l, m, h) for a, _, l, m, h in events]
    yield "late", rows, [events[-2]] * len(events)
    yield "empty", (), []


def evaluate(rows, events):
    generation = object()
    table = Directory(generation, rows, 2**21)
    reads = [0]
    methods = (*dense.choices(rows), lambda n, w, s: table.find(generation, n, w, s, reads))
    result = [dense.route(events, dense.KEY, fn) for fn in methods]
    if any(out != result[0][0] for out, _ in result[1:]):
        raise AssertionError("changed dispatch")
    return tuple(n for _, n in result), reads[0], table.size


def measure(rows, events):
    """Per-page process CPU, including validation, decode and ordered collection."""
    from statistics import median
    from time import process_time_ns
    key = dense.KEY
    page = bytes(dense.cue._encode(events, key)[0])
    generation = object()
    directory = Directory(generation, rows, 2**21)
    def read(lookup):
        return dense.route(dense.cue._read(page, key, len(events)), key, lookup)
    def build():
        return Directory(generation, rows, directory.size)
    def cold():
        table = build()
        return read(lambda n, w, s: table.find(generation, n, w, s))
    _, scan, sorted_lookup = dense.choices(rows)
    methods = (lambda: read(scan), lambda: read(sorted_lookup),
               lambda: read(lambda n, w, s: directory.find(generation, n, w, s)), build, cold)
    times = [[] for _ in methods]
    for trial in range(-1, 9):
        for i in range(len(methods)):
            j = (i + trial) % len(methods)
            start = process_time_ns()
            for _ in range(40):
                methods[j]()
            if trial >= 0:
                times[j].append((process_time_ns() - start) / 40)
    return [round(median(t)) for t in times]


class DirectoryTests(unittest.TestCase):
    def test_default_generation_change(self):
        # Synthetic routing only. The supplemental landing carries the hit
        # unchanged and must retain its own occurrence and generic selector.
        actor, _, local, move, hit = dense.fixture(1)[1][0]
        events = [(actor, dense.ULTIMATE_CUTIN, local, move, None),
                  (actor, dense.HIT_LANDED, local, move, hit),
                  (actor, dense.ULTIMATE_LAND, local, move, hit)]
        old, new, line77 = object(), object(), object()
        generations = []
        for gen, rows, size in ((old, dense.ROWS_185B06B4, 1344), (new, dense.ROWS_4AEE1AAE, 1376),
                                (line77, dense.ROWS_08A72450, 1376)):
            index = dense.cue.Routes(gen, rows, size)
            directory = Directory(gen, rows, size + 256)
            self.assertEqual((len(index.data), directory.size), (size, size + 256))
            self.assertRaises(BufferError, dense.cue.Routes, gen, rows, size - 1)
            self.assertRaises(BufferError, Directory, gen, rows, size + 255)
            generations.append((gen, rows, index, directory))

        # The held old generation must still route its original cut-in.
        for gen, rows, index, directory in generations:
            expected = {old: [43, 0, None], new: [44, 0, 43], line77: [51, 0, 50]}[gen]
            for table in (index, directory):
                self.assertRaises(ValueError, table.find, new if gen is old else old,
                                  dense.ULTIMATE_CUTIN, None)
            for lookup in (lambda n, w, s=None: dense.direct(rows, n, w, s),
                           lambda n, w, s=None: dense.cue.find_once(rows, n, w, s),
                           lambda n, w, s=None: index.find(gen, n, w, s),
                           lambda n, w, s=None: directory.find(gen, n, w, s)):
                routed, _ = dense.route(events, dense.KEY, lookup)
                self.assertEqual(routed, [((*dense.KEY[:3], i), expected[i], event)
                                          for i, event in enumerate(events)])
                # The same Heavy hit on the player takes the side row of the line 77 table.
                ours = dense.route(events[1:2], dense.KEY, lambda n, _, s: lookup(n, 2, s), lambda _: dense.OURS)
                self.assertEqual(ours[0][0][1], 5 if gen is line77 else 2)
                for name, _, _ in dense.ROWS_4AEE1AAE:
                    for weight in (None, 0, 1, 2):
                        for side in (None, dense.OURS, dense.THEIRS):
                            self.assertEqual(lookup(name, weight, side)[0],
                                             dense.direct(rows, name, weight, side)[0])

    def test_diverse_and_repeated_cues(self):
        stats = {name: evaluate(rows, events) for name, rows, events in mixes()}
        self.assertEqual(stats["distinct"], ((51296, 34848, 1225, 319), 191, 5120))
        self.assertEqual(stats["early"], ((192, 192, 1536, 192), 0, 5120))
        self.assertEqual(stats["tiny"], ((2, 1, 1, 1), 0, 36))
        self.assertEqual(stats["empty"], ((0, 0, 0, 0), 0, 0))
        self.assertEqual(stats["alternating"][0][-1], 256)
        self.assertEqual(stats["missing"][0][-1], 246)
        self.assertEqual(stats["late"][0][-1], 384)

    def test_first_row_generic_later_exact_and_absent_weights(self):
        gen = object()
        rng = Random(71)
        for n in (0, 1, 2, 8, 42, 128):
            names = [0, U64] + [rng.getrandbits(64) for _ in range(n)]
            rows = [(name, weight, side) for name in names[:n] for weight in (None, 0, 1, 2)
                    for side in (None, dense.OURS, dense.THEIRS) if rng.getrandbits(1)]
            for _ in range(8):
                rng.shuffle(rows)
                table = Directory(gen, tuple(rows), 32768)
                for name in names:
                    for weight in (0, 1, 2, None):
                        for side in (None, dense.OURS, dense.THEIRS):
                            ordinal, probes = table.find(gen, name, weight, side)
                            self.assertEqual(ordinal, dense.direct(rows, name, weight, side)[0])
                            self.assertLessEqual(probes, 1 + BOUND)
                            if rows and rows[0][0] == name:
                                self.assertEqual(probes, 1)

    def test_wraparound_last_probe_and_collision_fallback(self):
        # Nine names share the last directory slot. Every compared key is distinct.
        inv = pow(MULTIPLIER, -1, U64 + 1)
        names = [((U64 - i) * inv) & U64 for i in range(9)]
        rows = ((0, None, None),) + tuple((n, 1, None) for n in names)
        gen = object()
        table = Directory(gen, rows[:-1], 1024)
        self.assertEqual(table.find(gen, names[7], 1), (8, 9))
        self.assertEqual(table.find(gen, names[8], 1), (None, 9))
        self.assertRaises(BufferError, Directory, gen, rows, 1024)
        # An overfull proposal can still be a valid table for the original codec.
        self.assertEqual(dense.cue.Routes(gen, rows).find(gen, names[8], 1)[0], 9)

    def test_generic_must_wait_for_later_exact_even_for_first_name(self):
        gen = object()
        rows = ((7, None, None), (2, 2, None), (7, 1, None), (7, 0, None), (0, None, None))
        table = Directory(gen, rows, 128)
        for name, expected in ((7, [3, 2, 0, 0]), (2, [None, None, 1, None]),
                               (0, [4]*4), (1, [None]*4)):
            self.assertEqual([table.find(gen, name, w)[0] for w in (0, 1, 2, None)], expected)
        self.assertEqual(Directory(gen, (), 0).find(gen, 0, None), (None, 0))

    def test_held_reader_rebuild_and_corrected_delivery(self):
        rows, events = dense.fixture()
        old, new = object(), object()
        table = Directory(old, rows, 5120)
        self.assertRaises(BufferError, Directory, new, rows, 5119)
        self.assertRaises(ValueError, Directory, new, rows + rows[:1], 8192)
        newer = Directory(new, rows[::-1], 5120)
        for t, gen in ((table, new), (newer, old)):
            self.assertRaises(ValueError, t.find, gen, rows[0][0], 0)
        pump = dense.Pump()
        held = dense.prepare(1, events + events[:3])
        pump.replace(1, held)
        proof = pump.waiting.copy()
        pump.replace(1, dense.prepare(1, events[::-1] + events[:3]))
        def stale(*args):
            self.fail("lookup before validation and reservation")
        pump.release(1, proof, stale, 195)
        pump.release(1, pump.waiting.copy(), stale, 194)
        self.assertEqual(pump.cursor, 0)
        pump.release(1, pump.waiting.copy(), lambda n, w, s: newer.find(new, n, w, s), 195)
        self.assertEqual(pump.delivered, dense.route(events[::-1] + events[:3], dense.KEY,
                                                   dense.choices(rows[::-1])[0])[0])
        self.assertEqual(table.find(old, rows[0][0], 0)[0], 128)

    def test_malformed_selectors_and_ordinal_ceiling(self):
        gen = object()
        for bad in (((True, 0, None),), ((1, False, None),), ((0, 3, None),), ((U64 + 1, None, None),),
                    ((0, None, None),)*2, ((0, None, None), (1, 2, None), (1, 2, None)), ([1, 0, None],),
                    ((1, 0),), ((1, 0, 0),), ((1, 0, 3),), ((1, 2, dense.OURS),)*2):
            self.assertRaises(ValueError, Directory, gen, bad, 256)
        rows = tuple((i, None, None) for i in range(MISSING))
        table = Directory(gen, rows, 2**22)
        self.assertEqual(table.find(gen, MISSING-1, 2)[0], MISSING-1)
        self.assertRaises(ValueError, Directory, gen, rows + ((MISSING, None, None),), 2**22)


if __name__ == "__main__":
    if sys.argv[1:] in (["--counts"], ["--measure"]):
        print("M6 / scan / sorted / directory probes, slot reads, directory plus records in bytes")
        if "--measure" in sys.argv:
            print("ns per page (scan, sorted, directory, directory build alone, build and read)")
        for label, rows, events in mixes():
            print(label, evaluate(rows, events))
            if "--measure" in sys.argv:
                print(measure(rows, events))
    else:
        unittest.main()
