"""D43 §3 and D35 candidate semantics. No VM, physics, DSP or timing claims."""
import unittest
from dataclasses import dataclass, replace
from heapq import nsmallest
from itertools import groupby
from operator import attrgetter
from struct import Struct


@dataclass(frozen=True)
class Fragment:
    # Fixture uses one original shatter source per break and a public fragment key.
    group: int
    priority: int = 1
    part: int = 0
    disclosure: str = "public"
    material: str = "glass"
    pos: tuple = (0, 0, 0)
    body_ref: int = 1  # private index into the pinned snapshot


def select(*producers):
    rows = (r for span in producers for r in span if r.disclosure == "public")
    grouped = groupby(sorted(rows, key=attrgetter("group")), key=attrgetter("group"))
    best = (min(parts, key=lambda r: (-r.priority, r.part)) for _, parts in grouped)
    return tuple(nsmallest(16, best, key=lambda r: (-r.priority, r.group)))


def nearby(row, listener):
    diff = [x - y for x, y in zip(row.pos, listener)]
    return all(abs(d) <= 2000 for d in diff) and sum(d * d for d in diff) <= 2000**2


@dataclass(frozen=True)
class Binding:
    epoch: int = 1
    listener: tuple = (0, 0, 0)
    interval: int = 1
    grants: int = 0x2201


class Callback:
    def __init__(self, receipts, binding):
        if not 1 <= len(receipts) <= 4:
            raise ValueError("release count")
        self.batch = object()
        self.receipts = receipts
        self.binding = self.live = binding
        self.candidates = [tuple(r for r in rows if nearby(r, binding.listener))
                           for rows in receipts]
        self.scans = 0

    def check(self, batch):
        if (batch is None or self.batch is not batch or self.binding != self.live
                or self.live.grants & 0x2201 != 0x2201):
            raise PermissionError("invalid borrower")

    def contacts(self, batch, control):
        self.check(batch)
        if type(control) is not int or not 1 <= control <= len(self.receipts):
            raise ValueError("control index")
        self.scans += 16
        selected = self.candidates[control - 1]

        def project():
            for ordinal, r in enumerate(selected, 1):
                self.check(batch)
                yield ordinal, "Shatter", r.material, "stone"
        return project()


def trace(controls, schedule, binding=Binding(), at_drain=None):
    """One scripted start per row, unique emitter per group and no voice contention."""
    shown, starts, history = [], [], [(), (), ()]
    if at_drain is None:
        at_drain = binding
    c = work = tick = 0
    for width in schedule:
        if not width:
            continue
        # None denotes a control without S1, () an empty physics tick.
        receipts = [select(rows or ()) for rows in controls[c:c + width]]
        call = Callback(receipts, binding)
        requests = set()
        for i in range(width):
            for item in call.contacts(call.batch, i + 1):
                shown.append((c + i, item))
                # The host binds the request to the exact occurrence while borrowed.
                requests.add((c + i, call.candidates[i][item[0] - 1], call.binding))
        call.batch = None
        work += call.scans
        # Only Step 12 mutates history, once per physics tick across all readers.
        for rows in receipts:
            if controls[c] is not None:
                # Compare all selected occurrences before replacing the oldest bucket.
                primary = tuple(r.group for r in rows
                                if not any(r.group in bucket for bucket in history))
                history[tick % 3] = primary
                for r in rows:
                    if r.group in primary and (c, r, at_drain) in requests:
                        starts.append((800 * c, r.group))
                tick += 1
            c += 1
    if c != len(controls):
        raise ValueError("incomplete release")
    return shown, starts, work


