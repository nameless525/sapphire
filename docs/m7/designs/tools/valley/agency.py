"""Offline Studio queries on a fully enumerated, sealed set of binary variants.

A point or edit is an n-bit assignment. A set of points is a Python integer
whose bit i describes assignment i. Do not confuse these two mask spaces.
The table comes from independent replays. It is never a gameplay authority,
a player hint, a probability distribution or a license to edit history.
"""
from dataclasses import dataclass, field
from itertools import combinations
from typing import Optional

MAX_FACTORS = 16  # 8 KiB per truth table before Python overhead


def members(bits):
    """Indices of set bits, low to high."""
    if type(bits) is not int or bits < 0:
        raise ValueError("non-negative bitset required")
    while bits:
        bit = bits & -bits
        yield bit.bit_length() - 1
        bits ^= bit


def _check(value, upper, name):
    if type(value) is not int or not 0 <= value <= upper:
        raise ValueError(name)
    return value


@dataclass(frozen=True)
class Cube:
    """A finite experimental design. Invalid combinations are explicit holes.

    Never mark a missing or unfinished measurement as a design exclusion.
    Callers must reject an incomplete sweep before constructing this table.
    """
    names: tuple
    legal: Optional[int] = None
    axes: int = field(init=False, repr=False)
    full: int = field(init=False, repr=False)
    _low: tuple = field(init=False, repr=False)

    def __post_init__(self):
        if (type(self.names) is not tuple or not 1 <= len(self.names) <= MAX_FACTORS
                or any(type(n) is not str or not n.strip() for n in self.names)
                or len(set(self.names)) != len(self.names)):
            raise ValueError("factor names")
        axes = (1 << len(self.names)) - 1
        full = (1 << (axes + 1)) - 1
        object.__setattr__(self, "axes", axes)
        object.__setattr__(self, "full", full)
        # For stride s, N ones divided by 2**s+1 is the repeating low half
        # of each 2s-bit block. A shift by s moves it to the high half.
        object.__setattr__(self, "_low", tuple(full // ((1 << (1 << i)) + 1)
                                               for i in range(len(self.names))))
        if self.legal is None:
            object.__setattr__(self, "legal", full)
        if not _check(self.legal, full, "invalid legal set"):
            raise ValueError("empty design")

    def _mask(self, mask):
        return _check(mask, self.axes, "factor mask out of range")

    def _validate(self, observed, target):
        if not (1 << self._mask(observed)) & self.legal:
            raise ValueError("missing observed variant")
        if _check(target, self.full, "outcome set") & ~self.legal:
            raise ValueError("outcome for excluded variant")

    def labels(self, mask):
        return tuple(self.names[i] for i in members(self._mask(mask)))

    def _subsets(self, axes):
        """Table bit i is set iff i is a subset of axes, including zero."""
        table = self.full
        for i in members(self.axes ^ axes):
            table &= self._low[i]
        return table

    def _xor(self, table, origin):
        """Reindex rows by XOR with origin, preserving their truth values."""
        for i in members(origin):
            low, step = self._low[i], 1 << i
            table = ((table & low) << step) | ((table >> step) & low)
        return table

    def _expand(self, table, axes):
        """Broadcast vertices with zeroes in axes over those dimensions."""
        for i in members(axes):
            table |= table << (1 << i)
        return table

    def _exists(self, table, axes):
        """Project away axes by OR; only indices zero there survive."""
        for i in members(axes):
            table = (table | (table >> (1 << i))) & self._low[i]
        return table

    def _strict_supersets(self, points, axes=None):
        # Each sweep adds one axis. Keep the strict closure separately, so
        # a successful set can be dominated even if all one-step deletions fail.
        strict = 0
        for i in members(self.axes if axes is None else axes):
            low = self._low[i]
            strict |= ((points | strict) & low) << (1 << i)
        return strict

    def _minimal(self, points):
        return tuple(members(points & ~self._strict_supersets(points)))

    def edits(self, observed, target, allowed=None):
        """All inclusion-minimal XOR edits to reach target at this point.

        () means impossible. (0,) means no change is required.
        """
        self._validate(observed, target)
        allowed = self.axes if allowed is None else self._mask(allowed)
        return self._minimal(self._xor(target, observed) & self._subsets(allowed))

    def sufficient(self, observed, target, readable=None):
        """Minimal facts fixed at their observed values that force this verdict.

        Quantify over every legal completion. An unreadable fact is always free.
        A hidden-only dependency therefore yields no visible explanation.
        """
        self._validate(observed, target)
        readable = self.axes if readable is None else self._mask(readable)
        opposite = self.legal ^ target if target & (1 << observed) else target
        bad = self._xor(opposite, observed)
        # Fixing F fails iff some opposing difference D is a subset of ~F.
        blocked = bad | self._strict_supersets(bad)
        forcing = self._xor(self.full ^ blocked, self.axes)
        return self._minimal(forcing & self._subsets(readable))

    def paired(self, target, axis):
        """Matched low → high variants where both runs exist, by low index."""
        _check(axis, len(self.names) - 1, "axis")
        if _check(target, self.full, "outcome set") & ~self.legal:
            raise ValueError("outcome for excluded variant")
        step = 1 << axis
        pairs = self._low[axis] & self.legal & (self.legal >> step)
        high = target >> step
        return (pairs, pairs & high & ~target, pairs & target & ~high)

    def decision(self, observed, target, controls, uncertain, offers=None):
        """Assess one decision date. Only explicitly offered edits may be used.

        Uncertain axes vary together over legal opening worlds. Other axes,
        including the original control settings, are fixed. An edit that leads
        outside the legal set fails, even if other completions would succeed.
        """
        self._validate(observed, target)
        if self._mask(controls) & self._mask(uncertain):
            raise ValueError("controls and uncertainty overlap")
        edits = self._subsets(controls)
        if offers is not None:
            accepted = 0
            for offer in offers:
                bit = 1 << self._mask(offer)
                if not edits & bit or accepted & bit:
                    raise ValueError("invalid or duplicate offer")
                accepted |= bit
            edits = accepted
        # Represent (choice, unknowns) without a cartesian-product allocation.
        # Row bits at controls are edits; those at uncertain are absolute values.
        base = observed & ~uncertain
        live = self._xor(self.legal, base) & self._subsets(uncertain)
        pairs = self._expand(live, controls) & self._expand(edits, uncertain)
        losses = pairs & ~self._xor(target, base)
        return Decision(self, controls, uncertain, live, pairs, losses)


