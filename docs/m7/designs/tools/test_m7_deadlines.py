"""D33 frozen recurrence sweeps and their resident word counts."""
from pathlib import Path
import sys
import unittest

if __package__:
    from .experiments import society as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import society as s


class DeadlineDirectory(unittest.TestCase):
    def test_delayed_invalidation_then_recertification(self):
        plan = s._Directory([5] * 64)
        self.assertEqual(plan.state, [s.SHARED])
        steps = [(0, [(0, None), (32, 3)], 1), (3, [], 1), (5, [], 1), (6, [(0, 6)], 1)]
        for (today, edits, period), mode in zip(steps, (s.DIRTY, s.SPLIT, s.FLAT, s.SHARED)):
            for day, i in sorted(plan.batch(edits, today, period)):
                if day + period > today:
                    plan.rearm(i, day + period)
            self.assertEqual(plan.state, [mode])
        s._deadline_trace([5] * 64, steps, retries=(2,))

        # Two packed words. Repeated edits invalidate a group only once.
        plan = s._Directory([8] * 1025)
        before = plan.words
        self.assertEqual(plan.batch([(0, 5), (0, 6), (1024, 7)], 3, 1), [])
        self.assertEqual(plan.words - before, 3 + 2 + 2 * 2)
        self.assertEqual(plan.batch([], 5, 1), [])  # Conservative early wake.
        self.assertEqual(plan.first, 6)

    def test_tagged_last_day_and_partial_groups(self):
        last = s.MAX_DAY
        s._deadline_trace([0, None, last], [(last, [], last), (last, [], 1)])
        for n in (0, 1, 15, 16, 17, 63, 64, 65, 160, 1023, 1024, 1025, 1280):
            s._deadline_trace([last] * n, [(last - 1, [], 1), (last, [], 1), (last, [], 1)],
                              reloads=(1,))
            if n:
                s._deadline_trace([0] * n, [(0, [(n - 1, None)], 1), (3, [(n - 1, 7)], 2),
                                            (9, [(0, 9)], 2), (10, [], 1)], retries=(1,))

    def test_retry_rebuilds_after_edits_before_delivery(self):
        # Initial shared build, one edit, full dirty visit, rebuild, shared
        # visit, exactly one rearm. The failed attempt delivers nothing.
        counts = s._deadline_trace([8], [(3, [(0, 1)], 2)], retries=(0,))
        self.assertEqual(counts[-1], 4 + 1 + 5 + 4 + 5 + 1)
        self.assertEqual(s._trace([0, 1], [(3, [], 2)]), (12, 19))

    def test_report_scope_and_controls(self):
        rows = [counts for _, counts in s._deadline_results()]
        self.assertEqual([r[:2] for r in rows[:3]], [(10657, 2229), (83457, 7969), (247233, 344673)])
        self.assertEqual([r[2:] for r in rows], [
            (10593, 10722, 2031), (83393, 83522, 4391), (165249, 83458, 86039),
            (108979, 89908, 32671), (93569, 93698, 96279), (247169, 247234, 248599),
            (83329, 83394, 84759), (23073, 23106, 26407)])
        # Four-day jumps touch every child, but no packed flags change.
        build = 1280 + 1 + 80 + 20 + 2
        self.assertEqual(rows[-1][-1], build + 16 * (1280 + 80 + 2 + 2 * (80 + 20) + 2))

    def test_reject_invalid_fixtures_before_expansion(self):
        for bad in (-1, True, 0.5, s.MAX_DAY + 1):
            with self.assertRaises(ValueError):
                s._deadline_trace([bad], [])
            for step in ((bad, [], 1), (0, [], bad), (0, [(0, bad)], 1), (0, [(bad, 0)], 1)):
                with self.assertRaises(ValueError):
                    s._deadline_trace([0], [step])
        for retries in ((0, 0), (1,), (False,), (-1,)):
            with self.assertRaises(ValueError):
                s._deadline_trace([0], [(0, [], 1)], retries=retries)
        with self.assertRaises(ValueError):
            s._deadline_trace([0], [(0, [], 0)])
        with self.assertRaisesRegex(ValueError, "staging"):
            s._deadline_trace([0], [(s.MAX_DAY, [], 1)])


if __name__ == "__main__":
    unittest.main()
