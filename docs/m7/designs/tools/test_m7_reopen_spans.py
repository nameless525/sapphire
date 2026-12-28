"""D40 reopen workload on resolved raw records. No pack reader or native proof.

SHA-256 is a fixture label for comparing complete bytes. Count both full
storage blocks and exact logical extents. The inputs are prebuilt, immutable
and pinned through each call. No cache crosses an open or a retry.
"""
from array import array
from dataclasses import dataclass
from hashlib import sha256
from operator import attrgetter
from random import Random
from statistics import median
from struct import pack
import sys
from time import process_time_ns
import tracemalloc
from typing import NamedTuple
import unittest


BLOCK = 65536
MIB = 1 << 20


class Record(NamedTuple):
    layer: int
    asset: int
    schema: int
    dependencies: tuple
    part: int
    generation: int
    start: int  # body relative, inclusive
    end: int    # exclusive

    @property
    def span(self):
        return self[4:]


@dataclass
class Work:
    reads: int = 0
    physical: int = 0
    content: int = 0
    occurrences: int = 0
    metadata: int = 0


def uint(value, bits):
    return type(value) is int and 0 <= value < 1 << bits


def inventory(parts):
    if (type(parts) is not dict or any(
            not uint(key, 32) or type(value) is not tuple or len(value) != 2
            or not uint(value[0], 64) or type(value[1]) is not bytes
            or len(value[1]) > 128*MIB for key, value in parts.items())):
        raise ValueError("invalid part inventory")
    return parts


def compact_index(records, low, high):
    """One-based row numbers for validation. Zero means an unbound ID."""
    span = high - low + 1
    dense = 0 < span <= min(len(records), 4096)
    base = low if dense else 0
    index = array("H", [0]) * span if dense else {}
    ordered = []
    for row in records:
        key = row.asset - base if dense else row.asset
        number = index[key] if dense else index.get(key, 0)
        if not number:
            ordered.append(row)
            index[key] = len(ordered)
        elif ordered[number - 1] != row:
            raise ValueError("ambiguous asset")
    for row in ordered:
        for dep in row.dependencies:
            if not low <= dep <= high or not (index[dep - low] if dense else index.get(dep)):
                raise ValueError("incomplete closure")
    # One verified generation per part. Two stable sorts avoid a tuple
    # of key fields per asset. Equal starts will fail the overlap check.
    ordered.sort(key=attrgetter("start"))
    ordered.sort(key=attrgetter("part"))
    return ordered, index, base


def streamable(records, ordered):
    # Forward sweeps retain every shared boundary leaf. A reverse sweep
    # also works for single-leaf extents. Require exactly one use per ID.
    return len(records) == len(ordered) and (
        all(a is b for a, b in zip(records, ordered))
        or all(a is b and a.start // BLOCK == (a.end - 1) // BLOCK
               for a, b in zip(records, reversed(ordered))))


