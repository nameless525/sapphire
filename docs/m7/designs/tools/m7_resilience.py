#!/usr/bin/env python3
"""Deterministic M7 sensitivity report. No shipping admission or clock claims.

Rebuild each row from the original physical campaign. Model a new allocation
from the start, or overlap with specifically retained prior owners. None of
these arithmetic trials establishes the validity of a real command trace.
"""
import argparse
from functools import lru_cache
import json
from pathlib import Path
import sys
from typing import NamedTuple

if __package__:
    from . import m7_headroom as h, test_m7_topology_pool as topology
    from . import test_m7_vertex_pool as vertex, test_m7_window_queue as window
    from . import test_m7_thermal_fixed as fixed, test_m7_thermal_keys as keys
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_headroom as h
    import test_m7_topology_pool as topology
    import test_m7_vertex_pool as vertex
    import test_m7_window_queue as window
    import test_m7_thermal_fixed as fixed
    import test_m7_thermal_keys as keys


ml, locked = h.ml, h.locked
PRIVATE = (80, 80, 80)
SURFACE = (80, 80, 1)
# Keep a separate 1 MiB incremental allowance even in the fully drained case.
# It includes the earlier three ORD1 and staging pages. Reprice any excess.
JOINT = ml.MIB
STRESS = 2 * (ml._charges().increases[2] + ml.pages(15_578_240)*ml.PAGE)
SPLIT = (80, 80, 5)
SLOTS = h.geo.SLOTS
TAIL = h.geo.SLOT - 3*vertex.IMAGE - h.geo.WIDE


class Route(NamedTuple):
    # Ordered extended scratch plus 80 narrow lists for every route. "grid"
    # requires exactly one independently reconstructed topology. Integers
    # instead give the number of exact immutable narrow index classes.
    topology_classes: object = 80
    streams: tuple = PRIVATE
    queue: str = "original"
    thermal: str = "base"
    wide: int = 0
    pins: int = 0
    prior_lists: int = 0
    prior_streams: int = 0


