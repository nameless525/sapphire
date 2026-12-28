"""R1/R2 scheduling and swept external witnesses for a fully carried spring.

The joint and tail translate together in x. No angular motion, residual
velocity, external force or own-rig contact. This makes the M6 prediction
exactly the center translation. All distances are integer millimetres.
A blocked sweep reports the witness before any response or publication.
"""
from dataclasses import dataclass, replace
from fractions import Fraction
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import contact
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import contact


REACH = 4  # sum of the two sphere radii


def first_hit(tail, parent):
    """First touching time in the substep, inclusive of initial overlap."""
    a = tail[0] - parent[0]
    b = tail[1] - parent[1]
    if abs(a) <= REACH:
        return Fraction(0)
    if a < -REACH <= b:
        return Fraction(-REACH - a, b - a)
    if a > REACH >= b:
        return Fraction(REACH - a, b - a)
    return None


def needs_wake(x, step, *, wait=False, resting=True, root_or_air=False, external=True):
    """Active clip at rest, no new graph evaluation or ragdoll. Test path before Wait."""
    local_due = step.owed and (not resting or (root_or_air and not wait))
    if local_due or not external:
        return local_due
    # Absolute separation over *all* substeps is enough for a held tail.
    return step.shift != 0 or min(step.path) - REACH <= x <= max(step.path) + REACH


@dataclass(frozen=True)
class Step:
    serial: int
    path: tuple  # prop x at start and each substep boundary
    shift: int = 0  # chain-center translation per active substep
    owed: bool = True
    generation: int = 1
    cut: bool = False
    seed: bool = False  # fresh stationary anchor validated at the target


@dataclass(frozen=True)
class Solved:
    tail: int
    parent: int
    generation: int = 1
    tick: int = 0


@dataclass(frozen=True)
class Stage:
    solved: Solved
    serial: int = 0
    observed: int = -40
    generation: int = 1
    suppressed: bool = False
    tick: int = 0  # the owner clock advances even when no valid tail is published


def advance(stage, step, *, wait=False):
    """Stage holds skipped-span coverage for a stationary tail until activation."""
    s = stage.solved
    if (step.serial != stage.serial + 1 or len(step.path) not in (2, 3, 5)
            or step.shift and not step.owed):
        raise ValueError("missing receipt, bad subdivision or owner motion on hold")
    if not step.cut and (step.generation != stage.generation or step.path[0] != stage.observed):
        raise ValueError("unproved discontinuity")
    if step.seed and not (stage.suppressed or step.cut):
        raise ValueError("cannot reseed over an active sweep")
    seen = replace(stage, serial=step.serial, observed=step.path[-1],
                   generation=step.generation, tick=stage.tick + int(step.owed))
    if step.cut or stage.suppressed:
        # A discontinuity cannot manufacture an incoming path. The new
        # snapshot must admit a static seed before exposing either endpoint.
        if step.shift or not step.seed or not step.owed or abs(s.tail - seen.observed) <= REACH:
            return replace(seen, suppressed=True), ("suppressed",)
        seed = Solved(s.tail, seen.observed, step.generation, seen.tick)
        return replace(seen, solved=seed, suppressed=False), ("seed",)
    x = s.tail
    if needs_wake(x, step, wait=wait):
        for i, (a, b) in enumerate(zip(step.path, step.path[1:])):
            predicted = x + step.shift
            t = first_hit((x, predicted), (a, b))
            if t is not None:
                return replace(seen, suppressed=True), ("blocked", i, t)
            x = predicted
    if not step.owed:
        return seen, ("held",)
    return replace(seen, solved=Solved(x, seen.observed, s.generation, seen.tick)), ("clear",)


def run(state, steps, pumps):
    trace = []
    for count in pumps:
        for _ in range(count):
            state, result = advance(state, steps[len(trace)])
            trace.append((state, result))
    if len(trace) != len(steps):
        raise ValueError("unfinished receipts")
    return trace


