"""Daily release dispatch and the original weekly research comparisons. No personnel data."""
from collections import Counter
from itertools import product
if __package__:
    from . import m7_qualification_readers as reads
else:
    import m7_qualification_readers as reads

require = reads.require
DAY = 4
WEEK = 5
# Script readers, script days, human pairs, human days. Each phase starts its own clock.
WINDOWS = {
    'S': {'primary': (12, 2, 6, 4), 'relief': (6, 5, 5, 5)},
    'H': {'primary': (24, 1, 14, 6), 'relief': (6, 5, 9, 10)},
}


def split_groups(costs, pairs):
    """Avoid shared H life readers across replicates and repeated routes per pair."""
    require(pairs in (9, 10), "H reader plan")
    campaigns = [k for k in costs if '/campaign/' in k]
    campaigns.sort(key=lambda k: (k.split('/')[-1], k.split('/')[-2]))
    # Every short study goes to two different pairs.
    short = sorted(k[:-1] for k, h in costs.items() if h == 2 and k.endswith('/1'))
    sizes = [3]*6 + [2, 2, 1, 1] if pairs == 10 else [2, 2] + [3]*6 + [2]
    groups = []
    for n in sizes:
        groups.append(campaigns[:n])
        del campaigns[:n]
    for i in (1, 2):
        if pairs == 10:
            groups[5+i] += [f'H/life/town/{i}'] + [k+str(i) for k in short[:3]]
            groups[7+i] += [f'H/life/continuity/{i}'] + [k+str(i) for k in short[3:]]
        else:
            groups[i-1].append(f'H/life/continuity/{i}')
            groups[i-1].append(short[i-1]+'1')
            groups[i+1].append(f'H/life/town/{i}')
        # Each pair sees only one replicate of every life study.
    if pairs == 9:
        remaining = [k+'1' for k in short[2:]] + [k+'2' for k in short[:2]]
        for i in range(4):
            groups[4+i].extend(remaining[2*i:2*i+2])
        groups[8].extend(k+'2' for k in short[2:])
    require(not campaigns, "unused campaigns")
    return groups


def workweeks(group, costs, cap):
    """Split at most one campaign's reading time between weeks, with the same readers."""
    best, work = None, None
    for portions in product(*[range(12) if costs[k] == 11 else (0, costs[k]) for k in group]):
        crossed = sum(0 < n < costs[k] for k,n in zip(group, portions))
        if crossed > 1:
            continue
        a, b = sum(portions), sum(costs[k] for k in group) - sum(portions)
        if max(a,b) <= cap and (best is None or (crossed, abs(a-b)) < best):
            best = crossed, abs(a-b)
            work = {k:[n,costs[k]-n] for k,n in zip(group, portions)}
    require(work is not None, "weekly boundary")
    return work


def assignments(rosters, stage, count):
    source = rosters[str(count)][stage]
    costs = source['hours_each_by_history']
    pairs = source['human_pairs']
    groups = split_groups(costs, count) if stage == 'H' else [p['histories'] for p in pairs]
    require(Counter(k for g in groups for k in g) == Counter(costs.keys()), "human roster")
    readers = {}
    rows = []
    cap = {5:17, 6:13, 9:19, 10:17}[count]
    for group, pair in zip(groups, pairs):
        if stage == 'H':
            require(len(set(k.rpartition('/')[0] for k in group)) == len(group), "related histories")
            work = workweeks(group, costs, cap)
        else:
            work = {k:[costs[k]] for k in group}
        loads = list(map(sum,zip(*work.values())))
        require(max(loads) <= cap and all(sum(work[k]) == costs[k] for k in group), "capacity")
        for person in pair['reviewers']:
            require(person not in readers, "duplicate person")
            readers[person] = {k.replace('/campaign/', '/script/') for k in group}
        rows.append(dict(reviewers=pair['reviewers'], hours_each_by_week=loads,
                         reading_hours_per_person_by_history_and_week=work))
    scripts = source['scripts_by_reviewer']
    full = script_match(readers,scripts,[name for name,keys in scripts.items() for _ in keys])
    lean = script_match(readers,scripts,list(readers)[:6]*4)
    return dict(stage=stage, pairs=count, scripts_by_reviewer=full, human_pairs=rows,
                six_script_readers=lean, peak_read_hours_per_week=cap,
                peak_script_hours=max(map(len,full.values()))*4)


def script_match(readers, scripts, slots):
    """Match pre-play slots to readers outside the corresponding human pair."""
    assigned = {}

    def match(key, seen):
        for slot,name in enumerate(slots):
            if slot in seen or key in readers[name]:
                continue
            seen.add(slot)
            if slot not in assigned or match(assigned[slot], seen):
                assigned[slot] = key
                return True
        return False

    for keys in scripts.values():
        for key in keys:
            require(match(key, set()), "script conflict")
    pre = {name:[] for name in readers}
    for i,name in enumerate(slots):
        pre[name].append(assigned[i])
    require(len(set(k for v in pre.values() for k in v)) == 24, "scripts")
    return {k:v for k,v in pre.items() if v}


def dispatch(rosters):
    return {str(n):assignments(rosters, stage, n) for stage,n in [('S',6),('H',10),('S',5),('H',9)]}


