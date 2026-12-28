"""Offline FD1 smoke bounds for arbitrary future wind, plus an exact Bronze Watch case.

No call here authorizes a sighting. The two-source optimization assumes the
unmodified two-room fixture and its clock. See forecast.md for the proof.
"""
from typing import NamedTuple


class Visit(NamedTuple):
    """A simultaneous periodic 32² visit in one persistent realm."""
    realm: int


class Seam(NamedTuple):
    """One ordered seam fold in either direction, with |speed| <= max_speed."""
    left: tuple
    right: tuple
    max_speed: int


class Injection(NamedTuple):
    """A producer on one cell. Its known upper bound on positive addition."""
    cell: tuple
    maximum: int


def _code(value, low=0, high=127):
    if type(value) is not int or not low <= value <= high:
        raise ValueError(f"integer in [{low},{high}] required")
    return value


def _cell(key):
    if type(key) is not tuple or len(key) != 2:
        raise ValueError("expected (persistent realm, row-major cell)")
    _code(key[0], 0, 65534)
    _code(key[1], 0, 1023)
    return key


def _adjacent(key):
    r, i = key
    x = i & 31
    return ((r, i-x+(x-1)%32), (r, i-x+(x+1)%32),
            (r, (i-32)%1024), (r, (i+32)%1024))


def _reverse_visit(weights, realm):
    # Only the current support and its four neighbors can get a nonzero price.
    active = {k for k in weights if k[0] == realm}
    support = active.union(n for k in active for n in _adjacent(k))
    out = {k: 2*h for k, h in weights.items() if k[0] != realm}
    for key in support:
        h = weights.get(key, 0)
        a, b = sorted((weights.get(k, 0) for k in _adjacent(key)), reverse=True)[:2]
        out[key] = max(2*h, h+a, a+b)
    return out


def _opening_cost(initial, key, q, weights):
    # The frozen opening fixes donor and receiver limits. Spend q integral
    # units on positive gains in descending order, retaining the rest.
    h = weights.get(key, 0)
    cost = q*h
    moves = [(weights.get(n, 0)-h, min(q//2, (127-initial.get(n, 0))//4))
             for n in _adjacent(key)]
    for gain, cap in sorted(moves, reverse=True):
        if gain <= 0:
            break
        moved = min(q, cap)
        cost += moved*gain
        q -= moved
    return cost


def upper_dose(initial, events, corridor, *, release_budget=None):
    """Integer upper bound on terminal positive smoke over distinct cells.

    initial is a complete sparse dict of canonical signed densities. An absent
    entry means a known zero. Supply a chronological list or tuple including
    each individual seam fold and each producer bound. A corridor is an
    iterable of (persistent realm, cell) pairs. Every visit may use new wind.
    An optional release_budget must bound total positive additions across
    all Injection events. It does not include the initial field.
    """
    if type(initial) is not dict:
        raise ValueError("expected complete sparse opening")
    initial = initial.copy()
    if type(events) not in (tuple, list):
        raise ValueError("ordered event list or tuple required")
    trace = tuple(events)
    if release_budget is not None and (type(release_budget) is not int or release_budget < 0):
        raise ValueError("nonnegative integer release budget required")
    for key, value in initial.items():
        _cell(key)
        _code(value, -127)
    target = tuple(_cell(k) for k in corridor)
    if not target or len(set(target)) != len(target):
        raise ValueError("expected nonempty distinct target cells")
    weights = dict.fromkeys(target, 1)
    additions = []
    scale = 1
    first = None
    for j in reversed(range(len(trace))):
        event = trace[j]
        if type(event) is Visit:
            r = _code(event.realm, 0, 65534)
            if j == 0:
                first = r
            else:
                weights = _reverse_visit(weights, r)
                scale *= 2
        elif type(event) is Seam:
            a, b = _cell(event.left), _cell(event.right)
            if a == b:
                raise ValueError("aliased seam endpoints")
            s = _code(event.max_speed)
            x, y = weights.get(a, 0), weights.get(b, 0)
            if s and x != y:
                weights = {k: h*128 for k, h in weights.items()}
                weights[a if x < y else b] = 128*min(x, y) + s*abs(x-y)
                scale *= 128
        elif type(event) is Injection:
            if type(event.maximum) is not int or event.maximum < 0:
                raise ValueError("nonnegative positive addition bound required")
            additions.append((weights.get(_cell(event.cell), 0), scale, event.maximum))
        else:
            raise ValueError("unrecognized operation")
    # Keep every occurrence. Compare prices from distinct dates in the
    # same units before allocating one shared positive release budget.
    prices = [(h*(scale//d), cap) for h, d, cap in additions]
    if release_budget is None:
        cost = sum(h*cap for h, cap in prices)
    else:
        cost = 0
        for h, cap in sorted(prices, reverse=True):
            amount = min(release_budget, cap)
            cost += amount*h
            release_budget -= amount
            if not release_budget:
                break
    for key, q in initial.items():
        if q > 0:
            cost += (_opening_cost(initial, key, q, weights)
                     if key[0] == first else q*weights.get(key, 0))
    return min(127*len(target), cost//scale)


# Exact characterization only for the two sources at (0,0) and (2,1).
def limit(g):
    """Highest tolerable second release for a known first release."""
    _code(g)
    m = min(g//2, 31)
    return min((511-4*g)//3, (511-3*g-m)//4)


def leak(raw, percent):
    """FD1 suppression, rounded upward for each positive emission."""
    return (_code(raw)*(100-_code(percent, 0, 95)) + 99)//100


def frontier(a, b):
    """All componentwise minimal percentage pairs for two raw releases."""
    _code(a)
    _code(b)
    best = 96
    result = []
    for p in range(96):
        t = limit(leak(a, p))
        q = max(0, 100-(100*t)//b) if b else 0
        if q < best:
            result.append((p, q))
            best = q
            if not q:
                break
    return tuple(result)


def opening(g, s):
    plane = [0]*1024
    plane[0], plane[34] = _code(g), _code(s)
    return tuple(plane)


def _wind(*edits):
    wind = [(0, 0)]*256
    for block, x, y in edits:
        wind[block] = (x, y)
    return tuple(wind)


def challenge(g):
    """A legal four-visit wind. With late gear (-1000,0,0) it refutes every
    s above limit(g), even if Kit could select any permitted fixed lean.
    """
    _code(g)
    calm = _wind()
    if g >= 87:
        north = _wind((1, 0, -64), (241, 0, 64))
        return north, north, calm, calm
    # Send exactly 28 east when the first southward face hits its cap.
    x = (28*128+g-1)//g if g >= 63 else 0
    split = _wind((0, x, 64), (16, 0, -64))
    south = _wind((0, 0, 64), (16, 0, -64))
    return split, south, south, calm


if __name__ == "__main__":
    import argparse
    parser = argparse.ArgumentParser(description="Minimum Bronze Watch suppression under all winds")
    parser.add_argument("a", type=int, help="raw smoke at (0,0), 0..127")
    parser.add_argument("b", type=int, help="raw smoke at (2,1), 0..127")
    args = parser.parse_args()
    if not 0 <= min(args.a, args.b) <= max(args.a, args.b) <= 127:
        parser.error("each raw smoke release must lie in 0..127")
    choices = frontier(args.a, args.b)
    p, q = min(choices, key=lambda pair: (sum(pair), pair))
    print(f"{len(choices)} minimal pairs. Minimum total {p+q} points at {p}% and {q}%.")
    g, s = leak(args.a, p), leak(args.b, q)
    print(f"Releases {g} and {s}. Second release must stay at or below {limit(g)} for this first release.")
