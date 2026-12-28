"""D4 moving S5 control. Exact kg and mm, one owner and two separate plateaus."""
from dataclasses import dataclass, replace
from fractions import Fraction as F
import pickle
import sys
from pathlib import Path
import unittest

if __package__:
    from .test_m7_loads import FULL, STEP, f32, limit, quantize
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_loads import FULL, STEP, f32, limit, quantize


def split(phase):
    # Entire load-sharing vector. No contact units in the denominator.
    return tuple(F(n, 36) for n in (12 + phase, 12 + phase, 12 - 2 * phase))


def release(j):
    # Legacy 6-tick smoothstep. The Q5 default is N = 9 (D2).
    x = min(1, j / 6)
    return quantize(f32(1 - x * x * (3 - 2 * x)))


@dataclass(frozen=True)
class Inputs:
    # Current accepted physical source identities include their generation.
    items: tuple = ()
    forwarded: tuple = ()
    provider: int = 7
    rigid: int = 3

    def mass(self):
        sources = ((("actor", 1), 60),) + self.items
        direct = dict(sources)
        if len(direct) != len(sources) or min(direct.values()) <= 0:
            raise ValueError("invalid or repeated source")
        seen, portions = set(), {}
        for source, edge, share in self.forwarded:
            if source in direct or (source, edge) in seen or share < 0:
                raise ValueError("invalid or repeated receipt")
            seen.add((source, edge))
            portions[source] = portions.get(source, 0) + share
        # This fixture reunites a 12 kg upstream source at the carrier.
        if portions and portions != {("rider", 3): 12}:
            raise ValueError("upstream imbalance")
        return sum(direct.values()) + sum(portions.values())


@dataclass(frozen=True)
class State:
    tick: int
    phase: int
    units: int
    inputs: Inputs
    # Step 13 ledger (third entry is rigid, never an analytical presser).
    kg: tuple
    # Two independent, unsaturated 20 mm flat radii in patch-local coordinates.
    centers: tuple
    # Last Step 4 samples remain visible until another accepted solution.
    solved: tuple
    qualified: bool = True

    def step4(self, tick, provider):
        if tick != self.tick + 1 or provider != self.inputs.provider:
            raise ValueError("stale loads")
        points = (tick - 100, tick + 100)  # 1 mm of tangential motion per crossing
        if any(abs(x - c) > 20 for x, c in zip(points, self.centers)):
            raise ValueError("outside plateau")
        return tuple(mass * F(981, 100) / 10 / 2 for mass in self.kg[:2])

    def commit(self, phase, target=FULL, *, inputs=None, met=True, abrupt=False):
        """One tick, including its immutable Step 4 and proposed Step 13."""
        inputs = inputs or self.inputs
        tick = self.tick + 1
        solved = self.step4(tick, inputs.provider)
        if self.inputs != inputs:
            raise ValueError("requires new identity proof")
        if not 0 <= phase <= 6:
            raise ValueError("negative share")
        shares = split(phase)
        units = limit(self.units, target)
        if shares[2] and (units != FULL or not met):
            raise ValueError("unqualified rigid support")
        if abrupt:
            # Independent, specifically witnessed rigid loss branch.
            if met or phase != 6:
                raise ValueError("unverified cut")
        else:
            if self.kg[2] and (units < FULL or not met):
                raise ValueError("late unload")
            if shares[2] and (self.units != FULL or not self.qualified):
                raise ValueError("load on arrival")
            if abs(phase - self.phase) > 1:
                raise ValueError("outside trajectory")
        mass = inputs.mass()
        kg = tuple(mass * part for part in shares)
        if sum(kg) != mass:
            raise ValueError("lost load")
        return State(tick, phase, units, inputs, kg, (tick - 100, tick + 100), solved,
                     met and units == FULL)


def initial(inputs=Inputs()):
    return State(0, 0, FULL, inputs, (F(inputs.mass(), 3),) * 3, (-100, 100), ())


def round_trip(state):
    # First unload, then perform Q5 release. Reacquire only with a new binding.
    if state.tick < 6:
        return state.commit(state.phase + 1)
    if state.tick < 13:
        return state.commit(6, release(state.tick - 5))
    if state.tick == 13:
        assert state.units == 0 and state.kg[2] == 0
        # Explicitly verified new rigid endpoint. Its first sample has zero share.
        state = replace(state, inputs=replace(state.inputs, rigid=state.inputs.rigid + 1))
    if state.tick < 19:
        return state.commit(6)
    return state.commit(max(0, state.phase - 1))


