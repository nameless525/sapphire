"""D34, D38 and D39 byte controls at M6 185b06b4. No VM, GPU or checkout required."""
from pathlib import Path
import re
from struct import Struct
import sys
from typing import NamedTuple
import unittest

if __package__:
    from . import test_m7_polity as polity
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_polity as polity


def uint(value, width):
    return type(value) is int and 0 <= value < 1 << width


def selection(lo, hi, count, key):
    """D34 first projected polity, selection stage 1, result_b=0. Keep limbs separate."""
    if not uint(count, 8) or count > 58 or not uint(key, 32) or not key:
        raise ValueError("invalid selection")
    for half in (lo, hi):
        if type(half) not in (int, float) or not 0 <= half < 2**32 or half != int(half):
            raise ValueError("invalid Luau u32")
    if int(hi) >> max(0, count - 32) or int(lo) >> min(32, count):
        raise ValueError("position outside the visible roster")
    return Struct("<BBBBHHIIII").pack(3, 1, 0, 0, 0, 1, int(lo), int(hi), 0, key)


class Selection(unittest.TestCase):
    def test_luau_limbs_equal_wasm_command_across_every_roster_size(self):
        for count in range(59):
            for index in range(count):
                roster = polity.project([(100 + i, int(i == index), True)
                                         for i in range(count)], 42)
                mask = 1 << index
                command = selection(float(mask & 0xffffffff), float(mask >> 32), count, 1)
                self.assertEqual(command, polity.response(roster, 1))
                self.assertEqual(command[8:16], mask.to_bytes(8, "little", signed=True))
                self.assertEqual(polity.resolve(command, {1: roster}, roster), (42, (100 + index,)))
            invalid = 1 << count
            self.assertRaises(ValueError, selection, invalid & 0xffffffff, invalid >> 32, count, 1)
        self.assertEqual(selection(-0., 0., 0, 1), polity.response(polity.project([], 0), 0))

    def test_noncontiguous_mask_and_invalid_limbs(self):
        roster = polity.project([(i, int(i in (0, 57)), True) for i in range(58)], 17)
        roster = polity.Invocations(1, 2**32-2).issue(roster)
        command = selection(1., float(1 << 25), 58, roster.invocation)
        self.assertEqual(command, bytes.fromhex("03010000 00000100 01000000 00000002 00000000 ffffffff"))
        self.assertEqual(command, polity.response(roster, 2))
        # Forming one binary64 value changes this valid command.
        self.assertNotEqual(int(float((1 << 57) | 1)), (1 << 57) | 1)
        self.assertEqual(polity.resolve(command, {roster.invocation: roster}, roster), (17, (0, 57)))
        full = selection(float(2**32-1), float(2**26-1), 58, 1)
        self.assertEqual(int.from_bytes(full[8:16], "little"), 2**58-1)
        for bad in (True, -1, 2**32, 0.5, "1", float("nan"), float("inf")):
            self.assertRaises(ValueError, selection, bad, 0, 58, 1)
            self.assertRaises(ValueError, selection, 0, bad, 58, 1)
        for count, key in ((59, 1), (True, 1), (1, True), (58, 0), (1, 2**32)):
            self.assertRaises(ValueError, selection, 0, 0, count, key)


# crates/sapphire_render/src/gpu_types.rs. M6 uses a padded mat3x3 of three vec4 columns.
INSTANCE = Struct("<16f12f16fIffI")
# D38 word at byte 188. Each half is one sample, phase in bits 0-9 and amplitude in bits 10-15.
WING = Struct("<HH")


def wing(record, current, last_drawn=None):
    """D38 quantized samples. Supply None for last_drawn on any discontinuity."""
    if type(record) is not bytes or len(record) != INSTANCE.size:
        raise ValueError("invalid inherited instance")
    if current is None:  # Changing back to an ordinary M6 mesh clears the entire word.
        return record[:-4] + bytes(4)
    previous = current if last_drawn is None else last_drawn
    for pair in (current, previous):
        if type(pair) is not tuple or len(pair) != 2 or not (uint(pair[0], 10) and uint(pair[1], 6)):
            raise ValueError("invalid phase or amplitude")
    return record[:-4] + WING.pack(*(phase | amp << 10 for phase, amp in (current, previous)))


