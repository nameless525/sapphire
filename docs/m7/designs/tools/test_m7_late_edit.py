"""Mixed-transition companion to Apocalypse. Synthetic state, no engine or device claims.

The private fixture has one registered 512 B stripe per named value. JSON is
only a deterministic test image. Charge worst-case raw framing even for a
single-byte change. No SZV compression, native solver or filesystem is timed.
"""

from dataclasses import dataclass
import hashlib
import json
from struct import pack
import unittest

if __package__:
    from . import test_m7_timing as timing, test_m7_wcs as wcs
    from .test_m7_coop import ACK, SOURCE, StoreModel
    from .test_m7_handoff import ACTOR, commands, group_start, short_root
    from .test_m7_runtime import D, Pump, Row, State
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_timing as timing
    import test_m7_wcs as wcs
    from test_m7_coop import ACK, SOURCE, StoreModel
    from test_m7_handoff import ACTOR, commands, group_start, short_root
    from test_m7_runtime import D, Pump, Row, State


LIVE = 42 + 14
FIRST = LIVE + 4 * 18
GRANT = ((2, b"grant"),)  # committed fixture decision, no native token
PERIOD = 16_666_667
LIMIT = 10_240
CORRIDOR = ((7, 1), (7, 2))


def action(x):
    return ACTOR.pack(2, 1, 1, 0, 0, x, 0, 0) if x else b""


def group_root(previous, group, rows):
    data = b"Sapphire/Input/3" + previous + pack("<I", group)
    for c, (x, records) in enumerate(rows, LIVE + 4 * group):
        data += pack("<QIB4IB", c, 0, 15, *([c - 42] * 4), int(bool(x)))
        data += action(x) + commands(records)
    return short_root(data)


GROUPS = {17: ((0, ()),) * 3 + ((0, GRANT),),
          18: ((32, ()),) + ((0, ()),) * 3,
          19: ((0, ()),) * 4}
ROOTS = {16: bytes(32)}  # fixture's independently pinned prefix at C
for number, inputs in GROUPS.items():
    ROOTS[number] = group_root(ROOTS[number-1], number, inputs)


def prefix(axes):
    return group_root(ROOTS[17], 18, [(x, ()) for x in axes])


