"""D7 inherited cast_shape_all. Model collector writes after one hit per target."""
from itertools import permutations
from math import copysign
from pathlib import Path
from random import Random
from struct import Struct
import sys
import unittest

if not __package__ and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


# M6 physics/tests/common/mod.rs write_shape_hit, without ABI padding.
HIT = Struct("<IIff3f3f?")
KEY = Struct("<III")
SLOTS = 32  # M6 gameplay/src/hits/mod.rs MAX_CAST_RESULTS


def hit(identifier, distance, kind=1):
    return HIT.pack(kind, identifier, distance, distance / 41, distance + 0.1,
                    1, 0, -1, 0, -0.0, distance == 0)


def rank(row):
    kind, identifier, bits = KEY.unpack_from(row)
    # Finite nonnegative f32, including -0.0. Preserve total_cmp until selection.
    if bits >= 0x7f800000 and bits != 0x80000000:
        raise ValueError("invalid distance")
    return (-1 if bits == 0x80000000 else bits, kind, identifier)


def collect(rows, out, trial):
    """In-place direct insertion or deferred permutation of private output slots."""
    found = used = stores = index_stores = 0
    order = None
    for row in rows:
        key = rank(row)
        found += 1
        lo, hi = 0, used
        while lo < hi:
            mid = (lo + hi) // 2
            if rank(out[mid if order is None else order[mid]]) < key:
                lo = mid + 1
            else:
                hi = mid
        if lo == len(out):
            continue
        end = min(used, len(out) - 1)
        # A single shift is cheaper than finishing a two-slot swap.
        if trial and order is None and len(out) <= SLOTS and end - lo > 1:
            order = bytearray(range(SLOTS))
            index_stores += SLOTS
        if order is None:
            for dest in range(end, lo, -1):
                out[dest] = out[dest - 1]
                stores += 1
            slot = lo
        else:
            slot = order[end]  # Next unused slot or the evicted hit's slot.
            for dest in range(end, lo, -1):
                order[dest] = order[dest - 1]
                index_stores += 1
            order[lo] = slot
            index_stores += 1
        out[slot] = row
        stores += 1
        used = end + 1

    if order is not None:
        for start in range(used):
            if order[start] == start:
                continue
            saved = out[start]
            dst = start
            while True:
                src = order[dst]
                order[dst] = dst
                index_stores += 1
                out[dst] = saved if src == start else out[src]
                stores += 1
                if src == start:
                    break
                dst = src
    return (found, used, found - used), stores, index_stores


def delayed(rows, out, *, stack_slots=4):
    """Optional collector with k=4 (164 B) volatile-top stack staging buffer (zero heap).

    Holds volatile high-rank hits in the 4-slot stack buffer so evicted candidates
    never spill to out[]; spills the lowest-rank (most stable) buffered hit into
    its final slot if free, then finishes with minimum-write open chains + cycles.
    """
    cap = len(out)
    if cap > SLOTS:
        return collect(rows, out, False)
    if cap == 0:
        found = 0
        for row in rows:
            rank(row)
            found += 1
        return (found, 0, found), 0, 0
    found = used = stores = indices = 0
    order = bytearray()
    buf = [None] * stack_slots
    buf_free = list(range(stack_slots - 1, -1, -1))
    out_used_mask = 0
    for row in rows:
        key = rank(row)
        found += 1
        lo, hi = 0, used
        while lo < hi:
            mid = (lo + hi) // 2
            slot = order[mid]
            known = out[slot] if slot < SLOTS else buf[slot - SLOTS]
            if rank(known) < key:
                lo = mid + 1
            else:
                hi = mid
        if lo == cap:
            continue
        evicted_buf = None
        if used == cap:
            ev = order[cap - 1]
            if ev >= SLOTS:
                evicted_buf = ev - SLOTS
            else:
                out_used_mask &= ~(1 << ev)
        if evicted_buf is not None:
            b = evicted_buf
        elif buf_free:
            b = buf_free.pop()
        else:
            limit = used if used < cap else cap - 1
            spill_pos = next(i for i in range(limit) if order[i] >= SLOTS)
            b = order[spill_pos] - SLOTS
            if not (out_used_mask & (1 << spill_pos)):
                dst_out = spill_pos
            else:
                free_bits = ~out_used_mask
                dst_out = (free_bits & -free_bits).bit_length() - 1
            out[dst_out] = buf[b]
            stores += 1
            out_used_mask |= 1 << dst_out
            order[spill_pos] = dst_out
            indices += 1
        buf[b] = row
        end = min(used, cap - 1)
        order[lo:end + 1] = bytes([SLOTS + b]) + order[lo:end]
        indices += end - lo + 1
        used = end + 1

    if used:
        present = 0
        for i in range(used):
            s = order[i]
            if s < SLOTS:
                present |= 1 << s
        visited = 0
        for h in range(used):
            if present & (1 << h):
                continue
            dst = h
            while True:
                src = order[dst]
                visited |= 1 << dst
                if src >= SLOTS:
                    out[dst] = buf[src - SLOTS]
                    stores += 1
                    break
                out[dst] = out[src]
                stores += 1
                dst = src
        for start in range(used):
            if (visited >> start) & 1 or order[start] == start:
                continue
            saved = out[start]
            dst = start
            while True:
                src = order[dst]
                visited |= 1 << dst
                out[dst] = saved if src == start else out[src]
                stores += 1
                if src == start:
                    break
                dst = src
    return (found, used, found - used), stores, indices


