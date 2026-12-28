"""Public arithmetic only. No identification, grants or authority happen here.

A mask pair is always (this season, standing). Bit x admits a load showing
exactly safeguards x. Index x + 64 names this season in the planning graph.
"""
from itertools import combinations, product


LIMIT = 12
ALL = (1 << 64) - 1
UP = tuple(sum(1 << x for x in range(64) if p & x == p) for p in range(64))


def integer(value, low, high):
    if type(value) is not int or not low <= value <= high:
        raise ValueError("integer outside domain")
    return value


def _rows(rows, width):
    if type(rows) is not tuple or len(rows) > LIMIT:
        raise ValueError("row capacity")
    if any(type(row) is not tuple or len(row) != width for row in rows):
        raise ValueError("row shape")


def _docket(positive, adverse):
    _rows(positive, 3)
    if type(adverse) is not tuple or len(positive) + len(adverse) > LIMIT:
        raise ValueError("docket capacity")
    for witness, group, profile in positive:
        integer(witness, 1, 2**32 - 1)
        integer(group, 0, 2)
        integer(profile, 0, 63)
    if tuple(sorted(positive)) != positive:
        raise ValueError("filing order")
    for profile in adverse:
        integer(profile, 0, 63)


def _neighbors(positive, x):
    return tuple({w for w, g, p in positive if g == i and x & p == p}
                 for i in range(3))


def eligible(positive, adverse):
    """Literal matchings. An observer appearing on every triple is pivotal."""
    _docket(positive, adverse)
    season = standing = 0
    for x in range(64):
        if any(x & h == x for h in adverse):
            continue
        common = None
        for a, b, c in product(*_neighbors(positive, x)):
            if a == b or b == c or c == a:
                continue
            if common is None:
                common = {a, b, c}
            else:
                common.intersection_update((a, b, c))
            if not common:
                break
        if common is not None:
            season |= 1 << x
            if not common:
                standing |= 1 << x
    return season, standing


def objection(positive, adverse, x, standing):
    """A public finding or a deficient group of frontages, without private IDs."""
    _docket(positive, adverse)
    integer(x, 0, 63)
    if type(standing) is not bool:
        raise ValueError("term")
    for h in sorted(adverse):
        if x & h == x:
            return ("finding", h)
    neighbors = _neighbors(positive, x)
    for n in range(1, 4):
        for group in combinations(range(3), n):
            seen = set().union(*(neighbors[i] for i in group))
            if len(seen) < n + standing:
                return ("witnesses", group, len(seen), n + standing)
    return ()


def minima(mask):
    integer(mask, 0, ALL)
    out = []
    for x in range(64):
        if mask & (1 << x):
            out.append(x)
            mask &= ~UP[x]
    return tuple(out)


def valid(mask):
    integer(mask, 0, ALL)
    return all(mask & UP[x] == UP[x] for x in minima(mask))


def choose(legal, requests):
    """Full Boolean lattice cut with explicit forward and reverse arcs.

    Requests contribute signed scores once for this season and separately
    for later seasons. Zero scores and tied optima favor less open streets.
    """
    _rows(requests, 3)
    if type(legal) is not tuple or len(legal) != 2:
        raise ValueError("legal envelope")
    season, standing = legal
    if not valid(season) or not valid(standing) or standing & ~season:
        raise ValueError("inconsistent envelope")
    weight = [0] * 128
    for x, now, later in requests:
        integer(x, 0, 63)
        weight[x + 64] += integer(now, -127, 127)
        weight[x] += integer(later, -127, 127)
    total = sum(max(w, 0) for w in weight)
    source, sink = 128, 129
    edges = [[] for _ in range(130)]

    def edge(a, b, capacity):
        edges[a].append([b, capacity, len(edges[b])])
        edges[b].append([a, 0, len(edges[a]) - 1])

    allowed = (season << 64) | standing
    for v, w in enumerate(weight):
        if w > 0:
            edge(source, v, w)
        elif w < 0:
            edge(v, sink, -w)
        if not (allowed >> v) & 1:
            edge(v, sink, total + 1)
        for bit in range(7):
            if not v & (1 << bit):
                edge(v, v | (1 << bit), total + 1)
    score = total
    while True:
        prev = [None] * 130
        prev[source] = (-1, -1)
        queue = [source]
        for a in queue:
            for i, (b, residual, _) in enumerate(edges[a]):
                if residual and prev[b] is None:
                    prev[b] = (a, i)
                    queue.append(b)
            if prev[sink]:
                break
        if not prev[sink]:
            reached = sum(1 << v for v in queue if v != source)
            return (reached >> 64, reached & ALL), score
        path = []
        b = sink
        while b != source:
            a, i = prev[b]
            path.append((a, i))
            b = a
        sent = min(edges[a][i][1] for a, i in path)
        score -= sent
        for a, i in path:
            b, _, reverse = edges[a][i]
            edges[a][i][1] -= sent
            edges[b][reverse][1] += sent
