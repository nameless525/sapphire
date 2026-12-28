#!/usr/bin/env python3
"""Matched authoring costs. Run with python3 -ISB, outside the test timer.

These are same-revision controls. Use equality tests for correctness and CPU
medians for orientation only. Parsing the graph, building the input image,
JSON and launching the interpreter are outside each pair.
"""
from itertools import combinations, zip_longest
from pathlib import Path
from statistics import median
import sys
from time import process_time_ns

if __package__:
    from . import m7, m7_api, m7_locked as locked, m7_pressure as pressure
    from .test_m7_pressure import fixture
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import m7
    import m7_api
    import m7_locked as locked
    import m7_pressure as pressure
    from test_m7_pressure import fixture


def measure(label, control, candidate, repetitions=1, samples=9, warmup=2):
    # Callers check complete output equivalence before the timed sweeps.
    for _ in range(warmup):
        control()
        candidate()
    times = ([], [])
    for sample in range(samples):
        for i in (sample % 2, 1 - sample % 2):
            run = (control, candidate)[i]
            start = process_time_ns()
            for _ in range(repetitions):
                run()
            times[i].append((process_time_ns() - start) / (repetitions * 1e6))
    a, b = map(median, times)
    pct = (1 - b / max(a, 1e-9)) * 100 if a > 0 else 0.0
    print(f"{label}   {a:.4f} → {b:.4f} ms   {pct:.2f}% lower CPU time", flush=True)


def check_lookup():
    names = sorted({n for s in m7_api.list_starters() for n in s["members"]})

    def single():
        return [dict(query=q, results=list(m7_api.search(q))) for q in names]

    def batch():
        return m7_api.search_many(names)

    if single() != batch():
        raise ValueError("Luau results differ")
    measure(f"{len(names)} Luau lookups", single, batch)


def check_impact():
    packages, gates, scenarios, _, exits = m7.parse()
    edges, phase, *_ = m7.graph(packages, gates, scenarios)
    ids = [*phase, *m7.SLICES, *sorted(m7.M6_IDS), *sorted(m7.supporting_inputs())]
    args = edges, packages, scenarios, exits

    def single():
        return (m7.impact_report([name], *args) for name in ids)

    def batch():
        return m7.impact_reports(([name] for name in ids), *args)

    for i, (a, b) in enumerate(zip_longest(single(), batch())):
        if a != b:
            raise ValueError(f"impact result differs at position {i}")

    def sweep(rows):
        return sum(len(row["scenario_phases"]) for row in rows)

    measure(f"{len(ids)} independent impacts", lambda: sweep(single()), lambda: sweep(batch()), samples=5)


def enumerate_prices(tables):
    """All ten-row sequences with no cuts. Keep only the best tie per price."""
    result = {}

    def walk(left, lengths, cost):
        if not left:
            rank = len(lengths), tuple(-n for n in lengths)
            if cost not in result or rank < result[cost][0]:
                result[cost] = rank, lengths
            return
        for width in range(1, min(4, left) + 1):
            delta = tuple(t[width-1] for t in tables)
            if None not in delta:
                walk(left-width, lengths+(width,), tuple(a+b for a, b in zip(cost, delta)))

    walk(10, (), (0,)*len(tables))
    return result


def check_prices():
    passes = (((1, 1, 1, 1), (1, 1, None, 1)), ((1, 1, 1, 1), (1, 2, 2, 1)))

    def raw():
        return [enumerate_prices(tables) for tables in passes]

    def grouped():
        return [locked._choices(0, tables) for tables in passes]

    if raw() != grouped():
        raise ValueError("packet prices or tie order differ")
    measure("two passes, price selection only", raw, grouped, 12)


def check_calendar():
    image = fixture()
    costs = pressure._charges(image, None)
    offers = tuple(pressure.Offer(k, c, True) for k, c in costs.items())
    paths = (pressure.Path(7, 0, 2, 2, 5, 8), pressure.Path(7, 0, 2, 10, 5, 8))

    def raw():
        result = []
        for count in range(len(costs) + 1):
            for moved in combinations(sorted(costs), count):
                early = sum(c for k, c in costs.items() if k in moved)
                due = sum(c for k, c in costs.items() if k not in moved)
                if any(p.other + early > 48 for p in paths):
                    continue
                slices = (pressure.Slice(p.before, p.after+due, p.freeze == p.publication) for p in paths)
                bounds = pressure.window(48, 10, 10, slices)
                if bounds:
                    result.append((moved, bounds))
        return result

    def shared():
        return list(pressure.calendars(48, 10, 10, offers, paths, image=image, atlas=None))

    expected = raw()
    if len(expected) != 663 or expected != shared():
        raise ValueError("calendar witnesses differ")
    measure("4,096 subsets, 663 witnesses", raw, shared, 3)


if __name__ == "__main__":
    check_prices()
    check_calendar()
    check_lookup()
    check_impact()
