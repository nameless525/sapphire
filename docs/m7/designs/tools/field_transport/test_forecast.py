"""All-weather smoke checks. Pass --native PATH for prepared Rust histories."""
from itertools import islice, product
from pathlib import Path
import random
import sys
import unittest

if __package__:
    from . import forecast as f
    from .bronze import frames, owner, worlds
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from field_transport import forecast as f
    from field_transport.bronze import frames, owner, worlds


SURVEY = tuple(sorted(owner.SAMPLES))
RELAY = tuple(sorted(owner.RELAY_SAMPLES))
LATE = (-1000, 0, 0)


def boundaries():
    for g in range(128):
        for s in (f.limit(g), f.limit(g)+1):
            if s <= 127:
                yield g, s


def seam(grid, u, v, speed):
    """Forward, one signed portal transfer using full receiver room."""
    if speed < 0:
        u, v = v, u
    q = grid[u]
    sign = 1 if q >= 0 else -1
    packet = sign*min(abs(q*speed)//128, 127-sign*grid[v])
    grid[u] -= packet
    grid[v] += packet


class Forecast(unittest.TestCase):
    def test_shared_reservoir_and_unknown_seam_order(self):
        a, b, c = (8, 0), (9, 0), (7, 2)
        ab, bc = f.Seam(a, b, 64), f.Seam(b, c, 64)
        events = (f.Visit(7), f.Visit(8), f.Injection(a, 64), f.Visit(9), f.Injection(b, 32),
                  ab, bc, ab)  # both orders, each leg may stay closed
        for budget in (35, 36):
            upper = f.upper_dose({(7, 0): 111}, events, SURVEY, release_budget=budget)
            self.assertEqual(upper, 127 if budget == 35 else 128)
            actual = 0
            for x, y in product(range(budget+1), range(33)):
                if x+y > budget:
                    continue
                for order in ((ab, bc), (bc, ab)):
                    grid = {a: x, b: y, c: 0}
                    for u, v, cap in order:
                        seam(grid, u, v, cap)
                    actual = max(actual, 111+grid[c])
            self.assertEqual(actual, upper)
        # One cell visited twice can have different prices on the two dates.
        trace = (f.Injection(a, 16), ab, f.Injection(a, 16), bc)
        self.assertEqual(f.upper_dose({}, trace, SURVEY, release_budget=16), 4)
        trace = (f.Injection(a, 16), ab, f.Injection(b, 16), bc)
        self.assertEqual(f.upper_dose({}, trace, SURVEY, release_budget=16), 8)

    def test_when_another_realm_can_matter(self):
        # Both seams touch the same cell of the realm served last.
        a, b, c = (8, 0), (9, 0), (7, 2)
        source = {(7, 0): 112, a: 64}
        visits = tuple(f.Visit(r) for r in (7, 8, 9))
        ab, bc = f.Seam(a, b, 64), f.Seam(b, c, 64)
        def bound(*steps):
            return f.upper_dose(source, visits+steps, SURVEY)
        self.assertEqual(bound(ab, bc), 128)
        self.assertEqual(bound(bc, ab), 112)
        self.assertEqual(bound(ab, f.Seam(b, (7, 3), 64)), 112)
        self.assertEqual(bound(f.Seam(a, b, 63), bc), 127)
        source[7, 0] = 111
        self.assertEqual(bound(ab, f.Injection(b, 2), bc), 128)
        self.assertEqual(bound(ab, bc, f.Injection(b, 2)), 127)
        self.assertEqual(bound(ab, f.Injection(b, 1), f.Injection(b, 1), bc), 128)

    def test_signed_seams_and_cancellation(self):
        a, b, c = (0, 0), (1, 0), (2, 0)
        events = (f.Seam(a, b, 64), f.Seam(b, c, 37), f.Seam(a, c, 51))
        for initial in product((-127, -1, 0, 1, 94, 127), repeat=3):
            start = dict(zip((a, b, c), initial))
            limit = f.upper_dose(start, events, (b, c))
            p = sum(max(0, x) for x in initial)
            for signs in product((-1, 0, 1), repeat=3):
                state = start.copy()
                for (u, v, cap), sign in zip(events, signs):
                    seam(state, u, v, cap*sign)
                self.assertEqual(sum(state.values()), sum(initial))
                self.assertLessEqual(sum(max(0, x) for x in state.values()), p)
                self.assertLessEqual(max(0, state[b])+max(0, state[c]), limit)

    def test_initial_room_and_unknown_wind(self):
        visit = f.Visit(7)
        # First-visit room tightens the naive bound from 63.5 to 31.
        self.assertEqual(f.upper_dose({(7, 34): 127}, [visit], SURVEY), 31)
        self.assertEqual(f.upper_dose({(7, 34): 127, (7, 2): 124}, [visit], SURVEY), 124)
        self.assertEqual(f.upper_dose({(7, 34): 127, (7, 2): -127}, [visit], SURVEY), 63)
        # Two equal best faces can each take half of a donor.
        self.assertEqual(f.upper_dose({(7, 0): 58}, [visit], ((7, 31), (7, 992))), 58)
        # Third best faces cannot multiply that same mass.
        self.assertEqual(f.upper_dose({(7, 0): 58}, [visit], ((7, 1), (7, 31), (7, 32))), 58)

    def test_dual_prices_at_every_switch(self):
        for g, s in boundaries():
            initial = {(7, 0): g, (7, 34): s}
            x, y, z = (f.upper_dose(initial, [f.Visit(7)]*t, target)
                       for t, target in ((1, SURVEY), (2, SURVEY), (3, RELAY)))
            self.assertEqual(z, s+(3*g+min(g//2, 31))//4)
            self.assertEqual(max(x, y, z) < 128, s <= f.limit(g), (g, s, x, y, z))

    def test_earliest_entrance_for_any_held_lean(self):
        # Even a fully clear prefix cannot save the delayed board at tick 33.
        for lean in range(-127, 128):
            seen = owner.span(owner.CASE, lean, (-1, 0, 0))
            self.assertIsNone(owner.intersect(seen, 0, 33, owner.CASE))
        for play in product((-1, 1), repeat=3):
            seen = owner.span(owner.CASE, 47, play)
            self.assertIsNotNone(owner.intersect(seen, 0, 60, owner.CASE))

    def test_independent_attacks_and_suppression_counts(self):
        counts = [0, 0, 0]
        for g, s in product(range(128), repeat=2):
            if g >= 87:
                x = min(s//2, 31)
                y = min((s-x)//2, (127-x)//4)
                exposed = g+x+y
                stage = 1
            else:
                # Split along x before two more southward visits.
                east = 28 if g >= 63 else 0
                arrivals = min(g//2, 31)
                west = g-east-arrivals
                for _ in range(2):
                    arrivals += west//2
                    west -= west//2
                exposed = s+arrivals+east//2+(east-east//2)//2
                stage = 2
            self.assertEqual(exposed < 128, s <= f.limit(g), (g, s))
            counts[0 if exposed < 128 else stage] += 1
        self.assertEqual(counts, [9099, 4086, 3199])
        hist = [0]*128
        for b, p in product(range(128), range(96)):
            hist[f.leak(b, p)] += 1
            if b:
                self.assertGreater(f.leak(b, p), 0)
        self.assertEqual(sum(sum(hist[:f.limit(g)+1]) for g in range(128)), 1_235_241)

    def test_all_minimal_controls(self):
        for a, b in ((0, 0), (127, 0), (0, 127), (82, 59), (107, 28), (119, 87), (127, 127)):
            observed = f.frontier(a, b)
            def ok(p, q):
                if min(p, q) < 0:
                    return False
                return f.leak(b, q) <= f.limit(f.leak(a, p))
            expected = tuple((p, q) for p, q in product(range(96), repeat=2)
                             if ok(p, q) and not ok(p-1, q) and not ok(p, q-1))
            self.assertEqual(observed, expected)
        self.assertEqual(f.frontier(82, 59), ((0, 2), (2, 0)))
        frontier = f.frontier(127, 127)
        self.assertEqual(len(frontier), 74)
        self.assertEqual(min((sum(pair), pair) for pair in frontier), (90, (30, 60)))

    def test_input_domains(self):
        for invalid in (-1, 128, True, 1.0):
            self.assertRaises(ValueError, f.limit, invalid)
            self.assertRaises(ValueError, f.frontier, 1, invalid)
        self.assertRaises(ValueError, f.leak, 1, 96)
        for key in ((65535, 0), (0, 1024), (7, -1), (7, True), 0):
            self.assertRaises(ValueError, f.upper_dose, {key: 1}, (), SURVEY)
        self.assertRaises(ValueError, f.upper_dose, {(7, 1): -128}, (), SURVEY)
        self.assertRaises(ValueError, f.upper_dose, {}, (), SURVEY*2)
        self.assertRaises(ValueError, f.upper_dose, {}, {f.Visit(7)}, SURVEY)
        for cap in (-1, 2.5, False):
            self.assertRaises(ValueError, f.upper_dose, {}, (), SURVEY, release_budget=cap)
        for event in (f.Visit(-1), f.Seam((7, 1), (7, 1), 12),
                      f.Seam((7, 1), (7, 2), -1), f.Injection((7, 0), -1), None):
            self.assertRaises(ValueError, f.upper_dose, {}, (event,), SURVEY)


def native(binary, *, exhaustive=False):
    """Run all switch points or every pair in bounded batches. Replay the switches."""
    pairs = iter(product(range(128), repeat=2) if exhaustive else boundaries())
    counts = [0, 0, 0]
    while True:
        batch = list(islice(pairs, 128))
        if not batch:
            break
        histories = frames(binary, ((f.opening(g, s), f.challenge(g)) for g, s in batch))
        for (g, s), planes in zip(batch, histories):
            limit = f.limit(g)
            stage = 1 if g >= 87 else 2
            accepted = s <= limit
            a = sum(planes[2][:3])
            b = sum(planes[3][32:35])
            if ((a if stage == 1 else b) < 128) != accepted or planes[4] != planes[3]:
                raise AssertionError((g, s, a, b))
            if stage == 2 and b != s+(3*g+min(g//2, 31))//4:
                raise AssertionError(("relay witness", g, s, b))
            counts[0 if accepted else stage] += 1
            if s in (limit, limit+1):
                logs, plan = owner.replay(worlds(planes, gear=LATE))
                readers = 14 if accepted else (0 if stage == 1 else owner.KIT)
                if plan["guaranteed"] != accepted or any(sum(log) != readers for log in logs):
                    raise AssertionError(("owner replay", g, s, logs, plan))
    expected = [9099, 4086, 3199] if exhaustive else [128, 41, 85]
    if counts != expected:
        raise AssertionError(("case count", counts))
    # Fixed weather can leave the relay clear where a lateral transfer defeats it.
    g, s = 82, 59
    _, south, _, calm = f.challenge(g)
    straight, split = frames(binary, [(f.opening(g, s), (south, south, south, calm)),
                                     (f.opening(g, s), f.challenge(g))])
    for trial, dose in ((straight, 127), (split, 128)):
        if sum(trial[3][32:35]) != dose or owner.replay(worlds(trial))[1]["guaranteed"] != (dose < 128):
            raise AssertionError(("lateral gust", dose))
    # Differential check with arbitrary signed openings and a new wind every visit.
    rng = random.Random(2648)
    tests = []
    for _ in range(32):
        plane = [0]*1024
        for j in range(14):
            x, y = rng.randrange(-4, 7), rng.randrange(-4, 5)
            plane[(y % 32)*32+x % 32] = rng.randint(-127, 127)
        winds = [[(rng.randint(-127, 127), rng.randint(-127, 127)) for _ in range(256)]
                 for _ in range(5)]
        tests.append((plane, winds))
    for history in frames(binary, tests):
        initial = {(7, i): v for i, v in enumerate(history[0]) if v}
        for t, plane in enumerate(history[1:], 1):
            for target in (SURVEY, RELAY):
                upper = f.upper_dose(initial, [f.Visit(7)]*t, target)
                if sum(max(0, plane[i]) for _, i in target) > upper:
                    raise AssertionError(("packet bound", t, target))
    return tuple(counts)


if __name__ == "__main__":
    if "--native" in sys.argv:
        import argparse
        parser = argparse.ArgumentParser(description=__doc__)
        parser.add_argument("--native", type=Path, required=True)
        parser.add_argument("--exhaustive", action="store_true")
        args = parser.parse_args()
        print("Safe, survey failure, relay failure", native(args.native, exhaustive=args.exhaustive))
    else:
        unittest.main()
