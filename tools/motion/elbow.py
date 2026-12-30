"""Where a sword arm's elbow goes, once a move says where its hand is.

A move authors the hand: where it holds the sword, the blade's line and its edge. With those fixed the arm has
one freedom left, the elbow's swing about the line from the shoulder to the wrist, and the move names only a wish
for it. An elbow in the wrong place leaves the hand turned half round on its upper arm, which no forearm does.

[`settle`] keeps every tick's hand where it was drawn, to a micron, and swings the elbow toward a person's range: the
forearm's whole turn, the wrist and the shoulder. The swing is as little as one smooth curve along the clip allows. An
elbow deeper in the ribs than it was, or in the floor, has a price as each limit has, and the cheapest curve may pay
some of it. A clip whose arms stay within the widest a clip may go is left alone.

`figure_pose.grips` answers another question, for a person at work: how a hand might hold a shaft at one key, turned and
laid across it. Its choice is written in the key. Here the hold is the key's, and only the elbow is free.
"""
import copy
import math

from joint_limits import ACROBAT, BACK, LITTLE, PALM, SHOULDER_DOWN, SHOULDER_SWING, SHOULDER_UP, THUMB, TURNED
from pose import (
    ORDER, REST, RIG, add, angle_between, between_frames, body_capsules, cross, dot, frame, length,
    limb_vectors, mul, norm, qaxis, qinv, qmul, qnorm, qrot, reject, segment_distance, slerp, sub, to_euler, turn,
    weight,
)

# The most of the whole turn a hand takes on its forearm: what it does in the guard. The forearm takes the rest.
HAND_SHARE = 38.5
# What a degree costs: past the range, near the widest, of swing from the authored elbow, and of swing a tick.
PAST, NEAR, WISH, STEP = 12.0, 1.0, 60.0, 9.0
STEP_GRID, FARTHEST = 5, 120
FOREARM_RADIUS = 0.035
# Decimals of a degree in a settled document, and one more of a metre: a sword's tip moves a micron.
PLACES = 5


def turn_about(q, axis):
    return (math.degrees(2 * math.atan2(dot(q[:3], axis), q[3])) + 180) % 360 - 180


class Arm:
    """One arm's rest frame."""

    def __init__(self, side):
        self.side, self.sign = side, 1.0 if side == 'Left' else -1.0
        name = side.lower()
        thumb = sub(RIG[name + 'IndexProximal']['pos'], RIG[name + 'LittleProximal']['pos'])
        self.upper = sub(REST[side + 'LowerArm'], REST[side + 'UpperArm'])
        self.lower = sub(REST[side + 'Hand'], REST[side + 'LowerArm'])
        self.along_upper, self.along = norm(self.upper), norm(self.lower)
        self.hinge = cross(self.upper, thumb)
        self.thumb = norm(reject(thumb, self.along))
        palm = cross(self.thumb, self.along)
        self.palm = palm if palm[1] < 0 else mul(palm, -1.0)
        # The middle of a shoulder's reach: out to the side, 15 degrees forward.
        middle = math.radians(15)
        out = (self.sign * math.cos(middle), 0.0, math.sin(middle))
        over = cross(self.along_upper, out)
        self.middle = qaxis(over, math.degrees(math.atan2(length(over), dot(self.along_upper, out))))

    def read(self, shoulder, upper, lower, hand):
        """How far the arm goes past a person's range at each of its limits, and the forearm's whole turn, with +
        the palm up. All four are world rotations."""
        turned = turn_about(qmul(qinv(upper), lower), self.along) + turn_about(qmul(qinv(lower), hand), self.along)
        seen = qrot(qinv(hand), qrot(lower, self.along))
        bend, across = angle_between(seen, self.along), reject(seen, self.along)
        size = length(across) or 1.0
        palm, thumb = (-dot(across, way) / size * bend for way in (self.palm, self.thumb))
        reach = qnorm(qmul(qinv(self.middle), qmul(qinv(shoulder), upper)))
        swing = angle_between(qrot(reach, self.along_upper), self.along_upper)
        lift = -self.sign * turn_about(reach, self.along_upper)
        past = (palm - PALM, -palm - BACK, thumb - THUMB, -thumb - LITTLE, swing - SHOULDER_SWING,
                lift - SHOULDER_UP, -lift - SHOULDER_DOWN)
        return past, -self.sign * turned

    def solve(self, start, wrist, pole):
        a, b, _ = limb_vectors(start, self.upper, self.lower, wrist, pole, pole)
        axis = cross(a, b)
        return (between_frames(frame(self.upper, self.hinge), frame(a, axis)),
                between_frames(frame(self.lower, self.hinge), frame(b, axis)))


