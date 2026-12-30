"""Pose a figure's clips by target, and write them as `.keypose.ron` documents (M3 C2).

A figure is a model `sapphire_pipeline gen-figures` writes from a spec in `tools/figures/`, with
KayKit's joint names and its weapon skinned to `handslot.r`. Its clips are first drafts, posed here
the way `warrior.py` poses the warrior's: a key says where the feet stand, where the weapon is and
which way it points, where the other hand goes and how the body turns, and every tick between keys
is solved by inverse kinematics from targets blended between them, so an arc stays an arc.

A figure's module (`lancer.py`, `knell_colossus.py`) lists its clips as keys and calls `main`.
It writes nothing unless told to with `--write`, and fails when a written file differs from what it
would write beyond the tolerance for four-decimal rounding and the two signs of a half turn.

Spaces, as `pose.py`'s: +X is the figure's left, +Y up, +Z forward. Feet are in the clip's world
(where the figure stood at tick 0, facing +Z), so a planted foot stays put while the root travels;
the weapon and hands are in the model's space, which travels and turns with the root.
"""
import argparse
import json
import math
import re
import struct
import uuid
from itertools import product
from pathlib import Path

from joint_limits import (
    ACROBAT, BACK, FARTHEST, FOLDED, FOOT_ASIDE, LITTLE, PALM, SHOULDER_AHEAD, SHOULDER_DOWN, SHOULDER_SWING,
    SHOULDER_UP, SOLE_IN, SOLE_OUT, THUMB, TOES_DOWN, TOES_UP, TURNED,
)
from pose import (
    QI, add, angle_between, between_frames, cross, dot, forearm_twist, frame, from_basis, length, lerp, mul, norm, qaxis,
    qinv, qmul, qnorm, qrot, reach_chain, reject, slerp, sub, to_euler, turn, weight,
)

REPO = Path(__file__).resolve().parents[2]
X, Y, Z = (1.0, 0.0, 0.0), (0.0, 1.0, 0.0), (0.0, 0.0, 1.0)

# Humanoid bones by the rig's names, and their parents in the chain a turn composes down.
BONES = {
    'Hips': ('hips', None),
    'Spine': ('spine', 'Hips'),
    'Chest': ('chest', 'Spine'),
    'Head': ('head', 'Chest'),
}
for _side, _suffix in (('Left', '.l'), ('Right', '.r')):
    for _stem, _name, _parent in (
        ('UpperLeg', 'upperleg', 'Hips'), ('LowerLeg', 'lowerleg', _side + 'UpperLeg'),
        ('Foot', 'foot', _side + 'LowerLeg'), ('Toes', 'toes', _side + 'Foot'),
        ('UpperArm', 'upperarm', 'Chest'), ('LowerArm', 'lowerarm', _side + 'UpperArm'),
        ('Hand', 'wrist', _side + 'LowerArm'),
    ):
        BONES[_side + _stem] = (_name + _suffix, _parent)

# Each limb's flexion axis at rest, in the model's space: knees bend back about +X, elbows bring the
# forearm forward, about -Y on the left and +Y on the right. The T-pose's limbs are straight, so the
# rest can't say.
HINGES = {'Leg': {'Left': X, 'Right': X}, 'Arm': {'Left': (0.0, -1.0, 0.0), 'Right': Y}}


def read_glb(path):
    data = Path(path).read_bytes()
    size = struct.unpack_from('<I', data, 12)[0]
    return json.loads(data[20:20 + size])


class Rig:
    """A figure's rest skeleton, read from its model: each joint's place and rotation in model space."""

    def __init__(self, model):
        document = read_glb(model)
        nodes = document['nodes']
        parents = {child: i for i, node in enumerate(nodes) for child in node.get('children', [])}

        def place(i):
            node = nodes[i]
            pos, rot = tuple(node.get('translation', (0, 0, 0))), tuple(node.get('rotation', QI))
            if i not in parents:
                return pos, rot
            parent, parent_rot = place(parents[i])
            return add(parent, qrot(parent_rot, pos)), qnorm(qmul(parent_rot, rot))

        self.joints = {node['name']: place(i) for i, node in enumerate(nodes)}
        self.rest = {bone: self.joints[name][0] for bone, (name, _) in BONES.items()}
        # Where each hand's slot is from its wrist, at rest.
        self.slot = {side: sub(self.joints['handslot.' + side[0].lower()][0], self.rest[side + 'Hand'])
                     for side in ('Left', 'Right')}
        # How far the model's lowest point, its soles, is from the lower of a foot's ankle and toes.
        bottom = min(document['accessors'][primitive['attributes']['POSITION']]['min'][1]
                     for mesh in document['meshes'] for primitive in mesh['primitives'])
        self.sole = bottom - min(self.rest['LeftToes'][1], self.rest['LeftFoot'][1])

    def length(self, upper, lower):
        return length(sub(self.rest[lower], self.rest[upper]))


