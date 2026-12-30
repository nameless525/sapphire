"""The generated figures' clips: what's committed is what the posing makes, and a hand lets go of the
weapon as a blend starts."""
import functools
import importlib
import json
import math
import re
import unittest
from pathlib import Path
from types import SimpleNamespace

import figure_pose as fp
from pose import QI, angle_between, length, norm, qaxis, slerp, turn

# Every figure `tools/figures/` specifies that is posed here, by its posing module, which shares its
# name. A figure with no module has no clips made here: the hero rides the heroine's, and its own two
# key poses are written by hand.
POSED = sorted(spec.name.removesuffix('.figure.ron') for spec in (fp.REPO / 'tools/figures').glob('*.figure.ron')
               if (fp.REPO / 'tools/motion' / spec.name.replace('.figure.ron', '.py')).exists())
FIGURES = [(importlib.import_module(name), name) for name in POSED]
# How far a hand or foot may fall short of its target: a first draft's, read against the figures'
# reach (the Lancer's arm is 0.47 m, the boss's 1.06 m).
MAX_MISS = 0.06
# Where a clip takes an arm past what a person's does (`figure_pose.past`), by figure, clip and side: the first
# and last tick of each stretch, and by how many degrees at most. The weapon's path asks it there: the spear's grip
# passes within a hand of the shoulder. No stance is ever past, and none of the colossus's arms is.
PAST = {
    'lancer': {
        ('thrust', 'Right'): ((18, 18, 3.5),),
        ('vault', 'Right'): ((1, 6, 6.0), (11, 11, 1.0), (29, 29, 2.5), (32, 33, 4.0)),
        ('backstep', 'Right'): ((21, 24, 1.5),),
        ('stagger_heavy', 'Right'): ((20, 22, 2.5),),
        ('knockdown', 'Right'): ((18, 18, 1.5), (20, 21, 8.5)),
    },
    'knell_colossus': {},
}
# How far an arm may go in one tick (`figure_pose.haste`), by figure: its elbow in metres, its forearm's turn and
# its wrist's bend in degrees.
FAST = {'lancer': (0.17, 22, 22), 'knell_colossus': (0.26, 22, 22)}
# The arms that go faster, by figure, clip and side, each with its own most.
FASTER = {
    'lancer': {
        ('thrust', 'Right'): (0.24, 22, 28),
        ('sweep', 'Right'): (0.17, 22, 27),
        ('vault', 'Right'): (0.35, 24, 50),
        ('knockdown', 'Right'): (0.17, 35, 22),
        ('knockdown', 'Left'): (0.23, 22, 22),
    },
    'knell_colossus': {
        ('slam', 'Right'): (0.36, 22, 27),
        ('slam', 'Left'): (0.37, 27, 24),
        ('sweep', 'Right'): (0.37, 30, 24),
        ('sweep', 'Left'): (0.37, 38, 22),
        ('slam_double', 'Right'): (0.4, 24, 33),
        ('slam_double', 'Left'): (0.38, 32, 22),
        ('leap', 'Right'): (0.61, 47, 29),
        ('leap', 'Left'): (0.61, 24, 24),
        ('phase_shift', 'Right'): (0.26, 22, 25),
        ('phase_shift', 'Left'): (0.4, 22, 22),
    },
}
# The trunk an arm stays out of, by figure, as `figure_pose.depth` has a body, and by how much a clip's arm is in it,
# in metres: a trunk is flatter than its ellipse, so an arm laid along it counts as a little in. The vault's
# elbow does go through the Lancer's side, up to 7 cm on ticks 33 to 35: the spear's path has its grip at the breast.
BODY = {'lancer': ((0.15, 0.11, -0.27, 0.17),),
        'knell_colossus': ((0.5, 0.42, -0.1, 0.45), (0.4, 0.31, -0.9, -0.1))}
