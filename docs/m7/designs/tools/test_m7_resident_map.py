"""D24 canonical resident map. Scalar work counters, no timing claims."""
from itertools import permutations, product
import unittest


MC, DA = 30_208, 120_832
CAP = {MC: 25_000, DA: 100_000}
MASK = 2**32 - 1
MUL = 0x9E3779B9


def location(key, size):
    if type(key) is not int or not 0 < key < MASK:
        raise ValueError("ID")
    x = key * MUL & MASK
    h = x ^ (x >> 16)
    return h * size >> 32, h & 1


def colliders(size, home, bit=0):
    """Invert the v1 permutation on one home/fingerprint interval."""
    inv = pow(MUL, -1, 2**32)
    lo = (home * 2**32 + size - 1) // size
    hi = ((home + 1) * 2**32 + size - 1) // size
    for h in range(lo + (lo ^ bit) % 2, hi, 2):
        key = ((h ^ (h >> 16)) * inv) & MASK
        if 2**31 <= key < MASK:
            yield key


def pack(words, bits):
    out = bytearray()
    value = count = 0
    for word in words:
        if not 0 <= word < 1 << bits:
            raise ValueError("range")
        value |= word << count
        count += bits
        while count >= 8:
            out.append(value & 255)
            value >>= 8
            count -= 8
    if count:
        out.append(value)
    return bytes(out)


class Denied(Exception):
    pass


