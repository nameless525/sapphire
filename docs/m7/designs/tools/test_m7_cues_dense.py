"""M6-shaped cue dispatch and M7 corrected release. Run with --measure for host timings."""
from pathlib import Path
from random import Random
from statistics import median
import sys
from timeit import repeat
import unittest

if __package__:
    from .experiments import simulation as cue
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import simulation as cue


# Selectors in crates/sapphire_cues/default_cues.ron source order, as (name,
# weight, side). Name::new is XXH3-64 of the UTF-8 spelling without a newline
# (xxhsum -H3). Only hit_landed has weights. CueMarks added ultimate_land before
# ultimate_cutin. Line 77 added seven rows for the player's side (M6 W27): one for
# each hit_landed weight, then hit_heavy, hit_spin, poise_broken and defeated.
OURS, THEIRS = cue.OURS, cue.THEIRS
HIT_LANDED, ULTIMATE_LAND, ULTIMATE_CUTIN = 0x7932b1b261ec832f, 0xce4e0c67fd46ce7a, 0xfb198dab37952a51
ROWS_185B06B4 = tuple((HIT_LANDED, w, None) for w in range(3)) + tuple((name, None, None) for name in (
    0xdc3f839f94e4f2cb, 0x1c1a337b5813dea6, 0xf6f1f5555f5536dd, 0xc45dcb8ee1d5b485,
    0xa03caca6aa2e76ca, 0xb02d713b362feb7a, 0x8552016663731129, 0x828a75851bc28d76,
    0x408e467d656b025b, 0xabecccee03d1626a, 0xfbdfa7e42b86fd53, 0xe0bd2a10d29e99fd,
    0x5190e5c98c50fd3d, 0x5df889be2e8a74b0, 0xc05f69b187f09c22, 0x00e8d1dc916eae6c,
    0xc67b86af2fc4e677, 0x891cdbb6072e8e26, 0x6d6cbba71a6bac25, 0xfcfa1e1bd5a0c3dd,
    0xdf15ea437a5c4132, 0xb55b13b90d5bcfc9, 0x3287fa03bd6c2959, 0x00e5c56fa0619452,
    0xa6e26f19e714c977, 0x23bcd1916dfdf752, 0x8844eab2a68cf7e3, 0x4d3b88657ca4614b,
    0xfc8309b518f22a7e, 0xdf434f9b00f30e85, 0xad89c33f01646d95, 0xe0559cbcca59e1ec,
    0x976d49bbeabc3328, 0xff7ade1d9bdab2a5, 0x9307cc0db5630487, 0x0179c8214842948a,
    0x8212e761f094ce74, 0xd3e7fe659d79f28f, 0xa952eefebb11ae72, 0x286d7d3b5744c2d7,
    ULTIMATE_CUTIN,
))
ROWS_4AEE1AAE = ROWS_185B06B4[:-1] + ((ULTIMATE_LAND, None, None), (ULTIMATE_CUTIN, None, None))
ROWS_08A72450 = (ROWS_4AEE1AAE[:3] + tuple((HIT_LANDED, w, OURS) for w in range(3))
                 + tuple((name, None, side) for name, _, _ in ROWS_4AEE1AAE[3:7] for side in (None, OURS))
                 + ROWS_4AEE1AAE[7:])


def direct(rows, name, weight, side=None):
    """Replay the order of M6 find_row, one scan for each selector: side and weight,
    then side, then weight, then neither. A side row wins over a weight row."""
    probes = 0
    for wanted in dict.fromkeys(((weight, side), (None, side), (weight, None), (None, None))):
        for i, (candidate, *selector) in enumerate(rows):
            probes += 1
            if candidate == name and tuple(selector) == wanted:
                return i, probes
    return None, probes


def selection(event, side_of):
    """Weight of the hit and side of the subject. The subject of a hit is its target."""
    hit = event[-1]
    if hit is None:
        return None, side_of(event[0])
    fields = cue.HIT.unpack(hit[1])
    return fields[-1], side_of(fields[0])