ARMS = {side: Arm(side) for side in ('Left', 'Right')}


def near(value, other):
    """`value` by whole turns, as near `other` as it goes."""
    return value - 360.0 * round((value - other) / 360.0)


def forearms_part(whole):
    """The part of a whole turn the forearm takes. Up to the guard's, what `pose.forearm_twist` gives it."""
    size = abs(whole)
    hand = size - 0.5 * math.degrees(math.sin(math.radians(size))) if size < 90 else HAND_SHARE
    return math.copysign(size - min(hand, HAND_SHARE), whole)


class Tick:
    """One tick's arm: its hand as authored, and the arm by the elbow's swing from where the move asked.

    `collar` turns the pose's collarbone first, and the hand stays."""

    def __init__(self, pose, side, collar=None):
        self.arm = ARMS[side]
        elbow, self.wrist, self.hand = pose.pos[side + 'LowerArm'], pose.pos[side + 'Hand'], pose.rot[side + 'Hand']
        if collar is not None:
            pose.turns[side + 'Shoulder'] = turn(*collar)
            pose.fk()
        self.start, self.shoulder = pose.pos[side + 'UpperArm'], pose.rot[side + 'Shoulder']
        line = norm(sub(self.wrist, self.start))
        self.out = norm(reject(sub(elbow, self.start), line))
        self.over = cross(line, self.out)
        self.torso = [part for part in body_capsules(pose) if part[0] == 'torso']
        self.seen = {}
        # What `cost` prices from: how deep in the body the elbow was authored, and the floor, or lower where one who
        # lies on it has the elbow lower. A price is no wall: her clips go up to 28 mm deeper.
        self.floor = min(elbow[1], FOREARM_RADIUS)
        self.depth = self.at(0.0)[3]

    def at(self, swing):
        """The arm's two rotations, its reading, how deep the elbow is in the body, and how far under the floor."""
        key = round(swing, 3)
        if key not in self.seen:
            angle = math.radians(swing)
            pole = add(mul(self.out, math.cos(angle)), mul(self.over, math.sin(angle)))
            upper, lower = self.arm.solve(self.start, self.wrist, pole)
            elbow = add(self.start, qrot(upper, self.arm.upper))
            inner = add(self.start, mul(sub(elbow, self.start), 0.6))
            outer = add(elbow, mul(sub(self.wrist, elbow), 0.6))
            depth = max(radius + FOREARM_RADIUS - segment_distance(a, b, p, q)
                        for a, b in ((inner, elbow), (elbow, outer)) for _, p, q, radius in self.torso)
            self.seen[key] = (upper, lower, self.arm.read(self.shoulder, upper, lower, self.hand), depth,
                               max(0.0, self.floor - elbow[1]))
        return self.seen[key]

    def put(self, pose, side, swing):
        """Gives `pose` the arm at this swing, its forearm and hand sharing the turn. The hand stays."""
        upper, lower, (_, whole), _, _ = self.at(swing)
        lower = qnorm(qmul(qaxis(qrot(lower, self.arm.along), -self.arm.sign * forearms_part(whole)), lower))
        pose.turns[side + 'UpperArm'] = qnorm(qmul(qinv(self.shoulder), upper))
        pose.turns[side + 'LowerArm'] = qnorm(qmul(qinv(upper), lower))
        pose.turns[side + 'Hand'] = qnorm(qmul(qinv(lower), self.hand))

    def cost(self, swing, whole):
        """`whole` is the forearm's turn at this swing, by the way the clip came to it."""
        _, _, (past, _), depth, under = self.at(swing)
        cost = (swing / WISH) ** 2 + (max(0.0, depth - max(0.0, self.depth)) / 0.01) ** 2 + (under / 0.002) ** 2
        for degrees in (*past, abs(whole) - TURNED):
            if degrees > 0:
                cost += (degrees / PAST) ** 2 + (max(0.0, degrees - ACROBAT + 5.0) / NEAR) ** 2
        return cost