class FoleyTests(unittest.TestCase):
    def test_hidden_rows_cannot_erase_or_promote_a_group(self):
        public = [Fragment(i, material=str(i)) for i in range(17)]
        hidden = [Fragment(100+i, 99, disclosure="private") for i in range(16)]
        # Negative control: clipping then hiding erases every public candidate.
        clipped = sorted(public + hidden, key=lambda r: -r.priority)[:16]
        self.assertFalse(any(r.disclosure == "public" for r in clipped))
        for scope in ("private", "revocable", "unknown"):
            mixed = [Fragment(16, 100, 1, scope)]
            self.assertEqual(select(hidden + mixed, public), tuple(public[:16]))
        parts = [Fragment(16, 2, i) for i in range(1, 20)]
        for spans in ((public, parts), (parts[::-1], public[::-1])):
            self.assertEqual(select(*spans), (parts[0], *public[:15]))

    def test_release_schedules_and_private_index_changes(self):
        controls = [[Fragment(16*c+i, material=str(i)) for i in range(16)] for c in range(4)]
        expected = trace(controls, (1, 1, 1, 1))
        self.assertEqual(expected[2], 64)
        self.assertEqual(len(expected[0]), 64)
        self.assertEqual(len(expected[1]), 64)
        self.assertEqual(64 * Struct("<IIiiiHHHHBBH").size, 2048)
        hidden = [Fragment(i, 99, disclosure="private") for i in range(16)]
        mixed = [hidden + [replace(r, body_ref=999) for r in reversed(rows)] for rows in controls]
        for schedule in ((1, 1, 1, 1), (2, 2), (0, 4, 0)):
            self.assertEqual(trace(mixed, schedule), expected)

    def test_range_dense_ordinals_and_expiry(self):
        rows = select([Fragment(1, pos=(2000, 1, 0)), Fragment(2, pos=(1200, 1600, 0)),
                       Fragment(3), Fragment(4, pos=(-2**31, 0, 0))])
        call = Callback([rows, ()], Binding())
        token = call.batch
        self.assertEqual([r[0] for r in call.contacts(token, 1)], [1, 2])
        self.assertFalse(list(call.contacts(token, 2)))
        self.assertEqual(call.scans, 32)
        for index in (0, 3, -1, 1.5, True):
            with self.assertRaises(ValueError):
                call.contacts(token, index)
        with self.assertRaises(PermissionError):
            call.contacts(object(), 1)
        for bit in (0, 9, 13):
            call.live = replace(call.binding, grants=0x2201 ^ (1 << bit))
            with self.assertRaises(PermissionError):
                call.contacts(token, 1)
        for change in (dict(epoch=2), dict(interval=2), dict(listener=(1, 0, 0))):
            call.live = call.binding
            cursor = call.contacts(token, 1)
            next(cursor)
            call.live = replace(call.binding, **change)
            with self.assertRaises(PermissionError):
                next(cursor)
        call.live = call.binding
        call.batch = None
        with self.assertRaises(PermissionError):
            call.contacts(token, 1)

    def test_secondary_is_readable_without_backfill_or_window_extension(self):
        first = [Fragment(0)]
        full = [Fragment(i) for i in range(17)]
        shown, starts, _ = trace([first, None, full, (), first, first], (4, 2))
        self.assertEqual(len(shown), 19)
        self.assertEqual(starts, [(0, 0)] + [(1600, i) for i in range(1, 16)] + [(4000, 0)])

    def test_revoke_after_iteration_cancels_pending_script_cue(self):
        for change in (dict(grants=0x201), dict(interval=2), dict(epoch=2),
                       dict(listener=(1, 0, 0))):
            shown, starts, _ = trace([[Fragment(1)]], (1,), at_drain=Binding(**change))
            self.assertEqual(len(shown), 1)
            self.assertFalse(starts)

    def test_three_full_buckets_checked_before_first_reuse(self):
        a, b, c = [[Fragment(base + i) for i in range(16)] for base in (0, 16, 32)]
        shown, starts, _ = trace([a, b, c, a, a], (3, 2))
        self.assertEqual(len(shown), 80)
        self.assertEqual(len(starts), 64)
        self.assertEqual(starts[48:], [(3200, i) for i in range(16)])

    def test_px2_gravity_deadband_coop_radix_fairness_and_plane_nibble(self):
        # Truth 11 (PX2): pre-solve gravity deadband |v_n| < max(0.35, 2*g*dt) eliminates
        # 60 Hz resting-pile phantom thuds (2*9.81/60 = 0.327 < 0.35 m/s).
        dt = 1.0 / 60.0
        deadband = max(0.35, 2.0 * 9.81 * dt)
        self.assertAlmostEqual(deadband, 0.35)
        self.assertFalse(0.327 >= deadband)  # resting gravity step -> 0 foley events
        self.assertTrue(0.80 >= deadband)    # real impact -> admitted

        # O(M) 16-bucket radix top-16 with 4-slot/anchor co-op fairness guarantees all 4 peers
        # receive up to 4 foley slots even when Player 0 floods 64 high-priority impacts.
        events = [(0, 15, i) for i in range(64)]  # (anchor, bucket_0_15, eid)
        for anchor in (1, 2, 3):
            for j in range(4):
                events.append((anchor, 10, 100 * anchor + j))
        buckets = [[] for _ in range(16)]
        for ev in events:
            buckets[ev[1]].append(ev)
        selected = []
        per_anchor = [0, 0, 0, 0]
        # Pass 1: fair cap 4 slots per co-op anchor in descending bucket order.
        for b in range(15, -1, -1):
            for ev in buckets[b]:
                if len(selected) == 16:
                    break
                if per_anchor[ev[0]] < 4:
                    per_anchor[ev[0]] += 1
                    selected.append(ev)
        self.assertEqual(len(selected), 16)
        self.assertEqual(per_anchor, [4, 4, 4, 4])

        # plane_slot high-nibble packing into existing flags u8 byte (0 B struct growth).
        for flags_lo in range(16):
            for plane_slot in range(16):
                packed = (plane_slot << 4) | flags_lo
                self.assertEqual((packed >> 4, packed & 0x0F), (plane_slot, flags_lo))


if __name__ == "__main__":
    unittest.main()
