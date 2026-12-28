"""D41/D44. Compare Studio's bitset reasoning to small, explicit replay sets."""
from itertools import product
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .valley.agency import Cube, members
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from valley.agency import Cube, members


def table(rows):
    return sum(1 << row for row in rows)


def subsets(mask):
    return [s for s in range(mask + 1) if not s & ~mask]


def minimal(sets):
    return tuple(sorted(m for m in sets if not any(s != m and s & m == s for s in sets)))


def reference(live, target, origin, uncertain, offers, visible):
    groups = {}
    for state in live:
        if not (state ^ origin) & ~uncertain:
            groups.setdefault(state & visible, []).append(state)
    return {observed: minimal([e for e in offers if all(w ^ e in target for w in worlds)])
            for observed, worlds in groups.items()}


class Agency(unittest.TestCase):
    def test_every_boolean_function_on_three_axes(self):
        cube = Cube(("flood", "quay", "workshop"))
        for target in range(256):
            answers = set(members(target))
            for observed in range(8):
                opposing = [w for w in range(8) if (w in answers) != (observed in answers)]
                readable = (observed * 5 + target) & 7
                for allowed in (readable, 7):
                    reasons = [s for s in subsets(allowed)
                               if all((w ^ observed) & s for w in opposing)]
                    repairs = [s for s in subsets(allowed) if observed ^ s in answers]
                    self.assertEqual(cube.sufficient(observed, target, allowed), minimal(reasons))
                    self.assertEqual(cube.edits(observed, target, allowed), minimal(repairs))

    def test_joint_edits_can_defeat_greedy_deletion(self):
        cube = Cube(("reopen", "replant", "fund", "relay"))
        # Only the four-way change and a singleton succeed. Deleting any
        # one from the large change fails, but three deletions work.
        self.assertEqual(cube.edits(0, table([1, 15])), (1,))
        self.assertEqual(cube.edits(0, table([1, 6, 10])), (1, 6, 10))
        self.assertEqual(cube.edits(0, 1), (0,))
        self.assertEqual(cube.edits(0, 0), ())
        self.assertEqual(cube.sufficient(0, 0), (0,))
        self.assertEqual(cube.sufficient(0, 1, 7), ())

    def test_random_legality_observation_and_deletion(self):
        rng = Random(0xD41)
        for _ in range(800):
            size = rng.randrange(1, 8)
            arities = tuple(range(1 << size))
            origin = rng.choice(arities)
            live = {w for w in arities if rng.randrange(4)} | {origin}
            answers = {w for w in live if rng.randrange(2)}
            cube = Cube(tuple("abcdefg"[:size]), table(live))
            controls = rng.choice(arities)
            unknown = rng.choice(arities) & ~controls
            readable = unknown & rng.choice(arities)
            offers = [s for s in subsets(controls) if rng.randrange(3)]
            target = table(answers)
            decision = cube.decision(origin, target, controls, unknown, offers)
            covered = []
            for visible in subsets(readable):
                expected = reference(live, answers, origin, unknown, offers, visible)
                self.assertEqual(decision.policy(visible), expected)
                proof = decision.obstruction(visible)
                if all(expected.values()):
                    covered.append(visible)
                    self.assertIsNone(proof)
                else:
                    answer, witnesses = proof
                    self.assertFalse(expected[answer])
                    self.assertEqual(set(witnesses), set(offers))
                    for edit, conditions in witnesses.items():
                        before = origin & ~unknown | conditions
                        self.assertEqual(conditions & visible, answer)
                        self.assertIn(before, live)
                        self.assertNotIn(before ^ edit, answers)
            self.assertEqual(decision.information(readable), minimal(covered))
            axis = rng.randrange(size)
            pairs, gains, losses = cube.paired(target, axis)
            other = 1 << axis
            expected = {w for w in live if not w & other and w | other in live}
            self.assertEqual(set(members(pairs)), expected)
            self.assertEqual(set(members(gains)),
                             {w for w in expected if w not in answers and w | other in answers})
            self.assertEqual(set(members(losses)),
                             {w for w in expected if w in answers and w | other not in answers})

    def test_information_never_confers_power(self):
        # The choice must match one unknown condition. A correlated, readable
        # gauge can substitute. A private bit cannot leak into a policy.
        cube = Cube(("dispatch", "river", "gauge"), table([0, 1, 6, 7]))
        target = table([0, 7])
        for origin in (0, 6):
            plan = cube.decision(origin, target, controls=1, uncertain=6)
            self.assertEqual(plan.information(6), (2, 4))
            self.assertEqual(plan.information(0), ())
            self.assertEqual(plan.policy(4), {0: (0,), 4: (1,)})
            self.assertEqual(plan.obstruction(0), (0, {0: 6, 1: 0}))
        self.assertEqual(cube.decision(0, target, 1, 6, (0,)).information(6), ())
        self.assertEqual(cube.decision(0, target, 1, 6, ()).policy(4), {0: (), 4: ()})

    def test_no_pair_alone_explains_failure(self):
        # Three alternate openings. Every pair admits a common plan. No plan
        # works across all three. Each of the three actions needs a witness.
        rows = {i | j for i, j in product((0, 1, 2), (0, 4, 8))}
        cube = Cube(("A", "B", "X", "Y"), table(rows))
        question = cube.decision(0, table(rows - {0, 5, 10}), 3, 12)
        self.assertEqual(question.obstruction(0), (0, {0: 0, 1: 4, 2: 8, 3: 0}))
        self.assertEqual(question.information(12), (4, 8))

    def test_maximum_domain_and_high_bit(self):
        cube = Cube(tuple(str(i) for i in range(16)))
        last = 65535
        target = 1 << last
        self.assertEqual(cube.edits(0, target), (last,))
        self.assertEqual(cube.sufficient(last, target), (last,))
        self.assertEqual(cube.labels(32768), ("15",))
        self.assertEqual(cube.paired(target, 15)[1], 1 << 32767)

    def test_reject_incomplete_or_malformed_designs(self):
        for names in ((), ("x", "x"), (" ",), ["x"], (None,), tuple(str(i) for i in range(17))):
            with self.assertRaises(ValueError):
                Cube(names)
        cube = Cube(("a", "b"), 7)
        for illegal in (0, 16, -1, True):
            self.assertRaises(ValueError, Cube, ("a", "b"), illegal)
        for mask in (True, -1, 4, 2.0):
            self.assertRaises(ValueError, cube.edits, 0, 1, mask)
            self.assertRaises(ValueError, cube.sufficient, mask, 1)
        self.assertRaises(ValueError, cube.edits, 3, 1)
        self.assertRaises(ValueError, cube.sufficient, 0, 8)
        self.assertRaises(ValueError, cube.decision, 1, 1, 1, 1)
        self.assertRaises(ValueError, cube.decision, 1, 1, 1, 0, (1, 1))
        self.assertRaises(ValueError, cube.decision, 1, 1, 1, 0, (2,))
        self.assertRaises(ValueError, cube.decision(0, 1, 1, 2).policy, 1)
        self.assertRaises(ValueError, cube.decision(0, 1, 1, 2).information, 3)


if __name__ == "__main__":
    unittest.main()
