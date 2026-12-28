"""D36/D40 design vectors for owner assists, using small synthetic rosters.

Only the tuning roots and assist command fields use production encodings.
Checkpoint hashes below compare projections, not full engine checksums.
"""
from dataclasses import dataclass, replace
from itertools import islice, product
from math import isfinite
from pathlib import Path
import sys
from struct import Struct, pack
import unittest

if __package__:
    from .test_m7_handoff import require, short_root
    from .test_m7_preferences import Store, pack as preferences
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_handoff import require, short_root
    from test_m7_preferences import Store, pack as preferences


# Pinned default_targeting.ron and default_timing_assist.ron.
WEIGHTS = ((1.6, .5, 1, 12, 16, .12), (.3, .15, 1.5, 14, 18, .15),
           (.9, .3, 1.25, 12, 16, .15), (.1, .05, 1.8, 18, 22, .2))
WIDTHS = ((0, 0), (3, 15), (6, 30))
NORMAL = b"\x01\x00"
STRONG = b"\x02\x02"
WEAK = b"\x00\x01"
ENTRY = Struct("<BHQ2s")  # slot, owner incarnation, human actor, pair
HEADER = Struct("<QQQQB")  # run, epoch, next control, gameplay, active mask
CHANGE = Struct("<HI2s")
MAX64 = (1 << 64) - 1
MAX_MOVE_TICKS = 3600
TABLE = Struct("<6f")


def roots(weights=WEIGHTS, widths=WIDTHS):
    """Validate once at agreement, in the same binary32 domain as the reader."""
    tables = freeze(weights, 4, "targeting tables")
    require(len(tables) == 4, "targeting tables")
    targeting = bytearray(b"Sapphire/Targeting/2")
    for index, table in enumerate(tables):
        reason = ("soft_lock", "touch", "touch_weak", "touch_strong")[index]
        row = freeze(table, 6, reason)
        require(len(row) == 6 and all(type(x) in (int, float) for x in row), reason)
        try:
            values = TABLE.unpack(TABLE.pack(*map(float, row)))
        except OverflowError as exc:
            raise ValueError(reason) from exc
        require(all(isfinite(x) and x >= 0 for x in values)
                and 0 < values[3] <= values[4], reason)
        targeting.extend(TABLE.pack(*(x or 0. for x in values)))
    steps = tuple(freeze(w, 2, "timing step") for w in freeze(widths, 3, "timing steps"))
    require(len(steps) == 3 and all(len(w) == 2 and all(
        type(x) is int and 0 <= x <= MAX_MOVE_TICKS for x in w) for w in steps), "timing steps")
    off, wide, wider = steps
    require(off == (0, 0) and any(wide) and all(a <= b for a, b in zip(wide, wider)),
            "timing order")
    return short_root(targeting) + short_root(b"Sapphire/TimingAssist/1" + pack("<4I", *wide, *wider))


def freeze(values, maximum, reason):
    """Capture one-shot inputs once, stopping at the first excess item."""
    try:
        items = tuple(islice(values, maximum+1))
    except TypeError as exc:
        raise ValueError(reason) from exc
    require(len(items) <= maximum, reason)
    return items


PINNED = roots()


def owner_key(pair):
    return (type(pair) is tuple and len(pair) == 2
            and type(pair[0]) is int and 0 <= pair[0] <= 3
            and type(pair[1]) is int and 0 <= pair[1] < 65536)


def actor_bound(actor):
    # This checkpoint deliberately uses a wide field. ActorId stays NonZeroU32.
    return type(actor) is int and 0 < actor < (1 << 32)


def checked(pair):
    pair = freeze(pair, 2, "assist pair")
    require(len(pair) == 2 and all(type(v) is int and 0 <= v <= 2 for v in pair), "assist pair")
    return bytes(pair)


class Roster(tuple):
    """Validate at entry, reuse unchanged immutable bindings on ordinary rows."""
    __slots__ = ()

    def __new__(cls, entries):
        rows = super().__new__(cls, freeze(entries, 4, "roster size"))
        require(1 <= len(rows) <= 4, "roster size")
        last, actors = -1, set()
        for row in rows:
            require(type(row) is tuple and len(row) == 4, "roster entry")
            slot, owner, actor, pair = row
            require(owner_key(row[:2]) and actor_bound(actor) and actor not in actors, "roster binding")
            require(last < slot, "roster order")
            require(type(pair) is bytes and checked(pair) == pair, "roster pair")
            last = slot
            actors.add(actor)
        return rows

    def changed(self, commands):
        require(type(commands) is bytes and len(commands) <= len(self) * CHANGE.size and
                len(commands) % CHANGE.size == 0, "command length")
        bound = {s for s, *_ in self}
        changes = {}
        last = -1
        for tag, size, pair in CHANGE.iter_unpack(commands):
            slot = tag - 0x180
            require(last < slot and slot in bound, "slot")
            require(size == 2, "payload length")
            changes[slot] = pair
            last = slot
        return Roster((s, o, a, changes.get(s, p)) for s, o, a, p in self)