def reopen(records, parts, work, *, union, current=None, compact=False):
    """Parts map physical ID to (pinned generation, immutable body).

    Model disjoint raw objects after mount resolution. A repeated reference
    names precisely the same object. A stale publication invalidates all work.
    """
    if type(union) is not bool or type(compact) is not bool or (compact and not union):
        raise ValueError("read plan")
    # Pin typed immutable bodies before advancing a caller-owned iterator.
    # Replay every logical occurrence in this same frozen order.
    pinned = inventory(parts).copy()
    records = tuple(records)
    resolved = {}
    low, high = 1 << 32, -1
    for row in records:
        if (type(row) is not Record or type(row.dependencies) is not tuple
                or any(type(n) is not int or not 0 <= n < 1 << 32
                       for n in (*row[:3], *row.dependencies, row.part, row.start, row.end))
                or type(row.generation) is not int or not 0 <= row.generation < 1 << 64
                or row.part not in pinned):
            raise ValueError("record")
        generation, body = pinned[row.part]
        if generation != row.generation or not 0 <= row.start < row.end <= len(body):
            raise ValueError("extent")
        if compact:
            if row.asset < low:
                low = row.asset
            if row.asset > high:
                high = row.asset
        elif resolved.setdefault(row.asset, row) != row:
            raise ValueError("ambiguous asset")
    if compact:
        ordered, offsets, base = compact_index(records, low, high)
    else:
        if any(dep not in resolved for row in resolved.values() for dep in row.dependencies):
            raise ValueError("incomplete closure")
        ordered = sorted(resolved.values(), key=lambda r: r.span)
    left = None
    for right in ordered:
        if left is not None and left.part == right.part and left.end > right.start:
            raise ValueError("overlapping assets")
        left = right

    previous = block = None

    def content(row):
        nonlocal previous, block
        acc = sha256()
        for number in range(row.start // BLOCK, (row.end - 1) // BLOCK + 1):
            key = row.part, row.generation, number
            base = number * BLOCK
            if not union or key != previous:
                block = memoryview(pinned[row.part][1])[base:base+BLOCK]
                previous = key
                work.reads += 1
                work.physical += len(block)
                # Stand-in work on the whole leaf including unrelated bytes.
                # This result is never substituted into a logical record.
                sha256(block).digest()
            span = block[max(row.start - base, 0):row.end - base]
            work.content += len(span)
            acc.update(span)
        return acc.digest()

    stream = compact and streamable(records, ordered)
    if compact:
        if not stream:
            # The validation index can now name complete 32-byte labels.
            # Consume the physical order as the label tape grows.
            labels = bytearray()
            ordered.reverse()
            while ordered:
                r = ordered.pop()
                offsets[r.asset - base] = len(labels) // 32
                labels.extend(content(r))
        del ordered
    else:
        labels = {r.asset: content(r) for r in ordered} if union else None
    result = sha256()
    for row in records:
        # Physical order and generation must not change this stream.
        if compact and not stream:
            pos = 32 * offsets[row.asset - base]
            digest = labels[pos:pos+32]
        else:
            digest = labels[row.asset] if union and not stream else content(row)
        occurrence = (pack("<5I", row.layer, row.asset, row.schema, row.end - row.start,
                           len(row.dependencies))
                      + pack(f"<{len(row.dependencies)}I", *row.dependencies) + digest)
        result.update(occurrence)
        work.metadata += len(occurrence)
        work.occurrences += 1
    if inventory(parts) != pinned or (current is not None and (
            type(current) is not dict
            or any(not uint(k, 32) or not uint(n, 64) for k, n in current.items())
            or any(current.get(r.part) != r.generation for r in records))):
        raise ValueError("stale generation")
    return result.digest()


def fixture(blocks=128, aliases=4, per_block=2):
    size = BLOCK // per_block
    payload = b"".join(bytes([i % 256]) * BLOCK for i in range(blocks))
    records = tuple(Record(i % 3, i, 1, (i-1,) if i else (), 1, 17, i*size, (i+1)*size)
                    for i in range(blocks * per_block))
    return records[::-1] * aliases, {1: (17, payload)}


class ReopenTests(unittest.TestCase):
    def test_one_pass_order_preserves_aliases_and_exact_bytes(self):
        rows, parts = fixture(2, 1, 1)
        golden = "a8a4af30af20d9cfb97e287b72ea761273dd71cc84b397f2f82b34105b861500"
        for union in (False, True):
            bill = Work()
            self.assertEqual(reopen(iter(rows), parts, bill, union=union).hex(), golden)
            self.assertEqual(bill, Work(2, 2*BLOCK, 2*BLOCK, 2, 108))
            tape = rows + rows[::-1] + rows[:1]
            reference, actual = Work(), Work()
            self.assertEqual(reopen(iter(tape), parts, actual, union=union),
                             reopen(tape, parts, reference, union=union))
            self.assertEqual(reference, actual)
            self.assertEqual(actual.occurrences, 5)

    def test_typed_part_maps_and_independent_publication_check(self):
        rows, parts = fixture(2, 1, 1)
        for union in (False, True):
            for bad in ({True: parts[1]}, {1.0: parts[1]}, {1: list(parts[1])},
                        {1: (17.0, parts[1][1])}, {1: (17, bytearray(5))}):
                bill = Work()
                self.assertRaises(ValueError, reopen, rows, bad, bill, union=union)
                self.assertEqual(bill, Work())
            for current in ({True: 17}, {1.0: 17}, {1: 17.0}, {1: True}, {}, {1: 17, 2: -1}):
                bill = Work()
                self.assertRaisesRegex(ValueError, "stale", reopen, iter(rows), parts, bill,
                                       union=union, current=current)
                self.assertEqual(bill.occurrences, len(rows))
            def changed():
                yield from rows
                live[1] = (17, bytes(2*BLOCK))

            live = parts.copy()
            self.assertRaisesRegex(ValueError, "stale", reopen, changed(), live, Work(), union=union)

    def compare(self, rows, parts):
        reference, candidate, packed = Work(), Work(), Work()
        expect = reopen(rows, parts, reference, union=False)
        self.assertEqual(reopen(rows, parts, candidate, union=True), expect)
        self.assertEqual(reopen(iter(rows), parts, packed, union=True, compact=True), expect)
        self.assertEqual(packed, candidate)
        self.assertEqual((reference.occurrences, reference.metadata),
                         (candidate.occurrences, candidate.metadata))
        self.assertEqual(candidate.occurrences, len(rows))
        return reference, candidate

    def test_packed_dense_and_sparse_lookup_with_out_of_order_aliases(self):
        for count in (0, 1, 256, 4096, 4097):
            first = (1 << 32) - count
            rows = [Record(0, first+i, 1, (first,) if i else (), 1, 17, i, i+1)
                    for i in range(count)]
            Random(31).shuffle(rows)
            self.compare(tuple(rows + rows[::-1]), {1: (17, bytes(i % 256 for i in range(count)))})
        rows, parts = fixture(2, 1, 1)
        for high in (2, (1 << 32) - 1):
            right = rows[0]._replace(asset=high)
            self.compare((right, rows[1]) * 2, parts)
            for bad in (right._replace(dependencies=(1,)), right._replace(dependencies=(high+1,)),
                        right._replace(start=1), right._replace(part=True)):
                bill = Work()
                self.assertRaises(ValueError, reopen, (bad, rows[1]) * 2, parts, bill,
                                  union=True, compact=True)
                self.assertEqual(bill, Work())
            self.assertRaisesRegex(ValueError, "ambiguous", reopen,
                                   (right, rows[1], right._replace(schema=2)), parts,
                                   Work(), union=True, compact=True)

    def test_reverse_crossing_needs_labels(self):
        rows, parts = fixture(3, 1, 1)
        # Reading backwards with an object crossing from leaf 0 to leaf 1
        # would reread leaf 1 when another object starts on that leaf.
        crossing = (rows[0]._replace(start=BLOCK+64),
                    rows[1]._replace(start=BLOCK-64, end=BLOCK+64),
                    rows[2]._replace(end=BLOCK-64))
        self.assertFalse(streamable(crossing, crossing[::-1]))
        self.assertTrue(streamable(crossing[::-1], crossing[::-1]))
        for order in (crossing, crossing[::-1]):
            scan, packed = self.compare(order, parts)
            self.assertEqual((scan.reads, packed.reads), (5, 3))

    def test_full_aliases_and_disjoint(self):
        for aliases, width in ((4, 2), (1, 2), (1, 1)):
            rows, parts = fixture(128, aliases, width)
            scan, trial = self.compare(rows, parts)
            self.assertEqual((scan.reads, trial.reads), (128 * aliases * width, 128))
            self.assertEqual((scan.physical, trial.physical), (8 * MIB * aliases * width, 8 * MIB))
            self.assertEqual((scan.content, trial.content), (8 * MIB * aliases, 8 * MIB))
            self.assertEqual(trial.metadata, 56 * len(rows) - 4 * aliases)

    def test_distinct_mounts_short_tails_and_exact_union_against_set(self):
        rng = Random(17)
        for _ in range(32):
            rows, parts, required = [], {}, set()
            for part in (1, 2):
                payload = bytes([part]) * (4 * BLOCK + rng.randrange(1, BLOCK))
                parts[part] = (17, payload)
                points = sorted({0, len(payload), *(rng.randrange(len(payload)) for _ in range(15))})
                for a, b in zip(points, points[1:]):
                    if rng.randrange(3):
                        rows.extend([Record(0, len(rows), 1, (), part, 17, a, b)] * rng.randint(1, 3))
                        required.update((part, n // BLOCK) for n in range(a // BLOCK * BLOCK, b, BLOCK))
            rng.shuffle(rows)
            _, trial = self.compare(tuple(rows), parts)
            expected = sum(min(BLOCK, len(parts[p][1]) - n * BLOCK) for p, n in required)
            self.assertEqual((trial.reads, trial.physical), (len(required), expected))

    def test_recook_relocation_and_dependency_changes(self):
        rows, parts = fixture(2, 1, 1)
        before = reopen(rows, parts, Work(), union=True)
        data = parts[1][1]
        moved = tuple(r._replace(start=r.start+64, end=r.end+64, generation=18) for r in rows)
        for pad in (b"x", b"y"):
            self.assertEqual(reopen(moved, {1: (18, pad*64 + data)}, Work(), union=True), before)
        changed = {1: (18, bytes(64) + b"z" + data[1:])}
        self.assertNotEqual(reopen(moved, changed, Work(), union=True), before)
        for new in (rows[::-1], rows + rows, (rows[0]._replace(schema=2), rows[1]),
                    (rows[0]._replace(layer=3), rows[1]), (rows[0]._replace(dependencies=()), rows[1]),
                    (rows[0]._replace(asset=2), rows[1])):
            self.assertNotEqual(reopen(new, parts, Work(), union=True), before)

    def test_late_rejection_retains_cost_and_fallback_starts_fresh(self):
        rows, parts = fixture(2)
        for bad in (rows + (rows[-1]._replace(generation=18),), rows[:-1] + (rows[-1]._replace(part=5),),
                    tuple(r for r in rows if r.asset != 0), rows + (rows[-1]._replace(end=0),),
                    rows + (rows[-1]._replace(asset=90),)):
            bill = Work()
            self.assertRaises(ValueError, reopen, bad, parts, bill, union=True)
            self.assertEqual(bill, Work())
        for union, compact in ((False, False), (True, False), (True, True)):
            bill = Work()
            with self.assertRaisesRegex(ValueError, "stale"):
                reopen(rows, parts, bill, union=union, compact=compact, current={1: 18})
            paid = vars(bill).copy()
            self.assertGreater(bill.physical, 0)
            actual = reopen(rows, parts, bill, union=union, compact=compact, current={1: 17})
            self.assertEqual(actual, reopen(rows, parts, Work(), union=False))
            self.assertEqual(vars(bill), {k: v*2 for k, v in paid.items()})

    def test_128_mib_floor_without_launch_or_retry_costs(self):
        self.assertEqual([round(128_000 / ms, 2) for ms in (78, 94.5, 119, 168)],
                         [1641.03, 1354.50, 1075.63, 761.90])


def benchmark():
    """Price the complete model with warm bytes. Trace allocations separately."""
    for aliases, width, sparse in ((4, 2, False), (1, 2, False), (1, 1, False), (4, 2, True)):
        rows, parts = fixture(128, aliases, width)
        if sparse:
            shuffled = [r._replace(asset=r.asset*1009,
                                   dependencies=tuple(i*1009 for i in r.dependencies))
                        for r in rows]
            Random(64).shuffle(shuffled)
            rows = tuple(shuffled)
        expected = reopen(rows, parts, Work(), union=False)
        samples = ([], [], [])
        for trial in range(13):
            for arm in ((trial + i) % 3 for i in range(3)):
                start = process_time_ns()
                digest = reopen(rows, parts, Work(), union=bool(arm), compact=arm == 2)
                elapsed = process_time_ns() - start
                if digest != expected:
                    raise AssertionError("changed projection")
                if trial:
                    samples[arm].append(elapsed / 1e6)
        for arm in range(3):
            tracemalloc.start()
            work = Work()
            try:
                reopen(rows, parts, work, union=bool(arm), compact=arm == 2)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            print("sparse" if sparse else "dense", aliases, width,
                  ("scan", "union", "packed")[arm], work,
                  round(median(samples[arm]), 3), "ms", peak, "peak B")


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