class SupportTransfer(unittest.TestCase):
    def test_moving_plateaus_and_failing_static_divisor(self):
        self.assertEqual(release(1), 60678)
        neutral = initial()
        first = neutral.commit(1)
        self.assertEqual(first.solved, (F("9.81"),) * 2)
        # Static weights renormalized at first demotion would jump in one tick.
        naive = replace(neutral, units=release(1), kg=(30, 30, 0))
        self.assertEqual(naive.step4(1, 7)[0] - first.solved[0], F("4.905"))
        state = neutral
        for t in range(1, 27):
            state = round_trip(state)
            age = min(t - 1, 6, 26 - t)
            self.assertEqual(state.solved, (F("9.81") + age * F("0.8175"),) * 2)
            self.assertEqual(sum(state.kg), 60)
            if t in (6, 19):
                self.assertEqual((state.units, state.kg), (FULL, (30, 30, 0)))
            if 7 <= t <= 18:
                self.assertEqual(state.kg[2], 0)
            if t == 7:
                self.assertEqual(state.units, 60678)
            if t == 13:
                self.assertEqual(state.units, 0)
        self.assertEqual(state.inputs.rigid, 4)

    def test_all_restore_boundaries_and_four_tick_catch_up(self):
        history = [initial()]
        for _ in range(26):
            history.append(round_trip(history[-1]))
        for cut in range(len(history)):
            # Reference-only snapshot of immutable values, no engine file I/O.
            state = pickle.loads(pickle.dumps(history[cut]))
            while state.tick < 26:
                before = state
                for crossings in (0, min(4, 26 - state.tick)):
                    if crossings == 0:
                        self.assertEqual(before, state)
                    for _ in range(crossings):
                        state = round_trip(state)
                        self.assertEqual(state, history[state.tick])

    def test_carried_and_forwarded_mass_and_identity(self):
        left, right = (("rider", 3), 1, 5), (("rider", 3), 2, 7)
        sources = Inputs(items=((("bag", 2), 6),), forwarded=(left, right))
        self.assertEqual(replace(sources, forwarded=(right, left)).mass(), 78)
        state = initial(sources)
        for j in range(1, 7):
            state = state.commit(j)
            self.assertEqual(sum(state.kg), 78)
        self.assertEqual(state.kg, (39, 39, 0))
        self.assertEqual(state.step4(7, 7), (F("19.1295"),) * 2)
        for bad in (replace(sources, items=((("rider", 3), 12),)),
                    replace(sources, forwarded=(left, left)),
                    replace(sources, forwarded=((("actor", 1), 1, 60),))):
            with self.assertRaisesRegex(ValueError, "repeated"):
                initial(bad)
        with self.assertRaisesRegex(ValueError, "imbalance"):
            initial(replace(sources, forwarded=(left,)))
        for altered in (replace(sources, items=((("bag", 3), 6),)),
                        replace(sources, provider=8), replace(sources, rigid=4)):
            with self.assertRaises(ValueError):
                state.commit(6, inputs=altered)

    def test_interruption_reversal_and_adverse_cut(self):
        state = initial()
        for j in range(1, 4):
            state = state.commit(j)
        held = state
        for j in (3, 2, 1, 0):
            state = state.commit(j)
        self.assertEqual(state.kg, initial().kg)
        for phase, target, met in ((3, FULL - 1, True), (3, FULL, False),
                                   (6, release(1), True), (6, FULL, True)):
            with self.assertRaises(ValueError):
                held.commit(phase, target, met=met)
        cut = held.commit(6, release(1), met=False, abrupt=True)
        self.assertEqual(cut.kg, (30, 30, 0))
        self.assertEqual(cut.step4(5, 7)[0] - cut.solved[0], F("2.4525"))
        with self.assertRaisesRegex(ValueError, "load on arrival"):
            cut.commit(5)
        lost = held.commit(6, FULL, met=False, abrupt=True)
        with self.assertRaisesRegex(ValueError, "load on arrival"):
            lost.commit(5)
        with self.assertRaisesRegex(ValueError, "unqualified"):
            replace(cut, units=FULL - STEP - 1).commit(5)
        with self.assertRaisesRegex(ValueError, "outside plateau"):
            replace(cut, centers=(-200, 200)).commit(6)
        with self.assertRaisesRegex(ValueError, "stale"):
            cut.step4(6, 7)


if __name__ == "__main__":
    unittest.main()