class Pose:
    """Turns for every humanoid bone, and where forward kinematics puts each."""

    def __init__(self, rig):
        self.rig = rig
        self.hips = (0.0, 0.0, 0.0)
        self.turns = {bone: QI for bone in BONES}
        self.pos, self.rot = {}, {}
        self.fk()

    def fk(self):
        rest = self.rig.rest
        for bone, (_, parent) in BONES.items():
            if parent is None:
                self.pos[bone] = add(rest[bone], self.hips)
                self.rot[bone] = self.turns[bone]
            else:
                self.pos[bone] = add(self.pos[parent], qrot(self.rot[parent], sub(rest[bone], rest[parent])))
                self.rot[bone] = qnorm(qmul(self.rot[parent], self.turns[bone]))

    def set_world(self, bone, rotation):
        parent = BONES[bone][1]
        parent_rot = self.rot[parent] if parent else QI
        self.turns[bone] = qnorm(qmul(qinv(parent_rot), rotation))
        self.fk()

    def chain(self, limb, side, target, pole, fallback):
        """Solves a leg or an arm to put its end at `target`; returns how far it fell short."""
        upper, lower, end = ((side + 'UpperLeg', side + 'LowerLeg', side + 'Foot') if limb == 'Leg'
                             else (side + 'UpperArm', side + 'LowerArm', side + 'Hand'))
        rest = self.rig.rest
        r1, r2 = sub(rest[lower], rest[upper]), sub(rest[end], rest[lower])
        upper_rot, lower_rot, miss = reach_chain(self.pos[upper], r1, r2, target, pole,
                                                 HINGES[limb][side], fallback, reach=.985)
        self.set_world(upper, upper_rot)
        self.set_world(lower, lower_rot)
        return miss

    def slot(self, side):
        """Where a hand's slot is now, and the rotation its weapon has from rest."""
        hand = side + 'Hand'
        return add(self.pos[hand], qrot(self.rot[hand], self.rig.slot[side])), self.rot[hand]


def grip_rotation(direction, roll):
    """The rotation taking a slot's rest axes (its weapon along +Z, its top along +Y) to a weapon
    pointing along `direction` with its top toward `roll`."""
    forward = norm(direction)
    if length(forward) == 0:
        raise ValueError('a weapon needs a nonzero aim')
    up = norm(reject(roll, forward))
    if length(up) < 1e-6:
        up = norm(reject(X if abs(forward[0]) < .9 else Y, forward))
    return from_basis(cross(up, forward), up, forward)


def yaw(vector, degrees):
    return qrot(turn(0, degrees, 0), vector)


# ---------------------------------------------------------------- keys and their blend

# A key's fields, and what a first key holds of those it doesn't name.
DEFAULTS = {
    'ease': 'Smooth',
    'root': (0.0, 0.0),         # travel since tick 0, in the clip's world: (x, z)
    'turn': 0.0,                # root turn since tick 0, degrees about +Y
    'hips': (0.0, 0.0, 0.0),    # the hips from rest, in model space
    'pelvis': (0.0, 0.0, 0.0),  # turns, x then y then z, degrees
    'spine': (0.0, 0.0, 0.0),
    'chest': (0.0, 0.0, 0.0),
    'head': (0.0, 0.0, 0.0),
    # Each foot's ankle in the clip's world: (x, z, lift, yaw, pitch).
    'left_foot': None,
    'right_foot': None,
    # How high each foot, left and right, is carried over the straight way to this key, at the middle of it.
    'carried': (0.0, 0.0),
    'knees': (0.0, 0.0),        # how far each knee's pole leans out, left and right
    # The right hand's slot: where, in model space, and which way the weapon points and its top faces.
    'grip': None,
    'aim': Z,
    'roll': Y,
    # How far each hand turns about the weapon's shaft from `roll`, in degrees, if the shaft turns freely in
    # it. A forearm turns with a hand that has one.
    'twist': None,
    'twist_l': None,
    # How far the shaft lies aslant across each palm, in degrees: the fingers lean toward its head. A hand
    # with a slant has a twist too.
    'slant': 0.0,
    'slant_l': 0.0,
    # What a turn on the shaft is measured from, and what the weapon's top is drawn toward, if not `roll`. For
    # a round weapon whose aim passes by its `roll` on the way: that turns the whole weapon over in a tick, and
    # a hand that kept to it would go with it.
    'face': None,
    'elbow': (-0.4, -1.0, -0.4),
    # The left hand: on the weapon this far from the right's slot, or free at `reach` in model space.
    'hold': None,
    'reach': None,
    # How many ticks the left hand takes to let go of the weapon on its way to this key, or to take hold of it:
    # at once if none, and never more than there are. Its elbow goes the way of the hand: one that turned before
    # the hand went would pass under the shoulder, and turn a hanging arm right round.
    'grasp': 0,
    'elbow_l': (0.4, -1.0, -0.4),
}
VECTORS = {'aim', 'roll', 'face', 'elbow', 'elbow_l'}
# What turns the body, and what says how the hands hold the weapon and where the elbows point.
BODY = ('hips', 'pelvis', 'spine', 'chest', 'head')
HANDS = ('twist', 'twist_l', 'slant', 'slant_l', 'elbow', 'elbow_l')


