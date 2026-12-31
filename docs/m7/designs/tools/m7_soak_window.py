"""Project S44.Q, S47.Q, S47.R and S86.R from the active 8/30/4 delivery schedule.

Use --five-owner, --price-interfaces or --positive for historical timing comparisons.
"""
import argparse
from collections import Counter
from dataclasses import asdict
from graphlib import TopologicalSorter
from itertools import combinations
import json
from pathlib import Path
import sys

if __package__:
    from . import m7, m7_staffing as staffing
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7
    import m7_staffing as staffing


def _advance(jobs, block, deps, ticks, order):
    """Put the final job first, preserving every duration and owner."""
    candidate = jobs.copy()
    start = jobs[block[0]].start
    for k in (block[-1], *block[:-1]):
        candidate[k] = staffing.Assignment(start, start + ticks[k], jobs[k].owner)
        start += ticks[k]
    staffing._close_handoffs(candidate, deps, ticks, order)
    return candidate


def _advance_q(seed, deps, phase, ticks, providers):
    """Try earlier contiguous Q slots. Keep every other Q soak input on time."""
    due = staffing.phase_receipts(seed, phase)
    topo = list(TopologicalSorter(deps).static_order())
    jobs = seed
    for key in sorted(k for k in providers if phase[k] == "Q"):
        parts = sorted(k for k in phase if k.startswith(key + ".") and ticks[k] and phase[k] == "Q")
        for target in parts + [key]:
            job = jobs[target]
            lane = sorted((k for k, v in jobs.items() if v.owner == job.owner and v.start <= job.start),
                          key=lambda k: jobs[k].start)
            first = max((i+1 for i, k in enumerate(lane) if phase[k] != "Q"), default=0)
            for i in range(first, len(lane)-1):
                trial = _advance(jobs, lane[i:], deps, ticks, topo)
                if any(trial[k].end > seed[k].end for k in providers):
                    continue
                try:
                    staffing.verify(trial, deps, ticks)
                except ValueError:
                    continue
                if staffing.phase_receipts(trial, phase) == due:
                    jobs = trial
                    break
    return jobs


def _fixed(seed, deps, phase, ticks, focus, cut, ready, due):
    """Rotate jobs within one owner. Try at most two local precedence repairs."""
    order = list(TopologicalSorter(deps).static_order())
    links = [(p, k) for k in sorted(deps) for p in sorted(deps[k])]
    movable = {k for k, j in seed.items() if j.owner and j.start >= cut and phase[k] in ("R", "S")}

    def lane(jobs, key):
        owner = seed[key].owner
        return sorted((k for k in movable if seed[k].owner == owner), key=lambda k: jobs[k].start)

    def repair(jobs, remaining):
        conflict = next(((p, k) for p, k in links if jobs[p].end > jobs[k].start), None)
        if conflict is None:
            yield jobs
        elif remaining:
            # Move the producer up to three places earlier, or advance
            # one of the next three same-owner jobs ahead of the consumer.
            producer, consumer = conflict
            if producer in movable:
                keys = lane(jobs, producer)
                i = keys.index(producer)
                for distance in range(1, min(i, 3) + 1):
                    yield from repair(_advance(jobs, keys[i-distance:i+1], deps, ticks, order), remaining-1)
            if consumer in movable:
                keys = lane(jobs, consumer)
                i = keys.index(consumer)
                for end in range(i + 2, min(i + 4, len(keys)) + 1):
                    yield from repair(_advance(jobs, keys[i:end], deps, ticks, order), remaining-1)

    def rank(jobs):
        delays = [jobs[k].end - seed[k].end for k in movable]
        return ready(jobs), sum(jobs[k].end for k in focus), max(delays), sum(max(d, 0) for d in delays)

    current, score = seed, rank(seed)
    for _ in range(2):
        for key in sorted(focus, key=lambda k: (seed[k].start, k)):
            keys = lane(current, key)
            stop = keys.index(key)
            floor = max((current[k].end for k in deps[key]), default=0)
            for i in range(stop):
                if current[keys[i]].start < floor:
                    continue
                trial = _advance(current, keys[i:stop+1], deps, ticks, order)
                for candidate in sorted(repair(trial, 2), key=rank):
                    value = rank(candidate)
                    if value < score and staffing.phase_receipts(candidate, phase) == due:
                        staffing.verify(candidate, deps, ticks)
                        current, score = candidate, value
                        break
                else:
                    continue
                break
    return current if ready(current) < ready(seed) else seed


