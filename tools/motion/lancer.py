"""Pose the Lancer's clips (M3 C2). Run with --write to update its key-pose documents.

First drafts nobody has judged. Its locomotion and guard are KayKit's, retargeted by the pack's
sidecars; these are its attacks, its hop back and its reactions. Each attack's wind-up, active and
recovery are the move's frame data to come (part 2's `lancer.moves.ron`), so a clip's length is the
move's: thrust 16 + 5 + 20, sweep 22 + 8 + 26, vault 30 + 6 + 34 ticks.

The spear is skinned to `handslot.r`: `grip` puts that slot, `aim` points the spear from it toward the
tip (1.49 m out, 2.39 m from the butt), and `hold` puts the left hand on the shaft that far ahead of the right.
"""
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, str(Path(__file__).resolve().parent))

from figure_pose import Clip, main  # noqa: E402
from pose import norm  # noqa: E402

RIG_ID = '41e229ad-28a3-41f9-aeb8-ba214e06be6a'

# The stance every attack starts and ends in: the left foot forward, the body turned to the right
# behind the spear, its point low toward the foe, the left hand forward on the shaft.
STANCE = dict(
    hips=(0.0, -0.06, 0.0),
    pelvis=(0.0, -22.0, 0.0), spine=(4.0, -4.0, 0.0), chest=(6.0, -8.0, 0.0), head=(-6.0, 32.0, 0.0),
    left_foot=(0.1, 0.17, 0.0, -10.0, 0.0), right_foot=(-0.15, -0.15, 0.0, -45.0, 0.0),
    knees=(0.1, 0.15),
    grip=(-0.08, 0.95, 0.06), aim=norm((0.02, -0.14, 1.0)), roll=(0.0, 1.0, 0.0),
    twist=138.0, slant=40.0, elbow=(-0.62, -0.21, -0.75),
    hold=0.41, twist_l=220.0, slant_l=70.0, elbow_l=(-0.37, -0.92, 0.12),
    grasp=4,
)


def at(tick, *bases, **fields):
    key = {}
    for base in bases:
        key.update(base)
    key.update(fields)
    key['tick'] = tick
    return key


def thrust():
    return Clip('thrust', 'A quick thrust: the spear drawn back, a step in on the left foot and a straight stab.', 41, [
        at(0, STANCE),
        at(12, ease='Out', hips=(-0.07, -0.06, -0.12), pelvis=(7.3, -7.2, 3.8), chest=(-2.2, -1.9, 3.8),
           head=(-5.1, 8.0, -5.3), grip=(-0.12, 1.01, -0.12), aim=norm((0.04, -0.06, 1.0)), hold=0.48, slant=70.0,
           twist=136.0, elbow=(-0.95, 0.26, 0.19), twist_l=207.0, elbow_l=(-0.33, -0.64, 0.69)),
        at(16, grip=(-0.17, 0.99, -0.22), hold=0.56, slant=-9.0, twist=166.0, elbow=(-0.96, 0.13, 0.25),
           twist_l=213.0, elbow_l=(-0.43, -0.72, 0.54)),
        at(17, share=0.14, slant=39.0, twist=182.0, elbow=(-0.93, -0.19, -0.32), twist_l=207.0,
           elbow_l=(0.01, -0.85, -0.53)),
        at(18, share=0.56, slant=49.0, twist=180.0, elbow=(-0.79, -0.46, -0.4), twist_l=203.0,
           elbow_l=(-0.08, -0.76, -0.64)),
        at(19, ease='Linear', dense=4, root=(0.0, 0.22), left_foot=(0.1, 0.55, 0.0, -10.0, 0.0),
           right_foot=(-0.15, -0.04, 0.0, -45.0, 0.0), hips=(0.0, -0.13, 0.09), pelvis=(0.0, 3.4, 0.0),
           spine=(8.0, 0.0, 0.0), chest=(8.0, 2.0, 0.0), head=(-8.0, -1.4, 0.0), grip=(-0.05, 1.0, 0.32),
           aim=norm((0.0, -0.04, 1.0)), hold=0.28, slant=67.0, twist=175.0, elbow=(0.38, -0.82, 0.43),
           twist_l=198.0, elbow_l=(-0.56, -0.5, 0.66)),
        at(21, grip=(-0.04, 1.0, 0.35), slant=70.0, twist=174.0, elbow=(0.55, -0.58, 0.61), twist_l=194.0,
           elbow_l=(-0.5, -0.28, 0.82)),
        at(30, root=(0.0, 0.3), right_foot=(-0.15, 0.1, 0.0, -45.0, 0.0), hips=(0.0, -0.08, 0.04),
           pelvis=(0.0, -18.0, 0.0), spine=(4.0, -4.0, 0.0), chest=(6.0, -6.0, 0.0), head=(-6.0, 28.0, 0.0),
           grip=(-0.1, 0.94, 0.12), aim=norm((0.02, -0.12, 1.0)), hold=0.31, slant=43.0, twist=120.0,
           elbow=(-0.12, -0.95, 0.28), twist_l=224.0, elbow_l=(-0.27, -0.96, 0.03)),
        at(41, STANCE, root=(0.0, 0.3), left_foot=(0.1, 0.47, 0.0, -10.0, 0.0),
           right_foot=(-0.15, 0.15, 0.0, -45.0, 0.0)),
    ], step=1)


