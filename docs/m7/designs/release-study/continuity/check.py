"""Regression and negative controls for the research schedules."""
from copy import deepcopy
from itertools import product
from math import ceil
from pathlib import Path
import sys
import unittest

sys.path.insert(0, str(Path(__file__).resolve().parent))
import cadence
import readers
import recall
import render
import risk
import study


def engineering(days):
    """Working days through L36. With 27 production days something else than content is longest."""
    return max(195.5, 166.5 + days)


class Study(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = study.build()
        cls.cases = {(r['production_days'],r['pace'],r['readers'],r['advanced']):r
                     for r in cls.data['comparisons']}

    def test_appointment_replays_and_mutations(self):
        cadence.replay()
        with self.assertRaises(ValueError):
            cadence.flex('S', 1, {'S/life/continuity/1':[1,2,3,4]})

    def test_intact_studies(self):
        for r in self.data['appointments']:
            s = r['stage']=='S'
            self.assertEqual((r['histories'],r['devices'],r['play_hours'],r['inventory']['ML/Android']),
                             (14,14,879,2) if s else (44,44,3358,7))
            self.assertEqual(r['play_weeks'],ceil(300/r['continuity_hours']))
            self.assertLessEqual(r['observer_peak_week'],24)
        for stage in 'SH':
            samples = [r for r in self.data['protected'] if r['stage']==stage]
            self.assertEqual(len(samples),6 if stage=='S' else 18)
            for row in samples:
                self.assertEqual(row['hours'],25 if stage=='S' else 86)
                self.assertLess(row['last_first_minute'],row['last_backup_minute'])
                self.assertLessEqual(row['peak_week_minutes'],480)

    def test_no_late_backup(self):
        slots=cadence.plan('H',24)
        base=cadence.interviews('H',24,slots,1)
        rows=recall.schedule('H',24)['bookings']
        next(r for r in rows if r[-1]=='reserve')[0]+=7*1440
        with self.assertRaises(ValueError):
            recall.verify(slots,base,rows)

    def test_readers_and_independence(self):
        for n, (reserve, days) in dict(current=(1280,25),same=(1168,17),
                                      expanded=(1056,13),maximum=(1216,10)).items():
            r=self.data['rosters'][n]
            self.assertEqual((r['reserved_hours'],sum(r['read_days'])),(reserve,days))
            self.assertEqual(r['S']['work']+r['H']['work'],1012)
            for stage in 'SH':
                row=deepcopy(r[stage])
                scripts,costs=readers.reads.inventory(stage, readers.reads.cal.wave(stage,10,1,stagger=4))
                people=row['pairs'][0]['readers']
                people[1]=people[0]
                with self.assertRaisesRegex(ValueError,'duplicate'):
                    readers.validate(row,scripts,costs)
        r=deepcopy(self.data['rosters']['expanded']['H'])
        person=r['pairs'][0]['readers'][0]
        forbidden=r['pairs'][0]['histories'][0].replace('/campaign/','/script/')
        old=next(k for k,v in r['scripts'].items() if forbidden in v)
        r['scripts'][person], r['scripts'][old] = r['scripts'][old], r['scripts'][person]
        with self.assertRaisesRegex(ValueError,'conflict'):
            readers.validate(r,scripts,costs)

    def test_all_comparisons(self):
        self.assertEqual(len(self.cases),288)
        for (days,rate,name,moved),row in self.cases.items():
            d=sum(self.data['rosters'][name]['read_days'])
            early=(engineering(days)+d-(20.5 if moved else 0))/5+2*(1+ceil(300/rate))
            self.assertEqual(row['release'],[round(early,1),round(early+2,1)])
            self.assertEqual(row['with_main'],[round(early+200/168+i,2) for i in (0,2)])
            if rate<20:
                continue
            for variant in ('weekday','allowance','single','protected','flex'):
                for record in row.get(variant,[]):
                    last=0
                    for s in 'SH':
                        w=record['stages'][s]['weeks']
                        for k in ('seal','references','scripts','play_start','played','recall',
                                  'admitted','history','signed'):
                            self.assertGreaterEqual(w[k],last)
                            last=w[k]
                        self.assertGreaterEqual(last,max(w[k] for k in ('motion','soak','route')))

    def test_specific_paths(self):
        self.assertEqual(self.cases[59,20,'current',False]['release'],[82.1,84.1])
        for rate,goal in [(10,104.7),(15,84.7),(20,74.7),(24,70.7),(25,68.7),(30,64.7)]:
            self.assertEqual(self.cases[34,rate,'expanded',False]['release'],[goal,round(goal+2,1)])
        p=self.cases[34,24,'expanded',False]
        self.assertEqual([r['weeks'] for r in p['flex']],[73.33,73.48])
        self.assertEqual([r['weeks'] for r in p['allowance']],[72.05,74.05])
        self.assertEqual(p['single'][0]['stages']['H']['controls'],'motion')
        self.assertEqual(self.cases[34,20,'expanded',True]['release'],[70.6,72.6])

    def test_production_and_phases(self):
        for c in self.data['production']['cases']:
            p,e=c['production'],c['engineering']
            self.assertEqual(sum(p['effort'].values())-p['effort']['studio'],1129)
            self.assertEqual(e['later_integrations'],[])
            self.assertEqual(e['days'],engineering(p['days']))
            self.assertEqual(e['days'],e['precedence'])
            self.assertEqual(e['stress_slip'],0)
        for r in self.data['phase']:
            self.assertFalse(r['accepted_under_current_order'])
            self.assertEqual(r['end']-r['start'],20.5)
            self.assertLess(r['end'],r['lc9'])

    def test_shift_bound(self):
        r=self.data['shift_test']
        self.assertEqual(r['weekdays']['engineering_elapsed_days'],315.5)
        self.assertEqual(r['staggered']['engineering_elapsed_days'],315.5)
        self.assertEqual(r['staggered']['weekend_person_days'],1031)
        self.assertEqual(r['fixed_week_lower_bound_days'],313.5)

    def test_attendance(self):
        for rate,scope in product(risk.CALENDAR,('site','continuity','long')):
            a=risk.delay(rate,0,scope)
            self.assertEqual((a['on_time'],a['added_mean']),(1,0))
        self.assertAlmostEqual(risk.delay(20,.02)['on_time'],.98**225)
        self.assertAlmostEqual(risk.delay(30,.02,'long')['on_time']/.98**1700,1)
        self.assertAlmostEqual(risk.delay(24,.02)['on_time'],risk.weekend(.02,.02))
        self.assertAlmostEqual(risk.weekend(.02,.10),.40351428)
        self.assertAlmostEqual(risk.at_horizon(25,13,.02),.994227276)
        self.assertEqual(risk.delay(24,.02)['added_p90'],1)

    def test_reference_written_in_the_template(self):
        # The page compares each case with the 20-hour reference, whose weeks are written by hand.
        row=self.cases[59,20,'current',False]
        early,late=row['release']
        parts=[round(engineering(59)/5,1),2*row['play_weeks'],sum(self.data['rosters']['current']['read_days'])/5,2]
        self.assertAlmostEqual(sum(parts),early)
        page=(study.ROOT/'template.html').read_text()
        for text in (f'historical {early}–{late}-week',f'vs {early}–{late}<',f'({early}-z.release[0])',
                     "['20 h reference',[%s]]" % ','.join(f'{n:g}' for n in parts)):
            self.assertEqual(page.count(text),1,text)
        # So is what engineering has left after signed S, with early physics and without.
        left=[{round(r['release'][0]-r['pre_S']-2*r['play_weeks']-sum(self.data['rosters'][r['readers']]['read_days'])/5-2,1)
               for r in self.data['comparisons'] if r['advanced'] is moved} for moved in (True,False)]
        self.assertEqual([len(weeks) for weeks in left],[1,1])
        self.assertEqual(page.count('(m?{:g}:{:g})'.format(*(weeks.pop() for weeks in left))),1)

    def test_published(self):
        self.assertEqual(render.render(self.data),(study.ROOT/'explorer.html').read_text())


if __name__=='__main__':
    unittest.main()

