"""Optional Python/Rust cross-check. The caller supplies a trusted binary."""
from dataclasses import replace
from fractions import Fraction
from itertools import product
from random import Random
import subprocess
from unittest import TestCase
from unittest.mock import patch

from . import owner, reference
from .test_blackout import blackout_cases


def duration(view):
    if view is None:
        return Fraction(0), True
    a, b, left, right = view
    return b - a, not (left and right)


def decoded(row):
    if row == "NONE":
        return None
    x, y, closed, a, b, other = map(int, row.split())
    if closed not in (0, 1) or other not in (0, 1) or y <= 0 or b <= 0:
        raise ValueError("malformed physical span")
    return Fraction(x, y), Fraction(a, b), bool(closed), bool(other)


def verify(exe):
    check = TestCase()

    def invoke(mode, rows):
        inputs = list(rows)
        task = subprocess.run([str(exe), mode], text=True, capture_output=True, timeout=60,
                              input="\n".join(inputs)+"\n", check=True)
        check.assertFalse(task.stderr)
        answers = task.stdout.splitlines()
        check.assertEqual(len(answers), len(inputs))
        return answers

    def physical(queries):
        requests = []
        for scene, q, gear in queries:
            play = tuple(int(g*1000) for g in gear)
            check.assertEqual(gear, tuple(Fraction(g, 1000) for g in play))
            requests.append(f"{scene.line()} {q} " + " ".join(map(str, play)))
        answers = list(map(decoded, invoke("--actual", requests)))
        for query, view in zip(queries, answers):
            check.assertEqual(view, reference.span(*query), query)
        return answers

    cases = list(blackout_cases())
    blocked = [s.line() + " " + " ".join(str(x) for x in
               (len(dark), *(v for edge in dark for v in edge))) for s, dark, _ in cases]
    for case, out in zip(cases, invoke("--blackout", blocked)):
        check.assertEqual(out, " ".join(str(q) for band in case[2] for q in band) or "NONE", case)

    # Keep exhaustive Python corner enumeration modest. The native runner
    # also compares every control independently on 4,096 other inputs.
    base = reference.CASE
    rooms = [base, base._replace(right=92), base._replace(right=93),
             base._replace(slits=()), owner.local(owner.RELAY, -400),
             owner.local(owner.RELAY, 400)]
    rooms += list(dict.fromkeys(s for s, _, _ in cases if len(s.slits) <= 2))
    for scene, row in zip(rooms, invoke("--batch", (s.line() for s in rooms))):
        check.assertEqual(row, reference.line(scene), scene)

    rng = Random(8421)
    pairs = [(s, q) for s in rooms for q in (-127, -63, -1, 0, 30, 31, 47, 62, 63, 127)]
    pairs += [(s, rng.randint(-127, 127)) for s, _, _ in cases]
    physical([(s, q, tuple(Fraction(rng.randint(-1000,1000), 1000)
                           for _ in range(1+len(s.slits)))) for s, q in pairs])
    for (s, q), row in zip(pairs, invoke("--limit", (f"{s.line()} {q}" for s, q in pairs))):
        n, d, strict, i, j, *witness = map(int, row.split())
        check.assertTrue(0 <= j <= i <= 2*len(s.slits))
        check.assertTrue(set(witness) <= {-1, 0, 1} and d > 0 and strict in (0, 1))
        actual = Fraction(n, d), bool(strict)
        check.assertEqual(actual, duration(reference.span(s, q, witness)))
        values = [duration(reference.span(s, q, g))
                  for g in product((-1, 1), repeat=len(s.slits)+1)]
        check.assertEqual(actual, min(values, key=lambda x: (x[0], not x[1])))

    # Exercise exactly the exposures consumed by the route. Capture requests
    # in order, then replay all private logs and route results using Rust.
    tides = (owner.rescue.WEST, owner.rescue.EAST)
    traces = [tuple(owner.opening(w, **params) for w in tides) for params in (
        {}, dict(lean=0), dict(lean=0, gear=(0,-1000,1000)), dict(lean=31,gear=(0,1000,-1000)),
        dict(lean=127,rails=92,gear=(0,1000,-1000)), dict(lean=127,rails=93,gear=(0,1000,-1000)),
    )]
    for tick in (21, 31):
        interrupted = []
        for sign, relay in traces[0]:
            run = sign.runs[0]
            phases = replace(run, end=tick), replace(run, end=tick+1, lamp_q16=0), run
            interrupted.append((replace(sign,runs=phases),relay))
        traces.append(tuple(interrupted))
    queries = []

    def record(*query):
        queries.append(query)
        return reference.span(*query)

    with patch.object(owner, "span", record):
        expected = [owner.replay(t) for t in traces]
    answers = iter(zip(queries, physical(queries)))

    def consume(*query):
        prior, result = next(answers)
        check.assertEqual(prior, query)
        return result

    with patch.object(owner, "span", consume):
        check.assertEqual(expected, [owner.replay(t) for t in traces])
    check.assertIsNone(next(answers, None))
    print(f"D42 matched {len(rooms)} pose bands, {len(pairs)} exposures and adversaries, "
          f"{len(cases)} interruption profiles and {len(traces)} two-tide replays.")
