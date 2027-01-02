#!/usr/bin/env python3
"""Conditional M7 production and engineering witnesses. No release credit.

Run from the kit root with python3 -ISB path/to/production.py [--json|--full].
All content times are relative to the signed local S107.Q checkpoint. Whole
writer and art tasks use the budgets in m7-campaign.md and m7-life-trials.md.
Identity, skill, key stability and the assignment of words, lines and assets
to stable batches still require a real pilot. Studio days cover English only.
"""
import argparse
from collections import Counter, defaultdict
import json
from pathlib import Path
import sys

for root in Path(__file__).resolve().parents:
    if (root / "designs/tools/m7_acceleration.py").is_file():
        break
else:
    raise RuntimeError("Run from the kit root")
sys.path.insert(0, str(root / "designs/tools"))
import m7_acceleration as model


# One token per writer. Characters are uninterrupted tasks in order. N = 12
# days per neighborhood, 6 practice, 4 situation, 3 fixture, 1 closure.
# The four handoffs can cover different amounts of writing and asset work.
# 27 sends two batches on day 12, and needs two studios and eight translators
# per target at peak. Each tuple gives cumulative release days, middle roster,
# and the exact writer queues. The roster order is 12 / 23 / 34 / 45 / 51.
PLANS = {
    59: ((10,20,30,40), (6,7,6,1,4),
         "433444344111 443446344 4434634441 4444444611 44N3434111 46444464 6446N1111 644N34111"),
    51: ((8,16,24,32), (6,7,6,3,4),
         "34344461 3443644 34N4411 4443461111 4444436 444446111 444446111 4464N 4N34411 64334441"),
    40: ((6,12,18,23), (6,9,8,2,4),
         "333N 4344311 434441 4344411 444441 444441 4446111 4646 4N41 63344 63444 644411 6444111 64N"),
    35: ((6,10,16,20), (7,9,8,2,4),
         "33N 343431 43N 444311 4443111 44441 444411 444411 4466 44N 464111 46431 4644 64431 6444 6444"),
    34: ((6,10,15,19), (7,9,8,2,4),
         "3446 34N 433411 43441 43N 443311 44431 444311 4444 44441 4446 446111 4464 46411 46411 4644 6N"),
    31: ((4,8,12,16), (7,10,9,2,4),
         "3444 43411 43411 43411 4344 436 44311 4433 4441 4441 4441 44411 446 446 446 446 4N 6431 646 N1 N1"),
    27: ((4,8,12,12), (7,10,9,2,5),
         "3341 3431 344 36111 434 4341 443 4431 444 444 444 444 444 444 444 461 461 4611 4611 641 641 641 N N N"),
}
EXTRA = {31: "NV2 NW2 OB5 PR2 PX1 UX11", 27: "BT2 NV2 NW2 OB5 PR2 PX1 ST3 ST8 UX11"}


def require(test, message):
    if not test:
        raise ValueError(message)


