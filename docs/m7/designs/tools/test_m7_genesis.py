"""D40 SPSL v2 confirmation boundaries after integrity verification.

Only the header and seal offsets under test use their wire layout. Section 1
and the dependency manifest are decoded projections, not full save codecs.
"""
from dataclasses import dataclass, replace
from struct import pack, unpack_from
import unittest

if __package__:
    from .test_m7_coop import parse_empty_progress, progress_slot
    from .test_m7_handoff import D40, MAX64
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_coop import parse_empty_progress, progress_slot
    from test_m7_handoff import D40, MAX64


@dataclass(frozen=True)
class Continuation:
    first: int
    next_unconfirmed: int
    zone: bytes
    # Independent owner projections for this run. One debit and receipt per
    # control, even for neutral input or a control without gameplay carry.
    debits: int = 0
    receipts: int = 0
    pending: tuple = ()

    def confirm(self, index, *, queue=False):
        if index != self.next_unconfirmed or index >= MAX64:
            raise ValueError("noncontiguous or exhausted control")
        return replace(self, next_unconfirmed=index + 1, debits=self.debits + 1,
                       receipts=self.receipts + 1,
                       pending=self.pending + ((index,) if queue else ()))


@dataclass(frozen=True)
class Snapshot:
    header: bytes
    seal: bytes
    manifest_tick: int
    section1: Continuation


def capture(state, generation):
    # Reserve all ones only for an empty prefix. Avoid first - 1 at zero.
    end = state.next_unconfirmed
    if not 0 <= state.first <= end <= MAX64:
        raise ValueError("prefix bounds")
    tick = MAX64 if end == state.first else end - 1
    extent = 17216 + 1024  # synthetic payload span plus mandatory framing
    header = pack("<4sIQIIQQQ80x", b"SPSL", 2, generation, 3, 0, extent - 40, 0, tick)
    seal = pack("<8sQQQ32x", b"SPSL2END", generation, tick, extent)
    return Snapshot(header, seal, tick, state)


def restore(slot, origin):
    generation, = unpack_from("<Q", slot.header, 8)
    body, = unpack_from("<Q", slot.header, 24)
    tick, = unpack_from("<Q", slot.header, 40)
    if (not generation or unpack_from("<QQQ", slot.seal, 8) != (generation, tick, body + 40)
            or slot.manifest_tick != tick):
        raise ValueError("inconsistent repeated fields")
    state = slot.section1
    if state.first != origin or not 0 <= origin <= MAX64:
        raise ValueError("run origin")
    if tick == MAX64:
        end = origin
    elif tick < origin:
        raise ValueError("tick precedes origin")
    else:
        end = tick + 1
    if (state.next_unconfirmed != end or state.debits != end - origin
            or state.receipts != end - origin or any(not origin <= i < end for i in state.pending)):
        raise ValueError("history disagrees with confirmed prefix")
    return state


