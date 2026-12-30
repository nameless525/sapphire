"""The offline solver requires NumPy. Run these checks with tools/motion/requirements.txt installed."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch


# The clips that stand or walk in the guard, and how far from what a person's arm does they keep, in degrees.
STANCES, STANCE_ROOM = ('guard', 'advance', 'charge', 'retreat', 'circle_left', 'circle_right'), 5
# Where a blow takes the sword's arm past what a person's does (`figure_pose.past`), by clip: the first and last
# tick of each stretch, and by how many degrees at most. The left arm never is. The overhead brings the sword from
# over the shoulder to under the knees in three ticks, and the lunge draws it back beside the head and throws it to
# full reach.
PAST = {
    'overhead': ((48, 48, 2.5), (50, 52, 11.5)),
    'lunge': ((26, 29, 9.0), (32, 33, 8.0), (35, 41, 7.0)),
}
# How far an arm may go in one tick (`figure_pose.haste`): its elbow in the rig's metres, its forearm's turn and its
# wrist's bend in degrees. Then the arms that go faster in a clip, each with its own most.
FAST = (.18, 22, 22)
FASTER = {
    ('swipe', 'Right'): (.35, 22, 27),
    ('overhead', 'Right'): (.32, 22, 40),
    ('lunge', 'Right'): (.23, 42, 40),
    ('lunge', 'Left'): (.2, 22, 22),
    ('stagger_light', 'Right'): (.18, 22, 24),
    ('stagger_heavy', 'Left'): (.21, 22, 22),
    ('stagger_light_behind', 'Right'): (.18, 29, 41),
}
# The armour about the chest, as `figure_pose.depth` has a body, how deep the middle of the sword's arm may be in
# it, in the rig's metres, and how deep the left one's is where its fist comes back to the ribs: the armour is
# rounder there than it is drawn. The solver's own sword arm went 0.2 deep.
ARMOUR, DEEPEST = ((.37, .355, -.6, .15),), .08
LEFT_DEEPER = {'swipe': .13, 'overhead': .14, 'lunge': .13, 'stagger_heavy': .1, 'stagger_light_behind': .14,
               'recover': .12}
# Where a clip still takes a shoulder or an ankle past the furthest that a clip may (`figure_pose.wrenched`), by clip:
# by how many degrees at its worst. A clip that isn't here takes none: nothing is added to this, no figure grows, and a
# clip put right leaves it. `swipe`, `overhead` and `lunge` are attacks. Their blade stays on its path while they are
# mended: the path is the moves document's, and a recorded fight reads it.
WRENCHED = {
    'advance': {('Right', 'ankle'): 10.8, ('Left', 'ankle'): 10.3},
    'charge': {('Right', 'ankle'): 50.6, ('Left', 'ankle'): 52.6},
    'retreat': {('Right', 'ankle'): 26.7, ('Left', 'ankle'): 13.4},
    'circle_left': {('Right', 'ankle'): 36.4},
    'circle_right': {('Right', 'ankle'): 22.7, ('Left', 'ankle'): 16.1},
    'swipe': {('Left', 'shoulder'): 74.1, ('Right', 'ankle'): 24.7},
    'overhead': {('Left', 'shoulder'): 25.3, ('Right', 'ankle'): 30.4, ('Left', 'ankle'): 3.8},
    'lunge': {('Right', 'shoulder'): 53.7, ('Left', 'shoulder'): 13.5,
              ('Right', 'ankle'): 36.7, ('Left', 'ankle'): 31.3},
    'stagger_light': {('Right', 'ankle'): 32.2},
    'stagger_light_behind': {('Right', 'shoulder'): 69.0, ('Left', 'shoulder'): 35.2, ('Right', 'ankle'): 29.1},
    'death': {('Right', 'shoulder'): 36.5, ('Right', 'ankle'): 1.9, ('Left', 'ankle'): 56.7},
}
# The clips that follow each other: the first one's last pose is the second one's first.
JOINS = (('knockdown', 'recover'), ('recover', 'guard'), ('guard', 'guard'), ('guard', 'stagger_heavy'),
         ('guard', 'stagger_heavy_behind'), ('stagger_heavy', 'guard'), ('stagger_heavy_behind', 'guard'),
         ('stagger_light', 'guard'), ('stagger_light_behind', 'guard'))


def poses_of(name):
    """A clip's poses, a tick apart, as `figure_pose` measures an arm."""
    import warrior
    rig = SimpleNamespace(rest=warrior.REST)
    _, poses, _ = warrior.samples(name, warrior.CLIPS[name][0])
    return [SimpleNamespace(rig=rig, pos=pose.pos, rot=pose.rot) for pose in poses]


