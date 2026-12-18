"""`player.moves.ron`'s numbers as this tool first wrote them: frame data, windows and combat numbers.

The file is theirs to change from there, in the timeline editor or by hand, so it's written only when asked,
and an edited file is replaced only when forced. See the README.

Its fighter's `movement` section isn't this tool's at all: it writes today's numbers into a file that has
none, and otherwise carries over what's there, word for word, forced or not. Tuning how a character moves
is no edit of what this owns.
"""
import difflib
import hashlib
import os
import sys
from functools import lru_cache

from pose import *

NUMBERS = 'player.moves.ron'
SIDECAR_ID = '6fc61cbc-8189-4b6d-a4a0-b0e09475c6ce'
IDS = {
    'light_1': '6d321a52-1aed-4279-bc32-a177b8fd81d4',
    'light_2': '0c4be2d4-4149-4852-80c5-109683aad3e1',
    'light_3': '5fe300c9-a4a3-4339-a556-7bc112f2bb59',
    'dash_attack': '997ddfa0-e2bf-4887-94dd-e8f51cb6e958',
    'dodge': '9b5f353a-2c97-45c7-a70f-bcab216de811',
    'skill': '9491f5d1-0c11-45c9-8139-8f54918b25f6',
    'ultimate': '9f178fb9-f64d-4d78-9854-2fb5fed80dd9',
}


def blade_socket():
    rest = tuple(RIG['rightHand']['rot'])
    middle = add(GRIP_R, mul(BLADE_R, BLADE_LENGTH * 0.5))
    offset = qrot(qinv(rest), middle)
    q0 = from_basis(cross(BLADE_R, EDGE_R), BLADE_R, EDGE_R)
    rotation = qnorm(qmul(qinv(rest), q0))
    if rotation[3] < 0:
        rotation = tuple(-c for c in rotation)
    return offset, rotation


_offset, _rotation = blade_socket()

HEADER = """// The player's moves (M2 O3): frame data in 60 Hz ticks, for a character with a blade in its right
// hand. Zenless Zone Zero's rhythm is the target: a press moves the character within three ticks, a cut
// lands inside an eighth of a second, a string flows as fast as the player presses, and a dodge gets out
// of nearly anything. These are tuning values, made to be changed by the feel reviews.
//
// Each move plays the clip of its name beside this file (`light_1.keypose.ron`), and a cook bakes its
// root motion and its blade from that clip. One tick of a move is one tick of its clip, so a change to a
// move's length is a change to its clip's too. Windows move freely inside it.
//
// `blade` is a socket on the right hand: the middle of a 0.9 m blade leaving the fist on the thumb side,
// 22 degrees toward the fingers, its +Y running grip to tip. A hit is a capsule along it, and the sandbox
// draws `sword.glb` there.
//
// Written by tools/motion/moves.py --write-numbers, which won't replace edits made here unless forced.
//
// E3 hangs effects on the cues: `swing` is the blade starting to cut, and `step`, `skid` and
// `finisher_land` a foot taking the weight. The combat numbers are first guesses for Feel review 2, on
// the scale `warrior.moves.ron` was tuned to: the three-hit string does 28 damage and 36 poise.
//
// The five moves after those are what a hit forces (M2 G6). They have no clip of their own: the
// character's graph draws them from its reactions and deaths, and they stand still while it does.
//
// After those comes a party's swap-in assist (M2 G7), on the dash attack's clip, and `swap` is the press
// that brings it. Only a party reads either: with no party, the button does nothing.
//
// Then the ultimate (M3 Q3b), on `Ultimate`: the finisher's chop made a ceremony, beneath the cinematic
// it names. Every fight that loads these moves loads `ultimate.timeline.ron`, beside this file, under that
// name, or refuses to start. It costs a full energy meter (M3 Q3c), which the hits the character lands and
// takes fill: a built-in fight starts with it full.
//
// The last four are traversal (M6 A15): two mantles and a vault, keyed by hand with no clip, which a press of
// jump in front of a ledge starts in place of the jump (`traversal`, at the end), and the grapple (M6 A18), which
// a press of jump in the air starts toward a zone's anchor in reach. They fly: their tables own the height. That
// tool writes them as it does the rest.
//
// `movement` is how the character moves. That tool never replaces it: it's tuned here, forced or not.
(
    type: "sapphire::moves::MoveSetDocument",
    version: 1,
    data: (
        intents: [
            // A dodge beats a skill beats an attack when two could fire at one instant. A press of
            // `light` lasts long enough to carry from anywhere in a cut into the next.
            (name: "light", button: Light, buffer: 14, priority: 1),
            (name: "skill", button: Skill, buffer: 10, priority: 2),
            (name: "dodge", button: Dodge, buffer: 8, priority: 3),
            (name: "swap", button: Swap, buffer: 12, priority: 4),
            // Beats everything: a press of it is the most deliberate a player makes.
            (name: "ultimate", button: Ultimate, buffer: 10, priority: 5),
        ],
        neutral: [
            (intent: "light", move: "light_1"),
            (intent: "skill", move: "skill"),
            (intent: "dodge", move: "dodge"),
            (intent: "ultimate", move: "ultimate"),
        ],
        fighter: (
            health: 300,
            poise: 60,
            // Four seconds without a hit that takes poise, and the meter is full again.
            poise_refill: 240,
            hurtboxes: [
                // From the ground to the crown of the head at 1.62 m. A dodge turns it off.
                (name: "body", offset: (0.0, 0.81, 0.0), shape: Capsule(radius: 0.3, length: 1.02)),
            ],
            reactions: (
                light: "flinch",
                medium: "stagger",
                heavy: "knockdown",
                poise_break: "dazed",
                defeat: "defeat",
            ),
            // The ultimate's meter (M3 Q3c): ten hits landed fill it from empty, or twenty taken.
            energy: (max: 100, landed: 10, taken: 5),
@MOVEMENT@        ),
        moves: [
"""

