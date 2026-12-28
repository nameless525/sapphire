"""D44. The last chair under the willows. Optional --native PATH compares a trusted build."""
import argparse
from collections import Counter
from dataclasses import replace
from itertools import product
from pathlib import Path
from random import Random
import subprocess
import sys
import unittest

if __package__:
    from .bells import visit as v
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    from bells import visit as v


NATIVE = None
ALL = (0, 2)
FORK = ((0, 1), (1, 2))
RAMP = ((1, 1), (2, 2))
STREET = v.Garden()
FULL = ("stars", "sail", "sail")


def fits(seats, picks):
    """Assign with hindsight, without deadlines, cuts or a greedy rule."""
    if not picks:
        return True
    if picks[0] is None:
        return fits(seats, picks[1:])
    i, j = picks[0]
    for t in range(i, j + 1):
        if seats[t] and fits(seats[:t] + (seats[t]-1,) + seats[t+1:], picks[1:]):
            return True
    return False


def tiny():
    slots = ((0, 0), (0, 1), (1, 1))
    menus = [tuple(t for t, bit in zip(slots, mask) if bit) for mask in product(range(2), repeat=3)]
    yield from product(product(range(3), repeat=2), product(menus, repeat=2))


class Willows(unittest.TestCase):
    def test_routes_and_spends(self):
        self.assertEqual(STREET.windows, ((ALL, ALL), FORK, FORK))
        you, rue, otis = STREET.offers
        self.assertEqual(you, (("stars", 52, ALL, 0, True), ("tile", 51, ALL, 0, False)))
        self.assertEqual(rue, (("sail", 53, (0, 1), 2, False), ("boat", 59, (1, 2), 0, False)))
        self.assertEqual(otis, rue)
        slope = replace(STREET, ramps=(True, False))
        self.assertEqual(slope.offers[1], (("sail", 59, (1, 1), 2, False), ("boat", 65, (2, 2), 0, False)))
        self.assertEqual(slope.offers[2], rue)
        for paths, fork in ((v.day.PATHS, 7), (v.day.PATHS + (v.day.STAIR,), 4)):
            self.assertEqual(v.day.distance(paths, "square", "east"), fork)
            for goal in ("loft", "dock"):
                self.assertEqual(v.day.distance(paths, "square", goal), fork + v.day.distance(paths, "east", goal))

    def test_pairs_and_triples(self):
        for left, right in product((None, *FORK), repeat=2):
            self.assertTrue(fits(STREET.seats, (ALL, left, right)))
            self.assertTrue(fits(STREET.seats, (left, right)))
            for b in range(3):
                self.assertTrue(fits(STREET.seats, ((b, b), left)))
        self.assertEqual(v.solve(STREET.seats, (FORK,)).safe, "111")
        for b in range(3):
            forced = FORK[1] if b == 2 else FORK[0]
            self.assertFalse(fits(STREET.seats, ((b, b), forced, forced)))
        self.assertEqual(STREET.tickets(), "")
        for book in v.BELLS:
            with self.assertRaisesRegex(ValueError, "advance"):
                STREET.play(("tile", "pass", "pass"), book=book)
        # The neighbors can ask for different things and pass independently.
        for picks in product(*(row + ("pass",) for row in v.TRIPS)):
            run = STREET.play(picks)
            self.assertEqual(tuple(t.name if t else "pass" for t, _ in run), picks)
            starts = [s for t, s in run if t]
            self.assertEqual(len(starts), len(set(starts)))
            for t, s in run:
                self.assertTrue((not t and s is None) or (t.window[0] <= s <= t.window[1]))

    def test_advance_edits_and_withdrawal(self):
        for index, expected in enumerate(("E", "EML", "L")):
            chairs = tuple(1 + int(index == i) for i in range(3))
            g = replace(STREET, seats=chairs)
            self.assertEqual(g.tickets(), expected)
            for book in expected:
                for a, b in product(("sail", "boat", "pass"), repeat=2):
                    self.assertEqual(g.play(("tile", a, b), book=book)[0][1], v.BELLS.index(book))
        g = replace(STREET, seats=(1, 2, 1))
        left = g.play(("tile", "boat", "sail"), book="E", withdraw=("You", "Rue"))
        self.assertEqual(tuple(t for _, t in left), (None, None, 0))
        self.assertFalse(left[0][0].ochre)
        self.assertEqual(left[1][0].coins, 0)
        self.assertEqual(STREET.play(("pass",) * 3), ((None, None),) * 3)

    def test_every_crossing_and_exact_edits(self):
        self.assertEqual(v.Garden(264).tickets(), "E")
        self.assertEqual(v.Garden(265).tickets(), "")
        self.assertEqual(v.Garden(265).offers, v.Garden(768).offers)
        counts, kept = Counter(), Counter()
        for i, row in enumerate(v.day.supply()):
            g = v.Garden(i)
            missed = row.stop[0] > 1752
            counts[g.tickets()] += 1
            self.assertEqual(g.tickets(), "" if missed else "E")
            self.assertEqual(v.solve(g.seats, g.windows).extra, (0, 0, 0))
            self.assertEqual(replace(g, grace=84).tickets(), "E")
            self.assertEqual(replace(g, wash=75).tickets(), "E")
            shifted = replace(g, early=59).tickets()
            kept[shifted] += 1
            self.assertIn("L" if missed else "E", shifted)
        self.assertEqual(counts, {"": 588, "E": 266})
        self.assertEqual(kept, {"L": 588, "EM": 84, "EML": 182})
        for edit in (dict(grace=83), dict(early=58), dict(wash=74)):
            self.assertFalse(replace(STREET, **edit).tickets())

    def test_lamp_before_both_choices(self):
        for grace in range(84):
            expected = (1212, 1213 + grace)
            self.assertEqual(v.lamp(grace), {("E", "L"): expected, ("M", "L"): expected})
        self.assertEqual(v.lamp(84)["E", "E"], (0, 2401))
        self.assertEqual([v.day.supply()[i].light() for i in (180, 181)], [False, False])
        self.assertEqual([v.Garden(i, early=59).tickets() for i in (180, 181)], ["L", "EM"])
        # No late awl if you paint. A seat at L would rule out stars.
        g = v.Garden(181, early=59)
        self.assertEqual((g.tickets("tile"), g.tickets("stars")), ("EML", "EM"))
        self.assertRaises(ValueError, g.play, FULL, book="L")
        self.assertRaises(ValueError, g.play, ("tile", "pass", "pass"), book="L")

    def test_ramp_profiles_and_two_independent_deficits(self):
        for i, row in enumerate(v.day.supply()):
            g = v.Garden(i, ramps=(True, True))
            expected = (0, int(row.stop[0] > 1752), 1)
            self.assertEqual(v.solve(g.seats, g.windows).extra, expected)
            self.assertFalse(g.tickets())
            self.assertIn("E", replace(g, seats=tuple(x+1 for x in expected)).tickets())
            mixed = replace(g, ramps=(False, True))
            self.assertEqual(v.solve(mixed.seats, mixed.windows).extra, (0, 0, 0))
        late = replace(STREET, ramps=(True, True))
        self.assertEqual(late.play(("pass",) * 3), ((None, None),) * 3)
        self.assertRaises(ValueError, late.play, FULL)
        self.assertEqual(late.windows[1:], (RAMP, RAMP))
        answer = v.solve(late.seats, late.windows)
        self.assertEqual(answer.peak, (1, 1, 1, 2, 1))
        self.assertEqual(answer.proof, ((1, 1, 1), (2, 2, 1)))
        four = replace(late, early=59, seats=(1, 1, 2))
        self.assertEqual(v.solve(four.seats, four.windows).extra, (0, 0, 0))
        self.assertFalse(four.tickets())
        self.assertEqual(replace(four, seats=(1, 1, 3)).tickets(), "L")

    def test_invalid_visit(self):
        for change in (dict(request=True), dict(request=-1), dict(request=854), dict(grace=649),
                       dict(early=60), dict(wash=69), dict(ramps=(1, 1)), dict(seats=(1, 1))):
            self.assertRaises(ValueError, replace, STREET, **change)
        for choices in (("tile", "boat"), ("tile", "tile", "boat"), (None, "boat", "pass"), list(FULL)):
            self.assertRaises(ValueError, STREET.play, choices)
        for people in (("Rue", "Rue"), ("Dad",), ["You"]):
            self.assertRaises(ValueError, STREET.play, FULL, withdraw=people)
        for value in (True, "", "EM", "L"):
            self.assertRaises(ValueError, v.Garden(264).play, FULL, book=value)
        self.assertRaises(ValueError, v.Garden(264).play, ("pass", "boat", "boat"), book="E")


