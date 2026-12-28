"""Inverse design for the town's public sign and the three setup deadlines."""
from functools import lru_cache
from itertools import combinations, groupby

from . import day


def packs(slots):
    """Carrying has no cost beyond space, so a full pack suffices."""
    day.integer("capacity", slots, 0, 3)
    return tuple(sum(1 << i for i in keep) for keep in combinations(range(3), slots))


@lru_cache(maxsize=1)
def landings():
    # A trace is identified by all four launch AND stop times. Preserve
    # different event times even when the same workshops miss their cuts.
    return tuple(dict.fromkeys(day.supply()))


def shortfall(row):
    return tuple(max(0, row.stop[ticket - 1] - deadline)
                 for ticket, deadline in zip(day.TICKETS, day.DEADLINES))


def window(read, slots=2):
    """All nonnegative ticks when this yes/no question saves the three crafts.

    Signal YES means the event happened at or before the sample tick.
    Return a half-open interval, None if empty. Noon is the final sample.
    """
    day.integer("capacity", slots, 0, 3)
    events = [[] for _ in day.TICKETS]
    for row in landings():
        t = day.integer("event time", read(row), 0, 2400)
        for i, late in enumerate(shortfall(row)):
            if late:
                events[i].append(t)
    risks = [r for r in events if r]
    if len(risks) <= slots:
        return 0, 2401
    # On YES cover every risk that has begun. On NO cover every risk
    # that has not ended. A single pack per outcome must cover their union.
    lo = sorted(map(max, risks))[len(risks) - slots - 1]
    hi = sorted(map(min, risks))[slots]
    return (lo, hi) if lo < hi else None


def signs():
    return {name: [window(lambda row: getattr(row, name)[i]) for i in range(4)]
            for name in ("launch", "stop")}


def minimal(vectors):
    """Minimal nonnegative triples under the componentwise order."""
    front = []
    for v in sorted(set(vectors)):
        # Sorted by first coordinate, so survivors need no later deletion.
        if not any(b <= v[1] and c <= v[2] for _, b, c in front):
            front.append(v)
    return tuple(front)


ZERO = (0, 0, 0)


def join(a, b):
    return max(a[0], b[0]), max(a[1], b[1]), max(a[2], b[2])


def demands(read):
    """Worst deficiency at each desk among histories with a common observation."""
    groups = {}
    for row in landings():
        answer = read(row)
        groups[answer] = join(groups.get(answer, ZERO), shortfall(row))
    return groups


@lru_cache(maxsize=2048)
def _repairs(groups, slots):
    # Across different histories the fixed town edit must work everywhere.
    # Inside one observation class the visitor must choose ONE pack.
    front = (ZERO,)
    bags = packs(slots)
    for need in groups:
        possible = minimal(tuple(0 if mask & (1 << i) else d for i, d in enumerate(need))
                           for mask in bags)
        front = minimal(join(a, b) for a in front for b in possible)
    return front


def repairs(read, slots):
    """Every nondominated setup extension, in ticks. Carry choices may respond."""
    return _repairs(tuple(sorted(set(demands(read).values()))), slots)


def schedule(read, slots, extension):
    """Produce executable pack decisions keyed by public signals only."""
    if type(extension) is not tuple or len(extension) != 3:
        raise ValueError("three setup extensions")
    for x in extension:
        day.integer("setup extension", x, 0, 2400)
    result = {}
    for signal, need in demands(read).items():
        required = sum(1 << i for i in range(3) if need[i] > extension[i])
        options = [p for p in packs(slots) if p & required == required]
        if not options:
            raise ValueError("no pack")
        result[signal] = min(options)
    return result


