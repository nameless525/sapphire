"""Dedicated-device S108 planning calendars for conditional Continuity paces.

Only the three 300-hour histories use the selected pace. Keep separate
observer and interviewer rosters. No locked appointments or study credit.
"""
from collections import Counter, defaultdict

if __package__:
    from . import m7_qualification_bookings as pace
else:
    import m7_qualification_bookings as pace

at, ceiling, check = pace.at, pace.ceiling, pace.check
duration, family = pace.duration, pace.family

CAL = pace.calendar()
# Active starts per day and play days per week, Monday first.
PATTERNS = {20: (4, 5), 24: (4, 6), 25: (5, 5)}


def standard(stage, weeks):
    """Two staggered players per observer, with one device per history."""
    # At 24 h finish by Wednesday of week 13, leaving three reserve days.
    days = 5 * weeks - (2 if weeks == 13 else 0)
    rows = {}
    work = defaultdict(list)
    roster = pace.roster(CAL, stage)
    hundred = sum(duration(r) == 100 for r in roster.values())
    for k, r in sorted(roster.items(), key=lambda item: -duration(item[1])):
        if r.get('study') == 'continuity':
            continue
        n = duration(r)
        count = ceiling(n, 2)
        if n == 100:
            phase = len(rows) * days // hundred
            schedule = [(i * days + phase) // count for i in range(count)]
        else:
            # Put each short history on consecutive workdays in a quiet period.
            def pressure(start):
                loads = [len(work[i]) for i in range(start, start + count)]
                return max(loads), sum(loads), start
            first = min(range(days - count + 1), key=pressure)
            schedule = range(first, first + count)
        rows[k] = dict(device=f'{family(r)}/{len(rows)+1}', sessions=[])
        for i, day in enumerate(schedule):
            work[day].append((k, min(2, n-2*i)))
    for day, jobs in sorted(work.items()):
        for j, (k, count) in enumerate(jobs):
            # Observer alternates A, B, A, B. Stagger interviews by quarter hour.
            obs, lane = divmod(j, 2)
            t = 540 + 15*(obs % 6) + 90*lane
            for i in range(count):
                rows[k]['sessions'].append([1+day//5, 1+day%5, t+180*i, obs+1])
    return rows


def plan(stage, rate, missed=None):
    """Optional {Continuity key: [lost day numbers]} on a 1–78 Mon–Sat clock.
    Illustrates pre-reserved contingencies only. No partial credit or rest cuts.
    """
    check(stage in ('S', 'H') and type(rate) is int and rate in PATTERNS, 'case')
    if missed is None:
        missed = {}
    check(isinstance(missed, dict), 'lost days by history')
    check(not missed or rate == 24, 'only the 24 h scenario has flex days')
    per_day, days = PATTERNS[rate]
    slots = standard(stage, ceiling(300, rate))
    obs = max(s[3] for row in slots.values() for s in row['sessions'])
    long = {k:r for k,r in pace.roster(CAL, stage).items() if r.get('study') == 'continuity'}
    check(missed.keys() <= long.keys(), 'unknown Continuity history')
    for k, r in long.items():
        lost = missed.get(k, [])
        check(isinstance(lost, (list, tuple)) and len(lost) <= 3
              and all(type(x) is int and 1 <= x <= 78 for x in lost)
              and len(set(lost)) == len(lost),
              'lost days outside reserved capacity')
        dates = [divmod(x-1, days) for x in range(1, days*ceiling(300, rate)+1) if x not in lost]
        sessions = []
        slots[k] = dict(device=f'{family(r)}/{len(slots)+1}', sessions=sessions)
        for i in range(duration(r)):
            date, start = divmod(i, per_day)
            w, d = dates[date]
            if not start:
                minute = 540
            # Separate Saturday relief for all four sessions.
            person = obs + (3 if d == 5 else 1 + int(start >= (per_day+1)//2))
            sessions.append([1+w, 1+d, minute, person])
            minute += 90 + 15 * ((i+1) % 25 == 0)
        obs += 3 if days == 6 else 2
    return slots


def interviews(stage, rate, slots, lag):
    """At 24 h give each flexible history its own interviewer, including Saturday."""
    runs = pace.roster(CAL, stage)
    if rate != 24:
        return pace.interviews(runs, slots, lag)
    fixed = {k:r for k,r in runs.items() if r.get('study') != 'continuity'}
    calls = pace.interviews(fixed, slots, lag)
    staff = max(c[3] for items in calls.values() for c in items)
    for key in sorted(runs.keys() - fixed.keys()):
        staff += 1
        calls[key] = pace.interviews({key:runs[key]}, slots, lag)[key]
        for c in calls[key]:
            c[3] = staff
    return calls


def clock(t):
    return f'{t//60:02}:{t%60:02}'


def verify(stage, rate, lag, slots, calls):
    """Replay all supplied times and loads independently of the allocator."""
    check(stage in ('S', 'H') and type(rate) is int and rate in PATTERNS
          and type(lag) is int and lag in (1, 2), 'case')
    runs = pace.roster(CAL, stage)
    reference = CAL.wave(stage, 10, lag, continuity_hours=rate)
    check(slots.keys() == runs.keys() == calls.keys(), 'missing or extra history')
    per_day, days = PATTERNS[rate]
    horizon = ceiling(300, rate)
    daily, weekly, shifts = Counter(), Counter(), defaultdict(list)
    staff, equipment = Counter(), set()
    contact, busy, demand = Counter(), set(), Counter()
    int_day, int_week = Counter(), Counter()
    last_play, last_call, close, continuity_close, remaining = 0, 0, 0, 0, rate*horizon
    for k, r in runs.items():
        long = r.get('study') == 'continuity'
        device, sessions = slots[k]['device'], slots[k]['sessions']
        check(isinstance(device, str) and device.rpartition('/')[0] == family(r)
              and device.rpartition('/')[2].isdigit() and device not in equipment,
              k + ' dedicated device')
        equipment.add(device)
        n = duration(r)
        checkpoints = [cp['hour'] for cp in r['intervals']]
        check(len(sessions) == n and len(calls[k]) == len(checkpoints)+1, k + ' incomplete')
        if long:
            check(n == 300 and checkpoints == list(range(25, 301, 25)), k + ' intervals')
        previous, week_load, day_load = 0, Counter(), Counter()
        for i, session in enumerate(sessions, 1):
            check(CAL._integers(session, 4), k + ' session fields')
            w, d, t, observer = session
            check(1 <= w <= horizon and 1 <= d <= (days if long else 5)
                  and 540 <= t <= 960
                  and t % 15 == 0 and observer > 0, k + ' play time')
            start = at(w, d, t)
            check(start >= previous, k + ' 30 minutes rest after play or interview')
            previous = start + 90 + 15*(i in checkpoints)
            last_play = max(last_play, start + 60)
            close = max(close, t+75)
            if long:
                continuity_close = max(continuity_close, t+75)
            day_load[w,d] += 1
            week_load[w] += 1
            daily[w,d] += 1
            weekly[w] += 1
            shifts[w,d,observer].append(t)
            staff[w,observer] += 1
        check(max(day_load.values()) <= (per_day if long else 2)
              and max(week_load.values()) <= (rate if long else 10), k + ' player cap')
        if long:
            w, d = sessions[-1][:2]
            remaining = min(remaining, ((horizon-w)*days+days-d)*per_day)
        for cp, call in zip(checkpoints + [0], calls[k]):
            check(CAL._integers(call, 6), k + ' interview fields')
            w, d, t, person, minutes, hour = call
            a, b, c, _ = sessions[(cp or n)-1]
            check((w, d, t, minutes, hour) == (a+(0 if cp else lag), b, c+60,
                  15 if cp else 30, cp) and person > 0, k + ' interview or recall time')
            start = at(w, d, t)
            close = max(close, t+minutes)
            last_call = max(last_call, start + minutes)
            contact[w,d] += minutes
            int_day[w,d,person] += minutes
            int_week[w,person] += minutes
            for q in range(start, start+minutes, 15):
                check((q, person) not in busy, 'interviewer collision')
                busy.add((q, person))
                demand[q] += 1
    for times in shifts.values():
        times.sort()
        check(len(times) <= 5 and all(b-a >= 90 for a,b in zip(times,times[1:])),
              'observer collision or rest')
    for jobs in (shifts, int_day):
        check(max(Counter((w,i) for w,d,i in jobs).values()) <= 5, 'staff working days')
    saturday = {i for w,d,i in shifts if d == 6}
    check(not saturday.intersection(i for w,d,i in shifts if d != 6), 'Saturday observer relief')
    check(max(staff.values()) <= 24, 'observer workload')
    check(max(int_day.values()) <= 300 and max(int_week.values()) <= 480, 'interview load')
    check(sum(weekly.values()) == reference['active_hours'] and
          len(busy) == 4*reference['interview_hours_per_side'] and
          last_call//10080 + 1 == reference['weeks'] == horizon+lag, 'calendar mismatch')
    check(close <= 1020, 'extended operating window')
    inventory = Counter(dev.rpartition('/')[0] for dev in equipment)
    active = sum(weekly.values())
    observers = len({i for w,i in staff})
    return dict(stage=stage, continuity_hours=rate, recall_days=lag*7,
                play_weeks=horizon, through_recall=horizon+lag,
                histories=len(runs), play_hours=active,
                starts_per_continuity_day=per_day, days_per_continuity_week=days,
                continuity_spare_hours=horizon*rate-300,
                minimum_continuity_hours_after_finish=remaining,
                continuity_latest_turnaround=clock(continuity_close),
                latest_close_utc=clock(close), last_play_day=last_play//1440%7+1,
                last_play_end_utc=clock(last_play%1440),
                last_recall_day=last_call//1440%7+1, last_recall_end_utc=clock(last_call%1440),
                peak_starts_day=max(daily.values()), peak_starts_week=max(weekly.values()),
                observers=observers, observer_peak_day=max(map(len, shifts.values())),
                observer_peak_week=max(staff.values()), reserved_observer_hours=active*1.25,
                peak_single_observer_week=max(staff.values())*1.25,
                unused_starts=observers*28*horizon-active,
                unused_starts_within_selected_cap=observers*24*horizon-active,
                shortest_reset_hours=None, shortest_reset_staffed_minutes_09_17=None,
                minimum_observer_break_hours_between_starts=(active-len(shifts))/4,
                observer_hours_including_gaps=sum(t[-1]-t[0]+75 for t in shifts.values())/60,
                devices=len(equipment), inventory=dict(sorted(inventory.items())),
                interviewers=len({i for w,i in int_week}), simultaneous_interviewers=max(demand.values()),
                interviewer_peak_day=max(int_day.values())/60,
                interviewer_peak_week=max(int_week.values())/60,
                interview_hours_per_side=sum(contact.values())/60)
