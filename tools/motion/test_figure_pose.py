"""The generated figures' clips: what's committed is what the posing makes, and a hand lets go of the
weapon as a blend starts."""
import importlib
import math
import re
import unittest

import figure_pose as fp
from pose import angle_between, slerp

# Every figure `tools/figures/` specifies that is posed here, by its posing module, which shares its
# name. A figure with no module has no clips made here: the hero rides the heroine's, and its own two
# key poses are written by hand.
POSED = sorted(spec.name.removesuffix('.figure.ron') for spec in (fp.REPO / 'tools/figures').glob('*.figure.ron')
               if (fp.REPO / 'tools/motion' / spec.name.replace('.figure.ron', '.py')).exists())
FIGURES = [(importlib.import_module(name), name) for name in POSED]
# How far a hand or foot may fall short of its target: a first draft's, read against the figures'
# reach (the Lancer's arm is 0.47 m, the boss's 1.06 m).
MAX_MISS = 0.06
# How far the Lancer's wrists may bend from its forearms and its forearms turn from their middle, in degrees,
# at a key and on the way between two. A wrist does about 80 and a forearm 80, an acrobat's 105.
MAX_BEND, MAX_TURN = 85.0, 105.0
MAX_BEND_BETWEEN, MAX_TURN_BETWEEN = 98.0, 113.0
# Where the spear's path leaves its right arm no better, by clip: the ticks, and the bend and turn there. The
# thrust lands at full reach across the body, the hop back with the spear held close under a shoulder that
# drops to it, and the vault takes it from over the shoulder, the forearm turned in, to low before it, turned
# out, in four ticks.
CLOSE = {
    'thrust': (range(19, 21), 96.0, 105.0),
    'backstep': (range(20, 25), 95.0, 105.0),
    'vault': (range(29, 35), 100.0, 148.0),
}
# The boss's, at every tick: its round staff leaves a hand free to turn on it, so no clip needs more.
STAFF_BEND, STAFF_TURN = 82.0, 83.0
# The clips whose weapon's path hits, or falls with the blow, by figure: the path's name, how far along the
# weapon it runs, and how far a frame between two ticks may draw the grip and the aim from it.
STRUCK = {
    'lancer': (('thrust', 'sweep', 'vault'), ('spear', 1.25), 0.05, 15),
    'knell_colossus': (('slam', 'sweep', 'slam_double', 'leap'), ('staff', 1.85), 0.07, 13),
}


