"""D24/D31 scalar fixture. Times are in D25 U. Model one byte per district."""
from dataclasses import dataclass, replace
from fractions import Fraction
import json
from pathlib import Path
import struct
import sys
from typing import Optional
import unittest

if __package__:
    from .experiments.world import _district_slice
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments.world import _district_slice


Q = 1 << 16
SLICE = 30 * Q  # 0.5 world seconds
HOUR = 7200 * SLICE
SLOTS = 368


def check_boundary(time):
    # Occurrences can be fractional. A published cursor funds the entire U.
    if type(time) is not int or time < 0:
        raise ValueError("funding boundary")


def check_instant(time):
    # Validate before filtering the stream. NaN disappears in comparisons,
    # and a rounded float can place a fractional occurrence on the next cut.
    if type(time) not in (int, Fraction) or time < 0:
        raise ValueError("exact occurrence")


def identity(value):
    return type(value) is int and value >= 0


def check_row(row, delta):
    if type(row) is not int or not 0 <= row < 256:
        raise ValueError("district")
    if type(delta) is not int or not -(1 << 31) <= delta < 1 << 31:
        raise ValueError("delta")


def hint(hops):
    # Distinct owners share a subject, kind and saturated delta.
    return struct.pack("<BBhI", 1, hops, 32767, 19)


@dataclass(frozen=True)
class Cascade:
    """D31 projection of one linear chain alongside other live notifications.

    One consumer per notification, one phase, a fixed owner generation and
    disjoint producers. A chain link retires its predecessor on delivery.
    """
    now: int
    gameplay: int
    deadline: int
    hops: int
    pending: tuple
    chain: int  # Producer whose sequence 0 starts the linear chain.
    issued: tuple = ()  # Last sequence per producer, even after retirement.
    capacity: Optional[int] = None  # Freeze the admitted ring across subdivisions.

    def jump(self, end, events, capacity):
        check_boundary(self.now)
        check_boundary(end)
        if (type(capacity) is not int or not 1 <= capacity <= 256 or
                self.capacity is not None and (not identity(self.capacity) or self.capacity != capacity)):
            raise ValueError("causal capacity")
        if (not all(map(identity, (self.gameplay, self.deadline, self.chain, self.hops)))
                or end < self.now or len(self.pending) > capacity or self.gameplay > self.deadline):
            raise ValueError("opening")
        live, issued = dict(self.pending), dict(self.issued)
        if (len(live) != len(self.pending) or len(issued) != len(self.issued)
                or not 0 <= self.hops <= 3
                or any(not identity(owner) or not identity(seq) for owner, seq in issued.items())
                or issued.get(self.chain, 0) != self.hops
                or any(not identity(owner) or not identity(seq) or seq > issued.get(owner, -1)
                       or (owner == self.chain and seq != self.hops)
                       or type(payload) is not bytes or payload != hint(self.hops if owner == self.chain else 0)
                       for (owner, seq), payload in live.items())):
            raise ValueError("invalid opening chain")
        due = []
        for instant, producer, sequence, action in events:
            check_instant(instant)
            if self.now < instant <= end:
                if not identity(producer) or not identity(sequence) or type(action) is not str:
                    raise ValueError("invalid event identity")
                due.append((instant, producer, sequence, action))
        due.sort()
        hops = self.hops
        for instant, producer, sequence, action in due:
            key = producer, sequence
            if action == "emit":
                if sequence <= issued.get(producer, -1) or (producer == self.chain and sequence):
                    raise ValueError("reused or invalid sequence")
                if len(live) == capacity:
                    raise ValueError("occupied")
                live[key] = hint(0)
                issued[producer] = sequence
            elif action == "ack":
                if key not in live:
                    raise ValueError("stale")
                del live[key]
            elif action == "forward":
                if hops == 3:
                    raise ValueError("needs another gameplay step")
                # This linear fixture reserves the predecessor through
                # delivery. Its sole consumer commits the handoff atomically.
                previous = (self.chain, hops)
                if producer != self.chain or sequence != hops + 1 or previous not in live:
                    raise ValueError("missing or reused predecessor")
                del live[previous]
                hops += 1
                live[key] = hint(hops)
                issued[producer] = sequence
            else:
                raise ValueError("unknown event")
        return replace(self, now=end, hops=hops, capacity=capacity, pending=tuple(sorted(live.items())),
                       issued=tuple(sorted(issued.items())))