def no_side(_):
    return None


def route(events, key, lookup, side_of=no_side):
    """Occurrence stream includes unmatched entries. Preserve the exact event."""
    out, probes = [], 0
    for sequence, event in enumerate(events, key[3]):
        ordinal, cost = lookup(event[1], *selection(event, side_of))
        out.append(((*key[:3], sequence), ordinal, event))
        probes += cost
    return out, probes


def route_interned(events, key, interned, generation, side_of=no_side):
    """Runtime dispatch via cook-time interned u16 CueId -> direct LUT (0 probes)."""
    out, probes = [], 0
    for sequence, event in enumerate(events, key[3]):
        cue_id = interned.intern(event[1])
        ordinal, cost = interned.resolve(generation, cue_id, *selection(event, side_of))
        out.append(((*key[:3], sequence), ordinal, event))
        probes += cost
    return out, probes


def world_fixture(n=192):
    """World-space cue fixture with valid 64-bit tick-local clocks and IEEE-754 f32 hit fields."""
    rng = Random(63)
    events = cue._world_events(rng, n, 1, 1, tick=1)
    names = [(i << 48) + 7 for i in range(n)]
    events = [(a, names[i], l, m, h) for i, (a, _, l, m, h) in enumerate(events)]
    rows = [(name, None, None) for i, name in enumerate(names) if i % 3 != 2]
    rows += [(name, 0, None) for i, name in enumerate(names) if not i % 3]
    return tuple(rows), events


def fixture(n=192):
    # Unique clocks and hits. Each third sees its exact, generic or absent row.
    rng = Random(63)
    events = cue._events(rng, n, 1, 1)
    names = [(i << 48) + 7 for i in range(n)]
    events = [(a, names[i], l, m, h) for i, (a, _, l, m, h) in enumerate(events)]
    rows = [(name, None, None) for i, name in enumerate(names) if i % 3 != 2]
    rows += [(name, 0, None) for i, name in enumerate(names) if not i % 3]
    return tuple(rows), events


KEY = (11, 5, 1, 0)


def workloads():
    rows, events = fixture()
    early = ((events[0][1], 0, None),) + rows[:-64]
    return (("distinct", rows, events), ("early", early, [events[0]] * len(events)),
            ("tiny", rows[:1], events[:1]))


def choices(rows):
    generation = object()
    index = cue.Routes(generation, rows)
    return (lambda n, w, s=None: direct(rows, n, w, s), lambda n, w, s=None: cue.find_once(rows, n, w, s),
            lambda n, w, s=None: index.find(generation, n, w, s))


def prepare(tick, events):
    """Encode immutable pages. Their destination issues the receipt generation."""
    pages = []
    for start in range(0, max(1, len(events)), cue.LIMIT):
        key = (*KEY[:2], tick, start)
        part = events[start:start + cue.LIMIT]
        pages.append((key, len(part), bytes(cue._encode(part, key)[0])))
    return tuple(pages)


