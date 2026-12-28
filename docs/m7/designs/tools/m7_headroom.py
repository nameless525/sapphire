#!/usr/bin/env python3
"""Reproduce the constrained M7 capacity trials from the checked-in fixtures.

All costs refer to the signed fixture shapes, never a device verdict. A new
allocation plan must be fixed before creation. Nothing here removes an
existing lease, reschedules an obligation or authorizes a different tariff.
"""
import argparse
from bisect import bisect_left
from functools import lru_cache
from heapq import heappop, heappush
from itertools import islice
import json
from pathlib import Path
import sys
from typing import NamedTuple

if __package__:
    from . import m7_locked as locked, m7_metal as metal
    from . import test_m7_campaign_peak as ml, test_m7_geometry_capacity as geo
    from . import test_m7_locked_recovery as incident, test_m7_life_limits as service
    from . import test_m7_locked_undo as undo
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_locked as locked
    import m7_metal as metal
    import test_m7_campaign_peak as ml
    import test_m7_geometry_capacity as geo
    import test_m7_locked_recovery as incident
    import test_m7_life_limits as service
    import test_m7_locked_undo as undo


# Physical texture objects, not heap offsets. Each key selects one immutable
# descriptor from the checked single-device survey. A changed descriptor is
# outside this experiment. No sharing of main resolves or histories. The
# extended trial needs an explicit lifetime for every consumer of every mip.
PAIR = ("ml_rgba16_msaa", "ml_depth_msaa")
DEPTH = ("ml_depth", "ml_portal_depth")
TARGETS = PAIR + DEPTH
BLOOM_RETURN = "bloom_rgba16_return"  # both targets as one lifetime, not in the survey
AUX = ("ml_p03", "bloom_rgba16_chain", BLOOM_RETURN, "ml_near", "ml_trans", "ml_soft_depth")


class Use(NamedTuple):
    target: str
    generation: int
    device_epoch: int
    queue: int
    first: int
    last: int
    fresh: bool
    private: bool


@lru_cache(maxsize=1)
def _base_peaks():
    return {r[:7]: r.peak for r in ml.placements()}


@lru_cache(maxsize=32)
def _ml_placements(pressure, extra):
    return tuple(ml.placements(pressure=pressure, extra=extra))


def _base_peak(row):
    """Validate the original fixture shape before deriving any interval count."""
    if type(row) is not ml.Placement or len(row) != 9:
        raise ValueError("expected a campaign control")
    if (type(row[0]) is not bool or type(row[1]) is not bool or type(row[2]) is not bool
            or type(row[3]) is not int or row[3] < 0
            or type(row[4]) is not int or row[4] < 0
            or type(row[5]) is not str
            or type(row[6]) is not int or row[6] < 0
            or type(row[7]) is not int or row[7] < 0
            or type(row[8]) is not int or row[8] < 0):
        raise ValueError("invalid campaign dimensions")
    base_peak = _base_peaks().get(row[:7])
    if base_peak is None or row.peak < base_peak:
        raise ValueError("unrecognized or already discounted control")
    return base_peak


def _targets(extended):
    if type(extended) is not bool:
        raise ValueError("unknown lifetime class")
    return TARGETS + (AUX if extended else ())


def required(row, *, extended=False):
    _base_peak(row)
    targets = _targets(extended)
    # The old sets always have real backing, even if the new pair is tiled.
    for generation in range(row.old + 1):
        for key in targets:
            if generation != row.old or not row.memoryless or key not in PAIR:
                yield key, generation


@lru_cache(maxsize=16)
def _ordered_cached(old, memoryless, extended):
    targets = TARGETS + (AUX if extended else ())
    return tuple(
        Use(k, g, 1, 1, 10*g, 10*g+9, True, True)
        for g in range(old + 1)
        for k in targets
        if g != old or not memoryless or k not in PAIR
    )


def ordered(row, *, extended=False):
    """One concrete condition, including final readers. No inserted waits."""
    _base_peak(row)
    if type(extended) is not bool:
        raise ValueError("unknown lifetime class")
    return _ordered_cached(row.old, row.memoryless, extended)


def sizes(extended=False):
    return _sizes(_targets(extended))


@lru_cache(maxsize=2)
def _sizes(targets):
    samples = metal.survey(metal.checked(metal.HERE / "apple_m5.csv", metal.PINS["apple_m5.csv"]))
    return tuple(metal.bloom_return("rgba16") if k == BLOOM_RETURN else samples[k].allocated
                 for k in targets)


