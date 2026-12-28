#!/usr/bin/env python3
"""Read-only I20 desktop timing diagnostic (M7 Capacity §3.1, Acceptance §1).

python3 -ISB designs/tools/m7_i20.py capture.json
python3 -ISB designs/tools/m7_i20.py --schedule schedule.json capture1.json capture2.json

Example input showing the shape only (synthetic, too small for qualification)
{"build_id":"fixture","tier":"DH","round":1,"stratum":"full-pin",
 "unit":"session","seed":17,"resamples":10000,"units":[
   {"id":"s1","pairs":[{"id":"p1","uniform_ns":800000,"focal_ns":520000}]},
   {"id":"s2","pairs":[{"id":"p2","uniform_ns":820000,"focal_ns":530000}]}]}

Use one build, tier (DH/DL) and round (1/2) per file. A single "stratum"
produces a diagnostic only, with no combined result. For a complete activated
run replace "stratum":"full-pin" with at least these four mandatory strata
"required_strata":["full-pin","drift","voice-contention","transition"].
Preregister the list, including any additional strata. All must pass.
Add "strata" to each pair, e.g. ["full-pin","transition"] or [] for a frame
outside the required subsets. Each unit must cover every required subset.
The top-level result counts every pair once. The strata object reports each
subset. combined.within_gate requires all point checks and both adverse bounds
in every population. Intervals are per population without simultaneous coverage.

Supply matched CPU spans for frames activated before either arm skips work.
IDs must be unique across the file within each namespace. Supply two or more
sessions or long contiguous blocks (unit = "block"). Register seed and resamples
(>=40 to resolve 2.5% tails) in advance. Values ending in _ns_x20 are in 1/20 ns.

Optional census check
Freeze schedule.json independently from the common workload before timing.
Use one schedule per fixed cohort, device and test condition.
Use a nonempty JSON array of full required_strata objects, one per registered
(build_id, tier, round), in command-line capture order. Use the capture shape
above with only id and strata for each activated pair, e.g.
{"id":"s1/p1","strata":["full-pin","transition"]}. Include untagged activated
pairs with []. Use visible ASCII without spaces for registered IDs and labels.
Both scheduled arm totals must be positive. A skipped body can contribute
zero, but the elapsed path includes lookup and dispatch. Standalone diagnostics
still admit zero for arithmetic sensitivity checks.
All arrays must agree in order, including units, pairs and tag lists. Compare
before sorting units by ID for the existing bootstrap. A match returns
schedule_match=true and separate reports in order, never a pooled estimate.

The census compares the supplied activated projections only. It cannot detect
a scope missing from the schedule itself, prove when it was frozen, check
inactive inputs or detect timings assigned to the wrong IDs upstream. Keep
the full input ledger, arm records and hashes for independent verification.

Exit 0 means analysis completed, 2 means invalid input. Qualification stays open.
The caller must establish provenance, pairing, activation, trace completeness,
independence, sample adequacy and multiplicity across comparisons and rounds.
"""
import argparse
from bisect import bisect_left, bisect_right
from collections import Counter
import json
from operator import mul
import os
from pathlib import Path
from random import Random


CAPS_NS = {"DH": (900_000, 600_000), "DL": (740_000, 440_000)}
MANDATORY_STRATA = frozenset({"full-pin", "drift", "voice-contention", "transition"})


def _fields(row, names, where):
    if not isinstance(row, dict) or row.keys() != set(names.split()):
        raise ValueError(f"{where} requires exactly these fields: {names}")


def _label(value, where):
    if not isinstance(value, str) or not value or value != value.strip():
        raise ValueError(f"{where} requires a nonempty trimmed string")
    return value


def _integer(value, where, minimum=0):
    if type(value) is not int or value < minimum:
        raise ValueError(f"{where} requires an integer >= {minimum}")


def _strata(names, where):
    if not isinstance(names, list):
        raise ValueError(f"{where} requires an array of stratum names")
    labels = {_label(name, where) for name in names}
    if len(labels) != len(names):
        raise ValueError(f"duplicate stratum in {where}")
    return labels


