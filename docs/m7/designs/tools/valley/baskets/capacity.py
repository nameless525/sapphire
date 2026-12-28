"""Marginal storage and actual FIFO identities for fixed, confirmed work.

A unit threshold is the least extension that saves this spill or serves this
miss. The bit it names is a difference in counts, never a physical item.
See tools/baskets/README.md for the sparse input and boundary proofs.
"""
from dataclasses import replace
from typing import NamedTuple, Optional

from ..fixtures import flag, integer
from .practice import Harvest, HORIZON

MAX = (1 << 64) - 1


class Span(NamedTuple):
    """A run of increasing thresholds, or a run that no extension can cure."""
    first: Optional[int]
    count: int


class Frontier:
    """Simultaneously update all extra capacities from zero initial surplus."""
    __slots__ = ("_ends", "_count")

    def __init__(self):
        self._ends = []  # descending positions i such that bit i differs from i+1
        self._count = 0

    @property
    def boundaries(self):
        return tuple(self._ends)

    def unit(self, spill):
        return self.batch(spill, 1)[0].first

    def batch(self, spill, count):
        """Consume identical events without expanding their units."""
        flag("spill", spill)
        integer("event count", count, 0, MAX - self._count)
        self._count += count
        stack = self._ends
        same = (len(stack) & 1) == int(spill)
        cursor = 0
        ranges = []
        while count:
            if same:
                if not stack:
                    # Infinite vacant tail. Even an unbounded extension misses.
                    ranges.append(Span(None, count))
                    break
                cursor = stack.pop()
            # The next run has the opposite bit. Its entire prefix changes.
            stop = stack[-1] if stack else MAX
            taken = min(count, stop - cursor)
            ranges.append(Span(cursor + 1, taken))
            count -= taken
            cursor += taken
            if stack and cursor == stop:
                stack.pop()
                same = True
            else:
                stack.append(cursor)
        return tuple(ranges)


def marginal(rows):
    """Score an unchanged schedule from the smaller rack alone."""
    f = Frontier()
    for row in rows:
        if row.missed:
            yield (row.turn, "miss", f.unit(False))
        if row.freight == "overflow":
            yield (row.turn, "spill", f.unit(True))


def windows(rows):
    """All activation dates for a single extra place, grouped by first use.

    For a morning installation look for the next evening overflow, then
    the next missed morning strictly *after* that evening. None means the
    confirmed history stops first. This is a hindsight query.
    """
    start, wait, result = 1, [], []
    for row in rows:
        if row.missed:
            result.extend(dict(start=lo, end=hi, saved=hi, served=row.turn) for lo, hi in wait)
            wait.clear()
        if row.freight == "overflow":
            wait.append((start, row.turn))
            start = row.turn + 1
    result.extend(dict(start=lo, end=hi, saved=hi, served=None) for lo, hi in wait)
    if start <= len(rows):
        result.append(dict(start=start, end=len(rows), saved=None, served=None))
    return result


def transfer(base, trial):
    """Certify a one-slot difference against the full independently paid run.

    Compare trusted Harvest cuts. A changed choice outside the one-hook
    intervention stops the explanation. The displaced item is the only
    extra state required by the identity walk between two dates.
    """
    if not base or len(base) != len(trial) or len(base) > HORIZON:
        raise ValueError("matching dated cuts required")
    extra = installed = None
    changes = []
    for t, (a, b) in enumerate(zip(base, trial), 1):
        if (type(a) is not Harvest or type(b) is not Harvest or a.turn != t
                or a.places != 3 or a.fitted_for is not None or a.fruit != 2):
            raise ValueError("outside the three-hook comparison")
        opening = a.opening if extra is None else tuple(sorted(a.opening + (extra,)))
        payments = a.payments
        if b.fitted_for is not None:
            if installed or type(b.fitted_for) is not int or b.fitted_for != t - 1:
                raise ValueError("unmatched commission")
            if t > 1 and base[t - 2].freight != "overflow":
                raise ValueError("unwitnessed commission")
            installed = t
            payments = (("court", "carpenter", 2, "fit spare hook"),) + payments
        used, shipped, freight = a.used, a.shipped, a.freight
        if extra is not None and a.demand == 2 and (used is None or used > extra):
            # The full rack takes the earlier item. The old withdrawal
            # becomes the new difference, possibly empty at a saved meal.
            used, extra = extra, used
            if t - used > 6:
                raise ValueError("extra item expired")
            if extra is None:
                shipped += 1
                payments = tuple((p, q, value + int(job in ("fruit received", "meals")), job)
                                 for p, q, value, job in payments)
            changes.append(dict(turn=t, take=used, spare=extra))
        if installed and extra is None and a.freight == "overflow":
            freight, extra = "stored", t
            changes.append(dict(turn=t, take=None, spare=t))
        closing = a.hooks if extra is None else tuple(sorted(a.hooks + (extra,)))
        expected = replace(a, opening=opening, hooks=closing, fitted_for=b.fitted_for,
                           used=used, places=3 + int(installed is not None),
                           freight=freight, shipped=shipped, payments=payments)
        if expected != b:
            raise ValueError(f"different inputs or unmatched receipt at harvest {t}")
    return dict(installed=installed, changes=changes, closing=extra)


def comparison(three, four, later):
    return dict(marginal=[list(r) for r in marginal(three)], windows=windows(three),
                four=transfer(three, four), later=transfer(three, later))