@lru_cache(maxsize=2)
def _sizes_by_key(extended):
    targets = TARGETS + (AUX if extended else ())
    return dict(zip(targets, _sizes(targets)))


@lru_cache(maxsize=16)
def _ordered_saving(old, memoryless, extended):
    # Canonical ordered(row, extended) intervals are disjoint [10g, 10g+9] per generation:
    # every target with k occurrences reuses 1 slot, saving (k - 1) * size[target].
    smap = _sizes_by_key(extended)
    targets = TARGETS + (AUX if extended else ())
    saving = 0
    for k in targets:
        uses = old + 1 - int(memoryless and k in PAIR)
        if uses > 1:
            saving += (uses - 1) * smap[k]
    return saving


_U64 = 1 << 64


def color(row, trace, *, extended=False):
    """Return one slot per interval and gross backing removed, in bytes.

    Require every use, including the current generation. Each interval is the
    inclusive hull of all uses for this target and generation. Frame-to-frame
    interleaving extends the hull. Reuse requires an ordered single timeline,
    a whole clear and no outside access. Unsupported uses get unique slots.
    """
    expected = set(required(row, extended=extended))
    try:
        bounded = islice(trace, len(expected) + 1)
    except TypeError as exc:
        raise ValueError("expected an attachment trace") from exc
    uses = tuple(bounded)
    if len(uses) != len(expected):
        raise ValueError("incomplete attachment trace")
    Use_cls = Use
    u64 = _U64
    for u in uses:
        if type(u) is not Use_cls or len(u) != 8:
            raise ValueError("unsupported attachment trace")
        t, gen, dev, q, fst, lst, fr, priv = u
        if (type(t) is not str
                or type(gen) is not int or not 0 <= gen < u64
                or type(dev) is not int or not 0 <= dev < u64
                or type(q) is not int or not 0 <= q < u64
                or type(fst) is not int or not 0 <= fst < u64
                or type(lst) is not int or not 0 <= lst < u64
                or type(fr) is not bool or type(priv) is not bool or fst > lst):
            raise ValueError("unsupported attachment trace")
        pair_key = (t, gen)
        if pair_key not in expected:
            raise ValueError("unsupported attachment trace")
        expected.remove(pair_key)
    slots = {}
    # Two-heap first-fit O(N log K): busy holds (end, slot), free holds lowest free slot indices.
    domains = {}
    saving = 0
    sizes_by_key = _sizes_by_key(extended)
    for u in sorted(uses, key=lambda x: (x.first, x.last, x.target, x.generation)):
        domain = (u.target, u.device_epoch, u.queue)
        state = domains.get(domain)
        if state is None:
            state = [[], [], 0]  # busy_heap, free_heap, next_slot
            domains[domain] = state
        busy, free, next_slot = state
        first = u.first
        while busy and busy[0][0] < first:
            heappush(free, heappop(busy)[1])
        eligible = u.private and u.fresh
        if eligible and free:
            slot = heappop(free)
            saving += sizes_by_key[u.target]
        else:
            slot = next_slot
            state[2] = next_slot + 1
        if eligible:
            heappush(busy, (u.last, slot))
        slots[u.target, u.generation] = (*domain, slot)
    return slots, saving


class Assessment(ml.Placement):
    """A new quote may only start from an original placement."""
    __slots__ = ()


class Lists(NamedTuple):
    converted: int
    old_lists: int
    extra_pins: int


def assess(row, *, trace=None, lists=None, extra=0, extended=False):
    """Reprice one original control. Independent additions are already in row.

    The backing assignment exists before the first generation. If the proof
    fails, keep every private handle. Never apply a savings delta twice.
    """
    base_peak = _base_peak(row)
    if type(extra) is not int or extra < 0 or row.peak != base_peak + extra:
        raise ValueError("unrecognized or already discounted control")
    peak = row.peak
    if type(extended) is not bool or (extended and trace is None):
        raise ValueError("missing extended lifetime proof")
    if trace is not None:
        if trace is _ordered_cached(row.old, row.memoryless, extended):
            saving = _ordered_saving(row.old, row.memoryless, extended)
        else:
            _, saving = color(row, trace, extended=extended)
        # One 16 KiB page reserves up to 30 lifetime and descriptor
        # records at 256 B each plus the local slot table and handoff state.
        if saving > ml.PAGE:
            peak += ml.PAGE - saving
    if lists is not None:
        if (type(lists) is not Lists or len(lists) != 3 or any(type(n) is not int for n in lists)
                or not 0 <= lists.old_lists <= lists.converted <= geo.SLOTS
                or not 0 <= lists.extra_pins <= 2):
            raise ValueError("unpriced list generation")
        # Only disjoint lists in the 160 MiB legacy range are eligible.
        peak += (geo.WORK + geo.META + (1 + lists.extra_pins)*geo.SOURCE
                 + lists.old_lists*geo.WIDE - lists.converted*(geo.WIDE-geo.NARROW))
    return Assessment(*row._replace(peak=peak))


