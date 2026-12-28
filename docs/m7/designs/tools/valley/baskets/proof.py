"""Offline supply test under signed, stock-independent alternatives.

Only the secondary withdrawal is at risk here. A slot holds one interchangeable
spare. No age, political or biological fact may change a later choice in this
test. See tools/baskets/README.md for the elimination of the skipper's choices.
"""
from typing import NamedTuple, Optional

from ..fixtures import integer

PERIOD = 120  # lcm(24, 5, 3)
MAX = 2**32 - 1


class Block(NamedTuple):
    """Maxima in units of 1/K basket. Opening and rise peak BEFORE returns."""
    shift: int = 0
    suffix: int = 0
    opening: int = 0
    rise: int = 0

    def then(self, other):
        u, r, h, p = self
        v, s, j, q = other
        return Block(u + v, max(r + v, s), max(h, u + j), max(p, q, r + j))

    def repeated(self, copies):
        """All copies may choose independently, including across the join."""
        integer("copies", copies, 0, 2**64 - 1)
        if not copies:
            return Block()
        if copies == 1:
            return self
        u, r, h, p = self
        drift = max(0, (copies - 1) * u)
        return Block(copies * u, r + drift, h + drift,
                     max(p, r + h + max(0, (copies - 2) * u)))


def fixed(rows, k, debt=0):
    """Fold (morning withdrawal, eligible evening return) on a fixed calendar.

    Consume any *opening* debt once. A join inside this prefix must pass the
    unconsumed debt on to the next piece. Never repeat a locked prefix.
    """
    integer("spacing", k, 1, MAX)
    integer("owed", debt, 0, MAX)
    value = Block()
    for d, a in rows:
        integer("withdrawal", d, 0, 1)
        integer("eligible return", a, 0, 1)
        shift = k * (d - a) + (0 if debt else a)
        debt = max(0, debt - a)
        value = value.then(Block(shift, max(0, shift), k * d, k * d))
    return value


class Failure(NamedTuple):
    start: int  # first morning in the violating interval
    turn: int   # missed withdrawal, before that day's return


class Certificate(NamedTuple):
    k: int
    window: int
    block: Block
    states: int
    edges: int
    opening: Optional[int]   # minimum for arbitrary repetition, None if unbounded
    hooks: Optional[int]
    failure: Optional[Failure]  # earliest for the supplied opening and rack

    def example(self, limit=12000):
        """One legal booking and outside-work history up to the counterexample.

        Place each required lesson inside [start, turn) whenever possible.
        The number of lost returns on that interval determines its deficit.
        Leave the homeward berth free before start. Sell at the earliest
        opportunity thereafter and observe every obligation, even across terms.
        """
        integer("example limit", limit, 1, 12000)
        if self.failure is None or self.failure.turn > limit:
            raise ValueError("no counterexample within budget")
        start, turn = self.failure
        dates = []
        for end in range(24, turn + 24, 24):
            options = [t for t in range(end - (self.window or 24) + 1, end + 1) if t % 5]
            if not self.window:
                options = options[-1:]
            dates.append(next((t for t in options if start <= t < turn), options[-1]))
        lessons = set(dates)
        trips = [t for t in range(start, turn) if t % 5 and t not in lessons]
        return tuple(dates), tuple(trips[::self.k])


def _walk(k, window, x, b, offset=0, initial=(0, 0, 1)):
    # (max total, max suffix, first date of one such suffix). A taught
    # and an untaught state suffice. At a term boundary both paths reunite.
    layer = {False: initial}
    h = p = states = edges = 0
    failure = None
    for t in range(1, PERIOD + 1):
        end = ((t + 23) // 24) * 24
        due = end - int(end % 5 == 0)
        cost = k if t % 3 else 0
        after = {}
        states += len(layer)
        for taught, (u, r, source) in layer.items():
            h, p = max(h, u + cost), max(p, r + cost)
            if failure is None and (h > k * x or p > k * b):
                failure = Failure(1 if h > k * x else source, offset + t)
            choices = (False,)
            if not taught and t == due:
                choices = (True,)
            elif not taught and t % 5 and t > end - window:
                choices = (False, True)
            for teach in choices:
                edges += 1
                key = (t != end) and (taught or teach)
                shift = cost - (k - 1 if t % 5 and not teach else 0)
                total = u + shift
                tail, start = ((r + shift, source) if r + shift > 0
                               else (0, offset + t + 1))
                if key in after:
                    old, best, i = after[key]
                    total = max(total, old)
                    if best > tail:
                        tail, start = best, i
                after[key] = total, tail, start
        layer = after
    u, r, source = layer[False]
    return Block(u, r, h, p), source, states, edges, failure


def certify(k=9, window=0, opening=2, hooks=3):
    """Every approved lesson date and every legal sale, for arbitrarily many terms.

    window=0 fixes the last working date. Otherwise choose any working day in
    the final window of each 24-turn term. Start with no outstanding promise.
    The returned graph sizes describe one pass. Finding a later counterexample
    takes at most one additional pass, regardless of its distance.
    """
    integer("spacing", k, 1, MAX)
    integer("window", window, 0, 24)
    if window == 1:
        raise ValueError("a final service date would leave no appointment")
    integer("rack", hooks, 0, MAX)
    integer("opening", opening, 0, hooks)
    block, source, states, edges, failure = _walk(k, window, opening, hooks)
    u, r, h, p = block
    x = b = None
    if u <= 0:
        x = (h + k - 1) // k
        b = (max(p, r + h) + k - 1) // k

    # After n complete copies the greatest total is n*u and the greatest
    # suffix is r+max(0,(n-1)*u). The next copy can cross either threshold.
    if failure is None and (u > 0 or r + h > k * hooks):
        n = 1
        if u > 0:
            n = min(1 + (k * opening - h) // u,
                    max(1, 2 + (k * hooks - r - h) // u))
        initial = (n * u, r + max(0, (n - 1) * u), source)
        failure = _walk(k, window, opening, hooks, n * PERIOD, initial)[-1]
        if failure is None:
            raise ValueError("unreproduced interval")
    return Certificate(k, window, block, states, edges, x, b, failure)