INSIDE = {
    'lancer': {('vault', 'Right'): 0.07},
    'knell_colossus': {
        ('sweep', 'Left'): 0.08,
        ('leap', 'Left'): 0.07,
        ('phase_shift', 'Right'): 0.035,
        ('phase_shift', 'Left'): 0.085,
    },
}
OUTSIDE = 0.015
# Where a clip still takes a shoulder or an ankle past the furthest that a clip may (`figure_pose.wrenched`), by figure
# and clip: by how many degrees at its worst. A clip that isn't here takes none: nothing is added to this, no figure
# grows, and a clip put right leaves it. The Lancer's `thrust`, `sweep` and `vault`, and the colossus's `slam`, `sweep`,
# `stomp`, `charge`, `slam_double`, `leap` and `phase_shift` are attacks. Their weapon stays on its path while they are
# mended: the path is the moves document's, and a recorded fight reads it.
WRENCHED = {
    'lancer': {
        'thrust': {('Right', 'shoulder'): 38.8, ('Left', 'shoulder'): 12.6},
        'sweep': {('Left', 'shoulder'): 43.9},
        'vault': {('Right', 'shoulder'): 74.3, ('Left', 'shoulder'): 2.0, ('Right', 'ankle'): 13.4},
        'recover': {('Right', 'ankle'): 11.1},
        'death': {('Right', 'shoulder'): 2.1, ('Left', 'shoulder'): 52.3, ('Right', 'ankle'): 14.8},
    },
    'knell_colossus': {
        'turn_left': {('Right', 'ankle'): 0.7},
        'turn_right': {('Right', 'ankle'): 0.7},
        'slam': {('Left', 'shoulder'): 9.6, ('Right', 'ankle'): 2.4},
        'sweep': {('Left', 'shoulder'): 2.5},
        'stomp': {('Right', 'ankle'): 4.5},
        'charge': {('Right', 'ankle'): 46.3, ('Left', 'ankle'): 36.7},
        'slam_double': {('Left', 'shoulder'): 10.5, ('Right', 'ankle'): 3.0},
        'leap': {('Left', 'shoulder'): 17.4, ('Right', 'ankle'): 8.8},
        'phase_shift': {('Left', 'shoulder'): 16.2, ('Right', 'ankle'): 13.6},
    },
}
# The clips that follow each other, by figure: the first one's last pose is the second one's first.
JOINS = {
    'lancer': (('knockdown', 'recover'), ('stagger_light', 'stagger_light'), ('stagger_light', 'stagger_heavy'),
               ('stagger_light', 'knockdown'), ('stagger_light', 'death')),
    'knell_colossus': (('awaken', 'guard'), ('guard', 'guard'), ('guard', 'stagger'), ('guard', 'break'),
                       ('guard', 'death')),
}
# The clips whose weapon's path hits, or falls with the blow, by figure: the path's name, how far along the
# weapon it runs, how far a frame between two ticks may draw the grip and the aim from it, and how far along the
# weapon its tip is.
STRUCK = {
    'lancer': (('thrust', 'sweep', 'vault'), ('spear', 1.25), 0.05, 15, 1.49),
    'knell_colossus': (('slam', 'sweep', 'slam_double', 'leap'), ('staff', 1.85), 0.07, 13, 2.18),
}
# How far a frame between two ticks of a blow may draw the weapon's tip from the way the tip goes, in metres.
TIP_OFF = 0.05


def struck():
    for name, rest in STRUCK.items():
        module = importlib.import_module(name)
        yield (name, module, fp.Rig(fp.REPO / 'content/combat' / name / f'{name}.glb'), *rest)


@functools.cache
def every_pose():
    """Every figure's clips, each with its poses a tick apart."""
    found = []
    for module, name in FIGURES:
        rig = fp.Rig(fp.REPO / 'content/combat' / name / f'{name}.glb')
        for clip in module.CLIPS:
            keys = fp.keys_of(rig, clip.keys, clip.name)
            found.append((name, clip, [fp.solve(rig, fp.at_tick(keys, tick))[0] for tick in range(clip.ticks + 1)]))
    return found


