"""Whole-history reading experiments. No bookings or decisions."""
from collections import Counter
from math import ceil
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[2] / 'tools'))
import m7_qualification_readers as reads
import m7_qualification_dispatch as dispatch

require = reads.require


def groups(stage, pairs, wave, costs):
    if pairs in (6, 10):
        roster = reads.roster(stage, wave, pairs, 1)
        active = dispatch.assignments({str(pairs): {stage: roster}}, stage, pairs)
        for row in active["human_pairs"]:
            keys = list(row["reading_hours_per_person_by_history_and_week"])
            # Place the campaign across day five for a 34 h mixed pair.
            if stage == "H" and any(costs[k] == 13 for k in keys):
                keys[0], keys[1] = keys[1], keys[0]
            yield keys
        return
    require(stage == "H" and pairs in (14, 26), 'unknown roster')
    by_policy = sorted((k for k in costs if '/campaign/' in k),
                       key=lambda k: k.split('/')[::-1])
    size = 2 if pairs == 14 else 1
    jobs = [by_policy[j:j+size] for j in range(0, 24, size)]
    jobs.extend([[k] for k in sorted(costs) if costs[k] == 13])
    for i in range(2):
        short = sorted(k for k in costs if costs[k] == 2 and k.endswith('/'+str(i+1)))
        for j, key in enumerate(short):
            dest = 8*i+j if size == 1 else (6*i+j if j < 6 else 12+i)
            jobs[dest].append(key)
        jobs[16+i if size == 1 else 12+i].append(f'H/life/town/{i+1}')
    for job in jobs:
        yield sorted(job, key=costs.get, reverse=True)


def validate(row, scripts, costs):
    human, seen, work = [], {}, 0
    for pair in row['pairs']:
        jobs = pair['histories']
        require(len(jobs) == len(set(k.rpartition('/')[0] for k in jobs)), "related histories")
        require(pair['hours_each'] == sum(costs[k] for k in jobs), 'hours')
        require(len(pair['readers']) == 2, "two readers")
        human.extend(jobs)
        elapsed = 0
        for k in jobs:
            if elapsed < 20 < elapsed + costs[k]:
                require('/campaign/' in k, 'only campaigns may span service weeks')
            elapsed += costs[k]
        for name in pair['readers']:
            require(name not in seen, "duplicate human reader")
            seen[name] = {k.replace('/campaign/', '/script/') for k in jobs}
            work += elapsed
    require(Counter(human) == Counter(costs.keys()), "coverage")
    require(Counter(k for group in row['scripts'].values() for k in group) == Counter(scripts),
            'script coverage')
    for name, keys in row['scripts'].items():
        require(not seen.get(name, set()).intersection(keys), "script conflict")
        work += len(keys)*4
    require(work == {'S': 252, 'H': 760}[row['stage']], "review cost")
    require(max(map(len, row['scripts'].values())) == row['script_days'], 'script days')
    require(ceil(max(p['hours_each'] for p in row['pairs'])/4) == row['human_days'], 'read days')
    return work


def roster(stage, count, front):
    wave = reads.cal.wave(stage, 10, 1, stagger=4)
    scripts, costs = reads.inventory(stage, wave)
    pairs, block = [], {}
    names = [f'{stage}{j+1:02}' for j in range(max(front, count))]
    for i, jobs in enumerate(groups(stage, count//2, wave, costs)):
        people = names[2*i:2*i+2]
        pairs.append(dict(histories=jobs, readers=people, hours_each=sum(costs[k] for k in jobs)))
        for person in people:
            block[person] = {k.replace('/campaign/', '/script/') for k in jobs}
    for name in names:
        block.setdefault(name, set())
    peak = max(p['hours_each'] for p in pairs)
    pre = dispatch.script_match(block, {'all': scripts}, (names[:front]*24)[:24])
    row = dict(stage=stage, pairs=pairs, scripts=pre, peak=peak, script_days=ceil(24/front),
               human_days=ceil(peak/4))
    row['work'] = validate(row, scripts, costs)
    return row


def options():
    plans = {}
    for name, s, h, front_s, front_h in (
            ('current', 12, 20, 6, 6), ('same', 12, 20, 12, 20),
            ('expanded', 12, 28, 12, 24), ('maximum', 12, 52, 24, 24)):
        a, b = roster('S', s, front_s), roster('H', h, front_h)
        days = [a['script_days'], a['human_days'], b['script_days'], b['human_days']]
        if name == 'current':
            days = [5, 5, 5, 10]  # Keep active reservations including slack.
        reserve = 4*sum(n*d for n, d in zip((front_s,s,front_h,h), days))
        plans[name] = dict(read_days=days, reserved_hours=reserve, S=a, H=b)
    return plans