class InstanceHistory(unittest.TestCase):
    def test_word_is_visible_and_does_not_alias_dissolve_or_matrix_padding(self):
        self.assertEqual(INSTANCE.size, 192)
        record = INSTANCE.pack(*range(44), 0xaabbccdd, .5, .75, 0)
        image = wing(record, (0x312, 0x34), (0x156, 0x08))
        self.assertEqual(image[:188], record[:188])
        self.assertEqual(INSTANCE.unpack(image)[-4:], (0xaabbccdd, .5, .75, 0x2156d312))
        self.assertEqual(wing(image, None), record)
        for i in range(1024):
            pair, last = (i, 63 - i % 64), (1023 - i, i % 64)
            word, = Struct("<I").unpack(wing(record, pair, last)[188:])
            self.assertEqual((word & 1023, word >> 10 & 63, word >> 16 & 1023, word >> 26), pair + last)
            self.assertEqual(wing(record, pair)[188:190], wing(record, pair)[190:])
        for invalid in ((1,), (-1, 0), (1, 64), (1024, 1), (True, 1), (1., 2), [1, 2]):
            self.assertRaises(ValueError, wing, record, invalid)
            self.assertRaises(ValueError, wing, record, (1, 2), invalid)
        self.assertRaises(ValueError, wing, record[:-1], (1, 2))

    def test_static_transform_skipped_sample_stop_and_rebind(self):
        first, skipped, last = (1023, 60), (0, 61), (1, 63)
        old = wing(bytes(192), first)
        # A proposed sample can be culled or outside the upload limit.
        self.assertNotEqual(wing(old, skipped, first), old)
        moving = wing(old, last, first)
        self.assertEqual(moving[188:], WING.pack(1 | 63 << 10, 1023 | 60 << 10))
        self.assertNotEqual(wing(old, last, skipped), moving)
        rest = wing(moving, last, last)
        self.assertEqual(wing(moving, last), rest)  # Same after a history reset.
        self.assertEqual(wing(rest, last, last), rest)
        frames = (old, moving, rest, rest)
        # On the existing scene.rs::flush whole-record path, both changes cost 192 B.
        self.assertEqual(sum(len(b) for a, b in zip(frames, frames[1:]) if a != b), 384)
        self.assertEqual(wing(rest, (0, 0))[188:], bytes(4))


WATER = Struct("<IHBB")
IDLE, DASH, LEDGE = range(3)
SWIM, DIVE = 3, 4
# movement.rs::TraversalMode::ALL, graph/v2/condition.rs::operand. Resolve
# only a mode operand. Never do text replacement in arbitrary graph source.
G1 = ("None", "Climbing", "Gliding", "Swimming", "Diving")


def graph_operand(label):
    if type(label) is not str:
        raise ValueError("invalid mode token")
    name = {"SwimSurface": "Swimming", "Dive": "Diving"}.get(label, label)
    return name, G1.index(name)


class Runner(NamedTuple):
    """Trusted projection of the same-cut controller and action, indexed by canonical slot."""
    actor: int
    generation: int
    mode: int
    action: int = IDLE
    duration: int = 0
    step: int = 0


def water_image(owners, *, legacy=False):
    """Negotiated D8 base modes. The fixture excludes optional modes and uses zero-based steps."""
    if type(owners) is not tuple or len(owners) not in (64, 256):
        raise ValueError("invalid canonical slot count")
    data = bytearray(512 if len(owners) == 64 else 4096)
    actors = set()
    for slot, row in enumerate(owners):
        if row is None:
            continue
        if (type(row) is not Runner or not uint(row.actor, 32) or not row.actor or row.actor in actors
                or not uint(row.generation, 32) or not row.generation or not uint(row.mode, 8)
                or row.mode > DIVE or not uint(row.action, 8) or not uint(row.step, 16)
                or not uint(row.duration, 32)):
            raise ValueError("invalid owner or action")
        actors.add(row.actor)
        if row.action == IDLE:
            if row.step or row.duration:
                raise ValueError("nonzero idle progress")
            continue
        if (legacy or (row.action, row.mode) not in ((DASH, DIVE), (LEDGE, SWIM))
                or not row.step < row.duration <= 65536):
            raise ValueError("unrepresentable active action")
        WATER.pack_into(data, slot * WATER.size, row.generation, row.step, row.action, 0)
    return bytes(data)


def restore(raw, saved, expected, version=1):
    """Check the existing owner domain and its exact progress before returning any action bytes."""
    if type(raw) is not bytes or type(version) is not int or version not in (0, 1):
        raise ValueError("invalid AQ1 framing")
    image = water_image(saved, legacy=version == 0)
    if (raw != (image if version == 1 else b"") or image != water_image(expected)
            or saved != expected):
        raise ValueError("stale owner or mismatched payload")
    return image


