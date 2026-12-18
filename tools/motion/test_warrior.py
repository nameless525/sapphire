"""The offline solver requires NumPy. Run these checks with tools/motion/requirements.txt installed."""
import importlib.util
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
