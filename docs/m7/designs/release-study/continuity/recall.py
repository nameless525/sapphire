"""Reserve separate primary and backup times for every first recall.
Only one may be used. For a stopped interview preserve the original evidence.
"""
from collections import Counter, defaultdict
from pathlib import Path
from itertools import product
import json
import sys

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cadence
from cadence import at, check

DAY = 1440


def schedule(stage, rate, missed=None):
    slots = cadence.plan(stage, rate, missed)
    base = cadence.interviews(stage, rate, slots, 1)
    cadence.verify(stage, rate, 1, slots, base)
    jobs = []
    for key, rows in base.items():
        for w, d, t, _, length, hour in rows:
            if hour:
                jobs.append((at(w,d,t), key, length, f'hour {hour}'))
        end = at(*slots[key]['sessions'][-1][:3])+60
        primary = end + 7*DAY+30
        backup = primary + 2*DAY
        while backup//DAY % 7 >= 5:
            backup += DAY
        jobs.extend([(primary, key, 30, 'first'), (backup, key, 30, 'reserve')])
    daily, weekly, finish = Counter(), Counter(), Counter()
    days, bookings = defaultdict(set), []
    for t, key, length, role in sorted(jobs):
        day, week = t//DAY, t//(7*DAY)
        available = [i for i in range(1,len(finish)+2)
                     if finish[i] <= t and daily[day,i]+length <= 300
                     and weekly[week,i]+length <= 480 and len(days[week,i] | {day}) <= 5]
        person = min(available)
        finish[person] = t+length
        daily[day,person] += length
        weekly[week,person] += length
        days[week,person].add(day)
        bookings.append([t,person,length,key,role])
    return verify(slots, base, bookings)


def verify(slots, base, bookings):
    daily, weekly, days, busy, calls = Counter(),Counter(),defaultdict(set), set(), {}
    for t,i,n,k,role in bookings:
        day, minute = divmod(t,DAY)
        check(k in slots and (k,role) not in calls and i>0 and n in (15,30), 'entry')
        check(540<=minute and minute+n<=1020 and minute%15==0, 'service hours')
        daily[day,i]+=n
        weekly[day//7,i]+=n
        days[day//7,i].add(day)
        for x in range(t,t+n,15):
            check((i,x) not in busy,'overlap')
            busy.add((i,x))
        calls[k,role] = t,n
    check(max(daily.values())<=300 and max(weekly.values())<=480
          and max(map(len,days.values()))<=5, 'interviewer hours')
    check(len(bookings)==sum(len(v)+1 for v in base.values()),'reservations')
    for k,rows in base.items():
        for w,d,t,_,length,hour in rows:
            if hour:
                check(calls[k,f'hour {hour}']==(at(w,d,t),length),'checkpoint')
        end = at(*slots[k]['sessions'][-1][:3])+60
        a, b = [calls[k,name] for name in ('first','reserve')]
        check(a[1]==b[1]==30 and a[0]==end+7*DAY+30 and a[0]+DAY<b[0]
              and b[0]+30<end+14*DAY,'window')
    return dict(interviewers=len({i for _,i in weekly}), hours=sum(weekly.values())/60,
                peak_week_minutes=max(weekly.values()),peak_day_minutes=max(daily.values()),
                last_first_minute=max(t+n for (_,r),(t,n) in calls.items() if r=='first'),
                last_backup_minute=max(t+n for (_,r),(t,n) in calls.items() if r=='reserve'),
                bookings=bookings)


def build():
    examples = []
    for rate in (20,24,25):
        for stage in 'SH':
            keys = sorted(k for k in cadence.plan(stage,rate) if '/continuity/' in k)
            for losses in product(range(4 if rate==24 else 1), repeat=len(keys)):
                # Shift the final 1-3 occupied dates to every possible final weekday.
                lost = {k:list(range(76-n,76)) for k,n in zip(keys,losses) if n}
                examples.append(dict(stage=stage,rate=rate,lost=lost,**schedule(stage,rate,lost)))
    return examples


if __name__ == '__main__':
    print(json.dumps(dict(columns=['UTC minute from Monday midnight','interviewer','minutes',
                                   'history','purpose'], examples=build()),indent=2))

