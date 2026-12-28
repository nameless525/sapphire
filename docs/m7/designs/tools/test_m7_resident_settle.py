"""D24 private radix settlement and packed tie edits. No native build or timing."""
import gzip
from hashlib import sha256
from itertools import combinations_with_replacement, permutations, product
from pathlib import Path
from tempfile import TemporaryDirectory
import tracemalloc
import unittest

if __package__:
    from .residents.candidate.quad import report
    from .test_m7_resident_map import CAP, Denied, Projection, pack
else:
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from residents.candidate.quad import report
    from test_m7_resident_map import CAP, Denied, Projection, pack


def settle(size, homes, width, cap):
    """Slot = unsigned ID, H2 = ID parity. Poison the unused prefix."""
    base = size - len(homes)
    tail = sorted(range(1, len(homes) + 1), key=lambda slot: homes[slot - 1])
    end = 0
    for slot in tail:
        end = max(end, homes[slot - 1]) + 1
    spill = max(end - size, 0)
    mask = (1 << width) - 1
    image = int.from_bytes(pack([mask] * base + tail, width), "little")
    unread = set(range(base, size))

    def take(i):
        unread.remove(i)
        return (image >> (width * i)) & mask

    def put(i, code):
        nonlocal image
        assert 0 <= i < size and i not in unread
        shift = width * i
        image = (image & ~(mask << shift)) | (code << shift)

    probes = 0

    def place(i, slot, unwrapped):
        nonlocal probes
        distance = unwrapped - homes[slot - 1]
        assert 0 <= distance < size
        probes += 1 + distance
        put(i, slot | ((slot & 1) << (width - 1)))

    copied = None
    cursor = spill
    if spill == 0 or spill > base:
        # Shared scatter writes the image displaced left by spill.
        for i in range(base, size):
            slot = take(i)
            while cursor < homes[slot - 1]:
                put(cursor - spill, 0)
                cursor += 1
            place(cursor - spill, slot, cursor)
            cursor += 1
        for i in range(cursor - spill, size):
            put(i, 0)
        if spill:
            image = ((image << (width * spill)) & ((1 << (width * size)) - 1)
                     | image >> (width * (size - spill)))
    else:
        for j in range(spill):
            place(j, take(size - spill + j), size + j)
        offset = 0
        for i in range(base, size - spill):
            slot = take(i + offset)
            home = homes[slot - 1]
            if home > i + offset:
                assert offset == 0
                copied = size - spill - i - 1
                for q in reversed(range(i + 1, size - spill)):
                    put(q + spill, take(q))
                    unread.add(q + spill)
                offset = spill
            assert max(cursor, home) <= i + offset
            while cursor < home:
                put(cursor, 0)
                cursor += 1
            place(cursor, slot, cursor)
            cursor += 1
        assert cursor == size and copied is not None
    assert not unread
    if probes > cap:
        raise Denied("search")
    return image.to_bytes((size * width + 7) // 8, "little"), probes, spill, copied


def insert_tie(data, width, start, length, ids):
    """Insert the last ID into a sorted prefix using the candidate's byte windows."""
    pos, shift = divmod(width * start, 8)
    edge = width == 18 and (start + length) * width == len(data) * 8
    span = (shift + width * length + 7) // 8 if edge else 2 * length + 2 * (width == 18)
    assert pos + span <= len(data)
    window = memoryview(data)[pos:pos + span]
    split = span - 4 if edge else 4
    raw = (int.from_bytes(window[:4], "little")
           | (int.from_bytes(window[split:], "little") << (8 * split)))
    mask = (1 << width) - 1
    codes = [(raw >> (shift + i * width)) & mask for i in range(length)]

    def key(code):
        return ids[code & (mask >> 1)]

    if length == 2:
        a, b = codes
        moves = int(key(a) > key(b))
        delta = (a ^ b) if moves else 0
        raw ^= (delta | (delta << width)) << shift
    else:
        a, b, c = codes
        first, second = key(a) > key(c), key(b) > key(c)
        moves = int(first) + int(second)
        x = c if first else a
        y = a if first else c if second else b
        z = b if second else c
        raw &= ~(((1 << (3 * width)) - 1) << shift)
        raw |= (x | (y << width) | (z << (2 * width))) << shift
    window[:4] = (raw & 0xffffffff).to_bytes(4, "little")
    window[split:] = (raw >> (8 * split)).to_bytes(span - split, "little")
    return moves


class SettleTests(unittest.TestCase):
    def test_every_small_home_histogram(self):
        # Reverse the home order for scalar insertion and keep ascending IDs within ties.
        for size in range(2, 9):
            for n in range(size):
                for sorted_homes in combinations_with_replacement(range(size), n):
                    homes = sorted_homes[::-1]
                    ref = Projection(range(n + 1), size, homes=homes)
                    slots = ref.build(range(1, n + 1))
                    probes = ref.meter.used["probes"]
                    spill = sum(i < homes[s - 1] for i, s in enumerate(slots) if s)
                    for width in (16, 18):
                        expected = pack([s + (s % 2) * 2**(width - 1) for s in slots], width)
                        data, cost, wrap, copied = settle(size, homes, width, probes)
                        self.assertEqual((data, cost, wrap), (expected, probes, spill), (size, homes))
                        if 0 < spill <= size - n:
                            self.assertLessEqual(copied, n - spill - 1)
                        else:
                            self.assertIsNone(copied)

    def test_exact_and_short_probe_caps(self):
        # Zero spill, shift all remaining rows, shift none, and spill past base.
        for homes, spill, copied in (((0, 1, 2), 0, None), ((2, 2, 2), 1, 1),
                                     ((0, 3, 3), 1, 0), ((3, 3, 3), 2, None)):
            ref = Projection(range(4), 4, homes=homes)
            ref.build(range(1, 4))
            probes = ref.meter.used["probes"]
            self.assertEqual(settle(4, homes, 18, probes)[1:], (probes, spill, copied))
            with self.assertRaises(Denied):
                settle(4, homes, 18, probes - 1)

    def test_disjoint_words_and_exact_end_overlaps(self):
        # Eight fields cover every DA shift, both ends and every alignment of a tie.
        for capacity in CAP.values():
            width = capacity.bit_length() + 1
            for length in (2, 3):
                slots = (capacity, 1, capacity // 2)[:length]
                orders = permutations((1, 2**31, 2**32 - 2)[:length])
                fingerprints = product((0, 1), repeat=length)
                for start, keys, bits, fill in product(
                        range(9 - length), orders, fingerprints, (0, (1 << width) - 1)):
                    ids = dict(zip(slots, keys))
                    codes = [s | (bit << (width - 1)) for s, bit in zip(slots, bits)]
                    words = [fill] * 8
                    words[start:start + length] = codes
                    data = bytearray(pack(words, width))
                    moves = sum(insert_tie(data, width, start, k, ids) for k in range(2, length + 1))
                    words[start:start + length] = [code for _, code in sorted(zip(keys, codes))]
                    expected = sum(a > b for i, a in enumerate(keys) for b in keys[i + 1:])
                    self.assertEqual((data, moves), (pack(words, width), expected),
                                     (width, start, keys, bits, fill))

    def test_even_first_visits_every_home_and_preserves_adjacent_fields(self):
        order = [((bit & 31) << 1) | (bit >> 5) for bit in range(64)]
        self.assertEqual(order, list(range(0, 64, 2)) + list(range(1, 64, 2)))
        for bit, home in enumerate(order):
            self.assertEqual((home >> 1) | ((home & 1) << 5), bit)
        # Every pair shares a byte with a neighboring pair on one side.
        # Shift the whole run through the four possible starting bit offsets.
        for first in range(4):
            slots = [(i + 1) | ((i & 1) << 17) for i in range(132)]
            values = {i+1: (i*73) % 137 for i in range(len(slots))}
            reference = bytearray(pack(slots, 18))
            actual = reference.copy()
            for target, indices in ((reference, range(64)), (actual, order)):
                for index in indices:
                    insert_tie(target, 18, first + 2*index, 2, values)
            self.assertEqual(actual, reference)

    def test_grouped_passes_reject_an_incomplete_owner_chunk(self):
        # Both real owner extents are multiples of four. The guard is unreachable
        # through the admitted wrapper, even when the live count is odd.
        self.assertTrue(all(capacity % 4 == 0 for capacity in CAP.values()))
        patch = Path(__file__).with_name("residents") / "candidate" / "quad" / "group.patch"
        added = " ".join(line[1:].strip() for line in patch.read_text().splitlines()
                         if line.startswith("+"))
        self.assertIn("let (groups, rest) = rows.as_chunks::<4>(); if !rest.is_empty() { "
                      "return Err(Denied::Resources); } for group in groups", added)
        self.assertIn("for (group, chunk) in groups.iter().enumerate()", added)


class SixWayRecords(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = [report.read(report.HERE / name) for name in ("first.csv.gz", "second.csv.gz")]
        cls.runs = [report.parse(text, seed) for text, seed in zip(cls.data, report.SEEDS)]

    def test_capture_reader_has_an_output_limit(self):
        with TemporaryDirectory() as folder:
            packed, plain = Path(folder) / "a.csv.gz", Path(folder) / "a.csv"
            packed.write_bytes(gzip.compress(b"1" * report.LIMIT))
            plain.write_bytes(b"1" * report.LIMIT)
            for path in (packed, plain):
                self.assertEqual(len(report.read(path)), report.LIMIT)
            plain.write_bytes(b"1" * (report.LIMIT + 1))
            self.assertRaises(ValueError, report.read, plain)
            for size in (report.LIMIT + 1, 16 * report.LIMIT):
                packed.write_bytes(gzip.compress(bytes(size)))
                tracemalloc.start()
                try:
                    self.assertRaisesRegex(ValueError, "exceeds", report.read, packed)
                    self.assertLess(tracemalloc.get_traced_memory()[1], 3 * report.LIMIT)
                finally:
                    tracemalloc.stop()
            good = gzip.compress(b"1,2\n")
            for bad in (good[:-1], good[:12], b"plain text", good[:-8] + bytes(8)):
                packed.write_bytes(bad)
                self.assertRaisesRegex(ValueError, "invalid gzip", report.read, packed)
            self.assertRaises(ValueError, report.read, Path(folder))

    def test_frozen_inputs_use_different_seed_sets(self):
        self.assertEqual([sha256(text.encode("ascii")).hexdigest() for text in self.data], [
            "8d874ddd071d7297a1b6f28b5d1f06241c14d5eea4211a04d69da1910894ca5f",
            "2e6894de05b516c289e184efec49c9873b4302f418ddfbe5def2e4f6050b5c07"])
        seeds = [{row["seed"] for row in run[25000, "random"]} for run in self.runs]
        self.assertEqual(len(seeds[0] | seeds[1]), 1440)
        for seed in seeds:
            self.assertNotIn(0, seed)
        self.assertEqual(len({(37*i+7) % 720 for i in range(720)}), 720)

    def test_full_random_medians_p95_and_adverse_pairs(self):
        totals = [0, 0, 0]
        for run, cap, expected in (
                (0, 25000, (71.19, 70.33, 594)), (1, 25000, (71.22, 70.56, 572)),
                (0, 100000, (70.39, 69.84, 558)), (1, 100000, (70.44, 69.96, 515))):
            rows = self.runs[run][cap, "random"]
            def ranks(arm):
                ns = sorted(r[arm + "_ns"] for r in rows)
                return (ns[359]+ns[360])/2, ns[683]
            a, b = ranks("parity"), ranks("compact")
            self.assertEqual(report.times(rows, "parity"), a)
            self.assertEqual(report.times(rows, "compact"), b)
            self.assertTrue(all(y < z for y, z in zip(b, ranks("radix"))))
            savings = tuple(round(100*(1-x/y), 2) for x, y in zip(a, b))
            hit = report.hits(rows, "compact")
            self.assertEqual((*savings, hit), expected)
            totals[0] += hit
            totals[1] += sum(10*r["parity_ns"] <= 3*min(r["radix_ns"], r["compact_ns"]) for r in rows)
            totals[2] += sum(r["parity_ns"] > r["split_ns"] for r in rows)
            for wrapped in (False, True):
                part = [r for r in rows if bool(r["wrap"]) == wrapped]
                self.assertGreaterEqual(report.gains(part, "parity", "compact")[0], 70)
        self.assertEqual(totals, [2239, 2039, 56])

    def test_wrapped_reversal_and_control_losses(self):
        for run, expected in zip(self.runs, [(-13.02, 33.36), (-13.66, 32.95)]):
            rows = run[100000, "wrapped"]
            self.assertEqual(tuple(round(report.gains(rows, k, "split")[0], 2)
                                   for k in ("words", "parity")), expected)
            self.assertTrue(all(r["parity_ns"] < r["split_ns"] for r in rows))
            self.assertLess(report.gains(rows, "parity", "compact")[0], 70)
            self.assertLess(report.gains(run[100000, "ascending"], "parity", "words")[0], 0)
            self.assertLess(report.gains(run[100000, "half"], "parity", "split")[0], 0)

    def test_mispaired_or_incomplete_reports_cannot_be_summarized(self):
        data = self.data[0]
        header, first, tail = data.split("\n", 2)
        for field, value in (("pair", "1"), ("seed", "0"), ("wrap", "1024"),
                             ("parity_ns", "0"), ("words_ns", "1.0"), ("prefix", "1")):
            cells = first.split(",")
            cells[report.HEADER.index(field)] = value
            with self.subTest(field=field), self.assertRaises(ValueError):
                report.parse("\n".join([header, ",".join(cells), tail]), report.SEEDS[0])
        self.assertRaises(ValueError, report.parse, data, report.SEEDS[1])
        self.assertRaises(ValueError, report.parse, data[:-1], report.SEEDS[0])
        cells = first.split(",")
        cells[report.HEADER.index("parity_ns")] = "1"
        report.parse("\n".join([header, ",".join(cells), tail]), report.SEEDS[0])
        cells[report.HEADER.index("moves")] = "0"
        with self.assertRaisesRegex(ValueError, "deterministic work"):
            report.parse("\n".join([header, ",".join(cells), tail]), report.SEEDS[0])


if __name__ == "__main__":
    unittest.main()
