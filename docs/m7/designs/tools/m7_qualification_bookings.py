#!/usr/bin/env python3
"""Historical shared-device S108 comparisons. Use m7_qualification.py
--appointments HOURS for the current plan. Add --json here for the historical
appointments. These are planning capacities.
Changing the fixed booking requires independent prior approval of pacing,
rest, accessibility and comparability plus sustainable voluntary participation.
Keep all controls, draws, active time, restores, consent, review and retries.
No appointments or evidence. Add actual waits separately.
"""
import argparse
from collections import Counter, defaultdict, deque
import json
from pathlib import Path
from random import Random
import sys

if __name__ == '__main__' and sys.flags.isolated:
    sys.path.append(str(Path(__file__).resolve().parent))


def calendar(repo=None):
    if repo is None:
        if __package__:
            from . import m7_trial_calendar
        else:
            import m7_trial_calendar
        return m7_trial_calendar
    root = Path(repo).resolve()
    path = str(root / 'designs' / 'tools')
    if path not in sys.path:
        sys.path.insert(0, path)
    import m7_trial_calendar
    return m7_trial_calendar


def check(ok, detail):
    if not ok:
        raise ValueError(detail)


def roster(cal, stage):
    runs = {f'{stage}/campaign/{r["route"]}/{r["magic"]}': r
            for r in cal.m7_campaign.template(stage)['runs']}
    runs.update({f'{stage}/life/{r["study"]}/{r["replicate"]}': r
                 for r in cal.m7_life.template(stage)['runs']})
    return runs


def duration(row):
    return row['intervals'][-1]['hour']


def family(row):
    return row['tier'] + '/' + row['os']


def ceiling(n, d):
    return (n + d - 1) // d