def corpus():
    yield from tiny()
    for i, e, ramps in product((0, 264, 265, 769), (55, 59), product((False, True), repeat=2)):
        g = v.Garden(i, early=e, ramps=ramps)
        yield g.seats, g.windows
        yield g.seats, g.windows[1:]
    yield (2**32 - 1,) * 3, ()
    yield (1, 0, 0), (FORK,)
    yield (0,) * 64, (tuple((i, i) for i in range(64)),)
    rng = Random(7)
    for b in range(1, 17):
        slots = [(i, j) for j in range(b) for i in range(j + 1)]
        for _ in range(8):
            yield (tuple(rng.randrange(3) for _ in range(b)),
                   tuple(tuple(rng.choices(slots, k=rng.randrange(7))) for _ in range(rng.randrange(13))))


def encode(values):
    return (" ".join(map(str, values)) + "\n").encode("ascii")


def batch(cases, effects):
    payload = bytearray(encode(("m7-bells", 1, len(cases))))
    expected = bytearray()
    for seats, menus in cases:
        rows = [(i, a, b) for i, menu in enumerate(menus) for a, b in menu]
        payload.extend(encode((len(seats), len(menus), len(rows))))
        payload.extend(encode(seats))
        for row in reversed(rows):
            payload.extend(encode(row))
        p, x, proof, safe = v.solve(seats, menus)
        report = [*p, sum(x), *x, len(proof), *(i for w in proof for i in w), safe]
        if effects:
            for b in range(len(seats)):
                # Re-solve from scratch with ample new seats or a forced new resident.
                plenty = seats[:b] + (2**32 - 1,) + seats[b+1:]
                fixed = menus + (((b, b),),)
                report.extend((sum(x) - sum(v.solve(plenty, menus).extra), sum(v.solve(seats, fixed).extra)))
        expected.extend(encode(report))
    return bytes(payload), bytes(expected)