def _cross_trained(seed, deps, phase, ticks, focus, cut, ready, due):
    """Sensitivity only. Redispatch the remaining jobs to interchangeable owners."""
    prefix = {k: j for k, j in seed.items() if j.start < cut}
    dispatch = staffing._dispatcher(deps, ticks, cut, prefix=prefix)
    priority = {k: (k not in focus, j.start, j.owner)
                for k, j in seed.items() if j.owner and j.start >= cut}

    def rank(jobs):
        rows = staffing.phase_receipts(jobs, phase)
        missed = sum(abs(rows[p][k] - due[p][k]) for p in due for k in ("integration_finish_day", "receipt_ready_day"))
        delays = [jobs[k].end - seed[k].end for k in priority]
        return ready(jobs), missed, max(delays), sum(max(d, 0) for d in delays)

    # Exchange the pair that helps the inputs most, then the receipts, until none helps either.
    trial = dispatch(priority)
    score = rank(trial)
    names = sorted(priority, key=priority.get)
    while True:
        before = score[:2]
        for a, b in combinations(names, 2):
            swapped = {**priority, a: priority[b], b: priority[a]}
            jobs = dispatch(swapped)
            if ready(jobs) <= score[0] and (value := rank(jobs)) < score:
                trial, score, best = jobs, value, swapped
        if score[:2] == before:
            break
        priority = best
    return trial if not score[1] and score[0] <= ready(seed) else seed


def fit(seed, deps, phase, ticks, providers, *, cross_trained=False):
    """Preserve the frozen prefix and every integration finish and release receipt."""
    finish = staffing.verify(seed, deps, ticks)
    providers = frozenset(providers)
    ranks = {p: i for i, p in enumerate(m7.PHASES)}
    if (not providers or not providers <= phase.keys() or type(cross_trained) is not bool
            or phase.keys() != deps.keys()-{"A.receipt", "H.ready"}
            or any(type(p) is not str or p not in ranks for p in phase.values())
            or any(ranks[phase[a]] > ranks[p] for k, p in phase.items() for a in deps[k] if a in phase)
            or deps.get("A.receipt") != {k for k, p in phase.items() if p == "A"}
            or deps.get("H.ready") != {k for k, p in phase.items() if p != "H"}
            or any("A.receipt" not in deps[k] for k, p in phase.items() if p != "A")
            or any("H.ready" not in deps[k] for k, p in phase.items() if p == "H")):
        raise ValueError("invalid soak inputs or phase register")
    due = staffing.phase_receipts(seed, phase)
    focus = {k for k in m7.reachable(providers, deps) if phase.get(k) == "R" and ticks[k]}
    if not focus:
        raise ValueError("missing live R providers")
    cut = min(seed[k].start for k in focus)

    def ready(jobs):
        return max(jobs[k].end for k in providers)

    search = _cross_trained if cross_trained else _fixed
    jobs = search(seed, deps, phase, ticks, focus, cut, ready, due)
    changed = sorted(k for k in jobs if jobs[k].owner != seed[k].owner)
    if (staffing.verify(jobs, deps, ticks) != finish or staffing.phase_receipts(jobs, phase) != due
            or any(jobs[k] != j for k, j in seed.items() if min(j.start, jobs[k].start) < cut)
            or (changed and not cross_trained) or ready(jobs) > ready(seed)):
        raise ValueError("invalid soak calendar")
    return jobs, dict(prior_input_day=ready(seed)/2, input_day=ready(jobs)/2,
                      earlier_days=(ready(seed)-ready(jobs))/2, r_cut_day=cut/2,
                      cross_trained=cross_trained, owner_changes=len(changed))