def matrix(*, pressure=ml.GUARD, extra=0):
    controls = _ml_placements(pressure, extra) if (type(pressure) is int and type(extra) is int and pressure >= 0 and extra >= 0) else ml.placements(extra=extra, pressure=pressure)
    result = {}
    for label, reuse, lists in (
            ("unchanged", False, None),
            ("ordered", True, None),
            ("lists_only", False, Lists(80, 0, 0)),
            ("both", True, Lists(80, 0, 0)),
            ("both_one_delayed", True, Lists(80, 1, 1)),
            ("both_all_wide_live", True, Lists(80, 80, 1)),
            ("extended", True, Lists(80, 0, 0)),
            ("extended_one_delayed", True, Lists(80, 1, 1))):
        extended = label.startswith("extended")
        rows = [assess(r, trace=ordered(r, extended=extended) if reuse else None,
                       lists=lists, extra=extra, extended=extended) for r in controls]
        eligible = [r for r in rows if r.tier_ok and r.geometry_ok]
        result[label] = dict(total=len(rows), eligible=len(eligible),
                             fit=sum(r.fits for r in rows),
                             comfort=sum(r.comfortable for r in rows),
                             worst=max(r.peak for r in eligible),
                             worst_margin=min(r.margin for r in eligible))
    return result


def transition(*, pressure=ml.GUARD, extra=0, pins=2):
    """Worst independent backed case. Supply pre-conversion and launch bounds.

    No contractual queue may be deferred. This route needs a real earlier
    loading window *before* the full backlog exists, with just the bounded
    queue. The final cut explicitly pays for both queues at once.
    """
    bounded, both = (r for r in ml.placements(extra=extra, pressure=pressure)
                     if not r.memoryless and not r.shared and r.clip_copy and r.old == 2
                     and r.geometry_ok and r.tier_ok and r.queue in ("bounded", "both"))
    # Retain all 80 old lists throughout creation. Each extra list and
    # source pin is disjoint. Never release based on a generation count.
    loading = [assess(bounded, trace=ordered(bounded), lists=Lists(i, i, pins), extra=extra)
               for i in range(geo.SLOTS+1)]
    launch = [assess(both, trace=ordered(both), lists=Lists(geo.SLOTS, held, pins), extra=extra)
              for held in range(geo.SLOTS+1)]
    allowed = [held for held, row in enumerate(launch) if row.fits]
    most = max(allowed) if allowed and all(x.fits for x in loading) else None
    return dict(loading_peak=max(r.peak for r in loading), loading_margin=min(r.margin for r in loading),
                max_retained=most, launch_peak=launch[most].peak if most is not None else None,
                launch_margin=launch[most].margin if most is not None else None,
                all_retained_margin=launch[-1].margin)


def workload():
    """Fixed appointment with all 26 independent live visits on the original step."""
    path = locked.Path("ML", locked.Tariff((1,)*4, (1,)*4), 1, 0, 0, 0, 0)
    paths = (path, path._replace(target="MH"))
    table = {}
    for name, price in (("original_packets", None), ("prepare_only", (1, None)),
                        ("wide", (1, 1)), ("wide_cost_two", (2, 2))):
        prices = None if price is None else {r.target: price for r in paths}
        plan = locked.common(incident.IMAGE, incident.READER, "MC", ("ML", "MH"), paths,
                             octets=prices)
        if plan is None:
            raise ValueError("missing fixed-date control")
        prep, fold, costs = plan
        units = max(costs.values())
        table[name] = dict(prepare=prep, fold=fold, units=units,
                           with_care=units+2, remaining_after_care=48-units-2)
    return table


