"""Run python3 -ISB designs/release-study/check.py from the kit root."""
import unittest
from pathlib import Path
import sys
from collections import Counter
import json

sys.path.insert(0, str(Path(__file__).resolve().parent))
import study
import pace
import reviews


class ReleaseChecks(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.data = study.build()

    def test_calendar_agreement(self):
        rows = self.data['scenarios']
        self.assertEqual(len(rows), 96)
        defaults = {10:104.7, 15:84.7, 20:74.7, 24:70.7, 25:68.7, 30:64.7}
        increments = dict(primary=0, relief_S=.8, relief_H=1.6, relief=2.4, fallback40=1.2, fallback59=5)
        for r in rows:
            if r['plan'] in increments and r['pace'][0] == r['pace'][1]:
                start = defaults[r['pace'][0]] + increments[r['plan']]
                self.assertEqual(r['comparable'], [round(start,1),round(start+2,1)])
            if r['plan'] == 'current' and r['pace']==(10,10):
                self.assertEqual(r['comparable'], [122.1,124.1])
            if r['plan'] == 'buffered' and r['pace']==(20,20):
                self.assertEqual(r['comparable'], [82.1,84.1])
            for i,row in enumerate(r['paths']):
                self.assertAlmostEqual(row['H']['ready_week'], r['comparable'][i]+200/168)
                self.assertAlmostEqual(row['H']['seal_week'], row['S']['ready_week']+5.1)

    def test_engineering_written_in_the_template(self):
        work = self.data['engineering']
        weeks = [f'{work[k]/5:g}' for k in ('before_S_days','after_signed_S_days')]
        page = (study.HERE/'template.html').read_text(encoding='utf-8')
        self.assertEqual(page.count('supplies {} and {} engineering weeks'.format(*weeks)),1)

    def test_reviewer_thresholds(self):
        r = self.data['rosters']
        for stage, target, minimum in [('S',20,5), ('H',40,9), ('H',20,26), ('H',28,13)]:
            self.assertEqual(min(int(n) for n in r if r[n][stage]['human_peak_hours']<=target), minimum)
        self.assertEqual(r['4']['S']['human_peak_hours'],22)
        self.assertEqual(r['10']['H']['human_peak_hours'],34)

    def test_other_review_caps(self):
        for readers in (1,2):
            r = reviews.report(tuple(range(1,45)),tuple(range(1,41)),readers)
            self.assertEqual(len(r['scenarios']),1760)
            self.assertEqual(r['review_person_hours'],1012+192*(readers-1))
            for row in r['scenarios']:
                for h,w in zip(row['peak_hours'], row['whole_weeks']):
                    self.assertLess((w-1)*row['hours'],h)
                    self.assertLessEqual(h,w*row['hours'])

    def test_independent_assignments(self):
        for n,plan in self.data['separated_assignments'].items():
            stage = plan['stage']
            roster = self.data['rosters'][n][stage]
            costs = roster['hours_each_by_history']
            scripts = plan['scripts_by_reviewer']
            self.assertEqual(Counter(k for v in scripts.values() for k in v),
                             Counter(k for v in roster['scripts_by_reviewer'].values() for k in v))
            lean = plan['six_script_readers']
            self.assertEqual(len(lean),6)
            self.assertTrue(all(len(v)==4 for v in lean.values()))
            self.assertEqual(Counter(k for v in scripts.values() for k in v),
                             Counter(k for v in lean.values() for k in v))
            assigned = Counter()
            names = set()
            for pair in plan['human_pairs']:
                members = pair['reviewers']
                self.assertEqual(len(set(members)), 2)
                self.assertFalse(names.intersection(members))
                names.update(members)
                items = pair['reading_hours_per_person_by_history_and_week']
                self.assertEqual(len({k.rsplit('/',1)[0] for k in items}),len(items))
                self.assertEqual(list(map(sum, zip(*items.values()))),pair['hours_each_by_week'])
                self.assertLessEqual(max(pair['hours_each_by_week']),plan['peak_read_hours_per_week'])
                for key, hours in items.items():
                    assigned[key] += 1
                    self.assertEqual(sum(hours),costs[key])
                    for person in members:
                        self.assertNotIn(key.replace('/campaign/','/script/'), scripts[person])
                        self.assertNotIn(key.replace('/campaign/','/script/'), lean.get(person,[]))
            self.assertEqual(names,set(scripts))
            self.assertTrue(set(lean) <= names)
            self.assertEqual(assigned, Counter(costs.keys()))

    def test_appointments_and_tampering(self):
        cal = pace.calendar()
        for buffered in (True,False):
            data = json.loads(json.dumps(pace.build(buffered=buffered,details=True)))
            self.assertEqual(len(data['waves']), 16)
            for row in data['waves']:
                slots, calls = row.pop('slots'), row.pop('interviews')
                def verify():
                    return pace.verify(cal,row['stage'],row['continuity_hours'],row['recall_days']//7,
                                       slots,calls,buffered)
                self.assertEqual(row,verify())
                k = next(iter(slots))
                for obj, field, value in [(slots[k],'device','wrong/1'),
                        (slots[k],'sessions',slots[k]['sessions'][:-1]), (calls[k][-1],2,0),
                        (slots[k]['sessions'][0],3,0), (calls[k][0],4,0)]:
                    saved = obj[field]
                    obj[field] = value
                    with self.assertRaises(ValueError):
                        verify()
                    obj[field] = saved

    def test_joins(self):
        def run(**kw):
            return study.timing(self.data['engineering'],self.data['review_plans']['primary'],
                                (20,20),1,**kw)
        base = run()
        self.assertAlmostEqual(run(machines=12)['H']['ready_week']-base['H']['ready_week'],200/168)
        self.assertAlmostEqual(run(gap=1,witness=.5,signatures=.5)['H']['ready_week'],74.7+200/168+4)
        for key,kw in [('motion',dict(animation_tail=4)),('route',dict(ballot_minutes=12)),
                       ('soak',dict(serial_days=175.2))]:
            waves = run(**kw)
            for row in waves.values():
                self.assertEqual(row['controlling'],key)
                self.assertAlmostEqual(row['ready_week']-row['seal_week'],max(row['paths_from_seal'].values()))
        for kw in [dict(throughput=0),dict(machines=0),dict(panel_hours=0),dict(witness=-1)]:
            with self.assertRaises(ValueError):
                run(**kw)

    def test_repeats(self):
        r = self.data['same_lock_one_campaign']
        self.assertEqual([r[s]['repeat'] for s in 'SH'], [3,7])
        self.assertAlmostEqual(r['S']['continuity_probability'],.1)
        self.assertAlmostEqual(r['H']['continuity_probability'],.26364583411930936)
        self.assertAlmostEqual(study.ratings('H', .01)['all_score_rules'],.3564363520766948)
        self.assertEqual(study.ratings('H',0)['all_score_rules'],1)

    def test_production(self):
        rows = self.data['production']
        self.assertEqual([r['scheduled_days'] for r in rows],[221,217.5,217.5])
        self.assertEqual([len(r['later_than_historical']) for r in rows],[16,0,0])
        self.assertEqual([len(r['later_than_active']) for r in rows],[19,19,19])

    def test_release_reservations(self):
        for name,expected in [('primary',1056),('relief',1160)]:
            waves = [self.data['assignments'][stage][name] for stage in "SH"]
            self.assertEqual(sum(w['reserved_hours'] for w in waves), expected)
            for wave in waves:
                for pair in wave['human_pairs']:
                    self.assertLessEqual(max(pair['hours_each_by_day']),4)
        for rate,play,staff in [(10,30,[2,3]), (15,20,[2,3]), (20,15,[3,8]),
                                (24,13,[3,7]), (25,12,[3,6])]:
            rows = study.qualification.appointments(rate,details=False)['waves']
            self.assertEqual(len(rows),4)
            for w in rows:
                self.assertEqual(w['play_weeks'],play)
                self.assertEqual(w['standby_interviewers'],staff['SH'.index(w['stage'])])
                self.assertEqual(w['backup_hours'],w['histories']/2 if rate>=20 else 0)
                if rate>=20:
                    self.assertEqual(w['devices'],w['histories'])
                    self.assertIsNone(w['shortest_reset_staffed_minutes_09_17'])


if __name__ == '__main__':
    unittest.main(verbosity=2)
