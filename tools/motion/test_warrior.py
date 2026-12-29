"""The offline solver requires NumPy. Run these checks with tools/motion/requirements.txt installed."""
import importlib.util
import json
import math
import tempfile
import unittest
from pathlib import Path
from types import SimpleNamespace
from unittest.mock import patch


# The clips that stand or walk in the guard, and how far from what a person's arm does they keep, in degrees.
STANCES, STANCE_ROOM = ('guard', 'advance', 'charge', 'retreat', 'circle_left', 'circle_right'), 5
# Where a blow takes the sword's arm past what a person's does (`figure_pose.past`), by clip: the first and last
# tick of each stretch, and by how many degrees at most. The overhead brings the sword from over the shoulder to
# under the knees in three ticks, and the lunge draws it back beside the head and throws it to full reach.
PAST = {
    'overhead': ((48, 48, 2.5), (50, 52, 11.5)),
    'lunge': ((26, 29, 9.0), (32, 33, 8.0), (35, 41, 7.0)),
}
# How far the elbow may go in one tick, in the rig's metres: in a blow, and in any other clip.
ELBOW_STEP = {'swipe': .35, 'overhead': .32, 'lunge': .23}
OTHER_STEP = .18
# The armour about the chest, half its width and half its depth, how far below and above the chest's joint it
# goes, and how deep the arm's middle may be in it, in the rig's metres. The solver's own arm went 0.2 deep.
ARMOUR, ARMOUR_ENDS, DEEPEST = (.37, .355), (-.6, .15), .08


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
        import guard_clearance
        import guard_geometry
        import warrior
        rebuilt = guard_geometry.rebuild()
        guard_geometry.check(rebuilt)
        with patch.object(guard_clearance, "_geometry", return_value=rebuilt):
            made = warrior.ron("swipe", *warrior.CLIPS["swipe"])
            self.assertEqual(made, (warrior.FOLDER / "swipe.keypose.ron").read_text())
        rebuilt["table"][0, 0, 0] += .01
        with self.assertRaisesRegex(AssertionError, "stale table"):
            guard_geometry.check(rebuilt)

    def test_the_sword_arm_bends_past_a_persons_only_where_it_says(self):
        import figure_pose
        import warrior
        rig = SimpleNamespace(rest=warrior.REST)
        for name, (ticks, _) in warrior.CLIPS.items():
            _, poses, _ = warrior.samples(name, warrior.CLIPS[name][0])
            listed, worst = PAST.get(name, ()), {}
            for tick, pose in enumerate(poses):
                seen = SimpleNamespace(rig=rig, pos=pose.pos, rot=pose.rot)
                past = figure_pose.past(figure_pose.arm(seen, 'Right'))
                where = f'{name} tick {tick}'
                stretch = next((at for at in listed if at[0] <= tick <= at[1]), None)
                self.assertLess(past, stretch[2] if stretch else .5, where)
                if stretch:
                    worst[stretch] = max(past, worst.get(stretch, -90))
                elbow = pose.pos['RightLowerArm']
                if name in STANCES:
                    self.assertLess(past, -STANCE_ROOM, where)
                    self.assertLess(elbow[1], pose.pos['RightUpperArm'][1], where)
                if tick:
                    step = warrior.length(warrior.sub(elbow, poses[tick - 1].pos['RightLowerArm']))
                    self.assertLess(step, ELBOW_STEP.get(name, OTHER_STEP), where)
            for stretch in listed:
                self.assertGreater(worst[stretch], stretch[2] - 1, f'{name} {stretch}')

    def test_the_sword_arm_stays_out_of_the_armour(self):
        import warrior
        for name in warrior.CLIPS:
            _, poses, _ = warrior.samples(name, warrior.CLIPS[name][0])
            for tick, pose in enumerate(poses):
                elbow, wrist = pose.pos['RightLowerArm'], pose.pos['RightHand']
                for along in (0, .25, .5, .75):
                    at = warrior.sub(warrior.lerp(elbow, wrist, along), pose.pos['Chest'])
                    x, y, z = warrior.qrot(warrior.qinv(pose.rot['Chest']), at)
                    if ARMOUR_ENDS[0] < y < ARMOUR_ENDS[1]:
                        deep = (1 - math.hypot(x / ARMOUR[0], z / ARMOUR[1])) * ARMOUR[1]
                        self.assertLess(deep, DEEPEST, f'{name} tick {tick}, {along} along the forearm')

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
