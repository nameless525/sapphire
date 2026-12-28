"""M7 LC11/12. Private evidence of a shared spell, oldest close first.

    +  confirmed continuous spell
    -  whole watch attended without one
    ?  insufficient attention or coverage, no confirmed spell

An unresolved owner report is an error, even when its final answer might be ?.
"""
from dataclasses import dataclass
from typing import NamedTuple

EMPTY = "??????"
U32 = (1 << 32) - 1
U64 = (1 << 64) - 1


def _check(value, lo, hi):
    if type(value) is not int or not lo <= value <= hi:
        raise ValueError("watch range")


def _segments(rows, width):
    if type(rows) is not tuple:
        raise ValueError("expected clipped spans")
    intervals = []
    end = 0
    for row in rows:
        if type(row) is not tuple or len(row) != 2:
            raise ValueError("watch interval")
        a, b = row
        _check(a, end, width - 1)
        _check(b, a + 1, width)
        if intervals and a == end:
            a, _ = intervals.pop()
        intervals.append((a, b))
        end = b
    return intervals


def close(width, minimum, visits, attention, *, confirmed):
    """One resolved watch. Half-open spans relative to its opening, in order.

    Visits are actual recognizable presence. Attention includes all required
    coverage and authority. An interrupted watch can still earn a positive.
    """
    if confirmed is not True:
        raise ValueError("unconfirmed watch")
    _check(width, 1, U32)
    _check(minimum, 1, width)
    present = _segments(visits, width)
    clear = _segments(attention, width)
    i = j = 0
    while i < len(present) and j < len(clear):
        a, b = present[i]
        c, d = clear[j]
        if min(b, d) - max(a, c) >= minimum:
            return "+"
        if b <= d:
            i += 1
        if d <= b:
            j += 1
    return "-" if clear == [(0, width)] else "?"


def _history(word):
    if type(word) is not str or len(word) != 6 or any(s not in "+?-" for s in word):
        raise ValueError("watch history")


def notice(word):
    _history(word)
    return word.endswith("+--") and word[:3].count("+") >= 2


class Stop(NamedTuple):
    used: int
    history: str
    wake: bool


def _first(x, d, m, width):
    """First residue below width. Python unwinds the wraps explicitly."""
    if x < width:
        return 0
    if not d:
        return None
    if 2 * d > m:
        x, d = m + width - 1 - x, m - d
    k = _first((x - m) % d, -m % d, d, min(width, d))
    if k is not None:
        return ((k + 1) * m - x + d - 1) // d
    return None


def _window(q, length, d):
    """Fourth phase of a qualifying exact word, 0 ≤ 2d ≤ q."""
    gap = q - length
    if q >= 4 * d:
        a, b = 2 * d, length
    elif q >= 3 * d:
        a, b = d, 3 * d - gap
    else:
        a, b = 3 * d - q, 2 * d - gap
    return max(length - d, a), min(length, q - 2 * d, b)


def _support(q, length, d):
    """Fourth phase with enough *possible* positives. At most three cells."""
    cuts = sorted({0, length} | {min(length, (j * d + side) % q)
                                 for j in (1, 2, 3) for side in (0, length)})
    cells = []
    for lo, hi in zip(cuts, cuts[1:]):
        if sum((lo - j * d) % q < length for j in (1, 2, 3)) >= 2:
            if cells and cells[-1][1] == lo:
                lo, _ = cells.pop()
            cells.append((lo, hi))
    return cells


@dataclass(frozen=True)
class Rule:
    p: int  # watch period
    w: int  # watch duration
    q: int  # visit period
    h: int  # visit duration
    b: int  # visit phase
    r: int  # minimum continuous time together

    def __post_init__(self):
        _check(self.p, 1, U32)
        _check(self.w, 1, self.p)
        _check(self.q, 2, U32)
        _check(self.h, 1, self.q - 1)
        _check(self.b, 0, self.q - 1)
        _check(self.r, 1, min(self.w, self.h))

    def _orbit(self, start, count, history):
        _check(start, 0, U64)
        _check(count, 0, U64)
        if count and start + (count - 1) * self.p + self.w > U64:
            raise ValueError("last close overflows")
        _history(history)
        return ((start - self.b + self.w - self.r) % self.q, self.p % self.q,
                min(self.q, self.w + self.h - 2 * self.r + 1))

    def exact(self, start, count, history=EMPTY):
        """Certified attendance and full coverage throughout. Stop on first cue."""
        x, d, length = self._orbit(start, count, history)
        q = self.q

        def at(i):
            return "+" if (x + i * d) % q < length else "-"

        for i in range(min(5, count)):
            history = history[1:] + at(i)
            if notice(history):
                return Stop(i + 1, history, True)
        if count < 6:
            return Stop(count, history, False)
        phase = (x + 3 * d) % q
        step = d
        if 2 * d > q:
            phase, step = (length - 1 - phase) % q, q - d
        lo, hi = _window(q, length, step)
        hit = _first((phase - lo) % q, step, q, hi - lo) if hi > lo else None
        wake = hit is not None and hit <= count - 6
        used = hit + 6 if wake else count
        return Stop(used, "".join(at(i) for i in range(used - 6, used)), wake)

    def guarded(self, start, count, read, history=EMPTY):
        """Owner certifies only that '+' outside the visit envelope is impossible.

        read(i) supplies the actual close for zero-based watch i. Reads are
        strictly increasing, through the first cue at most. Preserve the
        exact six-symbol suffix even if this span ends without a cue.
        """
        x, d, length = self._orbit(start, count, history)
        q = self.q
        cells = _support(q, length, d) if count >= 6 else ()
        cache = {}

        def possible(i):
            return history[i] == "+" if i < 0 else (x + i * d) % q < length

        def word(begin):
            # Consecutive candidates can overlap. Each date is read once.
            for i in tuple(cache):
                if i < begin:
                    del cache[i]
            signs = []
            for i in range(begin, begin + 6):
                if i >= 0 and i not in cache:
                    sign = read(i)
                    if type(sign) is not str or sign not in ("-", "+", "?"):
                        raise ValueError("unconfirmed watch")
                    if sign == "+" and not possible(i):
                        raise ValueError("visit outside envelope")
                    cache[i] = sign
                signs.append(history[i] if i < 0 else cache[i])
            return "".join(signs)

        # These words contain some *actual* earlier signs. In particular a
        # known '+' in a required negative position disproves the candidate.
        for end in range(min(count, 5)):
            if (possible(end - 2) and (end or history[-1] == "-")
                    and sum(possible(i) for i in range(end - 5, end - 2)) >= 2):
                signs = word(end - 5)
                if notice(signs):
                    return Stop(end + 1, signs, True)
        begin = 0
        while begin <= count - 6:
            fourth = (x + (begin + 3) * d) % q
            hits = (_first((fourth - a) % q, d, q, b - a) for a, b in cells)
            begin += min((v for v in hits if v is not None), default=count)
            if begin > count - 6:
                break
            signs = word(begin)
            if notice(signs):
                return Stop(begin + 6, signs, True)
            begin += 1
        return Stop(count, word(count - 6), False)
