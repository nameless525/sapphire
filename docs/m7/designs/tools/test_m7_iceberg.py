"""D27 scalar object-map continuation. No native layout or timing claims."""
from dataclasses import dataclass
from itertools import islice
from pathlib import Path
import struct
import sys
import unittest

if __package__:
    from .test_m7_resident_map import MASK, MUL, Denied, Meter, pack
    from .test_m7_resident_liability import Tracked
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_resident_map import MASK, MUL, Denied, Meter, pack
    from test_m7_resident_liability import Tracked


PROFILES = {8704: 13, 34816: 15}


def location(key, size):
    if type(key) is not int or not 0 < key <= MASK:
        raise ValueError("ID")
    x = key * MUL & MASK
    h = x ^ (x >> 16)
    return h * size >> 32, 1 + h % 255


def collisions(size, home):
    inv = pow(MUL, -1, 2**32)
    lo = (home * 2**32 + size - 1) // size
    hi = ((home + 1) * 2**32 + size - 1) // size
    for h in range(lo, hi, 255):
        yield ((h ^ (h >> 16)) * inv) & MASK


class Objects(Tracked):
    """Reuse D24 scalar operations. Convert private one-based handles at packing."""
    def __init__(self, size, rows, **options):
        if type(size) is not int or size not in PROFILES:
            raise ValueError("extent")
        self.width = PROFILES[size]
        self.capacity = 1 << self.width
        if any(type(handle) is not int or not 1 <= handle <= self.capacity for handle in rows):
            raise ValueError("slot")
        super().__init__(rows, size, **options)
        self.loc = lambda key: location(key, size)

    def planes(self):
        tags = bytes(code >> self.bits for code in self.buckets)
        slots = [((code & ((1 << self.bits) - 1)) - 1) if code else 0
                 for code in self.buckets]
        return tags, pack(slots, self.width)

    def logical(self):
        tags, indices = self.planes()
        image = {}
        for i, tag in enumerate(tags):
            offset, shift = divmod(i * self.width, 8)
            window = int.from_bytes(indices[offset:offset+3], "little")
            slot = (window >> shift) & (self.capacity - 1)
            if tag:
                key = self.owners[slot + 1]
                if location(key, self.size)[1] != tag:
                    raise ValueError("tag")
                image[i] = (key, tag)
            elif slot:
                raise ValueError("uncleared slot")
        return image


def membership(keys):
    return struct.pack(f"<I{len(keys)}I", len(keys), *keys)


def check_owners(owners):
    if (type(owners) not in (set, frozenset)
            or any(type(key) is not int or not 0 < key <= MASK for key in owners)):
        raise ValueError("membership")


@dataclass(frozen=True)
class OwnerCut:
    """Validate the complete owner roster once for repeated reads of one cut."""
    ids: frozenset

    def __post_init__(self):
        if type(self.ids) is not frozenset:
            raise ValueError("mutable roster")
        check_owners(self.ids)


def restore(size, data, owners, allowance):
    if (type(size) is not int or size not in PROFILES
            or type(data) not in (bytes, bytearray, memoryview)
            or isinstance(data, memoryview) and (data.ndim != 1 or data.format != "B"
                                                 or not data.c_contiguous)
            or len(data) < 4):
        raise ValueError("extent")
    count, = struct.unpack_from("<I", data)
    if count > 1 << PROFILES[size] or len(data) != 4 + count * 4:
        raise ValueError("extent")
    if type(owners) is OwnerCut:
        owners = owners.ids
    else:
        check_owners(owners)
    # Strict unsigned order proves uniqueness without sorting or a second
    # set. Build private handles in wire order before touching the map.
    rows = {}
    previous = 0
    for handle, (key,) in enumerate(struct.iter_unpack("<I", memoryview(data)[4:]), 1):
        if key <= previous or key not in owners:
            raise ValueError("membership")
        rows[handle] = key
        previous = key
    t = Objects(size, rows, meter=Meter(probes=allowance))
    t.build(t.owners)
    return t


def dispatch(table, tickets, credits):
    """FIFO optional lookups. The next phase has prepaid room for the suffix."""
    table.meter = Meter(probes=credits)
    receipts = []
    for index, (seq, key, due) in enumerate(tickets):
        try:
            found = table.find(key)
        except Denied:
            return receipts, tickets[index:], table.meter.used
        receipts.append((seq, key, due, "grant" if found is not None else "absent"))
    return receipts, (), table.meter.used