def authored_wave(offset, joined):
    """Alternate founding layout, never a rewrite of an active occurrence.

    The first exception stays independent. The next joined * 32 citizens
    support the exact same run state and predicates, including the positions
    which had their own first-rider record in the other layout. The tail
    still has every exception. There is no earlier or later appointment.
    """
    if (type(offset) is not int or offset not in (0, 4)
            or type(joined) is not int or not 0 <= joined <= 23):
        raise ValueError("unsupported alternate opening")
    base = service._wave(offset)
    first = base.runs[0]._replace(size=(1+joined)*32)
    runs = (first,) + base.runs[1+joined:]
    riders = tuple(r for r in base.riders.values() if r.cit == first.first
                   or r.cit >= first.first + first.size)
    return service._Appointments(runs, riders, base.cursor, individual_limit=base.individual_limit)


def _quote_operators_all(queue, max_seats=800):
    """Exact operator counts for queue.quote(seats)[3] across seats in 0..max_seats.

    Avoids constructing 801 discarded _Appointments instances while verifying
    exact parity against queue.quote() on boundary and interior split witnesses.
    """
    due = sorted((r for r in queue.runs if r.venue == 1), key=lambda r: (r.ticket, r.first))
    others_masked = sum(bool(r.holes) for r in queue.runs if r.venue != 1)
    masks_cap = 64 - others_masked
    riders = sorted(
        (r for grp in (queue.riders, queue.individuals) for r in grp.values() if r.venue == 1),
        key=lambda r: (r.ticket, r.cit),
    )
    non_pending = sum(1 for r in riders if not r.pending)
    pending = [r for r in riders if r.pending]
    pieces = []
    p_idx = 0
    for run in due:
        cur = run
        while p_idx < len(pending) and pending[p_idx].ticket < cur.ticket + cur.size:
            rider = pending[p_idx]
            p_idx += 1
            if rider.ticket > cur.ticket:
                cut = rider.ticket - cur.ticket
                lh = cur.holes & ((1 << cut) - 1)
                pieces.append(("run", cut - bin(lh).count("1"), cut, lh))
                cur = cur._replace(first=cur.first + cut, size=cur.size - cut,
                                   ticket=cur.ticket + cut, holes=cur.holes >> cut)
            pieces.append(("rider", 1, 0, 0))
        pieces.append(("run", cur.size - bin(cur.holes).count("1"), cur.size, cur.holes))
    while p_idx < len(pending):
        p_idx += 1
        pieces.append(("rider", 1, 0, 0))

    base_decisions = non_pending + len(pieces)
    base_masked = [avail for kind, avail, _, hl in pieces if kind == "run" and hl]
    prefix = [0]
    for _, avail, _, _ in pieces:
        prefix.append(prefix[-1] + avail)
    out = []
    for cap in range(max_seats + 1):
        idx = bisect_left(prefix, cap) - 1
        if 0 <= idx < len(pieces) and pieces[idx][0] == "run" and prefix[idx] < cap < prefix[idx + 1]:
            _, _, sz, hl = pieces[idx]
            local_cap = cap - prefix[idx]
            n_dec = base_decisions + 1
            if hl:
                seen = 0
                cutoff = 0
                for bit in range(sz):
                    if not ((hl >> bit) & 1):
                        seen += 1
                        if seen == local_cap:
                            cutoff = bit + 1
                            break
                lh = hl & ((1 << cutoff) - 1)
                rh = hl >> cutoff
                masked_ords = [a for j, (kd, a, _, h2) in enumerate(pieces)
                               if kd == "run" and h2 and j != idx]
                if lh:
                    masked_ords.append(cutoff - bin(lh).count("1"))
                if rh:
                    masked_ords.append((sz - cutoff) - bin(rh).count("1"))
            else:
                masked_ords = base_masked
        else:
            n_dec = base_decisions
            masked_ords = base_masked
        if len(masked_ords) <= masks_cap:
            ops = 1 + n_dec
        else:
            masked_ords_s = sorted(masked_ords, reverse=True)
            ops = 1 + n_dec + sum(max(0, o - 1) for o in masked_ords_s[masks_cap:])
        out.append(ops)
    # Cross-check exact parity against live queue.quote() on opening, split, and closing witnesses.
    for witness in (0, 1, 2, max_seats - 1, max_seats):
        if queue.quote(witness)[3] != out[witness]:
            raise ValueError("quote operator parity mismatch")
    return tuple(out)


@lru_cache(maxsize=16)
def _wave_operators(offset, joined):
    queue = service._wave(offset) if joined is None else authored_wave(offset, joined)
    return _quote_operators_all(queue, 800)


def early_layouts():
    result = []
    ws1 = incident.LOAD.ws1
    cap = service.WS1["ML"]
    for offset, joins in ((0, 9), (0, 10), (4, 10), (4, 11)):
        ops = _wave_operators(offset, joins)
        costs = [n + ws1 for n in ops]
        result.append(dict(offset=offset, joined=joins, low=min(costs), high=max(costs),
                           over_ml=sum(n > cap for n in costs)))
    return result


