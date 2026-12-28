"""D37 v5 dice oracle. Synthetic check sites on the Ward Guide fixture.

The host supplies checked definitions, a frozen odds ratio and a confirmed
transition. This models integer results and publication, not native timing.
"""
from dataclasses import replace
from itertools import permutations, product
from struct import Struct
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_narrative_keys as keys
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_narrative_keys as keys


U32, SCALE = 1 << 32, 1 << 16
DOMAIN = 0x4E565F524F4C4C31
FULL, LAST, NONE, read = keys.FULL, keys.LAST, keys.NONE, keys.read_roll
TURN = Struct("<5I2H5I4H8BI")  # D37 §1.2


def checked(value, limit=U32, minimum=0):
    if type(value) is not int or not minimum <= value < limit:
        raise ValueError("out of range")
    return value


def philox(counter, key):
    """D35 Philox4x32-10 via full-width products, independent of Luau limbs."""
    x, y, z, w = map(checked, counter)
    a, b = map(checked, key)
    for _ in range(10):
        hi0, lo0 = divmod(0xD2511F53 * x, U32)
        hi1, lo1 = divmod(0xCD9E8D57 * z, U32)
        x, y, z, w = hi1 ^ y ^ a, lo1, hi0 ^ w ^ b, lo0
        a, b = (a + 0x9E3779B9) % U32, (b + 0xBB67AE85) % U32
    return x, y, z, w


def block(seed, turn, document, site):
    high, low = divmod(checked(seed, 1 << 64) ^ DOMAIN, U32)
    counter = (turn.session, turn.turn, checked(document, minimum=1), checked(site, minimum=1))
    return philox(counter, (low, high))


def cook(assignments, rows, retired=()):
    """One scope. Trusted ledger includes deleted keys and sibling releases."""
    owners = {number: key for key, number in assignments.items()}
    current = {}
    for key, number in rows:
        checked(number, minimum=1)
        if (not key or key in retired or key in current or assignments.get(key, number) != number
                or owners.get(number, key) != key):
            raise ValueError("duplicate or reassigned identity")
        owners[number] = key
        current[key] = number
    return current


