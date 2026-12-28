"""The generated figures' clips: what's committed is what the posing makes, and a hand lets go of the
weapon as a blend starts."""
import importlib
import re
import unittest

import figure_pose as fp

# Every figure `tools/figures/` specifies that is posed here, by its posing module, which shares its
# name. A figure with no module has no clips made here: the hero rides the heroine's, and its own two
# key poses are written by hand.
POSED = sorted(spec.name.removesuffix('.figure.ron') for spec in (fp.REPO / 'tools/figures').glob('*.figure.ron')
               if (fp.REPO / 'tools/motion' / spec.name.replace('.figure.ron', '.py')).exists())
FIGURES = [(importlib.import_module(name), name) for name in POSED]
# How far a hand or foot may fall short of its target: a first draft's, read against the figures'
# reach (the Lancer's arm is 0.47 m, the boss's 1.06 m).
MAX_MISS = 0.06


class FigureClipTests(unittest.TestCase):
    def test_the_committed_clips_are_what_the_posing_makes(self):
        self.assertTrue(FIGURES)
        for module, name in FIGURES:
            folder = fp.REPO / 'content/combat' / name
            rig = fp.Rig(folder / f'{name}.glb')
            for clip in module.CLIPS:
                samples = fp.sample(rig, clip)
                path = folder / f'{clip.name}.keypose.ron'
                made, committed = fp.ron(f'{name}.py', clip, samples), path.read_text()
                self.assertTrue(fp.same_pose(made, committed), path.name)
                meta = path.with_suffix('.ron.meta')
                self.assertEqual(fp.meta(module.RIG_ID, name, clip.name), meta.read_text(), meta.name)

    def test_no_limb_falls_far_short_and_no_sole_goes_under_the_ground(self):
        for module, name in FIGURES:
            rig = fp.Rig(fp.REPO / 'content/combat' / name / f'{name}.glb')
            for clip in module.CLIPS:
                for tick, _, pose, miss in fp.sample(rig, clip):
                    self.assertLess(miss, MAX_MISS, f'{clip.name} tick {tick}')
                    self.assertGreater(min(fp.soles(rig, pose)), -0.015, f'{clip.name} tick {tick}')

    def test_only_a_half_turn_can_change_sign(self):
        self.assertEqual(fp.angle(180), fp.angle(-180))
        self.assertTrue(fp.same_pose('(x: 180, y: 0)', '(x: -180, y: 0)'))
        self.assertTrue(fp.same_pose('(x: -180, y: 0)', '(x: 180, y: 0)'))
        for field in ('tick', 'hips', 'root', 'root_turn', 'x'):
            self.assertFalse(fp.same_pose(f'{field}: 0', f'{field}: 360'))

    def test_dense_span_must_fit_both_pose_and_weapon(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        clip = fp.Clip('test', '', 10, [lancer.at(0, lancer.STANCE), lancer.at(9, dense=1)])
        samples = fp.sample(rig, clip)
        self.assertEqual(samples[-1][0], 10)
        self.assertIn('(at: 10,', fp.motion(clip, samples, ('spear', 1.25)))
        clip.keys[-1]['dense'] = 2
        with self.assertRaisesRegex(ValueError, 'dense span'):
            fp.sample(rig, clip)
        with self.assertRaisesRegex(ValueError, 'dense span'):
            fp.motion(clip, samples, ('spear', 1.25))

    def test_a_root_that_holds_still_says_when_it_leaves(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        clip = fp.Clip('test', '', 40, [lancer.at(0, lancer.STANCE), lancer.at(20), lancer.at(24, root=(0.0, 1.0)),
                                        lancer.at(28), lancer.at(32), lancer.at(36, root=(0.0, 2.0)), lancer.at(40)])
        printed = fp.motion(clip, fp.sample(rig, clip), ('spear', 1.25)).split('paths')[0]
        keys = [(int(at), float(z)) for at, z in re.findall(r'at: (\d+), offset: \(0, 0.0, ([\d.]+)\)', printed)]
        self.assertEqual(keys, [(20, 0.0), (24, 1.0), (32, 1.0), (36, 2.0)])

    def test_half_turn_keeps_two_hands_apart(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        clip = fp.Clip('reverse', '', 4, [
            lancer.at(0, lancer.STANCE, aim=fp.Z), lancer.at(4, aim=(0, 0, -1)),
        ])
        tick, key, pose, _ = fp.sample(rig, clip)[1]
        self.assertEqual(tick, 2)
        self.assertAlmostEqual(fp.length(key['aim']), 1.0)
        self.assertAlmostEqual(fp.length(fp.sub(pose.slot('Left')[0], pose.slot('Right')[0])), key['hold'])

    def test_a_hand_lets_go_as_a_blend_starts_and_takes_hold_as_it_ends(self):
        holding = dict(fp.DEFAULTS, hold=0.3, reach=None, tick=0)
        free = dict(fp.DEFAULTS, hold=None, reach=(0.4, 1.0, 0.1), tick=10)
        self.assertEqual(fp.blend(holding, free, 0.0)['hold'], 0.3)
        let_go = fp.blend(holding, free, 0.1)
        self.assertEqual((let_go['hold'], let_go['reach']), (None, (0.4, 1.0, 0.1)))
        taking = fp.blend(free, holding, 0.9)
        self.assertEqual((taking['hold'], taking['reach']), (None, (0.4, 1.0, 0.1)))
        self.assertEqual(fp.blend(free, holding, 1.0)['hold'], 0.3)


if __name__ == '__main__':
    unittest.main()