class Pump:
    """One destination, whole-control acknowledgments. Slots hold at most two pages."""
    def __init__(self):
        self.cursor = 0
        self.waiting = {}
        self.delivered = []

    def replace(self, tick, pages):
        if (type(tick) is not int or tick <= self.cursor or tick > self.cursor + 8
                or type(pages) is not tuple or not 1 <= len(pages) <= 2):
            raise ValueError("receipt window")
        for page in pages:
            if type(page) is not tuple or len(page) != 3 or type(page[2]) is not bytes:
                raise ValueError("mutable or malformed cue page")
            cue._span(page[0], page[1])
        # Every replacement issues a fresh private receipt, even A -> B -> A.
        # Share only the immutable descriptors and bytes with the producer.
        self.waiting[tick] = (*pages,)

    def release(self, confirmed, proof, lookup, credit):
        if any(type(v) is not int or not 0 <= v < 1 << 64 for v in (confirmed, credit)):
            raise ValueError("invalid release")
        for tick in range(self.cursor + 1, min(self.cursor + 4, confirmed) + 1):
            pages = self.waiting.get(tick)
            if pages is None or pages is not proof.get(tick):
                break
            # Validate and reserve the whole control before the first lookup.
            events = []
            for page, (key, count, data) in enumerate(pages):
                if (key != (*KEY[:2], tick, len(events))
                        or (page and (count == 0 or len(events) != cue.LIMIT))):
                    raise ValueError("page discontinuity")
                events.extend(cue._read(data, key, count))
            if len(events) > credit:
                break
            credit -= len(events)
            result, _ = route(events, pages[0][0], lookup)
            self.delivered.extend(result)
            del self.waiting[tick]
            self.cursor = tick


