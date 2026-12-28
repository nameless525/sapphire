"""D26/D36/D42. One loaded IS6 plate wired to one BT2 one-shot node.

The source queue stays pinned through S0. Only the BT2 node is encoded here.
The fixture has a single damage target and a subscribed terminal quest.
"""
from dataclasses import dataclass, replace
from itertools import permutations
from struct import Struct
import unittest

if __package__:
    from .test_m7_boss import CAP, U64_MAX, World, damage, dispatch
else:
    from pathlib import Path
    import sys
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_boss import CAP, U64_MAX, World, damage, dispatch


NODE = Struct("<5I")
RECIPE = 81
MASK = 0xffffffff


@dataclass(frozen=True)
class Plate:
    placement: int = 17
    serial: int = 1
    armed: bool = True

    def key(self):
        return self.placement, self.serial

    def encode(self):
        return NODE.pack(self.placement, self.serial & MASK, self.serial >> 32,
                         RECIPE, self.armed)


def restore(data, owner):
    if len(data) != NODE.size:
        raise ValueError("node length")
    placement, low, high, recipe, armed = NODE.unpack(data)
    serial = low | (high << 32)
    if not placement or not serial or recipe != RECIPE or armed > 1:
        raise ValueError("invalid node")
    node = Plate(placement, serial, bool(armed))
    if node != owner:  # Independent placement and arming receipt at this save cut.
        raise ValueError("wrong binding")
    return node


@dataclass(frozen=True)
class Lair:
    plate: Plate = Plate()
    world: World = World()
    stock: int = 1


def rearm(state, expected, funded=True):
    plate = state.plate
    if (plate.key() != expected or plate.armed or not state.stock or not funded
            or plate.serial == U64_MAX):
        return state
    return replace(state, stock=state.stock - 1,
                   plate=replace(plate, armed=True, serial=plate.serial + 1))


def opening(state, rows, *, carry=True, held=0, work=4, abort=False):
    """Drain one canonical source batch or retain it in full on no carry/abort.

    For this single producer each validated row holds (sequence, binding, target birth).
    Count live target checks separately from queue validation and retirement.
    """
    if not carry or not state.plate.armed:
        return state, (), 0
    checks = 0
    for sequence, binding, birth in rows:
        if binding != state.plate.key():
            continue
        checks += 1
        if birth != state.world.boss.birth or not state.world.boss.hp:
            continue
        world, facts = damage(state.world, [60], after_cut=False, held=held, work=work)
        if abort or not facts:
            # An unfunded mandatory trace must have failed encounter admission.
            return state, (), checks
        committed = replace(state, plate=replace(state.plate, armed=False), world=world)
        return committed, (sequence, facts), checks
    return state, (), checks


def fits(da, traps, other_tags=0, other_nodes=0, other_circuits=0):
    """One tag, node and dedicated circuit per placement. Other includes reservations."""
    placements, tags, nodes, circuits = ((512, 2048, 1024, 960) if da
                                         else (64, 256, 128, 256))
    return (0 <= traps <= placements and 0 <= other_tags <= tags - traps
            and 0 <= other_nodes <= nodes - traps and 0 <= other_circuits <= circuits - traps)


class LairTests(unittest.TestCase):
    def test_each_pool_must_fit_independently(self):
        for da, traps, other in ((False, 64, (192, 64, 192)), (True, 512, (1536, 512, 448))):
            self.assertTrue(fits(da, traps, *other))
            self.assertFalse(fits(da, traps + 1))
            for i in range(3):
                excess = list(other)
                excess[i] += 1
                self.assertFalse(fits(da, traps, *excess))

    def test_saved_source_and_atomic_reward_under_pressure(self):
        state = Lair(plate=Plate(serial=MASK))
        rows = ((1, state.plate.key(), 1), (2, state.plate.key(), 1))
        for options in (dict(carry=False), dict(abort=True), dict(held=CAP), dict(work=3)):
            self.assertEqual(opening(state, rows, **options)[:2], (state, ()))
        resumed = replace(state, plate=restore(state.plate.encode(), state.plate))
        committed, (winner, facts), _ = opening(resumed, rows, held=CAP - 1)
        self.assertEqual((winner, [row[0] for row in facts]), (1, ["hit", "phase", "defeat"]))
        self.assertEqual(committed.world.rewards, (state.world.quest.subject(),))
        self.assertEqual(len(committed.world.pending), 1)
        self.assertEqual(opening(committed, rows), (committed, (), 0))
        self.assertEqual(opening(state, rows)[0], committed)
        settled, notices = dispatch(committed.world)
        self.assertEqual(notices, (("quest_completed", state.world.quest.subject()),))
        self.assertEqual(dispatch(settled), (settled, ()))

    def test_rearm_rejects_old_source_even_after_low_word_repeats(self):
        spent = Lair(plate=Plate(serial=1 << 32, armed=False))
        current = spent.plate.key()
        self.assertEqual(rearm(spent, current, funded=False), spent)
        fresh = rearm(spent, current)
        self.assertEqual(fresh.stock, 0)
        self.assertEqual(rearm(fresh, current), fresh)
        old = ((1, Plate().key(), 1), (2, (18, fresh.plate.serial), 1))
        self.assertEqual(opening(fresh, old), (fresh, (), 0))
        self.assertFalse(opening(fresh, old + ((3, fresh.plate.key(), 1),))[0].plate.armed)
        exhausted = replace(spent, plate=Plate(serial=U64_MAX, armed=False))
        self.assertEqual(rearm(exhausted, exhausted.plate.key()), exhausted)

    def test_canonical_first_eligible_against_all_candidates(self):
        state = Lair()
        key = state.plate.key()
        rows = ((1, key, 2), (2, (17, 2), 1), (3, key, 1), (4, key, 1))
        for arrival in permutations(rows):
            eligible = [seq for seq, binding, birth in arrival if binding == key and birth == 1]
            # D26 orders and validates the source independently of S0 target work.
            _, (winner, _), checks = opening(state, sorted(arrival))
            self.assertEqual((winner, checks), (min(eligible), 2))
        for live in (0, 1, 63, 64):
            batch = tuple((i, key, 1 if i >= 64 - live else 2) for i in range(64))
            _, result, checks = opening(state, batch)
            self.assertEqual(checks, min(64, 65 - live))
            self.assertEqual(result[0] if result else None, 64 - live if live else None)

    def test_reject_partial_or_crossed_checkpoint(self):
        node = Plate(serial=(1 << 32) + 1)
        data = node.encode()
        self.assertEqual(len(data), 20)
        self.assertEqual(restore(data, node), node)
        for bad in [data[:n] for n in range(len(data))] + [data + b'\0']:
            with self.assertRaisesRegex(ValueError, "length"):
                restore(bad, node)
        for i in range(len(data)):
            bad = bytearray(data)
            bad[i] ^= 1
            with self.assertRaises(ValueError):
                restore(bad, node)


if __name__ == "__main__":
    unittest.main()