def compare(rows, capacity):
    def oracle(row):
        kind, identifier, distance, *_ = HIT.unpack(row)
        return distance, copysign(1, distance), kind, identifier

    n = min(len(rows), capacity)
    prefix = sorted(rows, key=oracle)[:n]
    tail = [bytes([0xa5]) * HIT.size] * (capacity - n)
    out_base = [None] * n + tail
    counts, base_stores, _ = collect(rows, out_base, False)
    if counts != (len(rows), n, len(rows) - n) or out_base != prefix + tail:
        raise AssertionError((capacity, counts, out_base))
    out_perm = [None] * n + tail
    counts, _, _ = collect(rows, out_perm, True)
    if counts != (len(rows), n, len(rows) - n) or out_perm != prefix + tail:
        raise AssertionError(("perm", capacity, counts, out_perm))
    out_del = [None] * n + tail
    counts, del_stores, del_indices = delayed(rows, out_del)
    if counts != (len(rows), n, len(rows) - n) or out_del != prefix + tail:
        raise AssertionError(("delayed", capacity, counts, out_del))
    return base_stores, del_stores, del_indices


def comparison_rows():
    # M6 gameplay/tests/hits.rs crowd(MAX_CAST_RESULTS + 7), varying positions
    # in ascending body order. Ideal collinear ranks, no narrow phase replay.
    ordered = list(range(1, SLOTS + 8))
    for label, distances in (
        ("ordered crowd", ordered),
        ("interleaved crowd", ordered[::2] + ordered[1::2]),
        ("reversed crowd", ordered[::-1]),
        ("sparse pair", [2, 1]),
        ("late minimum", [2, 3, 1]),
    ):
        rows = [hit(i, x - 0.3) for i, x in enumerate(distances, 2)]
        old, new, indices = compare(rows, SLOTS)
        yield ("D7 " + label, "ShapeHit output writes", old, new,
               f"{len(rows)} modeled hits into 32 slots via k=4 (164 B) volatile-top stack-staged delayed() collector (zero heap, no 32-slot shadow array). "
               f"Excludes {indices} byte-index writes, reads, comparisons, scratch and geometry.")


def boundaries():
    hits = [hit(i, d, i % 2) for i, d in enumerate((-0., 0., 0., 0., 2**-149, 1., 2.))]
    for rows in permutations(hits):
        for capacity in range(9):
            yield rows, capacity


class CastPrefix(unittest.TestCase):
    def test_delayed_permutation_and_unwritten_tail(self):
        for rows, capacity in boundaries():
            sentinel = bytes([0xa5]) * HIT.size
            out = [sentinel] * capacity
            counts, stores, _ = delayed(iter(rows), out)
            reference = [sentinel] * capacity
            match, old, _ = collect(rows, reference, True)
            if counts != match or out != reference or stores > old:
                self.fail((rows, capacity, counts, out))

    def test_delayed_traffic(self):
        ordered = list(range(1, 40))
        for values, expected_stores in ((ordered, 32), (ordered[::-1], 63),
                                        (ordered[::2] + ordered[1::2], 60),
                                        ([2, 3, 1], 3), ([2, 3, 1, 4], 4),
                                        (list(range(2, 33)) + [1], 60)):
            rows = [hit(i, x - .3) for i, x in enumerate(values, 2)]
            out = [None] * SLOTS
            self.assertEqual(delayed(iter(rows), out)[1], expected_stores)
            self.assertEqual(out, sorted(rows, key=rank)[:SLOTS] + [None]*(SLOTS-len(rows)))

    def test_m6_list_and_zero_capacity(self):
        # M6 physics/tests/queries.rs cast_shape_all_sorts_and_keeps_the_nearest.
        rows = [hit(4, 7, 0), hit(1, 3, 0), hit(3, 1, 0), hit(9, 5)]
        for cap in range(6):
            compare(rows, cap)
        out = [None, None]
        self.assertEqual(collect(rows, out, True)[0], (4, 2, 2))
        self.assertEqual(out, [rows[2], rows[1]])
        self.assertEqual(collect(rows, [], True), ((4, 0, 4), 0, 0))

    def test_total_order_and_bitwise_witnesses(self):
        rows = [hit(0, 0.0), hit(0xffffffff, 0.0, 0), hit(12, -0.0),
                hit(12, 0.0, 0), hit(1, 2**-149), hit(2, 1.0)]
        for perm in permutations(rows):
            for cap in (1, 3, 5, 6):
                compare(perm, cap)
        for bad in (-1.0, float("inf"), float("nan")):
            with self.assertRaises(ValueError):
                collect([hit(1, bad)], [], True)

    def test_reused_buffers_and_capacity_fallback(self):
        rng = Random(707)
        for cap in (0, 1, 2, 4, 31, 32, 33, 64):
            out = [None] * cap
            for count in (97, 0, 1, 7, 32, 33, 39, 96):
                rows = [hit(i, rng.randrange(12)) for i in range(count)]
                rng.shuffle(rows)
                old, new, indices = compare(rows, cap)
                if cap > SLOTS:
                    self.assertEqual((old, 0), (new, indices))
                before = out.copy()
                collect(rows, out, True)
                self.assertEqual(out, sorted(rows, key=rank)[:cap] + before[count:])

    def test_output_and_index_costs(self):
        # k=4 (164 B) volatile-top stack-staged delayed() counts every ShapeHit write to out[].
        reverse = 39 + sum(range(32)) + 7 * 31
        self.assertEqual([(a, b) for _, _, a, b, _ in comparison_rows()],
                         [(32, 32), (210, 60), (reverse, 63), (3, 2), (5, 3)])
        self.assertEqual(compare([hit(1, 2), hit(2, 3), hit(3, 1)], 32)[:2], (5, 3))
        rows = [hit(i, x - 0.3) for i, x in enumerate(range(39, 0, -1), 2)]
        self.assertEqual(compare(rows, 32)[:2], (752, 63))