class DenseCues(unittest.TestCase):
    def test_indices_and_byte_extents(self):
        rows, events = fixture()
        page, active = cue._encode(events, KEY)
        self.assertEqual(active, cue.CAPACITY)
        self.assertEqual(cue._read(memoryview(page).cast("I"), KEY, 192), events)
        for bad in (memoryview(page*4).cast("I"), memoryview(page*2)[::2]):
            self.assertRaises(ValueError, cue._read, bad, KEY, 192)
        for key in ((11., 5, 1, 0), (11, 5, True, 0), (*KEY[:3], 2**32), KEY[:-1]):
            self.assertRaises(ValueError, cue._read, page, key, 192)
            self.assertRaises(ValueError, cue._encode, [], key)
        one, _ = cue._encode(events[:1], KEY)
        self.assertRaises(ValueError, cue._read, one, KEY, True)
        for field, value in enumerate((True, 2**64, 1.0, -1, (False, bytes(40)))):
            event = list(events[0])
            event[field] = value
            self.assertRaises(ValueError, cue._encode, [event], KEY)
        self.assertEqual(len(cue.Routes(object(), rows, 4096).data), 4096)
        self.assertRaises(BufferError, cue.Routes, object(), rows, 4095)

    def test_full_dense_three_paths_and_early_hits(self):
        (_, rows, events), (_, hot, early), _ = workloads()
        versions = [route(events, KEY, fn) for fn in choices(rows)]
        self.assertEqual(versions[0][0], versions[1][0])
        self.assertEqual(versions[0][0], versions[2][0])
        self.assertEqual(sum(i is None for _, i, _ in versions[0][0]), 64)
        self.assertEqual([n for _, n in versions], [51296, 34848, 1225])
        control = [route(early, KEY, fn) for fn in choices(hot)]
        self.assertEqual(control[0][0], control[2][0])
        self.assertEqual([n for _, n in control], [192, 192, 1536])

    def test_exact_fallback_absent_and_reload(self):
        rng = Random(82)
        for count in (0, 1, 2, 17, 129):
            rows = [((i << 47)+42, w, None) for i in range(count)
                    for w in (0, 1, 2, None) if rng.randrange(2)]
            rng.shuffle(rows)
            lookups = choices(tuple(rows))
            for i in range(count+1):
                for weight in (0, 1, 2, None):
                    answers = [fn((i << 47)+42, weight)[0] for fn in lookups]
                    self.assertEqual(answers, answers[:1]*3)
        a, b = object(), object()
        old = cue.Routes(a, ((0, None, None), (0, 0, None)))
        self.assertEqual(old.find(a, 0, 0)[0], 1)
        self.assertRaises(ValueError, old.find, b, 0, 0)
        for bad in (((1, None, None),)*2, ((True, 0, None),), ((0, 3, None),), ((0, False, None),),
                    ((-1, None, None),), ((0, None),), ((0, None, 0),), ((0, None, 3),), ((0, None, True),),
                    ((0, 1, OURS), (0, 1, OURS))):
            self.assertRaises(ValueError, cue.Routes, b, bad)
        self.assertEqual(old.find(a, 0, None)[0], 0)
        self.assertEqual(cue.Routes(b, ((0, 0, None),)).find(b, 0, 0)[0], 0)

    def test_side_selects_before_weight_as_in_m6(self):
        selectors = [(w, s) for w in (0, 1, 2, None) for s in (None, OURS, THEIRS)]
        rng = Random(77)
        for trial in range(40):
            rows = [(name, w, s) for name in range(5) for w, s in selectors if rng.randrange(3) == 0]
            rng.shuffle(rows)
            rows, gen = tuple(rows), object()
            lookups = choices(rows)
            interned = cue.InternedRoutes(gen, rows)
            for name in range(6):
                for w, s in selectors:
                    # M6 max_by_key((on.is_some(), weight.is_some())) over the rows that match.
                    match = [((y is not None, x is not None), i) for i, (n, x, y) in enumerate(rows)
                             if n == name and x in (None, w) and y in (None, s)]
                    want = max(match)[1] if match else None
                    self.assertEqual([fn(name, w, s)[0] for fn in lookups], [want]*3)
                    self.assertEqual(interned.resolve(gen, interned.intern(name), w, s), (want, 0))
        # Side against weight, both together, weight only and side only.
        rows = ((7, 2, None), (7, None, OURS), (7, None, None), (8, 1, OURS), (8, 1, None))
        for name, w, s, want in ((7, 2, OURS, 1), (7, 2, THEIRS, 0), (7, 0, OURS, 1), (7, 0, None, 2),
                                 (7, None, OURS, 1), (8, 1, OURS, 3), (8, 1, THEIRS, 4), (8, None, OURS, None)):
            self.assertEqual([fn(name, w, s)[0] for fn in choices(rows)], [want]*3)

    def test_line_77_table_plays_the_player_row(self):
        rows = ROWS_08A72450
        self.assertEqual((len(rows), len({r[0] for r in rows}), sum(r[2] == OURS for r in rows)), (52, 43, 7))
        self.assertEqual(tuple(r for r in rows if r[2] is None), ROWS_4AEE1AAE)
        actor, _, local, move, (tag, data) = fixture(1)[1][0]
        fields = list(cue.HIT.unpack(data))
        fields[0], fields[-1] = 501, 2  # a Heavy hit on fighter 501
        heavy = (actor, HIT_LANDED, local, move, (tag, cue.HIT.pack(*fields)))
        down = (501, ROWS_4AEE1AAE[6][0], local, move, None)  # `defeated` carries no hit
        side_of = {501: OURS, actor: THEIRS}.get
        gen = object()
        interned = cue.InternedRoutes(gen, rows)
        for sides, expected in ((side_of, [5, 13]), ({501: THEIRS}.get, [2, 12]), (no_side, [2, 12])):
            for lookup in choices(rows):
                self.assertEqual([i for _, i, _ in route([heavy, down], KEY, lookup, sides)[0]], expected)
            self.assertEqual([i for _, i, _ in route_interned([heavy, down], KEY, interned, gen, sides)[0]],
                             expected)

    def test_shared_payload_preserves_each_ordinal_and_no_hit_fallback(self):
        actor, _, local, move, (_, data) = fixture(1)[1][0]
        hit = actor, 7, local, move, (3, data)
        outcome = actor, 8, local, move, hit[-1]
        phase = cue.HIT.unpack(data)[0], 9, local, move, None
        events = [hit, outcome, phase, hit]
        rows = ((7, None, None), (7, 0, None), (8, None, None), (9, 0, None), (9, None, None))
        key = (*KEY[:3], 2**32 - len(events))
        page, _ = cue._encode(events, key)
        for lookup in choices(rows):
            decoded = cue._read(page, key, len(events))
            out, _ = route(decoded, key, lookup)
            self.assertEqual([ordinal for _, ordinal, _ in out], [1, 2, 4, 1])
            self.assertEqual([k[-1] for k, _, _ in out], list(range(2**32 - 4, 2**32)))
            self.assertEqual(cue._flat([e for _, _, e in out], key), cue._flat(events, key))

    def test_highest_valid_ordinal_is_not_absent(self):
        rows = tuple((i, None, None) for i in range(cue.MISSING))
        token = object()
        index = cue.Routes(token, rows)
        self.assertEqual(index.find(token, 65534, 2)[0], 65534)
        self.assertRaises(ValueError, cue.Routes, token, rows + ((65535, 2, None),))

    def test_corrected_suffix_converges_without_reposting_identical_oneshots(self):
        rows, dense = fixture()
        controls = [[], dense, dense + dense[:3], [], dense[:7], dense[:7], dense, []]
        expected = []
        for tick, events in enumerate(controls, 1):
            expected += route(events, (*KEY[:2], tick, 0), choices(rows)[0])[0]
        for lookup in choices(rows):
            pump = Pump()
            for tick, events in enumerate(controls, 1):
                pump.replace(tick, prepare(tick, events if tick < 3 else events[::-1]))
            stale = pump.waiting.copy()
            for tick in range(3, 9):
                pump.replace(tick, prepare(tick, controls[tick-1]))
            # Even identical keys and counts cannot authorize the old prediction.
            pump.release(8, stale, lookup, 768)
            self.assertEqual(pump.cursor, 2)
            proof = pump.waiting.copy()
            pump.release(8, proof, lookup, 194)
            self.assertEqual(pump.cursor, 2)
            self.assertEqual(len(pump.delivered), 192)
            pump.release(8, proof, lookup, 768)
            self.assertEqual(pump.cursor, 6)
            pump.release(8, proof, lookup, 768)
            pump.release(8, proof, lookup, 768)
            self.assertEqual(pump.delivered, expected)
            self.assertRaises(ValueError, pump.replace, 1, stale[1])
            self.assertEqual((pump.cursor, pump.waiting), (8, {}))

    def test_recycled_descriptor_and_old_proof_cannot_change_execution(self):
        rows, events = fixture(3)
        first, second = prepare(1, events[:1]), prepare(1, events[1:2])
        key, count, data = first[0]
        pump = Pump()
        pump.replace(1, first)
        proof = pump.waiting.copy()
        scratch = list(first[0])
        for invalid in (scratch, (list(key), count, data), (key, True, data),
                        (key, count, bytearray(data))):
            self.assertRaises(ValueError, pump.replace, 1, (invalid,))
            self.assertIs(pump.waiting[1], proof[1])
        scratch[:] = second[0]
        self.assertEqual(pump.waiting[1], first)
        pump.replace(1, second)
        pump.replace(1, first)
        lookup = choices(rows)[2]
        pump.release(1, proof, lookup, 1)
        self.assertEqual((pump.cursor, pump.delivered), (0, []))
        pump.release(1, pump.waiting.copy(), lookup, 1)
        self.assertEqual(pump.delivered, [(key, 2, events[0])])

    def test_last_page_fault_is_atomic(self):
        _, events = fixture()
        head, tail = prepare(1, events + events[:2])
        key, count, data = tail

        def premature(*args):
            self.fail("lookup before whole-control validation and credit")

        for bad in (((*key[:3], 0), count, data), (key, count, data[:-1]),
                    (key, count, data[:45] + b"\xfe" + data[46:])):
            pump = Pump()
            pump.replace(1, (head, bad))
            self.assertRaises(ValueError, pump.release, 1, pump.waiting.copy(), premature, 384)
            self.assertEqual((pump.cursor, pump.delivered), (0, []))
        pump = Pump()
        pump.replace(1, (head, tail))
        pump.release(1, pump.waiting.copy(), premature, 193)
        self.assertEqual((pump.cursor, pump.delivered), (0, []))

    def test_cook_time_u16_cue_id_interning_and_compact_soa_page(self):
        rng = Random(91)
        for (_, rows, events) in workloads():
            gen = object()
            interned = cue.InternedRoutes(gen, rows)
            self.assertEqual(interned.runtime_index_bytes, 0)
            expected_out, _ = route(events, KEY, choices(rows)[0])
            actual_out, probes = route_interned(events, KEY, interned, gen)
            self.assertEqual(actual_out, expected_out)
            self.assertEqual(probes, 0)
            self.assertRaises(ValueError, interned.resolve, object(), 0, 0)
        # Random selector tables: exact weight, generic fallback, and absent cues.
        for count in (0, 1, 17, 129):
            rows = tuple(((i << 47) + 42, w, None) for i in range(count)
                         for w in (0, 1, 2, None) if rng.randrange(2))
            gen = object()
            interned = cue.InternedRoutes(gen, rows)
            for i in range(count + 1):
                name = (i << 47) + 42
                cid = interned.intern(name)
                for weight in (0, 1, 2, None):
                    self.assertEqual(interned.resolve(gen, cid, weight),
                                     (direct(rows, name, weight)[0], 0))
        # Compact full-field SoA cue page semantic round-trip and byte savings.
        _, world_events = world_fixture()
        flat_bytes, compact_bytes = cue._verify_compact(world_events, KEY)
        self.assertEqual(flat_bytes, 13856)
        self.assertEqual(compact_bytes, 4656)