def keys_of(rig, keys, name='a clip'):
    """Fills every key's fields from the key before it, and the first's from rest. `name` is the clip's, for errors.

    A key with a `share` is on the way between the two beside it that have none: all is where they have it at its
    tick, by the later one's ease, but for the body, which is that share of its way, 0 to 1. It names only its hands.
    From it and to it the pose goes straight, so it can't stand where a hand lets go of the weapon or takes it."""
    filled, before = [], dict(DEFAULTS)
    rest = rig.rest
    before['left_foot'] = (rest['LeftFoot'][0], rest['LeftFoot'][2], 0.0, 0.0, 0.0)
    before['right_foot'] = (rest['RightFoot'][0], rest['RightFoot'][2], 0.0, 0.0, 0.0)
    for index, key in enumerate(keys):
        known = {'tick', 'share', *HANDS} if 'share' in key else {'tick', 'dense', 'path', *DEFAULTS}
        unknown = set(key) - known
        if unknown:
            raise ValueError(f'{name}: key {index}: {sorted(unknown)}')
        if 'share' in key:
            continue
        now = dict(before)
        now.update(key)
        now['ease'] = key.get('ease', 'Smooth')
        now['carried'] = carried = key.get('carried', DEFAULTS['carried'])
        if not (isinstance(carried, tuple) and len(carried) == 2 and
                all(isinstance(high, (int, float)) and 0 <= high < math.inf for high in carried)):
            raise ValueError(f"{name}: carried {carried!r} at tick {key['tick']} isn't two heights of 0 or more")
        if 'carried' in key and not filled:
            raise ValueError(f'{name}: the first key has no way to it for its feet to be carried over')
        filled.append(now)
        before = now
    for a, b in zip(filled, filled[1:]):
        ticks = b['tick'] - a['tick']
        if (a['hold'] is None) != (b['hold'] is None) and b['grasp'] > ticks > 0:
            raise ValueError(f"{name}: grasp {b['grasp']} at tick {b['tick']} outside 0..{ticks}, the ticks from the "
                             "key before")
    if filled[0]['tick'] != 0:
        raise ValueError(f'{name}: the first key is at tick 0')
    if any(b['tick'] <= a['tick'] for a, b in zip(filled, filled[1:])):
        raise ValueError(f'{name}: keys go by increasing tick')
    if filled[0]['root'] != (0.0, 0.0) or filled[0]['turn'] != 0.0:
        raise ValueError(f"{name}: the first key's root is where the clip starts")
    shared, ticks = [], set()
    for key in (key for key in keys if 'share' in key):
        tick = key['tick']
        beside = [(a, b) for a, b in zip(filled, filled[1:]) if a['tick'] < tick < b['tick']]
        if not beside:
            raise ValueError(f"{name}: a key with a share at tick {tick} isn't between two that have none")
        (a, b), = beside
        if not 0 <= key['share'] <= 1:
            raise ValueError(f"{name}: share {key['share']} at tick {tick} outside 0..1")
        if tick in ticks:
            raise ValueError(f'{name}: two keys with a share at tick {tick}')
        if any(b['carried']):
            raise ValueError(f"{name}: a key with a share at tick {tick}, where the feet are carried to tick "
                             f"{b['tick']}")
        at = at_tick(filled, tick)
        if 'leaves' in at:
            raise ValueError(f"{name}: a key with a share at tick {tick}, where the left hand's grasp of {b['grasp']} "
                             "ticks lets go or takes hold")
        now = {field: value for field, value in at.items() if field in DEFAULTS}
        now.update({field: lerp(a[field], b[field], key['share']) for field in BODY}, ease='Linear', grasp=b['grasp'])
        now.update({field: value for field, value in key.items() if field != 'share'})
        shared.append(now)
        ticks.add(tick)
    every = sorted(filled + shared, key=lambda key: key['tick'])
    return every[:1] + [dict(b, ease='Linear') if a['tick'] in ticks and b['tick'] not in ticks else b
                        for a, b in zip(every, every[1:])]


def blend(a, b, share):
    """`a` toward `b`: vectors by direction, everything else straight."""
    out = {}
    for field, value in a.items():
        other = b.get(field)
        if field in ('ease', 'tick', 'dense', 'path'):
            out[field] = value
        elif value is None or other is None:
            if field == 'hold':
                # A hand lets go of the weapon as a blend starts and takes it again as it ends.
                out[field] = value if share <= 0 else other if share >= 1 else None
            elif field == 'reach' and value is None and share > 0:
                out[field] = other
            else:
                out[field] = value if share < 1 else other
        elif field == 'hold':
            out[field] = value + (other - value) * share
        elif field == 'aim' and dot(norm(value), norm(other)) <= -1 + 1e-12:
            # A half turn has no unique plane. Sweep toward the model's left, or up for a lateral aim.
            start = norm(value)
            side = norm(reject(X if abs(start[0]) < .9 else Y, start))
            angle = math.pi * share
            out[field] = add(mul(start, math.cos(angle)), mul(side, math.sin(angle)))
        elif field in VECTORS:
            out[field] = norm(lerp(value, other, share))
        elif isinstance(value, tuple):
            out[field] = lerp(value, other, share)
        else:
            out[field] = value + (other - value) * share
    return out


def at_tick(keys, tick):
    for a, b in zip(keys, keys[1:]):
        if a['tick'] <= tick <= b['tick']:
            u = (tick - a['tick']) / (b['tick'] - a['tick'])
            share = weight(b['ease'], u)
            key = blend(a, b, share)
            for field, high in zip(('left_foot', 'right_foot'), b['carried']):
                x, z, lift, *turned = key[field]
                key[field] = (x, z, lift + high * 4 * share * (1 - share), *turned)
            if key['hold'] is None and a['hold'] is not b['hold']:
                # Between a key that holds the weapon and one that doesn't.
                free, held, since = (a, b, b['tick'] - tick) if a['hold'] is None else (b, a, tick - a['tick'])
                key['elbow_l'] = norm(free['elbow_l'])
                if since < b['grasp']:
                    share = weight('Smooth', since / b['grasp'])
                    key['leaves'] = (held['hold'], share)
                    key['elbow_l'] = norm(lerp(held['elbow_l'], free['elbow_l'], share))
            return key
    return dict(keys[-1])


# ---------------------------------------------------------------- solving a tick