def wrenched_as_listed(test, where, poses, listed):
    """Fails unless `poses` take a shoulder or an ankle past what a clip may just where `listed` has it, by as much.
    Half a degree more or less is a change, and so is one that's no longer past by that."""
    joints = [(side, joint) for side in ('Right', 'Left') for joint in ('shoulder', 'ankle')]
    test.assertLessEqual(set(listed), set(joints), where)
    for side, joint in joints:
        seen = [fp.wrenched(pose, side)[joint] for pose in poses]
        worst = max(range(len(seen)), key=lambda tick: seen[tick])
        at, most = f'{where} tick {worst}, {side} {joint}', listed.get((side, joint))
        if most is None:
            test.assertLess(seen[worst], 0.5, at)
        else:
            test.assertGreater(seen[worst], 0.5, f'{at} is put right, and still listed')
            # The list has tenths.
            test.assertAlmostEqual(seen[worst], most, delta=0.45, msg=at)


def parted(a, b):
    """How far apart two poses of a figure are: the furthest of its joints in metres, and in degrees."""
    turned = max(2 * math.acos(min(1.0, abs(sum(p * q for p, q in zip(a.rot[bone], b.rot[bone]))))) for bone in a.rot)
    return max(math.dist(a.pos[bone], b.pos[bone]) for bone in a.pos), math.degrees(turned)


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

    def test_no_arm_bends_past_a_persons_but_where_the_weapon_asks_it(self):
        for name, clip, poses in every_pose():
            for side in ('Right', 'Left'):
                listed, worst = PAST[name].get((clip.name, side), ()), {}
                for tick, pose in enumerate(poses):
                    where = f'{name} {clip.name} tick {tick}, {side}'
                    stretch = next((at for at in listed if at[0] <= tick <= at[1]), None)
                    past = fp.past(fp.arm(pose, side))
                    self.assertLess(past, stretch[2] if stretch else 0.5, where)
                    if stretch:
                        worst[stretch] = max(past, worst.get(stretch, -90))
                    if clip.name == 'guard':
                        self.assertLess(pose.pos[side + 'LowerArm'][1], pose.pos[side + 'UpperArm'][1], where)
                for stretch in listed:
                    self.assertGreater(stretch[0], 0, 'a clip starts from a stance or a pose that is held')
                    self.assertGreater(worst[stretch], stretch[2] - 1.0, f'{clip.name} {side} {stretch}')

    def test_no_arm_goes_faster_than_it_says(self):
        for name, clip, poses in every_pose():
            for side in ('Right', 'Left'):
                steps = [fp.haste(a, b, side) for a, b in zip(poses, poses[1:])]
                for most, usual, seen in zip(FASTER[name].get((clip.name, side), FAST[name]), FAST[name], zip(*steps)):
                    fastest = max(range(len(seen)), key=lambda tick: seen[tick])
                    where = f'{name} {clip.name}, {side}, from tick {fastest}'
                    self.assertLess(seen[fastest], most, where)
                    if most != usual:
                        self.assertGreater(seen[fastest], most * 0.9, where)

    def test_no_arm_goes_through_the_body(self):
        for name, clip, poses in every_pose():
            for side in ('Right', 'Left'):
                deep = [fp.depth(pose, side, BODY[name]) for pose in poses]
                worst = max(range(len(deep)), key=lambda tick: deep[tick])
                listed = INSIDE[name].get((clip.name, side))
                self.assertLess(deep[worst], listed or OUTSIDE, f'{name} {clip.name} tick {worst}, {side}')
                if listed:
                    self.assertGreater(deep[worst], listed - 0.01, f'{name} {clip.name}, {side}')

    def test_no_shoulder_or_ankle_goes_past_what_a_clip_may_but_the_listed(self):
        for name, clip, poses in every_pose():
            wrenched_as_listed(self, f'{name} {clip.name}', poses, WRENCHED[name].get(clip.name, {}))

    def test_a_clip_starts_where_the_one_before_it_ends(self):
        ends = {(name, clip.name): (poses[0], poses[-1]) for name, clip, poses in every_pose()}
        for name, pairs in JOINS.items():
            for before, after in pairs:
                place, turned = parted(ends[name, before][1], ends[name, after][0])
                self.assertLess(place, 0.001, f'{name}, {before} to {after}')
                self.assertLess(turned, 0.2, f'{name}, {before} to {after}')

    def test_a_joint_is_read_from_the_middle_of_where_it_goes(self):
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        for side, out in (('Left', 1), ('Right', -1)):
            pose = fp.Pose(rig)
            pose.fk()
            # Straight out, its middle is 15 degrees forward of it, about the upright; a foot stands square to its shin.
            swing = fp.shoulder(pose, side)
            self.assertAlmostEqual(math.hypot(*swing[:2]), 15, delta=0.01)
            self.assertAlmostEqual(swing[2], 0, delta=0.01)
            for got in fp.ankle(pose, side):
                self.assertAlmostEqual(got, 0, delta=0.01)
            self.assertEqual(fp.wrenched(pose, side), {'shoulder': 0, 'ankle': 0})
            # Its toes down is more than 0, and 80 is 5 past what a clip may; up, 50 is.
            for pitch, past in ((80, 5), (74, 0), (-50, 5), (-44, 0)):
                pose.set_world(side + 'Foot', turn(pitch, 0, 0))
                self.assertAlmostEqual(fp.ankle(pose, side)[0], pitch, delta=0.01)
                self.assertAlmostEqual(fp.wrenched(pose, side)['ankle'], past, delta=0.01)
            # A forearm that points up by 120 is 5 past, and down by 100.
            pose = fp.Pose(rig)
            pose.fk()
            along = rig.rest[side + 'LowerArm'][0] - rig.rest[side + 'UpperArm'][0]
            for up, past in ((120, 5), (110, 0), (-100, 5), (-90, 0)):
                pose.set_world(side + 'UpperArm', turn(-up, 0, 0))
                self.assertGreater(along * out, 0)
                self.assertAlmostEqual(fp.wrenched(pose, side)['shoulder'], past, delta=0.01)

    def test_a_shoulder_and_an_ankle_are_as_far_past_as_the_cook_has_them(self):
        # `the_scripts_read_a_shoulder_and_an_ankle_as_the_cook_does` in physique/limits.rs holds the cook to the table.
        table = json.loads(Path(__file__).with_name('joint_limits.json').read_text(encoding='utf-8'))
        rig = SimpleNamespace(rest={joint: tuple(at) for joint, at in table['rest'].items()})
        for row in table['poses']:
            joint, about = row['joint'], row['turn']
            side = 'Left' if joint.startswith('Left') else 'Right'
            rot = dict.fromkeys(('Chest', side + 'UpperArm', side + 'LowerLeg', side + 'Foot'), QI)
            rot[joint] = qaxis(norm(about), length(about))
            got = fp.wrenched(SimpleNamespace(rig=rig, rot=rot), side)
            past = {'shoulder': 0, 'ankle': 0, 'shoulder' if joint.endswith('Arm') else 'ankle': row['past']}
            for part, want in past.items():
                self.assertAlmostEqual(got[part], want, delta=0.01, msg=f"{joint}, {row['what']}: its {part}")

    def test_a_foot_is_carried_over_the_way_to_its_key(self):
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        ahead = dict(tick=10, ease='Linear', right_foot=(-0.1, 0.4, 0.0, 0.0, 0.0))
        lifts = {}
        for name, key in (('straight', ahead), ('carried', dict(ahead, carried=(0.0, 0.1)))):
            keys = fp.keys_of(rig, [dict(tick=0), key, dict(tick=20, right_foot=(-0.1, 0.8, 0.0, 0.0, 0.0))])
            lifts[name] = [fp.at_tick(keys, tick)['right_foot'][2] for tick in (0, 5, 10, 15)]
            self.assertEqual(fp.at_tick(keys, 5)['left_foot'][2], 0)
        self.assertEqual(lifts['straight'], [0, 0, 0, 0])
        # Only the way to the key that says so.
        for got, want in zip(lifts['carried'], (0, 0.1, 0, 0)):
            self.assertAlmostEqual(got, want)
        # A key with a share would cut that way in two, and carry the foot over each.
        with self.assertRaisesRegex(ValueError, 'hop: .* at tick 5, where the feet are carried to tick 10'):
            fp.keys_of(rig, [dict(tick=0), dict(tick=5, share=0.5), dict(ahead, carried=(0.0, 0.1))], 'hop')
        for wrong in (0.1, (0.1,), (0.0, 0.1, 0.0), (0.0, -0.1), (math.nan, 0.0), (0.0, math.inf), (None, 0.0)):
            with self.assertRaisesRegex(ValueError, "hop: carried .* at tick 10 isn't two heights of 0 or more"):
                fp.keys_of(rig, [dict(tick=0), dict(ahead, carried=wrong)], 'hop')
        with self.assertRaisesRegex(ValueError, 'hop: the first key has no way to it'):
            fp.keys_of(rig, [dict(tick=0, carried=(0.0, 0.1)), ahead], 'hop')

    def test_what_is_listed_is_a_clips(self):
        clips = {name: {clip.name for clip in module.CLIPS} for module, name in FIGURES}
        for name, made in clips.items():
            folder = fp.REPO / 'content/combat' / name
            self.assertEqual({path.name.removesuffix('.keypose.ron') for path in folder.glob('*.keypose.ron')}, made)
        for lists in (PAST, FASTER, INSIDE):
            for name, arms in lists.items():
                self.assertLessEqual({clip for clip, _ in arms}, clips[name])
        for name, listed in WRENCHED.items():
            self.assertLessEqual(set(listed), clips[name])

    def test_a_key_with_a_share_moves_only_the_body_and_the_hands(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        ends = [dict(lancer.STANCE, tick=0),
                dict(lancer.STANCE, tick=8, ease='In', grip=(0.0, 1.2, 0.4), pelvis=(8.0, 0.0, 0.0), root=(0.0, 1.0))]
        plain, shared = fp.keys_of(rig, ends), fp.keys_of(rig, [ends[0], dict(tick=4, share=0.75, slant=10.0), ends[1]])
        was, now = fp.at_tick(plain, 4), fp.at_tick(shared, 4)
        self.assertEqual(now['slant'], 10.0)
        for field in fp.DEFAULTS:
            if field in fp.BODY:
                self.assertEqual(now[field], fp.lerp(plain[0][field], plain[1][field], 0.75), field)
            elif field not in ('slant', 'ease'):
                self.assertEqual(now[field], was[field], field)
        # What it says is its own: the key after it holds the weapon as it did.
        self.assertEqual({**shared[2], 'ease': ''}, {**plain[1], 'ease': ''})
        with self.assertRaisesRegex(ValueError, "swing: a key with a share at tick 4 isn't between two"):
            fp.keys_of(rig, [ends[0], dict(tick=4, share=0.5)], 'swing')
        for share in (3.0, -1.0):
            with self.assertRaisesRegex(ValueError, rf'swing: share {share} at tick 4 outside 0\.\.1'):
                fp.keys_of(rig, [ends[0], dict(tick=4, share=share), ends[1]], 'swing')
        with self.assertRaisesRegex(ValueError, 'swing: two keys with a share at tick 4'):
            fp.keys_of(rig, [ends[0], dict(tick=4, share=0.5), dict(tick=4, share=0.6), ends[1]], 'swing')
        with self.assertRaisesRegex(ValueError, r"swing: key 1: \['hips'\]"):
            fp.keys_of(rig, [ends[0], dict(tick=4, share=0.5, hips=(0.0, 1.0, 0.0)), ends[1]], 'swing')

    def test_a_key_with_a_share_stays_out_of_a_hands_grasp(self):
        import lancer
        rig = fp.Rig(fp.REPO / 'content/combat/lancer/lancer.glb')
        # The first key's grasp is another: each span goes by the key at its end.
        keys = [lancer.at(0, lancer.STANCE, grasp=0), lancer.at(12, hold=None, reach=(0.36, 1.0, 0.16), grasp=4),
                lancer.at(24, lancer.STANCE, grasp=4)]
        plain = fp.keys_of(rig, keys)
        for tick in range(1, 24):
            if tick == 12:
                continue
            both = [*keys, dict(tick=tick, share=0.5)]
            if tick < 4 or tick > 20:
                with self.assertRaisesRegex(ValueError, f"swing: a key with a share at tick {tick}, where the left"):
                    fp.keys_of(rig, both, 'swing')
            else:
                # It lets go and takes hold over the ticks it did.
                split = fp.keys_of(rig, both)
                for at in range(25):
                    was, now = fp.at_tick(plain, at), fp.at_tick(split, at)
                    self.assertEqual(now.get('leaves'), was.get('leaves'), (tick, at))

    def test_a_stance_is_well_within_what_a_persons_arm_does(self):
        import knell_colossus
        import lancer
        for name, stances in (('lancer', (lancer.STANCE,)),
                              ('knell_colossus', (knell_colossus.GUARD, knell_colossus.KNEELING))):
            rig = fp.Rig(fp.REPO / 'content/combat' / name / f'{name}.glb')
            for stance in stances:
                key = fp.keys_of(rig, [dict(stance, tick=0)])[0]
                pose, _ = fp.solve(rig, key)
                for side in ('Right', *(('Left',) if key['hold'] is not None else ())):
                    self.assertLess(fp.past(fp.arm(pose, side)), -2, f'{name} {side}')

    def test_a_free_arms_elbow_waits_for_its_hand(self):
        import knell_colossus
        rig = fp.Rig(fp.REPO / 'content/combat/knell_colossus/knell_colossus.glb')
        free = dict(knell_colossus.GUARD, tick=0)
        held = dict(reach=None, hold=0.5, elbow_l=(-0.1, -0.57, 0.82), grasp=10)
        for keys, hangs, goes in (([free, dict(held, tick=40)], range(31), range(30, 41)),
                                  ([dict(free, **held), dict(free, tick=40)], range(10, 41), range(10, -1, -1))):
            keys = fp.keys_of(rig, keys)
            ways = [fp.norm(fp.at_tick(keys, tick)['elbow_l']) for tick in range(41)]
            for tick in hangs:
                self.assertLess(angle_between(ways[tick], fp.norm(free['elbow_l'])), 1e-3, tick)
            # Then it turns with the hand, all the way and never back.
            left = [angle_between(ways[tick], fp.norm(held['elbow_l'])) for tick in goes]
            self.assertEqual(left, sorted(left, reverse=True))
            self.assertLess(left[-1], 1e-3)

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
                # A hand that lies straight across the shaft may not get there, where a turned one does.
                gets = lambda at: fp.length(fp.sub(at[2].slot('Right')[0], at[1]['grip'])) < 1e-4
                self.assertTrue(all(map(gets, turned)), clip.name)
                pairs = [(a, b) for a, b in zip(turned, fp.sample(rig, rolled)) if gets(b)]
                self.assertGreater(len(pairs), len(turned) / 2, clip.name)
                self.assertTrue(fp.same_pose(fp.motion(clip, [a for a, _ in pairs], path),
                                             fp.motion(rolled, [b for _, b in pairs], path)), clip.name)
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

    def attacks_draw_near(self, name, module, rig, clips, weapon, off, aside, tip):
        moves = (fp.REPO / 'content/combat' / name / f'{name}.moves.ron').read_text()
        hit = re.compile(r'from: (\d+),\s*to: (\d+),\s*path: "%s"' % weapon[0])
        for clip in module.CLIPS:
            if clip.name not in clips:
                continue
            move = re.split(r'\n {16}name: "', moves.split(f'\n                name: "{clip.name}",')[1])[0]
            spans = [(int(start), int(end)) for start, end in hit.findall(move)]
            self.assertTrue(spans or clip.name == 'leap', clip.name)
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
                if any(start <= tick < end for start, end in spans):
                    # An ease shifts where on its way the tip is at a time, which nobody sees: hold it to the way.
                    way = (fp.at_tick(keys, tick + part / 40) for part in range(41))
                    drawn = fp.add(place, fp.mul(aim, tip))
                    way = (fp.add(at['grip'], fp.mul(fp.norm(at['aim']), tip)) for at in way)
                    near = min(fp.length(fp.sub(drawn, at)) for at in way)
                    self.assertLess(near, TIP_OFF, where)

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
        for tick, keys in ((4, [lancer.at(0, lancer.STANCE), lancer.at(4, grasp=5, **free)]),
                           (14, [lancer.at(0, lancer.STANCE), lancer.at(10, **free),
                                 lancer.at(14, lancer.STANCE, grasp=5)])):
            clip = fp.Clip('test', '', 14, keys)
            with self.assertRaisesRegex(ValueError, rf'test: grasp 5 at tick {tick} outside 0\.\.4'):
                fp.sample(rig, clip)
            keys[-1]['grasp'] = 4
            fp.sample(rig, clip)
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
