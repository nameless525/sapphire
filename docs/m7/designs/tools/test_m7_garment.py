"""D5 L16. Read the native anchor witnesses using an independent exact solver.

The six checks run on Python 3.9+ with -ISB. --native PATH also checks
a trusted, already built garment/main.rs executable against the snapshot.
"""
import argparse
from collections import Counter
from dataclasses import dataclass, field, replace
from fractions import Fraction
from itertools import groupby, product
from math import ceil, floor, lcm, prod
from pathlib import Path
import subprocess
import sys
import unittest

NATIVE = None
SNAPSHOT = Path(__file__).with_name("garment") / "vectors.txt"
Q = 256
UNIT = Q ** 8


@dataclass
class Row:
    weight: int
    buckets: tuple
    layers: list = field(default_factory=list)


@dataclass
class Rail:
    start: int
    required: int
    anchors: int
    witness: int
    rows: list = field(default_factory=list)


@dataclass
class Actor:
    name: str
    cap: int
    reserved: int
    worst: int
    reward: int
    available: int
    rails: list = field(default_factory=list)


def require(condition):
    if not condition:
        raise ValueError("invalid fixed-anchor witness")


def unpack(data):
    actors = []
    for line in data.decode("ascii").splitlines():
        tag, *values = line.split()
        if tag == "curve":
            continue
        if tag == "actor":
            actors.append(Actor(values[0], *map(int, values[1:])))
        elif tag == "rail":
            actors[-1].rails.append(Rail(*map(int, values)))
        elif tag == "row":
            weight, *triples = map(int, values)
            require(len(triples) % 3 == 0)
            buckets = tuple(zip(triples[::3], triples[1::3], triples[2::3]))
            actors[-1].rails[-1].rows.append(Row(weight, buckets))
        else:
            row = actors[-1].rails[-1].rows[-1]
            n = len(row.buckets)
            m = {"single": 1, "pair": 2}[tag]
            require(len(values) == m * (n + 1))
            v = list(map(int, values))
            row.layers.append(tuple((v[i], v[m+i*n:m+(i+1)*n]) for i in range(m)))
    return actors


def components(candidates):
    """Yield [left,right] for all consecutive eligible buckets."""
    for yes, group in groupby(enumerate(candidates), key=lambda pair: pair[1]):
        if yes:
            cells = [i for i, _ in group]
            yield cells[0], cells[-1]


def masses(row):
    """Direct integration over every latent box, including shared axes."""
    n = len(row.buckets)
    boundaries = {}
    for group in row.layers:
        for axis, cuts in group:
            require(0 <= axis < 8 and len(cuts) == n and all(0 <= x <= Q for x in cuts))
            boundaries.setdefault(axis, {0, Q}).update(cuts)
    parts = []
    for cuts in boundaries.values():
        edges = sorted(cuts)
        parts.append([(hi, hi-lo) for lo, hi in zip(edges, edges[1:])])
    totals = Counter()
    for box in product(*parts):
        state = dict(zip(boundaries, (x for x, _ in box)))
        volume = prod(d for _, d in box) * Q ** (8 - len(state))
        cells = [any(all(state[a] <= t[i] for a, t in layer) for layer in row.layers)
                 for i in range(n)]
        safe = [lo != 255 and all(cells[lo:hi+1]) for _, lo, hi in row.buckets]
        for lo, hi in components(safe):
            count = sum(t for t, _, _ in row.buckets[lo:hi+1])
            totals[lo, hi] += volume * count * row.weight
    return totals


def step(costs, start, marked):
    """Worst visible-run counts ending visible or hidden, respectively.

    Any hidden run contains a marked bucket. Keeping just one such bucket
    hidden never decreases the number of visible runs. Conversely an
    arbitrary subset of the marked buckets can be hidden in isolation.
    """
    shown, omitted = costs
    old = max(costs)
    return (old + 1 if start else max(shown, omitted + 1),
            old if marked else -1)


def optimum(starts, required, cap, terms):
    # Enumerate anchor decisions by bucket. Group identical futures by
    # last mark and the two costs of an adversary choosing the hidden set.
    states = {(-1, (-1, 0)): 0}
    for i, start in enumerate(starts):
        after = {}
        for (last, costs), value in states.items():
            for mark in (True, False):
                if not mark and required[i]:
                    continue
                next_costs = step(costs, start, mark)
                if max(next_costs) > cap:
                    continue
                gain = sum(w for lo, hi, w in terms if last < lo <= i <= hi) if mark else 0
                key = (i if mark else last, next_costs)
                after[key] = max(after.get(key, -1), value + gain)
        states = after
    return max(states.values(), default=None)


