"""The three sleeve corrective curves for the chop in Light3 and the ultimate."""

TRACKS = (
    ("__sleeve_p8_left", 13, 16, 16, 19),
    ("__sleeve_p8_right_onset", 11, 12, 12, 13),
    ("__sleeve_p8_right_crest", 12, 13, 14, 16),
)
TICKS = range(11, 20)


def ramp(tick, start, end):
    value = max(0.0, min(1.0, (tick - start) / (end - start)))
    return value * value * (3.0 - 2.0 * value)


def weights(tick):
    return {name: ramp(tick, start, peak) * (1.0 - ramp(tick, release, end))
            for name, start, peak, release, end in TRACKS}


def sleeve_document(move, shift=0):
    """The chop's document with the curves in it, `shift` ticks on. It takes a move with a key at every tick
    ([`elbow.settle`]), as each tick has its own weights."""
    if not {tick + shift for tick in TICKS} <= {key["tick"] for key in move.keys}:
        raise ValueError(f"{move.name}'s sleeve needs a key at each of the chop's ticks")
    return move.ron(correctives={tick + shift: weights(tick) for tick in TICKS})
