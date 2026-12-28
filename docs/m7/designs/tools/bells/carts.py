#!/usr/bin/env python3
"""Two lanterns. Compile independent request cards or return a crossing cycle."""
from collections import defaultdict, deque
from itertools import product
from pathlib import Path
import sys
from typing import NamedTuple

if __package__ and "." in __package__:
    from ..afternoon import day
else:
    if not __package__:
        sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from afternoon import day


SEAL = 2340  # 11:59:59, ticks at 60 Hz from 11:59:20
A = ("stop", 1, day.DEADLINES[0])
B = ("stop", 4, 1212)
FLAG = ("launch", 4, day.SIGN)
ROBUST = ("stop", 4, 1800)
CALLS = ((20, 0), (60, 1), (100, 0))  # seconds after noon, cart


def _late(row):
    return int((row.stock() & 4) == 0)


def serve(request, a, b):
    """Studio replay. 0/1 selects a local rank, None passes. Return cart IDs."""
    row = day.supply()[day.integer("request", request, 0, day.LAST)]
    for rank in (a, b):
        if rank is not None:
            day.integer("call", rank, 0, 1)
    opens = (0, 40 * _late(row))
    seen = [0, 0]
    stock = {0, 1}
    loans = [None, None]
    for second, cart in CALLS:
        for desk, rank in enumerate((a, b)):
            if second >= opens[desk]:
                if seen[desk] == rank and cart in stock:
                    stock.remove(cart)
                    loans[desk] = cart
                seen[desk] += 1  # An empty cart still calls.
    return tuple(loans)


def play(request, orders, outings, *, sale=False):
    """Check two later choices, each against its own kit, purse and route."""
    if any(type(pair) is not tuple or len(pair) != 2 for pair in (orders, outings)):
        raise ValueError("two visitors")
    loans = serve(request, *orders)
    # Save both coins. A second visitor has a separate purse of the same size.
    receipt = day.market()[2 * day.flag("other buyer", sale)]
    ends = []
    for loan, name in zip(loans, outings):
        if name is None:
            ends.append(None)
            continue
        if name not in ("stars", "boat") or (name == "stars" and loan is None):
            raise ValueError("outing or missing lantern")
        ends.append(day.play(receipt, 4 if loan is not None else 0,
                             day.supply()[request].stock(), name))
    return tuple(ends)


def _reader(lamp, error):
    if type(lamp) is not tuple or len(lamp) != 3:
        raise ValueError("lamp")
    event, ticket, tick = lamp
    if type(event) is not str or event not in ("launch", "stop"):
        raise ValueError("crossing event")
    day.integer("ticket", ticket, 1, 4)
    day.integer("sample before seal", tick, error, SEAL - 1 - error)

    def possible(row):
        time = getattr(row, event)[ticket - 1]
        if tick - error < time <= tick + error:
            return (0, 1)
        return (int(time <= tick),)

    return possible


class Case(NamedTuple):
    a: int
    b: int
    light: int
    late: int
    count: int
    request: int  # first compatible input, for Studio only


def cases(*, a=A, b=B, light=FLAG, error=0):
    """One shared public reading. With error, an input can fit several cases."""
    day.integer("clock error", error, 0, SEAL - 1)
    readers = tuple(_reader(lamp, error) for lamp in (a, b, light))
    groups = {}
    for request, row in enumerate(day.supply()):
        late = _late(row)
        for x, y, z in product(*(read(row) for read in readers)):
            key = (x, y, z, late)
            groups.setdefault(key, [0, request])[0] += 1
    return tuple(Case(*k, *v) for k, v in groups.items())


def rows():
    """JSON-ready Studio table, retaining the first example for each row."""
    return [case._asdict() for case in cases()]


class Cards(NamedTuple):
    a: dict  # (own lamp, received light or None) -> rank
    b: dict
    conflict: tuple  # consecutive edges of a cycle with inconsistent parity


def solve(readers="", **samples):
    """One vertex per legal local view. Keep source cases out of the cards."""
    if type(readers) is not str or readers not in ("", "A", "B", "AB"):
        raise ValueError("flag readers")
    graph = defaultdict(list)
    for case in cases(**samples):
        a = ("A", case.a, case.light if "A" in readers else None)
        b = ("B", case.b, case.light if "B" in readers else None)
        graph[a].append((b, case))
        graph[b].append((a, case))

    rank, path = {}, {}
    for root in graph:
        if root in rank:
            continue
        rank[root], path[root] = 1, ()
        queue = deque([root])
        while queue:
            u = queue.popleft()
            for v, edge in graph[u]:
                need = rank[u] ^ 1 ^ edge.late
                if v not in rank:
                    rank[v], path[v] = need, path[u] + (edge,)
                    queue.append(v)
                elif rank[v] != need:
                    # Delete the common stem. Opposite parallel edges work too.
                    p, q = path[u], path[v]
                    while p and q and p[0] == q[0]:
                        p, q = p[1:], q[1:]
                    return Cards({}, {}, p + (edge,) + q[::-1])

    def card(desk):
        return {(x, z): r for (owner, x, z), r in rank.items() if owner == desk}

    return Cards(card("A"), card("B"), ())


def closest_pair():
    """Opposite openings with least maximum separation of any observed event."""
    by_opening = ({}, {})
    for i, row in enumerate(day.supply()):
        by_opening[_late(row)].setdefault(row.launch + row.stop, i)
    normal, late = by_opening
    return min((max(abs(x - y) for x, y in zip(p, q)), i, j)
               for p, i in normal.items() for q, j in late.items())


if __name__ == "__main__":
    print("A B Flag Late   Count   Example request")
    for case in cases():
        print(f"{case.a} {case.b} {case.light:4} {case.late:4} {case.count:7} {case.request:9}")
    for who in ("", "A", "B", "AB"):
        result = solve(who)
        print("Flag to", who or "neither")
        if result.conflict:
            print("  Conflict on requests", *(r.request for r in result.conflict))
        else:
            for name, card in zip("AB", (result.a, result.b)):
                for (own, light), rank in sorted(card.items()):
                    seen = f"lamp {own}" if light is None else f"lamp {own}, flag {light}"
                    print(f"  {name} sees {seen} ->", ("first", "second")[rank])
    gap, p, q = closest_pair()
    print(f"Closest opposite openings at requests {p} and {q}, maximum gap {gap} ticks")
    for radius in (503, 504):
        result = solve("AB", light=ROBUST, error=radius)
        print("Stop lamp with error", radius, "conflict" if result.conflict else "works")