def struck():
    for name, rest in STRUCK.items():
        module = importlib.import_module(name)
        yield (name, module, fp.Rig(fp.REPO / 'content/combat' / name / f'{name}.glb'), *rest)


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

    def test_the_lancers_wrists_stay_near_what_a_wrist_can_do(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        for clip in lancer.CLIPS:
            keyed = {key['tick'] for key in clip.keys}
            for tick, key, pose, _ in fp.sample(rig, clip):
                bend, turn = (MAX_BEND, MAX_TURN) if tick in keyed else (MAX_BEND_BETWEEN, MAX_TURN_BETWEEN)
                close = CLOSE.get(clip.name)
                for side in ('Right', 'Left'):
                    if side == 'Left' and key['hold'] is None:
                        continue
                    if side == 'Right' and close and tick in close[0]:
                        bend, turn = close[1:]
                    flex, lean, turned = fp.wrist(pose, side)
                    where = f'{clip.name} tick {tick}, {side}'
                    self.assertLess(math.hypot(flex, lean), bend, where)
                    self.assertLess(abs(turned), turn, where)

    def test_the_bosss_wrists_stay_near_what_a_wrist_can_do(self):
        import knell_colossus
        rig = fp.Rig(fp.REPO / 'content/combat/knell_colossus/knell_colossus.glb')
        for clip in knell_colossus.CLIPS:
            keys = fp.keys_of(rig, clip.keys)
            for tick in range(clip.ticks + 1):
                key = fp.at_tick(keys, tick)
                pose, _ = fp.solve(rig, key)
                for side in ('Right', 'Left'):
                    if side == 'Left' and key['hold'] is None and 'leaves' not in key:
                        continue
                    flex, lean, turned = fp.wrist(pose, side)
                    where = f'{clip.name} tick {tick}, {side}'
                    self.assertLess(math.hypot(flex, lean), STAFF_BEND, where)
                    self.assertLess(abs(turned), STAFF_TURN, where)
                    if clip.name == 'guard':
                        self.assertLess(pose.pos[side + 'LowerArm'][1], pose.pos[side + 'UpperArm'][1], where)

    def test_leaning_a_wrist_is_not_bending_it_and_an_elbow_counts(self):
        for bent, over, share in (((75, 0, 0, 90), -5, 75 / 80), ((-75, 0, 0, 90), 5, 75 / 70),
                                  ((0, 40, 0, 90), 20, 2), ((0, -40, 0, 90), 10, 4 / 3),
                                  ((0, 0, -90, 90), 10, 90 / 80), ((0, 0, 0, 165), 15, 1.1)):
            self.assertAlmostEqual(fp.past(bent), over)
            self.assertAlmostEqual(fp.strain(bent), share)

    def test_the_forearm_takes_two_thirds_of_a_hands_turn(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        for side, twist, slant in (('Right', 'twist', 'slant'), ('Left', 'twist_l', 'slant_l')):
            along = fp.norm(fp.sub(rig.rest[side + 'Hand'], rig.rest[side + 'LowerArm']))
            seen = []
            for turned in range(0, 360, 20):
                key = fp.keys_of(rig, [dict(lancer.STANCE, tick=0, **{twist: float(turned), slant: 20.0})])[0]
                pose, _ = fp.solve(rig, key)
                # The bone the forearm's skin follows, about its own length from where the elbow's hinge has it.
                bone = pose.turns[side + 'LowerArm']
                own = math.degrees(2 * math.atan2(fp.dot(bone[:3], along), bone[3]))
                whole = fp.wrist(pose, side)[2]
                self.assertAlmostEqual((own + 180) % 360 - 180, whole * 2 / 3, places=4, msg=f'{side} {turned}')
                seen.append(whole)
            self.assertLess(min(seen), -120)
            self.assertGreater(max(seen), 120)

    def test_hands_turned_on_the_shaft_leave_the_weapon_and_its_path(self):
        for figure in struck():
            with self.subTest(figure[0]):
                self.hands_leave_the_weapon(*figure)

    def hands_leave_the_weapon(self, name, module, rig, clips, path, *_):
        for clip in module.CLIPS:
            still = fp.Clip(clip.name, '', clip.ticks, [
                {field: value for field, value in key.items() if not field.startswith(('twist', 'slant'))}
                for key in clip.keys], step=clip.step)
            turned, straight = fp.sample(rig, clip), fp.sample(rig, still)
            text = fp.ron(f'{name}.py', clip, turned)
            self.assertEqual(text.count('joints: {"handslot.r": ('), len(turned))
            self.assertNotIn('joints', fp.ron(f'{name}.py', still, straight))
            if clip.name in clips:
                # A round weapon's `face` turns what's drawn about its shaft, never the path.
                rolled = fp.Clip(clip.name, '', clip.ticks, [
                    {field: value for field, value in key.items() if field != 'face'} for key in still.keys], step=clip.step)
                self.assertTrue(fp.same_pose(fp.motion(clip, turned, path),
                                             fp.motion(rolled, fp.sample(rig, rolled), path)), clip.name)
            for (tick, key, a, miss), (_, _, b, straight_miss) in zip(turned, straight):
                weapon = fp.qmul(a.rot['RightHand'], fp.slot_turn(a, key))
                where = f'{clip.name} tick {tick}'
                # The slot draws the weapon as the key has it, however the hand turns.
                self.assertGreater(abs(sum(p * q for p, q in zip(weapon, b.rot['RightHand']))), 1 - 1e-9, where)
                if max(miss, straight_miss) < 1e-6:
                    self.assertLess(fp.length(fp.sub(a.slot('Right')[0], b.slot('Right')[0])), 1e-6, where)

    def test_the_attacks_draw_the_weapon_near_its_path_between_ticks(self):
        for figure in struck():
            with self.subTest(figure[0]):
                self.attacks_draw_near(*figure)

    def attacks_draw_near(self, _name, module, rig, clips, _weapon, off, aside):
        for clip in module.CLIPS:
            if clip.name not in clips:
                continue
            samples, keys = fp.sample(rig, clip), fp.keys_of(rig, clip.keys)
            self.assertEqual([tick for tick, _, _, _ in samples], list(range(clip.ticks + 1)))
            for (tick, key, a, _), (_, after, b, _) in zip(samples, samples[1:]):
                # A frame between two ticks turns each joint its shorter way, the slot's among them.
                between = fp.Pose(rig)
                between.hips = fp.lerp(a.hips, b.hips, 0.5)
                between.turns = {bone: slerp(turn, b.turns[bone], 0.5) for bone, turn in a.turns.items()}
                between.fk()
                place, hand = between.slot('Right')
                weapon = fp.qmul(hand, slerp(fp.slot_turn(a, key), fp.slot_turn(b, after), 0.5))
                wanted = fp.at_tick(keys, tick + 0.5)
                there, _ = fp.solve(rig, wanted)
                where = f'{clip.name} tick {tick}.5'
                self.assertLess(fp.length(fp.sub(place, there.slot('Right')[0])), off, where)
                aim = fp.qrot(weapon, fp.Z)
                self.assertLess(angle_between(aim, fp.norm(wanted['aim'])), aside, where)

    def test_the_search_strains_less_and_keeps_the_elbow_out_of_the_body(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        # The stance as it was: the elbow out to the side, the palm up.
        clip = fp.Clip('test', '', 10, [
            lancer.at(0, lancer.STANCE, twist=180.0, elbow=(-0.85, -0.5, 0.15)), lancer.at(10)])
        key = fp.keys_of(rig, clip.keys)[0]
        for side in ('Right', 'Left'):
            chosen = fp.grips(rig, clip, side)
            self.assertEqual([tick for tick, _, _ in chosen], [0, 10])
            for _, (strain, twist, slant, pole, _), others in chosen:
                self.assertLess(strain, 0.96)
                self.assertTrue(others)
                fields = (dict(twist=twist, slant=slant, elbow=pole) if side == 'Right' else
                          dict(twist_l=twist, slant_l=slant, elbow_l=pole))
                pose, _ = fp.solve(rig, dict(key, **fields))
                self.assertAlmostEqual(strain, fp.strain(fp.arm(pose, side)), places=6)
                elbow = fp.sub(pose.pos[side + 'LowerArm'], pose.pos['Chest'])
                self.assertLess(pose.pos[side + 'LowerArm'][1], pose.pos[side + 'UpperArm'][1])
                self.assertGreater(math.hypot(elbow[0], elbow[2]), 0.1)
            # Neither key pulls the other away: both are the same key.
            self.assertEqual(chosen[0][1][:3], chosen[1][1][:3])
        pose, _ = fp.solve(rig, key)
        self.assertGreater(fp.strain(fp.arm(pose, 'Right')), 1.5)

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

    def test_a_hand_takes_the_ticks_its_grasp_asks_to_let_go_and_to_take_hold(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        free = dict(hold=None, reach=(0.36, 1.0, 0.16))
        for grasp, quickest in ((0, 0.4), (4, 0.2)):
            keys = fp.keys_of(rig, [lancer.at(0, lancer.STANCE, grasp=grasp), lancer.at(12, **free),
                                    lancer.at(24, lancer.STANCE, grasp=grasp)])
            places = [fp.solve(rig, fp.at_tick(keys, tick))[0].pos['LeftHand'] for tick in range(25)]
            steps = [fp.length(fp.sub(b, a)) for a, b in zip(places, places[1:])]
            if grasp:
                self.assertLess(max(steps), quickest)
                # In and out: slower as it leaves and as it arrives.
                self.assertLess(max(steps[0], steps[3]), min(steps[1:3]))
                self.assertLess(max(steps[20], steps[23]), min(steps[21:23]))
            else:
                self.assertGreater(max(steps), quickest)
            for a, b in ((0, 24), (6, 12)):
                self.assertLess(fp.length(fp.sub(places[a], places[b])), 1e-6)

    def test_a_grasp_longer_than_the_way_it_fills_is_an_error(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        free = dict(hold=None, reach=(0.36, 1.0, 0.16))
        for keys in ([lancer.at(0, lancer.STANCE), lancer.at(4, grasp=5, **free)],
                     [lancer.at(0, lancer.STANCE), lancer.at(10, **free), lancer.at(14, lancer.STANCE, grasp=5)]):
            with self.assertRaisesRegex(ValueError, 'a grasp of 5 ticks has 4'):
                fp.keys_of(rig, keys)
            keys[-1]['grasp'] = 4
            fp.keys_of(rig, keys)
        # A hand that stays as it is takes no ticks, whatever the grasp says.
        fp.keys_of(rig, [lancer.at(0, lancer.STANCE, grasp=10), lancer.at(4), lancer.at(6)])

    def test_a_key_off_the_path_leads_the_pose_alone(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        grip = (-0.3, 1.2, 0.3)
        for path in (True, False):
            clip = fp.Clip('test', '', 20, [lancer.at(0, lancer.STANCE), lancer.at(10, grip=grip, path=path), lancer.at(20)])
            samples = fp.sample(rig, clip)
            self.assertEqual(dict((tick, key) for tick, key, _, _ in samples)[10]['grip'], grip)
            self.assertEqual('(at: 10,' in fp.motion(clip, samples, ('spear', 1.25)).split('paths')[1], path)


if __name__ == '__main__':
    unittest.main()
