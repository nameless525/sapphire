"""The offline solver requires NumPy. Run these checks with tools/motion/requirements.txt installed."""
import importlib.util
import json
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch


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