def solve(rig, key):
    """A pose from a blended key, and the furthest any limb fell short of its target."""
    pose = Pose(rig)
    pose.hips = key['hips']
    for bone, field in (('Hips', 'pelvis'), ('Spine', 'spine'), ('Chest', 'chest'), ('Head', 'head')):
        pose.turns[bone] = turn(*key[field])
    pose.fk()
    miss = 0.0
    root, root_turn = key['root'], key['turn']
    for side, field, lean in (('Left', 'left_foot', key['knees'][0]), ('Right', 'right_foot', key['knees'][1])):
        x, z, lift, foot_yaw, pitch = key[field]
        place = yaw((x - root[0], 0.0, z - root[1]), -root_turn)
        target = (place[0], rig.rest[side + 'Foot'][1] + lift, place[2])
        facing = foot_yaw - root_turn
        sign = 1 if side == 'Left' else -1
        pole = add(yaw(Z, facing), (sign * lean, 0.0, 0.0))
        miss = max(miss, pose.chain('Leg', side, target, pole, qrot(pose.rot['Hips'], Z)))
        pose.set_world(side + 'Foot', turn(pitch, facing, 0))
        pose.set_world(side + 'Toes', turn(0, facing, 0))
    if key['grip'] is not None:
        miss = max(miss, hold(pose, 'Right', key['grip'], key['aim'], top(key), key['elbow'], key['twist'],
                              key['slant']))
        if key['hold'] is not None:
            miss = max(miss, hold(pose, 'Left', left_grip(pose, key), key['aim'], top(key), key['elbow_l'],
                                  key['twist_l'], key['slant_l']))
    if key['reach'] is not None and key['hold'] is None:
        elbow, fallback = key['elbow_l'], qrot(pose.rot['Chest'], (0, -.8, -.4))
        if 'leaves' in key:
            shaft, share = key['leaves']
            grip = left_grip(pose, dict(key, hold=shaft))
            hold(pose, 'Left', grip, key['aim'], top(key), elbow, key['twist_l'], key['slant_l'])
            place, hand = pose.pos['LeftHand'], pose.rot['LeftHand']
            pose.chain('Arm', 'Left', place, elbow, fallback)
            turned = slerp(qmul(qinv(pose.rot['LeftLowerArm']), hand), QI, share)
            # The hand swings about the shoulder, as a straight way could take it through the chest.
            shoulder = pose.pos['LeftUpperArm']
            start, end = sub(place, shoulder), sub(key['reach'], shoulder)
            swing = qaxis(norm(cross(start, end)), angle_between(start, end) * share)
            out = length(start) + (length(end) - length(start)) * share
            reach = add(shoulder, mul(qrot(swing, norm(start)), out))
            miss = max(miss, pose.chain('Arm', 'Left', reach, elbow, fallback))
            turn_forearm(pose, 'Left', qnorm(qmul(pose.rot['LeftLowerArm'], turned)))
        else:
            miss = max(miss, pose.chain('Arm', 'Left', key['reach'], elbow, fallback))
            pose.set_world('LeftHand', pose.rot['LeftLowerArm'])
    return pose, miss


def top(key):
    """What the weapon's top is drawn toward, and a hand's turn on its shaft measured from."""
    return key['roll'] if key['face'] is None else key['face']


def left_grip(pose, key):
    """Where the left hand holds the weapon, which is where the right hand has put it."""
    slot, _ = pose.slot('Right')
    return add(slot, mul(norm(key['aim']), key['hold']))


def hold(pose, side, point, aim, roll, elbow, twist=None, slant=0.0):
    """Puts a hand's slot at `point` on a weapon along `aim`, its top toward `roll`: the hand turned `twist`
    degrees about the shaft from there, and `slant` across it."""
    rotation = grip_rotation(aim, roll)
    if twist is not None:
        rotation = qnorm(qmul(qaxis(norm(aim), twist), rotation))
        rotation = qnorm(qmul(rotation, qaxis(Y, -slant if side == 'Left' else slant)))
    wrist = sub(point, qrot(rotation, pose.rig.slot[side]))
    sign = 1 if side == 'Left' else -1
    miss = pose.chain('Arm', side, wrist, elbow, qrot(pose.rot['Chest'], (sign * .5, -.8, -.43)))
    if twist is not None:
        turn_forearm(pose, side, rotation)
        return miss
    lower, hand = side + 'LowerArm', side + 'Hand'
    axis = norm(sub(pose.pos[hand], pose.pos[lower]))
    pose.set_world(lower, forearm_twist(pose.rot[lower], rotation, axis, share=.6))
    pose.set_world(hand, rotation)
    return miss


def turn_forearm(pose, side, rotation, share=2 / 3):
    """Turns a hand to `rotation`, and its forearm by `share` of the hand's turn about it, whatever that is:
    the rest is the wrist's. [`forearm_twist`] gives less past a quarter turn, for a hand that may pass a half."""
    lower, hand = side + 'LowerArm', side + 'Hand'
    axis = norm(sub(pose.pos[hand], pose.pos[lower]))
    relative = qmul(rotation, qinv(pose.rot[lower]))
    turned = math.degrees(2 * math.atan2(dot(relative[:3], axis), relative[3]))
    pose.set_world(lower, qnorm(qmul(qaxis(axis, share * ((turned + 180) % 360 - 180)), pose.rot[lower])))
    pose.set_world(hand, rotation)


