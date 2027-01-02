#!/usr/bin/env python3
"""Research-only release comparisons and a separate weekday service replay."""
import argparse
import json
from math import ceil
from pathlib import Path
import sys

ROOT = Path(__file__).resolve().parent
sys.path.insert(0, str(ROOT))
import cadence
import phase
import readers
import recall
import risk
import shifts
from production import build as production, require

DAY, WEEK = 86400, 604800
START = 9*3600  # Monday, week one


def project(days, eng, rate, booking, advanced=False):
    """Same week normalization as the current M7 comparison. No wait allowances."""
    scripts, read_s, script_h, read_h = booking['read_days']
    pre, post = eng['before_S_days'], eng['after_signed_S_days']
    play = max(10, ceil(300/rate))
    s = [round((pre + scripts + read_s)/5 + play + lag, 2) for lag in (1, 2)]
    h = [round(t + ((5 if advanced else post) + script_h + read_h)/5 + play + lag, 2)
         for t, lag in zip(s, (1, 2))]
    return dict(production_days=days, pace=rate, pre_S=pre/5, advanced=advanced,
                play_weeks=play, signed_S=s, release=h, with_main=[round(t+200/168,2) for t in h])


def morning(t, monday=False):
    day, time = divmod(t, DAY)
    day += time > START
    while day % 7 >= (1 if monday else 5):
        day += 1
    return day*DAY+START


def work(t, days):
    # Whole-day reservations start on a fresh weekday. A final half-day ends at 13.
    require(days >= 0 and days*2 == int(days*2), 'workday units')
    while days > 0:
        t = morning(t) + int(min(days,1)*8*3600)
        days -= 1
    return t


def stamp(t):
    return round((t-START)/WEEK, 4)


def wall(eng, booking, waves, rate, lag, *, gap=1, annotators=2, advanced=False, reserves=None):
    """Separate from project(). gap = uncovered weekdays at each of 3 points per seal.
    All times UTC seconds after a Monday midnight. First active play always on Monday.
    """
    require(annotators in (1,2) and type(gap) is int and gap >= 0, 'lane parameters')
    t = START
    route = {}
    for i, stage in enumerate('SH'):
        row = waves[stage, rate, 1 if reserves else lag]
        front, back = booking['read_days'][2*i:2*i+2]
        build = work(t, (5 if advanced else eng['after_signed_S_days']) if i else eng['before_S_days'])
        seal = build+1
        references = seal+100*3600
        scripts = work(references+1, front)
        play = morning(work(scripts+1, gap)+1, monday=True)
        def end(name, weeks):
            h, m = map(int, row['last_'+name+'_end_utc'].split(':'))
            return (play-START + (weeks-1)*WEEK + (row['last_'+name+'_day']-1)*DAY +
                    h*3600+m*60)
        last = end('play', row['play_weeks'])
        recall = end('recall', row['through_recall'])
        require(reserves or recall-last == lag*WEEK+1800, 'last recall moved')
        if reserves:
            by_stage = reserves[stage]
            last = play-START + (by_stage['last_first_minute']-7*1440-60)*60
            recall = play-START + by_stage['last_'+lag+'_minute']*60
        admitted = work(recall+1, gap)
        read = work(admitted+1, back)
        # This deliberately waits for all captures, then starts blind judging
        # on the next service day after the independent classification pass.
        classify = work(last+1, ceil((160,640)[i]*5/(240*annotators)))
        motion = work(classify+1, ceil((130,580)[i]*3/(240*5)))
        panel = work(seal+1, ceil(13200*3/(240*5)))
        soak = seal+round(43.8*DAY)
        lanes = dict(history=read, motion=motion, route=panel, soak=soak)
        signed = work(max(lanes.values())+1, gap)
        route[stage] = dict(controls=max(lanes, key=lanes.get),
                            weeks={k:stamp(x) for k,x in dict(seal=seal, references=references,
                              scripts=scripts, play_start=play, played=last, recall=recall,
                              admitted=admitted, **lanes, signed=signed).items()})
        t = signed+1
    return dict(weeks=round((signed-START)/WEEK, 2), stages=route)


def build():
    src = json.loads((ROOT.parents[1]/'m7-manifest.json').read_text())['qualification']
    require(len(src['gates']) == 20 and src['default_hours'] == 10 and
            all(r['status'] == 'open' for r in src['gates'].values()), 'recheck release status')
    data = production(True)
    migration = phase.build(data['cases'])
    movable = {x['production_days'] for x in migration}
    calendars = cadence.build()['waves']
    waves = {(w['stage'], w['continuity_hours'], w['recall_days']//7):w for w in calendars}
    staff = readers.options()
    protected = recall.build()
    for r in protected:
        del r['bookings']
    results = []
    for c in data['cases']:
        prod, eng = c['production'], c['engineering']
        del eng['witness']
        for key in ('bookings', 'columns', 'writer_lanes', 'daily_load'):
            del prod[key]
        for rate in risk.CALENDAR:
            for name, booking in staff.items():
                for advanced in ([False,True] if prod['days'] in movable else [False]):
                    row = project(prod['days'],eng,rate,booking,advanced)
                    row['readers'] = name
                    if rate in cadence.PATTERNS:
                        for variant, gap, n in [('weekday',0,2), ('allowance',1,2), ('single',1,1)]:
                            row[variant] = [wall(eng,booking,waves,rate,lag,gap=gap,
                                                annotators=n,advanced=advanced) for lag in (1,2)]
                    if rate in (20,24,25):
                        for mode in (['protected','flex'] if rate==24 else ['protected']):
                            options = {s:next(r for r in protected if r['stage']==s and
                                       r['rate']==rate and (not r['lost'] if mode=='protected'
                                       else sum(map(len,r['lost'].values()))==3*(i+1)))
                                       for i,s in enumerate('SH')}
                            row[mode] = [wall(eng,booking,waves,rate,which,advanced=advanced,
                                             reserves=options) for which in ('first','backup')]
                    if not advanced and prod['days']==34 and name=='expanded' and rate in (10,15,20,24,25):
                        baseline = src['cases'][str(rate)]
                        require(row['release'] == baseline['release_weeks'] and
                                row['with_main'] == baseline['with_reference_execution'] and
                                row['signed_S'] == baseline['milestone_weeks']['S.SIGN'], 'baseline drift')
                    results.append(row)
    mix = [(p, risk.weekend(.02, p)) for p in (0,.02,.05,.10,.20)]
    horizons = [(rate,w,risk.at_horizon(rate,w,.02)) for rate in (20,24,25,30)
                for w in range(10,17)]
    return dict(research=True, comparisons=results, production=data, phase=migration,
                weekend_loss_and_fit=mix, pace_weeks_and_fit=horizons,
                attendance=risk.build(), appointments=calendars,
                rosters=staff, shift_test=shifts.report(), protected=protected)


if __name__ == '__main__':
    cli = argparse.ArgumentParser(description=__doc__)
    cli.add_argument('--json', action='store_true')
    args = cli.parse_args()
    data = build()
    if args.json:
        print(json.dumps(data, indent=2))
    else:
        print('Content days | read roster | pace | move L32–35 | comparison | weekday | with gaps | single annotator')
        for r in data['comparisons']:
            if r['production_days'] in (59,40,34,27) and r['pace'] >= 20 and (
                    r['readers'] in ('current','expanded') or r['pace']==20):
                clocks = [[t['weeks'] for t in r[name]] for name in ('weekday','allowance','single')]
                print(int(r['production_days']),r['readers'],r['pace'],r['advanced'],r['release'],*clocks)