def threshold(n, d):
    checked(d, minimum=1)
    checked(n, d + 1)
    count = (n * SCALE + d // 2) // d  # u64, nearest with ties upward
    if 0 < n < d and count in (0, SCALE):
        raise ValueError("unrepresentable odds")
    return count


def label(count):
    percent = (100 * checked(count, SCALE + 1) + SCALE // 2) // SCALE
    if 0 < count < SCALE and percent in (0, 100):
        return "<1%" if not percent else ">99%"
    return f"{percent}%"


def encode(roll, sides, dc, bonus=0):
    checked(roll, SCALE)
    checked(sides, 1001, 2)
    checked(dc, 1001, -1000)
    checked(bonus, 9001, -9000)
    return LAST.pack(roll | (bonus & 0x7FFF) << 16 | (dc & 0x7FF) << 31 | sides << 42 | 1 << 52)


def view(record):
    """D37 dice: (face, total, margin) from the session word alone."""
    roll, bonus, dc, sides = keys.unpack_roll(record)
    face = next(sides - k for k in range(sides) if roll < threshold(k + 1, sides))
    return face, face + bonus, face + bonus - dc


def event(seed, turn, document, checks):
    if not checks:
        return NONE
    if len(checks) != 1:
        raise ValueError("multiple checks on one event")
    site, n, d = checks[0]  # n of d faces pass: dc = d - n + 1
    return encode(block(seed, turn, document, site)[0] >> 16, d, d - n + 1)


def publish(base, last, result):
    """Modify only the dice subset of a staged turn and the session's last check."""
    roll, count, passed = read(result) or (0, 0, False)
    fields = list(TURN.unpack(base))
    fields[12:14] = roll, count % SCALE
    fields[15] = (fields[15] & ~FULL) | (FULL if count == SCALE else 0)
    fields[20:22] = result != NONE, passed
    return TURN.pack(*fields), result if result != NONE else last


def settle(world, *, held=0, undo=True):
    """Add one synthetic check to the newly entered turn of the linked walk."""
    if type(held) is not int or held < 0:
        return world, ()
    # Prepay one skill_check_rolled in addition to choice and objective.
    trial = keys.link.settle(world, held=held + 1, undo=undo)
    if trial is world:
        return world, ()
    at = trial.ward.at
    result = event(1, at, 17, ((20, 1, 2),))
    notice = ("skill_check_rolled", at.run, at.session, at.turn, result)
    return replace(trial, notices=trial.notices + (notice,), last_roll=result), (result,)


class NarrativeRoll(unittest.TestCase):
    def setUp(self):
        self.world = keys.link.offered(keys.link.Quest(goal=2))
        self.cut = keys.capture(self.world)

    def test_d35_surge_known_answers(self):
        # designs/luau/tests/surge.luau, Random123 vectors plus stream edges.
        f = U32 - 1
        self.assertEqual(philox((0,) * 4, (0, 0)),
                         (0x6627E8D5, 0xE169C58D, 0xBC57AC4C, 0x9B00DBD8))
        self.assertEqual(philox((f,) * 4, (f, f)),
                         (0x408F276D, 0x41C83B0E, 0xA20BC7C6, 0x6D5451FD))
        for index, expected in (
            (0x03707344, (0xD16CFE09, 0x94FDCCEB, 0x5001E420, 0x24126EA1)),
            (0, (0xAE120E9D, 0xA08A4CAB, 0xD28EC6A2, 0x42D73C1F)),
            (1, (0x701C97F7, 0x34F5E4B8, 0xCD8E583F, 0xB066B088)),
            (f, (0x94F40EA5, 0x13DD3C50, 0xB7511A23, 0x2C6E6EDE)),
        ):
            counter = (0x243F6A88, 0x85A308D3, 0x13198A2E, index)
            self.assertEqual(philox(counter, (0xA4093822, 0x299F31D0)), expected)

    def test_ordinal_counterexample_and_every_node_permutation(self):
        a = self.cut.turn
        b = keys.migrate(self.cut, keys.OLD, keys.EDIT).turn
        self.assertEqual((a.session, a.turn, a.node, b.node), (7, 10, 1, 3))
        # One possible ordinal packing. It also aliases two checks on one node.
        rolls = [philox((t.session, t.node, t.turn, 0), (1, 0))[0] >> 16 for t in (a, b)]
        self.assertEqual(rolls, [1178, 39924])
        self.assertEqual([r < 32768 for r in rolls], [True, False])
        self.assertEqual(block(1, a, 17, 19), (0x3C1FD95A, 0xF0FB9407, 0x0404DE88, 0xB47A6C36))
        docs = {"ward_guide": 17}
        sites = {"ask": "insight", "light_ward": "persuade"}
        ids = {"insight": 19, "persuade": 20}
        for nodes in permutations(keys.OLD.nodes):
            target = replace(keys.EDIT, nodes=nodes)
            out = keys.migrate(self.cut, keys.OLD, target)
            t = out.turn
            document = docs[out.release.documents[0]]
            cooked = cook(ids, [(sites[k], ids[sites[k]]) for k, *_ in nodes if k in sites])
            site = cooked[sites[out.release.nodes[t.node][0]]]
            self.assertEqual((t.run, t.revision), (11, 9))
            self.assertEqual(read(event(1, t, document, ((site, 1, 2),))), (15391, 32768, True))

    def test_registry_preserves_deleted_and_live_assignments(self):
        for scope in ({"ward_guide": 17, "retired": 2}, {"ask": 19, "retired": 2}):
            first, old = scope.items()
            rows = (first, ("extra", 37))
            for order in permutations(rows):
                self.assertEqual(cook(scope, order), dict(rows))
            for bad in ((first, first), (old,), ((first[0], 37),), (("alias", first[1]),),
                        (("new", old[1]),), (("a", 3), ("b", 3)), (("", 5),)):
                with self.assertRaises(ValueError):
                    cook(scope, bad, retired={"retired"})

    def test_counter_words_and_script_domain(self):
        t = self.cut.turn
        seed = 0x299F31D0A4093822
        self.assertEqual(block(seed, t, 17, 19), (0xAEDC491A, 0xD44F1E55, 0x9FC8DA7A, 0x0CB0ED52))
        self.assertNotEqual(block(seed, t, 17, 19),
                            philox((7, 10, 17, 19), (0xA4093822, 0x299F31D0)))
        words = (1, 2, 1 << 16, 1 << 31, U32 - 1)
        blocks = {block(seed, t._replace(session=s, turn=q), d, k)
                  for s, q, d, k in product(words, repeat=4)}
        self.assertEqual(len(blocks), len(words) ** 4)
        # A 16-bit result is never an identity. Different counters can tie.
        pair = [block(1, t, 17, k) for k in (171, 366)]
        self.assertNotEqual(*pair)
        self.assertEqual([row[0] >> 16 for row in pair], [55679, 55679])

    def test_checked_inputs_and_one_check_per_event(self):
        t = self.cut.turn
        self.assertIsNone(read(event(1, t, 17, ())))
        for size in (2, 65537):
            with self.assertRaises(ValueError):
                event(1, t, 17, ((19, 1, 2),) * size)
        for value in (-1, U32, 1.5, True):
            for field in ("session", "turn"):
                with self.assertRaises(ValueError):
                    block(1, t._replace(**{field: value}), 17, 19)
        for value in (-1, 0, U32, 1.5, True):
            for doc, site in ((value, 19), (17, value)):
                with self.assertRaises(ValueError):
                    block(1, t, doc, site)
        for seed in (-1, 1 << 64, 1.5, True):
            with self.assertRaises(ValueError):
                block(seed, t, 17, 19)

    def test_odds_rounding_and_labels(self):
        for n, d, count, text in ((0, 1, 0, "0%"), (1, SCALE, 1, "<1%"),
                                  (3, 2 * SCALE, 2, "<1%"), (1, 3, 21845, "33%"),
                                  (2, 3, 43691, "67%"), (1, 8, 8192, "13%"),
                                  (SCALE - 1, SCALE, 65535, ">99%"),
                                  (U32 - 1, U32 - 1, SCALE, "100%")):
            self.assertEqual((threshold(n, d), label(count)), (count, text))
        for n, d in ((-1, 1), (1, 0), (5, 4), (True, 1), (1, 1.0), (0, U32),
                     (1, U32 - 1), (U32 - 2, U32 - 1)):
            with self.assertRaises(ValueError):
                threshold(n, d)

    def test_exact_success_counts_and_canonical_last_roll(self):
        self.assertEqual(LAST.size, 8)
        for sides, dc in ((20, 21), (1000, 1000), (2, 2), (20, 2), (20, 1)):
            count = threshold(sides - dc + 1, sides)
            self.assertEqual(sum(read(encode(r, sides, dc))[2] for r in range(SCALE)), count)
        self.assertEqual(encode(65535, 2, 1), bytes.fromhex("ffff 0080 0008 1000"))
        self.assertEqual(read(encode(65535, 2, 1)), (65535, SCALE, True))
        self.assertEqual(read(encode(0, 20, 21)), (0, 0, False))
        self.assertEqual(read(encode(3277, 20, 20)), (3277, 3277, False))
        word = LAST.unpack(encode(0, 20, 10))[0]
        for bad in (b"", NONE + b"\0", LAST.pack(word | 1 << 60), LAST.pack(word | 2 << 52), LAST.pack(1),
                    LAST.pack(word & ~(0x3FF << 42) | 1 << 42), LAST.pack(word | 0x3FF << 42),
                    LAST.pack(word | 9001 << 16), LAST.pack(word & ~(0x7FF << 31) | 1001 << 31)):
            with self.assertRaises(ValueError):
                read(bad)

    def test_margin_survives_the_clamp(self):
        for sides, dc, bonus in ((20, 1, 5), (20, 30, 5), (20, 10, 0), (20, 21, -3),
                                 (2, -1000, 9000), (1000, 1000, -9000)):
            count = threshold(min(max(sides - (dc - bonus) + 1, 0), sides), sides)
            for roll in range(0, SCALE, 257 if sides == 1000 else 1):
                record = encode(roll, sides, dc, bonus)
                face, total, margin = view(record)
                self.assertTrue(1 <= face <= sides)
                self.assertEqual((total, margin), (face + bonus, face + bonus - dc))
                self.assertEqual(read(record)[2], margin >= 0)
        self.assertEqual(view(encode(0, 20, 1, 5)), (20, 25, 24))
        self.assertEqual(view(encode(0, 20, 30, 5)), (20, 25, -5))

    def test_last_roll_outlives_later_turns_and_a_changed_check(self):
        base = bytes(TURN.size)
        rolled = encode(40000, 20, 15, 3)
        _, last = publish(base, NONE, rolled)
        for _ in range(3):  # later turns without a check
            raw, last = publish(base, last, NONE)
            self.assertEqual((raw, last), (base, rolled))
        # The word names dc and sides itself. A recook of the check to dc 10 cannot change the view.
        self.assertEqual(view(last), (8, 11, -4))
        self.assertIsNone(read(NONE))

    def test_event_fields_reseal_and_code_fork(self):
        self.assertEqual(TURN.size, 64)
        # Nonzero sentinels expose overwrites of flags, clocks or media fields.
        base = bytes([0x55]) * TURN.size
        result = event(1, self.cut.turn, 17, ((19, 2, 2),))
        raw, last = publish(base, NONE, result)
        self.assertEqual(raw, base[:44] + bytes.fromhex("1f3c 0000 5555 55d5")
                         + base[52:56] + b"\1\1" + base[58:])
        self.assertEqual(read(last), (15391, SCALE, True))
        empty, kept = publish(raw, last, NONE)
        self.assertEqual(empty, base[:44] + bytes(4) + base[48:56] + bytes(2) + base[58:])
        self.assertEqual(kept, last)
        for release in (keys.OLD, replace(keys.OLD, sim_code=2)):
            out = keys.migrate(self.cut, keys.OLD, release)
            resealed = out.turn._replace(epoch=out.turn.epoch + 1)
            self.assertEqual(event(1, resealed, 17, ((19, 2, 2),)), last)

    def test_preflight_and_publish_once_on_confirmed_walk(self):
        w = self.world.ward
        light, _ = w.release(w.owner)
        self.assertEqual(w.step(light, light, rate=0), [])
        before = keys.capture(self.world)
        for refused in (dict(held=12), dict(held=-1), dict(undo=False)):
            self.assertEqual(settle(self.world, **refused), (self.world, ()))
            self.assertEqual(keys.capture(self.world), before)
        out, events = settle(self.world, held=11)
        self.assertEqual((out.ward.at.turn, len(events), len(out.notices)), (11, 1, 3))
        self.assertEqual(out.notices[-1], ("skill_check_rolled", 10, 7, 11, events[0]))
        self.assertEqual(settle(out), (out, ()))
        self.assertEqual(settle(self.world)[1], events)  # replay from the same frozen cut
        w.at = w.at._replace(turn=U32 - 1)
        w.pending.clear()
        w.step(w.release(w.owner)[0], rate=0)
        before = keys.capture(self.world)
        with self.assertRaises(ValueError):
            settle(self.world)
        self.assertEqual(keys.capture(self.world), before)

    def test_pending_roll_and_terminal_survive_fork_after_restart(self):
        world = keys.link.offered()
        w = world.ward
        for edge in w.release(w.owner):
            w.step(edge, rate=0)
        paid, (result,) = settle(world)
        self.assertEqual((paid.prizes, paid.last_roll), (1, result))
        restarted = replace(paid, quest=keys.link.Quest(activation=paid.quest.activation + 1))
        cut = keys.capture(restarted)
        out = keys.migrate(cut, keys.OLD, keys.EDIT)
        self.assertEqual(out.last_roll, result)
        self.assertEqual(out.notices, tuple((k, 11, *body) for k, _, *body in paid.notices))
        self.assertEqual(out.notices[1][3], paid.quest.activation)
        self.assertNotEqual(out.notices[1][3], out.quest.activation)
        self.assertEqual(out.notices[2][-1], result)
        for bad in (replace(cut, last_roll=b"bad"),
                    replace(cut, notices=(("skill_check_rolled", 10, 7, 11, NONE),)),
                    replace(cut, turn=cut.turn._replace(run=2**64 - 1))):
            with self.assertRaises(ValueError):
                keys.migrate(bad, keys.OLD, keys.EDIT)

    def test_full_bank_one_walk_and_atomic_release(self):
        w = self.world.ward
        w.ward_lit = True
        repeat, light, _ = w.release(w.owner)
        for edge in [repeat] * 31 + [light]:
            self.assertEqual(w.step(edge, rate=0), [])
        w.ward_lit = False
        before = keys.capture(self.world)
        calls = []
        pack = keys.d.Ward._pack

        def counted(ward, button, control):
            calls.append((button, control))
            return pack(ward, button, control)

        def scalar():
            for i, row in enumerate(w.pending):
                for button in w.release(w.owner):
                    if counted(w, button, keys.d.PENDING.unpack(row)[0]) == row:
                        return i, button

        # Previously roll preflight, quest freeze and private step each walked
        # this same frozen prefix and reconstructed every enabled button.
        self.assertEqual([scalar() for _ in range(3)], [(31, light)] * 3)
        self.assertEqual(len(calls), 189)
        calls.clear()
        with patch.object(keys.d.Ward, "_pack", counted):
            self.assertEqual(settle(self.world, held=12), (self.world, ()))
            self.assertEqual(calls, [])
            out, events = settle(self.world, held=11)
            self.assertEqual(calls, [(light, w.control - 1)])
        self.assertEqual((len(events), out.quest.progress, len(out.notices)), (1, 1, 3))
        self.assertEqual(out.ward.events[-1], (w.control, keys.d.LIT))
        self.assertFalse(out.ward.pending)
        out.ward.protected.add(keys.d.LIGHT)
        self.assertFalse(w.protected)
        self.assertEqual(keys.capture(self.world), before)


if __name__ == "__main__":
    unittest.main()
