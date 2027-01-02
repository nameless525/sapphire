#!/usr/bin/env python3
"""Reproduce release timing options from live M7 calendars without participant data.
Run from the kit root using python3 -ISB designs/release-study/study.py.
"""
import argparse
from fractions import Fraction
import json
from math import ceil, comb
from pathlib import Path
import sys

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import reviews
from reviews import cal, require
import m7_acceleration as model
import m7_delivery
import m7_qualification as qualification
from dispatch import dispatch

# Historical weekly comparisons on 59-day production. S pairs, H pairs, hours/week.
# Retain the old "current" key for reproducibility. It means four readers.
CASES = {
    "current": (2, 2, 20),
    "six_eight": (3, 4, 28),
    "same_intensity": (5, 9, 20),
    "buffered": (6, 10, 20),
    "smaller_team": (3, 6, 30),
    "sprint": (3, 13, 28),
}
PACES = [(10,10), (10,15), (10,20), (15,15), (20,20), (24,24), (25,25), (30,30)]
DISPATCH = {
    "primary": ("primary", "primary"),
    "relief_S": ("relief", "primary"),
    "relief_H": ("primary", "relief"),
    "relief": ("relief", "relief"),
}


def exposure(stage, affected_campaign=1, affected_short=0):
    """Conditional risk under exchangeable ordering, not a seed forecast.

    The sample is the first k if both arms occur. Otherwise take the first k-1
    of that arm and the first of the other. This preserves the actual order
    after the mandatory picks, unlike reshuffling after removing two cells.
    """
    campaigns = len(cal.m7_campaign.template(stage)["runs"]) - affected_campaign
    life = cal.m7_life.template(stage)["runs"]
    other = len(life) - affected_short
    long = sum(r["study"] == "continuity" for r in life)
    require(campaigns > 0 and other >= long and affected_campaign >= 0
            and 0 <= affected_short <= len(life)-long, "requires two remaining arms")
    u = campaigns + other
    size = min(u, max(2, ceil(u / 8)))
    prob = Fraction()
    dist = {}
    for n in range(max(0, size - campaigns), min(size, other)+1):
        p = Fraction(comb(other, n)*comb(campaigns, size-n), comb(u, size))
        taken = min(size-1, max(1, n))
        dist[taken] = dist.get(taken, Fraction()) + p
        prob += p * (1 - Fraction(comb(other-long, taken), comb(other, taken)))
    require(sum(dist.values()) == 1 and 0 <= prob <= 1, "sample distribution")
    return dict(unaffected=u, sample=size, repeat=affected_campaign + affected_short + size,
                continuity_fraction=str(prob), continuity_probability=float(prob),
                sampled_life={k: float(p) for k,p in dist.items()})


def ratings(stage, low_rate):
    """Illustration only. All other scores assumed >=4 and draws iid."""
    runs = cal.m7_campaign.template(stage)["runs"] + cal.m7_life.template(stage)["runs"]
    weights = [1.]
    total = 0
    for run in runs:
        hours = [r["hour"] for r in run["intervals"]]
        size = 2*len(hours)
        total += size
        eligible = 2 * sum(h != 100 for h in hours[:-1])
        zero = (1-low_rate)**size
        one = eligible * low_rate * (1-low_rate)**(size-1)
        weights = [p*zero + q*one for p,q in zip(weights+[0.], [0.]+weights)]
    allowed = total * cal.m7_campaign.LOW_PERCENT // 100
    pooled = sum(comb(total,n)*low_rate**n*(1-low_rate)**(total-n) for n in range(allowed+1))
    return dict(entries=total, allowed=allowed, count_only=pooled, all_score_rules=sum(weights[:allowed+1]))


def reserve(report, name):
    a,b,cap = CASES[name]
    result = {}
    for stage,pairs in (("S",a),("H",b)):
        r = report["rosters"][str(pairs)][stage]
        script, human = r["script_peak_hours"], r["human_peak_hours"]
        result[stage] = dict(pairs=pairs, hours=cap, script_hours=script, human_hours=human,
                             script_weeks=ceil(script/cap), human_weeks=ceil(human/cap),
                             extra_human_hours=ceil(human/cap)*cap-human)
    return result


def daily_plan(assignments, choices):
    result = {}
    for stage, choice in zip("SH", choices):
        wave = assignments[stage][choice]
        result[stage] = dict(dispatch=choice, pairs=len(wave["human_pairs"]), hours=20,
                             script_readers=len(wave["script_readers"]),
                             script_weeks=wave["script_days"]/5, human_weeks=wave["human_days"]/5,
                             reserved_hours=wave["reserved_hours"])
    return result


def elapsed(plan, rates, lag, engineering):
    if lag not in (1,2) or len(rates) != 2 or any(r < 1 or r > 40 for r in rates):
        raise ValueError("Use 1 or 2 weeks and two positive pacing caps up to 40.")
    return round(engineering + sum(
        plan[s]["script_weeks"] + max(10,ceil(300/c)) + lag + plan[s]["human_weeks"]
        for s,c in zip("SH",rates)), 3)