def restore(size, ids, column, owners, **limits):
    if type(size) is not int or size not in CAP:
        raise ValueError("extent")
    # Never accept a prefilled map or a substitute home function on restore.
    if limits.keys() - {"meter", "run"}:
        raise ValueError("work limit")
    bits = CAP[size].bit_length()
    if (type(column) not in (bytes, bytearray, memoryview)
            or isinstance(column, memoryview) and (column.ndim != 1 or column.format != "B"
                                                   or not column.c_contiguous)
            or len(ids) > CAP[size] or len(column) != (len(ids) * bits + 7) // 8):
        raise ValueError("extent")
    if (type(owners) is not dict or len(owners) != len(ids)
            or any(type(slot) is not int or type(key) is not int for slot, key in owners.items())):
        raise ValueError("binding")
    rows = {}
    mask = (1 << bits) - 1
    for index, key in enumerate(ids):
        if type(key) is not int or not 0 < key < MASK:
            raise ValueError("ID")
        # Eight entries always end on a byte boundary. The final slice is
        # clipped to the validated extent, including an incomplete group.
        if not index % 8:
            offset = index // 8 * bits
            value = int.from_bytes(column[offset:offset + bits], "little")
        slot = value & mask
        value >>= bits
        if not 1 <= slot <= CAP[size] or slot in rows:
            raise ValueError("slot")
        rows[slot] = key
    # Every complete slot was consumed above. Only the padding can differ
    # from repacking those same slots. Do not allocate a second column.
    tail = (len(ids) * bits) % 8
    if (tail and column[-1] >> tail) or owners != rows:
        raise ValueError("binding")
    table = Projection(rows, size, **limits)
    # The canonical build already needs unsigned ID order. Check adjacent
    # IDs there before the first debit, without a second pass over the input
    # or a separate set containing the entire population.
    order = sorted(rows, key=rows.get)
    previous = 0
    for slot in order:
        key = rows[slot]
        if key == previous:
            raise ValueError("binding")
        previous = key
    table.build(order)
    return table


class Meter:
    def __init__(self, **limits):
        self.used = dict(probes=0, reads=0, moves=0, writes=0)
        if any(name not in self.used or type(value) is not int or not 0 <= value < 2**64
               for name, value in limits.items()):
            raise ValueError("work limit")
        self.limits = dict.fromkeys(self.used, 2**64 - 1)
        self.limits.update(limits)

    def charge(self, kind):
        used = self.used[kind]
        if used >= self.limits[kind]:
            raise Denied(kind)
        self.used[kind] = used + 1


class Projection:
    """Private copy for the oracle. Slots and unique bindings are WS5-validated."""
    def __init__(self, owners, size=MC, *, homes=None, run=None, buckets=None, meter=None):
        self.size = size
        self.bits = CAP.get(size, size - 1).bit_length()
        self.capacity = getattr(self, "capacity", CAP.get(size, size - 1))
        self.run = run if run is not None else self.capacity
        if type(self.run) is not int or not 1 <= self.run <= self.capacity:
            raise ValueError("run")
        if meter is not None and not isinstance(meter, Meter):
            raise ValueError("work limit")
        self.buckets = list(buckets) if buckets is not None else [0] * size
        self.owners = owners
        self.meter = Meter() if meter is None else meter
        self.loc = (lambda k: (homes[k - 1], 0)) if homes else (lambda k: location(k, size))

    def probe(self, i):
        self.meter.charge("probes")
        return self.buckets[i]

    def binding(self, code):
        self.meter.charge("reads")
        slot = code & ((1 << self.bits) - 1)
        if not 1 <= slot <= self.capacity:
            raise ValueError("binding")
        try:
            key = self.owners[slot]
        except (KeyError, IndexError):
            raise ValueError("binding") from None
        # The fingerprint check and displacement use the same full ID hash.
        home, bit = self.loc(key)
        if bit != code >> self.bits:
            raise ValueError("binding")
        return key, home

    def write(self, i, code):
        self.meter.charge("writes")
        self.buckets[i] = code

    def find(self, key):
        i, bit = self.loc(key)
        while (code := self.probe(i)):
            if bit == code >> self.bits and self.binding(code)[0] == key:
                return i
            i = (i + 1) % self.size
        return None

    def check_run(self, hole):
        if self.run == self.capacity:
            return
        length = 1
        for step in (-1, 1):
            j = (hole + step) % self.size
            while self.probe(j):
                length += 1
                if length > self.run:
                    raise Denied("run")
                j = (j + step) % self.size

    def insert(self, slot):
        if type(slot) is not int or not 1 <= slot <= self.capacity:
            raise ValueError("slot")
        self.meter.charge("reads")
        key = self.owners[slot]
        home, bit = self.loc(key)
        code = slot | (bit << self.bits)
        i = home
        while (other := self.probe(i)):
            old, old_home = self.binding(other)
            if (key < old if home == old_home else
                    (i - home) % self.size > (i - old_home) % self.size):
                self.meter.charge("moves")
                self.write(i, code)
                key, home, code = old, old_home, other
            i = (i + 1) % self.size
        self.check_run(i)
        self.write(i, code)

    def erase(self, key, *, ordered=True):
        hole = self.find(key)
        if hole is None:
            return False
        j = (hole + 1) % self.size
        while (code := self.probe(j)):
            _, home = self.binding(code)
            if ordered and home == j:
                break
            if (hole - home) % self.size < (j - home) % self.size:
                self.meter.charge("moves")
                self.write(hole, code)
                hole = j
            j = (j + 1) % self.size
        self.write(hole, 0)
        return True

    def build(self, slots):
        for slot in slots:
            self.insert(slot)
        return self.buckets


class ResidentMapTests(unittest.TestCase):
    def test_restore_cannot_seed_a_second_copy_or_bypass_work_limits(self):
        for size in (MC, DA):
            owners = {1: 1}
            column = pack(owners, CAP[size].bit_length())
            opening = Projection(owners, size).build([1])
            for bad in (dict(buckets=opening), dict(homes=(0,)), dict(meter=False),
                        dict(meter={}), dict(meter=0)):
                with self.assertRaisesRegex(ValueError, "work limit"):
                    restore(size, [1], column, owners, **bad)
            self.assertEqual(sum(bool(code) for code in opening), 1)

    def test_group_boundaries_and_duplicate_across_groups(self):
        for size, cap in CAP.items():
            bits = cap.bit_length()
            for n in range(8, 25):
                slots = list(range(cap, cap - n, -1))
                ids = list(range(n, 0, -1))
                column = pack(slots, bits)
                owners = dict(zip(slots, ids))
                expected = Projection(owners, size)
                expected.build(reversed(slots))
                for data in (column, memoryview(column), bytearray(column)):
                    image = restore(size, ids, data, owners)
                    self.assertEqual(image.buckets, expected.buckets)
                    self.assertEqual(image.meter.used, expected.meter.used)
                ids[-1] = ids[0]
                owners[slots[-1]] = ids[0]
                meter = Meter()
                with self.assertRaisesRegex(ValueError, "binding"):
                    restore(size, ids, column, owners, meter=meter)
                self.assertFalse(any(meter.used.values()))

    def test_each_checked_binding_hashes_once_even_on_wrapped_displacements(self):
        for size in (MC, DA):
            a, b, c = sorted(list(colliders(size, size - 1))[:3])
            table = Projection({1: a, 2: b, 3: c}, size)
            calls = []

            def locate(key):
                calls.append(key)
                return location(key, size)

            table.loc = locate
            table.build([2, 3, 1])
            self.assertEqual(calls, [b, c, b, a, b, c])
            self.assertEqual(table.meter.used, dict(probes=6, reads=6, moves=2, writes=5))
            calls.clear()
            table.meter = Meter()
            self.assertTrue(table.erase(a))
            self.assertEqual(calls, [a, a, b, c])  # Lookup key plus three row checks.
            self.assertEqual(table.meter.used, dict(probes=4, reads=3, moves=2, writes=3))
            table.buckets[size - 1] ^= 1 << table.bits
            with self.assertRaisesRegex(ValueError, "binding"):
                table.insert(1)

    def test_owner_aliases_and_strided_column_never_reach_the_builder(self):
        for size in (MC, DA):
            column = pack((1,), CAP[size].bit_length())
            meter = Meter()
            for owners in ({True: 1}, {1: 1.0}, {1: True}, {1.0: 1}):
                with self.assertRaisesRegex(ValueError, "binding"):
                    restore(size, [1], column, owners, meter=meter)
            with self.assertRaisesRegex(ValueError, "extent"):
                restore(size, [1], memoryview(b"".join(bytes([b, 0]) for b in column))[::2],
                        {1: 1}, meter=meter)
            self.assertFalse(any(meter.used.values()))

    def test_invalid_limits_cannot_disable_accounting(self):
        for size in (MC, DA):
            column = pack([1], CAP[size].bit_length())
            for run in (0, -1, True, 1.5, CAP[size] + 1):
                with self.assertRaisesRegex(ValueError, "run"):
                    restore(size, [1], column, {1: 1}, run=run)
            for invalid in (list(column), memoryview(column).cast("b")):
                with self.assertRaisesRegex(ValueError, "extent"):
                    restore(size, [1], invalid, {1: 1})
            for bad in (dict(probes=-1), dict(reads=True), dict(moves=2**64),
                        dict(writes=0.5), dict(write=1)):
                with self.assertRaisesRegex(ValueError, "work limit"):
                    Meter(**bad)
            with self.assertRaisesRegex(Denied, "writes"):
                restore(size, [1], column, {1: 1}, meter=Meter(writes=0))

    def test_all_slot_column_tail_widths_and_empty(self):
        for size in (MC, DA):
            bits = CAP[size].bit_length()
            for n in range(9):
                owners = {s: s for s in range(1, n + 1)}
                column = pack(owners, bits)
                self.assertEqual(restore(size, list(owners), column, owners).owners, owners)
                tail = n * bits % 8
                if tail:
                    for bit in range(tail, 8):
                        bad = column[:-1] + bytes([column[-1] | (1 << bit)])
                        with self.assertRaisesRegex(ValueError, "binding"):
                            restore(size, list(owners), bad, owners)

    def test_all_small_orders_and_deletions(self):
        # Every home assignment through four IDs. Slot order here equals unsigned ID.
        for size in range(2, 6):
            slots = tuple(range(1, size))
            for homes in product(range(size), repeat=size - 1):
                def fresh():
                    return Projection(range(size), size, homes=homes)
                rebuilt = fresh().build(slots)
                for order in permutations(slots):
                    table = fresh()
                    self.assertEqual(table.build(order), rebuilt)
                    distance = sum((i - homes[k-1]) % size
                                   for i, k in enumerate(rebuilt) if k)
                    self.assertEqual(table.meter.used["probes"], len(slots) + distance)
                for key in slots:
                    table = fresh()
                    table.buckets = rebuilt.copy()
                    self.assertTrue(table.erase(key))
                    self.assertEqual(table.buckets, fresh().build(k for k in slots if k != key))

    def test_skip_at_home_only_in_unordered_legacy(self):
        for start in (0, MC - 1):
            a, c = sorted(list(colliders(MC, start))[:2])
            b = next(colliders(MC, (start + 1) % MC))
            rows = {1: a, 2: b, 3: c}
            indices = [(start + i) % MC for i in range(3)]
            for ordered, initial in ((False, [1, 2, 3]), (True, [1, 3, 2])):
                table = Projection(rows)
                if ordered:
                    table.build(rows)
                    self.assertEqual([table.buckets[i] for i in indices], initial)
                else:
                    for i, slot in zip(indices, initial):
                        table.buckets[i] = slot
                table.meter = Meter()
                table.erase(a, ordered=ordered)
                self.assertEqual([table.buckets[i] for i in indices], [3, 2, 0])
                self.assertEqual(table.meter.used["moves"], 2 if ordered else 1)
                self.assertEqual(table.find(c), start)

    def test_restore_one_probe_and_next_transition(self):
        for size in (MC, DA):
            a, b, c = sorted(list(colliders(size, size - 1, 1))[:3])
            owners = {CAP[size]: a, 4: b}
            images = []
            live = Projection(owners.copy(), size)
            live.build([4, CAP[size]])
            column = pack([4, CAP[size]], live.bits)
            for table in (live, restore(size, [b, a], column, owners)):
                before = pack(table.buckets, table.bits + 1)
                table.meter = Meter(probes=1)
                self.assertEqual(table.find(a), size - 1)
                table.meter = Meter(probes=1)
                with self.assertRaisesRegex(Denied, "probes"):
                    table.find(b)
                self.assertEqual(table.meter.used["probes"], 1)
                table.meter = Meter()
                table.erase(a)
                table.owners.pop(CAP[size])
                table.owners[6] = c
                table.insert(6)
                images.append((before, pack(table.buckets, table.bits + 1), table.meter.used))
            self.assertEqual(*images)

    def test_invalid_slot_column_or_unfunded_restore(self):
        for size, bits in ((MC, 15), (DA, 17)):
            a, b = list(colliders(size, 0))[:2]
            owners = {1: a, 2: b}
            good = pack([1, 2], bits)
            # Flip each unused high bit without changing either slot or the
            # byte count. A wrong-length value only tests the extent guard.
            for bit in range(2 * bits % 8, 8):
                dirty = good[:-1] + bytes([good[-1] | (1 << bit)])
                with self.assertRaisesRegex(ValueError, "binding"):
                    restore(size, [a, b], dirty, owners)
            for bad in (good[:-1], good + b"\0",
                        pack([0, 2], bits), pack([2, 1], bits), pack([1, 1], bits),
                        pack([1, CAP[size]+1], bits)):
                with self.assertRaises(ValueError):
                    restore(size, [a, b], bad, owners)
            with self.assertRaises(ValueError):
                restore(size, [a, a], good, {1: a, 2: a})
            with self.assertRaisesRegex(Denied, "run"):
                restore(size, [a, b], good, owners, run=1)
            with self.assertRaisesRegex(Denied, "probes"):
                restore(size, [a, b], good, owners, meter=Meter(probes=2))
            restore(size, [a, b], good, owners, meter=Meter(probes=3))

    def test_denied_projection_retains_cost_and_opening(self):
        a, b, c = sorted(list(colliders(MC, 0))[:3])
        rows = {1: a, 2: b, 3: c}
        live = Projection(rows).build([2, 3])
        for kind, limit in (("moves", 1), ("writes", 2), ("probes", 2), ("reads", 2)):
            private = Projection(rows, buckets=live, meter=Meter(**{kind: limit}))
            with self.assertRaisesRegex(Denied, kind):
                private.insert(1)
            self.assertEqual(private.meter.used[kind], limit)
            self.assertEqual(live[:3], [2, 3, 0])
        # A fill bridges two runs across zero. The same work fits at exactly R=3.
        rows = {i: next(colliders(MC, h)) for i, h in enumerate((MC - 1, 1, 0), 1)}
        live = Projection(rows).build([1, 2])
        trial = Projection(rows, buckets=live, run=2)
        with self.assertRaisesRegex(Denied, "run"):
            trial.insert(3)
        self.assertEqual(trial.meter.used["probes"], 4)
        self.assertEqual(live[0], 0)
        Projection(rows, buckets=live, run=3).insert(3)

    def test_mh_exact_worst_case(self):
        self.assertEqual((2**31 - 1 + 2*MC - 1) // (2*MC), 35_545)
        keys = sorted(colliders(MC, 0))
        self.assertGreater(len(keys), 25_000)
        self.assertEqual({location(k, MC) for k in keys}, {(0, 0)})
        # Construct the proven canonical run directly to avoid quadratic setup.
        n = CAP[MC]
        self.assertEqual(n + sum(range(n)), 312_512_500)
        live = list(range(1, n + 1)) + [0] * (MC - n)
        rows = dict(enumerate(keys[:n], 1))
        trial = Projection(rows, buckets=live)
        self.assertIsNone(trial.find(keys[n]))
        self.assertEqual(trial.meter.used, dict(probes=n + 1, reads=n, moves=0, writes=0))
        for moves in (n - 2, n - 1):
            trial = Projection(rows, buckets=live, meter=Meter(moves=moves))
            if moves < n - 1:
                with self.assertRaisesRegex(Denied, "moves"):
                    trial.erase(keys[0])
                self.assertEqual(live[0], 1)
                self.assertEqual(trial.meter.used["moves"], moves)
            else:
                trial.erase(keys[0])
                self.assertEqual(trial.meter.used, dict(probes=n + 1, reads=n, moves=n-1, writes=n))
                self.assertEqual(trial.buckets, live[1:] + [0])

    def test_bits_and_real_capacity(self):
        self.assertEqual(pack([1, 2, 3, 4], 18), bytes.fromhex("010008003000000100"))
        for size, raw, column in ((MC, 60_416, 46_875), (DA, 271_872, 212_500)):
            rows = range(CAP[size] + 1)
            table = Projection(rows, size)
            words = table.build(rows[1:])
            self.assertEqual(len(pack(words, table.bits + 1)), raw)
            self.assertEqual(len(pack(rows[1:], table.bits)), column)
            self.assertEqual(sorted(code & ((1 << table.bits) - 1)
                                    for code in words if code), list(rows[1:]))


if __name__ == "__main__":
    unittest.main()