def sweep():
    return Clip('sweep', 'A low sweep: wound to the right, the spear swung flat round the front at the knees, and back.', 56, [
        at(0, STANCE),
        at(14, ease='Out', hips=(0.0, -0.12, 0.0), pelvis=(0.0, -42.0, 0.0), spine=(6.0, -10.0, 0.0),
           chest=(6.0, -20.0, 0.0), head=(-6.0, 60.0, 0.0), left_foot=(0.18, 0.16, 0.0, 0.0, 0.0),
           right_foot=(-0.22, -0.12, 0.0, -50.0, 0.0), grip=(-0.28, 0.88, -0.1), aim=norm((-0.9, -0.18, -0.4)),
           hold=None, reach=(0.36, 1.0, 0.16), grasp=6, elbow_l=(0.6, -0.8, 0.0), slant=69.0, twist=113.0,
           elbow=(0.82, -0.19, -0.55)),
        at(22, grip=(-0.3, 0.87, -0.12), aim=norm((-0.88, -0.22, -0.48)), dense=2, slant=70.0, twist=121.0,
           elbow=(0.65, -0.64, -0.42)),
        at(24, ease='In', dense=8, pelvis=(0.0, -24.0, 0.0), chest=(6.0, -10.0, 0.0), head=(-6.0, 34.0, 0.0),
           grip=(-0.24, 0.84, 0.12), aim=norm((-0.7, -0.26, 0.66)), slant=67.0, twist=155.0,
           elbow=(0.23, -0.7, -0.68)),
        at(26, pelvis=(0.0, -4.0, 0.0), chest=(6.0, 4.0, 0.0), head=(-6.0, 4.0, 0.0), grip=(-0.08, 0.82, 0.24),
           aim=norm((-0.05, -0.28, 1.0)), twist=140.0, elbow=(-0.55, -0.5, -0.67)),
        at(28, pelvis=(0.0, 16.0, 0.0), chest=(6.0, 16.0, 0.0), head=(-6.0, -24.0, 0.0), grip=(0.06, 0.83, 0.2),
           aim=norm((0.62, -0.26, 0.74)), slant=70.0, twist=114.0, elbow=(-0.91, 0.39, -0.11)),
        at(30, ease='Out', pelvis=(0.0, 28.0, 0.0), chest=(6.0, 24.0, 0.0), head=(-6.0, -40.0, 0.0),
           grip=(0.12, 0.85, 0.12), aim=norm((0.96, -0.22, 0.2)), reach=(0.4, 0.95, -0.1), slant=50.0,
           twist=130.0, elbow=(-0.84, -0.31, 0.44)),
        at(40, pelvis=(0.0, 10.0, 0.0), chest=(6.0, 8.0, 0.0), head=(-6.0, -10.0, 0.0), grip=(0.0, 0.88, 0.14),
           aim=norm((0.5, -0.2, 0.84)), reach=(0.06, 0.92, 0.3), slant=41.0, twist=136.0,
           elbow=(-0.93, -0.27, -0.27)),
        at(48, STANCE),
        at(56, STANCE),
    ], step=1)