def _soak_inputs(packages, scenarios, checks):
    """Reconcile each duty before sharing its engineering completion date."""
    early = m7.early_subsets(packages, scenarios)
    ranks = {p: i for i, p in enumerate(m7.PHASES)}

    def providers(sid, stage, rerun=()):
        # The earlier editions of S86 deliberately omit later live owners.
        available = {k for k in scenarios[sid]["packages"]
                     if ranks[packages[k]["phase"]] <= ranks[stage]}
        direct = set(early.get(sid, {}).get(stage, available))
        expected = direct.union(rerun)
        active = {k: row for k, row in checks[sid].items() if stage in row["roles"]}
        if not direct or active.keys() != expected:
            raise ValueError(f"incomplete soak providers at {sid}.{stage}")
        for key, row in active.items():
            # NW2 and NW4 are BOTH direct owners and part of the S47.R rerun.
            if (row["roles"][stage] != ("owner" if key in direct else "rerun")
                    or row["via"].get(stage, []) != (["S47"] if key in rerun else [])
                    or row["fixtures"].get(stage, []) != (["S47"] if rerun else [])):
                raise ValueError(f"wrong soak role or fixture for {key} at {sid}.{stage}")
        return expected

    q = providers("S44", "Q") | providers("S47", "Q")
    r = providers("S47", "R")
    migration = providers("S86", "R", r)
    if (not {"IM5", "WK0"} <= q or not {"NW2", "NW4"} <= r
            or not {"NW0", "ST8"} <= migration or m7.RERUNS.get("S86", {}).get("R") != ["S47"]):
        raise ValueError("missing soak providers or S47.R rerun")
    return q, {"S47": sorted(r), "S86": sorted(migration)}


def _delivery_plan(phase, early, inputs):
    """Read the audited delivery assignments without redispatching leads or helpers."""
    if __package__:
        from . import m7_delivery
    else:
        import m7_delivery
    delivery = m7_delivery.build()
    jobs = delivery["jobs"]
    if jobs.keys() != phase.keys() or any(jobs[k]["phase"] != p for k, p in phase.items()):
        raise ValueError("delivery jobs do not match the soak phase register")
    through = 0
    receipts = {}
    for p in m7.PHASES:
        finish = max(j["end"] for j in jobs.values() if j["phase"] == p)
        through = max(through, finish)
        row = delivery["receipts"][p]
        if (finish, through) != (row["integration_finish_day"], row["receipt_ready_day"]):
            raise ValueError(f"invalid delivery receipt at M7-{p}")
        receipts[p] = through
    if (through != delivery["days"] or min(j["start"] for j in jobs.values() if j["phase"] == "H") < receipts["S"]
            or delivery["intervals"]["H"]["days"] != through - receipts["S"]):
        raise ValueError("invalid delivery finish")
    production = delivery["production_start"] + delivery["content_days"]
    if production != delivery["production_ready"] or production > jobs["LC8"]["start"]:
        raise ValueError("invalid delivery production interval")

    q = {k: jobs[k]["end"] for k in sorted(early)}
    r = {k: jobs[k]["end"] for k in sorted(set(inputs["S47"] + inputs["S86"]))}
    q_input, r_input = max(q.values()), max(r.values())
    # R's providers can finish before Q is signed. Count that overlap only
    # in the diagnostic window, never in the interval after Q readiness.
    return dict(model="delivery", strategy=delivery["strategy"], assignment_time_unit="working day",
                stage_slots={k: delivery["intervals"][k]["slots"] for k in ("A", "B", "H")},
                middle_skills=Counter(delivery["roster"]["B"]), content_days=delivery["content_days"],
                after_signed_S_days=through - receipts["S"],
                a_day=receipts["A"], q_input_finish_days=q, q_input_day=q_input,
                q_day=receipts["Q"], workdays_until_q=receipts["Q"] - q_input,
                inputs=inputs, input_finish_days=r, input_day=r_input,
                r_day=receipts["R"], workdays_until_r=receipts["R"] - r_input,
                workdays_after_q_and_inputs_until_r=receipts["R"] - max(receipts["Q"], r_input),
                s_day=receipts["S"], finish_day=through, owner_days=delivery["effort"],
                coordination_days=delivery["coordination_days"]), jobs