MOVEMENT = """            // How this character moves. Save, and the next step moves by these, with no restart and no
            // cook: a character mid-jump finishes that jump's arc under the new gravity, and its new jump
            // speed waits for its next jump. Metres, seconds and degrees. A number left out is the
            // controller's default, and sapphire_moves' `MOVEMENT_LIMITS` says what each may be.
            movement: (
                // Full speed from `run_stick` of the stick's tilt on, and `walk_speed` at `walk_stick`.
                run_speed: 6.0,
                walk_speed: 2.0,
                run_stick: 0.9,
                walk_stick: 0.5,
                // m/s². At these a press is at full speed from tick 4, and a stop takes 6 ticks.
                acceleration: 90.0,
                deceleration: 60.0,
                // How fast facing follows the stick. Motion doesn't wait for it.
                turn_rate_degrees: 1080.0,
                // A jump reaches jump_speed² / (2 × gravity), here 1.11 m, and may reach 2.5 m at most.
                jump_speed: 7.0,
                gravity: 22.0,
                air_acceleration: 18.0,
                max_fall_speed: 30.0,
                // Ticks after walking off a ledge in which a jump still works.
                coyote_ticks: 5,
                // What the feet take: slopes, steps, and how far they follow ground that drops away.
                slope_limit_degrees: 50.0,
                step_height: 0.3,
                ground_snap: 0.3,
                stance_radius: 0.15,
                max_slide_speed: 8.0,
                // The capsule, around feet that stay where they stand when these change.
                height: 1.6,
                radius: 0.3,
                skin: 0.01,
            ),
"""

REACTIONS = """            (
                // 300 ms: a light hit's. A dodge gets out of its end.
                name: "flinch",
                startup: 0,
                active: 6,
                recovery: 12,
                cancels: [(from: 10, to: 18, allow: [(intent: "dodge", move: "dodge")])],
                cues: [(name: "reaction", at: 0)],
            ),
            (
                // 500 ms: a medium hit's.
                name: "stagger",
                startup: 0,
                active: 10,
                recovery: 20,
                cancels: [(from: 22, to: 30, allow: [(intent: "dodge", move: "dodge")])],
                cues: [(name: "reaction", at: 0)],
            ),
            (
                // 1,167 ms: a heavy hit's, down and up again, untouchable throughout.
                name: "knockdown",
                startup: 0,
                active: 30,
                recovery: 40,
                invulnerable: [(from: 0, to: 70)],
                cancels: [(from: 60, to: 70, allow: [(intent: "dodge", move: "dodge")])],
                cues: [(name: "knocked_down", at: 0)],
            ),
            (
                // 1,500 ms: a broken poise's, open to punishment: hits land and it stays dazed.
                name: "dazed",
                startup: 0,
                active: 60,
                recovery: 30,
                armour: [(from: 0, to: 90, threshold: 1000)],
                cues: [(name: "reaction", at: 0)],
            ),
            (
                // 2 s, with no way out: the fight's over for this one.
                name: "defeat",
                startup: 0,
                active: 30,
                recovery: 90,
                cues: [(name: "falls", at: 0)],
            ),
"""

