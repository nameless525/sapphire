#!/usr/bin/env python3
"""Exact S108 review reservations. Run from the Sapphire research root.

    python3 -ISB designs/release-study/reviews.py --pairs 2 4 6 10 13 --hours 20 28 30 35
    python3 -ISB designs/release-study/reviews.py --pairs 6 --hours 30 --json

Planning only. The assignment IDs are roles, not evidence of booked staff.
"""
import argparse
from collections import Counter
from fractions import Fraction
from functools import cache
import json
if __package__:
    from . import m7_campaign, m7_life, m7_trial_calendar as cal
else:
    import m7_campaign
    import m7_life
    import m7_trial_calendar as cal

PAIRS = (2, 3, 4, 5, 6, 7, 8, 9, 10, 12, 13, 16, 18, 26)
HOURS = (20, 28, 30, 35)
RULES = [
    "Planning only. Four H ML Android units, 10 active h/player/week, recall at 7 or 14 days.",
    "Each stage requires a seal, controls and independent script review before enrollment.",
    "Start human review only after all recalls and joint packet admission. Keep both arms and every history intact.",
    "Two distinct qualified reviewers per history. Verify languages, training and independence before assigning.",
    "Hide ratings for recall matching. Record separate decisions before reconciliation. Keep unresolved evidence open.",
    "Both signed S108 decisions and signed S125 after Exits 63–64 and independent animation review precede H work.",
    "Seal the final candidate after L36 and repeat with fresh participants. Preserve all clocks, rubrics and rerun rules.",
    "Allow work to span weeks with the same readers. Round each of four reservations upward separately.",
    "Rate sensitivity divides exact peak hours by h/week with no idle time. It is not an appointment schedule.",
    "Add actual control execution, packet admission, animation, breaks, adjudication, signatures, retries and other waits.",
]


def require(ok, message):
    if not ok:
        raise ValueError(message)


def ceildiv(n, d):
    return (n + d - 1) // d


def inventory(stage, wave):
    campaign = m7_campaign.template(stage)
    life = m7_life.template(stage)
    scripts = [f'{stage}/script/{r["route"]}/{r["magic"]}' for r in campaign["scripted"]]
    costs = {f'{stage}/campaign/{r["route"]}/{r["magic"]}': 11 for r in campaign["runs"]}
    costs.update({f'{stage}/life/{r["study"]}/{r["replicate"]}': len(r["intervals"]) + 1
                  for r in life["runs"]})
    require(len(scripts) == len(set(scripts)) == 24, "script matrix changed")
    require(len(costs) == len(campaign["runs"]) + len(life["runs"])
            and costs.keys() == wave["slots"].keys(), "history roster changed")
    for key, slot in wave["slots"].items():
        active = sum(hours for _, hours in slot["play_week_hours"])
        require(costs[key] == (1 + ceildiv(active, 25) if "/life/" in key else 11),
                "checkpoint cost differs from calendar")
    require(2 * sum(costs.values()) + 4 * len(scripts) == wave["review_hours"],
            "person-hours differ from live calendar")
    return scripts, costs


def pack(costs, pairs):
    """Try every integer peak from a valid lower bound. Only equal-capacity bins are interchangeable."""
    jobs = sorted(costs, key=lambda key: (-costs[key], key))
    sizes = [costs[key] for key in jobs]
    lower = max(ceildiv(sum(sizes), pairs),
                max(size * ceildiv(i, pairs) for i, size in enumerate(sizes, 1)))

    @cache
    def fit(i, free):
        if i == len(jobs):
            return ()
        for j, space in enumerate(free):
            if space < sizes[i] or (j and space == free[j - 1]):
                continue
            rest = free[:j] + free[j+1:] + (space - sizes[i],)
            tail = fit(i + 1, tuple(sorted(rest)))
            if tail is not None:
                return (j,) + tail
        return None

    for peak in range(lower, sum(sizes) + 1):
        choices = fit(0, (peak,) * pairs)
        if choices is not None:
            break
    fit.cache_clear()
    # Replay the selected bins with stable identities. Each pair member reads every named job.
    assignments = [[] for _ in range(pairs)]
    remaining = [(peak, i) for i in range(pairs)]
    for key, j in zip(jobs, choices):
        room, pair = remaining.pop(j)
        assignments[pair].append(key)
        remaining.append((room - costs[key], pair))
        remaining.sort()
    require(sorted(k for group in assignments for k in group) == sorted(jobs),
            "history lost or duplicated")
    loads = [sum(costs[k] for k in group) for group in assignments]
    require(max(loads) == peak and sum(loads) == sum(sizes), "invalid packing")
    return assignments, loads