def plan(priced=False, positive=False, *, cross_trained=False, five_owner=False):
    if type(priced) is not bool or type(positive) is not bool or (priced and positive):
        raise ValueError("Choose only one interface price model")
    if type(five_owner) is not bool or type(cross_trained) is not bool:
        raise ValueError("Invalid staffing comparison")
    packages, gates, scenarios, _, exits = m7.parse()
    edges, phase, _, _ = m7.graph(packages, gates, scenarios)
    checks = m7.scenario_receipts(packages, scenarios, exits)
    early, inputs = _soak_inputs(packages, scenarios, checks)
    context = dict(origin="Assumption only. " + staffing.MODEL["origin"],
                   m6_handoff="unverified", required_tag=m7.M6_TAG, required_lock="m6_0_3_0_contract.lock",
                   scope="Engineering inputs only. Freeze matching builds and book independent runs. "
                         "Allow for transitions, time off and external waits. "
                         "Budget S and H human trials, review, recall and signatures separately. "
                         "Shift H work to follow signed S. "
                         "Repeat invalidated evidence. No qualification, signed build or final soak credit.")
    if not (five_owner or priced or positive or cross_trained):
        result, jobs = _delivery_plan(phase, early, inputs)
        result.update(context)
        return result, jobs, phase

    # Historical scenarios use one uninterrupted owner per nonzero job.
    deps = m7.release_barriers(edges, phase)
    providers = set(inputs["S47"] + inputs["S86"])
    if positive:
        if __package__:
            from .m7_positive_split import witness
        else:
            from m7_positive_split import witness
        ticks, seed = witness(packages, deps, phase)
    else:
        _, seed = staffing.compare(packages, edges, phase, priced=priced)
        ticks = staffing.price_interfaces(packages, deps) if priced else staffing.durations(packages, deps)
    staffing.verify(seed, deps, ticks)
    q = _advance_q(seed, deps, phase, ticks, early)
    jobs, result = fit(q, deps, phase, ticks, providers, cross_trained=cross_trained)
    receipts = staffing.phase_receipts(jobs, phase)
    register = {k: {"phase": phase[k]} for k in phase if ticks[k]}
    staffing.verify_receipts(receipts, jobs, register)
    delta = {k: (jobs[k].end - seed[k].end) / 2 for k in phase if ticks[k]}
    if (receipts != staffing.phase_receipts(seed, phase) or any(delta[k] > 0 for k in early)
            or any(q[k].owner != seed[k].owner for k in seed)
            or any(jobs[k] != seed[k] for k in phase if phase[k] not in ("Q", "R", "S"))):
        raise ValueError("invalid combined schedule")
    lag = max(delta, key=delta.get)
    r_day = receipts["R"]["receipt_ready_day"]
    q_before = max(seed[k].end for k in early)/2
    q_after = max(jobs[k].end for k in early)/2
    result.update(model="positive" if positive else "priced" if priced else "parent",
                  q_prior_day=q_before, q_input_day=q_after, q_earlier_days=q_before-q_after,
                  q_day=receipts["Q"]["receipt_ready_day"],
                  q_input_finish_days={k: jobs[k].end / 2 for k in sorted(early)},
                  inputs=inputs, input_finish_days={k: jobs[k].end / 2 for k in sorted(providers)},
                  r_day=r_day, workdays_until_r=r_day-result["input_day"],
                  same_phase_receipts=receipts == staffing.phase_receipts(seed, phase),
                  finish_day=max(j.end for j in jobs.values()) / 2,
                  owner_days=sum(ticks.values()) / 2, earlier=sum(v < 0 for v in delta.values()),
                  later=sum(v > 0 for v in delta.values()), largest_delay_days=delta[lag],
                  most_delayed=lag if delta[lag] > 0 else None,
                  assignment_time_unit="half-day", **context)
    return result, jobs, phase


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    mode = parser.add_mutually_exclusive_group()
    mode.add_argument("--price-interfaces", action="store_true")
    mode.add_argument("--positive", action="store_true")
    parser.add_argument("--five-owner", action="store_true", help="Compare the historical five-owner schedule")
    parser.add_argument("--cross-trained", action="store_true", help="Allow owner changes in the five-owner comparison")
    parser.add_argument("--json", action="store_true", help="Include assignments in working days or historical half-days")
    args = parser.parse_args(argv)
    try:
        result, jobs, phase = plan(args.price_interfaces, args.positive,
                                   cross_trained=args.cross_trained, five_owner=args.five_owner)
    except (OSError, ValueError) as error:
        parser.error(str(error))
    if args.json and result["model"] == "delivery":
        result["assignments"] = [dict(jobs[k], id=k) for k in sorted(jobs, key=lambda k: (jobs[k]["start"], k))]
    elif args.json:
        result["assignments"] = [dict(id=k, phase=phase.get(k), **asdict(jobs[k]))
                                 for k in sorted(jobs, key=lambda k: (jobs[k].start, k))]
    print(json.dumps(result, indent=2))


if __name__ == "__main__":
    main()