def wrist(pose, side):
    """How a hand sits on its forearm, in degrees: bent toward the palm, bent toward the thumb, and turned
    about the forearm from where the elbow's hinge leaves it, the thumb to the front with the arm out."""
    upper, lower, hand = (side + bone for bone in ('UpperArm', 'LowerArm', 'Hand'))
    rest = norm(sub(pose.rig.rest[hand], pose.rig.rest[lower]))
    above = norm(sub(pose.pos[lower], pose.pos[upper]))
    forearm = norm(sub(pose.pos[hand], pose.pos[lower]))
    seen = qrot(qinv(pose.rot[hand]), forearm)
    bend = math.degrees(math.acos(max(-1.0, min(1.0, dot(seen, rest)))))
    across = reject(seen, rest)
    toward = mul(across, bend / (length(across) or 1.0))
    # The forearm as the elbow alone would turn it. A straight arm's hinge is the upper arm's.
    hinge = HINGES['Arm'][side]
    axis = cross(above, forearm)
    axis = norm(axis) if length(axis) > 1e-6 else qrot(pose.rot[upper], hinge)
    turned = qmul(qinv(between_frames(frame(rest, hinge), frame(forearm, axis))), pose.rot[hand])
    twist = math.degrees(2 * math.atan2(dot(turned[:3], rest), turned[3]))
    return toward[1], -toward[2], (twist + 180) % 360 - 180


def arm(pose, side):
    """How an arm that holds something is bent, in degrees: [`wrist`]'s three, and its elbow from straight."""
    upper, lower, hand = (pose.pos[side + bone] for bone in ('UpperArm', 'LowerArm', 'Hand'))
    return *wrist(pose, side), angle_between(sub(lower, upper), sub(hand, lower))


def past(bent):
    """How many degrees the worst joint of [`arm`]'s four is past what a person's does, under 0 if none is."""
    flex, lean, turned, fold = bent
    return max(flex - PALM, -flex - BACK, lean - THUMB, -lean - LITTLE, abs(turned) - TURNED, fold - FOLDED)


def strain(bent):
    """[`arm`]'s worst joint, as a share of how far a person's goes."""
    flex, lean, turned, fold = bent
    return max(flex / PALM, -flex / BACK, lean / THUMB, -lean / LITTLE, abs(turned) / TURNED, fold / FOLDED)


def ball(rotation, along, middle):
    """How a joint that turns every way stands, in degrees, as `sapphire_body::Turn` has it: a bone that rests `along`
    is swung from the `middle` of where it goes in two parts, the first about its side to side (front to back, of one
    that lies so), and turned about itself."""
    across = norm(reject(X if abs(middle[0]) < .7 else Z, middle))
    to_middle = between(along, middle)
    turned = qmul(qinv(to_middle), rotation)
    axis, first = along, qrot(qinv(to_middle), across)
    if turned[3] < 0:
        turned = tuple(-part for part in turned)
    about = dot(turned[:3], axis)
    twist, size = 2 * math.atan2(about, turned[3]), math.hypot(about, turned[3])
    swing = turned if size < 1e-9 else qmul(turned, (*mul(axis, -about / size), turned[3] / size))
    sine = length(swing[:3])
    each = 2 * math.atan2(sine, swing[3]) / sine if sine > 1e-9 else 2.0
    parts = dot(swing[:3], first) * each, dot(swing[:3], cross(axis, first)) * each, twist
    return tuple(math.degrees(part) for part in parts)


def between(a, b):
    """The least turn that takes the unit `a` to the unit `b`."""
    return qnorm((*cross(a, b), 1 + dot(a, b)))


def shoulder(pose, side):
    """How an upper arm stands against the chest, by [`ball`]: swung from out to its side and a little forward."""
    upper, rest = side + 'UpperArm', pose.rig.rest
    ahead = math.radians(SHOULDER_AHEAD)
    middle = (math.copysign(math.cos(ahead), rest[upper][0]), 0.0, math.sin(ahead))
    return ball(qmul(qinv(pose.rot['Chest']), pose.rot[upper]), norm(sub(rest[side + 'LowerArm'], rest[upper])), middle)


def ankle(pose, side):
    """How a foot stands against its shin, by [`ball`]: its toes down, then aside, then turned about its length."""
    foot, rest = side + 'Foot', pose.rig.rest
    along = norm(sub(rest[side + 'Toes'], rest[foot]))
    return ball(qmul(qinv(pose.rot[side + 'LowerLeg']), pose.rot[foot]), along, along)


def outside(stands, swing, twist):
    """How many degrees a [`ball`] joint is past its furthest, 0 if it isn't. `swing` is the least and the most of each
    of its two parts, which bound an ellipse, and `twist` of its turn."""
    first, second, turned = stands
    share = math.hypot(*(part / (most if part > 0 else least) for part, (least, most) in zip((first, second), swing)))
    out = math.hypot(first, second) * (1 - 1 / share) if share > 1 else 0.0
    least, most = twist
    # A turn past the far side of a half counts from the nearer bound.
    return max(out, min(max(0.0, least - way, way - most) for way in (turned - 360, turned, turned + 360)))


def wrenched(pose, side):
    """How many degrees an arm's shoulder and a leg's ankle are past the furthest that a clip may take them."""
    left = side == 'Left'
    up, down, sole_in, sole_out = (most + ACROBAT for most in (SHOULDER_UP, SHOULDER_DOWN, SOLE_IN, SOLE_OUT))
    # A shoulder's middle is already forward of straight out, which its swing ahead is counted from.
    swing = (-FARTHEST, FARTHEST), (-FARTHEST, SHOULDER_SWING + ACROBAT - SHOULDER_AHEAD)
    return {
        'shoulder': outside(shoulder(pose, side), swing, (-up, down) if left else (-down, up)),
        'ankle': outside(ankle(pose, side), ((-TOES_UP - ACROBAT, TOES_DOWN + ACROBAT), (-FOOT_ASIDE, FOOT_ASIDE)),
                         (-sole_in, sole_out) if left else (-sole_out, sole_in)),
    }


