#!/usr/bin/env python3
"""Historical 8/24/4 comparison. Monday M6, two half-day slots per calendar day, no holidays or other waits.

The S qualification interval is omitted. Insert whole weeks before H to keep
the same weekdays. A fractional wait requires rebooking. Phase-local people
can rotate at the barriers. This sensitivity does not change the delivery plan.
"""
from collections import defaultdict
from graphlib import TopologicalSorter
from itertools import combinations
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / "tools"))
import m7_acceleration as model

WEEKEND = (5, 6)
SHIFT = {f"B{i:02}" for i in range(1, 14) if i != 3} | {"H01", "H02", "H03"}
CONTENT = "production"


def graph():
    """Expand audited assignments to events, one per half-day of lead work."""
    study = model.Study(model.LEGACY_CONTENT_DAYS)
    plan = study.solve(model.paired(model.LEGACY_PAIRS), custom=model.approved(study))
    if (plan["days"], plan["effort"], plan["content_days"]) != (232, 3381, 59):
        raise ValueError("Rebase on updated delivery assumptions")
    before, seats, queues, last = defaultdict(set), {}, defaultdict(list), {}
    for key, (lead, start, end, side, extra) in plan["jobs"].items():
        stage = model.stage(study.index.phase[key])
        head, _, one, two, _ = plan["splits"].get(key, (0,) * 5)
        last[key] = key, end - start - 1
        for tick in range(end - start):
            event = key, tick
            owners = [lead]
            if head <= tick < head + one:
                owners.append(side)
            if head <= tick < head + two:
                owners.append(extra)
            seats[event] = tuple(f"{stage}{i:02}" for i in owners)
            for seat in seats[event]:
                queues[seat].append((start + tick, event))
    # Preserve each seat's exact order, including the lead's own half-days.
    rolling = defaultdict(set)
    for queue in queues.values():
        seq = [e for _, e in sorted(queue)]
        for p, q in zip(seq, seq[1:]):
            before[q].add(p)
        # The 11th occupied half-day cannot precede the same half-day
        # next week. This is necessary even if the first tick is a PM.
        for p, q in zip(seq, seq[10:]):
            rolling[q].add(p)
    for key, parents in study.index._edges.items():
        before[key, 0].update(last[p] for p in parents)
    for a, b in ("AB", "BH"):
        for key in study.net[b].keys:
            before[key, 0].update(last[p] for p in study.net[a].keys)
    for key, join in model.m7.FINISH_JOINS.items():
        tail = last[key][1] + 1 - join["reserved_half_days"]
        before[key, tail].update(last[p] for p in join["requires"])
    receipt = model.m7.CAMPAIGN_RECEIPT
    signed = [last[p] for p in receipt["requires"]]
    for k in receipt["consumers"]:
        before[k, 0].update(signed)
    for t in range(2 * plan["content_days"]):
        seats[CONTENT, t] = (CONTENT,)
        before[CONTENT, t].update([(CONTENT, t - 1)] if t else signed)
    last[CONTENT] = CONTENT, t
    before["LC8", 0].add(last[CONTENT])
    order = list(TopologicalSorter(before).static_order())
    if set(order) != seats.keys():
        raise ValueError("Missing assignment")
    return order, before, rolling, seats, last, study.index.phase


def next_tick(t, off):
    while t // 2 % 7 in off:
        t += 1
    return t


def replay(network, shifted=False, relaxed_off=None):
    """Relax every engineer except B07 to get a bound, or verify a roster."""
    order, before, rolling, seats, last, phases = network
    times = {}
    weekend = 0
    for event in order:
        key, t = event
        owners = seats[event]
        at = max((times[p] + 1 for p in before[event]), default=0)
        if relaxed_off is not None:
            at = max(at, max((times[p] + 14 for p in rolling[event]), default=0))
            off = WEEKEND if key == CONTENT else relaxed_off if "B07" in owners else ()
        else:
            off, = {(0, 1) if shifted and seat in SHIFT else WEEKEND for seat in owners}
            if shifted and event == ("LC8", 0):
                # Hold the lead half a day so FD6 releases B09 for the
                # helper window without interrupting LC8.
                at += 1
        times[event] = next_tick(at, off)
        if relaxed_off is None:
            if t and times[event] != next_tick(times[key, t - 1] + 1, off):
                raise ValueError(f"Interrupted package {key}")
            if times[event] // 2 % 7 >= 5:
                weekend += len(owners)
    if relaxed_off is not None:
        return (max(times.values()) + 1) / 2
    ends = {k: (times[v] + 1) / 2 for k, v in last.items()}
    return dict(engineering_elapsed_days=max(ends.values()), weekend_person_days=weekend / 2,
                cumulative_days={p: max(ends[k] for k, phase in phases.items()
                                        if model.PHASE[phase] <= model.PHASE[p])
                                 for p in "AFLPQRSH"})


def report():
    network = graph()
    lower = {f"{i},{j}": replay(network, relaxed_off=(i, j))
             for i, j in combinations(range(7), 2)}
    return dict(weekdays=replay(network), staggered=replay(network, shifted=True),
                wed_sun=sorted(SHIFT), fixed_week_lower_bound_days=min(lower.values()),
                lower_by_B07_days_off_Monday_zero=lower)


if __name__ == "__main__":
    print(json.dumps(report(), indent=2))
