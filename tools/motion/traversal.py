"""Write the heroine's traversal clips (M6 A16b): the climb's hang and cycles, the glide, the mantles, the vault and
the grapple (M6 A18).

usage: traversal.py [--write] [<clip> ...]

With no flag it writes nothing and prints what the poses can't reach. `--write` writes the key-pose documents and
their sidecars into content/lookdev/character/.

Every clip plays in place: the simulation owns where the character is. A climb's cycle is authored at the
controller's `climb_speed` (1.5 m/s), so a hand that holds slides down (or along) the model by exactly what the
body climbs while it holds, and the graph's blend plays it at the speed the climber goes. The mantles and the vault
are posed in the move's start space against the root the move's own table keys (`player.moves.ron`, A15's numbers,
read here, never written), then carried into the model's space, so the hands meet the ledge the table was keyed
for while the table drives the root. The grapple is posed the same way against its table, keyed for an anchor
`GRAPPLE_ANCHOR` ahead and over the feet: the pull reaches for it and the swing hangs from it, the hands on it.

The face a climber holds is `WALL` ahead of the root in the model's space: the capsule's radius and the hold's gap
of two skins. Held hands are keyed `WRIST_OFF` off it with the palm flat on it, shoes `TOE_OFF`, and reaching ones
swung out; the stage's limb probes correct only how far the face they meet is from it (`ik/face.rs`).
"""
import argparse
import math
import os
import re
import sys
from pathlib import Path

sys.dont_write_bytecode = True
sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))

from frames import write_changed
from moves import FIST, IDLE_BODY, IDLE_HIPS, LEFT_OPEN, finish
from pose import REST, RIG as BONES, Foot, Move, Pose, add, from_basis, length, qaxis, qmul, sub, turn
from rig import REPO

OUT = Path(REPO, 'content/lookdev/character')
RIG = '6f8a81b6-29c4-485f-b161-847b001d561f'
SOURCES = {
    'climb_hang': 'aa627355-56d4-4b89-a236-cf5fdf7c664d',
    'climb_up': '560e9094-d95d-4a62-bfe8-3f1238e68634',
    'climb_down': '6f561be3-ff9c-497f-bcbf-cfdf019766f0',
    'climb_left': '5d4c1586-3d48-4a7d-9a0c-34f752ecfba2',
    'climb_right': '82cf458a-9b8f-4120-bf42-c600fcfbdf6f',
    'glide': '32a5bcee-e3c5-4482-80a7-762dbe39c1b2',
    'mantle_low': '2946e382-e8ae-498b-b0a5-ba7f4c256d5e',
    'mantle_high': '340f12a1-6eef-41a2-b9d3-598718c474b5',
    'vault': '2d0522dd-72a9-4cf2-83d2-dbaf5d94f6f3',
    'grapple': 'ce38765e-5650-4de3-b232-4a58af585871',
}
SIDECAR = """(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "%s",
        importer: KeyPose((
            rig: "%s",
        )),
    ),
)
"""

# The player's moves document, A15's: the profile and the moves' root tables are read from it, never written.
MOVES = Path(REPO, 'content/combat/player/player.moves.ron')


def profile_number(field):
    """A number of the heroine's profile in the moves document, by its field: the first at a line's start."""
    found = re.search(rf'^\s+{field}: ([-\d.]+),', MOVES.read_text(), re.MULTILINE)
    if found is None:
        raise ValueError(f'no {field} in {MOVES}')
    return float(found.group(1))


def move_root(name):
    """A move's root table in the moves document: (tick, (x, y, z)) for each key, in its order."""
    text = MOVES.read_text()
    at = text.index(f'name: "{name}"')
    table = re.search(r'root: \[(.*?)\]', text[at:], re.DOTALL)
    if table is None:
        raise ValueError(f'{name} keys no root in {MOVES}')
    keys = re.findall(r'\(at: (\d+), offset: \(([-\d.]+), ([-\d.]+), ([-\d.]+)\)\)', table.group(1))
    return [(int(tick), (float(x), float(y), float(z))) for tick, x, y, z in keys]