def haste(before, now, side):
    """How far an arm goes from one tick's pose to the next's: its elbow in metres, then its forearm's turn and its
    wrist's bend in degrees."""
    a, b = arm(before, side), arm(now, side)
    elbow = side + 'LowerArm'
    return (length(sub(now.pos[elbow], before.pos[elbow])), abs((b[2] - a[2] + 180) % 360 - 180),
            math.hypot(b[0] - a[0], b[1] - a[1]))


def depth(pose, side, bodies):
    """How deep an arm's middle goes in the body from the elbow to near the wrist, in metres, 0 or less if it stays
    out. Each of `bodies` is a stretch of the chest's own height, from its joint, that is an ellipse across: half its
    width, half its depth, its low end and its high one."""
    elbow, hand = pose.pos[side + 'LowerArm'], pose.pos[side + 'Hand']
    deepest = -math.inf
    for along in (0, .25, .5, .75):
        x, y, z = qrot(qinv(pose.rot['Chest']), sub(lerp(elbow, hand, along), pose.pos['Chest']))
        for wide, thick, low, high in bodies:
            if low < y < high:
                deepest = max(deepest, (1 - math.hypot(x / wide, z / thick)) * thick)
    return deepest


# ---------------------------------------------------------------- a search for the grips
#
# A help for a person writing a figure's keys: which way a hand might hold the shaft at a key, and with which elbow.
# What they choose goes in the key. `elbow.py` is for a hand whose hold is settled, and finds its elbow alone.

def grips_at(rig, key, side):
    """Every way a hand could hold the weapon at a key: `(strain, twist, slant, elbow, seen)`, for hands turned
    about the shaft by 15 degrees and laid across it by 20, and elbows swung about the line from shoulder to
    grip by 20. `strain` is [`strain`]'s, and `seen` is [`arm`]'s four and where the elbow is from the
    shoulder. Ways that put the elbow or the forearm in the body, or the elbow past the middle or over both the
    shoulder and the grip, are left out."""
    pose, _ = solve(rig, key)
    out = 1.0 if side == 'Left' else -1.0
    point = left_grip(pose, key) if side == 'Left' else key['grip']
    shoulder, chest = pose.pos[side + 'UpperArm'], pose.pos['Chest']
    from_chest = qinv(pose.rot['Chest'])
    # The body as deep as two thirds of its width, which is from shoulder to shoulder.
    half = abs(rig.rest[side + 'UpperArm'][0])
    line = norm(sub(point, shoulder))
    down = norm(reject((0.0, -1.0, 0.0), line))
    outward = cross(line, down)
    if dot(outward, qrot(pose.rot['Chest'], (out, 0.0, 0.0))) < 0:
        outward = mul(outward, -1.0)
    found = []
    for twist, slant, swing in product(range(0, 360, 15), range(-10, 71, 20), range(-60, 181, 20)):
        turned = math.radians(swing)
        pole = add(mul(down, math.cos(turned)), mul(outward, math.sin(turned)))
        miss = hold(pose, side, point, key['aim'], top(key), pole, float(twist), float(slant))
        elbow, hand = pose.pos[side + 'LowerArm'], pose.pos[side + 'Hand']
        if miss > .01 or elbow[1] > max(shoulder[1], point[1]) - .02:
            continue
        inside = False
        for place in (elbow, lerp(elbow, hand, .5)):
            x, _, z = qrot(from_chest, sub(place, chest))
            inside |= (x / half)**2 + (z / (half * 2 / 3))**2 < 1 or (place == elbow and x * out < 0)
        if not inside:
            bent = arm(pose, side)
            found.append((strain(bent), float(twist), float(slant), pole, (*bent, sub(elbow, shoulder))))
    return found


def apart(a, b):
    """How different two ways of [`grips_at`] are: 1 for a hand turned a quarter, or an elbow moved 25 cm."""
    return (abs((a[1] - b[1] + 180) % 360 - 180) + abs(a[2] - b[2])) / 90 + length(sub(a[4][4], b[4][4])) / .25


def grips(rig, clip, side, near=.25, kept=160):
    """For each key with this hand on the weapon, in runs: `(tick, chosen, others)`, the ways to hold it that
    strain least over the run while staying `near` the keys beside them, and the key's own best few."""
    runs, run = [], []
    for key in keys_of(rig, clip.keys, clip.name):
        if key['grip'] is None or (side == 'Left' and key['hold'] is None):
            runs, run = runs + [run], []
            continue
        # An elbow by the ribs before one held out.
        ways = [(way[0] + .3 * max(0.0, 1 + way[4][4][1] / rig.length(side + 'UpperArm', side + 'LowerArm')), way)
                for way in grips_at(rig, key, side)]
        ways.sort(key=lambda way: way[0])
        if ways:
            run.append((key['tick'], ways[:kept]))
    chosen = []
    for run in (run for run in runs + [run] if run):
        table = [[(cost, None) for cost, _ in run[0][1]]]
        for (start, before), (end, now) in zip(run, run[1:]):
            # A hand that has little time to turn turns less.
            hurry = near * max(1.0, 8 / (end - start))
            table.append([min((table[-1][i][0] + hurry * apart(old, way) + cost, i)
                              for i, (_, old) in enumerate(before)) for cost, way in now])
        at = min(range(len(table[-1])), key=lambda i: table[-1][i][0])
        path = []
        for (tick, ways), costs in zip(reversed(run), reversed(table)):
            others = []
            for _, way in ways:
                if len(others) < 3 and all(apart(way, other) > .5 for other in [ways[at][1], *others]):
                    others.append(way)
            path.append((tick, ways[at][1], others))
            at = costs[at][1]
        chosen += reversed(path)
    return chosen