# The traversal moves (M6 A15), keyed by hand with no clip, after everything else, and the set's `traversal`
# that names them.
TRAVERSAL_MOVES = """            (
                // 400 ms: up onto a ledge of 0.5 to 1.25 m (M6 A15). Its table, keyed for a 1 m ledge, rises
                // first and goes in after, and its warp windows bring it to what the probe found: the first
                // turns it to the ledge and raises or lowers the rise to clear the top by 5 cm, the second
                // takes it in to stand just past the edge.
                name: "mantle_low",
                startup: 4,
                active: 14,
                recovery: 6,
                drive: Flight,
                motion: (
                    root: [
                        (at: 6, offset: (0.0, 0.6, 0.0)),
                        (at: 14, offset: (0.0, 1.05, 0.05)),
                        (at: 20, offset: (0.0, 1.05, 0.5)),
                        (at: 24, offset: (0.0, 1.05, 0.6)),
                    ],
                ),
                warps: [
                    (from: 0, to: 14, max_turn: 0.8, max_rise: 0.6),
                    (from: 14, to: 24, max_distance: 1.0),
                ],
                cues: [(name: "mantle", at: 0), (name: "step", at: 20)],
            ),
            (
                // 567 ms: up onto a ledge of 1.25 to 2 m, as `mantle_low` is, keyed for 1.75 m.
                name: "mantle_high",
                startup: 6,
                active: 20,
                recovery: 8,
                drive: Flight,
                motion: (
                    root: [
                        (at: 10, offset: (0.0, 1.0, 0.0)),
                        (at: 22, offset: (0.0, 1.8, 0.05)),
                        (at: 30, offset: (0.0, 1.8, 0.5)),
                        (at: 34, offset: (0.0, 1.8, 0.6)),
                    ],
                ),
                warps: [
                    (from: 0, to: 22, max_turn: 0.8, max_rise: 0.6),
                    (from: 22, to: 34, max_distance: 1.0),
                ],
                cues: [(name: "mantle", at: 0), (name: "step", at: 30)],
            ),
            (
                // 500 ms: over an obstacle of up to 1 m at a run, onto the ground beyond. It clears 1.3 m at the
                // top whatever the obstacle, and its warp fits its length to where the probe found the ground.
                name: "vault",
                startup: 4,
                active: 18,
                recovery: 8,
                drive: Flight,
                motion: (
                    root: [
                        (at: 6, offset: (0.0, 0.9, 0.3)),
                        (at: 14, offset: (0.0, 1.3, 1.2)),
                        (at: 22, offset: (0.0, 0.9, 2.0)),
                        (at: 30, offset: (0.0, 0.0, 2.6)),
                    ],
                ),
                warps: [(from: 0, to: 30, max_distance: 1.0, max_turn: 0.6)],
                cues: [(name: "vault", at: 0), (name: "step", at: 29)],
            ),
            (
                // 667 ms: to a grapple anchor and on past it (M6 A18). The pull, keyed for an anchor 4 m ahead and
                // 3.9 m over the feet, reels the root in to hang under it by its hands; its warp window brings that
                // to the anchor the press found, turning to it and bending the length and the rise, up to 20 m
                // each, a zone's farthest reach. The swing is the table's alone: a 50-degree arc on past the hang,
                // 1.9 m from the hands, easing to its top, where the move lets go and gravity has it.
                name: "grapple",
                startup: 6,
                active: 28,
                recovery: 6,
                drive: Flight,
                motion: (
                    root: [
                        (at: 6, offset: (0.0, 0.5, 0.8)),
                        (at: 18, offset: (0.0, 2.0, 4.0)),
                        (at: 24, offset: (0.0, 2.115, 4.65)),
                        (at: 30, offset: (0.0, 2.344, 5.09)),
                        (at: 36, offset: (0.0, 2.557, 5.344)),
                        (at: 40, offset: (0.0, 2.679, 5.455)),
                    ],
                ),
                warps: [(from: 0, to: 18, max_distance: 20.0, max_turn: 1.6, max_rise: 20.0)],
                cues: [(name: "grapple", at: 0), (name: "swing", at: 18)],
            ),
"""

TRAVERSAL = """        // What a press of jump in front of a ledge starts (M6 A15), in place of the jump: a mantle by the
        // ledge's height, or at a run the vault over an obstacle with ground beyond; and what a press in the air
        // starts toward a zone's grapple anchor in reach (M6 A18).
        traversal: (
            mantles: [(move: "mantle_low", up_to: 1.25), (move: "mantle_high", up_to: 2.0)],
            vault: "vault",
            grapple: "grapple",
            // The grapple's table hangs her feet this far under the anchor, by her raised hands.
            grapple_hang: 1.9,
        ),
"""