def timing(data, plan, rates, lag, machines=24, throughput=1, ballot_minutes=3,
           extra_devices=0, panel_hours=20, gap=0, witness=0.0, animation_tail=0.0,
           signatures=0.0, serial_days=43.8, route_delay=0.0):
    """Illustrative overlap. gap adds pre-play work per wave.
    All delays are elapsed weeks unless otherwise indicated. Independent pools.
    """
    if (type(machines) is not int or machines < 1 or throughput <= 0 or panel_hours <= 0
            or type(extra_devices) is not int or extra_devices < 0
            or min(ballot_minutes,gap,witness,animation_tail,signatures,serial_days,route_delay) < 0):
        raise ValueError("Invalid capacity or delay")
    elapsed(plan, rates, lag, sum(data.values())/5)
    out = {}
    now = 0
    for stage, rate in zip("SH",rates):
        now += data["before_S_days" if stage=="S" else "after_signed_S_days"]/5
        controls = ceil(24/machines) * 100 / (168 * throughput)
        row = plan[stage]
        pre = controls + row["script_weeks"] + gap
        finish_play = pre + max(10, ceil(300/rate))
        post = finish_play + lag + witness + row["human_weeks"]
        route = route_delay + (13200+1320*extra_devices)*ballot_minutes/(60*5*panel_hours)
        paths = dict(S108=post, route=route, motion=finish_play+animation_tail, soak=serial_days/7)
        finish = now + max(paths.values()) + signatures
        out[stage] = dict(seal_week=now, first_play_week=now+pre, through_play_week=now+finish_play,
                          ready_week=finish, paths_from_seal=paths, controlling=max(paths, key=paths.get))
        now = finish
    return out


def comparison(delivery, legacy):
    """Hold the active package splits and all checks fixed, vary only content lag and paired seats."""
    study = model.Study(51)
    options = []
    for seats in (model.LEGACY_PAIRS, (6,7,7,2,4), (6,8,7,1,4)):
        plan = study.solve(model.paired(seats), "pilot", 1, model.approved(study))
        late = [p for p,r in plan["receipts"].items()
                if r["receipt_ready_day"] > delivery["receipts"][p]["receipt_ready_day"]]
        later = [p for p,r in plan["receipts"].items()
                 if r["receipt_ready_day"] > legacy["receipts"][p]["receipt_ready_day"]]
        options.append(dict(pair_counts=seats, later_than_historical=later,
                            scheduled_days=plan["days"], path=plan["path"],
                            effort=plan["effort"], capacity=plan["slot_days"], later_than_active=late,
                            AK15=plan["jobs"]["AK15"][2]/2, PX5=plan["jobs"]["PX5"][2]/2,
                            receipts=plan["receipts"]))
    return options


def build():
    report = reviews.report(tuple(range(1,27)), (20,25,28,30,35))
    work = report["engineering_days"]
    delivery = m7_delivery.build()
    require(work == dict(before_S_days=174.5, after_signed_S_days=25.5)
            and report["review_person_hours"] == 1012, "rebase study")
    calendars = {model.CONTENT_DAYS: work}
    for days, seats in model.FALLBACK_PAIRS.items():
        study = model.Study(days)
        result = study.solve(model.paired(seats), "pilot", 1, model.approved(study))
        before = result["receipts"]["S"]["receipt_ready_day"]
        calendars[days] = dict(before_S_days=before, after_signed_S_days=result["days"]-before)
        if days == model.LEGACY_CONTENT_DAYS:
            legacy = result
    assignments = qualification.assignments()["waves"]
    plans = {k:daily_plan(assignments,v) for k,v in DISPATCH.items()}
    for days in model.FALLBACK_PAIRS:
        plans[f"fallback{days}"] = dict(plans["primary"], content_days=days)
    plans.update({k:dict(reserve(report,k), content_days=model.LEGACY_CONTENT_DAYS) for k in CASES})
    for plan in plans.values():
        plan.setdefault("content_days", model.CONTENT_DAYS)
        if "dispatch" in plan["S"]:
            plan["standby_hours"] = qualification.FUNDED - sum(plan[s]["reserved_hours"] for s in "SH")
            require(plan["standby_hours"] >= 0, "review reservation exceeds funding")
    scenarios = []
    for rates in PACES:
        for name,plan in plans.items():
            calendar = calendars[plan["content_days"]]
            base = [elapsed(plan,rates,lag,sum(calendar.values())/5) for lag in (1,2)]
            if name == "current" and rates[0]==rates[1]:
                case = [cal.project(calendar,10,lag,continuity_hours=rates[0]) for lag in (1,2)]
                require(base==[cal.review_booking(c,20)["balanced_elapsed_weeks"] for c in case],
                        "historical comparison does not match calendar")
            if name in DISPATCH and rates[0]==rates[1] and rates[0] in qualification.PACES:
                require(base==qualification.path(delivery,rates[0],*DISPATCH[name])["release_weeks"],
                        "active comparison does not match qualification")
            extended = [timing(calendar,plan,rates,lag) for lag in (1,2)]
            scenarios.append(dict(plan=name,pace=rates,comparable=base,
                                  with_main_traces=[round(r["H"]["ready_week"],3) for r in extended],
                                  paths=extended))
    return dict(historical_assumptions=report["assumptions"], engineering=work,
                calendars=calendars, assignments=assignments,
                separated_assignments=dispatch(report['rosters']),
                rosters=report["rosters"], review_plans=plans, scenarios=scenarios,
                same_lock_one_campaign={s:exposure(s) for s in "SH"},
                ratings={str(r):{s:ratings(s,r) for s in "SH"} for r in (.005,.01,.02)},
                production=comparison(delivery,legacy))


def main():
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--json",action="store_true")
    args=parser.parse_args()
    data=build()
    if args.json:
        print(json.dumps(data,indent=2))
    else:
        print("Planning projections in weeks. All 58 histories, 4,237 hours and 1,012 review hours retained.")
        print("Additional waiting, independent approvals and failures can extend either comparison.")
        for r in data["scenarios"]:
            print(r["plan"].ljust(16),r["pace"],r["comparable"],"with main reference execution",r["with_main_traces"])
        for stage,p in data["same_lock_one_campaign"].items():
            print(stage, "conditional chance the sample includes Continuity", p["continuity_probability"])


if __name__=="__main__":
    main()

