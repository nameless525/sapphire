"""D24 private rebuild after v1 binding validation. Python words model packed fields.

The counters cover the rebuild kernel. Oracle allocations, input validation and
packing the result for comparison are outside the native kernel's ledger.
"""
from itertools import permutations, product
from pathlib import Path
from random import Random
import sys
from typing import NamedTuple
import unittest
from unittest.mock import patch

if __package__:
    from .test_m7_resident_map import (
        CAP, DA, MASK, MC, Denied, Meter, Projection, colliders, location, pack, restore)
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_resident_map import (
        CAP, DA, MASK, MC, Denied, Meter, Projection, colliders, location, pack, restore)


def reserve(size, n):
    if type(size) is not int or size < 2 or type(n) is not int:
        raise ValueError("extent")
    capacity = CAP.get(size, size - 1)
    if not 0 <= n <= capacity:
        raise ValueError("extent")
    extractions = max(0, n - 1)
    steps = (n // 2 + extractions) * max(0, n.bit_length() - 1)
    return dict(probes=3*steps + 2*extractions + 2*n + 2*size,
                reads=capacity + 3*steps + 2*n,
                writes=n + 2*steps + 2*extractions + 3*size)


class Image(NamedTuple):
    words: list
    spill: int
    longest: int
    search: int
    used: dict


def bulk(owners, size, *, homes=None, run=None, search_cap=None, budget=None, repair=None):
    """Input is an immutable set of verified one-based slot -> unsigned ID bindings."""
    if type(owners) is not dict or any(type(slot) is not int for slot in owners):
        raise ValueError("binding")
    n = len(owners)
    charge = reserve(size, n)
    limits = Meter(**charge).limits
    capacity = CAP.get(size, size - 1)
    if homes is not None and (type(homes) is not tuple
                              or any(type(h) is not int or not 0 <= h < size for h in homes)):
        raise ValueError("home")
    if repair is None:
        repair = size == DA
    elif type(repair) is not bool:
        raise ValueError("sift")
    if run is not None and (type(run) is not int or not 1 <= run <= capacity):
        raise ValueError("run")
    if search_cap is not None and (type(search_cap) is not int or not 0 <= search_cap < 2**64):
        raise ValueError("search")
    if budget is not None:
        if type(budget) is not dict or budget.keys() != charge.keys():
            raise ValueError("budget")
        for kind, amount in charge.items():
            if type(budget.get(kind)) is not int or not 0 <= budget[kind] < 2**64:
                raise ValueError("budget")
            if budget[kind] < amount:
                raise Denied(kind)
        for kind, amount in charge.items():
            budget[kind] -= amount

    # Keep the full prepaid reservation. Local counters debit each access
    # before it happens without repeating the general map's dictionary lookups.
    max_reads, max_probes, max_writes = limits["reads"], limits["probes"], limits["writes"]
    probes = reads = writes = 0
    bits = capacity.bit_length()
    # Poison every vacancy to catch reliance on pre-cleared storage.
    words = [None] * size

    def write(index, value):
        nonlocal writes
        if writes >= max_writes:
            raise Denied("writes")
        writes += 1
        words[index] = value

    base = size - n
    cursor = base
    for slot in range(1, capacity + 1):
        if reads >= max_reads:
            raise Denied("reads")
        reads += 1
        if slot in owners:
            write(cursor, slot)
            cursor += 1
    if cursor != size:
        raise ValueError("slot")

    def entry(i):
        nonlocal probes, reads
        if probes >= max_probes:
            raise Denied("probes")
        if reads >= max_reads:
            raise Denied("reads")
        probes += 1
        reads += 1
        slot = words[base + i]
        key = owners[slot]
        if homes is None:
            home, bit = location(key, size)
        else:
            if type(key) is not int or not 0 < key < MASK or key > len(homes):
                raise ValueError("ID")
            home, bit = homes[key-1], 0
        return home, key, slot, bit

    def swap(i, j):
        nonlocal probes
        if probes+2 > max_probes:
            raise Denied("probes")
        probes += 2
        left, right = words[i], words[j]
        write(i, right)
        write(j, left)

    def sink(i, end):
        if 2*i + 1 >= end:
            return
        # Carry this one parent until it reaches its final position. Each
        # promoted child leaves the next hole. The full unsigned ID breaks
        # home ties. Equal IDs are adjacent and rejected in the next pass.
        start, parent = i, entry(i)
        while 2*i + 1 < end:
            child = 2*i + 1
            best = entry(child)
            if child + 1 < end:
                right = entry(child + 1)
                if right > best:
                    child, best = child + 1, right
            if (not repair or i == start) and parent >= best:
                break
            write(base + i, best[2])
            i = child
        if i != start:
            # The first promoted child beat the parent. DA can descend
            # to a leaf and repair upward without ever rereading that
            # first winner. Over d levels at most 1+2d+(d-1) reads per
            # channel and d+(d-1)+1 writes fit the original reservation.
            while repair and (i-1)//2 > start:
                above = (i-1)//2
                promoted = entry(above)
                if promoted >= parent:
                    break
                write(base + i, promoted[2])
                i = above
            write(base + i, parent[2])

    for i in reversed(range(n // 2)):
        sink(i, n)
    for end in reversed(range(1, n)):
        swap(base, base + end)
        sink(0, end)

    z, last = -1, None
    for i in range(n):
        home, key, _, _ = entry(i)
        if key == last:
            raise ValueError("duplicate")
        last = key
        z = max(home, z + 1)
    spill = max(0, z + 1 - size)
    y = spill - 1
    cursor = prefix = streak = longest = search = 0
    for i in range(n):
        home, _, slot, bit = entry(i)  # Read before clobbering the current tail word.
        y = max(home, y + 1)
        search += 1 + y - home
        dst = y - spill
        assert cursor <= dst <= base + i
        if cursor < dst:
            streak = 0
        while cursor < dst:
            write(cursor, 0)
            cursor += 1
        write(dst, slot | bit << bits)
        cursor += 1
        streak += 1
        if streak == cursor:
            prefix = streak
        longest = max(longest, streak)
    if cursor == size:
        longest = max(longest, prefix + streak)
    while cursor < size:
        write(cursor, 0)
        cursor += 1

    if run is not None and longest > run:
        raise Denied("run")
    if search_cap is not None and search > search_cap:
        raise Denied("search")
    if spill:
        for left, end in ((0, size), (0, spill), (spill, size)):
            for offset in range((end - left) // 2):
                swap(left + offset, end - 1 - offset)
    used = dict(probes=probes, reads=reads, moves=0, writes=writes)
    return Image(words, spill, longest, search, used)


class BulkTests(unittest.TestCase):
    def test_numeric_aliases_and_malformed_synthetic_homes(self):
        for bad in ({True: 1}, {1.0: 1}, {1: True}, {1: 1.0}, {1: 0}, {1: MASK}):
            with self.assertRaises(ValueError):
                bulk(bad, 5, homes=(1,))
        for homes in ((), (True,), (1.0,), (-1,), (5,)):
            with self.assertRaises(ValueError):
                bulk({1: 1}, 5, homes=homes)

    def test_each_private_counter_remains_a_hard_stop(self):
        # Deliberately understate the physical bound inside the test.
        # Even a broken preflight must stop at the exact last access.
        owners = {3: 1, 1: 2, 4: 3, 2: 4}
        args = dict(owners=owners, size=5, homes=(4, 4, 0, 0))
        paid = reserve(5, 4)
        image = bulk(**args)
        for kind in paid:
            exact = dict(paid, **{kind: image.used[kind]})
            with patch.object(sys.modules[__name__], "reserve", return_value=exact):
                self.assertEqual(bulk(**args), image)
                exact[kind] -= 1
                budget = exact.copy()
                with self.assertRaisesRegex(Denied, kind):
                    bulk(**args, budget=budget)
                self.assertFalse(any(budget.values()))

    def test_deep_repair_and_partial_final_levels(self):
        rng = Random(2407)
        for n in (7, 8, 9, 31, 32, 33, 127, 128, 129):
            size = n+13
            for homes in ((size-1,)*n, tuple(rng.randrange(size) for _ in range(n))):
                slots = rng.sample(range(1, size), n)
                owners = {slot: key for key, slot in enumerate(slots, 1)}
                scalar = Projection(owners, size, homes=homes)
                expected = scalar.build(slots)
                probes = scalar.meter.used["probes"]
                for repair in (False, True):
                    bound = reserve(size, n)
                    image = bulk(owners, size, homes=homes, search_cap=probes,
                                 budget=bound, repair=repair)
                    self.assertEqual((image.words, image.search), (expected, probes))
                    self.assertFalse(any(bound.values()))
                    with self.assertRaisesRegex(Denied, "search"):
                        bulk(owners, size, homes=homes, search_cap=probes-1, repair=repair)

    def test_all_cyclic_homes_and_slot_orders(self):
        for size in range(2, 6):
            for n in range(size):
                for homes in product(range(size), repeat=n):
                    for ids in permutations(range(1, n + 1)):
                        owners = dict(enumerate(ids, 1))
                        ref = Projection(owners, size, homes=homes)
                        expected = ref.build(sorted(owners, key=owners.get))
                        image = bulk(owners, size, homes=homes)
                        repaired = bulk(owners, size, homes=homes, repair=True)
                        self.assertEqual(repaired[:-1], image[:-1])
                        self.assertEqual(image.words, expected)
                        self.assertEqual(image.search, ref.meter.used["probes"])
                        occupied = "".join("x" if word else "." for word in expected)
                        self.assertEqual(image.longest, max(map(len, (occupied*2).split("."))))
                        self.assertEqual(image.spill, sum(
                            1 for i, slot in enumerate(expected) if slot and homes[ids[slot-1]-1] > i))

    def test_budget_and_logical_denials_keep_opening(self):
        # Homes 4,4,0 in five buckets give [4,0,1]. The shifted run crosses zero too.
        owners = {3: 1, 1: 2, 4: 3}
        args = dict(owners=owners, size=5, homes=(4, 4, 0))
        paid = reserve(5, 3)
        opening = Projection(owners, 5, homes=args["homes"])
        opening.build([3, 4])
        before = opening.buckets.copy()
        for kind in paid:
            budget = dict(paid)
            budget[kind] -= 1
            initial = budget.copy()
            with self.assertRaisesRegex(Denied, kind):
                bulk(**args, budget=budget)
            self.assertEqual(initial, budget)
        for bad in (dict(run=0), dict(run=5), dict(run=True), dict(search_cap=-1),
                    dict(search_cap=2**64), dict(search_cap=float("nan"))):
            with self.assertRaises(ValueError):
                bulk(**args, **bad)
        for invalid in (None, True, float("nan"), 2**64):
            initial = dict(paid, writes=invalid)
            budget = initial.copy()
            with self.assertRaisesRegex(ValueError, "budget"):
                bulk(**args, budget=budget)
            self.assertEqual(initial, budget)
        for invalid in (dict(paid, probe=7), dict(paid, moves=0), {"probes": paid["probes"]}):
            before_debit = invalid.copy()
            with self.assertRaisesRegex(ValueError, "budget"):
                bulk(**args, budget=invalid)
            self.assertEqual(invalid, before_debit)
        for kind, limits in (("run", dict(run=2)), ("search", dict(search_cap=4))):
            budget = paid.copy()
            with self.assertRaisesRegex(Denied, kind):
                opening.buckets = bulk(**args, budget=budget, **limits).words
            self.assertFalse(any(budget.values()))
            self.assertEqual(opening.buckets, before)
        ok = bulk(**args, budget=paid, run=3, search_cap=5)
        self.assertEqual((ok.search, ok.longest, ok.spill), (5, 3, 1))
        self.assertFalse(any(paid.values()))

    def test_packed_restore_and_next_admission(self):
        for size in (MC, DA):
            cap = CAP[size]
            # Mix both ID partitions and H2 bits, sparse bindings and the last legal slot.
            a, b = sorted(next(colliders(size, size - 1, bit)) for bit in (0, 1))
            c, d = list(colliders(size, 0))[:2]
            mixed = next(colliders(size, *location(1, size)))
            owners = {cap: b, 2: a, 17: c, 4: 1, 13: MASK - 1, 3: mixed}
            slots = [13, 17, 3, 2, cap, 4]
            bits = cap.bit_length()
            scalar = restore(size, [owners[s] for s in slots], pack(slots, bits), owners)
            image = bulk(owners, size)
            self.assertEqual(image.search, scalar.meter.used["probes"])
            self.assertEqual(pack(image.words, bits+1), pack(scalar.buckets, bits+1))
            states = []
            for words in (scalar.buckets, image.words):
                t = Projection(owners.copy(), size, buckets=words, meter=Meter(probes=1))
                self.assertEqual(t.find(a), size - 1)
                t.meter = Meter(probes=1)
                with self.assertRaisesRegex(Denied, "probes"):
                    t.find(b)
                t.meter = Meter()
                self.assertTrue(t.erase(a))
                t.owners[2] = d
                t.insert(2)
                states.append((pack(t.buckets, bits+1), t.meter.used))
            self.assertEqual(*states)
            for bad in ({0: 1}, {cap + 1: 1}, {1: 0}, {1: MASK}, {1: a, 2: a}):
                with self.assertRaises(ValueError):
                    bulk(bad, size)

    def test_capacity_collision_and_wide_search(self):
        # Known full runs, avoiding billions of oracle insertions. All keys are legal Meso.
        for size, start in ((MC, MC - 1), (DA, DA - 6)):
            n = CAP[size]
            keys = []
            search = 0
            for home in range(start, size):
                group = list(colliders(size, home))
                if size == DA:
                    group.extend(colliders(size, home, 1))
                for key in sorted(group)[:n-len(keys)]:
                    search += 1 + start + len(keys) - home
                    keys.append(key)
            self.assertEqual(len(keys), n)
            owners = dict(enumerate(reversed(keys), 1))
            expected = [0] * size
            for rank, key in enumerate(keys):
                bit = location(key, size)[1]
                expected[(start + rank) % size] = (n - rank) | bit << n.bit_length()
            bound = reserve(size, n)
            budget = bound.copy()
            image = bulk(owners, size, run=n, search_cap=search, budget=budget)
            self.assertFalse(any(budget.values()))
            self.assertEqual((image.search, image.longest), (search, n))
            self.assertLessEqual(image.used["probes"], bound["probes"])
            self.assertLess(bound["probes"], search)
            self.assertEqual(pack(image.words, n.bit_length()+1), pack(expected, n.bit_length()+1))
            self.assertEqual(search, 312_512_500 if size == MC else 4_999_816_593)


if __name__ == "__main__":
    unittest.main()
