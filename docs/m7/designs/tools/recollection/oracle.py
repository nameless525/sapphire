"""Studio comparison by direct majority windows. No inference from missing dates."""

from itertools import product
from typing import NamedTuple


class Answer(NamedTuple):
    forced: int
    basis: int
    needed: int


def _check(n, released, cross, heard):
    if (type(n) is not int or not 0 <= n <= 64
            or any(type(x) is not int or not 0 <= x < 1 << n for x in (released, cross, heard))
            or (cross | heard) & ~released):
        raise ValueError("invalid tape")


def _suffixes(pairs, sign):
    return frozenset((y, z) for x, y in pairs for z in (0, 1)
                     if sign is None or (x + y + z >= 2) == sign)


def analyze(n, released, cross, heard):
    """Keep the least expensive subset reaching each set of compatible pairs."""
    _check(n, released, cross, heard)

    def rank(p):
        return bin(p & ~heard).count("1"), bin(p).count("1"), p

    possible = frozenset(product((0, 1), repeat=2))
    forced, best = 0, {possible: 0}
    for j in range(n):
        bit = 1 << j
        sign = bool(bit & cross) if bit & released else None
        possible = _suffixes(possible, sign)
        if not possible:
            raise ValueError("contradictory reports")
        if len({x + y + z >= 2 for x, y in possible for z in (0, 1)}) == 1:
            forced |= bit
        after = {}
        for pairs, prior in best.items():
            for report in ((None,) if sign is None else (None, sign)):
                suffix = _suffixes(pairs, report)
                proof = prior if report is None else prior | bit
                if suffix not in after or rank(proof) < rank(after[suffix]):
                    after[suffix] = proof
        best = after
    basis = best[possible] if n and forced & (1 << (n - 1)) else 0
    return Answer(forced, basis, basis & ~heard)


def implications(n, released, signs=None):
    """Minimal input groups losing a possible assignment and fixed unspoken outputs.

    Check the authored incident only. With signs omitted, cover EVERY response
    so that suppressing just one sensitive answer cannot itself give it away.
    Bit zero of an input group is the oldest of three opening observations.
    """
    _check(n, released, 0 if signs is None else signs, 0)
    if n > 4:
        raise ValueError("outside the incident")
    cells, unspoken = {}, 0
    for word in range(1 << (n + 3)):
        outputs = sum(int(bin((word >> j) & 7).count("1") >= 2) << j for j in range(n))
        if signs is None or outputs & released == signs:
            cells.setdefault(outputs & released, []).append((word, outputs))
    if not cells:
        raise ValueError("contradictory reports")
    groups = []
    for mask in range(1, 1 << (n + 3)):
        if any(mask & subset == subset for subset in groups):
            continue
        possibilities = 1 << bin(mask).count("1")
        if any(len({word & mask for word, _ in rows}) < possibilities for rows in cells.values()):
            groups.append(mask)
    for rows in cells.values():
        for j in range(n):
            if len({value & (1 << j) for _, value in rows}) == 1:
                unspoken |= 1 << j
    return tuple(groups), unspoken & ~released