@unittest.skipUnless(importlib.util.find_spec("numpy"), "the offline warrior solver requires NumPy")
class WarriorTests(unittest.TestCase):
    def test_nonfinite_cuff_is_not_an_outside_sample(self):
        from guard_clearance import penalty, floor_penalty
        identity = (0, 0, 0, 1)
        origin = (0, 0, 0)
        bad = (0, float("nan"), 0)
        with self.assertRaisesRegex(ValueError, "nonfinite cuff"):
            penalty(bad, identity, origin, identity, origin, identity)
        with self.assertRaisesRegex(ValueError, "nonfinite blade"):
            floor_penalty(bad, identity, origin, identity)
        self.assertEqual(penalty(origin, identity, origin, identity, (50, 0, 0), identity), 0)

    def test_changed_rig_and_missing_swipe_ticks_fail_before_solving(self):
        import warrior
        with tempfile.TemporaryDirectory() as folder, patch.object(warrior, "FOLDER", Path(folder)):
            (warrior.FOLDER / "warrior.glb").write_bytes(b"changed")
            with self.assertRaisesRegex(ValueError, "warrior.glb changed.*guard-cuff-sdf"):
                warrior.read_rig()
        warrior.check_approach("swipe", 60)
        with self.assertRaisesRegex(ValueError, "swipe-cuff-approach.*tick 61"):
            warrior.samples("swipe", lambda: (61, None))

    def test_rebuilt_guard_matches_the_archive_and_reproduces_the_swipe(self):
        import figure_pose
        import guard_clearance
        import guard_geometry
        import warrior
        rebuilt = guard_geometry.rebuild()
        guard_geometry.check(rebuilt)
        with patch.object(guard_clearance, "_geometry", return_value=rebuilt):
            made = warrior.ron("swipe", *warrior.CLIPS["swipe"])
            self.assertTrue(figure_pose.same_pose(made, (warrior.FOLDER / "swipe.keypose.ron").read_text()))
        rebuilt["table"][0, 0, 0] += .01
        with self.assertRaisesRegex(AssertionError, "stale table"):
            guard_geometry.check(rebuilt)

    def test_an_arm_bends_past_a_persons_only_where_it_says(self):
        import figure_pose
        import warrior
        for name in warrior.CLIPS:
            poses = poses_of(name)
            for side in ('Right', 'Left'):
                listed, worst = PAST.get(name, ()) if side == 'Right' else (), {}
                for tick, pose in enumerate(poses):
                    past = figure_pose.past(figure_pose.arm(pose, side))
                    where = f'{name} tick {tick}, {side}'
                    stretch = next((at for at in listed if at[0] <= tick <= at[1]), None)
                    self.assertLess(past, stretch[2] if stretch else .5, where)
                    if stretch:
                        worst[stretch] = max(past, worst.get(stretch, -90))
                    if name in STANCES:
                        self.assertLess(past, -STANCE_ROOM, where)
                        self.assertLess(pose.pos[side + 'LowerArm'][1], pose.pos[side + 'UpperArm'][1], where)
                for stretch in listed:
                    self.assertGreater(worst[stretch], stretch[2] - 1, f'{name} {stretch}')

    def test_no_arm_goes_faster_than_it_says(self):
        import figure_pose
        import warrior
        self.assertLessEqual({name for name, _ in FASTER}, set(warrior.CLIPS))
        for name in warrior.CLIPS:
            poses = poses_of(name)
            for side in ('Right', 'Left'):
                steps = [figure_pose.haste(a, b, side) for a, b in zip(poses, poses[1:])]
                for most, usual, seen in zip(FASTER.get((name, side), FAST), FAST, zip(*steps)):
                    fastest = max(range(len(seen)), key=lambda tick: seen[tick])
                    where = f'{name}, {side}, from tick {fastest}'
                    self.assertLess(seen[fastest], most, where)
                    if most != usual:
                        self.assertGreater(seen[fastest], most * .9, where)

    def test_the_arms_stay_out_of_the_armour(self):
        import figure_pose
        import warrior
        for name in warrior.CLIPS:
            poses = poses_of(name)
            for side, most in (('Right', DEEPEST), ('Left', LEFT_DEEPER.get(name, DEEPEST))):
                deep = [figure_pose.depth(pose, side, ARMOUR) for pose in poses]
                worst = max(range(len(deep)), key=lambda tick: deep[tick])
                self.assertLess(deep[worst], most, f'{name} tick {worst}, {side}')
                if most != DEEPEST:
                    self.assertGreater(deep[worst], most - .01, f'{name}, {side}')

    def test_no_shoulder_or_ankle_goes_past_what_a_clip_may_but_the_listed(self):
        import warrior
        from test_figure_pose import wrenched_as_listed
        self.assertLessEqual(set(WRENCHED), set(warrior.CLIPS))
        folder = Path(warrior.__file__).resolve().parents[2] / 'content/combat/enemy'
        self.assertEqual({path.name.removesuffix('.keypose.ron') for path in folder.glob('*.keypose.ron')},
                         set(warrior.CLIPS))
        for name in warrior.CLIPS:
            wrenched_as_listed(self, name, poses_of(name), WRENCHED.get(name, {}))

    def test_a_clip_starts_where_the_one_before_it_ends(self):
        from test_figure_pose import parted
        poses = {name: poses_of(name) for name in {name for pair in JOINS for name in pair}}
        for before, after in JOINS:
            place, turned = parted(poses[before][-1], poses[after][0])
            self.assertLess(place, .001, f'{before} to {after}')
            self.assertLess(turned, .2, f'{before} to {after}')

    def test_the_sword_stays_put_however_the_hand_holds_it(self):
        import warrior
        for name in ('guard', *warrior.SWORD_HAND):
            _, held, _ = warrior.samples(name, warrior.CLIPS[name][0])
            with patch.object(warrior, 'hold_sword'):
                _, solved, _ = warrior.samples(name, warrior.CLIPS[name][0])
            self.assertEqual(len(held), len(solved))
            for tick, (a, b) in enumerate(zip(held, solved)):
                (grip, blade), (as_solved, solved_blade) = a.blade(), b.blade()
                where = f'{name} tick {tick}'
                self.assertLess(warrior.length(warrior.sub(grip, as_solved)), .006, where)
                self.assertGreater(abs(warrior.dot4(blade, solved_blade)), 1 - 1e-7, where)
                for bone in ('LeftHand', 'Head', 'LeftFoot', 'RightFoot'):
                    self.assertLess(warrior.length(warrior.sub(a.pos[bone], b.pos[bone])), 1e-9, where)

    def test_invalid_arm_and_approach_samples_fail_before_solving(self):
        import guard_clearance
        import warrior
        for file, clip, tick in [("fall-carry-arm.json", "knockdown", 78),
                                 ("swipe-return-arm.json", "swipe", 60)]:
            path = Path(__file__).with_name(file)
            track = json.loads(path.read_text())
            track[tick if isinstance(track, list) else str(tick)][0] = [0, 0, 0, 0]
            with patch.object(guard_clearance.json, "loads", return_value=track):
                with self.assertRaisesRegex(ValueError, f"{file} invalid sample at tick {tick}"):
                    warrior.samples(clip, lambda: (tick, None))
        broken = {**guard_clearance._swipe_track(), "42": [1, [], [], [], []]}
        with patch.object(guard_clearance, "_swipe_track", return_value=broken):
            with self.assertRaisesRegex(ValueError, "swipe-cuff-approach.*invalid sample at tick 42"):
                warrior.samples("swipe", lambda: (60, None))

    def test_a_late_stale_track_does_not_publish_earlier_clips(self):
        import guard_geometry
        import warrior
        with tempfile.TemporaryDirectory() as folder, patch.object(warrior, "FOLDER", Path(folder)):
            clips = {"guard": (None, "first"), "death": (None, "last")}
            with patch.object(warrior, "CLIPS", clips), patch("sys.argv", ["warrior.py", "--write"]), \
                    patch.object(guard_geometry, "check"), patch.object(guard_geometry, "rebuild"), \
                    patch.object(warrior, "ron", side_effect=["changed", ValueError("stale")]):
                with self.assertRaisesRegex(ValueError, "stale"):
                    warrior.main()
            self.assertEqual(list(warrior.FOLDER.iterdir()), [])

    def test_move_timing_and_sword_path_ignore_layout(self):
        import warrior
        original = warrior.move_data("lunge")
        text = (warrior.FOLDER / "warrior.moves.ron").read_text(encoding="utf-8")
        with tempfile.TemporaryDirectory() as folder, patch.object(warrior, "FOLDER", Path(folder)):
            source = warrior.FOLDER / "warrior.moves.ron"
            source.write_text(text.replace("    ", " "), encoding="utf-8")
            self.assertEqual(warrior.move_data("lunge"), original)
            source.write_text(text.replace('name: "blade"', 'name: "other"'), encoding="utf-8")
            with self.assertRaisesRegex(ValueError, "lunge.*missing blade path"):
                warrior.move_data("lunge")


if __name__ == '__main__':
    unittest.main()