def native(query_rs):
    """Compare the exact M6 insertion function using an explicit packed witness."""
    import hashlib
    from pathlib import Path
    import subprocess
    from tempfile import TemporaryDirectory

    source = Path(query_rs).read_text(encoding="utf-8")
    start = source.index("pub(crate) fn insert_sorted<T: Copy>(")
    original = source[start:source.index("\n}", start)+2]
    if hashlib.sha256(original.encode()).hexdigest() != (
            "ab93416ac810b1df3ddd4d5da3dffd5d1c88530a2d27e2ff5bb507faf108f776"):
        raise ValueError("unexpected M6 collector")
    oracle = r"""
use std::io::{Read, Write};
type Row = [u8; 41];
fn word(r: &Row, i: usize) -> u32 { u32::from_le_bytes(r[i..i+4].try_into().unwrap()) }
fn order(a: &Row, b: &Row) -> std::cmp::Ordering {
    f32::from_bits(word(a, 8)).total_cmp(&f32::from_bits(word(b, 8)))
        .then_with(|| (word(a, 0), word(a, 4)).cmp(&(word(b, 0), word(b, 4))))
}
fn main() {
    let mut input = Vec::new();
    std::io::stdin().read_to_end(&mut input).unwrap();
    let mut bytes = &input[..];
    let mut output = std::io::stdout().lock();
    while !bytes.is_empty() {
        let (n, cap) = (bytes[0], bytes[1]);
        bytes = &bytes[2..];
        let mut out = vec![[0xa5u8; 41]; cap as usize];
        let mut used = 0;
        for _ in 0..n {
            let mut row = [0; 41];
            bytes.read_exact(&mut row).unwrap();
            insert_sorted(&mut out, &mut used, row, order);
        }
        output.write_all(&[n, used as u8, n-used as u8]).unwrap();
        for row in out { output.write_all(&row).unwrap(); }
    }
}
"""
    def cases():
        yield from boundaries()
        rng = Random(714)
        for size in (31, 32, 33, 39, 97):
            for cap in (0, 1, 2, 31, 32, 33, 64):
                for _ in range(8):
                    yield [hit(i, rng.randrange(12), i % 2) for i in range(size)], cap

    trace, expected = bytearray(), bytearray()
    for count, (rows, capacity) in enumerate(cases(), 1):
        trace.extend((len(rows), capacity))
        trace.extend(b"".join(rows))
        out = [bytes([0xa5]) * HIT.size] * capacity
        expected.extend(delayed(iter(rows), out)[0])
        expected.extend(b"".join(out))
    with TemporaryDirectory() as work:
        exe = Path(work) / "reference"
        subprocess.run(["rustc", "--edition=2021", "-O", "-", "-o", exe],
                       input=(original + oracle).encode(), check=True)
        result = subprocess.run([exe], input=trace, stdout=subprocess.PIPE, check=True)
    if result.stdout != expected:
        raise AssertionError("native prefix, counts or tail differ")
    print(f"matched {count} prefixes, {len(expected)} bytes")


if __name__ == "__main__":
    if sys.argv[1:2] == ["--native"]:
        native(*sys.argv[2:])
    else:
        unittest.main()