class Bells(unittest.TestCase):
    def test_literal_small_calendars(self):
        for seats, menus in tiny():
            plans = list(product(*(menu + (None,) for menu in menus)))
            report = v.solve(seats, menus)
            possible = []
            for extra in product(range(3), repeat=2):
                cap = tuple(a + b for a, b in zip(seats, extra))
                if all(fits(cap, p) for p in plans):
                    possible.append((sum(extra), extra, cap))
            cost, edit, repaired = min(possible)
            self.assertEqual(report.extra, edit)
            self.assertEqual(sum(d for _, _, d in report.proof), cost)
            for t in range(2):
                safe = all(fits(repaired, p + ((t, t),)) for p in plans)
                self.assertEqual(report.safe[t] == "1", safe)
            for p in plans:
                if not fits(seats, p):
                    self.assertRaises(ValueError, v.serve, seats, p)
                else:
                    v.serve(seats, p)
                assigned = v.serve(repaired, p)
                for b, c in enumerate(repaired):
                    self.assertLessEqual(assigned.count(b), c)
                for election, t in zip(p, assigned):
                    self.assertTrue(t is None if election is None else election[0] <= t <= election[1])

    def test_resident_count_and_fixed_repair(self):
        self.assertEqual(v.solve((1, 0, 0), (FORK,)), ((1, 1, 2, 1, 0), (0, 0, 1), ((1, 2, 1),), "000"))
        self.assertEqual(v.solve((1, 1, 0), (FORK,)).safe, "100")
        self.assertEqual(v.solve((1, 1, 1), (FORK,)), v.solve((1, 1, 1), (FORK * 4, ())))
        # The first call at E cannot hear whether a second resident will request ML.
        self.assertEqual(v.serve((1, 1, 1), (ALL, None))[0], 0)
        self.assertEqual(v.serve((1, 1, 1), (ALL, (1, 2)))[0], 0)

    def test_invalid_board(self):
        for seats in ((), (1,) * 65, (True,), (-1,), (2**32,), [1]):
            self.assertRaises(ValueError, v.solve, seats, ())
        for menu in (((1, 0),), ((0, 2),), ((0, 1.0),), ((False, 1),), (None,), (0, 1), [(0, 0)],
                     ((0, 0),) * 1025):
            self.assertRaises(ValueError, v.solve, (1, 1), (menu,))
        self.assertRaises(ValueError, v.solve, (1,), ((),) * 257)
        self.assertRaises(ValueError, v.serve, (1,), ((0, 1),))

    def test_bells_readback(self):
        cases = list(corpus())
        self.assertEqual(len(cases), 771)
        for mode in ("--cases", "--effects"):
            # The expensive sensitivity reference re-solves twice for each bell.
            group = cases if mode == "--cases" else [case for case in cases if len(case[0]) <= 6]
            data, expected = batch(group, mode == "--effects")
            self.assertEqual(len(expected.splitlines()), 771 if mode == "--cases" else 690)
            if NATIVE:
                actual = subprocess.check_output([NATIVE, mode], input=data, timeout=20)
                self.assertEqual(expected, actual)
        if NATIVE:
            good = b"m7-bells 1 2\n1 0 0\n1\n"
            for bad in (b"", b"m7-bells 1 65537", good + b"0 0 0", good + b"1 0 0\n-1",
                        good + b"1 0 0\n4294967296", good + b"1 1 1\n0\n1 0 0",
                        good + b"2 1 1\n1 1\n0 1 0", good + b"1 1 1\n1\n0 0 1", data + b"\n"):
                result = subprocess.run([NATIVE, "--cases"], input=bad, capture_output=True, timeout=10)
                self.assertEqual((result.returncode, result.stdout), (2, b""))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(add_help=False)
    parser.add_argument("--native", type=Path)
    options, rest = parser.parse_known_args()
    if options.native:
        NATIVE = str(options.native.resolve(strict=True))
    unittest.main(argv=[sys.argv[0], *rest])