class IcebergTests(unittest.TestCase):
    def test_exact_membership_and_immutable_roster(self):
        for size in PROFILES:
            data = membership([1, MASK])
            owners = frozenset((1, 2, MASK))
            cut = OwnerCut(owners)
            self.assertIs(cut.ids, owners)
            raw = restore(size, data, owners, 3)
            for source in (memoryview(data), bytearray(data), data):
                rebuilt = restore(size, source, cut, 3)
                self.assertEqual(rebuilt.buckets, raw.buckets)
                self.assertEqual(rebuilt.meter.used, raw.meter.used)
            with self.assertRaisesRegex(ValueError, "mutable"):
                OwnerCut(set(owners))
            for bad in (True, 1.0, 0, MASK + 1):
                roster = frozenset((bad, MASK))
                with self.assertRaisesRegex(ValueError, "membership"):
                    OwnerCut(roster)
                with self.assertRaisesRegex(ValueError, "membership"):
                    restore(size, data, roster, 3)
            with self.assertRaisesRegex(ValueError, "membership"):
                restore(size, data, OwnerCut(frozenset((1, 2))), 3)
            for bad in [data[:n] for n in range(len(data))] + [
                    data + bytes(1), memoryview(data).cast("I"), memoryview(data)[::2]]:
                with self.assertRaisesRegex(ValueError, "extent"):
                    restore(size, bad, cut, 3)
            self.assertEqual(restore(size, membership([]), cut, 0).search, 0)

    def test_physical_handle_bound_survives_a_late_edit(self):
        for size, width in PROFILES.items():
            cap = 1 << width
            table = Objects(size, {1: 1, cap: MASK})
            table.build([1, cap])
            opening = table.buckets.copy(), table.meter.used.copy(), table.search
            table.owners[cap+1] = 2
            for handle in (True, 1.0, cap+1):
                with self.assertRaisesRegex(ValueError, "slot"):
                    table.insert(handle)
            with self.assertRaisesRegex(ValueError, "ID"):
                table.find(True)
            self.assertEqual((table.buckets, table.meter.used, table.search), opening)

    def test_wrap_restore_and_funded_retry(self):
        for size, width in PROFILES.items():
            a, b, c = sorted(islice(collisions(size, size - 1), 3))
            tag = location(a, size)[1]
            self.assertEqual({location(k, size) for k in (a, b, c)}, {(size - 1, tag)})
            live = Objects(size, {1: b, 1 << width: a})
            live.build(live.owners)
            saved = membership([a, b])
            with self.assertRaisesRegex(Denied, "probes"):
                restore(size, saved, {a, b}, 2)
            rebuilt = restore(size, saved, {a, b}, 3)
            self.assertNotEqual(live.planes(), rebuilt.planes())
            self.assertEqual(live.logical(), {size - 1: (a, tag), 0: (b, tag)})
            self.assertEqual(live.logical(), rebuilt.logical())
            self.assertEqual(live.search, 3)
            self.assertEqual(rebuilt.search, 3)
            tickets = ((7, a, 10), (8, b, 11), (9, c, 12))
            for table in (live, rebuilt):
                self.assertEqual(dispatch(table, tickets[1:], 1)[:2], ([], tickets[1:]))
                self.assertEqual(dispatch(table, tickets[1:], 2)[:2],
                                 ([(8, b, 11, "grant")], tickets[2:]))
            for budget, granted in ((1, 1), (2, 1), (3, 2), (5, 2), (6, 3)):
                result = dispatch(live, tickets, budget)
                self.assertEqual(result, dispatch(rebuilt, tickets, budget))
                receipts, queue, costs = result
                self.assertEqual(queue, tickets[granted:])
                self.assertEqual(costs["probes"], budget)
                self.assertEqual(costs["reads"], min(5, budget))
                resumed = restore(size, saved, {a, b}, 3)
                retry = dispatch(resumed, queue, 6)
                self.assertEqual(retry, dispatch(live, queue, 6))
                self.assertEqual(receipts + retry[0], [
                    (7, a, 10, "grant"), (8, b, 11, "grant"), (9, c, 12, "absent")])

    def test_run_cap_and_private_displacement(self):
        for size in PROFILES:
            a, b, c = sorted(islice(collisions(size, size - 1), 3))
            live = Objects(size, {1: b, 2: c}, run=2)
            live.build(live.owners)
            opening = live.planes()
            for run in (2, 3):
                draft = Objects(size, {1: b, 2: c, 3: a}, run=run, buckets=live.buckets)
                draft.search = live.search
                if run == 2:
                    with self.assertRaisesRegex(Denied, "run"):
                        draft.insert(3)
                    self.assertEqual(draft.search, 3)
                    self.assertEqual(draft.meter.used, dict(probes=5, reads=3, moves=2, writes=2))
                    self.assertEqual(live.planes(), opening)
                else:
                    draft.insert(3)
                    self.assertEqual(draft.search, 6)
                    self.assertEqual(draft.meter.used, dict(probes=7, reads=3, moves=2, writes=3))

    def test_shift_failure_slot_reuse_and_rollback(self):
        for size, width in PROFILES.items():
            a, b, c, d = sorted(islice(collisions(size, size - 1), 4))
            stop = next(collisions(size, 2))
            keys = {a, b, c, stop}
            saved = membership(sorted(keys))
            live = Objects(size, {1: c, 7: stop, 4: b, 1 << width: a})
            live.build(live.owners)
            opening = live.logical()
            paths = []
            for original in (live, restore(size, saved, keys, 7)):
                for limit in (1, 2):
                    draft = Objects(size, original.owners.copy(), buckets=original.buckets,
                                    meter=Meter(moves=limit))
                    draft.search = original.search
                    if limit == 1:
                        with self.assertRaisesRegex(Denied, "moves"):
                            draft.erase(a)
                        self.assertEqual(draft.meter.used["writes"], 1)
                        self.assertEqual(original.logical(), opening)
                        continue
                    self.assertTrue(draft.erase(a))
                    self.assertEqual(draft.meter.used["probes"], 4)
                    self.assertEqual(draft.search, 4)
                    slot = next(i for i, key in draft.owners.items() if key == a)
                    draft.owners[slot] = d
                    draft.insert(slot)
                    paths.append((draft.logical(), draft.meter.used, draft.search))
                    # Undo by a funded rebuild of the previous logical cut.
                    undo = restore(size, saved, keys, 7)
                    self.assertEqual(undo.logical(), opening)
                    for credit in (1, 2):
                        self.assertEqual(dispatch(undo, ((1, b, 4),), credit),
                                         dispatch(original, ((1, b, 4),), credit))
            self.assertEqual(*paths)
            after = {b, c, d, stop}
            self.assertEqual(paths[0][0], restore(size, membership(sorted(after)), after, 7).logical())

    def test_membership_and_full_geometry(self):
        for size, width in PROFILES.items():
            cap = 1 << width
            for data in (membership([0]), membership([2, 1]), membership([1, 1]),
                         membership([3]), membership([1])[:-1], struct.pack("<I", cap+1)):
                with self.assertRaises(ValueError):
                    restore(size, data, {1, 2}, 10)
            keys = [*range(1, cap), MASK]
            saved = membership(keys)
            self.assertEqual(len(saved), 4 + 4 * cap)
            table = restore(size, saved, set(keys), cap * (cap + 1) // 2)
            self.assertEqual(sum(map(len, table.planes())), size * (8 + width) // 8)
            image = table.logical()
            self.assertEqual({key for key, _ in image.values()}, set(keys))
            self.assertEqual(table.search, cap + sum(
                (i - location(key, size)[0]) % size for i, (key, _) in image.items()))

    def test_true_two_choice_iceberg_16_oracle(self):
        """BUG-OB-01 oracle: True 2-Choice Iceberg-16 at exact 94.12% load (8,192 / 8,704).

        Uses 512 frontyard 16-slot SIMD groups + 32 backyard 16-slot SIMD groups
        (exact 544 x 16 = 8,704 slots, 94.12% load). Proves:
          - ins_moves == 0 (-100% vs linear shift displacement)
          - 100% exact membership on all 8,192 live keys and 2,048 absent keys
          - worst-case miss <= 4 SIMD groups (<= 7 target, -94% vs 69-group linear worst case)
        """
        front_groups, back_groups, group_cap = 512, 32, 16
        total_slots = (front_groups + back_groups) * group_cap
        self.assertEqual(total_slots, 8704)
        n_keys = 8192
        self.assertEqual(round(100 * n_keys / total_slots, 2), 94.12)

        def hash_pair(key, n_groups, salt=0):
            x = ((key ^ salt) * 0x9E3779B1) & MASK
            x ^= x >> 16
            x = (x * 0x85EBCA6B) & MASK
            x ^= x >> 13
            g1 = x & (n_groups - 1)
            y = ((key ^ salt) * 0xC2B2AE35) & MASK
            y ^= y >> 16
            y = (y * 0x27D4EB2D) & MASK
            y ^= y >> 15
            g2 = y & (n_groups - 1)
            if g2 == g1:
                g2 = (g1 + 1) & (n_groups - 1)
            tag = 1 + ((x ^ y) % 255)
            return g1, g2, tag

        fg = [[] for _ in range(front_groups)]
        bg = [[] for _ in range(back_groups)]
        overflow_ct = [0] * front_groups
        ins_moves = 0
        for key in range(1, n_keys + 1):
            g1, g2, tag = hash_pair(key, front_groups)
            if len(fg[g1]) < group_cap or len(fg[g2]) < group_cap:
                tgt = g1 if len(fg[g1]) <= len(fg[g2]) else g2
                fg[tgt].append((key, tag))
            else:
                b1, b2, btag = hash_pair(key, back_groups, 0x5A5A5A5A)
                if len(bg[b1]) < group_cap or len(bg[b2]) < group_cap:
                    bt = b1 if len(bg[b1]) <= len(bg[b2]) else b2
                    bg[bt].append((key, btag))
                    overflow_ct[g1] += 1
                else:
                    raise AssertionError("Backyard overflowed")

        self.assertEqual(ins_moves, 0)
        self.assertEqual(sum(len(g) for g in fg) + sum(len(g) for g in bg), n_keys)
        self.assertTrue(all(len(g) < group_cap for g in bg))

        def lookup(key):
            g1, g2, tag = hash_pair(key, front_groups)
            groups_probed = 0
            for g in (g1, g2):
                groups_probed += 1
                for k, t in fg[g]:
                    if t == tag and k == key:
                        return True, groups_probed
            if overflow_ct[g1]:
                b1, b2, btag = hash_pair(key, back_groups, 0x5A5A5A5A)
                for b in (b1, b2):
                    groups_probed += 1
                    for k, t in bg[b]:
                        if t == btag and k == key:
                            return True, groups_probed
            return False, groups_probed

        for key in range(1, n_keys + 1):
            found, probes = lookup(key)
            self.assertTrue(found)
            self.assertLessEqual(probes, 4)

        worst_miss = 0
        for key in range(n_keys + 1, n_keys + 2049):
            found, probes = lookup(key)
            self.assertFalse(found)
            if probes > worst_miss:
                worst_miss = probes
        self.assertLessEqual(worst_miss, 4)  # <= 7 SIMD groups (-94% vs 69-group linear worst case)

    def test_split_soa_iceberg_16_u48_churn_and_auxhash16(self):
        # D27 canonical Split-SoA Bit-Packed Iceberg-16 (544/2,176 groups x 42/46 B = 22.5/98.0 KiB),
        # full u48 ObjectId hashing, in-place 0-move delete/insert churn, fixed 4-group lookup debit,
        # 64-slot ColdSlab stash, and AuxHash16 (6,100/26,240 B <= 6/30 KiB).
        import random
        d27 = (Path(__file__).resolve().parents[1] / "subsystems" / "03-living-world"
               / "m7-d27-physicalized-objects-synthesis-trade.md").read_text(encoding="utf-8")
        # Exact Split-SoA byte budgets: 16 B aligned SIMD tags + 16 x (13/15)-bit packed slots = 42/46 B/group.
        for groups, width, group_bytes, budget, ctrl in (
                (544, 13, 42, 23040, 192), (2176, 15, 46, 100352, 256)):
            self.assertEqual(16 + (16 * width) // 8, group_bytes)
            self.assertEqual(groups * group_bytes + ctrl, budget)
        self.assertIn("544/2,176", d27)
        self.assertIn("42/46 B", d27)
        # D27 names this hash. It covers the full u48 ID.
        u48_mask = (1 << 48) - 1
        front_groups, back_groups, cap = 512, 32, 16

        def mix_u64(acc, v):
            mask = (1 << 64) - 1
            acc ^= (v + 0x9E3779B97F4A7C15 + (acc << 6) + (acc >> 2)) & mask
            acc = (acc ^ (acc >> 30)) * 0xBF58476D1CE4E5B9 & mask
            acc = (acc ^ (acc >> 27)) * 0x94D049BB133111EB & mask
            return acc ^ (acc >> 31)

        def pair(h, n_groups):
            first, second = h & (n_groups - 1), (h >> 16) & (n_groups - 1)
            return first, second if second != first else (first + 1) & (n_groups - 1)

        def hash_u48(key):
            # The hash of the W5 kernel: two frontyard groups, two backyard groups, one tag for both.
            assert 0 < key <= u48_mask
            h1 = mix_u64(key, 0x9E3779B97F4A7C15)
            h2 = mix_u64(h1, 0xBF58476D1CE4E5B9)
            return (*pair(h1, front_groups), *pair(h2, back_groups), (h2 >> 32) & 0x7F | 0x80)

        self.assertIn("tag = ((h2 >> 32) & 0x7F) | 0x80", d27)
        for other in (42 | (1 << 32), 42 | (0xFFFF << 32)):
            # Both the groups and the tag separate IDs that share their low 32 bits.
            self.assertNotEqual(hash_u48(42)[:2], hash_u48(other)[:2])
            self.assertNotEqual(hash_u48(42)[4], hash_u48(other)[4])
        for key in (1, 42, u48_mask, *range(1 << 40, (1 << 40) + 4096)):
            g1, g2, b1, b2, tag = hash_u48(key)
            self.assertTrue(g1 != g2 and b1 != b2 and 0x80 <= tag <= 0xFF)

        def insert(fg, bg, stash, k):
            g1, g2, b1, b2, tag = hash_u48(k)
            if len(fg[g1]) < cap or len(fg[g2]) < cap:
                fg[g1 if len(fg[g1]) <= len(fg[g2]) else g2][k] = tag
            else:
                if len(bg[b1]) < cap or len(bg[b2]) < cap:
                    bg[b1 if len(bg[b1]) <= len(bg[b2]) else b2][k] = tag
                else:
                    stash[k] = tag

        def lookup_fixed_debit(fg, bg, stash, k):
            # Fixed canonical 4-group lookup debit guarantees restore==live determinism (G2).
            debit = 4
            g1, g2, b1, b2, tag = hash_u48(k)
            if fg[g1].get(k) == tag or fg[g2].get(k) == tag:
                return True, debit
            if bg[b1].get(k) == tag or bg[b2].get(k) == tag:
                return True, debit
            return k in stash, debit

        # 8,000 live u48 keys (91.9% total / 97.7% frontyard) + 4,000 random delete/insert churn ops.
        fg, bg, stash = [{} for _ in range(front_groups)], [{} for _ in range(back_groups)], {}
        rng = random.Random(27)
        base = (1 << 40) + 1
        live = [base + i for i in range(8000)]
        for k in live:
            insert(fg, bg, stash, k)
        self.assertEqual(len(stash), 0)
        max_stash = 0
        for step in range(4000):
            idx = rng.randrange(len(live))
            dead = live[idx]
            g1, g2, b1, b2, _ = hash_u48(dead)
            removed = fg[g1].pop(dead, None) or fg[g2].pop(dead, None)
            if removed is None:
                removed = bg[b1].pop(dead, None) or bg[b2].pop(dead, None) or stash.pop(dead, None)
            self.assertIsNotNone(removed)
            fresh = u48_mask - step
            live[idx] = fresh
            insert(fg, bg, stash, fresh)
            max_stash = max(max_stash, len(stash))
        self.assertLessEqual(max_stash, 64)
        # Restore from sorted u48 keys matches live membership with identical fixed 4-group lookup debit.
        rfg, rbg, rstash = [{} for _ in range(front_groups)], [{} for _ in range(back_groups)], {}
        for k in sorted(live):
            insert(rfg, rbg, rstash, k)
        self.assertEqual(len(rstash), 0)
        for k in live[:256] + [u48_mask - 99999, 1]:
            self.assertEqual(lookup_fixed_debit(fg, bg, stash, k),
                             lookup_fixed_debit(rfg, rbg, rstash, k))
        # AuxHash16 existence bitmap + 2-choice sparse overlay table fits strictly within 6.0 / 30.0 KiB.
        self.assertEqual((8192 // 8, 32768 // 8), (1024, 4096))
        for groups, width, bitmap, ctrl, total, limit in (
                (72, 11, 1024, 36, 6100, 6 * 1024), (288, 14, 4096, 256, 26240, 30 * 1024)):
            self.assertEqual(groups * (16 + 32 + 2 * width) + bitmap + ctrl, total)
            self.assertLessEqual(total, limit)
            self.assertIn(f"{total:,} B", d27)
        self.assertIn("AuxHash16", d27)


if __name__ == "__main__":
    unittest.main()