class WakeTests(unittest.TestCase):
    def test_wake_before_local_due_wait_and_settle(self):
        # M6 is_due for an already active resting clip with a fresh owner
        # tick and unchanged pose, root and air. Wait also skips integration.
        s = Stage(Solved(0, -40))
        moved = Step(1, (-40, 40))
        for wait in (False, True):
            self.assertFalse(needs_wake(0, moved, wait=wait, external=False))
            self.assertTrue(needs_wake(0, moved, wait=wait))
            self.assertFalse(needs_wake(0, Step(1, (-40, -5)), wait=wait))
            self.assertTrue(needs_wake(0, Step(1, (-40, -4)), wait=wait))
            self.assertEqual(advance(s, moved, wait=wait)[1], ("blocked", 0, Fraction(9, 20)))
        # Settling at the target first would copy the new endpoint over
        # both samples and set the step index to the end.
        self.assertIsNone(first_hit((0, 0), (40, 40)))
        end, hit = advance(s, moved)
        self.assertEqual(hit, ("blocked", 0, Fraction(9, 20)))
        self.assertIs(end.solved, s.solved)
        self.assertTrue(end.suppressed)
        for count in (1, 2, 4):
            for direction in (1, -1):
                path = tuple(direction*(-40 + 80*j//count) for j in range(count+1))
                start = Stage(Solved(0, path[0]), observed=path[0])
                _, (reason, index, t) = advance(start, Step(1, path), wait=True)
                self.assertEqual(reason, "blocked")
                self.assertEqual((index+t)/count, Fraction(9, 20))
        # A mover can also return to its original sample in a single tick.
        self.assertEqual(advance(s, Step(1, (-40, 40, -40)))[1], hit)

    def test_first_owed_tick_consumes_held_proof_once(self):
        start = Stage(Solved(0, -40))
        steps = [Step(1, (-40, -30), owed=False), Step(2, (-30, -5), owed=False),
                 Step(3, (-5, -6), shift=1), Step(4, (-6, 8))]
        trace = run(start, steps, [4])
        self.assertEqual(trace, run(start, steps, [1, 0, 1, 1, 0, 1]))
        self.assertEqual(trace[2][0].solved, Solved(1, -6, tick=1))
        self.assertEqual(trace[3][1], ("blocked", 0, Fraction(3, 14)))

    def test_preserve_start_before_chain_center_carry(self):
        s = Stage(Solved(-40, 0), observed=0)
        # Moving both Verlet samples by +80 gives zero inertial velocity
        # and a prediction of +40. A sweep starting there loses the crossing.
        self.assertIsNone(first_hit((40, 40), (0, 0)))
        for count in (1, 2, 4):
            step = Step(1, (0,)*(count+1), 80//count)
            _, (reason, index, t) = advance(s, step)
            self.assertEqual(reason, "blocked")
            self.assertEqual((index+t)/count, Fraction(9, 20))
        # Simultaneous equal motion preserves the separation. Serializing
        # center carry and mover travel as independent sweeps would hit.
        self.assertEqual(advance(s, Step(1, (0, 80), 80))[1], ("clear",))

    def test_empty_hold_checkpoint_and_cut(self):
        start = Stage(Solved(0, -40))
        steps = [Step(1, (-40, -30), owed=False), Step(2, (-30, 30), owed=False),
                 Step(3, (30, 4), cut=True, seed=True, generation=2),
                 Step(4, (4, 5), seed=True, generation=2), Step(5, (5, -5), generation=2)]
        expected = run(start, steps, [1]*5)
        self.assertEqual([r[0] for _, r in expected], ["held", "blocked", "suppressed", "seed", "blocked"])
        self.assertEqual([s.tick for s, _ in expected], [0, 0, 1, 2, 3])
        self.assertEqual(expected[3][0].solved, Solved(0, 5, generation=2, tick=2))
        for state, _ in expected[:3]:
            self.assertIs(state.solved, start.solved)
        for pumps in ([0, 4, 0, 1], [1, 3, 1], [2, 3]):
            self.assertEqual(run(start, steps, pumps), expected)
        for i, (checkpoint, _) in enumerate(expected, 1):
            self.assertEqual(run(checkpoint, steps[i:], [0, len(steps)-i]), expected[i:])
        pending, _ = expected[1]
        self.assertTrue(advance(pending, Step(3, (30, 40)))[0].suppressed)
        for invalid in (Step(1, (-40, 40), seed=True), Step(2, (-40, 0)),
                        Step(1, (-39, 0)), Step(1, (-40, 0), generation=2)):
            self.assertRaises(ValueError, advance, start, invalid)


def sweep_box(path):
    return (min(path)-2, -2, -2, max(path)+2, 2, 2)


def gathered_events(kernel, tails, parents):
    # Stable IDs survive slot permutation. IDs 0..19 are own-rig colliders.
    eligible = sum(1 << j for j, (key, _) in enumerate(parents) if key >= 20)
    masks, _ = kernel([sweep_box(p) for _, p in parents],
                      [sweep_box(t) for t in tails], [eligible]*len(tails))
    for mask, tail in zip(masks, tails):
        events = []
        while mask:
            bit = mask & -mask
            mask ^= bit
            key, parent = parents[bit.bit_length()-1]
            t = first_hit(tail, parent)
            if t is not None:
                events.append((t, key))
        yield sorted(events)


def exhaustive_events(tail, parents):
    # Independent interval clipping in relative coordinates.
    hits = []
    for key, (u, v) in parents:
        if key < 20:
            continue
        start = tail[0] - u
        speed = tail[1] - v - start
        if speed:
            a, b = sorted(Fraction(x-start, speed) for x in (-REACH, REACH))
            if max(0, a) <= min(1, b):
                hits.append((max(0, a), key))
        elif abs(start) <= REACH:
            hits.append((0, key))
    return sorted(hits)


class OverflowTests(unittest.TestCase):
    def test_dense_center_carry_through_external_candidates(self):
        tails = [(-100 + i%4, 100 + i%4) for i in range(64)]
        # 24 co-moving misses despite broadphase overlap. The first two
        # actual hits share an entry time and come last in the first scan.
        parents = [(i, (-80, 120) if i < 44 else (135-i,)*2) for i in range(190)]
        parents += [(191, (-60, -60)), (190, (-60, -60))]
        expected = [exhaustive_events(t, parents) for t in tails]
        self.assertEqual(expected[0][:2], [(Fraction(9, 50), 190), (Fraction(9, 50), 191)])
        self.assertEqual(sum(map(len, expected)), 64*148)
        for _ in range(2):
            for kernel in (contact.gather, contact.gather_blocked):
                self.assertEqual(list(gathered_events(kernel, tails, parents)), expected)
            Random(42).shuffle(parents)


if __name__ == "__main__":
    unittest.main()
