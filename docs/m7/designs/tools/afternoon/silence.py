"""D14 / D44. Two tools when the clerk may never hear from every traveler."""
from bisect import bisect_right
from functools import lru_cache
from typing import NamedTuple

from . import day, holds, signals


@lru_cache(maxsize=2)
def source(fixed=False):
    day.flag("only full interruptions", fixed)
    return signals.landings() if fixed else holds.histories()


def limits(lag, lost):
    day.integer("lag", lag, 0, 2400)
    day.integer("lost", lost, 0, 4)


def validate(tick, lag, lost, receipt):
    limits(lag, lost)
    day.integer("clock", tick, 0, 2400)
    if type(receipt) is not tuple or len(receipt) != 4:
        raise ValueError("four reports required")
    for r in receipt:
        day.integer("receipt", r, -1, tick)


def possible(launch, tick, lag, lost, receipt):
    for x, r in zip(launch, receipt):
        if r < 0:
            if x + lag <= tick:
                lost -= 1
                if lost < 0:
                    return False
        elif not x <= r <= x + lag:
            return False
    return True



class Chain(NamedTuple):
    launches: tuple
    stock: tuple
    columns: tuple

    def last(self, tick, lag, lost, receipt):
        end = len(self.launches)
        for column, r in zip(self.columns, receipt):
            if r >= 0:
                end = bisect_right(column, r, 0, end)
        if end and possible(self.launches[end-1], tick, lag, lost, receipt):
            return self.stock[end-1]
        return None


def precedes(a, b):
    return all(x <= y for x, y in zip(a, b))


@lru_cache(maxsize=2)
def index(fixed=False):
    """Greedy cover in ticket-2 order. Optimal for these particular sets."""
    chains = []
    for row in sorted(source(fixed), key=lambda r: (r.launch[1], r.launch)):
        fits = (c for c in chains if precedes(c[-1].launch, row.launch))
        chain = max(fits, key=lambda c: sum(c[-1].launch), default=None)
        if chain is None:
            chains.append([row])
        else:
            chain.append(row)
    out = []
    for chain in chains:
        launches = tuple(r.launch for r in chain)
        stock = tuple(r.stock() for r in chain)
        if any(b & ~a for a, b in zip(stock, stock[1:])):
            raise ValueError("nonmonotone desk stock")
        out.append(Chain(launches, stock, tuple(zip(*launches))))
    return tuple(out)



def omissions(tick, lag, lost, receipt, *, fixed=False):
    """Mask of safe omissions. -1 means impossible, zero means no safe bag."""
    validate(tick, lag, lost, receipt)
    day.flag("only full interruptions", fixed)
    mask = -1
    for chain in index(fixed):
        value = chain.last(tick, lag, lost, receipt)
        if value is not None:
            mask &= value
    return mask


def deadline(lag, lost, *, fixed=False):
    """Earliest guaranteed packing advice when all three bags are available."""
    limits(lag, lost)
    day.flag("only full interruptions", fixed)
    if fixed:
        if lost == 0 and lag < 1536:
            return 264 + lag
        if lost == 1 and lag < 504:
            return 768 + lag if lag < 445 else 852 + 2*lag
        if lost == 2 and lag < 445:
            return 1380 + lag
    elif lost < 3 and lag < (697, 229, 85)[lost]:
        return (516, 792, 1380)[lost] + lag
    return None


def binary(lag, lost):
    """Fastest with any two predetermined bags on the variable-duration scene."""
    limits(lag, lost)
    if not lost:
        return holds.cutoff(lag, advice=True)
    if lag == 0 and lost in (1, 2):
        return 1296 if lost == 1 else 1380
    return None


def cases(queries, *, fixed=False, offers=7):
    day.integer("allowed omissions", offers, 1, 7)
    choices = tuple(bit for bit in (1, 2, 4) if bit & offers)
    rows = source(fixed)
    yield f"m7-silence 1 4 {len(choices)} {len(rows)}"
    for row in rows:
        mask = sum(1 << i for i, bit in enumerate(choices) if not row.stock() & bit)
        yield " ".join(map(str, (mask, *row.launch)))
    for lag, lost in queries:
        limits(lag, lost)
        yield f"{lag} {lost}"