def measure():
    for label, table, cues in workloads():
        print(label)
        def build():
            return cue.Routes(table, table)
        page = bytes(cue._encode(cues, KEY)[0])
        def read(fn):
            return route(cue._read(page, KEY, len(cues)), KEY, fn)
        def cold():
            index = build()
            return read(lambda n, w, s: index.find(table, n, w, s))
        trials = [("build", build), ("cold+read", cold)]
        for name, fn in zip(("direct", "once", "index"), choices(table)):
            trials.extend(((name, lambda fn=fn: route(cues, KEY, fn)),
                           (name+"+read", lambda fn=fn: read(fn))))
        for name, task in trials:
            us = median(repeat(task, number=40, repeat=7)) * 1_000_000 / 40
            print(name, round(us, 2), "us")


def comparison_rows():
    dense, early, _ = workloads()
    for (_, rows, events), case in ((dense, "distinct cues"), (early, "first-row hits")):
        gen = object()
        interned = cue.InternedRoutes(gen, rows)
        direct_out, scan, _ = [route(events, KEY, fn) for fn in choices(rows)]
        interned_out, probes = route_interned(events, KEY, interned, gen)
        assert direct_out[0] == scan[0] == interned_out
        yield (f"D19 {case}", "name probes", scan[1], probes,
               f"One scan vs cook-time dense u16 CueId interning (direct LUT) for {len(events)} occurrences. "
               "0 name probes on distinct cues and first-row hits alike.")
    _, rows, events = dense
    gen = object()
    interned = cue.InternedRoutes(gen, rows)
    yield ("D19 distinct cues", "retained index bytes", 0, interned.runtime_index_bytes,
           "One scan vs direct 12-slot cooked cue table indexed by cook-time u16 CueId (0 B separate runtime index).")
    _, world_events = world_fixture()
    flat_bytes, compact_bytes = cue._verify_compact(world_events, KEY)
    yield ("D19 distinct cues", "active page bytes", flat_bytes, compact_bytes,
           "72 B flat rows vs full-field 24 B SoA cue payload (48 B base-clock header, u32 clock deltas, all 13 hit fields quantized, flat fallback).")


if __name__ == "__main__":
    if sys.argv[1:] == ["--measure"]:
        measure()
    else:
        unittest.main()