def resolve(pair, touch=True):
    # One new candidate 16 m ahead. Six perfect ticks, thirteen iframe
    # ticks, counter opens on dodge and stays open for 45 + bonus ticks.
    weights = WEIGHTS[(2, 1, 3)[pair[0]]] if pair is not None and touch else WEIGHTS[0]
    dodge, counter = WIDTHS[pair[1] if pair is not None else 0]
    return 16 <= weights[3], min(6 + dodge, 13), 45 + counter


@dataclass(frozen=True)
class State:
    run: int = 40
    epoch: int = 6
    control: int = 80
    gameplay: int = 14
    roster: tuple = Roster(((0, 1, 101, NORMAL), (2, 3, 205, WEAK)))

    def __post_init__(self):
        require(all(type(v) is int and 0 <= v <= MAX64
                    for v in (self.run, self.epoch, self.control, self.gameplay)), "clock bounds")
        if type(self.roster) is not Roster:
            object.__setattr__(self, "roster", Roster(self.roster))

    def save(self):
        mask = 0
        body = bytearray()
        for slot, owner, actor, pair in self.roster:
            mask |= 1 << slot
            body.extend(ENTRY.pack(slot, owner, actor, pair))
        return HEADER.pack(self.run, self.epoch, self.control, self.gameplay, mask) + body

    def root(self, tables=None):
        tables = PINNED if tables is None else tables
        require(type(tables) is bytes and len(tables) == 64, "tuning roots")
        return short_root(tables + self.save())

    def verify_owner(self, sender, submitted):
        sender = freeze(sender, 2, "submission mismatch")
        require(owner_key(sender), "submission mismatch")
        expected = (*sender, checked(submitted))
        require(any((s, o, p) == expected for s, o, _, p in self.roster), "submission mismatch")

    @classmethod
    def restore(cls, data, expected):
        require(type(data) is bytes and type(expected) is bytes, "checkpoint")
        count, extra = divmod(len(data) - HEADER.size, ENTRY.size)
        require(1 <= count <= 4 and not extra, "size")
        *fields, mask = HEADER.unpack_from(data)
        state = cls(*fields, tuple(ENTRY.iter_unpack(data[HEADER.size:])))
        require(mask and state.save() == data and short_root(PINNED + data) == expected, "checkpoint")
        return state

    def cut(self, bindings, joining):
        # The certified transition already verified new member submissions.
        bindings = tuple(freeze(row, 3, "roster binding")
                         for row in freeze(bindings, 4, "roster size"))
        require(all(len(row) == 3 and owner_key(row[:2]) and actor_bound(row[2])
                    for row in bindings), "roster binding")
        require(type(joining) is dict and len(joining) <= 4 and all(map(owner_key, joining)),
                "new owners only")
        previous = {(s, o): p for s, o, _, p in self.roster}
        keys = {(s, o) for s, o, _ in bindings}
        require(keys - previous.keys() == joining.keys(), "new owners only")
        pairs = {**previous, **joining}
        roster = tuple((s, o, a, checked(pairs[s, o])) for s, o, a in bindings)
        return replace(self, epoch=self.epoch + 1, roster=roster)

    def row(self, canonical=b"", *, agreed=True, carry=True):
        # Each fixture tag identifies a unique slot and native source.
        require(type(carry) is bool and type(agreed) is bool, "control flags")
        require(type(canonical) is bytes, "command bytes")
        require(agreed or not canonical, "barrier")
        roster = self.roster.changed(canonical) if canonical else self.roster
        end = State(self.run, self.epoch, self.control + 1, self.gameplay + carry, roster)
        return end, tuple(resolve(pair) for _, _, _, pair in roster) if carry else ()

    def read(self, actor, *, touch=True, brain=False, disabled=False):
        if brain or disabled or type(actor) is not int:
            return resolve(None)
        return resolve(next((p for _, _, a, p in self.roster if a == actor), None), touch)


def entry(slot, pair):
    require(type(slot) is int and 0 <= slot <= 3, "slot")
    return pack("<BH", 0x80 + slot, 2) + checked(pair)


