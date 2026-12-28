#!/usr/bin/env python3
"""Alternate interview rosters with a spare appointment for every first recall.

Replace the entire endpoint interview roster when using one of these plans.
Use the reserve only for a miss before contact. Keep the first answer, stop or
failure. Rebook from the real last active second before relying on any change.
"""
import argparse
from collections import Counter, defaultdict
from itertools import product
import json
from pathlib import Path
import sys

if __package__:
    from . import m7_continuity as cadence
else:
    if __name__ == '__main__' and sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_continuity as cadence

at, check = cadence.at, cadence.check
DAY = 1440


def schedule(stage, rate, missed=None):
    """Rebuild the play calendar before testing alternate interview coverage."""
    slots = cadence.plan(stage, rate, missed)
    base = cadence.interviews(stage, rate, slots, 1)
    cadence.verify(stage, rate, 1, slots, base)
    return reserve(slots, base)


def reserve(slots, base):
    """Keep checkpoint times and assign both recall holds to the same staff pool."""
    jobs = []
    for key, rows in base.items():
        for w, d, t, _, length, hour in rows:
            if hour:
                jobs.append((at(w, d, t), key, length, f'hour {hour}'))
        end = at(*slots[key]['sessions'][-1][:3]) + 60
        primary = end + 7*DAY + 30
        backup = primary + 2*DAY
        while backup//DAY % 7 >= 5:
            backup += DAY
        jobs.extend([(primary, key, 30, 'first'), (backup, key, 30, 'reserve')])
    daily, weekly, finish = Counter(), Counter(), Counter()
    days, bookings = defaultdict(set), []
    for t, key, length, role in sorted(jobs):
        day, week = t//DAY, t//(7*DAY)
        # Open a new seat only when all earlier seats are occupied or capped.
        person = next(i for i in range(1, len(finish)+2)
                      if finish[i] <= t and daily[day,i]+length <= 300
                      and weekly[week,i]+length <= 480 and len(days[week,i] | {day}) <= 5)
        finish[person] = t+length
        daily[day,person] += length
        weekly[week,person] += length
        days[week,person].add(day)
        bookings.append([t, person, length, key, role])
    return verify(slots, base, bookings)


def verify(slots, base, bookings):
    """Replay both holds together against a verified checkpoint calendar."""
    daily, weekly, days = Counter(), Counter(), defaultdict(set)
    busy, calls = set(), {}
    check(slots.keys() == base.keys() and slots, 'recall histories')
    for entry in bookings:
        check(isinstance(entry, list) and len(entry) == 5
              and all(type(x) is int for x in entry[:3])
              and all(isinstance(x, str) for x in entry[3:]), 'booking fields')
        t, i, n, k, role = entry
        day, minute = divmod(t, DAY)
        check(k in slots and (k, role) not in calls and i > 0 and n in (15, 30), 'entry')
        check(day >= 0 and 540 <= minute and minute+n <= 1020 and minute%15 == 0, 'service hours')
        daily[day,i] += n
        weekly[day//7,i] += n
        days[day//7,i].add(day)
        for x in range(t, t+n, 15):
            check((i, x) not in busy, 'overlap')
            busy.add((i, x))
        calls[k,role] = t,n
    check(len(bookings) == sum(len(v)+1 for v in base.values()), 'reservations')
    check(max(daily.values()) <= 300 and max(weekly.values()) <= 480
          and max(map(len, days.values())) <= 5, 'interviewer hours')
    for k, rows in base.items():
        for w, d, t, _, length, hour in rows:
            if hour:
                check(calls.get((k, f'hour {hour}')) == (at(w, d, t), length), 'checkpoint')
        end = at(*slots[k]['sessions'][-1][:3]) + 60
        first = end + 7*DAY + 30
        # Monday is day zero. Roll Saturday and Sunday holds to Monday.
        weekday = (first//DAY + 2) % 7
        reserve = first + (2 + {5: 2, 6: 1}.get(weekday, 0))*DAY
        check(calls.get((k, 'first')) == (first, 30)
              and calls.get((k, 'reserve')) == (reserve, 30)
              and reserve+30 < end+14*DAY, 'recall window')
    return dict(interviewers=len({i for _,i in weekly}), hours=sum(weekly.values())/60,
                peak_week_minutes=max(weekly.values()), peak_day_minutes=max(daily.values()),
                last_first_minute=max(t+n for (_,r),(t,n) in calls.items() if r == 'first'),
                last_backup_minute=max(t+n for (_,r),(t,n) in calls.items() if r == 'reserve'),
                bookings=bookings)


def variants(stage, rate, slots):
    """Cover every combination of final weekdays. Earlier misses require a fresh replay."""
    keys = sorted(k for k in slots if '/continuity/' in k)
    examples = []
    for losses in product(range(4 if rate == 24 else 1), repeat=len(keys)):
        # Move the last 0–3 occupied dates to the reserved days of week 13.
        lost = {k: list(range(76-n, 76)) for k,n in zip(keys, losses) if n}
        examples.append(dict(lost=lost, **schedule(stage, rate, lost)))
    return examples


def replay(stage, missed):
    """Rebook whole lost dates within the three-day reserve at 24 hours."""
    check(isinstance(missed, dict), 'expected a JSON object of lost dates')
    slots = cadence.plan(stage, 24, missed)
    endpoints = []
    for lag in (1, 2):
        calls = cadence.interviews(stage, 24, slots, lag)
        summary = cadence.verify(stage, 24, lag, slots, calls)
        endpoints.append(dict(summary, interviews=calls))
    protected = reserve(slots, endpoints[0]['interviews'])
    backup = len(slots)/2
    check(protected['hours'] == endpoints[0]['interview_hours_per_side'] + backup,
          'protected interview hours')
    remaining = {k: 3-len(missed.get(k, [])) for k in slots if '/continuity/' in k}
    return dict(planning_only=True, stage=stage, continuity_hours=24, lost=missed,
                remaining_reserve_days=remaining, backup_hours=backup,
                interviewers_needed=max(r['interviewers'] for r in endpoints + [protected]),
                format=('Conditional replay only. Keep planned standby and verify real clocks. '
                        'Lost dates count Monday to Saturday from 1 through 78. '
                        'Sessions [week,weekday,UTC minute,observer] start in week 1, Monday=1. '
                        'Choose one complete interview roster. Endpoints use '
                        '[week,weekday,UTC minute,interviewer,minutes,checkpoint hour], 0 for recall. '
                        'Protected bookings use [UTC minute from first Monday midnight,interviewer,'
                        'minutes,history,purpose]. Use the reserve only for a miss before contact.'),
                slots=slots, endpoints=endpoints, protected=protected)


def unique_histories(pairs):
    check(len(dict(pairs)) == len(pairs), 'duplicate history')
    return dict(pairs)


def main():
    parser = argparse.ArgumentParser(description='Replay the conditional 24-hour calendar. ' + __doc__)
    parser.add_argument('stage', choices=('S', 'H'))
    parser.add_argument('--missed', default='{}', metavar='JSON',
                        help='Continuity keys and up to three unavailable Monday–Saturday dates '
                             'per player (1–78), e.g. {"S/life/continuity/1":[1,6,7]}')
    args = parser.parse_args()
    try:
        missed = json.loads(args.missed, object_pairs_hook=unique_histories)
        result = replay(args.stage, missed)
    except ValueError as exc:
        parser.error(str(exc))
    print(json.dumps(result, separators=(',', ':')))


if __name__ == '__main__':
    main()
