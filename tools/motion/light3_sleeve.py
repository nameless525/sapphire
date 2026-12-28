"""The three sleeve corrective curves for the chop in Light3 and the ultimate."""
import json

from pose import BONE_ORDER, slerp, to_euler, turn

TRACKS = (
    ("__sleeve_p8_left", 13, 16, 16, 19),
    ("__sleeve_p8_right_onset", 11, 12, 12, 13),
    ("__sleeve_p8_right_crest", 12, 13, 14, 16),
)
TRACK_KEYS = {11, 13, 16, 17, 19}
SAMPLED_KEYS = {12, 14, 15, 18}


def ramp(tick, start, end):
    value = max(0.0, min(1.0, (tick - start) / (end - start)))
    return value * value * (3.0 - 2.0 * value)


def weights(tick):
    return {name: ramp(tick, start, peak) * (1.0 - ramp(tick, release, end))
            for name, start, peak, release, end in TRACKS}


def numbers(values):
    return ", ".join(f"{value:.9f}" for value in values)


def sampled_key(move, tick, shift):
    pose, root, root_turn = move.sample(tick)
    rows = [
        f"            (tick: {tick}, ease: Linear, root: ({numbers(root)}), "
        f"root_turn: {root_turn:.9f}, hips: ({numbers(pose.hips)}), pose: {{",
    ]
    for name in BONE_ORDER:
        x, y, z = to_euler(pose.turns[name])
        rows.append(f"                {name}: (x: {x:.9f}, y: {y:.9f}, z: {z:.9f}),")
    before = [key for key in move.keys if key["tick"] < tick]
    following = next(key for key in move.keys if key["tick"] > tick)
    fraction = (tick - before[-1]["tick"]) / (following["tick"] - before[-1]["tick"])
    # An inserted pose key also needs any finger turns changing across this linear segment.
    for name, end in following["fingers"].items():
        start = next((key["fingers"][name] for key in reversed(before) if name in key["fingers"]), (0, 0, 0))
        if start != end:
            x, y, z = to_euler(slerp(turn(*start), turn(*end), fraction))
            rows.append(f"                {name}: (x: {x:.9f}, y: {y:.9f}, z: {z:.9f}),")
    # The player's morph defaults are zero. Split any other changing weight with the same
    # linear interpolation as the original segment, leaving held targets alone.
    morphs = weights(tick - shift)
    for name, end in following.get("morphs", {}).items():
        start = next((key["morphs"][name] for key in reversed(before) if name in key.get("morphs", {})), 0)
        if start != end and name not in morphs:
            morphs[name] = start + (end - start) * fraction
    fields = ", ".join(f"{json.dumps(name)}: {value:.9f}" for name, value in morphs.items())
    rows.append(f"            }}, morphs: {{{fields}}}),")
    return rows


def sleeve_document(move, shift=0, *, morph_only=False):
    """Give both chops the same corrective keys while keeping the authored sparse poses intact."""
    ticks = {key["tick"] - shift for key in move.keys}
    if not TRACK_KEYS <= ticks or SAMPLED_KEYS & ticks:
        raise ValueError(f"{move.name}'s sleeve key times must be reviewed with the new authored pose")
    samples = {}
    for at in sorted(SAMPLED_KEYS):
        tick = at + shift
        following = next(key for key in move.keys if key["tick"] > tick)
        if following["ease"] != "Linear":
            raise ValueError(f"{move.name}'s added sleeve keys require an existing linear pose segment")
        if morph_only:
            # Splitting a cooked bone track would also round the blade path a second time.
            fields = ", ".join(f"{json.dumps(name)}: {value:.9f}" for name, value in weights(at).items())
            rows = [f"            (tick: {tick}, ease: Linear, morph_only: true, morphs: {{{fields}}}),"]
        else:
            rows = sampled_key(move, tick, shift)
        samples.setdefault(following["tick"], []).append(rows)
    return move.ron(samples=samples, correctives={at + shift: weights(at) for at in TRACK_KEYS})