def verify(a):
    starts, required, chosen, terms = [], [], [], []
    costs = (-1, 0)
    draws, visible = a.reserved, False
    require(0 <= a.reserved <= a.cap <= 28 and a.rails[0].start)
    for rail in a.rails:
        n = len(rail.rows[0].buckets)
        require(1 <= n <= 32 and rail.start in (0, 1))
        require(0 <= rail.anchors < 1 << n)
        require((rail.required | rail.witness) & ~rail.anchors == 0)
        offset = len(starts)
        for row in rail.rows:
            require(len(row.buckets) == n and 1 <= row.weight < 65536)
            for i, (tri, lo, hi) in enumerate(row.buckets):
                require(tri >= 0 and ((lo, hi) == (255, 255) or (tri and 0 <= lo <= i <= hi < n)))
            terms.extend((lo+offset, hi+offset, w) for (lo, hi), w in masses(row).items())
        for i in range(n):
            starts.append(rail.start and i == 0)
            chosen.append(bool(rail.anchors & (1 << i)))
            required.append(bool(rail.required & (1 << i)))
            costs = step(costs, starts[-1], chosen[-1])
            now = not rail.witness & (1 << i)
            draws += int(now and (starts[-1] or not visible))
            visible = now
    require(max(costs) + a.reserved == draws == a.worst <= a.cap)
    require(a.available == sum(w for _, _, w in terms))
    require(a.reward == sum(w for lo, hi, w in terms if any(chosen[lo:hi+1])))
    require(a.reward == optimum(starts, required, a.cap-a.reserved, terms))


def hidden(eligible, anchors, n):
    kept = 0
    for lo, hi in components(bool(eligible & (1 << i)) for i in range(n)):
        run = sum(1 << i for i in range(lo, hi+1))
        if anchors & run:
            kept |= run
    return kept


def curve_scores(shared, quantize):
    """Invert the physical edges as fractions, then price every adjacent pair."""
    keys = (
        ((0, 1000), (70, 6013), (162, 18457), (256, 26991)),
        ((0, 34211), (91, 30001), (220, 10267), (256, 9107)),
        ((0, 33373), (103, 37412), (195, 47231), (256, 55231)),
        ((0, 63791), (59, 59901), (230, 49222), (256, 45500)),
    )

    def cut(edge, high, cell):
        boundary = Fraction((cell + high) * 65535, 32) + (223 if high else -223)
        for (s, u), (t, v) in zip(edge, edge[1:]):
            if min(u, v) <= boundary <= max(u, v):
                return max(0, s + (t-s) * (boundary-u) / (v-u) - 8)
        return Q if (edge[-1][1] >= boundary if high else edge[-1][1] <= boundary) else 0

    def events(cuts):
        scale = lcm(*(x.denominator for x in cuts))
        steps = sorted(set([0, Q] + cuts))
        return [(sum(1 << i for i, x in enumerate(cuts) if x >= h), int((h-l)*scale))
                for l, h in zip(steps, steps[1:])]

    def pair(law1, law2):
        both = Counter()
        for (a, x), (b, y) in product(events(law1), events(law2)):
            both[a & b] += x * y
        return both.items()

    cuts = [[quantize(cut(edge, j % 2, i)) for i in range(32)] for j, edge in enumerate(keys)]
    first = pair(cuts[0], cuts[1])
    second = events(list(map(min, cuts[2], cuts[3]))) if shared else pair(cuts[2], cuts[3])
    cells = Counter()
    for (a, x), (b, y) in product(first, second):
        cells[a | b] += x * y
    geometry = []
    for i in range(32):
        seed = 113*i + 173*9 + 11
        low, high = max(0, i - (seed % 5 < 2)), min(31, i + seed % 2)
        geometry.append((sum(1 << j for j in range(low, high+1)), 36 + seed % 139))
    weights = Counter()
    for covered, mass in cells.items():
        for l, h in components(not ext & ~covered for ext, _ in geometry):
            mask = sum(1 << i for i in range(l, h+1))
            weights[mask] += mass * sum(t for _, t in geometry[l:h+1])
    ends = 1 | (1 << 31)
    masks = [ends | (3 << i) for i in range(1, 30)]
    volume = sum(cells.values())
    return {a: Fraction(sum(w for m, w in weights.items() if m & a), volume) for a in masks}