def vault():
    leap = 3.4
    return Clip('vault', 'A leaping stab: a crouch with the spear drawn high, a long jump in, and the point driven down on landing.', 70, [
        at(0, STANCE),
        at(18, ease='Out', hips=(0.0, -0.17, -0.06), pelvis=(10.0, -20.0, 0.0), spine=(10.0, -6.0, 0.0),
           chest=(8.0, -8.0, 0.0), head=(-14.0, 30.0, 0.0), grip=(-0.16, 1.12, -0.16), aim=norm((0.0, 0.25, 1.0)),
           hold=0.65, twist_l=184.0, elbow_l=(0.43, -0.79, -0.44), slant=70.0, twist=294.0,
           elbow=(-0.34, -0.09, -0.94)),
        at(24, ease='In', hips=(0.0, -0.2, -0.04), slant_l=61.0, twist_l=191.0, elbow_l=(-0.38, -0.62, 0.68),
           slant=39.0, twist=324.0, elbow=(-0.31, -0.81, -0.49)),
        at(27, root=(0.0, 0.5), hips=(0.0, 0.02, 0.06), right_foot=(-0.15, 0.2, 0.12, -30.0, 30.0),
           left_foot=(0.1, 0.5, 0.06, -10.0, 20.0), grip=(-0.12, 1.24, 0.0), aim=norm((0.0, 0.1, 1.0)),
           slant_l=70.0, twist_l=177.0, elbow_l=(-0.41, -0.89, 0.19), slant=70.0, twist=295.0,
           elbow=(-0.75, -0.55, 0.37)),
        at(28, share=0.26, slant_l=70.0, twist_l=180.4, elbow_l=(-0.27, -0.96, -0.08), slant=55.0, twist=283.0,
           elbow=(-0.58, -0.74, -0.34)),
        at(29, share=0.74, slant_l=70.0, twist_l=186.6, elbow_l=(0.16, -0.74, -0.66), twist=312.0,
           elbow=(-0.18, -0.58, -0.8)),
        at(30, dense=6, root=(0.0, 1.7), hips=(0.0, 0.06, 0.0), left_foot=(0.1, 1.86, 0.32, -10.0, 0.0),
           right_foot=(-0.15, 1.5, 0.3, -30.0, 0.0), pelvis=(-6.0, -12.0, 0.0), chest=(-4.0, -6.0, 0.0),
           head=(-4.0, 20.0, 0.0), grip=(-0.08, 1.36, 0.1), aim=norm((0.0, -0.4, 1.0)), hold=0.38, twist_l=190.0,
           elbow_l=(0.32, -0.51, -0.8), twist=313.0, elbow=(-0.32, -0.59, -0.74)),
        at(34, ease='In', root=(0.0, leap), hips=(0.0, -0.18, 0.14), pelvis=(14.0, -14.0, 0.0),
           spine=(12.0, 0.0, 0.0), chest=(10.0, 0.0, 0.0), head=(-18.0, 16.0, 0.0),
           left_foot=(0.12, leap + 0.24, 0.0, -10.0, 0.0), right_foot=(-0.16, leap - 0.2, 0.0, -40.0, 0.0),
           grip=(-0.06, 0.8, 0.36), aim=norm((0.0, -0.8, 0.6)), hold=0.29, twist_l=213.0,
           elbow_l=(0.19, -0.25, -0.95), twist=187.0, elbow=(-0.66, 0.67, -0.36)),
        at(36, grip=(-0.06, 0.77, 0.38), hold=0.28, twist_l=210.0, elbow_l=(0.19, 0.34, -0.92), slant=67.0,
           twist=173.0, elbow=(-0.27, -0.38, -0.88)),
        at(52, hips=(0.0, -0.1, 0.04), pelvis=(4.0, -20.0, 0.0), spine=(6.0, -4.0, 0.0), chest=(6.0, -6.0, 0.0),
           head=(-8.0, 28.0, 0.0), grip=(-0.1, 0.9, 0.12), aim=norm((0.02, -0.25, 1.0)), hold=0.41, slant=35.0,
           twist=122.0, elbow=(-0.76, 0.09, -0.64), twist_l=228.0, elbow_l=(-0.39, -0.92, 0.03)),
        at(70, STANCE, root=(0.0, leap), left_foot=(0.12, leap + 0.24, 0.0, -10.0, 0.0),
           right_foot=(-0.16, leap - 0.12, 0.0, -45.0, 0.0)),
    ], step=1)