def predict(pump, elapsed, **budget):
    """Only 128 is reversible. Retain all credit beyond that entry barrier."""
    pump.balance += elapsed * 60
    allowed = max(0, 129 - (FIRST + pump.paid))
    if allowed:
        admit(7, **budget)
    held = max(0, pump.balance // D - allowed) * D
    pump.balance -= held
    attempts = pump.run(0, {}, 0)
    pump.balance += held
    return attempts


def image(value):
    return json.dumps(value, sort_keys=True, separators=(",", ":")).encode()


def checkpoint(step=127):
    """Known closing images from the common reset through the historical grant."""
    if not 123 <= step <= 127:
        raise ValueError("outside checkpoint prefix")
    return dict(clock=list(State(steps=step)), smoke=[0, 0], second=0, trigger=0,
                pending=[], contact=[step, 0], support=[7, True], grant=int(step == 127),
                permission_epoch=1, consumed=int(step == 127),
                revisions=[0] * 6, geometry=5, road=0, intact=True, wall=False, reaction=3)


def admit(stripes, *, free=LIMIT, receipts=1, headers=1, wrap=0):
    if any(type(n) is not int or n < 0 for n in (stripes, free, receipts, headers, wrap)):
        raise BufferError("lockstep")
    cost = 16 + 518 * stripes + wrap
    if free < LIMIT or min(receipts, headers) < 1 or cost > LIMIT:
        raise BufferError("lockstep")
    return cost


def stripe(value):
    data = image(value)
    if len(data) > 512:
        raise BufferError("unregistered spill")
    return data.ljust(512, b"\0")


def xor(a, b):
    return bytes(x ^ y for x, y in zip(a, b))


def phase_zero(world, row, *, surprise=False):
    """Keep first writes even when a second producer touches the same stripe."""
    first = {}

    def write(key, value):
        admit(len(set(first) | {key}))
        first.setdefault(key, stripe(world[key]))
        world[key] = value

    write("clock", list(State(*world["clock"]).apply(row)))
    write("trigger", 1)
    write("smoke", [64, 0])
    write("smoke", [64, 64])
    write("second", 1)
    write("pending", ["smoke", "shelf-loss"])
    write("contact", [128, world["clock"][-1]])
    write("support", [8, False])  # committed loss, installed at next opening
    if surprise:  # only this variant's predicted trajectory hits the structure
        for key, old in first.items():
            world[key] = json.loads(old.rstrip(b"\0"))
        raise BlockingIOError("unreserved fracture")
    return tuple((k, xor(first[k], stripe(world[k]))) for k in sorted(first))


def restore(closing, predecessor_digest):
    world = json.loads(closing.body)
    for key, delta in reversed(closing.undo):
        original = xor(stripe(world[key]), delta)
        world[key] = json.loads(original.rstrip(b"\0"))
    result = Frame(image(world))
    if result.digest != predecessor_digest:
        raise ValueError("wrong predecessor")
    return result


def read_ground(world, cache):
    """Wheel and controller sample the same patch of road and placed support."""
    if cache is None or cache[0] != world["geometry"]:
        return world["geometry"], world["road"], world["intact"]
    return cache


def edit(world, *, reverse=False, controllers=24, prior_cuts=0, carry=True):
    if not carry:
        return ()
    if controllers > 24:
        raise BufferError("ML controllers")
    # One seam, both jobs due now. Bind to the final geometry generation.
    seam = wcs.reserve({(0, 0): 128, (1, 0): 96}, [2, 3], {129: prior_cuts},
                       world["geometry"] + 4, 129, start=129)
    # Track WCS channels for the cloud and wall only. Other physical edits
    # are represented by successive geometry epochs in this reader fixture.
    clear, shelf = True, True
    for event in world["pending"]:
        if event == "smoke":
            cloud = wcs.Effect(wcs.SMOKE, tuple(zip(CORRIDOR, world["smoke"])))
            current, _, revisions, dirty = wcs.opening(wcs.Effect(), cloud, world["revisions"])
            if dirty.intersection(CORRIDOR) and revisions[1] != world["revisions"][1]:
                clear = wcs.clear_corridor(current, CORRIDOR)
            world["revisions"] = list(revisions)
        elif event == "shelf-loss":
            shelf = world["support"][1]
    world["pending"] = []
    before = read_ground(world, None)
    for source in ("shard", "wall", "crater"):
        world["geometry"] += 1
        if source == "wall":
            wall = wcs.Effect(wcs.WALL, (((7, 3), 1),))
            _, _, revisions, _ = wcs.opening(wcs.Effect(), wall, world["revisions"])
            world["revisions"] = list(revisions)
            world["wall"] = True
        if source == "crater":
            world["road"] = -250
    drive = read_ground(world, before)
    contact = world["reaction"]  # sole update uses the preceding committed FD2 state
    world["intact"] = False
    world["geometry"] += 1
    sweep = read_ground(world, drive)
    world["seam"] = seam
    pending = route(world)
    wcs.stage(seam, 129, world["geometry"], reverse=reverse)
    world["reaction"] += 1
    world["wake"] = [130, world["reaction"]]
    return clear, shelf, drive, contact, sweep, pending, route(world)


def route(world):
    """The fixture's only route crosses the wall."""
    seam = world["seam"]
    if seam["blocked"] or seam["generation"] != world["geometry"]:
        return "BLOCKED_TEMP"
    return "DISCONNECTED" if world["wall"] else "OPEN"


def first_use(world, cache=None):
    if world["wake"] != [130, world["reaction"]]:
        raise ValueError("stale wake")
    cloud = wcs.Effect(wcs.SMOKE, tuple(zip(CORRIDOR, world["smoke"])))
    return (read_ground(world, cache), wcs.clear_corridor(cloud, CORRIDOR),
            world["support"][1], world["reaction"], route(world))


@dataclass(frozen=True)
class Frame:
    body: bytes
    undo: tuple = ()
    reads: tuple = ()

    @property
    def rate(self):
        return json.loads(self.body)["clock"][0]

    @property
    def digest(self):
        return hashlib.sha256(self.body).digest()  # test image identity only

    def apply(self, row, records=()):
        world = json.loads(self.body)
        if records:
            if records != GRANT or world["clock"][2] != 126 or world["consumed"]:
                raise ValueError("invalid historical grant")
            world.update(grant=1, consumed=1)
        if world["clock"][2] == 127:
            undo = phase_zero(world, row)
            return Frame(image(world), undo)
        world["clock"] = list(State(*world["clock"]).apply(row))
        tick = world["clock"][2]
        reads = ()
        if 124 <= tick <= 127:
            world["contact"] = [tick, 0]
        elif tick == 129:
            reads = edit(world)
        elif tick == 130:
            reads = first_use(world)
            world.pop("wake")
        elif not 131 <= tick <= 135:
            raise ValueError("outside fixture")
        return Frame(image(world), reads=reads)

    def activate(self, reset_id):
        world = json.loads(self.body)
        group_start(world["clock"][2] + 1, LIVE)
        if reset_id != world["permission_epoch"] + 1:
            raise ValueError("reset sequence")
        world.update(grant=0, permission_epoch=reset_id)
        return Frame(image(world))


def effects(frames):
    """Two synthetic effects per control in a single run and roster epoch."""
    return [((1, 1, tick, sequence), payload)
            for tick, frame in frames.items()
            for sequence, payload in enumerate((frame.digest, image(frame.reads)))]


def recover(anchor, groups, acks, emitted, reference, delivered):
    """Private rebuild. Return the activated state and per-reader outstanding suffixes."""
    if anchor != Frame(image(checkpoint(123))):
        raise ValueError("not the common post-reset checkpoint")
    if len(emitted) != 4 or len(delivered) != 3:
        raise ValueError("missing recovery cursor")
    last = max(18, *emitted)  # group 18 already agreed, 129 confirmed and partially released
    previous, state = ROOTS[16], anchor
    rebuilt = {}
    for group in range(17, last + 1):
        rows = groups.get(group, ())
        previous = group_root(previous, group, rows)
        if len(rows) != 4 or not timing.ApocalypseTests.acknowledged(
                group, previous, acks.get(group, {})):
            raise ValueError("incomplete certificate")
        for tick, (x, records) in enumerate(rows, LIVE + 4 * group):
            state = state.apply(Row(x), records)
            if state != reference[tick]:
                raise ValueError("replay divergence")
            rebuilt[tick] = state
    receipts = effects(rebuilt)
    if any(before != receipts[:len(before)] for before in delivered):
        raise ValueError("released history changed")
    return state.activate(2), [receipts[len(before):] for before in delivered]


class LateEditTests(unittest.TestCase):
    def trace(self):
        self.assertEqual(FIRST, 128)
        opening = Frame(image(checkpoint()))
        p = Pump(opening)
        self.assertEqual(predict(p, 2 * PERIOD), [1])
        private = p.history[1][1]
        self.assertEqual((p.paid, p.confirmed, p.released), (1, 0, []))
        self.assertEqual(admit(len(private.undo)), 3642)
        self.assertEqual(predict(p, 0), [])
        self.assertEqual(p.balance, D + 40)
        packet = SOURCE.pack(0, 18, 0, 0, 0, 32, 0, 0, *([0] * 9))
        axes = SOURCE.unpack(packet)[5::3]
        expected = (32, 0, 0, 0)
        local = prefix(axes)
        acks = dict.fromkeys((1, 2, 3), ACK.pack(2, 18, prefix(expected)[:16]))
        self.assertTrue(timing.ApocalypseTests.acknowledged(18, local, acks))
        self.assertRaises(ValueError, timing.ApocalypseTests.acknowledged, 18,
                          prefix((32,) * 4), acks)

        c, end = FIRST + p.confirmed, FIRST + len(p.history) - 1
        actual = {i: Row(x) for i, x in enumerate(axes, 1)}
        mask = sum(1 << (4 * (tick - c) + 1) for tick in range(c, end)
                   if action(p.history[tick - FIRST + 1][0].movement) != action(axes[tick - FIRST]))
        self.assertEqual((c, end, mask), (128, 129, 2))
        first_changed = c + ((mask & -mask).bit_length() - 1) // 4
        predecessor = first_changed - FIRST
        restored = restore(p.history[predecessor + 1][1], opening.digest)
        self.assertEqual(restored, opening)
        self.assertRaises(ValueError, restore, private, private.digest)
        p.history[predecessor] = (Row(), restored)
        self.assertEqual(p.run(0, actual, 4), [1, 2])
        self.assertEqual((p.paid, p.confirmed, len(p.released), p.balance), (2, 2, 2, 40))
        self.assertEqual(p.paid * D + p.balance, 60 * 2 * PERIOD)
        corrected, final = [frame for _, frame in p.released]
        self.assertNotEqual(private.undo, corrected.undo)
        self.assertNotEqual(private.digest, corrected.digest)
        self.assertEqual(json.loads(corrected.body)["grant"], 1)
        ordered = Pump(opening)
        self.assertEqual(ordered.run(2 * PERIOD, {1: Row(32), 2: Row()}, 4), [1, 2])
        self.assertEqual(p.released, ordered.released)
        self.assertEqual(p.run(0, actual, 4), [])
        self.assertEqual(p.released, ordered.released)
        return corrected, final

    def test_correction_and_epoch_readers(self):
        corrected, final = self.trace()
        self.assertEqual(final.reads, (False, False, (8, -250, True), 3,
                                       (9, -250, False), "BLOCKED_TEMP", "DISCONNECTED"))
        world = json.loads(corrected.body)
        self.assertEqual(edit(world, carry=False), ())
        self.assertEqual(image(world), corrected.body)
        for pressure in (dict(controllers=25), dict(prior_cuts=1)):
            with self.assertRaises((BufferError, ValueError)):
                edit(world, **pressure)
            self.assertEqual(image(world), corrected.body)
        world["clock"] = list(State(*world["clock"]).apply(Row()))
        self.assertEqual(edit(world, reverse=True), final.reads)
        self.assertEqual(image(world), final.body)
        self.assertEqual(world["revisions"], [1, 2, 0, 0, 0, 2])
        self.assertEqual(first_use(world, (5, 0, True)),
                         ((9, -250, False), False, False, 4, "DISCONNECTED"))
        self.assertEqual(route(dict(world, geometry=8)), "BLOCKED_TEMP")
        self.assertRaises(ValueError, first_use, dict(world, reaction=3))

    def test_admission_and_private_abort(self):
        self.assertEqual(admit(19), 9858)
        self.assertEqual(admit(19, wrap=382), LIMIT)
        self.assertRaises(BufferError, admit, 19, wrap=383)
        self.assertRaises(BufferError, admit, 20)
        self.assertRaises(BufferError, admit, 20, wrap=-136)
        for bad in (-1, True, 1.0, float('nan')):
            self.assertRaises(BufferError, admit, bad)
            for key in ('free', 'receipts', 'headers', 'wrap'):
                self.assertRaises(BufferError, admit, 19, **{key: bad})
        world = checkpoint()
        for pressure in (dict(free=LIMIT - 1), dict(headers=0), dict(receipts=0)):
            held = Pump(Frame(image(world)))
            self.assertRaises(BufferError, predict, held, PERIOD, **pressure)
            self.assertEqual((held.paid, len(held.history), held.released), (0, 1, []))
            self.assertEqual(held.run(0, {1: Row(32)}, 4), [1])  # lockstep, debt preserved
        p = Pump(Frame(image(world)))
        self.assertEqual(p.run(PERIOD, {}, 0, abort=1), [1])
        self.assertRaises(BlockingIOError, phase_zero, world, Row(), surprise=True)
        self.assertEqual(world, checkpoint())
        self.assertEqual((p.paid, p.balance, p.released), (0, PERIOD * 60, []))
        self.assertEqual(p.run(0, {1: Row(32)}, 4), [1])
        self.assertEqual((p.paid, p.balance, len(p.released)), (1, 20, 1))

    def test_private_disk_comparison_after_confirmed_individual_row(self):
        # A detached disk reader has no live cut, authority or external deliveries.
        def sanitized(body):
            return Frame(image(dict(json.loads(body), grant=0)))

        _, final = self.trace()
        snapshots = {1: image(checkpoint()), 2: final.body}
        opening = Frame(image(checkpoint()))
        ordered = {1: opening, 2: opening.apply(Row(32)).apply(Row())}
        for key in ("redo", "journal", "d2", "B", "retire", None):
            with self.subTest(cut=key):
                store = StoreModel()
                if key:
                    self.assertRaises(OSError, store.save, 2, (key, "dir"))
                else:
                    store.save(2)
                store.restart(power=True)
                store.recover()
                generation = store.read_protected()
                self.assertEqual(generation, 1 if key in ("redo", "journal") else 2)
                loaded = sanitized(snapshots[generation])
                reference = sanitized(ordered[generation].body)
                if generation == 1:
                    loaded = loaded.apply(Row(32)).apply(Row())
                    reference = reference.apply(Row(32)).apply(Row())
                self.assertEqual(loaded.body, reference.body)
                actual, expected = loaded.apply(Row()), reference.apply(Row())
                self.assertEqual(actual, expected)
                self.assertEqual(actual.reads, ((9, -250, False), False, False, 4, "DISCONNECTED"))
                closing = json.loads(actual.body)
                self.assertEqual((closing["clock"], closing["grant"]), ([20, 0, 130, 32], 0))
                self.assertNotIn("wake", closing)
        self.assertEqual(json.loads(final.body)["grant"], 1)

    def test_live_recovery_from_common_reset(self):
        corrected, saved = self.trace()
        self.assertRaisesRegex(ValueError, "partial group", saved.activate, 2)
        anchor = Frame(image(checkpoint(123)))
        for high, end in ((18, 131), (19, 135)):
            with self.subTest(emitted=high):
                emitted = (18, high, 18, 18)
                acks = {g: dict.fromkeys((1, 2, 3), ACK.pack(2, g, ROOTS[g][:16]))
                        for g in range(17, high + 1)}
                # Independent ordered run. The first two controls are paid at
                # the freeze. Wait for the remaining debits before activation.
                ordered = Pump(Frame(image(checkpoint())))
                due = end - 127
                actual = {i: Row(32 if i == 1 else 0) for i in range(1, due + 1)}
                self.assertEqual(ordered.run(2 * PERIOD, actual, 4), [1, 2])
                self.assertEqual([f for _, f in ordered.released], [corrected, saved])
                self.assertEqual(ordered.run(0, actual, due), [])
                for i in range(3, due + 1):
                    self.assertEqual(ordered.run(PERIOD, actual, due), [i])
                self.assertEqual(ordered.paid * D + ordered.balance, 60 * PERIOD * due)
                reference = {t: Frame(image(checkpoint(t))) for t in range(124, 128)}
                reference.update((t, f) for t, (_, f) in enumerate(ordered.released, 128))
                history = effects(reference)
                self.assertEqual([key for key, _ in history],
                                 [(1, 1, t, i) for t in range(124, end + 1) for i in (0, 1)])
                delivered = [history[:12], history[:11], history[:8]]

                def rebuild(start=anchor, rows=GROUPS, proofs=acks, expected=reference,
                            cursors=delivered):
                    return recover(start, rows, proofs, emitted, expected, cursors)

                activated, pending = rebuild()
                pre = json.loads(reference[end].body)
                self.assertEqual((pre["clock"][2], pre["grant"], pre["consumed"]), (end, 1, 1))
                self.assertEqual(activated.body, image(dict(pre, grant=0, permission_epoch=2)))
                self.assertRaisesRegex(ValueError, "reset sequence", activated.activate, 2)
                self.assertEqual(len(pending), 3)
                for before, owed, count in zip(delivered, pending, (12, 11, 8)):
                    self.assertEqual(before, history[:count])
                    self.assertEqual(owed, history[count:])
                    self.assertEqual(before + owed, history)

                for invalid in (saved, Frame(image(dict(json.loads(saved.body), grant=0)))):
                    self.assertRaisesRegex(ValueError, "post-reset", rebuild, start=invalid)
                incomplete = {**acks, high: {1: acks[high][1]}}
                self.assertRaisesRegex(ValueError, "certificate", rebuild, proofs=incomplete)
                self.assertRaisesRegex(ValueError, "cursor", rebuild, cursors=delivered[:-1])
                self.assertRaisesRegex(ValueError, "prefix conflict", rebuild,
                                       rows={**GROUPS, 18: GROUPS[19]})
                bad = reference.copy()
                bad[130] = Frame(image(dict(json.loads(reference[130].body), grant=0)))
                self.assertRaisesRegex(ValueError, "divergence", rebuild, expected=bad)
                key, payload = delivered[1][-1]
                for altered in ((key, b"changed"), (history[11][0], payload)):
                    wrong = [delivered[0], delivered[1][:-1] + [altered], delivered[2]]
                    self.assertRaisesRegex(ValueError, "history", rebuild, cursors=wrong)


if __name__ == "__main__":
    unittest.main()