def simultaneous():
    """Separate limits on the same stress step, with no dispatch credit for WS1."""
    rows = []
    ws1 = incident.LOAD.ws1
    for offset in (0, 4):
        wave = service._wave(offset)
        bindings = {r.first: 1 for r in wave.by_id if r.venue == 1}
        ops = _wave_operators(offset, None)
        # Validate bindings and exact pairs/charge parity via live paired_wave on boundary witnesses.
        witness = service.paired_wave(wave, 0, bindings)
        pairs = witness.pairs
        for n in (0, 1, 2, 769, 773, 800):
            pw = service.paired_wave(wave, n, bindings)
            if pw.current != ops[n] or pw.pairs != pairs:
                raise ValueError("paired wave operator parity mismatch")
        lo_c, hi_c = min(ops), max(ops)
        for price in (None, 1, 2):
            delta = 0 if price is None else 1 + pairs * (price - 2)
            rows.append(dict(offset=offset, pair_price=price,
                             low=lo_c + delta + ws1, high=hi_c + delta + ws1))
    return rows


def joint_trials(*, pressure=ml.GUARD, extra=0):
    """Try the same opening against independent projections, all conjunctive.

    Keep every burst including the two extra care dispatches, two units of
    prior work, and 15 other events. This projection assumes existing staging
    for every visit. It cannot authorize a switch or charge unpriced effects.
    """
    if type(extra) is not int or extra < 0:
        raise ValueError("expected nonnegative additional bytes")
    # Independently charge two 16 KiB pages for the active and retiring
    # ORD1 banks and metadata, plus one for conversion, guards and staging.
    # The writer uses the existing NW reservation. No credit for its slack.
    extra += 3*ml.PAGE
    rows = _ml_placements(pressure, extra) if (type(pressure) is int and pressure >= 0) else ml.placements(pressure=pressure, extra=extra)
    row = max((r for r in rows if r.tier_ok and r.geometry_ok), key=lambda r: r.peak)
    # The four-target route alone misses the guard here. All six auxiliary
    # lifetime proofs are part of this trial.
    candidate = assess(row, trace=ordered(row, extended=True), extended=True, extra=extra)
    ranges = undo.layout()
    windows = undo.windows(ranges, ranges[-1][1])
    writer = undo.HEADER + 64 + sum(undo.span(lo, hi) for _, lo, hi in windows)
    writer_ok = writer <= undo.RESERVE
    prices = workload()
    report = {}
    ws_cache = {}
    for offset, count in ((0, 10), (4, 11)):
        orig_ops = _wave_operators(offset, None)
        earlier_ops = _wave_operators(offset, count)
        for mode, ops, projection, tariff in (
                ("original_opening", orig_ops, candidate, "wide"),
                ("private_targets", earlier_ops, row, "wide"),
                ("four_row", earlier_ops, candidate, "original_packets"),
                ("combined_trial", earlier_ops, candidate, "wide")):
            work = prices[tariff]["with_care"] + 2
            if not (work <= 48 and projection.fits and writer_ok):
                report[f"{offset}/{mode}"] = 0
                continue
            allowed = 0
            for operators in ops:
                ws = ws_cache.get(operators)
                if ws is None:
                    cut = service.FUNDED._replace(other=service.Load(operators, 15, 0), commands=32)
                    ws = service.fits(("ML",), 12, incident.LOAD, cut, frozen=("MC", 48))
                    ws_cache[operators] = ws
                allowed += int(ws)
            report[f"{offset}/{mode}"] = allowed
    return report


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--pressure", type=int, default=ml.GUARD, help="earlier OS refusal in bytes")
    parser.add_argument("--extra", type=int, default=0, help="additional simultaneous bytes")
    args = parser.parse_args()
    if args.extra < 0 or args.pressure < 0:
        parser.error("negative byte count")
    windows = undo.windows(undo.layout(), 32*1024)
    rollback = undo.HEADER + 64 + sum(undo.span(start, end) for _, start, end in windows)
    print(json.dumps(dict(status="synthetic controls only", ml=matrix(**vars(args)), work=workload(),
                          transition=transition(**vars(args)), joint_opening=joint_trials(**vars(args)),
                          ws1=simultaneous(),
                          alternate_openings=early_layouts(),
                          aligned_private_writer=rollback), indent=2))


if __name__ == "__main__":
    main()