class GenesisTests(unittest.TestCase):
    def test_import_then_first_control(self):
        self.assertIn("T_conf = next_unconfirmed − 1", D40)
        self.assertIn("SPSL2END", D40)
        for schema in (1, 2):
            source = progress_slot(schema)  # M6 generation 7
            zone = parse_empty_progress(source)
            for first in (0, 23, 2**32 + 23, MAX64 - 1):
                start = Continuation(first, first, zone)
                imported = capture(start, 1)
                self.assertEqual(imported.header[8:16], (1).to_bytes(8, "little"))
                self.assertEqual(imported.header[40:48], b"\xff" * 8)
                self.assertEqual(imported.seal[16:24], b"\xff" * 8)
                self.assertEqual(imported.manifest_tick, MAX64)
                # The private comparison with G1 must not consume the live row.
                probe = start.confirm(first, queue=True)
                resumed = restore(imported, first)
                self.assertEqual(resumed, Continuation(first, first, bytes(range(16))))
                after = resumed.confirm(first, queue=True)
                self.assertEqual(after, probe)
                saved = capture(after, 2)
                self.assertEqual(saved.header[40:48], first.to_bytes(8, "little"))
                self.assertEqual(restore(saved, first), after)
                self.assertEqual(after.pending, (first,))
                self.assertRaises(ValueError, after.confirm, first)
                self.assertLess(resumed.next_unconfirmed, after.next_unconfirmed)
                self.assertGreater(imported.manifest_tick, saved.manifest_tick)
            self.assertEqual(source, progress_slot(schema))

    def test_neutral_prefix_is_history_before_first_live_row(self):
        first = 2**32 - 2
        c0 = first + 14
        state = Continuation(first, first, b"zone")
        for index in range(first, c0 + 1):
            state = state.confirm(index)
            slot = capture(state, 2 + index - first)
            self.assertEqual(slot.manifest_tick, index)
            self.assertEqual(restore(slot, first).next_unconfirmed, index + 1)
            self.assertRaises(ValueError, restore, slot, c0)

    def test_same_run_order_and_cold_fallback(self):
        # Even an exact SPSV inner prefix at byte 40 is an ordinary v2 tick.
        first = int.from_bytes(b"SPSV\x01\0\0\0", "little")
        genesis = Continuation(first, first, b"zone")
        one = genesis.confirm(first)
        two = one.confirm(first + 1)
        slots = [capture(state, gen) for gen, state in enumerate((genesis, one, two), 1)]
        self.assertEqual(slots[1].header[40:48], b"SPSV\x01\0\0\0")
        # A delayed callback for the empty prefix cannot advance live play.
        head = first
        accepted = []
        for i in (1, 0, 1, 2, 0):
            end = restore(slots[i], first).next_unconfirmed
            if end > head:
                accepted.append(i)
                head = end
        self.assertEqual(accepted, [1, 2])
        # Recovery validates each generation against its own projection.
        # If the successor is damaged, generation 1 is still a playable start.
        damaged = replace(slots[1], manifest_tick=MAX64)
        self.assertRaises(ValueError, restore, damaged, first)
        self.assertEqual(restore(slots[0], first).confirm(first), one)

    def test_last_cursor_does_not_wrap(self):
        first = MAX64 - 2
        final = Continuation(first, first, b"zone").confirm(first).confirm(MAX64 - 1)
        saved = capture(final, MAX64)  # generation is independent of the tick
        self.assertEqual(saved.manifest_tick, MAX64 - 1)
        self.assertEqual(restore(saved, first).next_unconfirmed, MAX64)
        self.assertRaises(ValueError, final.confirm, MAX64)
        self.assertRaises(ValueError, capture, replace(final, next_unconfirmed=MAX64 + 1), 1)

    def test_resealed_disagreements_and_false_genesis(self):
        first = 7
        empty = Continuation(first, first, b"zone")
        one = empty.confirm(first)
        for state, wrong in ((empty, one), (one, empty)):
            slot = capture(state, 1)
            for name, offset in (("header", 8), ("header", 24), ("header", 40),
                                 ("seal", 8), ("seal", 16), ("seal", 24)):
                data = bytearray(getattr(slot, name))
                data[offset] ^= 1
                self.assertRaises(ValueError, restore, replace(slot, **{name: bytes(data)}), first)
            self.assertRaises(ValueError, restore, replace(slot, manifest_tick=0), first)
            self.assertRaises(ValueError, restore, replace(slot, section1=wrong), first)
            self.assertRaises(ValueError, restore, replace(slot, section1=replace(state, first=6)), first)
        # Even mutually agreeing tick copies cannot certify a forged prefix.
        for invalid in (replace(empty, debits=1), replace(empty, receipts=1),
                        replace(empty, pending=(first,)), replace(empty, pending=(first - 1,)),
                        replace(empty, next_unconfirmed=first + 1)):
            self.assertRaises(ValueError, restore, capture(invalid, 1), first)
        earlier = capture(Continuation(6, 6, b"zone").confirm(6), 1)
        self.assertRaises(ValueError, restore, replace(earlier, section1=empty), first)


if __name__ == "__main__":
    unittest.main()