def whole_turns(ticks):
    """The authored whole turn at every tick, followed along the clip and never wrapped."""
    turns = []
    for tick in ticks:
        turns.append(near(tick.at(0.0)[2][1], turns[-1] if turns else 0.0))
    return turns


def pinned(tick):
    """Whether an arm is within the widest where it was authored, so that a clip may start or end there."""
    past, whole = tick.at(0.0)[2]
    return max(*past, abs(whole) - TURNED) <= ACROBAT


def closes(move):
    """Whether a clip ends in the pose it starts in, as one that goes round does."""
    first, last = move.keys[0], move.keys[-1]
    return first['rounded'] == last['rounded'] and first['pose'].hips == last['pose'].hips


def swings(ticks, closed=False, given=None):
    """The elbow's swing at every tick, the cheapest curve through them. `closed` is a clip that ends as it starts,
    and `given` the swings already settled, by tick."""
    grid = list(range(-FARTHEST, FARTHEST + 1, STEP_GRID))
    middle, count = grid.index(0), len(ticks)
    # An end in range stays: other clips meet it there. One that isn't, in a clip that closes, goes round.
    fixed = {**{n: 0.0 for n in (0, count - 1) if pinned(ticks[n])}, **(given or {})}
    loops = closed and not fixed
    # A hand passing half a turn on its way is a hand on the other side of its forearm, so the turn
    # is followed outward from the authored elbow too.
    costs, turns = [], []
    for tick, start in zip(ticks, whole_turns(ticks)):
        turned = {middle: start}
        for way in (range(middle + 1, len(grid)), range(middle - 1, -1, -1)):
            held = start
            for n in way:
                held = turned[n] = near(tick.at(grid[n])[2][1], held)
        turns.append(turned)
        costs.append([tick.cost(swing, turned[n]) for n, swing in enumerate(grid)])
    for n, swing in fixed.items():
        costs[n] = [1e9 * abs(at - swing) for at in grid]
    # Three times round a loop, to keep the middle one, which has forgotten where it started.
    row = costs[:-1] * 3 + costs[-1:] if loops else costs
    best, came = [row[0]], []
    for now in row[1:]:
        last, froms, line = best[-1], [], []
        for n, swing in enumerate(grid):
            m = min(range(len(grid)), key=lambda m: last[m] + ((swing - grid[m]) / STEP) ** 2)
            froms.append(m)
            line.append(now[n] + last[m] + ((swing - grid[m]) / STEP) ** 2)
        best.append(line)
        came.append(froms)
    path = [min(range(len(grid)), key=lambda n: best[-1][n])]
    for froms in reversed(came):
        path.append(froms[path[-1]])
    path.reverse()
    if loops:
        path = path[count - 1:2 * count - 1]
        path[-1] = path[0]
    curve = [fixed.get(n, float(grid[at])) for n, at in enumerate(path)]

    # Off the grid: small steps, with a price on the curve's bends so the elbow doesn't tremble.
    def around(n, value):
        def get(k):
            if k == n or (loops and k % (count - 1) == n % (count - 1)):
                return value
            return curve[k % (count - 1)] if loops else curve[min(max(k, 0), count - 1)]
        whole = near(ticks[n].at(value)[2][1], turns[n][min(range(len(grid)), key=lambda m: abs(grid[m] - value))])
        total = ticks[n].cost(value, whole)
        for k in (n, n + 1):
            total += ((get(k) - get(k - 1)) / STEP) ** 2
        for k in (n - 1, n, n + 1):
            if loops or 0 < k < count - 1:
                total += ((get(k + 1) - 2 * get(k) + get(k - 1)) / (STEP / 3)) ** 2
        return total
    size = 4.0
    while size > 0.1:
        for _ in range(12):
            for n in range(count - 1 if loops else count):
                if n not in fixed:
                    curve[n] = min((curve[n], curve[n] - size, curve[n] + size), key=lambda v: around(n, v))
            if loops:
                curve[-1] = curve[0]
        size /= 2
    return curve


