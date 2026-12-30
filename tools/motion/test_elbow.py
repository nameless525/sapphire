"""The elbow behind a sword hand: what may move, and how far a forearm turns."""
import contextlib
import copy
import io
import re
import unittest
from pathlib import Path

import arm_limits
import hero_reactions
import locomotion
import moves
from elbow import (
    ACROBAT, ARMS, FOREARM_RADIUS, HAND_SHARE, TURNED, Tick, forearms_part, on_the_way, settle,
    turn_about, written,
)
from pose import ORDER, QI, Move, forearm_twist, length, qaxis, qdot, qinv, qrot, sub, turn

SIDES = ('Left', 'Right')
WALK_CUT = 28
LIMITS = Path(__file__).resolve().parents[1] / 'sapphire_pipeline/src/physique/limits.rs'


def whole(pose, side):
    return ARMS[side].read(*(pose.rot[side + bone] for bone in ('Shoulder', 'UpperArm', 'LowerArm', 'Hand')))[1]


def widest(move, side):
    return max(abs(whole(move.sample(t)[0], side)) for t in range(move.ticks + 1))


def widest_written(path, side):
    """The widest whole turn at a key of a committed document."""
    def about(key, bone):
        angles = dict(re.findall(r'(\w): ([-\d.]+)', re.search(rf'\b{side}{bone}: \((.*?)\)', key)[1]))
        return turn_about(turn(*(float(angles.get(axis, 0)) for axis in 'xyz')), ARMS[side].along)
    keys = [key for key in path.read_text(encoding='utf-8').split('(tick: ')[1:] if f'{side}Hand: (' in key]
    return max(abs(about(key, 'LowerArm') + about(key, 'Hand')) for key in keys)


def elbow_speed(move, side):
    poses = [move.sample(t)[0] for t in range(move.ticks + 1)]
    seen = [qrot(qinv(pose.rot['UpperChest']), sub(pose.pos[side + 'LowerArm'], pose.pos['UpperChest']))
            for pose in poses]
    return max(length(sub(b, a)) for a, b in zip(seen, seen[1:]))


def elbow_heights(move, side):
    return [move.sample(t)[0].pos[side + 'LowerArm'][1] for t in range(move.ticks + 1)]


class ElbowTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        """Clips of hers with a sword in them, as posed and as settled. One attack stands for the rest, which wait."""
        with contextlib.redirect_stdout(io.StringIO()):
            posed = [moves.dash_attack()] + [move for move, _ in locomotion.built()]
            posed += [build() for build in hero_reactions.BUILDERS.values()]
        cls.pairs = [(move, settle(move)) for move in posed]

    def test_no_arm_turns_further_than_a_clip_may(self):
        for before, after in self.pairs:
            for side in SIDES:
                self.assertLess(widest(after, side), TURNED + ACROBAT, (after.name, side))
            if after is not before:
                self.assertGreater(max(widest(before, side) for side in SIDES), TURNED + ACROBAT, before.name)
                for t in range(after.ticks + 1):
                    for side in (side for side in SIDES if any(after.swings[side])):
                        hand = turn_about(after.sample(t)[0].turns[side + 'Hand'], ARMS[side].along)
                        self.assertLess(abs(hand), HAND_SHARE + .01, (after.name, t))

    def test_the_sword_the_feet_and_the_way_stay_where_they_were_drawn(self):
        for before, after in ((a, b) for a, b in self.pairs if a is not b):
            arms = {side + bone for side in SIDES if any(after.swings[side])
                    for bone in ('UpperArm', 'LowerArm', 'Hand')}
            for t in range(before.ticks + 1):
                (a, root, turned), (b, root_after, turned_after) = before.sample(t), after.sample(t)
                self.assertLess(length(sub(root, root_after)), .0009)
                self.assertLess(abs(turned - turned_after), .06)
                moved = sub(b.hips, a.hips)
                self.assertLess(length(moved), .0009)
                for at, now in ((a.grip(), b.grip()), (a.tip(), b.tip())):
                    self.assertLess(length(sub(sub(now, moved), at)), 1e-5, (after.name, t))
                # Either edge would look the same from its path: the hand itself is where it was.
                for side in SIDES:
                    self.assertGreater(abs(qdot(a.rot[side + 'Hand'], b.rot[side + 'Hand'])), 1 - 1e-9)
                for bone in set(ORDER) - arms:
                    self.assertGreater(abs(qdot(a.turns[bone], b.turns[bone])), 1 - 1e-9, (after.name, t, bone))

    def test_the_elbow_goes_no_faster_and_a_clip_ends_where_others_meet_it(self):
        for before, after in ((a, b) for a, b in self.pairs if a is not b):
            for side in (side for side in SIDES if any(after.swings[side])):
                # A tick's way over the ribs, to a centimetre and a half.
                self.assertLess(elbow_speed(after, side), elbow_speed(before, side) + .015, (after.name, side))
                swing = after.swings[side]
                if abs(whole(before.sample(before.ticks)[0], side)) < TURNED + ACROBAT - 1:
                    self.assertEqual(swing[-1], 0, after.name)
                elif before.name in ('walk', 'walk_slow'):
                    self.assertEqual(swing[0], swing[-1], after.name)

    def test_the_elbow_stays_near_as_far_out_of_the_body_as_it_was(self):
        # By the script's own capsules. A forearm in range is worth some of it: `land_move` goes 25 mm deeper, and
        # would go 42 if depth cost nothing.
        for before, after in ((a, b) for a, b in self.pairs if a is not b):
            for side in (side for side in SIDES if any(after.swings[side])):
                for t in range(after.ticks + 1):
                    was, now = (max(0.0, Tick(move.sample(t)[0], side).depth) for move in (before, after))
                    self.assertLess(now - was, .030, (after.name, side, t))

    def test_a_walk_is_one_loop_wherever_it_is_cut(self):
        walk, whole_walk = next((a, b) for a, b in self.pairs if a.name == 'walk')
        # Where the elbow is on its way out, so an end on its own would settle somewhere else.
        cut = copy.copy(walk)
        cut.keys = []
        for tick in range(walk.ticks + 1):
            pose, root, root_turn = walk.sample((tick + WALK_CUT) % walk.ticks)
            cut.keys.append(dict(walk.keys[0], tick=tick, ease='Linear', strength=None, root=root, root_turn=root_turn,
                                 **written(pose)))
        around = settle(cut).swings['Right']
        self.assertEqual(around[0], around[-1])
        for tick, swing in enumerate(around):
            self.assertAlmostEqual(swing, whole_walk.swings['Right'][(tick + WALK_CUT) % walk.ticks], delta=.5)

    def test_no_elbow_goes_through_the_floor(self):
        # She lies on her back at the end of `defeat`, where an elbow swung under the arm has little room.
        for before, after in self.pairs:
            for t in range(after.ticks + 1):
                for side in SIDES:
                    was, now = (move.sample(t)[0].pos[side + 'LowerArm'][1] for move in (before, after))
                    self.assertGreater(now, min(was, FOREARM_RADIUS) - .005, (after.name, side, t))

    def test_an_elbow_on_the_floor_is_not_swung_into_it(self):
        # `launch_right` lowered until its elbow lies on the floor. Its swing would take the elbow 13 mm under.
        low = copy.deepcopy(next(move for move, _ in self.pairs if move.name == 'launch_right'))
        height = min(elbow_heights(low, 'Right'))
        for key in low.keys:
            x, y, z = key['pose'].hips
            key['pose'].hips = (x, y - height + FOREARM_RADIUS, z)
        settled = settle(low)
        self.assertTrue(any(settled.swings['Right']))
        self.assertGreater(min(elbow_heights(settled, 'Right')), FOREARM_RADIUS - .005)

    def test_the_attacks_wait_for_the_next_recording(self):
        # The simulation's weapon paths come from these seven. Settled, a path moves by its rounding, under a micron,
        # and three recorded fights end otherwise. `moves.py` settles them with the change that records the replays
        # again (`docs/m7/designs/m7-plan.md#replay-compatibility`), and this test goes then.
        names = ['light_1', 'light_2', 'light_3', 'dash_attack', 'dodge', 'skill', 'ultimate']
        self.assertEqual(names, [move.__name__ for move in moves.MOVES])
        waiting = [name for name in names
                   if widest_written(Path(moves.FOLDER) / f'{name}.keypose.ron', 'Right') > TURNED + ACROBAT]
        self.assertEqual(waiting, names)

    def test_an_arm_in_range_is_left_as_it_was_written(self):
        move = locomotion.guard()
        self.assertIs(settle(move), move)

    def test_the_forearm_takes_what_the_guards_hand_would_not(self):
        axis = (0.0, 0.0, 1.0)
        for whole_turn in (0, 20, 45, 64):
            old = turn_about(forearm_twist(QI, qaxis(axis, whole_turn), axis), axis)
            self.assertAlmostEqual(forearms_part(whole_turn), old, places=6)
        last = 0
        for whole_turn in range(1, 181):
            part = forearms_part(whole_turn)
            self.assertGreater(part, last)
            self.assertLess(part - last, 1.01)
            self.assertAlmostEqual(forearms_part(-whole_turn), -part)
            last = part

    def test_a_tick_between_two_keys_has_the_fingers_and_morphs_the_cook_would_give_it(self):
        move = Move('between', 10, '')
        move.key(0, '', fingers={'RightThumbProximal': (0, 0, 0)})
        move.key(10, '', ease='Linear', fingers={'RightThumbProximal': (0, 0, 40)})
        for key, weight in zip(move.keys, (.2, .8)):
            key['morphs'] = {'smile': weight, 'held': 1}
        between = on_the_way(move, 5)
        self.assertEqual(list(between['morphs']), ['smile'])
        self.assertAlmostEqual(between['morphs']['smile'], .5)
        self.assertAlmostEqual(between['fingers']['RightThumbProximal'][2], 20)
        move.keys[1]['ease'] = 'In'
        self.assertLess(on_the_way(move, 5)['morphs']['smile'], .4)