def backstep():
    back = -2.0
    return Clip('backstep', 'A hop back out of reach, the spear kept between it and the foe.', 32, [
        at(0, STANCE),
        at(6, ease='Out', hips=(0.0, -0.13, -0.02), chest=(4.0, -14.0, 0.0), head=(-4.0, 38.0, 0.0), slant=70.0,
           twist=142.0, elbow=(-0.05, -0.91, 0.42), twist_l=207.0, elbow_l=(-0.39, -0.84, 0.38)),
        at(10, ease='In', root=(0.0, -0.25), hips=(0.0, -0.02, -0.06), left_foot=(0.1, 0.05, 0.08, -10.0, -20.0),
           right_foot=(-0.15, -0.4, 0.1, -45.0, 0.0), hold=0.32, slant=47.0, twist=126.0,
           elbow=(-0.47, -0.88, -0.01), twist_l=225.0, elbow_l=(0.02, -0.71, -0.7)),
        at(16, root=(0.0, -1.3), hips=(0.0, 0.04, -0.04), left_foot=(0.1, -1.05, 0.2, -10.0, 0.0),
           right_foot=(-0.15, -1.55, 0.2, -45.0, 0.0), grip=(-0.12, 1.0, 0.1), aim=norm((0.02, -0.05, 1.0)),
           hold=0.28, slant=70.0, twist=115.0, elbow=(-0.4, 0.24, -0.89), elbow_l=(-0.47, -0.88, 0.05)),
        at(21, ease='In', root=(0.0, back), hips=(0.0, -0.14, -0.02), chest=(2.0, -20.0, 0.0),
           head=(-2.0, 44.0, 0.0), left_foot=(0.1, back + 0.17, 0.0, -10.0, 0.0),
           right_foot=(-0.15, back - 0.15, 0.0, -45.0, 0.0), hold=0.36, twist=118.0, elbow=(-0.53, -0.46, -0.71),
           twist_l=191.0, elbow_l=(0.18, -0.59, -0.79)),
        at(32, STANCE, root=(0.0, back), left_foot=(0.1, back + 0.17, 0.0, -10.0, 0.0),
           right_foot=(-0.15, back - 0.15, 0.0, -45.0, 0.0)),
    ])


def stagger_light():
    return Clip('stagger_light', 'A flinch: the head snaps back and the spear jerks up, then the stance again.', 24, [
        at(0, STANCE),
        at(5, ease='Out', dense=3, hips=(0.0, -0.05, -0.06), spine=(-6.0, 0.0, 0.0), chest=(-12.0, 4.0, 4.0),
           head=(-20.0, 26.0, 0.0), grip=(-0.12, 1.0, 0.0), aim=norm((0.0, 0.3, 1.0)), hold=0.32, slant=56.0,
           twist=146.0, elbow=(0.0, 0.69, -0.72), twist_l=230.0, elbow_l=(0.67, -0.04, -0.74)),
        at(24, STANCE),
    ])


