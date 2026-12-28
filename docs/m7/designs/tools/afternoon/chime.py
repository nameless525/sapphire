"""Two bits of accumulated state for a single fixed-time promise.

Studio proof of chime.luau. The host owns the clock and trusted events.
"""
from functools import lru_cache
from pathlib import Path
import sys

if __package__:
    from . import channels
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import channels

# A column is a register value. Bits identify the ONE item to omit.
# Zero marks a state absent from that mode.
OMIT = ((2, 0, 4, 1), (1, 2, 4, 1), (1, 2, 4, 0))
SPARSE = ("A..C", "AB.C", "A.AC")


def windows(e, lag):
    """Disjoint inclusive receipt windows. Any other event contributes zero."""
    latest, base = channels.FRONTIER[e]
    if not 0 <= lag <= latest:
        raise ValueError("lag outside guarantee")
    end = base + lag
    if e == 0:
        return (("A", 0, end, 3), ("C", 0, end, 2))
    if e == 1:
        return (("A", 0, end, 3), ("B", 0, end-84, 1), ("C", 0, end, 2))
    return (("A", 1213, 1380, 1), ("A", 1381, end, 2), ("C", 0, 876, 2))


def options(ranges, label, start, lag):
    """Possible contributions before allowing loss. Include late deliveries."""
    remaining = lag + 1
    choices = []
    for c, first, last, score in ranges:
        if c == label:
            length = min(last, start+lag) - max(first, start) + 1
            if length > 0:
                choices.append(score)
                remaining -= length
    if remaining:
        choices.append(0)
    return tuple(choices)


def audit(e, code, lag):
    """Propagate the minimum losses needed to reach each register value.

    At the largest lag this includes every contribution from a smaller
    lag. See channels.md for the embedding proof.
    """
    if code not in ("ABAC", SPARSE[e]):
        raise ValueError("unknown receiver plan")
    ranges = windows(e, lag)

    @lru_cache(maxsize=None)
    def choices(c, x):
        return options(ranges, c, x, lag)

    counts = [0]*4
    for row in channels.desk.source():
        states = {0: 0}
        for c, x in zip(code, row.launch):
            if c == ".":
                continue
            after = {}
            for old, cost in states.items():
                if cost < e:
                    after[old] = min(after.get(old, 5), cost+1)
                for value in choices(c, x):
                    new = max(old, value)
                    after[new] = min(after.get(new, 5), cost)
            states = after
        for state in states:
            if not row.stock() & OMIT[e][state]:
                raise ValueError((code, e, lag, row.launch, state))
            counts[state] += 1
    return tuple(counts)


if __name__ == "__main__":
    for lost, (maximum, base) in enumerate(channels.FRONTIER):
        for plan in ("ABAC", SPARSE[lost]):
            print(plan, "losses", lost, "through lag", maximum,
                  "register counts", audit(lost, plan, maximum))