class TheNumbers(unittest.TestCase):
    def test_a_persons_arm_is_the_one_the_cook_knows(self):
        text = LIMITS.read_text(encoding='utf-8')
        human = text[text.index('fn human('):]

        def of(joint):
            """The numbers `human` has for a joint, in its order."""
            start = human.index(joint)
            return [float(n) for n in re.findall(r'\b\d+\.\d', human[start:human.index('\n        }', start)])]
        self.assertEqual(of('S::LeftUpperArm | S::RightUpperArm =>'),
                         [arm_limits.SHOULDER_UP, arm_limits.SHOULDER_DOWN, arm_limits.SHOULDER_SWING])
        self.assertEqual(of('S::LeftForearm | S::RightForearm =>'), [arm_limits.TURNED, arm_limits.FOLDED])
        hand = of('S::LeftHand | S::RightHand =>')
        self.assertEqual([n for n in hand if n != 0.7 and n != 0.0],
                         [arm_limits.TURNED, arm_limits.PALM, arm_limits.BACK, arm_limits.THUMB, arm_limits.LITTLE])
        acrobat, = re.findall(r'pub const ACROBAT: f64 = degrees\(([\d.]+)\);', text)
        self.assertEqual(float(acrobat), arm_limits.ACROBAT)

    def test_a_hand_takes_what_the_guards_does(self):
        pose = locomotion.guard().keys[0]['pose']
        self.assertAlmostEqual(abs(turn_about(pose.turns['RightHand'], ARMS['Right'].along)), HAND_SHARE, delta=.5)


if __name__ == '__main__':
    unittest.main()