def print_grips(rig, clip):
    """Prints what each key's hands do now, and what [`grips`] would choose, for a person to choose from."""
    for side, twist, slant, elbow in (('Right', 'twist', 'slant', 'elbow'), ('Left', 'twist_l', 'slant_l', 'elbow_l')):
        keys = {key['tick']: key for key in keys_of(rig, clip.keys, clip.name)}
        for tick, chosen, others in grips(rig, clip, side):
            key = keys[tick]
            pose, _ = solve(rig, key)
            bent = arm(pose, side)
            now = (strain(bent), key[twist] or 0.0, key[slant], key[elbow],
                   (*bent, sub(pose.pos[side + 'LowerArm'], pose.pos[side + 'UpperArm'])))
            print(f'{clip.name} {tick}, {side.lower()} hand')
            for label, way in (('now', now), ('choose', chosen), *(('or', way) for way in others)):
                worst, turned, across, pole, (flex, lean, forearm, fold, place) = way
                pole = ', '.join(f'{v:.2f}' for v in norm(pole))
                place = ', '.join(f'{v * 100:.0f}' for v in place)
                print(f'  {label:6} {worst:.2f}: {twist}={turned:.0f}, {slant}={across:.0f}, {elbow}=({pole}): bend '
                      f'{flex:.0f}, lean {lean:.0f}, forearm {forearm:.0f}, elbow {fold:.0f} at ({place}) cm')


# ---------------------------------------------------------------- a clip

class Clip:
    """A clip by its keys: `ticks` long, holding its last key, a key every `step` ticks between those
    authored and every tick through a key's `dense` span."""

    def __init__(self, name, description, ticks, keys, step=2):
        self.name, self.description, self.ticks, self.keys, self.step = name, description, ticks, keys, step


def authored_ticks(clip, path=False):
    """Keys shared by the clip and weapon path, including every tick of a dense span. A key with `path=False`,
    which only leads the pose between two blows, is the clip's alone."""
    ticks = set()
    for key in clip.keys:
        if path and not key.get('path', True):
            continue
        start, span = key['tick'], key.get('dense', 0)
        if not 0 <= start <= clip.ticks:
            raise ValueError(f'{clip.name}: key at {start} outside 0..{clip.ticks}')
        if not isinstance(span, int) or not 0 <= span <= clip.ticks - start:
            raise ValueError(f'{clip.name}: dense span {span} at tick {start} outside 0..{clip.ticks}')
        ticks.update(range(start, start + span + 1))
    return ticks


def sample(rig, clip):
    keys = keys_of(rig, clip.keys, clip.name)
    ticks = authored_ticks(clip) | set(range(0, keys[-1]['tick'] + 1, clip.step))
    # Every tick a hand takes to let go or take hold.
    ticks |= {tick for tick in range(keys[-1]['tick']) if 'leaves' in at_tick(keys, tick)}
    samples = []
    for tick in sorted(ticks):
        key = at_tick(keys, tick)
        pose, miss = solve(rig, key)
        samples.append((tick, key, pose, miss))
    return samples


def soles(rig, pose):
    """The lowest point under each foot, from the ankle and the toes."""
    lows = []
    for side in ('Left', 'Right'):
        lows.append(min(pose.pos[side + 'Foot'][1], pose.pos[side + 'Toes'][1]) + rig.sole)
    return lows


def check(rig, clip, samples, verbose=False):
    """Warnings: a limb short of its target by over 2 cm, a sole under the ground."""
    problems = []
    for tick, key, pose, miss in samples:
        if miss > .02:
            problems.append(f'{clip.name} tick {tick}: a limb is {miss * 100:.1f} cm short')
        low = min(soles(rig, pose))
        if low < -.015:
            problems.append(f'{clip.name} tick {tick}: a sole is {-low * 100:.1f} cm under the ground')
        if verbose:
            slot, _ = pose.slot('Right')
            print(f'{clip.name} {tick:4}: hips {pose.pos["Hips"][1]:.3f} slot ({slot[0]:.2f}, {slot[1]:.2f}, {slot[2]:.2f})')
    return problems


def number(value):
    return f'{value:.4f}'.rstrip('0').rstrip('.') if abs(value) >= .00005 else '0'


def angle(value):
    """Both signs of a half turn describe the same rotation."""
    text = number(value)
    return '180' if text == '-180' else text


def same_pose(made, held):
    """Allow libm rounding at four decimals and either sign of an existing half-turn axis."""
    # The writer uses x/y/z fields only for joint angles. Never wrap translations or tick numbers.
    half_turn = re.compile(r'(\b[xyz]: )-180(?=[,)])')
    made = half_turn.sub(r'\g<1>180', made)
    held = half_turn.sub(r'\g<1>180', held)
    if made == held:
        return True
    numeric = re.compile(r'(-?\d+(?:\.\d+)?)')
    actual, expected = numeric.split(made), numeric.split(held)
    return (actual[::2] == expected[::2] and
            all(abs(float(a) - float(b)) <= 2e-4 for a, b in zip(actual[1::2], expected[1::2])))


def euler_text(rotation):
    return ', '.join(f'{axis}: {angle(v)}' for axis, v in zip('xyz', to_euler(rotation)))


def slot_turn(pose, key):
    """The right hand's slot turned back by what its hand turns on the shaft, so the weapon stays as the key
    has it: along `aim`, its top toward `roll`, or `face` if it has one."""
    return qnorm(qmul(qinv(pose.rot['RightHand']), grip_rotation(key['aim'], top(key))))