# The heroine's profile: her capsule's radius and skin, and how fast she climbs.
RADIUS = profile_number('radius')
SKIN = profile_number('skin')
CLIMB_SPEED = profile_number('climb_speed')
# The held face, ahead of the root in the model's space.
WALL = RADIUS + 2 * SKIN
# Where a hand's wrist and a shoe's toe joint are keyed off the face while they hold it.
WRIST_OFF = 0.03
TOE_OFF = 0.065
# How far a reaching hand or shoe swings out from the face at the middle of its reach.
SWING_OUT = 0.07
# How far a held hand's fingers tip onto the face round the hold, in degrees, its palm toward the face.
HOLD_TILT = 20.0
# A hand peels off its hold and back on: over the first `PEEL` of its swing out the wrist lifts while the fingers
# tip further onto the face, so the palm stays where it held; past that the hand turns back to the forearm's own
# turn by the top of the reach.
PEEL = 0.015
# The palm, halfway from the wrist to the middle finger's root, in the rest hand's frame (the left's; the right's
# mirrors it).
PALM = tuple(0.5 * (m - h) for m, h in zip(BONES['leftMiddleProximal']['pos'], BONES['leftHand']['pos']))

# Hands and shoes on the face: where each holds at the middle of its cycle, (x, height) in the face's plane.
CLIMB_LIMBS = {'lh': (0.21, 1.47), 'rh': (-0.21, 1.47), 'L': (0.15, 0.38), 'R': (-0.15, 0.38)}
# Diagonal pairs reach together: the left hand with the right shoe, then the right hand with the left shoe.
CLIMB_PHASE = {'lh': 0.0, 'R': 0.0, 'rh': 0.5, 'L': 0.5}
CLIMB_HIPS = (0.0, 0.05, 0.16)
CLIMB_BODY = dict(Hips=(-4, 0, 0), Spine=(-2, 0, 0), Chest=(-2, 0, 0), UpperChest=(-1, 0, 0))
ELBOWS = dict(elbow_l=(0.85, -0.45, -0.25), elbow_r=(-0.85, -0.45, -0.25))
KNEES = dict(knee_L=(0.95, 0.0, 0.3), knee_R=(-0.95, 0.0, 0.3))

# Both hands half closed round a hold.
GRIP = {**{bone: tuple(v * 0.6 for v in values) for bone, values in FIST.items()},
        **{bone.replace('Right', 'Left'): tuple(-v * 0.6 for v in values) for bone, values in FIST.items()}}


def clip(name, ticks, note):
    return Move(name, ticks, note + "\n\nGenerated by tools/motion/traversal.py. Ticks are 60 a second.")


def shoulders(hips, body):
    """Where the shoulders are with the hips moved by `hips` and the trunk turned by `body`."""
    pose = Pose()
    pose.hips = hips
    for bone, values in body.items():
        pose.turns[bone] = turn(*values)
    pose.fk()
    return pose.pos['LeftUpperArm'], pose.pos['RightUpperArm']


def aim(shoulder, wrist):
    """`Move.key`'s arm target (azimuth, elevation, reach) from a shoulder to a wrist, in the model's space."""
    v = sub(wrist, shoulder)
    r = length(v)
    return (math.degrees(math.atan2(v[0], v[2])), math.degrees(math.asin(max(-1.0, min(1.0, v[1] / r)))), r)


def arms(hips, body, left, right):
    """The two wrists' targets for `Move.key`."""
    sl, sr = shoulders(hips, body)
    return dict(lh=aim(sl, left), rh=aim(sr, right))


def shoe(x, toe_height, z, pitch=0.0, yaw=0.0):
    """A shoe in the model's space with its toe joint at `toe_height` over the root."""
    return Foot(x, z, yaw=yaw, pitch=pitch, lift=toe_height - REST['LeftToes'][1], model=True)