def production(days, full=False):
    releases, _, queues = PLANS[days]
    writers = queues.split()
    require(Counter("".join(writers)) == Counter({"N":3,"6":8,"4":40,"3":10,"1":16}),
            "Lost writing scope")
    # Separate author, asset, translation, recording and nine independent
    # locale-review lanes. IDs are local to their role and qualifications.
    if days >= 51:
        eight, four, artists, per_language = [5]*4, [4,4,4,5], 8, 2
    elif days == 40:
        eight, four, artists, per_language = [7,8,5,0], [2,0,4,11], 16, 3
    elif days >= 31:
        eight, four, artists, per_language = [7,8,5,0], [1,0,4,12], 17, 4
    else:
        eight, four, artists, per_language = [10,10,0,0], [0,0,8,9], 27, 8
    staff = dict(writing=len(writers), art=artists, translation=8*per_language,
                 review=9, studio=2 if days==27 else 1)
    free = {k:[0]*v for k,v in staff.items()}
    bookings = []
    loads = Counter()
    def book(role, batch, earliest, duration, eligible=None):
        slots = free[role]
        person = min(range(len(slots)) if eligible is None else eligible, key=slots.__getitem__)
        start = max(slots[person], earliest)
        end = slots[person] = start + duration
        bookings.append((role,person+1,batch+1,start,end))
        loads[role] += duration

    writing = [0]*4
    for person, queue in enumerate(writers):
        for item in queue:
            duration = 12 if item=="N" else int(item)
            end = free["writing"][person]+duration
            batch = next(j for j,ready in enumerate(releases) if end<=ready)
            if days==27 and batch==2 and writing[2]>=72:
                batch = 3
            writing[batch] += duration
            book("writing",batch,0,duration,[person])
    # Twenty 8-day tasks (12 locations, 5 phenomena, 3 states) plus
    # seventeen 4-day tasks (8 characters, 3 sound sets, 6 variants).
    require((sum(eight),sum(four))==(20,17), "Lost art scope")
    for b,day in enumerate(releases):
        for duration in [8]*eight[b]+[4]*four[b]:
            book("art",b,day,duration)
        for locale in range(8):
            team = range(locale*per_language,(locale+1)*per_language)
            for _ in range(16):  # 16 x 1,500 words per target per batch
                book("translation",b,day,1,team)
        book("studio",b,day,4)   # 400 accepted English lines per batch
    done = max(max(lane) for lane in free.values())
    for locale in range(9):
        book("review", -1, done, 11, [locale])
    require(done+11 == days, f"Production overrun {days} {free}")
    require(loads == dict(writing=290, art=228, translation=512, review=99, studio=16),
            "Production effort changed")
    counts = [Counter() for _ in range(days)]
    taken = set()
    for role,person,b,start,end in bookings:
        if role == "writing":
            require(end<=releases[b-1], "Late writing")
        elif role == "review":
            require(start>=done and end-start==11, "Short review")
        else:
            require(start>=releases[b-1], "Unreleased asset")
        for d in range(start,end):
            key = role,person,d
            require(key not in taken, "Production overlap")
            counts[d][role] += 1
            taken.add(key)
    people = [sum(c.values())-c["studio"] for c in counts]
    result = dict(days=days, handoffs=releases, writer_days=writing,
                  asset_days=[8*u+4*v for u,v in zip(eight,four)],
                  asset_units_8d=eight, asset_units_4d=four, review_start=done,
                  staff=staff, effort=loads, daily_peak_people=max(people),
                  daily_mean_people=round(sum(people)/days,2),
                  peak_studios=max(c["studio"] for c in counts),
                  last_day={k:max(v) for k,v in free.items()})
    if full:
        result.update(writer_lanes=writers, daily_load=counts, bookings=bookings,
                      columns=["role","slot","batch (0 for review)","start","end"])
    return result