def ron(tool, clip, samples):
    turns_slot = any(key['twist'] is not None for _, key, _, _ in samples)
    travels = any(key['root'] != (0.0, 0.0) or key['turn'] != 0.0 for _, key, _, _ in samples)
    lines = [
        f'// Generated by tools/motion/{tool} --write.',
        '// ' + clip.description,
        '(',
        '    type: "sapphire::pipeline::KeyPoseClip",',
        '    version: 1,',
        '    data: (',
        f'        ticks: {clip.ticks},',
        '        keys: [',
    ]
    for tick, key, pose, _ in samples:
        head = f'            (tick: {tick}, ease: Linear, hips: ({", ".join(number(v) for v in pose.hips)})'
        if travels:
            head += f', root: ({number(key["root"][0])}, 0, {number(key["root"][1])}), root_turn: {number(key["turn"])}'
        lines.append(head + ', pose: {')
        values = []
        for bone, rotation in pose.turns.items():
            values.append(f'{bone}: ({euler_text(rotation)}),')
        for i in range(0, len(values), 2):
            lines.append('                ' + ' '.join(values[i:i + 2]))
        joints = f', joints: {{"handslot.r": ({euler_text(slot_turn(pose, key))})}}' if turns_slot else ''
        lines.append(f'            }}{joints}),')
    lines.extend(['        ],', '    ),', ')', ''])
    return '\n'.join(lines)


def meta(rig_id, figure, name):
    clip_id = uuid.uuid5(uuid.UUID(rig_id), f'{figure}/{name}')
    return f'''(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "{clip_id}",
        importer: KeyPose((
            rig: "{rig_id}",
        )),
    ),
)
'''


def root_key(tick, place):
    x, z, yaw = place
    yaw_text = f', yaw: {number(yaw)}' if yaw else ''
    return f'(at: {tick}, offset: ({number(x)}, 0.0, {number(z)}){yaw_text}),'


def motion(clip, samples, weapon):
    """A move's `motion` for a clip, in `.moves.ron`'s words: the root where a key moves it, and the
    weapon's hit path at each authored key and every tick of a dense span. `weapon` is the path's name
    and how far along the weapon from the slot its middle is; the path's +Y runs along the weapon, and
    its top faces `roll` however the hand turns the shaft."""
    name, along = weapon
    ticks = authored_ticks(clip, path=True)
    ticks.add(samples[-1][0])
    root, path, last, held = [], [], None, None
    for tick, key, pose, _ in samples:
        if tick not in ticks:
            continue
        place = (key['root'][0], key['root'][1], math.radians(key['turn']))
        if place != last and tick > 0:
            # A move goes straight from key to key, so a root that stood still needs the tick it leaves at.
            if held:
                root.append(root_key(held, last))
            root.append(root_key(tick, place))
        held = tick if place == last else None
        last = place
        slot, rotation = pose.slot('Right')
        if key['twist'] is not None:
            rotation = grip_rotation(key['aim'], key['roll'])
        point = add(slot, mul(qrot(rotation, Z), along))
        rotation = qnorm(qmul(rotation, (math.sin(math.pi / 4), 0.0, 0.0, math.cos(math.pi / 4))))
        offset = ', '.join(number(v) for v in point)
        turn_text = ', '.join(number(v) for v in rotation)
        path.append(f'(at: {tick}, offset: ({offset}), rotation: ({turn_text})),')
    lines = [f'// {clip.name}: {clip.ticks} ticks', 'root: [', *('    ' + line for line in root), '],']
    lines += ['paths: [', f'    (name: "{name}", keys: [', *('        ' + line for line in path), '    ]),', '],']
    return '\n'.join(lines)


def main(tool, figure, rig_id, clips, description, weapon=None, folder=None, model=None):
    """Checks every clip, and writes each with `--write`: `figure` is the folder under
    `content/combat/` and its model's stem, unless `folder` names another under the repository and
    `model` the model whose rest it poses. With `--motion`, prints each clip's root and its weapon's
    hit path (`weapon`, as [`motion`] takes it) for its move in `<figure>.moves.ron`. With `--grips`, prints
    [`grips`]'s choices and writes nothing."""
    parser = argparse.ArgumentParser(description=description)
    parser.add_argument('clips', nargs='*', help='only these clips')
    parser.add_argument('--write', action='store_true', help='write the key-pose documents and their sidecars')
    parser.add_argument('--motion', action='store_true', help="print each clip's move motion: root and hit path")
    parser.add_argument('--grips', action='store_true',
                        help='print how each hand could hold the weapon, straining least')
    parser.add_argument('-v', '--verbose', action='store_true', help='print each sample')
    args = parser.parse_args()
    unknown = set(args.clips) - {clip.name for clip in clips}
    if unknown:
        parser.error(f"unknown clips: {', '.join(sorted(unknown))}")
    folder = REPO / (folder or f'content/combat/{figure}')
    rig = Rig(REPO / model if model else folder / f'{figure}.glb')
    problems = []
    for clip in clips:
        if args.clips and clip.name not in args.clips:
            continue
        if args.grips:
            print_grips(rig, clip)
            continue
        samples = sample(rig, clip)
        if args.motion and weapon is not None:
            print(motion(clip, samples, weapon))
        problems += check(rig, clip, samples, args.verbose)
        path = folder / f'{clip.name}.keypose.ron'
        for file, contents in ((path, ron(tool, clip, samples)), (path.with_suffix('.ron.meta'), meta(rig_id, figure, clip.name))):
            if file.exists():
                held = file.read_text(encoding='utf-8')
                if held == contents or (file == path and same_pose(contents, held)):
                    continue
            if not args.write:
                parser.exit(1, f'{file.name} differs; run {tool} --write\n')
            file.write_text(contents, encoding='utf-8')
    for problem in problems:
        print('warning:', problem)