def final_pairs(roster):
    """Twelve pairs each read two different routes, two lead with Continuity."""
    costs = roster['hours_each_by_history']
    campaigns = sorted((k for k in costs if '/campaign/' in k),
                       key=lambda k: k.split('/')[-1:-3:-1])
    groups = [campaigns[i:i+2] for i in range(0, len(campaigns), 2)]
    for replicate in (1, 2):
        # Six short studies fill the remaining two hours on six campaign pairs.
        # The other two fit beside Continuity and One town on a separate pair.
        short = sorted(k for k in costs if costs[k] == 2 and k.endswith(f'/{replicate}'))
        for index, key in enumerate(short[:6], (replicate-1)*6):
            groups[index].append(key)
        groups.append([f'H/life/continuity/{replicate}', f'H/life/town/{replicate}', *short[6:]])
    require(len(groups) == len(roster['human_pairs']), "final pair count")
    for group, pair in zip(groups, roster['human_pairs']):
        # The second campaign crosses the boundary. For life-only pairs keep
        # 13 + 5 + 2 hours together and move one whole short study to day six.
        work = {}
        left = DAY * WEEK
        for key in sorted(group, key=costs.get, reverse=True):
            first = min(left, costs[key])
            work[key] = [first, costs[key] - first]
            left -= first
        yield dict(reviewers=pair['reviewers'], hours_each_by_week=list(map(sum, zip(*work.values()))),
                   reading_hours_per_person_by_history_and_week=work)


def daily(pair, days):
    """Retain weekly loads. Finish a carryover before starting the next history."""
    weekly = pair['reading_hours_per_person_by_history_and_week']
    hours = {key: [0]*days for key in weekly}
    for w in range(len(pair['hours_each_by_week'])):
        used = 0
        # A split campaign closes week one and opens week two.
        ordered = sorted(weekly, key=lambda key: sum(h > 0 for h in weekly[key]), reverse=w > 0)
        for key in ordered:
            for _ in range(weekly[key][w]):
                day = w*WEEK + used//DAY
                require(day < min(days, (w+1)*WEEK), "service window")
                hours[key][day] += 1
                used += 1
    pair.update(hours_each_by_day=list(map(sum, zip(*hours.values()))),
                reading_hours_per_person_by_history_and_day=hours)


def weeks(days):
    return [sum(days[i:i+WEEK]) for i in range(0, len(days), WEEK)]


def verify(stage, choice, plan):
    """Reconcile a daily dispatch against both original inventories and the weekly totals."""
    front, before, count, after = WINDOWS[stage][choice]
    scripts, costs = reads.inventory(stage, reads.cal.wave(stage, 10, 1))
    pre = plan['script_readers']
    pairs = plan['human_pairs']
    require(plan['script_days'] == before and plan['human_days'] == after
            and len(pre) == front and len(pairs) == count, "service window")
    require(plan['reserved_hours'] == DAY*(front*before + 2*count*after), "reservation")
    require(Counter(k for keys in pre.values() for k in keys) == Counter(scripts), "script coverage")
    jobs = len(scripts)//front
    require(all(len(keys) == jobs for keys in pre.values()) and jobs <= before
            and plan['script_hours_by_day'] == {r: [DAY]*jobs + [0]*(before-jobs) for r in pre},
            "script days")
    names, seen = set(), Counter()
    for pair in pairs:
        people = pair['reviewers']
        require(len(people) == len(set(people)) == 2 and not names.intersection(people),
                "reader independence")
        names.update(people)
        work = pair['reading_hours_per_person_by_history_and_day']
        weekly = pair['reading_hours_per_person_by_history_and_week']
        require(work and work.keys() == weekly.keys(), "daily coverage")
        require(len({k.rsplit('/', 1)[0] for k in work}) == len(work), "related histories")
        for key, hours in work.items():
            require(len(hours) == after and all(type(h) is int and 0 <= h <= DAY for h in hours)
                    and sum(hours) == costs.get(key), "whole history")
            loads = weeks(hours)
            require(loads == weekly[key], "weekly history")
            require('/campaign/' in key or sum(h > 0 for h in loads) == 1, "life study spans weeks")
            for name in people:
                require(key.replace('/campaign/', '/script/') not in pre.get(name, ()), "script conflict")
            seen[key] += 1
        totals = list(map(sum, zip(*work.values())))
        require(totals == pair['hours_each_by_day'] and max(totals) <= DAY, "daily capacity")
        require(weeks(totals) == pair['hours_each_by_week'] and max(weeks(totals)) <= 20, "weekly capacity")
    require(pre.keys() <= names and seen == Counter(costs.keys()), "reader coverage")


def active():
    """Script lists are in day order. Both members of each pair follow the full daily plan."""
    waves = {}
    for stage, choices in WINDOWS.items():
        wave = reads.cal.wave(stage, 10, 1)
        waves[stage] = {}
        for choice, (front, before, count, after) in choices.items():
            roster = reads.roster(stage, wave, count, 1)
            if stage == 'H' and choice == 'primary':
                pairs = list(final_pairs(roster))
                blocked = {r: {k.replace('/campaign/', '/script/')
                               for k in p['reading_hours_per_person_by_history_and_week']}
                           for p in pairs for r in p['reviewers']}
                scripts, _ = reads.inventory(stage, wave)
                pre = script_match(blocked, {'all': scripts}, list(blocked)[:front])
            else:
                weekly = assignments({str(count): {stage: roster}}, stage, count)
                pairs = weekly['human_pairs']
                pre = weekly['six_script_readers' if choice == 'relief' else 'scripts_by_reviewer']
            for pair in pairs:
                daily(pair, after)
            hours = {name: [DAY]*len(keys) + [0]*(before-len(keys)) for name, keys in pre.items()}
            plan = dict(script_readers=pre, human_pairs=pairs, script_hours_by_day=hours,
                        script_days=before, human_days=after, reserved_hours=DAY*(front*before + 2*count*after))
            verify(stage, choice, plan)
            waves[stage][choice] = plan
    return waves