FOOTER = """        ],
""" + TRAVERSAL + """    ),
)
"""

MOVES = [
    dict(
        name='light_1',
        say=["567 ms. The first cut: 117 ms of wind-up, then a slash from high on the right to low",
             "on the left on a step of the right foot, carrying about 0.7 m. The next press takes over",
             "from tick 14, the blade just past its mark; left alone, the back foot steps through."],
        frames=(7, 4, 23),
        hitboxes=[('light_1_hit', 7, 11, 'Capsule(radius: 0.22, length: 0.9)',
                   'damage: 6, poise: 8, weight: Light, hitstop: 3, knockback: (distance: 0.25, ticks: 8)')],
        cancels=[(2, 34, [('dodge', 'dodge', None)]),
                 (14, 28, [('light', 'light_2', None), ('skill', 'skill', None)])],
        warps=[(0, 7, 0.6, 0.8, 1.0)],
        cues=[('swing_windup', 0), ('swing', 7), ('step', 11)],
        active=(7, 11),
    ),
    dict(
        name='light_2',
        say=["600 ms. The second cut, a backhand rising from low on the left to high on the right on",
             "a step of the left foot, carrying about 0.6 m. It starts where the first settles, and",
             "ends where the finisher starts."],
        frames=(7, 4, 25),
        hitboxes=[('light_2_hit', 7, 11, 'Capsule(radius: 0.22, length: 0.9)',
                   'damage: 8, poise: 10, weight: Light, hitstop: 4, knockback: (distance: 0.3, ticks: 8)')],
        cancels=[(2, 36, [('dodge', 'dodge', None)]),
                 (14, 30, [('light', 'light_3', None), ('skill', 'skill', None)])],
        warps=[(0, 7, 0.6, 0.8, 1.0)],
        cues=[('swing', 7), ('step', 11)],
        active=(7, 11),
    ),
    dict(
        name='light_3',
        say=["867 ms. The finisher commits: 267 ms gathering low and rising with the blade overhead,",
             "then a two-handed chop on a long bound of 1.4 m. It holds the landing, with only a dodge",
             "to get out early."],
        frames=(16, 4, 32),
        hitboxes=[('light_3_hit', 16, 20, 'Capsule(radius: 0.28, length: 0.9)',
                   'damage: 14, poise: 18, weight: Medium, hitstop: 7, finish_freeze: 16, '
                   'knockback: (distance: 0.7, ticks: 12), cue: "hit_heavy"')],
        cancels=[(4, 52, [('dodge', 'dodge', None)]),
                 (44, 52, [('light', 'light_1', None)])],
        warps=[(0, 16, 1.0, 1.0, 1.1)],
        cues=[('swing_windup', 0), ('swing', 16), ('finisher_land', 19)],
        active=(16, 20),
    ),
    dict(
        name='dodge',
        say=["400 ms: a low leap straight back, 2.4 m in 14 ticks. Invulnerable for 217 ms, the first",
             "100 ms of them perfect: a swing reaching a body-sized volume then slows the world, and a",
             "press answers with the dash attack. An attack out of its end is the dash attack too."],
        frames=(1, 13, 10),
        hurtboxes=[('body', 1, 14, 'Off')],
        invulnerable=[(1, 14)],
        perfect_dodge=[(1, 7)],
        cancels=[(9, 24, [('light', 'dash_attack', None), ('skill', 'skill', None)]),
                 (16, 24, [('dodge', 'dodge', 'Instant')])],
        cues=[('dodge_start', 0), ('skid', 10)],
        active=None,
    ),
    dict(
        name='dash_attack',
        say=["567 ms: out of a dodge's end, thrown forward low with the blade trailing, cutting across",
             "on the way past. It covers about 2.6 m and homes in on what it's aimed at."],
        frames=(5, 5, 24),
        hitboxes=[('dash_hit', 5, 10, 'Capsule(radius: 0.26, length: 0.9)',
                   'damage: 10, poise: 12, weight: Medium, hitstop: 5, knockback: (distance: 0.5, ticks: 10)')],
        cancels=[(2, 34, [('dodge', 'dodge', None)]),
                 (18, 34, [('light', 'light_1', None)])],
        warps=[(0, 10, 2.0, 1.2, 1.1)],
        cues=[('swing', 5), ('skid', 10)],
        active=(5, 10),
    ),
    dict(
        name='skill',
        say=["867 ms: a burst with two hits, safe to start and open to punishment after. A coiled",
             "drop that takes a hit for free, a whole turn with the arm out, and a rising cut coming",
             "out of the turn, ended by a flick of the blade."],
        frames=(12, 14, 26),
        hitboxes=[('skill_hit_1', 12, 16, 'Capsule(radius: 0.24, length: 0.9)',
                   'damage: 8, poise: 10, weight: Light, hitstop: 4, knockback: (distance: 0.2, ticks: 6)'),
                  ('skill_hit_2', 21, 26, 'Capsule(radius: 0.28, length: 0.9)',
                   'damage: 16, poise: 24, weight: Medium, hitstop: 8, knockback: (distance: 0.6, ticks: 10)')],
        invulnerable=[(0, 12)],
        parry=[(2, 6)],
        cancels=[(38, 52, [('dodge', 'dodge', None), ('light', 'light_1', None)])],
        warps=[(0, 12, 1.0, 1.2, 1.0)],
        cues=[('skill_flash', 0), ('skill_hit', 12), ('skill_hit', 21), ('step', 31)],
        active=(12, 26),
    ),
]