def written(pose):
    """A key's `pose` and what goes with it, to a settled document's places."""
    euler = {bone: to_euler(pose.turns[bone]) for bone in ORDER}
    return dict(pose=pose, euler=euler, places=PLACES,
                rounded={bone: turn(*(round(v, PLACES) for v in euler[bone])) for bone in ORDER})


def lift_collar(move, tick, side, collar, swing):
    """`move` with one key's arm carried another way behind its hand: the collarbone turned to `collar`, and the elbow
    swung by `swing` degrees. It is for a key whose ticks beside it are keys, where the elbow alone isn't enough."""
    made = copy.copy(move)
    at = next(n for n, key in enumerate(move.keys) if key['tick'] == tick)
    key = as_written(move.keys[at])
    made.keys = [*move.keys[:at], key, *move.keys[at + 1:]]
    pose = made.sample(tick)[0]
    Tick(pose, side, collar).put(pose, side, swing)
    pose.fk()
    key.update(written(pose))
    return made


def settle(move, like=()):
    """`move` with a key at every tick and its elbows settled, or `move` itself where both arms are in range.

    `like` are settled moves that share poses with this one, as where one hit goes on from another: a pose has one
    elbow, so this move takes theirs."""
    held = copy.copy(move)
    held.keys = [as_written(key) for key in move.keys]
    samples = [held.sample(t) for t in range(move.ticks + 1)]
    authored = [(pose.hips, dict(pose.turns)) for pose, _, _ in samples]
    given = {'Left': {}, 'Right': {}}
    for other in like:
        for t, at in enumerate(authored):
            for u in (u for u, theirs in enumerate(other.authored) if theirs == at):
                for side, swing in given.items():
                    if swing.setdefault(t, other.swings[side][u]) != other.swings[side][u]:
                        raise ValueError(f"{move.name}'s tick {t} is a pose {other.name} holds with two elbows")
    settled = {}
    for side in ('Left', 'Right'):
        ticks = [Tick(pose, side) for pose, _, _ in samples]
        widest = max(abs(tick.at(0.0)[2][1]) for tick in ticks)
        if widest > TURNED + ACROBAT or any(given[side].values()):
            settled[side] = ticks, swings(ticks, closes(move), given[side])
    if not settled:
        return move
    made = copy.copy(move)
    made.keys, made.authored = [], authored
    made.swings = {side: settled[side][1] if side in settled else [0.0] * len(samples) for side in given}
    keys = {key['tick']: key for key in move.keys}
    for t, (pose, root, root_turn) in enumerate(samples):
        for side, (ticks, curve) in settled.items():
            ticks[t].put(pose, side, curve[t])
        pose.fk()
        key = dict(keys.get(t) or {'say': '', 'L': None, 'R': None, 'knee_L': None, 'knee_R': None,
                                       'reach_errors': {}, **on_the_way(move, t)})
        key.update(tick=t, ease='Linear', strength=None, root=root, root_turn=root_turn, **written(pose))
        made.keys.append(key)
    return made


def as_written(key):
    """`key` with its places rounded as a document written by hand holds them, so nothing but the arm moves."""
    pose = copy.copy(key['pose'])
    pose.hips = tuple(round(v, 3) for v in pose.hips)
    return dict(key, pose=pose, root=tuple(round(v, 3) for v in key['root']), root_turn=round(key['root_turn'], 1))


def on_the_way(move, t):
    """The fingers and morphs that change across the segment `t` is in, as the cook has them there."""
    before = [key for key in move.keys if key['tick'] < t]
    after = next((key for key in move.keys if key['tick'] > t), None)
    if after is None:
        return dict(fingers={}, morphs={})
    share = weight(after['ease'], (t - before[-1]['tick']) / (after['tick'] - before[-1]['tick']), after['strength'])

    def changes(field, rest):
        for name, end in after.get(field, {}).items():
            start = next((key[field][name] for key in reversed(before) if name in key.get(field, {})), rest)
            if start != end:
                yield name, start, end
    return dict(
        fingers={name: to_euler(slerp(turn(*start), turn(*end), share))
                 for name, start, end in changes('fingers', (0, 0, 0))},
        morphs={name: start + (end - start) * share for name, start, end in changes('morphs', 0)})