def _validate(data, *, schedule=False):
    multiple = isinstance(data, dict) and "required_strata" in data
    if schedule and not multiple:
        raise ValueError("schedule requires full required_strata records")
    scope = "required_strata" if multiple else "stratum"
    _fields(data, f"build_id tier round {scope} unit seed resamples units",
            "schedule" if schedule else "capture")
    pair_fields = "id" if schedule else "id uniform_ns focal_ns"
    if multiple:
        required = _strata(data[scope], scope)
        missing = MANDATORY_STRATA - required
        if missing:
            raise ValueError(f"required_strata missing mandatory strata {sorted(missing)}")
        pair_fields += " strata"
    else:
        _label(data[scope], scope)
        required = set()
    for key in ("build_id", "tier", "unit"):
        _label(data[key], key)
    if data["tier"] not in CAPS_NS or data["unit"] not in ("session", "block"):
        raise ValueError("expected DH or DL and unit session or block")
    if type(data["round"]) is not int or data["round"] not in (1, 2):
        raise ValueError("round must be 1 or 2")
    _integer(data["seed"], "seed")
    _integer(data["resamples"], "resamples", 40)
    if not isinstance(data["units"], list) or len(data["units"]) < 2:
        raise ValueError("expected at least two independent units")
    unit_ids, pair_ids = set(), set()
    for unit in data["units"]:
        _fields(unit, "id pairs", "unit")
        uid = _label(unit["id"], "unit id")
        if uid in unit_ids:
            raise ValueError(f"duplicate unit id {uid!r}")
        unit_ids.add(uid)
        if not isinstance(unit["pairs"], list) or not unit["pairs"]:
            raise ValueError(f"unit {uid!r} requires a nonempty array of pairs")
        covered = set()
        for pair in unit["pairs"]:
            _fields(pair, pair_fields, f"pair in {uid!r}")
            pid = _label(pair["id"], "pair id")
            if pid in pair_ids:
                raise ValueError(f"duplicate pair id {pid!r}")
            pair_ids.add(pid)
            if not schedule:
                for key in ("uniform_ns", "focal_ns"):
                    _integer(pair[key], f"{pid!r} {key}")
            if multiple:
                labels = _strata(pair["strata"], f"pair {pid!r}")
                if labels - required:
                    raise ValueError(f"pair {pid!r} has undeclared strata {sorted(labels - required)}")
                covered.update(labels)
        if required - covered:
            raise ValueError(f"unit {uid!r} missing strata {sorted(required - covered)}")
    if schedule:
        for labels in ([data["build_id"]], required, unit_ids, pair_ids):
            for label in labels:
                if not label.isascii() or not label.isprintable() or " " in label:
                    raise ValueError(f"expected visible ASCII without spaces in schedule: {label!r}")