def verify_curves(data):
    decisions = [line.split() for line in data.decode("ascii").splitlines()
                 if line.startswith("curve ")]
    require([d[1] for d in decisions] == ["0", "1"])
    for _, shared, *values in decisions:
        mask, lower, upper, alternative = map(int, values)
        low = curve_scores(int(shared), floor)
        high = curve_scores(int(shared), ceil)
        truth = curve_scores(int(shared), lambda x: x)
        require(low[mask] == max(low.values()) == Fraction(lower, UNIT))
        require(max(high.values()) == Fraction(upper, UNIT))
        require(max(high[a] for a in high if a != mask) == Fraction(alternative, UNIT))
        require(all(low[a] <= truth[a] <= high[a] for a in truth))
        require(truth[mask] == max(truth.values()))
        require((alternative < lower) == (shared == "0"))


class Garment(unittest.TestCase):
    def test_readback(self):
        data = SNAPSHOT.read_bytes().replace(b"\r\n", b"\n")
        if NATIVE is not None:
            run = subprocess.run([NATIVE, "--proof"], capture_output=True, timeout=15, check=True)
            self.assertEqual(data, run.stdout.replace(b"\r\n", b"\n"))
        verify_curves(data)
        actors = unpack(data)
        self.assertEqual([a.name for a in actors], ["cuff", "sleeves", "keep", "shared", "twins", "mobile"])
        for actor in actors:
            with self.subTest(name=actor.name):
                verify(actor)

    def test_reject_broken_certificates(self):
        a = unpack(SNAPSHOT.read_bytes())[0]
        for bad in (replace(a, worst=a.worst-1), replace(a, cap=a.worst-1),
                    replace(a, reward=a.reward+1), replace(a, available=a.available-1),
                    replace(a, rails=[replace(a.rails[0], witness=0)]),
                    replace(a, rails=[replace(a.rails[0], required=1 << 6)])):
            with self.assertRaises(ValueError):
                verify(bad)

    def test_adversary(self):
        for n in range(1, 7):
            full = (1 << n) - 1
            for anchors in range(1 << n):
                costs = (-1, 0)
                for i in range(n):
                    costs = step(costs, i == 0, anchors & (1 << i))
                worst = 0
                for eligible in range(1 << n):
                    shown = full ^ hidden(eligible, anchors, n)
                    worst = max(worst, bin(shown & ~(shown << 1)).count("1"))
                self.assertEqual(worst, max(costs))

    def test_one_control_lifts_both(self):
        row = Row(1, ((1, 0, 0), (1, 1, 1), (1, 2, 2)))
        row.layers = [((3, [128, 0, 0]),), ((3, [0, 128, 0]),)]
        self.assertEqual(masses(row), {(0, 1): UNIT})
        row.layers[1] = ((4, [0, 128, 0]),)
        self.assertEqual(masses(row), {(0, 0): UNIT//4, (0, 1): UNIT//2, (1, 1): UNIT//4})

    def test_last_band_and_largest_run(self):
        back = 255 << 20
        before, after = 4095 | back, 63 | back
        self.assertEqual(hidden(before, 1, 32), 4095)
        self.assertEqual(hidden(after, 1, 32), 63)
        self.assertEqual(hidden(after, 1 << 24, 32), back)
        self.assertEqual(hidden((1 << 32)-1, 1 << 31, 32), (1 << 32)-1)

    def test_nested_and_mandatory(self):
        for eligible in range(64):
            for anchors in range(64):
                old = hidden(eligible, anchors, 6)
                self.assertFalse(old & ~eligible)
                for i in range(6):
                    self.assertFalse(hidden(eligible & ~(1 << i), anchors, 6) & ~old)
                    self.assertFalse(old & ~hidden(eligible, anchors | (1 << i), 6))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--native", type=Path)
    args, rest = parser.parse_known_args()
    NATIVE = args.native
    unittest.main(argv=[sys.argv[0]] + rest)
