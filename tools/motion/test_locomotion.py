"""The walks (M6 A7c): what's committed is what `locomotion.py` writes for the walk and the slow end's walk, and the
slow walk is the walk's keys at its own pace, the walk's pace changing nothing."""
import contextlib
import io
import os
import re
import sys
import tempfile
import unittest
from pathlib import Path
from unittest.mock import patch

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

import locomotion
import moves
from elbow import settle
from figure_pose import same_pose
from hem_fold import apply_ground_hem_folds
from moves import sidecar
from rig import REPO

FOLDER = Path(REPO, 'content/lookdev/character')
WALKS = {
    'walk': (lambda: locomotion.gait('walk', False), 'fbec3961-0e19-4289-9f89-6bba045a6f33'),
    'walk_slow': (lambda: locomotion.forward_gait('walk_slow', locomotion.SLOW_WALK),
                  '410ba204-57f3-4c92-b23a-17eff2666b07'),
}


class Walks(unittest.TestCase):
    def test_all_generated_player_and_locomotion_poses_match(self):
        with tempfile.TemporaryDirectory() as tmp:
            root = Path(tmp)
            player = root / 'content/combat/player'
            character = root / 'content/lookdev/character'
            player.mkdir(parents=True)
            character.mkdir(parents=True)
            with contextlib.redirect_stdout(io.StringIO()), patch.object(locomotion, 'REPO', tmp), \
                    patch.object(sys, 'argv', ['locomotion.py', '--write']):
                moves.main(['--write'], folder=player)
                locomotion.main()
            for folder, count in [(player, 7), (character, 12)]:
                generated = list(folder.glob('*.keypose.ron'))
                self.assertEqual(len(generated), count)
                for path in generated:
                    source = Path(REPO) / path.relative_to(root)
                    with self.subTest(clip=source.name):
                        made = path.read_text(encoding='utf-8')
                        held = source.read_text(encoding='utf-8')
                        self.assertTrue(made == held or same_pose(made, held), source.name)

    def test_the_committed_walks_are_what_the_module_writes(self):
        for name, (build, id) in WALKS.items():
            move = build()
            apply_ground_hem_folds(move)
            path = FOLDER / f'{name}.keypose.ron'
            self.assertEqual(path.read_text(), settle(move).ron(), f'run tools/motion/locomotion.py --write {name}')
            meta = path.with_suffix('.ron.meta')
            self.assertEqual(meta.read_text(), sidecar(meta, id), name)

    def test_the_slow_walk_is_the_walk_at_its_own_pace(self):
        self.assertEqual((locomotion.SLOW_WALK.speed, locomotion.SLOW_WALK.ticks), (0.9, 84))
        self.assertEqual(locomotion.forward_gait('walk_slow', locomotion.SLOW_WALK).ticks, 84)
        walk = locomotion.WALK
        self.assertEqual((walk.speed, walk.ticks, walk.time, walk.stride, walk.swing), (2.0, 42, 1.0, 1.0, 1.0))
        # The graph places it where it plays at its own rate, read past however its blend is indented.
        graph = (FOLDER / 'character.animgraph.ron').read_text()
        place = re.search(r'clip:\s*"walk_slow",\s*at:\s*\(\s*([-0-9.]+)\s*,\s*([-0-9.]+)\s*\)', graph)
        self.assertIsNotNone(place, 'walk_slow is a sample of her blend')
        self.assertEqual((float(place.group(1)), float(place.group(2))), (0.0, locomotion.SLOW_WALK.speed))


if __name__ == '__main__':
    unittest.main()