# What comes after the reactions, so that adding one moves no other move's place in the set: a party's assist,
# on another move's clip, and the ultimate, on its own.
LATER = [
    dict(
        name='swap_in',
        clip='dash_attack',
        say=["567 ms: a party's next member arriving, on the dash attack's clip: a throw forward low that",
             "cuts across on the way past, untouchable until it's about to land. Its aim is whoever left's."],
        frames=(5, 5, 24),
        hitboxes=[('swap_hit', 5, 10, 'Capsule(radius: 0.26, length: 0.9)',
                   'damage: 12, poise: 14, weight: Medium, hitstop: 5, knockback: (distance: 0.5, ticks: 10)')],
        invulnerable=[(0, 5)],
        cancels=[(18, 34, [('dodge', 'dodge', None), ('light', 'light_1', None)])],
        warps=[(0, 10, 2.0, 1.2, 1.1)],
        cues=[('swap_in', 0), ('swing', 5), ('skid', 10)],
        active=(5, 10),
    ),
    dict(
        name='ultimate',
        say=["2.4 s: the ultimate (M3 Q3b), the finisher's chop made a ceremony, beneath the cinematic it",
             "names, which holds everyone else while it plays. Untouchable from start to end, with no way",
             "out: the hit is on tick 62, homing in a little on what it's aimed at."],
        frames=(62, 4, 78),
        hitboxes=[('ultimate_hit', 62, 66, 'Capsule(radius: 0.45, length: 0.9)',
                   'damage: 60, poise: 80, weight: Heavy, hitstop: 10, finish_freeze: 24, '
                   'knockback: (distance: 1.6, ticks: 16), cue: "hit_heavy"')],
        invulnerable=[(0, 144)],
        cancels=[],
        warps=[(0, 62, 1.2, 1.2, 1.0)],
        cues=[('skill_flash', 0), ('swing_windup', 12), ('swing', 62), ('finisher_land', 65)],
        active=(62, 66),
        cinematic='ultimate',
        cost=100,
    ),
]


def fnum(v, places=3):
    s = f"{v:.{places}f}"
    s = s.rstrip('0')
    if s.endswith('.'):
        s += '0'
    if s == '-0.0':
        s = '0.0'
    return s


def vec(values, places=3):
    return '(' + ', '.join(fnum(v, places) for v in values) + ')'


def spans(out, name, items, indent):
    if not items:
        return
    out.append(f"{indent}{name}: [" + ', '.join(f"(from: {a}, to: {b})" for a, b in items) + "],")


def allow_text(allow):
    intent, target, when = allow
    extra = f', when: {when}' if when else ''
    return f'(intent: "{intent}", move: "{target}"{extra})'


def numbers_text(clips, movement=MOVEMENT):
    text = [HEADER.replace('@MOVEMENT@', movement).rstrip('\n')]
    for d in MOVES:
        text.append(move_text(d, clips))
    text.append(REACTIONS.rstrip('\n'))
    for d in LATER:
        text.append(move_text(d, clips))
    text.append(TRAVERSAL_MOVES.rstrip('\n'))
    text.append(FOOTER)
    return '\n'.join(text)


def _read(path):
    try:
        with open(path, encoding='utf-8', newline='') as f:
            return f.read()
    except FileNotFoundError:
        return None