def stagger_heavy():
    return Clip('stagger_heavy', 'Knocked reeling: two stumbling steps back, the spear thrown wide, then a crouch to recover.', 44, [
        at(0, STANCE),
        at(6, ease='Out', dense=4, root=(0.0, -0.12), hips=(0.0, -0.04, -0.1), pelvis=(-6.0, -14.0, 0.0),
           left_foot=(0.1, 0.06, 0.04, -10.0, 0.0), spine=(-12.0, 0.0, 4.0), chest=(-18.0, 8.0, 6.0),
           head=(-24.0, 20.0, 0.0), grip=(-0.28, 1.06, -0.1), aim=norm((-0.5, 0.5, 0.7)), hold=None,
           reach=(0.42, 1.0, 0.12), slant=70.0, twist=144.0, elbow=(0.35, -0.14, -0.93)),
        at(16, root=(0.0, -0.3), right_foot=(-0.16, -0.5, 0.0, -45.0, 0.0), hips=(0.0, -0.08, -0.08),
           pelvis=(-6.0, -20.0, 0.0), chest=(-14.0, -8.0, 6.0), head=(-20.0, 42.0, 0.0),
           left_foot=(0.1, 0.0, 0.06, -10.0, 0.0), twist=107.0, elbow=(-0.29, -0.53, -0.8),
           elbow_l=(0.0, -1.0, -0.1)),
        at(24, root=(0.0, -0.4), left_foot=(0.1, -0.12, 0.0, -10.0, 0.0), hips=(0.0, -0.14, -0.02),
           pelvis=(6.0, -20.0, 0.0), spine=(8.0, -4.0, 0.0), chest=(6.0, -14.0, 0.0), head=(-10.0, 38.0, 0.0),
           grip=(-0.14, 0.92, 0.04), aim=norm((0.0, -0.1, 1.0)), reach=None, hold=0.36, twist=167.0,
           elbow=(-0.01, -0.91, -0.41), twist_l=201.0, elbow_l=(-0.62, -0.77, 0.17)),
        at(44, STANCE, root=(0.0, -0.4), left_foot=(0.1, -0.12, 0.0, -10.0, 0.0),
           right_foot=(-0.16, -0.5, 0.0, -45.0, 0.0)),
    ])


# Lying on its back where a fall leaves it: the hips at the ground, legs bent, the spear by its side.
LYING = dict(
    hips=(0.0, -0.66, -0.55), pelvis=(-82.0, 0.0, 0.0), spine=(-4.0, 0.0, 0.0), chest=(-4.0, 0.0, 0.0),
    head=(18.0, 10.0, 0.0), knees=(0.0, 0.0),
    grip=(-0.36, 0.09, -0.62), aim=norm((0.1, 0.0, 1.0)), roll=(0.0, 1.0, 0.0),
    twist=348.0, slant=70.0, elbow=(-0.89, -0.41, -0.22), twist_l=180.0, slant_l=35.0, grasp=4,
    reach=(0.36, 0.1, -0.62), elbow_l=(1.0, 0.0, -0.4),
)
# Where a lying figure's feet are, from its root: its legs out straight from the hips, toes up.
LYING_FEET = 0.12


def lying_feet(root_z):
    return dict(left_foot=(0.12, root_z + LYING_FEET, 0.0, 6.0, -70.0),
                right_foot=(-0.12, root_z + LYING_FEET, 0.0, -6.0, -70.0))


def knockdown():
    return Clip('knockdown', 'Thrown down on its back, and lying there.', 60, [
        at(0, STANCE),
        at(8, ease='Out', root=(0.0, -0.2), hips=(0.0, -0.02, -0.12), pelvis=(-16.0, -10.0, 0.0),
           spine=(-14.0, 0.0, 0.0), chest=(-18.0, 4.0, 0.0), head=(-20.0, 16.0, 0.0),
           left_foot=(0.1, 0.05, 0.1, -10.0, 0.0), grip=(-0.3, 1.1, -0.1), aim=norm((-0.3, 0.6, 0.7)), hold=None,
           reach=(0.42, 1.1, 0.0), slant=70.0, twist=71.0, elbow=(-0.83, -0.52, 0.21)),
        at(18, ease='In', root=(0.0, -0.6), hips=(0.0, -0.42, -0.4), pelvis=(-55.0, 0.0, 0.0),
           left_foot=(0.12, -0.3, 0.16, 0.0, -10.0), right_foot=(-0.14, -0.5, 0.06, -14.0, 20.0),
           grip=(-0.38, 0.72, -0.56), reach=(0.38, 0.76, -0.56), twist=66.0, elbow=(-0.73, 0.61, 0.32)),
        at(24, LYING, lying_feet(-0.8), ease='Out', root=(0.0, -0.8), twist=-12.0),
        at(60, ease='Smooth', head=(14.0, 10.0, 0.0)),
    ])


