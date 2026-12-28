"""Independent checks of primary and relief schedules, including corrupted assignments."""
from copy import deepcopy
import unittest

if __package__:
    from . import m7_qualification_dispatch as dispatch
else:
    import m7_qualification_dispatch as dispatch


class Dispatch(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        cls.waves = dispatch.active()

    def setUp(self):
        self.plan = deepcopy(self.waves['H']['primary'])
        self.pairs = self.plan['human_pairs']

    def test_reservations_and_work(self):
        self.assertEqual(self.waves, dispatch.active())
        for stage, primary, relief, total, delay in [
            ('S', (12, 2, 12, 4, 288), (6, 5, 10, 5, 320), 252, .8),
            ('H', (24, 1, 28, 6, 768), (6, 5, 18, 10, 840), 760, 1.6),
        ]:
            for choice, expected in [('primary', primary), ('relief', relief)]:
                p = self.waves[stage][choice]
                self.assertEqual((len(p['script_readers']), p['script_days'], 2*len(p['human_pairs']),
                                  p['human_days'], p['reserved_hours']), expected)
                script = sum(map(sum, p['script_hours_by_day'].values()))
                self.assertEqual(script, 96)
                self.assertEqual(script + 2*sum(sum(pair['hours_each_by_day']) for pair in p['human_pairs']),
                                 total)
                for pair in p['human_pairs']:
                    self.assertLessEqual(max(pair['hours_each_by_day']), 4)
                    self.assertLessEqual(max(pair['hours_each_by_week']), 20)
                    for key, hours in pair['reading_hours_per_person_by_history_and_week'].items():
                        if '/life/' in key:
                            self.assertEqual(sum(h > 0 for h in hours), 1)
            self.assertEqual((relief[1]+relief[3]-primary[1]-primary[3])/5, delay)
        self.assertEqual(1280 - sum(w['primary']['reserved_hours'] for w in self.waves.values()), 224)

    def test_relief_preserves_weekly_rosters(self):
        for stage, count in [('S', 5), ('H', 9)]:
            wave = dispatch.reads.cal.wave(stage, 10, 1)
            roster = dispatch.reads.roster(stage, wave, count, 1)
            legacy = dispatch.assignments({str(count): {stage: roster}}, stage, count)
            plan = self.waves[stage]['relief']
            self.assertEqual(plan['script_readers'], legacy['six_script_readers'])
            for original, pair in zip(legacy['human_pairs'], plan['human_pairs']):
                self.assertEqual({key: pair[key] for key in original}, original)

    def reject(self, reason):
        with self.assertRaisesRegex(ValueError, reason):
            dispatch.verify('H', 'primary', self.plan)

    def test_script_conflict_even_with_complete_coverage(self):
        pre = self.plan['script_readers']
        person = self.pairs[0]['reviewers'][1]
        key = next(iter(self.pairs[0]['reading_hours_per_person_by_history_and_day']))
        other = next(r for r in pre if key.replace('/campaign/', '/script/') in pre[r])
        pre[person], pre[other] = pre[other], pre[person]
        self.reject("script conflict")

    def test_duplicate_reader(self):
        self.pairs[1]['reviewers'][1] = self.pairs[0]['reviewers'][0]
        self.reject("reader independence")

    def test_related_histories_even_with_complete_coverage(self):
        for pair, other, key, replacement in [
            (0, 4, 'H/campaign/adventurer/mundane', 'H/campaign/explorer/selective'),
            (12, 13, 'H/life/upbringing/1', 'H/life/wilderness/2'),
        ]:
            with self.subTest(key=key):
                self.plan = deepcopy(self.waves['H']['primary'])
                for period in ('week', 'day'):
                    field = 'reading_hours_per_person_by_history_and_' + period
                    a, b = (self.plan['human_pairs'][i][field] for i in (pair, other))
                    a[replacement], b[key] = a.pop(key), b.pop(replacement)
                self.reject("related histories")

    def test_life_boundary_even_with_matching_totals(self):
        pair = self.pairs[-1]
        for period, values in [('day', [0, 0, 0, 0, 1, 1]), ('week', [1, 1])]:
            for study in ('upbringing', 'wilderness'):
                pair['reading_hours_per_person_by_history_and_'+period][f'H/life/{study}/2'] = values
        self.reject("life study spans weeks")

    def test_daily_overload_even_with_matching_weeks(self):
        pair = self.pairs[0]
        hours = pair['reading_hours_per_person_by_history_and_day']['H/campaign/explorer/mundane']
        for values in [hours, pair['hours_each_by_day']]:
            values[1] += 1
            values[2] -= 1
        self.reject("daily capacity")

    def test_script_overload(self):
        self.plan['script_hours_by_day']['P01A'] = [8]
        self.reject("script days")

    def test_stale_weekly_totals(self):
        self.pairs[0]['hours_each_by_week'] = [19, 5]
        self.reject("weekly capacity")


if __name__ == '__main__':
    unittest.main()