def lanes(runs, weeks):
    """Pack the longest jobs first, reserving a physical unit for whole weeks."""
    groups = defaultdict(list)
    for key, row in runs.items():
        groups[family(row)].append(key)
    result = {}
    for device, jobs in sorted(groups.items()):
        units = []
        for key in sorted(jobs, key=lambda k: -duration(runs[k])):
            n = duration(runs[key])
            span = weeks if n == 300 else ceiling(n, 10)
            index = min(range(len(units)), key=lambda i: units[i][0], default=0)
            if not units or units[index][0] + span > weeks:
                index = len(units)
                units.append([0, []])
            units[index][0] += span
            units[index][1].append((key, span))
        # Orient pairs so both early and late weeks have shorter studies.
        for i, (used, jobs) in enumerate(units):
            if i % 2 == 0 and (len(runs) == 44 or device in ("DH/Windows", "MH/Android")):
                jobs.reverse()
            if len(jobs) == 2 and max(duration(runs[k]) for k, _ in jobs) < 100:
                jobs = [(k, weeks // 2) for k, _ in jobs]
            if len(jobs) == 3:
                jobs[0], jobs[1] = jobs[1], jobs[0]
            start = 1
            for key, span in jobs:
                if duration(runs[key]) == 100 or len(jobs) == 1:
                    span += min(weeks - used, duration(runs[key]) - span)
                    used = weeks
                result[key] = (device + '/' + str(i + 1), range(start, start + span))
                start += span
    return result


def distribute(runs, windows, weeks, pace):
    """Integer residual flow. Prioritize spreading play across long reservations."""
    peak = ceiling(sum(map(duration, runs.values())), weeks)
    residual = defaultdict(dict)

    def edge(a, b, amount):
        residual[a][b] = amount
        residual[b][a] = 0

    base, floors = Counter(), {}
    for k, (_, span) in windows.items():
        n = duration(runs[k])
        floor = floors[k] = max(0, n // len(span) - 2)
        edge('start', k, n - floor*len(span))
        for w in span:
            edge(k, w, (pace if n == 300 else 10) - floor)
            base[w] += floor
    for w in base:
        check(base[w] <= peak, 'weekly floor')
        edge(w, 'end', peak - base[w])
    while any(residual['start'].values()):
        queue, parent = deque(['start']), {'start': None}
        while queue and 'end' not in parent:
            here = queue.popleft()
            for there, cap in residual[here].items():
                if cap > 0 and there not in parent:
                    queue.append(there)
                    parent[there] = here
        check('end' in parent, 'weekly allocation infeasible')
        node, path = 'end', []
        while node != 'start':
            path.append((parent[node], node))
            node = parent[node]
        amount = min(residual[u][v] for u, v in path)
        for u, v in path:
            residual[u][v] -= amount
            residual[v][u] += amount
    return {w: {k: residual[w][k] + floors[k] for k, (_, span) in windows.items() if w in span}
            for w in range(1, weeks + 1)}


def at(w, d, minute):
    return ((w - 1)*7 + d - 1)*1440 + minute


def plan(cal, stage, pace, buffered=False):
    runs = roster(cal, stage)
    horizon = 300 // pace
    if pace == 10:
        base = cal.wave(stage, 10, 1, stagger=4)['slots']
        windows = {k: (r['device'], None) for k, r in base.items()}
        weekly = {w: {k: dict(r['play_week_hours']).get(w, 0) for k, r in base.items()}
                  for w in range(1, 31)}
    else:
        windows = lanes(runs, horizon)
        weekly = distribute(runs, windows, horizon, pace)
    slots = {k: dict(device=device, sessions=[]) for k, (device, _) in windows.items()}
    checkpoints = {k: {i['hour'] for i in r['intervals']} for k, r in runs.items()}
    limit = 2 if stage == 'S' else (4 if pace == 25 or (pace == 20 and buffered) else 3)
    rng = Random(47)
    interviews = Counter()
    prior = {}
    for w, loads in weekly.items():
        # Cycle days. Two sessions per player/day outside Continuity.
        by_day, staff = Counter(), Counter()
        index = 0
        for k, n in loads.items():
            for _ in range(n):
                d = index % 5 + 1
                by_day[d, k] += 1
                staff[d, index // (24 if buffered else 28) + 1] += 1
                index += 1
        for d in range(1, 6):
            appointments = {}
            for k in loads:
                count = by_day[d, k]
                if count:
                    start = len(slots[k]['sessions'])
                    tests = [i for i in range(count) if start + i + 1 in checkpoints[k]]
                    appointments[k] = count, tests, start + count == duration(runs[k])
            # Offsets spread simultaneous interviews. Test both recall
            # alternatives against the same appointments before enrollment.
            for attempt in range(500):
                free = []
                for (day, obs), count in staff.items():
                    if day == d:
                        skew = 15*((obs - 1 + attempt) % 4)
                        free.extend((540 + (90 if buffered else 75)*i + skew, obs) for i in range(count))
                free.sort()
                trial, events = {}, Counter()
                order = list(appointments)
                rng.shuffle(order)
                order.sort(key=lambda k: (not appointments[k][2], not appointments[k][1],
                                          appointments[k][0] <= 2, appointments[k][0]))
                for k in order:
                    count, tests, ends = appointments[k]
                    device = slots[k]['device']
                    earliest = prior.get(device, -10080) + 66*60

                    def fits(times):
                        if at(w, d, times[0][0]) < earliest:
                            return False
                        if any(b[0] - a[0] < 75 + 15*(buffered or i in tests)
                               for i, (a, b) in enumerate(zip(times, times[1:]))):
                            return False
                        for i in tests:
                            stamp = at(w, d, times[i][0] + 60)
                            if any(interviews[lag, stamp] + events[lag, stamp] >= limit
                                   for lag in (1, 2)):
                                return False
                            if ends and any(events[lag, stamp + lag*10080 + j] >= limit
                                            for lag in (1, 2) for j in (0, 15)):
                                return False
                        return True
                    # Bounded search over free slots. A failed draw creates
                    # no appointment and never touches the sealed S123 draws.
                    for _ in range(300 if buffered else 150):
                        times = sorted(rng.sample(free, count))
                        if fits(times):
                            break
                    else:
                        break
                    trial[k] = times
                    for t in times:
                        free.remove(t)
                    for i in tests:
                        stamp = at(w, d, times[i][0] + 60)
                        for lag in (1, 2):
                            events[lag, stamp] += 1
                            if ends:
                                for j in (0, 15):
                                    events[lag, stamp + lag*10080 + j] += 1
                if len(trial) == len(appointments):
                    break
            else:
                raise ValueError(f'no daily assignment {stage} {pace} {w} {d}')
            interviews.update(events)
            for k, times in trial.items():
                slot = slots[k]
                slot['sessions'].extend([w, d, minute, obs] for minute, obs in times)
                if appointments[k][2]:
                    prior[slot['device']] = at(w, d, times[-1][0] + 75)
    return slots


def interviews(runs, slots, lag):
    jobs = []
    for k, row in runs.items():
        for cp in row['intervals']:
            w, d, minute, _ = slots[k]['sessions'][cp['hour'] - 1]
            jobs.append((w, d, minute + 60, k, cp['hour'], 15))
        jobs.append((w + lag, d, minute + 60, k, 0, 30))
    demand = Counter(at(w, d, t + i) for w, d, t, _, _, n in jobs for i in range(0, n, 15))
    for staff in range(max(demand.values()), 7):
        used, daily, weekly = Counter(), Counter(), Counter()
        records = defaultdict(list)
        for w, d, minute, k, hour, length in sorted(jobs):
            start = at(w, d, minute)
            free = [i for i in range(1, staff + 1) if used[i] <= start
                    and daily[w, d, i] + length <= 300 and weekly[w, i] + length <= 480]
            if not free:
                break
            i = min(free, key=lambda j: (daily[w, d, j], weekly[w, j], j))
            daily[w, d, i] += length
            weekly[w, i] += length
            used[i] = start + length
            records[k].append([w, d, minute, i, length, hour])
        else:
            return dict(records)
    raise ValueError('interviewer capacity')


def verify(cal, stage, pace, lag, slots, calls, buffered=False):
    """Replay whole-week device holds and every occupied quarter independently."""
    check(stage in ('S', 'H') and pace in (10, 15, 20, 25) and lag in (1, 2), 'scenario')
    runs = roster(cal, stage)
    check(runs.keys() == slots.keys() == calls.keys(), 'history list')
    # Cross-check worksheet checkpoints, assignments, scripted grid and charges.
    wave = cal.wave(stage, 10, lag, continuity_hours=pace)
    horizon = 300 // pace
    units, held, daily, weekly = defaultdict(list), set(), Counter(), Counter()
    shifts, obs, people, starts = Counter(), set(), set(), defaultdict(list)
    int_day, int_week, demand = Counter(), Counter(), Counter()
    unit_weeks, long_units = Counter(), Counter()
    for k, row in runs.items():
        n = duration(row)
        cap = pace if row.get('study') == 'continuity' else 10
        dev, sessions = slots[k]['device'], slots[k]['sessions']
        check(dev.rpartition('/')[0] == family(row) and len(sessions) == n, k)
        unit_weeks[family(row)] += ceiling(n, cap)
        long_units[family(row)] += n >= 100
        cps = [x['hour'] for x in row['intervals']]
        check(len(calls[k]) == len(cps) + 1, k + ' interviews')
        last = -10080
        for hour, session in enumerate(sessions, 1):
            check(len(session) == 4 and all(type(v) is int for v in session), k + ' fields')
            w, d, minute, observer = session
            check(1 <= w <= horizon and 1 <= d <= 5 and 540 <= minute <= 960
                  and minute % 15 == 0 and observer >= 1, k + ' invalid start')
            start = at(w, d, minute)
            weekly[k, w] += 1
            daily[k, w, d] += 1
            check(weekly[k, w] <= cap and daily[k, w, d] <= cap//5, k + ' overload')
            check(start - last >= (90 if buffered or hour - 1 in cps else 75), k + ' rest')
            last = start
            shifts[w, observer] += 1
            starts[w, d, observer].append(start)
            for q in range(start, start + 75, 15):
                check((observer, q) not in obs, k + ' observer collision')
                obs.add((observer, q))
        first_week, final_week = sessions[0][0], sessions[-1][0]
        for w in range(first_week, final_week + 1):
            check((dev, w) not in held, k + ' overlapping devices')
            held.add((dev, w))
        units[dev].append((at(*sessions[0][:3]), last + 75))
        for cp, call in zip(cps + [0], calls[k]):
            check(len(call) == 6 and all(type(v) is int for v in call), k + ' call fields')
            w, d, minute, person, length, hour = call
            a, b, c, _ = sessions[(cp or n) - 1]
            check([w, d, minute, length, hour] == [a + (0 if cp else lag), b, c + 60,
                                                 15 if cp else 30, cp] and person > 0,
                  k + ' checkpoint or recall order/time')
            start = at(w, d, minute)
            for q in range(start, start + length, 15):
                check((person, q) not in people, k + ' interviewer collision')
                people.add((person, q))
                demand[q] += 1
                int_day[w, d, person] += 1
                int_week[w, person] += 1
    for times in starts.values():
        times.sort()
        check(len(times) <= (5 if buffered else 6)
              and all(y - x >= (90 if buffered else 75) for x, y in zip(times, times[1:])),
              'observer start order or break')
    check(max(int_day.values()) <= 20 and max(int_week.values()) <= 32, 'interview load')
    check(len(people) == 4*wave['interview_hours_per_side'], 'interview hours')
    check(len(obs) == 5*wave['active_hours'], 'observer reservations')
    inventory = Counter(dev.rpartition('/')[0] for dev in units)
    for fam, weeks in unit_weeks.items():
        low = max(ceiling(weeks, horizon), long_units[fam] if horizon < 20 else 0)
        check(inventory[fam] == low, fam + ' inventory')
    gaps, staffed = [], []
    for spans in units.values():
        spans.sort()
        for (_, end), (start, _) in zip(spans, spans[1:]):
            gaps.append(start - end)
            staffed.append(sum(max(0, min(start, day*1440 + 1020) - max(end, day*1440 + 540))
                               for day in range(end//1440, start//1440 + 1) if day % 7 < 5))
    check(min(gaps) >= 66*60, 'reset window')
    obs_count = len({i for w, i in shifts})
    capacity = 24 if buffered else 28
    active = wave['active_hours']
    check(max(shifts.values()) <= capacity and obs_count == ceiling(active, capacity*horizon),
          'observer load or staffing')
    peak = max(Counter(w for w, _ in shifts.elements()).values())
    check(peak == ceiling(active, horizon), 'weekly peak')
    return dict(stage=stage, continuity_hours=pace, recall_days=7*lag,
                play_weeks=horizon, through_recall=horizon + lag, histories=len(runs),
                play_hours=active, reserved_observer_hours=len(obs)/4,
                peak_starts_week=peak, observers=obs_count, peak_single_observer_week=max(shifts.values())*1.25,
                unused_starts=obs_count*28*horizon-active,
                unused_starts_within_selected_cap=obs_count*capacity*horizon-active,
                minimum_observer_break_hours_between_starts=(active - len(starts))/4 if buffered else 0,
                devices=sum(inventory.values()),
                inventory=dict(sorted(inventory.items())), shortest_reset_hours=min(gaps)/60,
                shortest_reset_staffed_minutes_09_17=min(staffed),
                interviewers=len({i for w, i in int_week}), simultaneous_interviewers=max(demand.values()),
                interviewer_peak_day=max(int_day.values())/4, interviewer_peak_week=max(int_week.values())/4)


def appointments(pace, details=True):
    """Two endpoint calendars per wave. Protected rosters are mutually exclusive.

    10 and 15 use the original buffered device pool. 20, 24 and 25 reserve a
    device per history and price the additional holds for missed first recalls.
    """
    if __package__:
        from . import m7_continuity as cadence, m7_continuity_recall as recall
    else:
        import m7_continuity as cadence
        import m7_continuity_recall as recall
    check(type(pace) is int and pace in (10, 15, *cadence.PATTERNS), 'unsupported pace')
    dedicated = pace in cadence.PATTERNS
    cal = calendar()
    rows = []
    for stage in 'SH':
        runs = roster(cal, stage)
        slots = cadence.plan(stage, pace) if dedicated else plan(cal, stage, pace, buffered=True)
        protected = recall.variants(stage, pace, slots) if dedicated else []
        endpoints = []
        for lag in (1, 2):
            if dedicated:
                calls = cadence.interviews(stage, pace, slots, lag)
                row = cadence.verify(stage, pace, lag, slots, calls)
            else:
                calls = interviews(runs, slots, lag)
                row = verify(cal, stage, pace, lag, slots, calls, buffered=True)
            if details:
                row.update(slots=slots, interviews=calls)
                if protected:
                    row['protected_recalls'] = protected
            endpoints.append(row)
        standby = max(r['interviewers'] for r in endpoints + protected)
        backup = len(runs)/2 if protected else 0
        for row in endpoints:
            check(all(r['hours'] == row['interview_hours_per_side'] + backup for r in protected),
                  'protected interview hours')
            row.update(standby_interviewers=standby, backup_hours=backup,
                       reserve_days_per_continuity_player=3 if pace == 24 else 0,
                       protected_variants=len(protected))
        rows.extend(endpoints)
    return rows


def build(repo=None, buffered=False, details=False):
    """Legacy shared-device comparisons for the pace study."""
    cal = calendar(repo)
    cases = []
    for stage in 'SH':
        for pace in (10, 15, 20, 25):
            slots = plan(cal, stage, pace, buffered)
            for lag in (1, 2):
                calls = interviews(roster(cal, stage), slots, lag)
                row = verify(cal, stage, pace, lag, slots, calls, buffered)
                if details:
                    row.update(slots=slots, interviews=calls)
                cases.append(row)
    return dict(assumptions=__doc__, buffered=buffered, observer_starts_cap=24 if buffered else 28,
                format=('Study weeks/day/role IDs start at 1. UTC minutes from midnight. '
                        'Distinct observer and interviewer pools. Sessions [week,day,minute,observer] '
                        'with 60 active minutes plus 15 observer turnaround. '
                        'Interviews [week,day,minute,interviewer,length_minutes,checkpoint_hour], '
                        'hour 0 for recall. Only one lag applies. No holidays. '
                        'Unused starts compare to 28 starts per week, not a scheduling guarantee.'),
                waves=cases)


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--repo', type=Path)
    parser.add_argument('--json', action='store_true', help='include all appointments')
    parser.add_argument('--buffered', action='store_true',
                        help='cap each observer at 24 starts and separate starts by 90 minutes')
    args = parser.parse_args()
    result = build(args.repo, args.buffered, args.json)
    if args.json:
        print(json.dumps(result, separators=(',', ':')))
        return
    print(__doc__)
    print('Observer starts cap', result['observer_starts_cap'], 'per week')
    print('Stage  Pace  Recall(d)  Weeks  Starts/wk  Obs  Int  Units  ML/Android  Reset(h)  Staffed(min)')
    for x in result['waves']:
        print(f"{x['stage']:>5} {x['continuity_hours']:5} {x['recall_days']:10} {x['through_recall']:6} "
              f"{x['peak_starts_week']:10} {x['observers']:4} {x['interviewers']:4} {x['devices']:6} "
              f"{x['inventory']['ML/Android']:11} {x['shortest_reset_hours']:9.2f} "
              f"{x['shortest_reset_staffed_minutes_09_17']:13}")
    print('Weeks include recall. Reset service illustration assumes 09–17 UTC on days 1–5.')


if __name__ == '__main__':
    main()