def _code(text, literals=False):
    """Characters outside comments, optionally including whole literals, with original offsets.

    An incomplete literal/comment is an error: guessing here could discard authored movement,
    even when the caller explicitly permits replacing the generated numbers.
    """
    at = 0
    while at < len(text):
        if text.startswith('//', at):
            end = text.find('\n', at)
            at = len(text) if end < 0 else end
        elif text.startswith('/*', at):
            at += 2
            depth = 1
            while depth and at < len(text):
                if text.startswith('/*', at):
                    depth += 1
                    at += 2
                elif text.startswith('*/', at):
                    depth -= 1
                    at += 2
                else:
                    at += 1
            if depth:
                raise ValueError('unterminated block comment')
        else:
            # Raw strings: r"...", r#"..."#, and the corresponding byte strings.
            raw = at + (1 if text.startswith('br', at) else 0)
            end = raw + 1
            if text[raw:raw + 1] == 'r':
                while text[end:end + 1] == '#':
                    end += 1
            if text[raw:raw + 1] == 'r' and text[end:end + 1] == '"':
                closing = '"' + text[raw + 1:end]
                finish = text.find(closing, end + 1)
                if finish < 0:
                    raise ValueError('unterminated raw string')
                if literals:
                    yield at, text[at:finish + len(closing)]
                at = finish + len(closing)
            elif text[at] in "\"'":
                start = at
                quote = text[at]
                at += 1
                while at < len(text) and text[at] != quote:
                    at += 2 if text[at] == '\\' else 1
                if at >= len(text):
                    raise ValueError('unterminated literal')
                at += 1
                if literals:
                    yield start, text[start:at]
            else:
                yield at, text[at]
                at += 1


def ron_items(text, delimiters='[]'):
    """Split one RON list or tuple, dropping comments and whitespace outside literals.

    This reads just the fields the offline tools need. The pipeline validates their types.
    """
    tokens = [c for _, c in _code(text, literals=True) if not c.isspace()]
    if len(tokens) < 2 or tokens[0] != delimiters[0] or tokens[-1] != delimiters[1]:
        raise ValueError(f'expected {delimiters}')
    items, stack = [], []
    start = 1
    for index, token in enumerate(tokens[1:-1], 1):
        if token in '([{':
            stack.append(token)
        elif token in ')]}':
            if not stack or stack.pop() != {')': '(', ']': '[', '}': '{'}[token]:
                raise ValueError('unbalanced delimiters')
        elif token == ',' and not stack:
            if start == index:
                raise ValueError('empty item')
            items.append(''.join(tokens[start:index]))
            start = index + 1
    if stack:
        raise ValueError('unbalanced delimiters')
    if start < len(tokens) - 1:
        items.append(''.join(tokens[start:-1]))
    return items


def ron_fields(text):
    """The immediate fields of a RON struct, with nested values left together."""
    fields = {}
    for item in ron_items(text, '()'):
        name, _, value = item.partition(':')
        if not name or not value or name in fields:
            raise ValueError(f'missing or duplicate field: {name}')
        fields[name] = value
    return fields


def move_set(path):
    """Read the current move set, indexing moves by their quoted names."""
    return _parse_moves(path, path.read_text(encoding='utf-8'))


@lru_cache(maxsize=2)
def _parse_moves(path, text):
    try:
        data = ron_fields(ron_fields(text)['data'])
        moves = {}
        for item in ron_items(data['moves']):
            row = ron_fields(item)
            name = row['name']
            if name in moves:
                raise ValueError(f'duplicate move {name}')
            moves[name] = row
        return ron_fields(data['fighter']), moves
    except (ValueError, KeyError) as error:
        raise ValueError(f'{path}: invalid move set ({error})') from error


def move_keys(text):
    """Read a root or weapon path's tick, offset and optional rotation at each key."""
    for item in ron_items(text):
        fields = ron_fields(item)
        position = tuple(map(float, ron_items(fields['offset'], '()')))
        rotation = tuple(map(float, ron_items(fields.get('rotation', '()'), '()')))
        if len(position) != 3 or len(rotation) not in (0, 4):
            raise ValueError(f'invalid motion key: {item}')
        yield int(fields['at']), position, rotation


