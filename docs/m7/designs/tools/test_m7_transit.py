"""D24 resident transit fields. Other cold-row fields are zero in this fixture."""
from pathlib import Path
from random import Random
import struct
import unittest


MASK = (1 << 32) - 1
HALF = 1 << 31
ESCAPE = 1 << 95
DESIGNS = Path(__file__).resolve().parents[1]


def uint(n, bits):
    return type(n) is int and 0 <= n < (1 << bits)


def choose_base(narrow):
    """Maximize coverage, then minimize epoch. Count post-sort width tests."""
    if not narrow:
        return 0, 0
    ordered = sorted(narrow)
    base = ordered[0]
    left = best = checks = 0
    for right, value in enumerate(ordered):
        while True:
            checks += 1
            if value - ordered[left] <= 1022:
                break
            left += 1
        width = right - left + 1
        if width > best:
            best, base = width, ordered[left]
    return base, checks


def lift(frontier, low):
    gap = (frontier - low) & MASK
    if gap >= HALF or gap > frontier:
        raise ValueError("unproved revision")
    return frontier - gap


def encode(epochs, frontier, *, edits=0, forced=(), slots=64, typed_bytes=512):
    """Preflight through the next service. IDs in this block are one-based."""
    forced = tuple(forced)
    if (not uint(frontier, 64) or not uint(edits, 64) or frontier + edits >= 1 << 64
            or len(epochs) > 64 or not uint(slots, 32) or not uint(typed_bytes, 32)
            or any(type(i) is not int or not 1 <= i <= len(epochs) for i in forced)):
        raise ValueError("bounds")
    forced = frozenset(forced)
    live = {i: t for i, t in enumerate(epochs, 1) if t is not None}
    if any(not uint(t, 64) or t > frontier for t in live.values()):
        raise ValueError("revision")
    wide = {i: t >> 32 for i, t in live.items() if frontier + edits - t >= HALF}
    narrow = [t for i, t in live.items() if i not in wide and i not in forced]
    base, _ = choose_base(narrow)
    rows, exceptions = [], []
    for i, epoch in enumerate(epochs, 1):
        delta = None if epoch is None else epoch - base
        if i in forced or i in wide or (delta is not None and not 0 <= delta <= 1022):
            row = ESCAPE | len(exceptions)
            tag = HALF if epoch is not None else 0
            exceptions.append(struct.pack("<9I", HALF if i in wide else 0,
                                          0, 0, 0, 0, 0, tag, 0, (epoch or 0) & MASK))
        else:
            row = 0 if delta is None else (1 + delta) << 85
        rows.append(row.to_bytes(12, "little"))
    if len(exceptions) > slots or 8 * len(wide) > typed_bytes:
        raise ValueError("capacity")
    return base & MASK, tuple(rows), tuple(exceptions), wide


def decode(block, frontier):
    """Block-local overflow in first-owner order. Requires a trusted era cut."""
    low, rows, exceptions, wide = block
    if (not uint(frontier, 64) or not uint(low, 32) or type(rows) is not tuple
            or type(exceptions) is not tuple or not len(exceptions) <= len(rows) <= 64
            or type(wide) is not dict or len(wide) > len(exceptions)
            or any(type(i) is not int or not 1 <= i <= len(rows) or not uint(hi, 32)
                   for i, hi in wide.items())):
        raise ValueError("invalid block bounds or extension")
    epochs, used = [], set()
    following = 0
    base = None
    for i, raw in enumerate(rows, 1):
        if type(raw) is not bytes or len(raw) != 12:
            raise ValueError("cold extent")
        row = int.from_bytes(raw, "little")
        if row & ESCAPE:
            if row & 2047 != following or following >= len(exceptions):
                raise ValueError("exception owner")
            record = exceptions[following]
            if type(record) is not bytes or len(record) != 36:
                raise ValueError("exception extent")
            following += 1
            words = struct.unpack("<9I", record)
            if bool(words[0] & HALF) != (i in wide):
                raise ValueError("missing or extra extension")
            if not words[6] & HALF:
                if words[8] or i in wide:
                    raise ValueError("idle")
                epoch = None
            elif i in wide:
                used.add(i)
                epoch = wide[i] << 32 | words[8]
            else:
                epoch = lift(frontier, words[8])
        else:
            code = row >> 85
            if code and base is None:
                base = lift(frontier, low)
            epoch = base + (code - 1) if code else None
        if epoch is not None and epoch > frontier:
            raise ValueError("future revision")
        epochs.append(epoch)
    if following != len(exceptions) or (base is None and low):
        raise ValueError("orphan exception or base")
    if used != wide.keys():
        raise ValueError("orphan extension")
    return tuple(epochs)