def recover():
    start = dict(LYING, root=(0.0, 0.0), **lying_feet(0.0))
    return Clip('recover', 'Up from its back: rolls to a knee, plants the spear, and stands into the stance.', 50, [
        at(0, start, head=(14.0, 10.0, 0.0)),
        at(14, hips=(0.0, -0.5, -0.12), pelvis=(-30.0, -20.0, 0.0), spine=(14.0, 0.0, 0.0),
           chest=(12.0, 0.0, 0.0), head=(-4.0, 20.0, 0.0), left_foot=(0.14, 0.32, 0.0, -10.0, 0.0),
           right_foot=(-0.16, -0.1, 0.09, -45.0, 60.0), grip=(-0.22, 0.5, 0.16), aim=norm((0.0, 0.7, 0.7)),
           roll=(0.0, 0.0, -1.0), hold=None, reach=(0.26, 0.52, 0.16), slant=54.0, twist=440.0,
           elbow=(-0.04, -0.99, 0.11)),
        at(28, hips=(0.0, -0.21, 0.0), pelvis=(6.0, -26.0, 0.0), spine=(10.0, -8.0, 0.0), chest=(4.0, -16.0, 0.0),
           head=(-6.0, 50.0, 0.0), right_foot=(-0.15, -0.15, 0.0, -45.0, 0.0), grip=(-0.14, 0.82, 0.08),
           aim=norm((0.02, -0.05, 1.0)), roll=(0.0, 1.0, 0.0), reach=None, hold=0.36, grasp=8, slant=64.0, twist=497.0,
           elbow=(-0.02, 0.64, -0.77), slant_l=70.0, twist_l=197.0, elbow_l=(-0.58, -0.79, 0.2)),
        at(50, STANCE, left_foot=(0.14, 0.32, 0.0, -10.0, 0.0), twist=498.0),
    ])


def death():
    return Clip('death', 'Struck down: buckles to its knees, the spear falling from its hand, and topples onto its back.', 80, [
        at(0, STANCE),
        at(10, ease='Out', hips=(0.0, -0.06, -0.08), spine=(-10.0, 0.0, 0.0), chest=(-16.0, 6.0, 0.0),
           head=(-24.0, 20.0, 0.0), grip=(-0.22, 1.02, -0.04), aim=norm((-0.2, 0.4, 0.9)), hold=None,
           reach=(0.3, 1.0, 0.22), slant=70.0, twist=89.0, elbow=(-0.31, -0.95, -0.1)),
        at(28, ease='In', hips=(0.0, -0.4, -0.04), pelvis=(10.0, -10.0, 0.0), spine=(14.0, 0.0, 0.0),
           chest=(16.0, 0.0, 0.0), head=(30.0, 10.0, 0.0), left_foot=(0.1, 0.17, 0.0, -10.0, 0.0),
           right_foot=(-0.15, -0.3, 0.1, -45.0, 70.0), grip=(-0.34, 0.45, 0.0), aim=norm((-0.3, 0.2, 1.0)),
           hold=None, reach=(0.36, 0.5, 0.05), slant=66.0, twist=114.0, elbow=(0.88, 0.39, -0.29)),
        at(40, hips=(0.0, -0.44, -0.08), slant=53.0, twist=128.0, elbow=(0.74, -0.2, -0.64)),
        at(56, LYING, lying_feet(-0.1), ease='In', root=(0.0, -0.1), twist=-12.0),
        at(80, ease='Out', head=(10.0, 20.0, 0.0)),
    ])


CLIPS = [thrust(), sweep(), vault(), backstep(), stagger_light(), stagger_heavy(), knockdown(), recover(), death()]

if __name__ == '__main__':
    # The spear's hit path runs along it from its head's middle, 1.25 m out from the fist.
    main('lancer.py', 'lancer', RIG_ID, CLIPS, __doc__.splitlines()[0], weapon=('spear', 1.25))