@lru_cache(maxsize=1)
def lamp_profile():
    """Changes in the feasible edits for a single glance at the four stop lights.

    A history moves between cells of the public observation partition at
    most four times. Each cell stores three bit sets. In each, order history
    bits by that desk's lateness. The highest bit gives the exact maximum
    deficiency even after a deletion. Simultaneous stops move together.
    """
    land = landings()
    costs = list(map(shortfall, land))
    ranked, positions = [], []
    for tool in range(3):
        order = sorted(range(len(costs)), key=lambda j: costs[j][tool])
        inverse = [0] * len(order)
        for r, j in enumerate(order):
            inverse[j] = 1 << r
        positions.append(inverse)
        ranked.append([costs[j][tool] for j in order])
    # Each set bit is removed from the old observation and added to the new.
    masks = [[0] * 3 for _ in range(16)]
    masks[0] = [(1 << len(land)) - 1] * 3
    seen = [0] * len(land)
    changes = sorted((time, j, 1 << i) for j, row in enumerate(land)
                     for i, time in enumerate(row.stop))
    out = []
    begin = 0

    def store(end):
        groups = {tuple(ranked[i][bits.bit_length() - 1] for i, bits in enumerate(cell))
                  for cell in masks if cell[0]}
        if out and out[-1][2] == tuple(sorted(groups)):
            out[-1] = (out[-1][0], end, out[-1][2])
        elif begin < end:
            out.append((begin, end, tuple(sorted(groups))))

    for now, events in groupby(changes, key=lambda e: e[0]):
        store(now)
        for _, trace, bit in events:
            old = seen[trace]
            seen[trace] |= bit
            for i in range(3):
                masks[old][i] ^= positions[i][trace]
                masks[seen[trace]][i] |= positions[i][trace]
        begin = now
    store(2401)
    return tuple(out)


def lamp_edits(slots):
    """Half-open time intervals and all Pareto-minimal fixed physical edits."""
    rows = []
    for first, end, groups in lamp_profile():
        options = _repairs(groups, slots)
        if rows and rows[-1][2] == options:
            rows[-1] = (rows[-1][0], end, options)
        else:
            rows.append((first, end, options))
    return tuple(rows)


def report():
    one = lamp_edits(1)
    blind = lambda row: None
    return dict(requests=len(day.supply()), distinct_landings=len(landings()),
                windows=signs(), blind={i: repairs(blind, i) for i in range(4)},
                posts={i: postings(i) for i in (1, 2)}, combined=postings(1, True),
                flag_at_264=schedule(day.Landing.light, 2, ZERO),
                one_slot_glances=[(a, b) for a, b, v in one if ZERO in v],
                one_slot_repairs={t: next(min(v, key=sum) for a, b, v in one if a <= t < b)
                                  for t in (767, 768, 1308, 1752, 1753, 1800, 1883, 1884, 2304)})


def postings(slots, combined=False):
    """Exact nondominated question trees from three public setup records.

    A question asks if at least one requested kit missed setup. Compound
    notices must be authorized separately. An answer branch is followed
    only when complete stock data supports it. The numerator counts reads
    over the sealed 854 rows, with no inference about player probabilities.
    """
    bags = packs(slots)
    questions = range(1, 8) if day.flag("combined", combined) else (1, 2, 4)
    counts = {}
    for row in day.supply():
        missed = 7 ^ row.stock()
        counts[missed] = counts.get(missed, 0) + 1

    @lru_cache(maxsize=None)
    def solve(states):
        for bag in bags:
            if all(m & ~bag == 0 for m in states):
                return ((0, 0, ("carry", bag)),)
        options = {}
        for question in questions:
            yes = tuple(m for m in states if m & question)
            no = tuple(m for m in states if not m & question)
            if not yes or not no:
                continue
            a, b = (sum(counts[m] for m in group) for group in (yes, no))
            for r1, p1, positive in solve(yes):
                for r2, p2, negative in solve(no):
                    key = (a + b + r1 + r2, a * b + p1 + p2)
                    options.setdefault(key, ("missing", question, positive, negative))
        result = []
        for (reads, pairs), tree in sorted(options.items()):
            if not result or pairs < result[-1][1]:
                result.append((reads, pairs, tree))
        return tuple(result)

    return solve(tuple(sorted(counts)))