# ---------------------------------------------------------------- climbing
def limb_at(limb, phase, travel, stride):
    """Where `limb` is on the face at `phase` of a cycle that carries the climber `stride` metres along `travel`
    (a unit (x, up) in the face's plane): (x, height, out from its hold)."""
    cx, cy = CLIMB_LIMBS[limb]
    u = (phase + CLIMB_PHASE[limb]) % 1.0
    if u < 0.5:
        # Holding: the body climbs past it, so it slides back by what the body climbs.
        share, out = 0.25 - u, 0.0
    else:
        # Reaching: back ahead of the body, swung out from the face. Eased in the world, not the model: the hand
        # leaves its hold and lands on the next at rest on the face, sliding back at the body's speed as a held one
        # does, and comes down onto the face as it comes to rest.
        w = (u - 0.5) * 2.0
        share = (0.5 - 0.5 * math.cos(math.pi * w)) - 0.25 - 0.5 * w
        out = SWING_OUT * math.sin(math.pi * w)
    return cx + travel[0] * stride * share, cy + travel[1] * stride * share, out


def held_hand(side, tilt):
    """A hand flat on the face ahead of the model, in the model's space: fingers up, the palm toward the face, the
    thumb toward the body's middle, the fingers tipped `tilt` degrees onto the face round the hold. The rig's rest
    hand points along X (+X the left, -X the right) with the palm down."""
    if side == 'Left':
        flat = from_basis((0.0, 1.0, 0.0), (0.0, 0.0, -1.0), (-1.0, 0.0, 0.0))
    else:
        flat = from_basis((0.0, -1.0, 0.0), (0.0, 0.0, -1.0), (1.0, 0.0, 0.0))
    return qmul(qaxis((1.0, 0.0, 0.0), tilt), flat)


def hand_turn(side, out):
    """A hand's turn for `Move.key`'s `hands` with its wrist swung `out` from its hold: held flat at `HOLD_TILT`,
    peeling over the first `PEEL` with its palm where it held, then back to the forearm's own turn."""
    # Tipped `tilt` onto the face, the palm is `PALM[0] sin(tilt) - PALM[1] cos(tilt)` nearer it than the wrist.
    reach, phase = math.hypot(PALM[0], PALM[1]), math.atan2(PALM[1], PALM[0])
    nearer = PALM[0] * math.sin(math.radians(HOLD_TILT)) - PALM[1] * math.cos(math.radians(HOLD_TILT))
    tilt = math.degrees(phase + math.asin(min(1.0, (nearer + min(out, PEEL)) / reach)))
    return held_hand(side, tilt), 1.0 - max(0.0, out - PEEL) / (SWING_OUT - PEEL)


def climb_key(m, tick, say, phase, travel, stride, sway, fingers=None):
    hips = add(CLIMB_HIPS, (sway[0] * math.sin(2 * math.pi * phase), sway[1] * math.cos(4 * math.pi * phase), 0.0))
    body = dict(CLIMB_BODY)
    body['Hips'] = (CLIMB_BODY['Hips'][0], 0.0, -4.0 * sway[0] / 0.03 * math.sin(2 * math.pi * phase))
    wrists, hands = {}, {}
    for hand, side in (('lh', 'Left'), ('rh', 'Right')):
        x, y, out = limb_at(hand, phase, travel, stride)
        wrists[hand] = (x, y, WALL - WRIST_OFF - out)
        hands[side] = hand_turn(side, out)
    shoes = {}
    for side in ('L', 'R'):
        x, y, out = limb_at(side, phase, travel, stride)
        shoes[side] = shoe(x, y, WALL - TOE_OFF - out, pitch=-8.0 * out / SWING_OUT)
    m.key(tick, say, ease='Linear', hips=hips, body=body, look=(0, 18),
          **arms(hips, body, wrists['lh'], wrists['rh']), **ELBOWS, **shoes, **KNEES, fingers=fingers, hands=hands)