@dataclass(frozen=True)
class Decision:
    """A Studio feasibility proof. Values here include unreleased variants."""
    cube: Cube
    controls: int
    uncertain: int
    _live: int
    _pairs: int
    _losses: int

    def _wins(self, visible):
        if self.cube._mask(visible) & ~self.uncertain:
            raise ValueError("observation outside experiment")
        blind = self.uncertain ^ visible
        # One losing completion rules out that choice for the entire class.
        possible = self.cube._exists(self._live, blind)
        wins = self.cube._exists(self._pairs, blind) & ~self.cube._exists(self._losses, blind)
        return possible, wins

    def policy(self, visible):
        """Absolute answer -> minimal guaranteed edits, including dead ends.

        No decision may depend on the value of any blind axis. Return only
        reachable observations. An empty tuple at any one answer defeats a
        guarantee, including in a world where every full-information run wins.
        """
        possible, wins = self._wins(visible)
        edits = self.cube._subsets(self.controls)
        wins &= ~self.cube._strict_supersets(wins, self.controls)
        return {answer: tuple(members((wins >> answer) & edits))
                for answer in members(possible)}

    def obstruction(self, visible):
        """First impossible observation and one losing completion per offer.

        A single pair of worlds need not disprove a common action. Several
        completions can rule out all actions while every pair still has one.
        Return None on success, (answer, {}) when there are no offers.
        """
        possible, wins = self._wins(visible)
        misses = possible & ~self.cube._exists(wins, self.controls)
        if not misses:
            return None
        answer = next(members(misses))
        blind = self.uncertain ^ visible
        worlds = self.cube._subsets(blind) << answer
        offers = self.cube._exists(self._pairs, self.uncertain)
        return answer, {edit: next(members((self._losses >> edit) & worlds))
                        for edit in members(offers)}

    def information(self, readable):
        """All inclusion-minimal observations that suffice before committing.

        For each combination of observed inputs require some single offered
        action that succeeds for every indistinguishable initial world.
        """
        if self.cube._mask(readable) & ~self.uncertain:
            raise ValueError("readable outside experiment")

        def covers(visible):
            possible, wins = self._wins(visible)
            return self.cube._exists(wins, self.controls) == possible

        if not covers(readable):
            return ()
        axes = tuple(1 << i for i in members(readable))
        small, dominated = [], 0
        for size in range(len(axes) + 1):
            for subset in combinations(axes, size):
                mask = sum(subset)
                if not (dominated >> mask) & 1 and covers(mask):
                    small.append(mask)
                    dominated |= self.cube._subsets(readable ^ mask) << mask
            if small == [0]:
                break
        return tuple(sorted(small))