def _movement_span(text):
    """The fighter's movement field, with its own line comments, or None if absent.

    Validate the complete delimiter/literal structure before returning a span. A malformed or
    duplicate section must never look like an absent one and silently acquire default tuning.
    """
    code = list(_code(text))
    stack = []
    found = []
    opened = None
    for index, (at, c) in enumerate(code):
        if c in '([{':
            stack.append(c)
        elif c in ')]}':
            if not stack or stack.pop() != {')': '(', ']': '[', '}': '{'}[c]:
                raise ValueError('unbalanced delimiters')
            if opened is not None and len(stack) == 3:
                found.append((opened, at + 1))
                opened = None
        elif len(stack) == 3 and text.startswith('movement', at) and \
                (at == 0 or not (text[at - 1].isalnum() or text[at - 1] == '_')):
            after = index + len('movement')
            if after < len(code) and (code[after][1].isalnum() or code[after][1] == '_'):
                continue
            while after < len(code) and code[after][1].isspace():
                after += 1
            if after == len(code) or code[after][1] != ':':
                raise ValueError('movement needs a colon')
            after += 1
            while after < len(code) and code[after][1].isspace():
                after += 1
            if after == len(code) or code[after][1] != '(':
                raise ValueError('movement must be a parenthesized section')
            opened = at
    if stack or opened is not None:
        raise ValueError('unbalanced delimiters')
    if len(found) > 1:
        raise ValueError('multiple movement sections')
    if not found:
        return None
    opened, closed = found[0]
    rest = len(text) - len(text[closed:].lstrip(' \t'))
    if text[rest:rest + 1] == ',':
        closed = rest + 1
    # A neighboring field on the same line belongs to the generator, not to movement.
    line_end = text.find('\n', closed)
    end = len(text) if line_end < 0 else line_end + 1
    tail = text[closed:end].strip()
    if tail and not tail.startswith('//'):
        end = closed
    start = text.rfind('\n', 0, opened) + 1
    if text[start:opened].strip():
        return opened, closed
    while start > 0:
        above = text.rfind('\n', 0, start - 1) + 1
        if not text[above:start].lstrip().startswith('//'):
            break
        start = above
    return start, end


def _without_movement(text):
    span = _movement_span(text)
    return text if span is None else text[:span[0]] + text[span[1]:]


def _movement_of(held):
    """What a file holds as its `movement` section, ready to write back; today's numbers if it has none."""
    span = None if held is None else _movement_span(held)
    if span is None:
        return MOVEMENT
    section = held[span[0]:span[1]]
    return section if section.endswith('\n') else section + '\n'


def _digest(text):
    return hashlib.sha256(_without_movement(text).replace('\r\n', '\n').encode()).hexdigest()


def _last_written(stamp):
    held = _read(stamp)
    return held.split()[-1] if held else None


def _changes(held, text):
    lines = difflib.unified_diff(held.splitlines(), text.splitlines(), 'the file', 'this tool', lineterm='', n=0)
    shown = list(lines)
    return '\n'.join(shown[:40] + ['...'] if len(shown) > 40 else shown)


def numbers_note(folder, clips):
    """What `--write` says of the file it leaves alone, once that isn't what `--write-numbers` would write."""
    held = _read(os.path.join(folder, NUMBERS))
    try:
        text = numbers_text(clips, _movement_of(held))
    except ValueError as error:
        return f'{NUMBERS}: cannot preserve movement: {error}; --write left it alone.'
    except AssertionError as error:
        name, numbers, ticks = error.args[0]
        return (f'frames.py has {name} at {numbers} ticks and its clip at {ticks}. If {NUMBERS} does too, the cook '
                'will refuse it: a move plays its clip tick for tick.')
    if held is not None and held.replace('\r\n', '\n') == text.replace('\r\n', '\n'):
        return None
    return f'{NUMBERS} is not what frames.py would write. --write left it alone; --write-numbers writes it.'


def write_numbers(folder, clips, stamp, force=False):
    """Writes `player.moves.ron`, unless something else has changed it since this last did: `stamp` holds
    the digest of what this last wrote, so tuning can't be thrown away by accident. Returns whether it
    changed the file. The digest leaves out the `movement` section, which stays whatever this does."""
    path = os.path.join(folder, NUMBERS)
    held = _read(path)
    try:
        text = numbers_text(clips, _movement_of(held))
    except ValueError as error:
        sys.exit(f'{path}: cannot preserve movement: {error}; nothing was written')
    if held is not None and held.replace('\r\n', '\n') == text.replace('\r\n', '\n'):
        text = held
    edited = held is not None and held != text and _digest(held) != _last_written(stamp)
    if edited and not force:
        sys.exit(f'{path} has changed since this tool last wrote it, so nothing was written.\n'
                 f'Copy what you want to keep into frames.py, or pass --force to replace the file. Its differences:\n'
                 f'{_changes(held, text)}')
    if held != text:
        with open(path, 'w', encoding='utf-8', newline='') as f:
            f.write(text)
    stamp_text = (f'# What tools/motion/moves.py --write-numbers last wrote to {NUMBERS}. A file that no longer '
                  f'matches has been edited since, and it\'s not replaced unless forced.\n{_digest(text)}\n')
    write_changed(stamp, stamp_text)
    write_changed(os.path.join(folder, NUMBERS + '.meta'), f'''(
    type: "sapphire::assets::AssetMeta",
    version: 1,
    data: (
        id: "{SIDECAR_ID}",
        importer: MoveSet(()),
    ),
)
''')
    return held != text