class WaterCook(unittest.TestCase):
    def test_legacy_graph_names_and_author_aliases(self):
        root = Path(__file__).resolve().parents[1] / "subsystems"
        d8, = root.glob("*/m7-d8-*.md")
        modes = re.findall(r"\b(None|Climbing|Gliding|Swimming|Diving)=(\d+)\b",
                           d8.read_text(encoding="utf-8"))
        self.assertEqual({(name, int(code)) for name, code in modes},
                         {(name, i) for i, name in enumerate(G1)})
        # The M6 compiler accepts the canonical spelling and rejects both
        # author aliases. The mode opcode carries the same u8 as the controller.
        for spelling, code in (("SwimSurface", SWIM), ("Dive", DIVE)):
            self.assertNotIn(spelling, G1)
            self.assertEqual(graph_operand(spelling), (G1[code], code))
            self.assertEqual(graph_operand(G1[code]), graph_operand(spelling))
        for token in ("WallRun", "Swing", "Vault", "Driving", "Crouch", "Prone",
                      "DiveStart", "SwimSurface ", "swimming", 3):
            self.assertRaises(ValueError, graph_operand, token)

    def test_last_slot_legacy_idle_and_desktop_tail(self):
        for count, size in ((64, 512), (256, 4096)):
            empty = (None,) * (count-2)
            for mode in range(5):  # M6 TraversalMode::ALL in movement.rs.
                migrated = empty + (Runner(1, 1, mode), None)
                self.assertEqual(restore(b"", migrated, migrated, 0), bytes(size))
                self.assertRaises(ValueError, restore, bytes(size), migrated, migrated, 0)
            rows = empty + (Runner(1, 0x12345678, SWIM, LEDGE, 500, 258),
                            Runner(0xffffffff, 0xffffffff, DIVE, DASH, 65536, 65535))
            image = water_image(rows)
            golden = (bytes(len(empty)*8) + bytes.fromhex("78563412 0201 0200 ffffffff ffff 0100")
                      + bytes(size-count*8))
            self.assertEqual(image, golden)
            self.assertEqual(restore(golden, rows, rows), golden)
            self.assertRaises(ValueError, restore, b"", rows, rows, 0)
            for version in (False, True, 2):
                self.assertRaises(ValueError, restore, image, rows, rows, version)
            for bad in (image[:-1], image+b"\0", bytearray(image)):
                self.assertRaises(ValueError, restore, bad, rows, rows)
            # One altered byte in every active field, vacant row and the DA zero tail.
            for index in [0, size-1, *range(len(empty)*8, count*8)]:
                corrupted = bytearray(image)
                corrupted[index] ^= 1
                self.assertRaises(ValueError, restore, bytes(corrupted), rows, rows)

    def test_compaction_and_same_generation_swap_are_not_identity_checks(self):
        # ActorTable::iter drops the first actor and shifts both survivors down.
        a = Runner(101, 7, DIVE, DASH, 4, 1)
        b = a._replace(actor=102)
        original = (Runner(7, 1, SWIM), a, b) + (None,)*61
        retired = (None,) + original[1:]
        image = water_image(retired)
        self.assertEqual(image, water_image(original))
        packed = (a, b) + (None,)*62
        self.assertNotEqual(image, water_image(packed))
        swap = (None, b, a) + (None,)*61
        self.assertEqual(image, water_image(swap))
        for other in (original, swap, packed, (None, a._replace(generation=8), b) + (None,)*61):
            self.assertRaises(ValueError, restore, image, retired, other)
        self.assertEqual(restore(image, retired, retired), image)

    def test_invalid_owners_are_rejected_on_either_side(self):
        active = Runner(1, 1, SWIM, LEDGE, 7, 1)
        rows = (active,) + (None,)*63
        image = water_image(rows)
        for invalid in (dict(actor=0), dict(actor=True), dict(generation=2**32),
                        dict(generation=True), dict(mode=DIVE), dict(mode=5),
                        dict(action=IDLE), dict(action=3), dict(step=7), dict(step=-1),
                        dict(step=True), dict(duration=65537), dict(duration=0)):
            bad = (active._replace(**invalid),) + rows[1:]
            self.assertRaises(ValueError, restore, image, bad, rows)
            self.assertRaises(ValueError, restore, image, rows, bad)
        for bad in ((active, active) + rows[2:], rows[:-1], rows+(None,), list(rows)):
            self.assertRaises(ValueError, water_image, bad)


if __name__ == "__main__":
    unittest.main()