@dataclass(frozen=True)
class Sweep:
    width: int
    now: int = 0
    visible: tuple = (0,) * 256
    shadow: tuple = ()
    frozen: tuple = ()
    collecting: tuple = ()

    def __post_init__(self):
        check_boundary(self.now)
        if type(self.width) is not int or self.width not in (2, 4):
            raise ValueError("slice width")
        cursor = min(256, self.width * ((self.now % HOUR) // SLICE))
        if len(self.shadow) != cursor or len(self.visible) != 256:
            raise ValueError("cursor")
        if any(type(value) is not int or not 0 <= value <= 255
               for value in self.visible + self.shadow):
            raise ValueError("district byte")
        if max(len(self.frozen), len(self.collecting)) > SLOTS:
            raise ValueError("cut capacity")
        for row, delta in self.frozen + self.collecting:
            check_row(row, delta)

    def through(self, time):
        """Number of slice and publication instants through time, inclusive."""
        hours, tail = divmod(time, HOUR)
        count = 256 // self.width
        return hours * (count + 1) + min(count, tail // SLICE)

    def advance(self, end, events=(), *, private=None, fold=None):
        """Events in commit order. A None delta reads the published row."""
        check_boundary(end)
        external = []
        for t, i, delta in events:
            check_instant(t)
            if self.now < t <= end:
                check_row(i, 0 if delta is None else delta)
                external.append((t, 1, i, delta))
        start, stop = self.through(self.now), self.through(end)
        work = stop - start
        if private is None:
            if not 0 < end - self.now <= SLICE or work > 1:
                raise ValueError("ordinary step")
        elif type(private) is not int or end < self.now or work + len(external) > private:
            raise ValueError("unfunded jump")

        # One fixture credit per slice, publication or external event.
        due = []
        for index in range(start + 1, stop + 1):
            h, j = divmod(index, 256 // self.width + 1)
            due.append((h * HOUR + j * SLICE, 0, j, None))
        visible, shadow = self.visible, self.shadow
        frozen, collecting = self.frozen, self.collecting
        reads = []
        for t, external_event, i, delta in sorted(due + external, key=lambda e: e[:2]):
            if external_event:
                if delta is None:
                    reads.append((t // HOUR, visible[i]))
                elif len(collecting) == SLOTS:
                    raise ValueError("cut capacity")
                else:
                    collecting += ((i, delta),)
            elif i == 0:
                if len(shadow) != 256:
                    raise ValueError("unfinished sweep")
                visible, shadow = shadow, ()
                frozen, collecting = collecting, ()
            elif fold is not None:
                shadow += fold(visible, len(shadow), self.width, frozen)
            else:
                for row in range(len(shadow), len(shadow) + self.width):
                    total = visible[row] + sum(d for target, d in frozen if target == row)
                    shadow += (min(255, max(0, total)),)
        return Sweep(self.width, end, visible, shadow, frozen, collecting), reads


class DistrictClocks(unittest.TestCase):
    def test_subtick_before_six_month_cut_and_ack_identity(self):
        end = 180 * 24 * HOUR
        before = end - Fraction(1, 365)
        self.assertEqual(float(before), float(end))
        sweep = Sweep(2, now=end - 1, shadow=(0,) * 256)
        advanced, _ = sweep.advance(end, [(before, 3, 7)])
        self.assertEqual((advanced.frozen, advanced.collecting), (((3, 7),), ()))
        opening = Cascade(end - 2, 43, 44, 0, (), 9).jump(end - 1, [(end - 1, 8, 0, "emit")], 1)
        result = opening.jump(end, [(end, 1, 0, "emit"), (before, 8, 0, "ack")], 1)
        self.assertEqual(result.pending, (((1, 0), hint(0)),))
        for instant in (float(before), float("nan"), float("inf"), True, -1):
            with self.assertRaisesRegex(ValueError, "exact occurrence"):
                sweep.advance(end, [(instant, 3, 7)])
            with self.assertRaisesRegex(ValueError, "exact occurrence"):
                opening.jump(end, [(instant, 8, 0, "ack")], 1)
        for key in ((8.0, 0), (8, False), (8, Fraction(0)), (8, -1)):
            with self.assertRaises(ValueError):
                opening.jump(end, [(end, *key, "ack")], 1)
            for bad in (replace(opening, issued=(key,)),
                        replace(opening, pending=((key, hint(0)),))):
                with self.assertRaises(ValueError):
                    bad.jump(end, (), 1)
        self.assertEqual(opening.pending, (((8, 0), hint(0)),))

    def test_fractional_event_does_not_create_a_save_boundary(self):
        before = HOUR - Fraction(1, 365)
        events = [(before, 255, 1), (HOUR, 0, -1)]
        sweep, _ = Sweep(2).advance(HOUR - 1, private=128)
        with self.assertRaisesRegex(ValueError, "funding boundary"):
            sweep.advance(before, events, private=1)
        advanced, _ = sweep.advance(HOUR, events, private=3)
        self.assertEqual((advanced.frozen, advanced.collecting), (((255, 1),), ((0, -1),)))
        cascade = Cascade(HOUR - 1, 43, 44, 0, (), chain=9)
        with self.assertRaisesRegex(ValueError, "funding boundary"):
            cascade.jump(before, [(before, 9, 0, "emit")], 64)

    def test_reject_unencodable_district_effect_even_if_retired_by_end(self):
        opening = Sweep(4)
        with self.assertRaisesRegex(ValueError, "slice width"):
            replace(opening, width=3)
        with self.assertRaisesRegex(ValueError, "district byte"):
            replace(opening, now=SLICE, shadow=(1, 2, 3, 256))
        for row, delta in ((-1, 0), (256, 7), (0, 1 << 31), (255, -(1 << 31) - 1)):
            with self.assertRaises(ValueError):
                opening.advance(2 * HOUR, [(1, row, delta)], private=131)
            with self.assertRaises(ValueError):
                replace(opening, collecting=((row, delta),))
        events = [(1, 0, (1 << 31) - 1), (2, 0, 3), (3, 0, -(1 << 31))]
        closed, _ = opening.advance(2 * HOUR, events, private=133)
        self.assertEqual(closed.visible[0], 2)

    def test_calendar_splits_preserve_event_capacity_and_chain_depth(self):
        for capacity in (64, 256):
            start = Cascade(0, 43, 44, 0, (), chain=9)
            events = [(1, 8, i, "emit") for i in range(capacity-1)]
            events.append((1, 9, 0, "emit"))
            # Both instants round up to 5. A lower producer ID cannot go first.
            events += [(2, 9, 1, "forward"), (3, 9, 2, "forward"),
                       (Fraction(41, 10), 8, 0, "ack"), (Fraction(49, 10), 1, 0, "emit"),
                       (5, 9, 3, "forward")]
            half = start.jump(3, events, capacity)
            self.assertEqual(len(half.pending), capacity)
            for changed in (320 - capacity, capacity + 0.5, 257):
                with self.assertRaisesRegex(ValueError, "causal capacity"):
                    half.jump(3, [], changed)
            hints = dict(half.pending)
            self.assertEqual(hints[8, 0], hints[8, 1])
            self.assertEqual(hints[9, 2][1], 2)
            saved = replace(half, pending=tuple((key, bytes(bytearray(hint)))
                                                for key, hint in half.pending))
            whole = start.jump(5, reversed(events), capacity)
            self.assertEqual(saved.jump(5, events, capacity), whole)
            self.assertEqual((whole.hops, whole.gameplay, whole.deadline), (3, 43, 44))
            self.assertEqual(set(dict(whole.pending)),
                             (set(dict(half.pending)) - {(8, 0), (9, 2)}) | {(1, 0), (9, 3)})
            self.assertEqual(len(whole.pending), capacity)
            self.assertEqual(dict(whole.pending)[1, 0], dict(whole.pending)[8, 1])
            self.assertIn((9, 2), dict(saved.pending))
            for bad in ([(4, 9, 2, "ack"), (5, 9, 3, "forward")],
                        [(5, 9, 4, "forward")]):
                with self.assertRaisesRegex(ValueError, "predecessor"):
                    saved.jump(5, bad, capacity)
            with self.assertRaisesRegex(ValueError, "occupied"):
                saved.jump(5, events + [(4, 1, 1, "emit")], capacity)
            with self.assertRaisesRegex(ValueError, "stale"):
                whole.jump(6, [(6, 8, 0, "ack")], capacity)
            fourth = (6, 9, 4, "forward")
            for cut in (start, saved, whole):
                with self.assertRaisesRegex(ValueError, "gameplay step"):
                    cut.jump(6, events + [fourth], capacity)

    def test_forward_cannot_switch_owner_or_reuse_retired_sequence(self):
        start = Cascade(0, 43, 44, 0, (), chain=9)
        events = [(1, 8, 1, "emit"), (1, 9, 0, "emit"), (2, 9, 1, "forward")]
        split = start.jump(2, events, 2)
        with self.assertRaisesRegex(ValueError, "predecessor"):
            split.jump(3, [(3, 8, 2, "forward")], 2)
        retired = split.jump(3, [(3, 8, 1, "ack")], 2)
        for owner, seq in ((8, 0), (8, 1), (9, 0)):
            with self.assertRaisesRegex(ValueError, "sequence"):
                retired.jump(4, [(4, owner, seq, "emit")], 2)
        fresh = retired.jump(4, [(4, 8, 2, "emit")], 2)
        self.assertEqual(dict(fresh.pending)[8, 2], dict(split.pending)[8, 1])
        with self.assertRaisesRegex(ValueError, "stale"):
            fresh.jump(5, [(5, 8, 1, "ack")], 2)
        with self.assertRaisesRegex(ValueError, "opening chain"):
            replace(split, hops=0).jump(3, [], 2)
        with self.assertRaisesRegex(ValueError, "opening chain"):
            replace(split, pending=(((9, 1), hint(0)),)).jump(3, [], 2)

    def test_interrupted_advance_does_not_consume_preview(self):
        opening = Sweep(4)
        preview, _ = opening.advance(SLICE)
        actual, _ = opening.advance(6 * Q)
        self.assertEqual(actual.shadow, ())
        for _ in range(24):
            actual, _ = actual.advance(actual.now + Q)
        self.assertEqual(actual, preview)
        self.assertEqual(len(actual.shadow), 4)
        with self.assertRaisesRegex(ValueError, "unfunded"):
            actual.advance(2 * SLICE, private=0)
        # A jump may consume the prefix up to one U before a due slice.
        prefix, _ = actual.advance(2 * SLICE - 1, private=0)
        resumed, _ = prefix.advance(prefix.now + 30 * Q)
        self.assertEqual(len(resumed.shadow), 8)

    def test_world_and_realm(self):
        clock, crossed, gaps = 0, 0, []
        state = Sweep(2)
        for step in range(1, 7201):
            clock += 30 * Q
            state, _ = state.advance(clock)
            if clock * 365 // HOUR > len(gaps):
                gaps.append(step - crossed)
                crossed = step
            if step < 7200:
                self.assertEqual(len(state.shadow), min(256, 2 * step))
        self.assertEqual((len(gaps), set(gaps)), (365, {19, 20}))
        self.assertEqual((state.now, state.shadow), (HOUR, ()))

    def test_exact_cut_partial_restore_and_observers(self):
        # This realm effect and the flip have the same integral funding unit.
        before = HOUR - Fraction(1, 365)
        events = [(before, 0, 300), (before, 0, -200), (before, 255, 7),
                  (HOUR, 0, 9), (HOUR, 0, None), (2 * HOUR - 1, 255, None),
                  (2 * HOUR, 0, None), (2 * HOUR, 255, None), (3 * HOUR, 0, None)]
        for width in (2, 4):
            start = Sweep(width)
            saved, opening = start.advance(HOUR + 11 * SLICE, events, private=200)
            self.assertEqual(saved.shadow, (100,) + (0,) * (11 * width - 1))
            self.assertEqual(saved.collecting, ((0, 9),))
            # A JSON round trip models the logical cut, not the engine codec.
            raw = json.loads(json.dumps(vars(saved)))
            restored = Sweep(raw["width"], raw["now"], tuple(raw["visible"]),
                             tuple(raw["shadow"]), tuple(map(tuple, raw["frozen"])),
                             tuple(map(tuple, raw["collecting"])))
            self.assertEqual(restored, saved)
            with self.assertRaisesRegex(ValueError, "cursor"):
                replace(restored, shadow=())
            end = 3 * HOUR + 5 * SLICE
            needed = (256 // width - 11) + 1 + 256 // width + 1 + 5 + 4
            with self.assertRaisesRegex(ValueError, "unfunded"):
                restored.advance(end, events, private=needed - 1)
            jump, reads = restored.advance(end, events, private=needed)
            self.assertEqual(reads, [(1, 0), (2, 100), (2, 7), (3, 109)])
            self.assertEqual(len(jump.shadow), 5 * width)
            split, trace = saved, []
            for t in (2 * HOUR - 1, 2 * HOUR, 2 * HOUR + SLICE, 3 * HOUR, end):
                split, observed = split.advance(t, events, private=200)
                trace.extend(observed)
            self.assertEqual((split, trace), (jump, reads))
            scalar, trace = start, []
            for t in range(SLICE, end + 1, SLICE):
                scalar, observed = scalar.advance(t, events)
                trace.extend(observed)
            self.assertEqual((scalar, trace), (jump, opening + reads))

    def test_joint_cut_budget(self):
        self.assertEqual(256 + 2 * SLOTS * struct.calcsize("<BBHi"), 6 * 1024)
        start = Sweep(2)
        both = [(1, 0, 1)] * SLOTS + [(HOUR, 255, 2)] * SLOTS
        full, _ = start.advance(HOUR, both, private=1000)
        self.assertEqual((len(full.frozen), len(full.collecting)), (SLOTS, SLOTS))
        with self.assertRaisesRegex(ValueError, "cut capacity"):
            start.advance(HOUR, both + [(HOUR, 1, 1)], private=1000)
        self.assertEqual(start, Sweep(2))

    def test_one_cut_scan_per_slice_at_every_save_boundary(self):
        # One row per district plus repeated extreme values. Clamping each
        # effect separately would change the final result at districts 1 and 5.
        entries = [(i, (i * 53) % 511 - 255) for i in range(256)]
        entries += [(row, delta) for _ in range(28) for row in (1, 5)
                    for delta in ((1 << 31) - 1, -(1 << 31))]
        self.assertEqual(len(entries), SLOTS)
        events = [(HOUR - Fraction(1, 365), row, delta) for row, delta in entries]
        events += [(HOUR, i, 1) for i in range(256)]
        events += [(2 * HOUR, i, None) for i in range(256)]
        for width, expected in ((2, 47_104), (4, 23_552)):
            visits = 0

            def counted(visible, first, lanes, frozen):
                def cut():
                    nonlocal visits
                    for entry in frozen:
                        visits += 1
                        yield entry
                return _district_slice(visible, first, lanes, cut())

            initial = Sweep(width, visible=tuple(255 - i for i in range(256)))
            ref, _ = initial.advance(HOUR, events, private=1000)
            opt = ref
            for slot in range(1, 256 // width + 1):
                end = HOUR + slot * SLICE
                ref, _ = ref.advance(end)
                opt, _ = replace(opt).advance(end, fold=counted)
                self.assertEqual(opt, ref)
            self.assertEqual((visits, visits * width), (expected, 94_208))
            self.assertEqual((opt.shadow[1], opt.shadow[5]), (24, 232))
            self.assertEqual(opt.advance(2 * HOUR, events, private=257, fold=counted),
                             initial.advance(2 * HOUR, events, private=1200))


if __name__ == "__main__":
    unittest.main()