def write_changed(path, text):
    """Publish tool-owned text only when its bytes change, preserving no-op mtimes."""
    if _read(path) != text:
        with open(path, 'w', encoding='utf-8', newline='') as f:
            f.write(text)


def move_text(d, clips):
    played = d.get('clip', d['name'])
    clip = clips[played]
    s, a, r = d['frames']
    assert s + a + r == clip.ticks, (d['name'], s + a + r, clip.ticks)
    i = ' ' * 16
    lines = ['            (']
    for line in d['say']:
        lines.append(f"{i}// {line}")
    lines += [f'{i}name: "{d["name"]}",', f"{i}startup: {s},", f"{i}active: {a},", f"{i}recovery: {r},"]
    lines.append(f"{i}motion: (")
    lines.append(f"{i}    clip: (")
    lines.append(f'{i}        source: "{IDS[played]}",')
    if d['active']:
        lines.append(f"{i}        paths: [(")
        lines.append(f'{i}            name: "blade",')
        lines.append(f'{i}            follows: Bone("RightHand"),')
        lines.append(f"{i}            offset: {vec(_offset)},")
        lines.append(f"{i}            rotation: {vec(_rotation, 4)},")
        lines.append(f"{i}        )],")
    lines.append(f"{i}    ),")
    lines.append(f"{i}),")
    if d.get('hitboxes'):
        lines.append(f"{i}hitboxes: [")
        for name, a0, b0, shape, attack in d['hitboxes']:
            lines.append(f'{i}    (')
            lines.append(f'{i}        name: "{name}",')
            lines.append(f'{i}        from: {a0},')
            lines.append(f'{i}        to: {b0},')
            lines.append(f'{i}        path: "blade",')
            lines.append(f'{i}        shape: {shape},')
            lines.append(f'{i}        attack: ({attack}),')
            lines.append(f'{i}    ),')
        lines.append(f"{i}],")
    if d.get('hurtboxes'):
        lines.append(f"{i}hurtboxes: [")
        for name, a0, b0, state in d['hurtboxes']:
            lines.append(f'{i}    (name: "{name}", from: {a0}, to: {b0}, state: {state}),')
        lines.append(f"{i}],")
    spans(lines, 'invulnerable', d.get('invulnerable'), i)
    for a0, b0 in d.get('perfect_dodge', ()):
        lines.append(f"{i}perfect_dodge: [(")
        lines.append(f"{i}    from: {a0},")
        lines.append(f"{i}    to: {b0},")
        lines.append(f"{i}    volume: (offset: (0.0, 0.9, 0.0), shape: Capsule(radius: 0.55, length: 1.0)),")
        lines.append(f"{i}    slow_motion: (per_mille: 200, steps: 30),")
        lines.append(f'{i}    counter: (ticks: 45, allow: [(intent: "light", move: "dash_attack")]),')
        lines.append(f"{i})],")
    spans(lines, 'parry', d.get('parry'), i)
    if d['cancels']:
        lines.append(f"{i}cancels: [")
    for a0, b0, allows in d['cancels']:
        if len(allows) == 1:
            lines.append(f"{i}    (from: {a0}, to: {b0}, allow: [{allow_text(allows[0])}]),")
        else:
            lines.append(f"{i}    (from: {a0}, to: {b0}, allow: [")
            for allow in allows:
                lines.append(f"{i}        {allow_text(allow)},")
            lines.append(f"{i}    ]),")
    if d['cancels']:
        lines.append(f"{i}],")
    if d.get('warps'):
        lines.append(f"{i}warps: [")
        for a0, b0, dist, turn_, keep in d['warps']:
            lines.append(f"{i}    (from: {a0}, to: {b0}, max_distance: {dist}, max_turn: {turn_}, keep: {keep}),")
        lines.append(f"{i}],")
    lines.append(f"{i}cues: [")
    for name, at in d['cues']:
        lines.append(f'{i}    (name: "{name}", at: {at}),')
    lines.append(f"{i}],")
    if d.get('cinematic'):
        lines.append(f'{i}cinematic: "{d["cinematic"]}",')
    if d.get('cost'):
        lines.append(f'{i}cost: {d["cost"]},')
    lines.append('            ),')
    return '\n'.join(lines)