def admit(state, wire, *, sender=(2, 3), epoch=6, run=40, control=80, native=True):
    sender = freeze(sender, 2, "owner")
    require(owner_key(sender), "owner")
    slot, owner = sender
    require(native is True and all(type(v) is int for v in (slot, owner, epoch, run, control))
            and (run, epoch, control) == (state.run, state.epoch, state.control)
            and any((s, o) == sender for s, o, *_ in state.roster), "owner")
    require(type(wire) is bytes and len(wire) == 5
            and wire[:3] == pack("<BH", 0x80 + slot, 2), "tag or length")
    return pack("<HI", 0x180 + slot, 2) + checked(wire[3:])


def extension(rows):
    body = b"".join(pack("<H", 5) + entry(2, STRONG) for _ in range(rows))
    return pack("<II", len(body) + 4, 0) + body


class AssistTests(unittest.TestCase):
    def test_iterator_bindings_and_exact_owner_map(self):
        state = State()
        state.verify_owner(iter((0, 1)), iter(NORMAL))
        self.assertEqual(admit(state, entry(2, STRONG), sender=iter((2, 3))),
                         admit(state, entry(2, STRONG)))
        for sender in ((False, 1.0), (0, True), (0.0, 1), (0,), (0, 1, 2)):
            self.assertRaises(ValueError, state.verify_owner, iter(sender), NORMAL)
        bindings = ((0, 1, 101), (1, 9, 303), (2, 3, 205))
        good = {(1, 9): NORMAL}
        self.assertEqual(state.cut(map(iter, bindings), good),
                         state.cut(bindings, {(1, 9): iter(NORMAL)}))
        for key in ((True, 9), (1, 9.0), (True, 9.0), (1,), (1, 9, 0)):
            self.assertRaises(ValueError, state.cut, bindings, {key: NORMAL})
        for bad in ((False, 1, 101), (0, 1.0, 101), (0, 1, 0), (0, 1, False)):
            self.assertRaises(ValueError, state.cut, (bad, *bindings[1:]), good)

    def test_actor_width_even_with_matching_checkpoint(self):
        maximum = State(roster=((0, 1, (1 << 32)-1, NORMAL),))
        self.assertEqual(State.restore(maximum.save(), maximum.root()), maximum)
        for actor in (0, 1 << 32, (1 << 32)+101, MAX64):
            self.assertRaises(ValueError, State, roster=((0, 1, actor, NORMAL),))
            self.assertRaises(ValueError, State().cut, ((0, 1, actor),), {})
            data = HEADER.pack(40, 6, 80, 14, 1) + ENTRY.pack(0, 1, actor, NORMAL)
            self.assertRaises(ValueError, State.restore, data, short_root(PINNED+data))
        self.assertRaises(ValueError, entry, True, NORMAL)

    def test_exact_agreement_bytes_and_dormant_tuning_bounds(self):
        self.assertEqual(roots(map(iter, WEIGHTS), map(iter, WIDTHS)), bytes.fromhex(
            "1b4029c9f90d7f82c07d733c442a3be54157b7bb39379418cbf17a88151f0715"
            "d3c83205d4fea13b4b1568dc1ea49e4debc9263ae6f3b42a8a2613eca0424e47"))

        def last(x):
            return WEIGHTS[:3] + ((x, *WEIGHTS[3][1:]),)

        for zero in (-0., -1e-50):
            self.assertEqual(roots(last(zero)), roots(last(0)))
        for bad in (True, None, -1, 1e50, float("inf"), float("nan")):
            self.assertRaisesRegex(ValueError, "touch_strong", roots, last(bad))
        for bad in (WEIGHTS[:3], WEIGHTS*2, WEIGHTS[:3]+((0, 0, 0, 1e-50, 1, 0),),
                    WEIGHTS[:3]+((1, 1, 1, 2, 1, 0),)):
            self.assertRaises(ValueError, roots, bad)
        for bad in (WIDTHS[:2], WIDTHS*2, ((1, 0), *WIDTHS[1:]), ((0, 0), (0, 0), WIDTHS[2]),
                    *(WIDTHS[:2]+(w,) for w in ((3, 14), (2, 16), (3601, 30), (6, 30.0)))):
            self.assertRaises(ValueError, roots, widths=bad)
        self.assertEqual(len(roots(widths=((0, 0), (0, 3600), (0, 3600)))), 64)

    def test_imported_settings_cannot_change_replay(self):
        raw = preferences([4, {"auto_target": "Weak", "timing_assist": "Wide",
                               "remapped": [["light.gamepad", "LeftShoulder"]]}])
        local = Store(raw)
        local.publish(None, reviewed=raw, bindings=[["Combat", "light", "light.gamepad", "LeftShoulder"],
                                                   ["Combat", "jump", "jump.gamepad", "West"]])
        remote = Store()
        remote.publish(None, auto_target="Strong", timing_assist="Wider")
        opening = State()

        def desired(machine):
            profile = machine.read()
            return bytes((("Weak", "Normal", "Strong").index(profile["auto_target"]),
                          ("Off", "Wide", "Wider").index(profile["timing_assist"])))

        command = admit(opening, entry(0, desired(local)), sender=(0, 1))
        self.assertEqual(command, bytes.fromhex("8001 02000000 0001"))
        self.assertNotEqual(command, admit(opening, entry(0, desired(remote)), sender=(0, 1)))
        images = []
        for machine in (local, remote):
            self.assertNotEqual(desired(machine), NORMAL)
            state = State.restore(opening.save(), opening.root())
            self.assertEqual(state.read(101), (False, 6, 45))
            # Only the recorded owner's explicit change is replayed, even on a pause.
            confirmed, _ = state.row(command, carry=False)
            images.append((confirmed.root(), confirmed.row()))
            self.assertEqual(confirmed.read(101), (False, 9, 60))
        self.assertEqual(images[0], images[1])

    def test_immutable_checkpoint_and_wire(self):
        state = State()
        wire = entry(2, STRONG)
        self.assertRaises(ValueError, admit, state, bytearray(wire))
        self.assertRaises(ValueError, State.restore, bytearray(state.save()), state.root())
        self.assertRaises(ValueError, State.restore, state.save(), bytearray(state.root()))
        for value in (False, None, (), bytearray(), bytearray(admit(state, wire))):
            self.assertRaises(ValueError, state.row, value)

    def test_bindings_and_control_ranges_checked_before_publication(self):
        before = State()
        carried, results = before.row()
        self.assertIs(carried.roster, before.roster)
        self.assertEqual(results, tuple(before.read(a) for _, _, a, _ in before.roster))
        bindings = tuple(row[:3] for row in before.roster)
        self.assertEqual(before.cut(iter(bindings), {}).roster, before.roster)
        for bad in ((), bindings[::-1], bindings * 2, ((0, 1, 205), (2, 3, 205))):
            self.assertRaises(ValueError, before.cut, bad, {})
        self.assertRaises(ValueError, replace(before, control=MAX64).row)
        self.assertRaises(ValueError, replace(before, epoch=MAX64).cut, bindings, {})
        paused = replace(before, gameplay=MAX64)
        self.assertRaises(ValueError, paused.row)
        self.assertEqual(paused.row(carry=False)[0].gameplay, MAX64)
        self.assertEqual(before.root(), short_root(roots() + before.save()))
        self.assertRaises(ValueError, before.root, b"")
        self.assertRaises(ValueError, before.verify_owner, (0, True), NORMAL)

    def test_agreement_includes_dormant_tables_and_every_owner(self):
        state = State()
        state.verify_owner((0, 1), NORMAL)
        state.verify_owner((2, 3), WEAK)
        with self.assertRaisesRegex(ValueError, "submission mismatch"):
            state.verify_owner((2, 3), NORMAL)
        other = WEIGHTS[:3] + ((.1, .05, 1.8, 17, 22, .2),)
        self.assertEqual(len(roots()), 64)
        self.assertNotEqual(state.root(), state.root(roots(weights=other)))
        self.assertNotEqual(state.root(), state.root(roots(widths=WIDTHS[:2]+((6, 31),))))
        for index in range(2):
            images = set()
            for pair in product(range(3), repeat=2):
                roster = list(state.roster)
                roster[index] = (*roster[index][:3], bytes(pair))
                images.add(replace(state, roster=tuple(roster)).root())
            self.assertEqual(len(images), 9)

    def test_authentication_and_order(self):
        before = State()
        good = entry(2, STRONG)
        for kwargs in (dict(sender=(0, 1)), dict(sender=(2, 4)), dict(epoch=5),
                       dict(control=81), dict(run=41), dict(native=False), dict(native=1),
                       dict(epoch=6.0), dict(sender=(2, 3.0))):
            with self.assertRaises(ValueError):
                admit(before, good, **kwargs)
        for pair in ((256, 0), (-1, 1), (0, 3), (3, 1), (0,), (1, 2, 0), (True, 1), (1.0, 0)):
            with self.assertRaises(ValueError):
                checked(pair)
        for wire in (good[:-1], good+b"x", good[:1]+b"\x03"+good[2:], good[:4]+b"\xff"):
            with self.assertRaises(ValueError):
                admit(before, wire)
        one = admit(before, good)
        two = admit(before, entry(0, WEAK), sender=(0, 1))
        for invalid in (one+one, one+two, one[:-1], one[:2]+b"\x00"+one[3:]):
            with self.assertRaises(ValueError):
                before.row(invalid)
        after, combat = before.row(two+one)
        self.assertEqual(combat, ((False, 9, 60), (True, 12, 75)))
        self.assertEqual(after.read(205, touch=False), (False, 12, 75))
        for kwargs in (dict(brain=True), dict(disabled=True)):
            self.assertEqual(after.read(205, **kwargs), (False, 6, 45))
        self.assertEqual(after.read(999), (False, 6, 45))

    def test_idle_correction_and_common_checkpoint(self):
        opening = State()
        cmd = admit(opening, entry(2, STRONG))
        with self.assertRaisesRegex(ValueError, "barrier"):
            opening.row(cmd, agreed=False)
        predicted, _ = opening.row(agreed=False)
        restored = State.restore(opening.save(), opening.root())
        changed, combat = restored.row(cmd, carry=False)
        unchanged, _ = restored.row(carry=False)
        self.assertNotEqual(changed.root(), unchanged.root())
        self.assertEqual((combat, changed.gameplay), ((), 14))
        self.assertNotEqual(predicted.read(205), changed.read(205))
        self.assertEqual(changed.row()[1][1], (True, 12, 75))
        with self.assertRaises(ValueError):
            State.restore(unchanged.save(), changed.root())
        self.assertEqual(State.restore(changed.save(), changed.root()).row(), changed.row())

    def test_join_transfer_slot_reuse_and_replay(self):
        opening = State()
        cmd = admit(opening, entry(2, STRONG))
        checkpoint, _ = opening.row(cmd, carry=False)
        bindings = ((0, 1, 205), (2, 3, 101), (3, 7, 303))
        with self.assertRaisesRegex(ValueError, "new owners"):
            checkpoint.cut(bindings, {(3, 7): WEAK, (2, 3): WEAK})
        outputs = []
        joiner = (3, 7)
        peers = (
            ((0, 1), WEAK, checkpoint),
            ((2, 3), NORMAL, opening.row(cmd, carry=False)[0]),
            (joiner, STRONG, State.restore(checkpoint.save(), checkpoint.root())),
        )
        proposals = {owner: local for owner, local, _ in peers if owner == joiner}
        for owner, local, start in peers:
            joined = start.cut(bindings, proposals)
            if owner == joiner:
                joined.verify_owner(owner, local)
            else:
                with self.assertRaisesRegex(ValueError, "new owners only"):
                    start.cut(bindings, {**proposals, owner: local})
            outputs.append((joined.root(), joined.row()))
        self.assertEqual(len(set(outputs)), 1)
        self.assertEqual(joined.read(101), (True, 12, 75))
        self.assertEqual(joined.read(205), (False, 6, 45))
        self.assertEqual(joined.read(303), (True, 12, 75))
        rekey = joined.cut(bindings, {})
        self.assertEqual(rekey.roster, joined.roster)
        fresh = rekey.cut(((0, 1, 205), (2, 9, 408)), {(2, 9): WEAK})
        self.assertEqual(fresh.read(408), (False, 9, 60))
        with self.assertRaises(ValueError):
            admit(fresh, entry(2, STRONG), control=fresh.control, epoch=fresh.epoch)

    def test_extensions_and_link_credit(self):
        self.assertEqual(len(admit(State(), entry(2, STRONG))), 8)
        self.assertEqual([len(extension(n)) for n in range(1, 5)], [15, 22, 29, 36])
        self.assertLessEqual(len(extension(4)), 42)
        for extra, count in ((0, 3), (15, 2)):
            self.assertEqual((1536 - 1486 - extra) // len(extension(1)), count)
        # Half-open rolling second. Include outstanding reservations and
        # the least-funded link, independently of steady shaper credit.
        def fits(now):
            used = sum(cost for t, cost in [(0, 1), (500, 2215)] if now-1000 < t <= now)
            return all(total + 2 + len(extension(1)) <= 2232 for total in (1486, used))
        self.assertFalse(fits(999))
        self.assertTrue(fits(1000))


if __name__ == "__main__":
    unittest.main()
