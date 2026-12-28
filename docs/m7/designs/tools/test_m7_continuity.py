"""Replay the qualification calendars and their separate reserve rosters."""
from collections import Counter
from itertools import product
import json
from pathlib import Path
import subprocess
import sys
import unittest

if __package__:
    from . import m7_qualification_bookings as bookings
    from . import m7_continuity as cadence, m7_continuity_recall as recall
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_qualification_bookings as bookings
    import m7_continuity as cadence
    import m7_continuity_recall as recall


class Continuity(unittest.TestCase):
    def test_round_trip_and_capacity(self):
        for pace, weeks, observers, standby, devices in (
                (10, 30, (2, 5), (2, 3), (10, 17)),
                (15, 20, (2, 7), (2, 3), (10, 21)),
                (20, 15, (5, 14), (3, 8), (14, 44)),
                (24, 13, (6, 18), (3, 7), (14, 44)),
                (25, 12, (5, 16), (3, 6), (14, 44))):
            rows = json.loads(json.dumps(bookings.appointments(pace)))
            self.assertEqual([(r['stage'], r['recall_days']) for r in rows],
                             [('S', 7), ('S', 14), ('H', 7), ('H', 14)])
            for row in rows:
                s = row['stage']
                i = 'SH'.index(s)
                lag = row['recall_days']//7
                slots, calls = row.pop('slots'), row.pop('interviews')
                alternatives = row.pop('protected_recalls', [])
                self.assertEqual(len(alternatives), row['protected_variants'])
                self.assertEqual((row['play_weeks'], row['through_recall']), (weeks, weeks+lag))
                self.assertEqual((row['histories'], row['play_hours']), ((14, 879), (44, 3358))[i])
                self.assertEqual((row['observers'], row['standby_interviewers'], row['devices']),
                                 (observers[i], standby[i], devices[i]))
                self.assertEqual(row['backup_hours'], (7, 22)[i] if pace >= 20 else 0)
                self.assertEqual(row['reserve_days_per_continuity_player'], 3 if pace == 24 else 0)
                if pace >= 20:
                    self.assertIsNone(row['shortest_reset_hours'])
                    audit = cadence.verify(s, pace, lag, slots, calls)
                    self.assertEqual(row['inventory']['ML/Android'], (2, 7)[i])
                    self.assertEqual(row['continuity_spare_hours'], 12 if pace == 24 else 0)
                    self.assertEqual(len(alternatives), (4, 16)[i] if pace == 24 else 1)
                    if lag == 1:
                        self.check_reserves(row, alternatives)
                else:
                    self.assertEqual(alternatives, [])
                    audit = bookings.verify(bookings.calendar(), s, pace, lag, slots, calls, True)
                self.assertEqual({k: row[k] for k in audit}, audit)
            self.assertEqual(rows, bookings.appointments(pace, details=False))
        for bad in (True, 10.0, 21, 30, '24', None):
            with self.assertRaises(ValueError):
                bookings.appointments(bad)

    def check_reserves(self, row, alternatives):
        stage, rate = row['stage'], row['continuity_hours']
        endings = set()
        for option in alternatives:
            slots = cadence.plan(stage, rate, option['lost'])
            base = cadence.interviews(stage, rate, slots, 1)
            keys = sorted(k for k in slots if '/continuity/' in k)
            endings.add(tuple(slots[k]['sessions'][-1][1] for k in keys))
            self.assertEqual(option['hours'], row['interview_hours_per_side'] + row['backup_hours'])
            self.assertLessEqual(option['interviewers'], row['standby_interviewers'])
            self.assertEqual(dict(lost=option['lost'], **recall.verify(slots, base, option['bookings'])),
                             option)
            for role in ('first', 'reserve'):
                self.assertEqual(Counter(k for _,_,_,k,r in option['bookings'] if r == role),
                                 Counter(slots.keys()))
        if rate == 24:
            self.assertEqual(endings, set(product(range(3, 7), repeat=1 if stage == 'S' else 2)))

    def test_missed_days_move_appointments_by_active_time(self):
        first, second = ('H/life/continuity/' + str(i) for i in (1, 2))
        lost = {first: [1, 6, 7], second: [73, 74]}
        slots = cadence.plan('H', 24, lost)
        for lag in (1, 2):
            calls = cadence.interviews('H', 24, slots, lag)
            audit = cadence.verify('H', 24, lag, slots, calls)
            self.assertEqual((audit['last_play_day'], audit['last_recall_day']), (6, 6))
            self.assertEqual(audit['minimum_continuity_hours_after_finish'], 0)
            for k, days in lost.items():
                sessions = slots[k]['sessions']
                attended = Counter(6*(w-1)+d for w,d,_,_ in sessions)
                self.assertTrue(attended.keys().isdisjoint(days))
                self.assertEqual(sorted(attended.values()), [4]*75)
                self.assertEqual([r[-1] for r in calls[k]], list(range(25, 301, 25)) + [0])
        self.assertEqual(recall.schedule('H', 24, lost)['hours'], 86)
        for bad in ([1, 2, 3, 4], [1, 1], [True], [2.0], [0], [79]):
            with self.assertRaises(ValueError):
                cadence.plan('H', 24, {first: bad})
        for rate in (20, 25):
            with self.assertRaises(ValueError):
                cadence.plan('H', rate, lost)
        with self.assertRaises(ValueError):
            cadence.plan('H', 24, {'H/life/town/1': [1]})

    def test_invalid_endpoints_and_reserves(self):
        slots = cadence.plan('H', 24)
        calls = cadence.interviews('H', 24, slots, 1)
        a, b = ('H/life/continuity/' + str(i) for i in (1, 2))
        sessions = slots[a]['sessions']
        for record, field, bad in (
                (slots[a], 'device', slots[b]['device']),
                (sessions[0], 3, slots[b]['sessions'][0][3]),
                (sessions[1], 2, 615), (sessions[25], 2, sessions[24][2]+90),
                (sessions[20], 3, sessions[0][3]), (sessions[0], 1, True),
                (calls[a][0], 3, calls[b][0][3]), (calls[a][0], 5, 24), (calls[a][-1], 0, 1)):
            saved = record[field]
            record[field] = bad
            with self.assertRaises(ValueError):
                cadence.verify('H', 24, 1, slots, calls)
            record[field] = saved
        rows = recall.schedule('H', 24)['bookings']
        backup = next(r for r in rows if r[3:] == [a, 'reserve'])
        other = next(r for r in rows if r[3:] == [b, 'reserve'])
        for field, bad in ((0, backup[0]+7*1440), (0, backup[0]-15), (1, other[1]),
                           (1, True), (2, 15), (4, 'first'), (4, 'retry')):
            saved = backup[field]
            backup[field] = bad
            with self.assertRaises(ValueError):
                recall.verify(slots, calls, rows)
            backup[field] = saved
        with self.assertRaises(ValueError):
            recall.verify(slots, calls, rows[:-1])

    def test_isolated_replay_command(self):
        command = [sys.executable, '-ISB', str(Path(recall.__file__).resolve()), 'H', '--missed']
        first, second = 'H/life/continuity/1', 'H/life/continuity/2'
        lost = {first: [1, 6, 7], second: [73, 74]}
        replay = json.loads(subprocess.check_output(command + [json.dumps(lost)]))
        self.assertTrue(replay['planning_only'])
        self.assertEqual(replay['remaining_reserve_days'], {first: 0, second: 1})
        self.assertEqual(replay['slots'], cadence.plan('H', 24, lost))
        self.assertEqual(replay['protected'], recall.schedule('H', 24, lost))
        self.assertEqual(replay['backup_hours'], 22)
        self.assertEqual([r['through_recall'] for r in replay['endpoints']], [14, 15])
        for raw in ('null', '[]', '{"H/life/continuity/1":[1,2,3,4]}',
                    '{"H/life/continuity/1":[1],"H/life/continuity/1":[2]}'):
            process = subprocess.run(command + [raw], capture_output=True)
            self.assertEqual((process.returncode, process.stdout), (2, b''))


if __name__ == '__main__':
    unittest.main()
