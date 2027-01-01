"""Counterfactual only. Verify that the current phase order refuses it."""
from copy import copy
import sys
from pathlib import Path
sys.path.insert(0, str(Path(__file__).resolve().parent))
import production
from production import model, require


def test_move(days, plan, study):
    jobs = plan['jobs']
    seats = production.PLANS[days][1]
    groups = model.paired(seats)
    first = sum(seats) - seats[-1]
    before = {'L32', 'L33.stet_schema', 'L33', 'L34', 'L35'}
    free = max(end for k,(lead,_,end,s,t) in jobs.items()
               if model.stage(study.phase[k]) == 'B' and max(lead,s,t) > first)
    parents = set().union(*(study._edges[h] for h in before))
    ready = max(jobs[k][2] for k in {'CC6'} | (parents - before))
    start = max(free,ready)
    delta = jobs['L32'][1] - start
    alternate = copy(study)
    alternate.phase = dict(study.phase)
    revised, forbidden = dict(jobs), dict(jobs)
    for k in sorted(before):
        l,a,b,h,e = jobs[k]
        forbidden[k] = l,a-delta,b-delta,h,e
        revised[k] = l+first,a-delta,b-delta,h+first if h else 0,e+first if e else 0
        alternate.phase[k] = 'S'
    l,a,b,h,e = jobs['L36']
    revised['L36'] = l,a-41,b-41,h,e
    try:
        model.audit(study,forbidden,plan['splits'],groups,1)
    except ValueError as error:
        require('L32' in str(error), str(error))
    else:
        raise AssertionError('Existing phase guard failed')
    model.audit(alternate,revised,plan['splits'],groups,1)
    require(revised['L35'][2] < revised['LC9'][1], 'LC9 integration conflict')
    require(b-a == 10 and a-41 == jobs['L32'][1], 'L36 changed')
    return dict(production_days=days, start=start/2, end=revised['L35'][2]/2,
                lc9=jobs['LC9'][1]/2, saved_days=20.5, accepted_under_current_order=False,
                changed_jobs={k:revised[k] for k in sorted(before | {'L36'})})


def build(cases):
    index = model.Study().index
    return [test_move(c['production']['days'], c['engineering']['witness'], index)
            # With 59 days the last early phases end late, and no four slots are free before LC9.
            for c in cases if c['production']['days'] in (51, 40, 35, 34, 27)]


if __name__ == '__main__':
    for row in build(production.build(True)['cases']):
        print(row)