def roster(stage, wave, pairs, readers):
    scripts, costs = inventory(stage, wave)
    assignments, loads = pack(costs, pairs)
    staff = [[f"P{i+1:02}{suffix}" for suffix in "AB"] for i in range(pairs)]
    individuals = [r for pair in staff for r in pair]
    pre = {r: [] for r in individuals}
    # One four-hour assignment per script in m7-campaign.md and m7_trial_calendar._verify_review.
    # A second full reader is an optional additional reservation.
    for i, key in enumerate(scripts):
        for reviewer in (staff[i % pairs] if readers == 2 else [individuals[i % (2*pairs)]]):
            pre[reviewer].append(key)
    require(all(len(keys) == len(set(keys)) for keys in pre.values())
            and Counter(k for keys in pre.values() for k in keys) == Counter({k: readers for k in scripts}),
            "script coverage")
    script_peak = 4 * max(map(len, pre.values()))
    require(script_peak == 4 * ceildiv(len(scripts) * readers, 2 * pairs), "script peak")
    rows = [dict(reviewers=pair, histories=group, hours_each=hours)
            for pair, group, hours in zip(staff, assignments, loads)]
    return dict(script_peak_hours=script_peak, human_peak_hours=max(loads),
                review_person_hours=4 * len(scripts) * readers + 2 * sum(loads),
                scripts_by_reviewer=pre, human_pairs=rows, hours_each_by_history=costs)


def report(pairs, hours, readers=1):
    work = cal.engineering()
    cases = [cal.project(work, 10, lag, stagger=4) for lag in (1, 2)]
    for case in cases:
        cal.verify_booking(case)
    base = [Fraction(str(c["elapsed_weeks"])) for c in cases]
    active = cases[0]["person_hours"]
    reserved = cases[0]["observer_reservation"]["person_hours_including_holds"]
    rosters, results = {}, []
    for p in pairs:
        require(type(p) is int and 1 <= p <= 44, "pairs must be in 1..44")
        s, h = (roster(stage, cases[0][stage], p, readers) for stage in ("S", "H"))
        rosters[str(p)] = dict(S=s, H=h)
        peaks = [s["script_peak_hours"], s["human_peak_hours"], h["script_peak_hours"], h["human_peak_hours"]]
        for cap in hours:
            require(type(cap) is int and 1 <= cap <= 40, "hours must be in 1..40")
            weeks = [ceildiv(v, cap) for v in peaks]
            total = [float(b + sum(weeks)) for b in base]
            rate = [round(float(b + Fraction(sum(peaks), cap)), 6) for b in base]
            if p == 2 and readers == 1:
                check = [cal.review_booking(c, cap)["balanced_elapsed_weeks"] for c in cases]
                require(total == check, "two-pair duration differs from live calendar")
            results.append(dict(pairs=p, hours=cap, peak_hours=peaks, whole_weeks=weeks,
                                added_weeks=sum(weeks), elapsed_weeks=total, rate_only_elapsed_weeks=rate))
    original = sum(cases[0][stage]["review_hours"] for stage in ("S", "H"))
    review = sum(row["review_person_hours"] for row in rosters[str(pairs[0])].values())
    return dict(assumptions=RULES, engineering_days=work, script_readers=readers,
                base_weeks=list(map(float, base)), review_person_hours=review,
                person_hours=active + review - original, reserved_person_hours=reserved + review - original,
                phase_order=["S scripts", "S histories", "H scripts", "H histories"],
                scenarios=results, rosters=rosters)


def main():
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument("--pairs", nargs="+", type=int, default=PAIRS)
    cli.add_argument("--hours", nargs="+", type=int, default=HOURS)
    cli.add_argument("--script-readers", type=int, choices=(1, 2), default=1)
    cli.add_argument("--json", action="store_true", help="include assignments and loads")
    args = cli.parse_args()
    try:
        data = report(args.pairs, args.hours, args.script_readers)
    except ValueError as e:
        cli.error(str(e))
    if args.json:
        print(json.dumps(data, indent=2))
        return
    print(*RULES, sep="\n")
    print(f"Script readers {args.script_readers}, review {data['review_person_hours']} h, "
          f"active incl. review {data['person_hours']} h, reserved {data['reserved_person_hours']} h")
    print("Phase order  " + " / ".join(data["phase_order"]))
    print("Pairs  h/wk  Peak hours       Whole weeks  +wk   Total weeks   Rate only")
    for row in data["scenarios"]:
        peak, weeks = ("/".join(map(str, row[k])) for k in ("peak_hours", "whole_weeks"))
        a, b = row["elapsed_weeks"]
        c, d = row["rate_only_elapsed_weeks"]
        print(f"{row['pairs']:5}  {row['hours']:4}  {peak:<15}  {weeks:<11}  {row['added_weeks']:3}   "
              f"{a:.1f}–{b:.1f}   {c:.3f}–{d:.3f}")


if __name__ == "__main__":
    main()