class TransitTests(unittest.TestCase):
    def test_no_rebinding_at_an_overflow_or_torn_block(self):
        low, rows, records, wide = encode((4, 5), 5, forced=(1, 2))
        for changed in ((low, rows[:1]*2, records, wide), (low, rows[::-1], records, wide),
                        (low, rows, records[:1], wide), (low, rows, (b'',)*2, wide),
                        (low, (rows[0], bytes(12)), records, wide),
                        (0, (b'',), (), {}), (True, rows, records, wide),
                        (1, rows, records, wide), (0, (bytes(12),)*65, (), {})):
            with self.assertRaises(ValueError):
                decode(changed, 5)
        for bad in (True, 1.0, -1, 1 << 64):
            with self.assertRaises(ValueError):
                encode((bad,), 5)
            with self.assertRaises(ValueError):
                decode((low, rows, records, wide), bad)
        self.assertEqual(decode((low, rows, records, wide), 5), (4, 5))

    def test_window_selection_against_all_candidate_pairs(self):
        rand = Random(24)
        self.assertEqual(choose_base([42]*64), (42, 64))
        self.assertEqual(choose_base(range(0, 64*1023, 1023)), (0, 127))
        for size in range(65):
            for span in (1, 1023, 1024, 4095, HALF):
                rows = [MASK - 512 + rand.randrange(span) for _ in range(size)]
                want = max(rows, default=0,
                           key=lambda b: (sum(0 <= t - b <= 1022 for t in rows), -b))
                base, checks = choose_base(rows)
                self.assertEqual(base, want)
                self.assertLessEqual(checks, max(0, 2*size - 1))
                frontier = max(rows, default=MASK)
                self.assertEqual(decode(encode(rows, frontier), frontier), tuple(rows))

    def test_disjoint_edit_and_stale_witness(self):
        block = encode((100,), 100)
        self.assertEqual(int.from_bytes(block[1][0], "little") >> 85, 1)
        # First edit is disjoint. The next closes the route's own edge.
        changes = {101: {27}, 102: {3}}
        for frontier in (101, 102):
            witness, = decode(block, frontier)
            self.assertEqual(witness, 100)
            through = range(witness + 1, frontier + 1)
            self.assertEqual(all(3 not in changes[g] for g in through), frontier == 101)
            self.assertEqual(encode((witness,), frontier), block)

    def test_wrap_live_zero_and_rollback(self):
        epochs = (MASK, MASK + 1, None, MASK + 1, None)
        frontier = MASK + 1
        saved = encode(epochs, frontier, forced=(4, 5))
        self.assertEqual(decode(saved, frontier), epochs)
        self.assertEqual(decode(saved, frontier + 1), epochs)
        with self.assertRaisesRegex(ValueError, "future"):
            decode(saved, frontier - 1)
        updated = (None, frontier + 2, None, frontier, None)
        changed = encode(updated, frontier + 2, forced=(4, 5))
        self.assertEqual(decode(changed, frontier + 2), updated)
        restored = decode(saved, frontier)
        self.assertEqual(encode(restored, frontier, forced=(4, 5)), saved)

    def test_window_and_atomic_admission(self):
        epochs = (None, 10, 1032)
        saved = encode(epochs, 1032, slots=0)
        self.assertEqual(int.from_bytes(saved[1][-1], "little") >> 85, 1023)
        self.assertEqual(decode(saved, 1032), epochs)
        with self.assertRaisesRegex(ValueError, "capacity"):
            encode((None, 10, 1033), 1033, slots=0)
        self.assertEqual(decode(saved, 1033), epochs)
        for rows, base in (((10, 1033), 10), ((10, 1033, 1034), 1033)):
            block = encode(rows, max(rows), slots=1)
            self.assertEqual((block[0], len(block[2])), (base, 1))
            self.assertEqual(decode(block, max(rows)), rows)

    def test_preflight_before_half_range(self):
        epoch = MASK + 1
        frontier = epoch + HALF - 1
        narrow = encode((epoch,), frontier)
        self.assertEqual(decode(narrow, frontier), (epoch,))
        with self.assertRaisesRegex(ValueError, "unproved"):
            decode(narrow, frontier + 1)
        with self.assertRaisesRegex(ValueError, "capacity"):
            encode((epoch,), frontier, edits=1, typed_bytes=7)
        wide = encode((epoch,), frontier, edits=HALF + 1, typed_bytes=8)
        for g in (frontier, frontier + 1, epoch + (1 << 32)):
            self.assertEqual(decode(wide, g), (epoch,))
        with self.assertRaisesRegex(ValueError, "extension"):
            decode((*wide[:3], {}), frontier)
        with self.assertRaisesRegex(ValueError, "extension"):
            decode((*narrow[:3], wide[3]), frontier)
        with self.assertRaisesRegex(ValueError, "bounds"):
            encode((epoch,), (1 << 64) - 1, edits=1)

    def test_full_block_repack_against_expanded_witnesses(self):
        epochs = [None] * 64
        frontier = MASK - 512
        block = encode(epochs, frontier)
        for step in range(128):
            frontier += 29
            slot = (step * 13) % len(epochs)
            changed = list(decode(block, frontier))
            changed[slot] = frontier
            block = encode(changed, frontier)
            epochs[slot] = frontier
            self.assertEqual(decode(block, frontier), tuple(epochs))
        # A consecutive window of width 1022 holds floor(1022 / 29) + 1 epochs.
        self.assertEqual(len(block[2]), 64 - (1022 // 29 + 1))

    def test_anchor_budget(self):
        living = DESIGNS / "subsystems" / "03-living-world"
        doc = next(living.glob("m7-d24-*.md")).read_text(encoding="utf-8")
        capacity = (DESIGNS / "m7-capacity.md").read_text(encoding="utf-8")
        self.assertIn("transit_base_lo:u32", doc)
        self.assertIn("1 + (citizen_epoch − base)", doc)
        self.assertNotIn("global_transit_epoch - citizen_epoch", doc)
        for count, size, overflow, remaining in ((25000, 21568, 16384, 10563),
                                                 (100000, 49152, 65536, 5160)):
            blocks = (count + 63) // 64
            bitmap = (overflow // 36 + 7) // 8
            self.assertEqual(size - blocks * (24 + 4) - bitmap, remaining)
            for text in (doc, capacity):
                self.assertIn(f"{4 * blocks:,}", text)
                self.assertIn(f"{remaining:,}", text)


if __name__ == "__main__":
    unittest.main()