def climb_cycle(name, ticks, travel, note, sway=(0.025, 0.01)):
    """A climb's cycle along `travel` at the controller's speed, keyed every tick, since a hand lifts off its hold
    and lands on the next within one, its last key its first."""
    stride = CLIMB_SPEED * ticks / 60.0
    m = clip(name, ticks, note)
    for tick in range(0, ticks + 1):
        say = 'The left hand and the right shoe take their holds; the others reach.' if tick == 0 else (
            'The right hand and the left shoe take their holds; the others reach.' if tick == ticks // 2 else '')
        climb_key(m, tick, say or 'Carried on.', tick / ticks, travel, stride, sway,
                  fingers={**GRIP} if tick == 0 else None)
    return m


def climb_hang():
    m = clip('climb_hang', 60, 'Hanging on the face: both hands and both shoes hold while the ribs breathe.')
    for tick in range(0, 61, 10):
        breath = math.sin(2 * math.pi * tick / 60)
        climb_key(m, tick, 'Breathe on the holds.' if tick else 'Every hold taken.', 0.0, (0.0, 1.0), 0.0,
                  (0.0, 0.0), fingers={**GRIP} if tick == 0 else None)
        key = m.keys[-1]
        key['pose'].hips = add(key['pose'].hips, (0.0, 0.006 * breath, -0.004 * breath))
    return m


def climb_up():
    return climb_cycle('climb_up', 24, (0.0, 1.0),
                       'Up the face at 1.5 m/s: diagonal pairs reach in turn, each hand 0.6 m a cycle.')


def climb_down():
    return climb_cycle('climb_down', 24, (0.0, -1.0),
                       'Down the face at 1.5 m/s: the shoes lead each pair down.')


def climb_left():
    return climb_cycle('climb_left', 24, (1.0, 0.0),
                       'Along the face to her left at 1.5 m/s, the hands never crossing.', sway=(0.035, 0.006))


def climb_right():
    return climb_cycle('climb_right', 24, (-1.0, 0.0),
                       'Along the face to her right at 1.5 m/s, the hands never crossing.', sway=(0.035, 0.006))


# ---------------------------------------------------------------- gliding
def glide():
    m = clip('glide', 60, 'Gliding: the trunk laid forward under the arms held up and out, the legs trailing.')
    for tick in range(0, 61, 15):
        w = math.sin(2 * math.pi * tick / 60)
        hips = (0.0, 0.04 + 0.01 * w, -0.02)
        body = dict(Hips=(18, 0, 2 * w), Spine=(6, 0, -w), Chest=(4, 0, -w), UpperChest=(2, 0, 0))
        sl, sr = shoulders(hips, body)
        left = add(sl, (0.30 + 0.01 * w, 0.29, 0.06))
        right = add(sr, (-0.30 + 0.01 * w, 0.29 - 0.01 * w, 0.06))
        m.key(tick, 'Hold the line.' if tick else 'Arms up and out, the trunk forward.', hips=hips, body=body,
              look=(0, -12), **arms(hips, body, left, right),
              elbow_l=(0.3, -0.9, 0.2), elbow_r=(-0.3, -0.9, 0.2),
              L=shoe(0.11, 0.16 + 0.01 * w, -0.16, pitch=38), R=shoe(-0.11, 0.2 - 0.01 * w, -0.2, pitch=44),
              knee_L=(0.2, 0.0, 1.0), knee_R=(-0.2, 0.0, 1.0), fingers=GRIP if tick == 0 else None)
    return m


# ---------------------------------------------------------------- mantles and the vault
def table_root(keys, tick):
    """The move's root at `tick` from its table's keys, (tick, (x, y, z)), linear from the origin at 0."""
    previous = (0, (0.0, 0.0, 0.0))
    for at, offset in keys:
        if tick <= at:
            w = (tick - previous[0]) / (at - previous[0])
            return tuple(a + (b - a) * w for a, b in zip(previous[1], offset))
        previous = (at, offset)
    return previous[1]


def staged(m, keys, tick, say, hips, body, hands, feet, look=(0, 0), ease='Smooth', fingers=None, **arms_extra):
    """A key posed in the move's start space: `hips` where the hips are, `hands` the two wrists and `feet` the
    two shoes as (x, toe height, z, pitch), carried into the model's space by the table's root at `tick`."""
    root = table_root(keys, tick)
    model_hips = sub(sub(hips, root), REST['Hips'])
    if hands is not None:
        targets = arms(model_hips, body, sub(hands[0], root), sub(hands[1], root))
    else:
        targets = {}
    (lx, ly, lz, lp), (rx, ry, rz, rp) = feet
    m.key(tick, say, ease=ease, hips=model_hips, body=body, look=look, **targets, **ELBOWS, **arms_extra,
          L=shoe(lx - root[0], ly - root[1], lz - root[2], pitch=lp),
          R=shoe(rx - root[0], ry - root[1], rz - root[2], pitch=rp), **KNEES, fingers=fingers)


def rest_hips(at):
    return add(add(REST['Hips'], IDLE_HIPS), at)


def mantle_low():
    # `mantle_low`'s table, keyed for a 1 m ledge whose edge is a hand's reach ahead.
    keys = move_root('mantle_low')
    m = clip('mantle_low', 24, 'Up onto a ledge to 1.25 m: both hands on the top, a push, the right shoe up and in.')
    top, edge = 1.0, 0.42
    planted = ((0.22, top + 0.03, edge + 0.04), (-0.22, top + 0.03, edge + 0.04))
    lean = dict(Hips=(14, 0, 0), Spine=(10, 0, 0), Chest=(8, 0, 0), UpperChest=(4, 0, 0))
    staged(m, keys, 0, 'Dip and reach for the top.', (0.0, 0.84, 0.02), dict(Hips=(10, 0, 0), Spine=(8, 0, 0)),
           ((0.22, top + 0.05, edge), (-0.22, top + 0.05, edge)),
           ((0.13, 0.04, 0.02, 0), (-0.13, 0.04, -0.04, 0)), look=(0, -10), fingers={**GRIP})
    staged(m, keys, 4, 'Hands on the top; the shoes push off.', (0.0, 0.98, 0.12), lean, planted,
           ((0.13, 0.08, 0.04, 30), (-0.13, 0.06, -0.02, 25)), look=(0, -18))
    staged(m, keys, 9, 'The arms press the hips up toward the hands; the right knee comes up.', (0.0, 1.15, 0.2),
           dict(Hips=(25, 0, 0), Spine=(10, 0, 0), Chest=(5, 0, 0)), planted,
           ((0.13, 0.45, 0.18, 20), (-0.13, 0.7, 0.28, 10)), look=(0, -26))
    staged(m, keys, 14, 'Laid over the hands, the right shoe on the top.', (0.0, 1.3, 0.3),
           dict(Hips=(45, 0, 0), Spine=(15, 0, 0), Chest=(8, 0, 0), UpperChest=(4, 0, 0)), planted,
           ((0.13, 0.8, 0.25, 15), (-0.12, top + 0.04, 0.52, 0)), look=(0, -12))
    staged(m, keys, 19, 'Stand up through the right leg; the left shoe comes over.', (0.0, 1.75, 0.5),
           IDLE_BODY, None, ((0.15, top + 0.1, 0.42, 10), (-0.11, top + 0.04, 0.5, 0)), look=(0, 0),
           **dict(lh=(30, -55, 0.32), rh=(-15, -50, 0.34)))
    finish(m, 24, 'In guard on the top.', 0.0)
    return m


def mantle_high():
    # `mantle_high`'s table, keyed for a 1.75 m ledge.
    keys = move_root('mantle_high')
    m = clip('mantle_high', 34, 'Up onto a ledge to 2 m: a jump to the top, a pull, a shoe on the face, then over.')
    top, edge = 1.75, 0.42
    planted = ((0.22, top + 0.02, edge + 0.04), (-0.22, top + 0.02, edge + 0.04))
    staged(m, keys, 0, 'Crouch under the ledge, the arms going up.', (0.0, 0.82, 0.02),
           dict(Hips=(8, 0, 0), Spine=(4, 0, 0)), ((0.24, 1.55, 0.25), (-0.24, 1.55, 0.25)),
           ((0.13, 0.04, 0.02, 0), (-0.13, 0.04, -0.04, 0)), look=(0, 25), fingers={**GRIP})
    staged(m, keys, 5, 'The jump: the hands catch the top.', (0.0, 1.3, 0.14), CLIMB_BODY, planted,
           ((0.13, 0.48, 0.12, 35), (-0.13, 0.42, 0.06, 35)), look=(0, 22))
    staged(m, keys, 11, 'Hanging from the top, a shoe finds the face.', (0.0, 1.35, 0.18), CLIMB_BODY, planted,
           ((0.14, 0.75, WALL - TOE_OFF, 0), (-0.14, 0.55, 0.2, 20)), look=(0, 15))
    staged(m, keys, 17, 'Pull: the chest comes up to the hands.', (0.0, 1.6, 0.26),
           dict(Hips=(12, 0, 0), Spine=(10, 0, 0), Chest=(8, 0, 0), UpperChest=(4, 0, 0)), planted,
           ((0.14, 1.05, WALL - TOE_OFF + 0.02, 0), (-0.14, 0.9, 0.24, 15)), look=(0, -8))
    staged(m, keys, 22, 'Laid over the hands; the right shoe comes up onto the top.', (0.0, 1.95, 0.32),
           dict(Hips=(45, 0, 0), Spine=(15, 0, 0), Chest=(8, 0, 0), UpperChest=(4, 0, 0)), planted,
           ((0.13, 1.25, 0.28, 15), (-0.12, top + 0.05, 0.52, 0)), look=(0, -24))
    staged(m, keys, 28, 'Stand up through the right leg; the left shoe comes over.', (0.0, 2.5, 0.5),
           IDLE_BODY, None, ((0.15, top + 0.12, 0.42, 10), (-0.11, top + 0.04, 0.52, 0)), look=(0, 0),
           **dict(lh=(30, -55, 0.32), rh=(-15, -50, 0.34)))
    finish(m, 34, 'In guard on the top.', 0.0)
    return m


def vault():
    # `vault`'s table: over an obstacle to 1 m at a run, clearing 1.3 m at the top.
    keys = move_root('vault')
    m = clip('vault', 30, 'Over an obstacle at a run: both hands on its top, the knees tucked through, onto the ground beyond.')
    top, near = 1.0, 0.75
    planted = ((0.2, top + 0.03, near), (-0.2, top + 0.03, near))
    dive = dict(Hips=(30, 0, 0), Spine=(16, 0, 0), Chest=(10, 0, 0), UpperChest=(6, 0, 0))
    staged(m, keys, 0, 'The last stride: the hands go forward for the top.', (0.0, 0.86, 0.05),
           dict(Hips=(14, 0, 0), Spine=(8, 0, 0)), ((0.22, 1.0, 0.45), (-0.22, 1.0, 0.45)),
           ((0.13, 0.04, 0.12, 20), (-0.13, 0.1, -0.2, 40)), look=(0, -15), fingers={**GRIP})
    staged(m, keys, 5, 'Hands on the top, the hips thrown up behind them.', (0.0, 1.12, 0.36), dive, planted,
           ((0.12, 0.55, 0.28, 30), (-0.12, 0.6, 0.22, 30)), look=(0, -25))
    staged(m, keys, 10, 'Off the hands, the knees tuck through over the top.', (0.0, 1.6, 0.86),
           dict(Hips=(20, 0, 0), Spine=(10, 0, 0), Chest=(6, 0, 0)), None,
           ((0.12, 1.25, 0.98, 20), (-0.12, 1.25, 0.98, 20)), look=(0, -15),
           **dict(lh=(25, -60, 0.4), rh=(-25, -60, 0.4)))
    staged(m, keys, 16, 'Off the hands, the shoes reaching for the far side.', (0.0, 1.95, 1.5),
           dict(Hips=(4, 0, 0), Spine=(2, 0, 0)), None, ((0.13, 1.42, 1.72, 10), (-0.13, 1.45, 1.66, 10)),
           look=(0, -10), **dict(lh=(60, -10, 0.4), rh=(-60, -10, 0.4)))
    staged(m, keys, 24, 'Down onto the ground beyond, the knees taking it.', (0.0, 1.22, 2.36),
           dict(Hips=(10, 0, 0), Spine=(6, 0, 0)), None, ((0.14, 0.42, 2.46, 0), (-0.13, 0.4, 2.3, 0)),
           look=(0, -5), **dict(lh=(40, -40, 0.38), rh=(-30, -40, 0.38)))
    finish(m, 30, 'In guard beyond the obstacle.', 0.0)
    return m


# ---------------------------------------------------------------- the grapple
# The anchor `grapple`'s table is keyed for, in its start space: 4 m ahead and 3.9 m over the feet, so its pull
# hangs the feet `GRAPPLE_HANG` under it (the set's `grapple_hang`, in `frames.py`), and how far under the anchor
# her hips hang, the wrists a hand's width under it.
GRAPPLE_ANCHOR = (0.0, 3.9, 4.0)
GRAPPLE_HANG = 1.9
GRAPPLE_HIPS = 0.87
GRAPPLE_WRIST = 0.1


def on_the_line(theta, out, along):
    """A point `along` down the line from the anchor swung `theta` degrees past straight down, `out` across."""
    a = math.radians(theta)
    x, y, z = GRAPPLE_ANCHOR
    return (x + out, y - along * math.cos(a), z + along * math.sin(a))


def grapple():
    keys = move_root('grapple')
    m = clip('grapple', 40, 'To a grapple anchor and on past it: a reach for the anchor, the pull up to hang under '
             'it by both hands, and a swing on past it to its top, where she lets go.')
    anchor = GRAPPLE_ANCHOR
    # The pull: thrown at the anchor, both arms reaching along the line to it, laid toward it and the shoes trailing.
    for tick, lean, say in ((0, 18, 'Thrown at the anchor, both arms reaching for it.'),
                            (6, 34, 'Reeled in toward it, laid along the line.'),
                            (12, 24, 'Coming in under it, the shoes swinging through.')):
        at = table_root(keys, tick)
        hips = add(at, (0.0, GRAPPLE_HIPS, 0.0))
        wrists = []
        for side in (1.0, -1.0):
            shoulder = add(hips, (0.17 * side, 0.42, 0.0))
            line = sub(anchor, shoulder)
            wrists.append(add(shoulder, tuple(0.48 * v / length(line) for v in line)))
        trail = 0.12 + 0.002 * lean
        staged(m, keys, tick, say, hips, dict(Hips=(lean, 0, 0), Spine=(6, 0, 0), Chest=(4, 0, 0)), wrists,
               ((0.11, at[1] + 0.14, at[2] - trail, 35), (-0.11, at[1] + 0.2, at[2] - trail - 0.06, 40)),
               look=(0, 30), fingers={**GRIP} if tick == 0 else None)
    # The hang and the swing: the body along the line from the anchor, the wrists on it, swung on past by the table.
    for tick, theta, say in ((18, 0, 'Hanging under the anchor by both hands.'),
                             (24, 20, 'The swing carries her on past it.'),
                             (30, 35, 'On up the arc, the knees drawn a little.'),
                             (36, 45, 'Nearing the top of the swing.'),
                             (40, 50, 'At the top of the swing she lets go.')):
        hips = on_the_line(theta, 0.0, GRAPPLE_HIPS)
        wrists = [add(on_the_line(theta, 0.05 * side, GRAPPLE_WRIST), (0.0, 0.0, 0.0)) for side in (1.0, -1.0)]
        a = math.radians(theta)
        feet = []
        for side, reach in ((1.0, 0.07), (-1.0, 0.11)):
            toe = on_the_line(theta, 0.1 * side, GRAPPLE_HANG - 0.05 - reach)
            toe = (toe[0], toe[1] + 0.06 * math.sin(a), toe[2] + 0.06 * math.cos(a))
            feet.append((toe[0], toe[1], toe[2], 30 - theta))
        staged(m, keys, tick, say, hips, dict(Hips=(-theta, 0, 0), Spine=(-4, 0, 0), Chest=(-2, 0, 0)), wrists,
               tuple(feet), look=(0, 10 + theta * 0.4), ease='Linear')
    return m


BUILDERS = (climb_hang, climb_up, climb_down, climb_left, climb_right, glide, mantle_low, mantle_high, vault, grapple)


def write(move, folder=OUT):
    path = Path(folder, f'{move.name}.keypose.ron')
    write_changed(path, move.ron())
    write_changed(Path(str(path) + '.meta'), SIDECAR % (SOURCES[move.name], RIG))


def main():
    parser = argparse.ArgumentParser(description=__doc__.splitlines()[0])
    parser.add_argument('--write', action='store_true')
    parser.add_argument('clips', nargs='*', metavar='clip')
    args = parser.parse_args()
    builders = {build.__name__: build for build in BUILDERS}
    for name in args.clips or builders:
        if name not in builders:
            parser.error(f'unknown clip: {name}')
        move = builders[name]()
        if args.write:
            write(move)


if __name__ == '__main__':
    main()