def engineering(index, days, active, previous, checks, full=False):
    study = model.Study(days,index)
    counts = PLANS[days][1]
    splits = model.approved(study)
    extra = EXTRA.get(days,"").split()
    splits.update({k:study.candidates[k] for k in extra})
    # solve() runs the independent m7_acceleration_audit on every assignment.
    plan = study.solve(model.paired(counts), "pilot", charge=1, custom=splits)
    jobs, receipts = plan["jobs"], plan["receipts"]
    require(len(jobs)==486 and len(index.packages)==411 and sum(map(len,index._edges.values()))==2707,
            "Rebase the graph")
    require(receipts.keys()==active["receipts"].keys() and len(receipts)==20, "Rebase receipts")
    for p,r in receipts.items():
        require(r["receipt_ready_day"]<=previous["receipts"][p]["receipt_ready_day"], "Late receipt "+p)
    if days==model.CONTENT_DAYS:
        require(receipts==active["receipts"], "Rebase active receipts")
        for k, (lead,a,b,side,third) in jobs.items():
            prev = active["jobs"][k]
            require((lead,a/2,b/2)==(prev["lead"],prev["start"],prev["end"]) and
                    [s for s in (side,third) if s]==[x["slot"] for x in prev["helpers"]],
                    "Rebase active jobs")
    # With 27 days something else than content is longest, a day and a half longer than the formula gives.
    require(plan["production_start"]==103.5 and plan["production_ready"]==jobs["LC8"][1]/2 and
            plan["floor"]==plan["path"]==plan["days"]==max(195,166+days),
            "Schedule no longer hits the precedence bound")
    dates = {p:r["receipt_ready_day"] for p,r in receipts.items()}
    later_integrations = [p for p,r in receipts.items() if
        r["integration_finish_day"]>previous["receipts"][p]["integration_finish_day"]]
    require(not later_integrations, "Later integration " + str(later_integrations))
    providers = {}
    for sid,phases in [("S120","Q"),("S44","OPQ"),("S47","PQR"),("S86","R")]:
        for p in phases:
            ends = {k:jobs[k][2]/2 for k,x in checks[sid].items() if p in x["roles"]}
            providers[sid+"."+p] = max(ends.values())
    # Illustrative stress, not assessed service times. Wait for the full
    # integrated checkpoint and prior signatures, then run on independent rigs.
    # 9/4 working days approximate 12/4.38 calendar days at 5/7 availability,
    # rounded upward. A live calendar needs start weekdays and real holidays.
    stress = {}
    signed = 0
    for p in dates:
        if p=="H":
            break
        guards = {"L":1, "O":9, "P":max(9,4), "Q":max(9,4,10), "R":4}
        signed = max(dates[p],signed)+guards.get(p,0)
        stress[p] = signed
    work = model.tasks(index, True, splits, 1)
    spans = defaultdict(list)
    for k,(lead,a,b,side,third) in jobs.items():
        stage = model.stage(index.phase[k])
        _,offset,s,t = work[k]
        spans[stage,lead].append((a,b))
        for slot,length in ((side,s),(third,t)):
            if length:
                spans[stage,slot].append((a+offset,a+offset+length))
    booked = sum(max(b for a,b in v)-min(a for a,b in v) for v in spans.values())/2
    middle = [u for (stage,_),v in spans.items() if stage=="B" for u in v]
    activity = Counter(t for a,b in middle for t in range(a,b))
    require(sum(b-a for v in spans.values() for a,b in v)/2==plan["effort"],"Effort mismatch")
    result = dict(days=plan["days"], before_S_days=dates["S"], after_signed_S_days=dates["H"]-dates["S"],
                  middle_counts=counts, splits=len(splits), extra=extra, effort=plan["effort"],
                  capacity=plan["slot_days"], booked_days=booked, receipts=dates,
                  later_integrations=later_integrations, precedence=plan["path"],
                  peak_middle=max(activity.values()),
                  average_middle=round(sum(activity.values())/(2*(dates["S"]-dates["A"])),2),
                  provider_finish=providers, stress_days=stress, stress_slip=stress["S"]-dates["S"],
                  job_days={k:(jobs[k][1]/2,jobs[k][2]/2) for k in
                            ["LC0","ED7","GK0","LC8","LC9","AK15","AK20"]})
    if full:
        result["witness"]=plan
    return result


def build(full=False):
    active = json.loads((root/"designs/m7-manifest.json").read_text(encoding="utf-8"))["delivery"]
    packages, _, scenarios, _, exits = model.m7.parse()
    checks = model.m7.scenario_receipts(packages,scenarios,exits)
    study = model.Study(0)
    floors = {}
    for mode,splits in [("active",model.approved(study)), ("all",study.candidates)]:
        work = model.tasks(study.index, True, splits, 1)
        floors[mode] = sum(max(n.timing(work)[0].values()) for n in study.net.values())/2
    require(floors==dict(active=200,all=181), "Rebase engineering paths")
    ref = model.Study(model.LEGACY_CONTENT_DAYS,study.index)
    previous = ref.solve(model.paired(model.LEGACY_PAIRS), custom=model.approved(ref))
    return dict(no_content_paths=floors, cases=[dict(production=production(d,full),
                engineering=engineering(study.index,d,active,previous,checks,full)) for d in PLANS])


if __name__=="__main__":
    parser=argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--full", action="store_true", help="JSON including every booking and job")
    parser.add_argument("--json", action="store_true")
    args=parser.parse_args()
    report=build(args.full)
    if args.json or args.full:
        print(json.dumps(report, indent=2))
    else:
        print("content  middle  splits  S-day  eng-days  booked  prod-peak  stress-slip")
        for row in report["cases"]:
            c,e=row["production"],row["engineering"]
            print(f"{c['days']:7} {sum(e['middle_counts']):7} {e['splits']:7} {e['before_S_days']:6} "
                  f"{e['days']:9} {e['booked_days']:7} {c['daily_peak_people']:10} {e['stress_slip']:12}")