def _arm(groups, key):
    """Index each unit once using an exact [min_lo, max_hi] tail rank-histogram."""
    rows = [sorted(pair[key] for pair in group) for group in groups]
    values = sorted(value for row in rows for value in row)
    n = len(values)
    summary = {name: values[(q * n - 1) // 1000]
               for name, q in (("p50", 500), ("p95", 950), ("p99", 990), ("p99_9", 999))}
    summary["max"] = values[-1]
    summary["worst_pair_id"] = min(pair["id"] for group in groups for pair in group
                                   if pair[key] == values[-1])

    # Exact p95 domain theorem: for any nonnegative integer weights w_i (not all 0),
    # min_i(unit_p95_i) <= weighted_p95(w) <= max_i(unit_p95_i). Restricting to
    # [min_lo, max_hi] cuts the candidate domain by ~95% with bit-exact parity.
    unit_p95 = [row[len(row) - len(row) // 20 - 1] for row in rows]
    min_lo = min(unit_p95)
    max_hi = max(unit_p95)
    if min_lo == max_hi:
        const_val = min_lo

        def p95_const(_ckey, _max_gt):
            return const_val

        return summary, p95_const

    # Collect only unique values inside [min_lo, max_hi] and per-unit tail slices.
    tail_set = set()
    tail_slices = []
    for row in rows:
        lo_i = bisect_left(row, min_lo)
        hi_i = bisect_right(row, max_hi)
        if lo_i < hi_i:
            tail_set.update(row[lo_i:hi_i])
        # Only frames strictly > min_lo can ever exceed a candidate in [min_lo, max_hi].
        gt_start = bisect_right(row, min_lo)
        tail_slices.append(row[gt_start:])
    tail = tuple(sorted(tail_set))
    t_len = len(tail)
    hint = bisect_left(tail, summary["p95"])
    if hint >= t_len:
        hint = t_len - 1
    gt_cache = [None] * t_len
    _sum = sum
    _map = map
    _mul = mul

    def get_gt(idx):
        gt = gt_cache[idx]
        if gt is None:
            target = tail[idx]
            gt = tuple(len(sl) - bisect_right(sl, target) for sl in tail_slices)
            gt_cache[idx] = gt
        return gt

    def p95(ckey, max_gt):
        # Find smallest idx in 0..t_len-1 with sum(w_i * gt_i(tail[idx])) <= max_gt.
        # Gallop from the point-estimate hint (most resamples land within +/-4 indices).
        gt_h = gt_cache[hint]
        if gt_h is None:
            gt_h = get_gt(hint)
        if _sum(_map(_mul, ckey, gt_h)) <= max_gt:
            if hint == 0:
                return tail[0]
            prev = hint - 1
            gt_p = gt_cache[prev]
            if gt_p is None:
                gt_p = get_gt(prev)
            if _sum(_map(_mul, ckey, gt_p)) > max_gt:
                return tail[hint]
            hi = prev
            step = 2
            lo = prev - step
            while lo > 0:
                gt_l = gt_cache[lo]
                if gt_l is None:
                    gt_l = get_gt(lo)
                if _sum(_map(_mul, ckey, gt_l)) > max_gt:
                    lo += 1
                    break
                hi = lo
                step <<= 1
                lo -= step
            if lo < 0:
                lo = 0
        else:
            lo = hint + 1
            if lo >= t_len - 1:
                return tail[t_len - 1]
            step = 1
            hi = lo + step
            while hi < t_len - 1:
                gt_r = gt_cache[hi]
                if gt_r is None:
                    gt_r = get_gt(hi)
                if _sum(_map(_mul, ckey, gt_r)) <= max_gt:
                    break
                lo = hi + 1
                step <<= 1
                hi = lo + step
            if hi >= t_len:
                hi = t_len - 1
        while lo < hi:
            mid = (lo + hi) >> 1
            gt_m = gt_cache[mid]
            if gt_m is None:
                gt_m = get_gt(mid)
            if _sum(_map(_mul, ckey, gt_m)) > max_gt:
                lo = mid + 1
            else:
                hi = mid
        return tail[lo]

    return summary, p95


def _draw_weights(seed, k, b):
    """Replay Random(seed).randrange(k) once and collapse into a multinomial Counter."""
    rng = Random(seed)
    getrandbits = rng.getrandbits
    bits = k.bit_length()
    range_k = range(k)
    hist = {}
    for _ in range(b):
        counts = [0] * k
        for _ in range_k:
            r = getrandbits(bits)
            while r >= k:
                r = getrandbits(bits)
            counts[r] += 1
        key = tuple(counts)
        hist[key] = hist.get(key, 0) + 1
    return hist


def _quantile_pair(hist, lo_idx, hi_idx):
    """Extract exact nearest-rank [lo_idx, hi_idx] values from a value->count histogram."""
    lo_val = None
    acc = 0
    for val, cnt in sorted(hist.items()):
        acc += cnt
        if lo_val is None and acc > lo_idx:
            lo_val = val
        if acc > hi_idx:
            return [lo_val, val]
    raise ValueError("empty bootstrap histogram")


def _statistics(u, f, f_cap):
    limit = min(20 * f_cap, max(20 * (u - 300_000), 13 * u))
    return {"uniform_p95_ns": u, "focal_p95_ns": f, "delta_f_minus_u_ns": f - u,
            "margin_ns_x20": limit - 20 * f}


def _population(data, groups, *, draw_weights=None):
    sizes = tuple(len(group) for group in groups)
    u_cap, f_cap = CAPS_NS[data["tier"]]
    f_cap20 = 20 * f_cap
    uniform, draw_u = _arm(groups, "uniform_ns")
    focal, draw_f = _arm(groups, "focal_ns")
    point = _statistics(uniform["p95"], focal["p95"], f_cap)
    k, b = len(groups), data["resamples"]
    if draw_weights is None:
        draw_weights = _draw_weights(data["seed"], k, b)
    equal_sizes = len(set(sizes)) == 1
    const_max_gt = (k * sizes[0]) // 20 if equal_sizes else 0
    _sum = sum
    _map = map
    _mul = mul
    u_hist = {}
    f_hist = {}
    d_hist = {}
    m_hist = {}
    for ckey, mult in draw_weights.items():
        max_gt = const_max_gt if equal_sizes else _sum(_map(_mul, ckey, sizes)) // 20
        u = draw_u(ckey, max_gt)
        f = draw_f(ckey, max_gt)
        lim = 20 * (u - 300_000)
        u13 = 13 * u
        if u13 > lim:
            lim = u13
        if f_cap20 < lim:
            lim = f_cap20
        d = f - u
        m = lim - 20 * f
        u_hist[u] = u_hist.get(u, 0) + mult
        f_hist[f] = f_hist.get(f, 0) + mult
        d_hist[d] = d_hist.get(d, 0) + mult
        m_hist[m] = m_hist.get(m, 0) + mult

    lo_idx = (b - 1) // 40
    hi_idx = (39 * b - 1) // 40
    intervals = {
        "uniform_p95_ns": _quantile_pair(u_hist, lo_idx, hi_idx),
        "focal_p95_ns": _quantile_pair(f_hist, lo_idx, hi_idx),
        "delta_f_minus_u_ns": _quantile_pair(d_hist, lo_idx, hi_idx),
        "margin_ns_x20": _quantile_pair(m_hist, lo_idx, hi_idx),
    }
    return {
        "unit_count": k, "pair_count": sum(sizes),
        "uniform_cap_ns": u_cap, "focal_cap_ns": f_cap,
        "uniform_ns": uniform, "focal_ns": focal,
        "point": {**point, "focal_limit_ns_x20": point["margin_ns_x20"] + 20 * focal["p95"],
                  "within_gate": uniform["p95"] <= u_cap and point["margin_ns_x20"] >= 0},
        "bootstrap": {
            "method": "paired unit percentile, nearest rank, Random(seed).randrange",
            "intervals_95": intervals,
            "multiplicity": "2.5% per adverse tail for this comparison only",
            "uniform_upper_within_cap": intervals["uniform_p95_ns"][1] <= u_cap,
            "margin_lower_nonnegative": intervals["margin_ns_x20"][0] >= 0,
        },
    }


def analyze(data):
    """Return exact point checks and paired percentile diagnostics for one capture."""
    _validate(data)
    return _report(data)


def analyze_scheduled(captures, schedule):
    """Check the entire registered census before computing even one percentile."""
    if not isinstance(schedule, list) or not schedule:
        raise ValueError("schedule requires a nonempty array")
    if not isinstance(captures, list) or len(captures) != len(schedule):
        raise ValueError(f"schedule requires exactly {len(schedule)} captures")
    seen = set()
    for expected, data in zip(schedule, captures):
        _validate(expected, schedule=True)
        _validate(data)
        scope = (expected["build_id"], expected["tier"], expected["round"])
        if scope in seen:
            raise ValueError(f"duplicate schedule scope {scope!r}")
        seen.add(scope)
        for key in expected:
            if key != "units" and data.get(key) != expected[key]:
                raise ValueError(f"schedule mismatch for {scope!r} at {key}")
        if len(data["units"]) != len(expected["units"]):
            raise ValueError(f"schedule unit count mismatch for {scope!r}")
        for planned, unit in zip(expected["units"], data["units"]):
            uid = planned["id"]
            if unit["id"] != uid or len(unit["pairs"]) != len(planned["pairs"]):
                raise ValueError(f"schedule mismatch for {scope!r} at unit {uid!r}")
            for frame, pair in zip(planned["pairs"], unit["pairs"]):
                if pair["id"] != frame["id"] or pair["strata"] != frame["strata"]:
                    raise ValueError(f"schedule mismatch for {scope!r} at pair {frame['id']!r}")
                if not pair["uniform_ns"] or not pair["focal_ns"]:
                    raise ValueError(f"scheduled pair {frame['id']!r} requires positive arm totals")
    return {"qualification": "unverified", "schedule_match": True,
            "reports": [_report(data) for data in captures]}


_DEFAULT_POPULATION = _population


def _report(data):
    groups = [unit["pairs"] for unit in sorted(data["units"], key=lambda u: u["id"])]
    draw_weights = _draw_weights(data["seed"], len(groups), data["resamples"])
    req_strata = data.get("required_strata")
    use_fork = (
        req_strata is not None
        and len(req_strata) >= 2
        and len(draw_weights) >= 2000
        and _population is _DEFAULT_POPULATION
        and os.name == "posix"
        and hasattr(os, "fork")
        and (os.cpu_count() or 1) >= 2
    )
    if use_fork:
        import threading
        use_fork = threading.active_count() == 1
    if use_fork:
        import pickle
        subsets = {}
        children = []
        try:
            for name in req_strata:
                selected = [[p for p in group if name in p["strata"]] for group in groups]
                r_fd, w_fd = os.pipe()
                try:
                    pid = os.fork()
                except BaseException:
                    os.close(r_fd)
                    os.close(w_fd)
                    raise
                if pid == 0:
                    os.close(r_fd)
                    for _, _, prev_r in children:
                        os.close(prev_r)
                    try:
                        try:
                            payload = pickle.dumps((True, _population(data, selected, draw_weights=draw_weights)),
                                                   protocol=pickle.HIGHEST_PROTOCOL)
                        except BaseException as exc:
                            payload = pickle.dumps((False, exc), protocol=pickle.HIGHEST_PROTOCOL)
                        view = memoryview(payload)
                        while view:
                            written = os.write(w_fd, view)
                            view = view[written:]
                    except BaseException:
                        pass
                    finally:
                        os.close(w_fd)
                        os._exit(0)
                os.close(w_fd)
                children.append((name, pid, r_fd))
            full = _population(data, groups, draw_weights=draw_weights)
            first_err = None
            for i, (name, pid, r_fd) in enumerate(children):
                chunks, status = [], None
                try:
                    while True:
                        part = os.read(r_fd, 65536)
                        if not part:
                            break
                        chunks.append(part)
                finally:
                    os.close(r_fd)
                    children[i] = (name, pid, None)
                    _, status = os.waitpid(pid, 0)
                    children[i] = (name, None, None)
                if first_err is None:
                    if status or not chunks:  # killed, or it could not report
                        ok, val = False, OSError(f"population worker for {name} exited without a result")
                    else:
                        ok, val = pickle.loads(b"".join(chunks))
                    if ok:
                        subsets[name] = val
                    else:
                        first_err = val
            if first_err is not None:
                raise first_err
        finally:
            for _, _, r_fd in children:
                if r_fd is not None:
                    try:
                        os.close(r_fd)
                    except OSError:
                        pass
            for _, pid, _ in children:
                if pid is not None:
                    try:
                        os.waitpid(pid, 0)
                    except ChildProcessError:
                        pass
        report = {"qualification": "unverified",
                  "scope": {key: value for key, value in data.items() if key != "units"},
                  **full}
        populations = [full, *subsets.values()]
        points = all(p["point"]["within_gate"] for p in populations)
        bounds = all(p["bootstrap"]["uniform_upper_within_cap"]
                     and p["bootstrap"]["margin_lower_nonnegative"] for p in populations)
        report["strata"] = subsets
        report["combined"] = {"point_within_gate": points, "bounds_within_gate": bounds,
                              "within_gate": points and bounds}
        return report

    full = _population(data, groups, draw_weights=draw_weights)
    report = {"qualification": "unverified",
              "scope": {key: value for key, value in data.items() if key != "units"},
              **full}
    if req_strata is not None:
        subsets = {}
        for name in req_strata:
            selected = [[p for p in group if name in p["strata"]] for group in groups]
            subsets[name] = _population(data, selected, draw_weights=draw_weights)
        populations = [full, *subsets.values()]
        points = all(p["point"]["within_gate"] for p in populations)
        bounds = all(p["bootstrap"]["uniform_upper_within_cap"]
                     and p["bootstrap"]["margin_lower_nonnegative"] for p in populations)
        report["strata"] = subsets
        report["combined"] = {"point_within_gate": points, "bounds_within_gate": bounds,
                              "within_gate": points and bounds}
    return report


def _unique_object(items):
    result = {}
    for key, value in items:
        if key in result:
            raise ValueError(f"duplicate JSON field {key!r}")
        result[key] = value
    return result


def _read(path):
    with path.open(encoding="utf-8") as source:
        return json.load(source, object_pairs_hook=_unique_object)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False,
                                     formatter_class=argparse.RawDescriptionHelpFormatter)
    parser.add_argument("--schedule", action="append", type=Path, metavar="FILE",
                        help="independently frozen activated inputs for all captures, in order")
    parser.add_argument("capture", type=Path, nargs="+")
    args = parser.parse_args(argv)
    try:
        if args.schedule:
            if len(args.schedule) != 1:
                parser.error("supply exactly one schedule")
            report = analyze_scheduled([_read(path) for path in args.capture], _read(args.schedule[0]))
        else:
            if len(args.capture) != 1:
                parser.error("multiple captures require --schedule")
            report = analyze(_read(args.capture[0]))
        print(json.dumps(report, sort_keys=True, indent=2))
    except (OSError, ValueError, RecursionError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