@lru_cache(maxsize=1)
def witness():
    """One signed-size workload, no credit for repeated groups or subranges."""
    raw = bytes(range(256)) * (window.GROUP // 256)
    _, packet = window.fixture(raw)
    groups = (packet,) * window.GROUPS
    return groups, window.schedule(groups), window.Service()


@lru_cache(maxsize=1)
def fixed_increment():
    # Apply the worst three-set surcharge to *every* fixed row. A smaller
    # actual overlap is no reason to omit controls in this sensitivity.
    base = max(r.peak for r in ml.placements() if r.tier_ok and r.geometry_ok)
    return fixed.pressure() - base


@lru_cache(maxsize=64)
def _placements_cached(plan, pressure, extra):
    rows = h._ml_placements(pressure, extra) if (type(pressure) is int and type(extra) is int and pressure >= 0 and extra >= 0) else ml.placements(pressure=pressure, extra=extra)
    if plan.queue != "original":
        window.qualify(*witness())
    if plan.topology_classes == "grid":
        change = topology.grid_delta(retired=plan.prior_lists)
    else:
        change = topology.peak_delta(unique=plan.topology_classes, retired=plan.prior_lists)
    change += vertex.delta(unique=plan.streams, retired=plan.prior_streams)
    if plan.thermal == "stress":
        change += STRESS
    elif plan.thermal == "fixed":
        change += fixed_increment()
    lists = h.Lists(80, plan.wide, plan.pins)
    result = []
    for row in rows:
        q = h.assess(row, trace=h.ordered(row, extended=True), extended=True,
                     lists=lists, extra=extra)
        delta = change
        if row.queue in ("full", "both"):
            if plan.queue == "window":
                delta -= window.SAVING
            elif plan.queue == "overlap":
                delta += window.WINDOW
        result.append(q._replace(peak=q.peak + delta))
    return tuple(result)


def placements(plan, *, pressure=ml.GUARD, extra=0):
    """Generate new quotes once. 'overlap' holds both original and window."""
    if (type(plan) is not Route or len(plan) != len(Route._fields)
            or type(plan.queue) is not str or plan.queue not in ("original", "window", "overlap")
            or type(plan.thermal) is not str or plan.thermal not in ("base", "stress", "fixed")
            or type(plan.topology_classes) not in (str, int)):
        raise ValueError("unknown physical plan")
    if (type(pressure) is int and type(extra) is int and pressure >= 0 and extra >= 0
            and type(plan.streams) is tuple and type(plan.wide) is int and type(plan.pins) is int
            and type(plan.prior_lists) is int and type(plan.prior_streams) is int):
        return _placements_cached(plan, pressure, extra)
    rows = ml.placements(pressure=pressure, extra=extra)
    if plan.queue != "original":
        window.qualify(*witness())
    if plan.topology_classes == "grid":
        change = topology.grid_delta(retired=plan.prior_lists)
    else:
        change = topology.peak_delta(unique=plan.topology_classes, retired=plan.prior_lists)
    change += vertex.delta(unique=plan.streams, retired=plan.prior_streams)
    if plan.thermal == "stress":
        change += STRESS
    elif plan.thermal == "fixed":
        change += fixed_increment()
    lists = h.Lists(80, plan.wide, plan.pins)
    result = []
    for row in rows:
        q = h.assess(row, trace=h.ordered(row, extended=True), extended=True,
                     lists=lists, extra=extra)
        delta = change
        if row.queue in ("full", "both"):
            if plan.queue == "window":
                delta -= window.SAVING
            elif plan.queue == "overlap":
                delta += window.WINDOW
        result.append(q._replace(peak=q.peak + delta))
    return tuple(result)


def summary(rows):
    eligible = [r for r in rows if r.tier_ok and r.geometry_ok]
    worst = max(eligible, key=lambda r: r.peak)
    return dict(controls=len(rows), eligible=len(eligible), fit=sum(r.fits for r in rows),
                comfortable=sum(r.comfortable for r in rows), peak=worst.peak,
                margin=worst.margin, comfort_margin=worst.comfort_margin,
                effective_comfort_margin=min(worst.margin, worst.comfort_margin))


def limits(peak, pressure, unit, maximum):
    """Vary one dimension only. None means even the starting quote fails."""
    def count(limit):
        return None if peak > limit else min(maximum, (limit-peak)//unit)
    hard = min(pressure, ml.GUARD, ml.HARD)
    return dict(admitted=count(hard), comfortable=count(min(hard, ml.COMFORT)))


def _bounds(block, lag):
    if (type(block) is not int or not 1 <= block <= SLOTS
            or type(lag) is not int or not 0 <= lag < SLOTS):
        raise ValueError("invalid loading order")


def stages(count, block, lag):
    """Minimum peak over count consecutive batches of 1..block slots.

    Only use with independently guaranteed capacity per batch, and terminal
    receipts by the given lag regardless of the chosen lengths. For a
    candidate byte bound propagate necessary lower bounds on each prefix.
    A larger destination may require an earlier larger RELEASED prefix.
    Each revision is mandatory in every solution. A closed vector witnesses
    feasibility itself. All counts are bounded monotone integers.
    """
    _bounds(block, lag)
    if type(count) is not int or not 1 <= count <= SLOTS or count*block < SLOTS:
        raise ValueError("incomplete slot budget")

    def attempt(bound):
        done = list(range(count)) + [SLOTS]
        while True:
            previous = tuple(done)
            for j in range(count, 0, -1):
                # At cut j, full old allocations coexist with every new
                # slab through j. Round down to complete affordable slots.
                source = max(0, j-1-lag)
                left = bound - j*vertex.IMAGE - done[j]*(2*vertex.IMAGE+TAIL)
                done[source] = max(done[source], SLOTS - left//h.geo.SLOT)
                done[j-1] = max(done[j-1], done[j]-block)
            if done[0] != 0:
                return None
            for j in range(1, count+1):
                done[j] = max(done[j], done[j-1]+1)
            if done[-1] > SLOTS:
                return None
            if tuple(done) == previous:
                return tuple(b-a for a, b in zip(done, done[1:]))

    lo, hi = 0, 2*SLOTS*h.geo.SLOT
    while lo < hi:
        mid = (lo + hi)//2
        if attempt(mid) is None:
            lo = mid + 1
        else:
            hi = mid
    return attempt(lo)


def migration(*, block=16, lag=2, pressure=ml.GUARD, extra=0, queue="window", batches=None):
    """Price indivisible destinations and old *whole* slots at every cut.

    All three old vertex planes, wide list and tail stay live until release.
    Allocate one G2 slab per block, with one shared surface per slab, plus
    fresh tails. The exact same immutable grid serves all blocks. Two extra
    source pairs, all directory space, the common index image and the full
    streaming and rendering workload are charged even on the first block.
    Lag counts earlier blocks whose old slots remain at the next allocation.
    These are bounds on externally proved retirements, never inserted waits.
    """
    _bounds(block, lag)
    if batches is None:
        batches = tuple(min(block, SLOTS-i) for i in range(0, SLOTS, block))
    if (type(batches) is not tuple or not 1 <= len(batches) <= SLOTS
            or any(type(n) is not int or not 1 <= n <= block for n in batches)
            or sum(batches) != SLOTS):
        raise ValueError("invalid immutable partition")
    # Use the final single-slab quote with all controls except geometry
    # replaced below. This discount is reversed exactly, before any test.
    plan = Route("grid", SURFACE, queue, "fixed", pins=2)
    rows = placements(plan, pressure=pressure, extra=extra)
    final_payload = (2*SLOTS+1)*vertex.IMAGE + SLOTS*TAIL
    points = []
    done = [0]
    for i, size in enumerate(batches):
        built = done[-1] + size
        released = done[max(0, i-lag)]
        done.append(built)
        # Allocation high water precedes the receipt for its own block.
        delta = ((SLOTS-released)*h.geo.SLOT + (2*built+i+1)*vertex.IMAGE
                 + built*TAIL - final_payload)
        points.append((built, released, delta))
    largest = max(p[2] for p in points)
    peak = tuple(r._replace(peak=r.peak+largest) for r in rows)
    return dict(summary(peak), batches=batches, cuts=points)


def workload():
    cells = tuple(locked.Horizon(t+c, t, c, c) for t in ("ML", "MH") for c in ("A", "B"))
    rows = tuple(locked.Path(c.target, locked.Tariff((1,)*4, (1,)*4), 1, 0, 1, 0,
                             136 if c.tag == "A" else 34) for c in cells)
    args = h.incident.IMAGE, h.incident.READER
    frozen = locked.common(*args, "MC", tuple(c.target for c in cells), rows)
    observed = locked.observed(*args, "MC", cells, rows, selector=1)
    if frozen is not None or observed is None:
        raise ValueError("incorrect horizon control")
    return dict(frozen_mc=False, prepare=observed.prepare, loads=dict(observed.loads),
                fold={tag: tail.fold for tag, tail in observed.tails.items()})


def report(*, pressure=ml.GUARD, extra=0):
    common = Route(1, PRIVATE, "window")
    active = Route("grid", SURFACE, "window", "fixed")
    split = active._replace(streams=SPLIT)
    # No unpriced second release. The migration bound keeps ALL old wide
    # and surface images, every source pair and every new destination. Any
    # prefix consisting solely of these owners is a subset of that union.
    cases = {
        "extended": Route(),
        "window_only": Route(queue="window"),
        "pooled": common,
        "pooled_late": common._replace(wide=1, pins=1),
        "stress": common._replace(thermal="stress", wide=80, pins=2),
        "fixed_private_surface": active._replace(streams=PRIVATE),
        "fixed": active,
        "fixed_late": active._replace(wide=1, pins=1),
        "split": split,
        "split_late": split._replace(wide=1, pins=1),
        "six_late": split._replace(streams=(80, 80, 6), wide=1, pins=1),
    }
    # Validate untrusted bytes BEFORE adding the fixed joint work allowance.
    original = ml.placements(pressure=pressure, extra=extra)
    result = {name: summary(placements(plan, pressure=pressure, extra=extra + JOINT))
              for name, plan in cases.items()}
    for name, block, lag, queue in (("one_allocation", 80, 0, "window"),
                                    ("split_migration", 16, 2, "window"),
                                    ("split_delayed", 16, 3, "window"),
                                    ("split_hot", 16, 2, "overlap")):
        result[name] = migration(block=block, lag=lag, queue=queue, pressure=pressure,
                                 extra=extra + JOINT)
    for name, count, lag in (("staged", 5, 2), ("staged_delayed", 5, 3), ("six", 6, 3)):
        result[name] = migration(block=24, lag=lag, batches=stages(count, 24, lag),
                                 pressure=pressure, extra=extra+JOINT)
    peak = result["fixed_late"]["peak"]
    smaa1_compact = set(fixed.programs(1, compact=True).values())
    main4_compact = fixed.programs(4, compact=True)
    main4_compact_vals = set(main4_compact.values())
    return dict(extra=extra, pressure=pressure, joint_added=JOINT,
                original_without_joint=summary(original), joint=result,
                fixed_late_additional_surface_classes=limits(peak, pressure, vertex.IMAGE, 79),
                fixed_late_additional_wide=limits(peak, pressure, h.geo.WIDE, 79),
                work=workload(), keys=dict(switch_control=keys.census(published=True, shared=False),
                    switch_partial=keys.census(), fixed=len(set(fixed.programs().values())),
                    compact=fixed.audit(main4_compact, 4, compact=True),
                    paired_trial=len(set(fixed.paired_programs().values())),
                    separate_smaa=len(set(fixed.programs(1).values())),
                    compact_smaa=len(smaa1_compact),
                    compact_union=len(smaa1_compact | main4_compact_vals)))


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pressure", type=int, default=ml.GUARD)
    parser.add_argument("--extra", type=int, default=0)
    options = parser.parse_args()
    if min(options.extra, options.pressure) < 0:
        parser.error("byte counts must be nonnegative")
    print(json.dumps(report(**vars(options)), indent=2, sort_keys=True))