def conflict(rows, lag, lost):
    """First inclusive tick at which this set can no longer agree, and an
    explicit last common record. None denotes an unbounded collision.
    """
    limits(lag, lost)
    groups = list(zip(*(h.launch for h in rows)))
    split = [i for i, g in enumerate(groups) if max(g) - min(g) > lag]
    if len(split) <= lost:
        t = None
    else:
        t = lag + min(sorted(r.launch[i] for i in split)[lost] for r in rows)
    common = tuple(-1 if i in split or (t is not None and max(g) >= t) else max(g)
                   for i, g in enumerate(groups))
    return t, common


def bottleneck(lag, lost, *, fixed=False):
    """Tight group of inputs to the gate. Duplicates allowed by the model."""
    limits(lag, lost)
    if fixed:
        a = (265, 528)
        if lost == 1 and lag >= 445:
            a = (min(lag, 503) - 348, 528)
        if lost == 2 and lag >= 445:
            a = (97, 528)
        return a, (769, 528), (181, 528)
    if not lost:
        return (0, 516), (180 if lag < 697 else 97, 528)
    if lost == 1:
        return (0, 516 if lag < 229 else 433), (180, 528)
    if lost == 2 and lag >= 85:
        return (265, 445), (769, 109), (181, 528)
    return (265, 528), (769, 528), (181, 528)


def sweep():
    for lag in range(1537):
        for lost in range(5):
            yield lag, lost



def _counter(tick, lag, lost, receipt, requested):
    """Exhibit compatible original inputs for each unsafe loan.

    This full scan is Studio-only. The reader itself gets no truth labels,
    preferred examples, or original request IDs.
    """
    mask = omissions(tick, lag, lost, receipt)
    if mask < 0:
        raise ValueError("impossible receipt")
    examples = {}
    mornings = 0

    def consider(h, key):
        nonlocal mornings
        for bit in (1, 2, 4):
            if not h.stock() & bit:
                examples.setdefault(bit, key)

    for key in requested:
        row = holds.play(*key)
        if possible(row.launch, tick, lag, lost, receipt):
            consider(row, key)
    for b in holds.batches():
        if possible(b.row.launch, tick, lag, lost, receipt):
            mornings += b.weight
            consider(b.row, next(b.inputs()))
    if not mornings or sum(examples) != 7 ^ mask:
        raise ValueError("desk and full scan disagree")
    return dict(tick=tick, reports=receipt, safe=mask, mornings=mornings, refusals=examples)


def exhibits():
    """Three last-tick choices and their permanent collisions with one more tick."""
    out = []
    for lost, lag in enumerate((696, 228, 84)):
        q = bottleneck(lag, lost)
        rows = [holds.play(*k) for k in q]
        t, shared = conflict(rows, lag, lost)
        if t != deadline(lag, lost):
            raise ValueError("clock changed")
        frames = {"before": _counter(t-1, lag, lost, shared, q)}
        for h in rows:
            # Spend losses only on wide coordinates that are already due.
            # Deliver the next due message, if any, on the new tick.
            r = tuple(t if x + lag == t and old < 0 else old
                      for x, old in zip(h.launch, shared))
            if not possible(h.launch, t, lag, lost, r):
                raise ValueError("invalid continuation")
            tag = "quiet" if r == shared else "arrival"
            frames[tag] = _counter(t, lag, lost, r, q)
        q = bottleneck(lag+1, lost)
        never, same = conflict([holds.play(*k) for k in q], lag+1, lost)
        if never is not None:
            raise ValueError("lost permanent collision")
        frames["later"] = _counter(2400, lag+1, lost, same, q)
        if frames["before"]["safe"] or frames["later"]["safe"]:
            raise ValueError("not tight")
        if not frames["quiet"]["safe"] or not frames["arrival"]["safe"]:
            raise ValueError("missed deadline")
        out.append(dict(lag=lag, **frames))
    return out
