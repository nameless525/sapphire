"""D33 resident date traffic. Every candidate shares the day-major oracle."""
from itertools import product
from math import gcd
from pathlib import Path
from random import Random
import sys
import unittest

if __package__:
    from .experiments import society as s
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from experiments import society as s


Sweep = s._DateSweep


def trace(initial, steps, reloads=(), retries=()):
    return s._deadline_trace(initial, steps, reloads, retries, extra=(Sweep,))


class _DirectoryFallback(s._BatchFlat):
    def _rebuild_directory(self):
        self.words += int(self.directory is None)  # mode change only on first entry
        self.directory = s._Directory(self.dates)
        self.dates = self.directory.dates
        self.first = self.directory.first
        self.words += self.directory.words

    def _directory_batch(self, edits, today, period):
        if self.directory is None:
            self._rebuild_directory()
        directory = self.directory
        before = directory.words
        try:
            return directory.batch(edits, today, period)
        finally:
            # The directory owns abort recovery. Include that cost exactly once.
            self.dates = directory.dates
            self.first = directory.first
            self.words += directory.words - before


def calendar_plan(period, *, split=None):
    """Certify-once proof for a fixed positive period. Reload derives all hints anew.

    This is the older guard. The native guard arm in experiments/society_dates.rs is now
    the 64-day TimeWheel (s._HHTimeWheel models it), so these word counts belong to the
    proof only and do not describe the native timings.
    """
    if not s._day(period) or not period:
        raise ValueError("invalid period")
    if split is not None and (type(split) is not int or not 0 <= split < period):
        raise ValueError("invalid independent slot")

    class Guard(_DirectoryFallback):
        def __init__(self, dates):
            self.dates = s._initial_dates(dates)
            if len(self.dates) > 1280:
                raise ValueError("calendar capacity")
            self.words = 0
            self.directory = None
            if not self._prove():
                self._rebuild_directory()

        def _prove(self):
            if split is not None:
                return self._regular_except_one()
            # Only a trailing vacant suffix is allowed. Reuse the last live
            # date during the forward verification so we read each lane once.
            self.count = len(self.dates)
            while self.count:
                last = self.dates[self.count-1]
                self.words += 1
                if last is not None:
                    break
                self.count -= 1
            if not self.count:
                return False
            low, high, prev, step = s.MAX_DAY, 0, None, None
            for i in range(self.count):
                value = last
                if i + 1 != self.count:
                    value = self.dates[i]
                    self.words += 1
                if value is None:
                    return False
                if not i:
                    opening = value
                    if abs(value - last) >= period:
                        return False
                elif i == 1:
                    step = (value - prev) % period
                elif value - prev not in (step, step - period):
                    return False
                low, high, prev = min(low, value), max(high, value), value
                if high - low >= period:
                    return False
            if low == high:
                self.inverse = self.origin = 0
            elif period <= self.count and gcd(step, period) == 1:
                self.inverse = pow(step, -1, period)
                self.origin = opening % period
            else:
                return False
            self.first = low
            self.words += 2 + (self.count < len(self.dates))  # root, descriptor, optional prefix length
            return True

        def _regular_except_one(self):
            # Profile names one independently scheduled slot in advance.
            # Two adjacent regular slots recover the candidate permutation.
            if len(self.dates) != period or period < 4:
                return False
            i = 2 if split < 2 else 0
            a, b = self.dates[i], self.dates[i+1]
            self.words += 2
            if a is None or b is None or gcd(b-a, period) != 1:
                return False
            stride = (b-a) % period
            self.inverse = pow(stride, -1, period)
            self.origin = (a-i*stride) % period
            low, high = min(a, b), max(a, b)
            for j in range(period):
                if j in (i, i+1, split):
                    continue
                date = self.dates[j]
                self.words += 1
                if date is None or (date-self.origin-stride*j) % period:
                    return False
                low, high = min(low, date), max(high, date)
            if high-low >= period:
                return False
            self.regular = low
            self.words += 3  # regular root, descriptor, independent ordinal
            return True

        def _split_batch(self, changes, today):
            self.words += 2  # ordinal and independent date, even on replacements
            other = self.dates[split]
            staged = []
            for _, other in changes:
                self.dates[split] = other
                self.words += 1
            # Inspection only, including on failure. Regular dates and the
            # regular root stay unchanged until staging succeeds.
            self.first = s._minimum((self.regular, other))
            following = s._expand(other, split, today, period, staged)
            self.words += 1  # regular root
            day = self.regular
            slot = ((day-self.origin)*self.inverse) % period
            while day <= today:
                if len(staged) >= s.STAGE_LIMIT:
                    raise ValueError("fixture staging capacity")
                staged.append((day, slot))
                day, slot = day+1, (slot+self.inverse) % period
                if slot == split:
                    day, slot = day+1, (slot+self.inverse) % period
            self.words += int(day != self.regular)
            self.regular = day
            self.first = s._minimum((day, following))
            return staged

        def batch(self, edits, today, actual):
            changes = s._freeze(edits, len(self.dates), today, actual)
            self.words += 1  # mode for every batch, including dirty or sleeping
            if (self.directory is not None or any(i != split for i, _ in changes)
                    or actual != period or today + period > s.MAX_DAY):
                return self._directory_batch(changes, today, actual)
            if split is not None:
                return self._split_batch(changes, today)
            self.words += 1
            if self.first > today:
                return []
            self.words += self.count < len(self.dates)
            # Equal rows pay together every period. Otherwise all phases exist
            # and each day's matching slots form one ascending residue class.
            spacing, cadence = (period, 1) if self.inverse else (1, period)
            start = ((self.first - self.origin) * self.inverse) % spacing
            staged = []
            for day in range(self.first, today + 1, cadence):
                lanes = range(start, self.count, spacing)
                if len(staged) + len(lanes) > s.STAGE_LIMIT:
                    raise ValueError("fixture staging capacity")
                staged.extend((day, i) for i in lanes)
                start = (start + self.inverse) % spacing
            self.first = day + cadence
            self.words += 1
            return staged

    return Guard


def guarded(initial, steps, period, reloads=(), retries=()):
    return s._deadline_trace(initial, steps, reloads, retries, extra=(Sweep, calendar_plan(period)),
                             with_staging=True)


def close_rows(n, *, separate=False):
    """Replay the same 64-day inputs as experiments/society_close.rs."""
    for name, period, jump in (("ordered", n, 1), ("permuted", n, 1), ("shuffled", n, 1),
                              ("late-change", n, 1), ("uniform", 1, 1), ("weekly", 7, 1),
                              ("weekly-jump", 7, 7), ("closure", n, 8),
                              ("funded-daily", 1, 1), ("funded-weekly", 7, 1)):
        if separate and name != "closure":
            continue
        dates = [i if name in ("ordered", "shuffled") else i*37 % period for i in range(n)]
        if name.startswith("funded-"):
            length = 2*n//5
            dates[length:] = [None]*(n-length)
        elif name == "shuffled":
            seed = 33
            for i in reversed(range(1, n)):
                seed = (1664525*seed + 1013904223) % 2**32
                j = seed % (i+1)
                dates[i], dates[j] = dates[j], dates[i]
        elif name == "late-change":
            dates[-1] += period
        steps, reloads, day = [], [], 0
        while day < 64:
            end, edits = min(day+jump, 64), []
            if name == "closure":
                end = min(end, next(stop for stop in (13, 27, 41, 64) if stop > day))
                if day in (13, 41):
                    edits.append((dates.index(13), None if day == 13 else day))
                elif day == 27:
                    reloads.append(len(steps))
            steps.append((end-1, edits, period))
            day = end
        if separate:
            split = dates.index(13)
            plans = calendar_plan(n), calendar_plan(n, split=split)
            yield name, s._deadline_trace(dates, steps, reloads, extra=plans, with_staging=True)[-3:]
        else:
            yield name, guarded(dates, steps, period, reloads)[-3:]


def split_rows(n):
    yield from close_rows(n, separate=True)
    for name in ("vacant", "changed", "another", "stable"):
        dates, steps = s._daily_case(n)
        split = 0 if name == "vacant" else n-1
        if name == "vacant":
            dates[0] = None
        if name in ("changed", "another"):
            slot = split - (name == "another")
            steps = [(day, [(slot, n+day)], n) for day in range(64)]
        plans = calendar_plan(n), calendar_plan(n, split=split)
        yield name, s._deadline_trace(dates, steps, extra=plans, with_staging=True)[-3:]


class GuardedDates(unittest.TestCase):
    def test_separate_slot_whole_cost_with_fallback_and_no_edits(self):
        self.assertEqual(dict(split_rows(1280)), {
            "closure": (4826, 6760, 2931),
            "vacant": (4597, 4664, 1916),
            "changed": (9063, 10410, 1986),
            "another": (9063, 10410, 10410),
            "stable": (4647, 1794, 1922),
        })

    def test_independent_phase_holes_same_day_ties_retries_and_overflow(self):
        for n in (4, 5, 8, 13):
            for index in range(n):
                plan = calendar_plan(n, split=index)
                for stride in (1, n-1):
                    dates = [(2 + stride*i) % n for i in range(n)]
                    dates[index] = None
                    self.assertIsNone(plan(dates).directory)
                    steps = [(0, [], n), (2*n, [(index, 0)], n),
                             (4*n, [(index, 8*n), (index, None)], n),
                             (6*n, [(index, 1)], n), (7*n, [((index+1) % n, None)], n)]
                    s._deadline_trace(dates, steps, (1, 3), (1, 2, 4), extra=(plan,))
                    dates[(index+1) % n] = None
                    self.assertIsNotNone(plan(dates).directory)
        for index in (True, 1., -1, 4):
            self.assertRaises(ValueError, calendar_plan, 4, split=index)
        plan = calendar_plan(4, split=2)
        self.assertIsNotNone(plan([0, 1, None, 7]).directory)
        self.assertIsNotNone(plan([0, 1, None, 2]).directory)
        last = s.MAX_DAY
        s._deadline_trace(range(last-3, last+1), [(last, [], 4)], extra=(plan,))
        s._deadline_trace(range(4), [(4, [], 5)], extra=(plan,))

    def test_split_overflow_keeps_edits_without_advancing_either_schedule(self):
        Plan = calendar_plan(4, split=2)
        live = Plan(range(4))
        before = live.words
        # The regular rows exhaust the stage after the cancellation.
        self.assertRaisesRegex(ValueError, "staging", live.batch, [(2, None)], 2*s.STAGE_LIMIT, 4)
        self.assertEqual(live.words - before, 5)  # mode, ordinal, date, edit, regular root
        self.assertEqual(live.regular, 0)
        s._verify_summary(live, [0, 1, None, 3])
        self.assertEqual(live.batch([], 3, 4), [(0, 0), (1, 1), (3, 3)])

        # The independent row alone overflows, before reading the regular root.
        live = Plan(range(4, 8))
        before = live.words
        self.assertRaisesRegex(ValueError, "staging", live.batch, [(2, None), (2, 1)],
                               4*s.STAGE_LIMIT+1, 4)
        self.assertEqual(live.words - before, 5)
        self.assertEqual(live.regular, 4)
        s._verify_summary(live, [4, 5, 1, 7])
        self.assertEqual(live.batch([], 1, 4), [(1, 2)])

    def test_inclusive_traffic_and_replay(self):
        for n in (160, 1280):
            for stride in (1, 37):
                initial, steps = s._daily_case(n, stride=stride)
                self.assertEqual(guarded(initial, steps, n)[-1], n + 2 + 64 * (3 + 1 + 4))
            initial, steps = s._daily_case(n, dense=True)
            self.assertEqual(guarded(initial, steps[:8], 1)[-1], n + 2 + 8 * (3 + 5*n))
            late = list(range(n))
            late[-1] += n
            d, old, new = guarded(late, [(day, [], n) for day in range(64)], n)[-3:]
            self.assertEqual(new, d + 2 + 1 + 64)
            self.assertLess(new, old)

    def test_all_phases_and_slot_order_including_ragged_last_period(self):
        for period in range(1, 15):
            Plan = calendar_plan(period)
            for step in range(period):
                for n in (period, 2*period+1):
                    dates = [23 + (7 + i*step) % period for i in range(n)]
                    plan = Plan(dates)
                    self.assertEqual(plan.directory is None, not step or gcd(step, period) == 1)
                    if plan.directory is None:
                        expected = sorted((day, i) for i, date in enumerate(dates)
                                          for day in range(date, 107, period))
                        self.assertEqual(plan.batch([], 106, period), expected)
                    guarded(dates, [(12, [], period), (31, [], period), (106, [], period)],
                            period, reloads=(1,), retries=(2,))

    def test_irregular_holes_false_phase_and_period_change(self):
        rng = Random(33)
        for n in (5, 17, 160, 1280):
            dates, steps = s._daily_case(n, stride=37)
            shuffled = dates[:]
            rng.shuffle(shuffled)
            for source in (shuffled, dates[:-1]+[None], dates[:-1]+[dates[-1]+n],
                           dates[:-1]+[dates[-2]], dates[:-1]):
                self.assertIsNotNone(calendar_plan(n)(source).directory)
                guarded(source, steps, n, retries=(2,))
        guarded(range(8), [(0, [], 8), (2, [], 3), (7, [(4, None)], 8)], 8)
        guarded([1]*4, [(4, [], 9), (23, [], 9)], 9)

    def test_close_exactly_at_due_then_rehire_after_reload(self):
        initial, steps = s._daily_case(160, stride=37)
        departing = initial.index(13)
        steps[13] = (13, [(departing, None)], 160)
        steps[41] = (41, [(departing, 41)], 160)
        guarded(initial, steps, 160, reloads=(14, 43), retries=(13, 41))
        plan = calendar_plan(160)(initial)
        self.assertEqual(plan.batch([], 12, 160)[-1][0], 12)
        for i, date in enumerate(initial):
            if date <= 12:
                plan.rearm(i, date+160)
        self.assertEqual(plan.batch(steps[13][1], 13, 160), [])
        self.assertIsNotNone(plan.directory)

    def test_fallback_and_close_costs_stay_visible(self):
        for n, shuffled, closure in ((160, 2332, 1771), (1280, 4716, 6760)):
            rows = dict(close_rows(n))
            self.assertEqual(rows["shuffled"][-1], shuffled)
            self.assertEqual(rows["closure"][-1], closure)
            self.assertEqual(rows["late-change"][2] - rows["late-change"][0], 67)
            self.assertEqual(rows["weekly-jump"][2] + 54*3, rows["weekly"][2])
            self.assertEqual(rows["funded-daily"][2], n + 3 + 64*(4 + 2*n))

    def test_paid_prefix_ends_at_the_last_live_slot(self):
        for n in (1, 7, 64, 512):
            dates = [i*37 % 7 for i in range(n)] + [None]*11
            guarded(dates, [(0, [], 7), (8, [], 7), (11, [(n+3, 9)], 7)], 7, retries=(1,))
            if n > 1:
                dates[2] = None
                self.assertIsNotNone(calendar_plan(7)(dates).directory)

    def test_terminal_day_bad_edits_and_full_staging(self):
        last = s.MAX_DAY
        guarded([last-1, last], [(last-1, [], 2), (last, [], 2)], 2, retries=(1,))
        guarded([None, last], [(last, [], 1)], 1)
        for bad in (0, -1, True, 1., last+1):
            self.assertRaises(ValueError, calendar_plan, bad)
        plan = calendar_plan(1)([0]*16)
        before = plan.words
        self.assertRaises(ValueError, plan.batch, [(0, None), (16, 3)], 3, 1)
        self.assertEqual(plan.words, before)
        self.assertRaises(ValueError, plan.batch, [], s.STAGE_LIMIT, 1)
        self.assertEqual((plan.first, plan.dates), (0, [0]*16))


class DateAccounting(unittest.TestCase):
    def test_day_order_agrees_with_an_independent_calendar_scan(self):
        # Deliberately keep the simple scan independent of all optimized
        # recurrences. Include vacancies, partial ties and terminal rearm.
        for start in (0, s.MAX_DAY - 12):
            values = (None, start, start + 1, start + 2, start + 5, s.MAX_DAY)
            for initial in product(values, repeat=4):
                for offset, period in product((0, 2, 4, 12), (1, 2, 3, 5, s.MAX_DAY)):
                    today = start + offset
                    live = list(initial)
                    journal = []
                    for day in range(start, today + 1):
                        for i, date in enumerate(live):
                            if day == date:
                                journal.append((day, i))
                                following = day + period
                                live[i] = following if following <= s.MAX_DAY else None
                    due = sorted((d, i) for i, d in enumerate(initial) if d is not None and d <= today)
                    actual = list(initial)
                    result = s._day_major(actual, due, today, period)
                    self.assertEqual((result, actual), (journal, live))

    def test_day_order_preflights_the_whole_journal_even_on_shared_dates(self):
        for initial in ([0], [0, 0], [0, 1]):
            due = [(date, i) for i, date in enumerate(initial)]
            last = (s.STAGE_LIMIT + sum(initial)) // len(initial) - 1
            calendar = initial.copy()
            rows = s._day_major(calendar, due, last, 1)
            self.assertEqual(len(rows), len(initial) * (last + 1) - sum(initial))
            self.assertEqual(calendar, [last + 1] * len(initial))
            calendar = initial.copy()
            with self.assertRaisesRegex(ValueError, "staging capacity"):
                s._day_major(calendar, due, last + 1, 1)
            self.assertEqual(calendar, initial)

    def test_same_eight_traces_with_all_costs(self):
        rows = [costs for _, costs in s._deadline_results(extra=(Sweep,))]
        self.assertEqual([c[-1] for c in rows], [
            674, 1794, 83458, 28609, 12802, 165314, 83394, 4586])
        # Initial date reads, summary stores, every rearm (including expiry),
        # edit and probe. No statistical averaging across workloads.
        for n, row in zip((160, 1280), rows):
            self.assertEqual(row[-1], n + 2 + 64 * (4 + 1 + 2 + 1))
        n = 1280
        self.assertEqual(rows[2][-1], n + 2 + 64 * (4 + n))
        self.assertEqual(rows[4][-1], n + 2 + 64 * (4 + 16 + 160))
        self.assertEqual(rows[5][-1], n + 2 + 64 * (3 + n + n))
        self.assertEqual(rows[6][-1], 65 * (n + 2) + 64)
        self.assertEqual(rows[7][-1], n + 2 + 40 + 16 * (4 + 40 + 80 + 80))
        # Lower bound adding one write and read of a (day,slot) pair per
        # occurrence, before sorting, funding or actual delivery work.
        self.assertEqual([(a + 4 * count, b + 4 * count) for (*_, a, b), count in (
            (rows[2], 81920), (rows[4], 10240), (rows[7], 1280))],
            [(413719, 411138), (137239, 53762), (31527, 9706)])

    def test_shape_loss_is_charged(self):
        n = 1280
        # Ordered single no-op vs changing the last deadline on every sweep.
        for changing, cost in ((False, 1922), (True, 83586)):
            steps = [(d, [(n - 1, n + d if changing else n - 1)], n) for d in range(64)]
            self.assertEqual(trace(range(n), steps)[-2:], (8807, cost))
        scattered, steps = s._daily_case(n, stride=37)
        self.assertEqual(trace(scattered, steps)[-2:], (4391, 83522))
        almost_full = [None] + list(range(1, n))
        self.assertEqual(trace(almost_full, steps)[-2:], (4345, 84735))
        # A repeated tile with just one different value cannot use REPEAT.
        uneven = [i % 8 for i in range(n)]
        uneven[-1] = 9
        self.assertEqual(trace(uneven, [(d, [], 8) for d in range(64)])[-1], 93697)

    def test_reloads_retries_and_tagged_maximum(self):
        self.assertEqual(trace([8], [(3, [(0, 1)], 2)], retries=(0,))[-1],
                         3 + 4 + 3 + 4 + 1)
        retried = s._deadline_trace([8], [(3, [(0, 1)], 2)], retries=(0,),
                                    extra=(Sweep,), with_staging=True)
        self.assertEqual(retried[-1], 15 + 2 * (2 + 2 + 2))  # two writes, one read per occurrence
        last = s.MAX_DAY
        for n in (0, 1, 15, 16, 17, 31, 32, 33, 63, 64, 65, 160, 1280):
            trace([last] * n, [(last - 1, [], 2), (last, [], 2), (last, [], 1)],
                  reloads=(1,), retries=(0, 1))
            if n:
                # First differing live bit can be in the very last word.
                for base, changed in ((None, last), (last, None)):
                    plan = Sweep([base] * (n - 1) + [changed])
                    s._verify_summary(plan, plan.dates[:])
                    self.assertEqual(plan.words, n + 2 + ((n + 31) // 32 if n > 1 else 0))
                    trace(plan.dates, [(last, [], 1)], retries=(0,))

    def test_over_capacity_and_malformed_batches(self):
        self.assertRaises(ValueError, Sweep, [0] * 1281)
        self.assertRaisesRegex(ValueError, "staging", trace, [0], [(s.MAX_DAY, [], 1)])
        plan = Sweep([5] * 32)
        before = plan.words
        for edits in ([(0, 1), (32, 0)], [(False, 0)], [(1, -1)], [(3, 1.0)]):
            self.assertRaises(ValueError, plan.batch, edits, 2, 5)
            self.assertEqual(plan.words, before)
            s._verify_summary(plan, [5] * 32)


class CalendarProofs(unittest.TestCase):
    def test_striped_ties_are_already_in_slot_order(self):
        plan = Sweep([i % 8 for i in range(1280)])
        self.assertEqual(plan.batch([], 0, 8), [(0, i) for i in range(0, 1280, 8)])

    def test_rotations_with_equal_dates_and_multiple_periods(self):
        for values in product(range(3), repeat=4):
            for period in (1, 2, 3, 5):
                trace(values, [(0, [], period), (2, [], period), (19, [], period),
                               (24, [], 2)], retries=(2,))
        # An incoming ring with a spread equal to the period must rescan.
        ring = Sweep([3, 4, 1, 1])
        self.assertEqual((ring.mode, ring.cursor), (Sweep.RING, 2))
        self.assertEqual(sorted(ring.batch([], 1, 3)), [(1, 2), (1, 3)])
        self.assertEqual(ring.words, 6 + 4 + 1 + 4)

    def test_tiled_rearm_with_gaps_in_time_then_a_delayed_edit(self):
        dates = [i % 7 for i in range(16)] * 8
        self.assertEqual(Sweep(dates).mode, Sweep.REPEAT)
        steps = [(0, [], 7), (30, [], 8), (30, [(127, None)], 5),
                 (31, [(0, 33), (0, 36)], 2), (40, [], 8), (45, [(127, 46)], 7)]
        trace(dates, steps, reloads=(1, 4), retries=(0, 3, 5))

    def test_duplicate_edit_is_not_a_full_rewrite(self):
        plan = Sweep([1, 2, 8])
        plan.batch([(0, 12), (1, 12), (1, 12)], 0, 2)
        self.assertEqual(plan.mode, Sweep.SCAN)
        self.assertEqual(plan.batch([], 8, 2), [(8, 2)])
        for edits in ([(2, 5), (1, 5), (0, 5)], [(0, 5), (1, 5), (2, 5)],
                      [(0, 5), (1, 5), (2, None)], [(0, 5), (1, 5), (2, 4)]):
            trace([1, 2, 8], [(0, edits, 1), (4, [], 1), (5, [], 1)])

    def test_all_small_calendars_across_nonuniform_edits(self):
        for initial in product((None, 0, 2, 8), repeat=4):
            trace(initial, [(0, [], 2), (1, [(1, 7), (1, 9)], 4), (2, [(2, None)], 1),
                            (7, [], 3), (8, [(0, None), (3, 6)], 3), (12, [], 2)],
                  reloads=(2,), retries=(1, 4))


class HHTimeWheelTests(unittest.TestCase):
    def test_hhtw_fuzz_and_edge_cases(self):
        rng = Random(33001)
        for n in (1, 16, 64, 160, 1280):
            start = [rng.choice([None, 0, 5, 17, 63, 64, 129, s.MAX_DAY]) for _ in range(n)]
            steps = []
            for today in range(0, 260, 13):
                edits = [(rng.randrange(n), rng.choice([None, today, today + 3, today + 90]))
                         for _ in range(min(n, 6))]
                steps.append((today, edits, rng.randrange(1, 40)))
            s._deadline_trace(start, steps, reloads=(2, 7), retries=(1, 5), extra=(s._HHTimeWheel,))
        s._deadline_trace([None] * 160, [(d, [], 1) for d in range(8)],
                          reloads=range(8), extra=(s._HHTimeWheel,))
        s._deadline_trace([s.MAX_DAY - 1, s.MAX_DAY],
                          [(s.MAX_DAY - 1, [], 2), (s.MAX_DAY, [], 2)],
                          extra=(s._HHTimeWheel,))

    def test_reg_dirty_and_cow_abi_zero_regression(self):
        image = Random(44005).randbytes(65536)
        dense_calls = [([(s.SCRATCH, bytes(len(image) - s.SCRATCH))], True)] * 64 + [([], True)]
        base, opt = s._guest_trace_reg(image, dense_calls)
        self.assertLessEqual(opt, base)
        for _, (base_a, opt_a) in s._abi_results_cow():
            self.assertLessEqual(opt_a, base_a)


def comparison_rows():
    dense, days = s._daily_case(160, dense=True)
    for name, fixture, ref, scope in (
        ("ordered dates", s._daily_case(160), -3,
         "Directory vs 64-day HH-TW, one of 160 due daily for 64 days"),
        ("scattered dates", s._daily_case(160, stride=37), -3,
         "Directory vs permutation-invariant 64-day HH-TW on stride-37 dates"),
        ("uniform payroll", (dense, days[:8]), 3,
         "Equality control vs 64-day HH-TW uniform cohort, all 160 due daily for eight days"),
        ("four-day jumps", s._four_day_case(), 2,
         "Fused flat vs 64-day HH-TW tzcnt jump wheel, 80 live among 1,280 over 16 jumps"),
    ):
        costs = s._deadline_trace(*fixture, extra=(Sweep, s._HHTimeWheel), with_staging=True)
        assert costs[ref] == min(costs[:-2])
        yield (f"D33 {name}", "u32 accesses", costs[ref], costs[-1],
               scope + ". Includes build, rearm and one pair write and read per occurrence. Excludes sort and settlement.")


class DateWindow(_DirectoryFallback):
    """Index one slot per upcoming day, in the directory's own storage."""

    def __init__(self, dates):
        super().__init__(dates)
        n = len(self.dates)
        if n > 1280:
            raise ValueError("calendar capacity")
        # Derive the layout from the fixed column length. One-based ordinals
        # leave zero free for duplicate detection, even when slot zero is due.
        blocks = (n + s.BLOCK - 1) // s.BLOCK
        groups = (blocks + s.GROUP - 1) // s.GROUP
        self.space = blocks + groups + (groups + 15) // 16
        self.bits = 8 if n <= 255 else 16
        self.pack = 32 // self.bits
        self.width = min(n, self.space * self.pack)
        self.cursor = self.width
        self.words += 1  # mode and cursor in addition to the canonical minimum
        self.table = self.directory = None

    def _prove(self):
        self.table = None  # reuse the same words on renewal
        size = (self.width + self.pack - 1) // self.pack
        self.table = [0] * size
        self.words += size
        filled = 0
        for ordinal, date in enumerate(self.dates, 1):
            self.words += 1
            if date is None or date >= self.first + self.width:
                continue
            if date < self.first:
                return False
            word, lane = divmod(date - self.first, self.pack)
            shift = self.bits * lane
            before = self.table[word]
            self.words += 1
            if (before >> shift) & ((1 << self.bits) - 1):
                return False
            self.table[word] = before | (ordinal << shift)
            self.words += 1
            filled += 1
        return filled == self.width

    def _window(self, today, period):
        self.words += 1  # root
        span = today + 1 - self.first
        if span <= 0:
            return []
        if span > self.width or period < self.width or today + period > s.MAX_DAY:
            return None
        # Renew from canonical rows before staging when a jump would straddle
        # two windows. A successor cannot land inside the current window.
        start = self.cursor
        if start + span > self.width:
            if not self._prove():
                return None
            start = 0
        staged = []
        for offset in range(span):
            word, lane = divmod(start + offset, self.pack)
            value = self.table[word] >> (lane * self.bits)
            self.words += 1
            ordinal = value & ((1 << self.bits) - 1)
            staged.append((self.first + offset, ordinal - 1))
        self.cursor = start + span
        self.first = today + 1  # conservative at the window end
        self.words += 2
        return staged

    def batch(self, edits, today, period):
        edits = s._freeze(edits, len(self.dates), today, period)
        self.words += 1  # mode and cursor, even after fallback
        if self.directory is None and not edits:
            staged = self._window(today, period)
            if staged is not None:
                return staged
        self.table = None
        return self._directory_batch(edits, today, period)


def window_rows(n):
    dates, steps = s._daily_case(n, stride=37)
    # Same deterministic shuffle as --close, with no assumed stride.
    shuffled = list(range(n))
    seed = 33
    for i in reversed(range(1, n)):
        seed = (1664525*seed + 1013904223) % 2**32
        j = seed % (i+1)
        shuffled[i], shuffled[j] = shuffled[j], shuffled[i]
    for name, initial, cuts, loads in (
        ("permuted", dates, steps, ()),
        ("shuffled", shuffled, steps, ()),
        ("short", shuffled, steps[:8], ()),
        ("reload", shuffled, steps, range(64)),
        ("changed", shuffled, [(d, [(n - 1, n + d)], n) for d in range(64)], ()),
    ):
        totals = s._deadline_trace(initial, cuts, loads, extra=(Sweep, calendar_plan(n), DateWindow),
                                   with_staging=True)
        yield name, totals[-4:]


class DateWindowTests(unittest.TestCase):
    def test_directory_lease_and_all_accesses(self):
        for n, width, size, control, window, short, reloads, edits in (
            (160, 56, 64, (2263, 10978, 2332), 1374, (437, 528), (13463, 29474), (4263, 4490)),
            (1280, 204, 416, (4647, 83778, 4716), 3712, (1791, 3152), (93159, 198530), (8997, 10344)),
        ):
            plan = DateWindow(range(n))
            self.assertEqual((plan.width, 4*(plan.space+2)), (width, size))
            proof = n + plan.space + 2*width  # full scan, clear and packed read-modify-write
            rounds = (64 + width - 1) // width
            self.assertEqual(n + 2 + rounds*proof + 64*(4 + 1 + 1 + 4), window)
            rows = dict(window_rows(n))
            self.assertEqual(rows["shuffled"], (*control, window))
            self.assertEqual(rows["permuted"], (*control[:2], n + 2 + 64*8, window))
            for name, costs in (("short", short), ("reload", reloads), ("changed", edits)):
                self.assertEqual((rows[name][0], rows[name][-1]), costs)

    def test_break_even_against_cheapest_directory_groups(self):
        for n, build, daily, threshold in ((160, 175, 31, 14), (1280, 1383, 51, 42)):
            # MC's last two blocks give the lowest directory cost. All DA
            # groups have four blocks. Put the earliest dates there first.
            dates = list(range(64, n)) + list(reversed(range(64)))
            plan = DateWindow(dates)
            proof = n + plan.space + 2*plan.width
            for days in (threshold-1, threshold, plan.width+1):
                steps = [(day, [], n) for day in range(days)]
                direct, window = s._deadline_trace(dates, steps, extra=(DateWindow,),
                                                   with_staging=True)[-2:]
                if days <= threshold:
                    self.assertEqual(direct, build + daily*days)
                self.assertEqual(window < direct, days >= threshold)
            # The first renewal still wins at the lower bound, and every
            # complete window thereafter increases the difference.
            self.assertLess(n + 2 + 2*proof, build + (daily-10)*(plan.width+1))
            self.assertLess(proof, (daily-10)*plan.width)

    def test_nonzero_origin_pack_boundaries_and_crossing_jumps(self):
        rng = Random(301)
        for n in (1, 7, 13, 159, 160, 255, 256, 1280):
            initial = list(range(123, 123+n))
            rng.shuffle(initial)
            # Place the largest possible ordinal in the first table.
            i = initial.index(123)
            initial[i], initial[-1] = initial[-1], initial[i]
            plan = DateWindow(initial)
            width = plan.width
            today, steps = 122, [(122, [], n)]
            for jump in (max(1, width-1), min(2, width), width, 1):
                expected = [(day, initial.index(123 + (day-123) % n))
                            for day in range(today+1, today+1+jump)]
                today += jump
                steps.append((today, [], n))
                self.assertEqual(plan.batch([], today, n), expected)
                self.assertIsNone(plan.directory)
                self.assertTrue(all(0 <= word <= s.MAX_DAY for word in plan.table))
                for day, slot in expected:
                    plan.rearm(slot, day+n)
            s._deadline_trace(initial, steps, (3,), (2, 4), extra=(DateWindow,))

    def test_late_collision_and_gap_cost_the_entire_rebuild(self):
        for collision in (False, True):
            dates = list(range(160))
            if collision:
                dates[-1] = 0
            else:
                dates[55] = None
            plan, reference = DateWindow(dates), s._Directory(dates)
            self.assertEqual(plan.batch([], 0, 160), reference.batch([], 0, 160))
            self.assertIsNotNone(plan.directory)
            self.assertIsNone(plan.table)
            probes = 56*2+1 if collision else 55*2
            self.assertEqual(plan.words - reference.words, 162 + 2 + 14 + 160 + probes + 1)

    def test_overflow_restores_raw_proofs_without_replacing_committed_dates(self):
        day = s.STAGE_LIMIT + 1
        for implementation in (s._BatchFlat, s._Uniform, s._Directory, Sweep):
            with self.subTest(plan=implementation):
                plan = implementation([day]*65)
                held = plan.dates
                expected = [day]*64 + [1]
                rebuild = implementation(expected).words
                for _ in range(2):
                    before = plan.words
                    self.assertRaisesRegex(ValueError, "staging", plan.batch, [(64, 1)], day, 1)
                    self.assertIs(plan.dates, held)
                    self.assertGreater(plan.words - before, rebuild)
                    s._verify_summary(plan, expected)
                self.assertEqual(plan.batch([], 1, 1), [(1, 64)])
                plan.rearm(64, 2)
                s._verify_summary(plan, [day]*64 + [2])

    def test_aborted_directory_batch_keeps_edits_and_rebuilds_before_retry(self):
        day = s.STAGE_LIMIT + 1
        build = 65 + 1 + 2 + 1  # two SHARED groups
        for Plan in (DateWindow, calendar_plan(1)):
            with self.subTest(plan=Plan):
                plan = Plan([day]*65)
                # First failure enters directory mode. A second failure only
                # needs the recovery build. Neither may advance group zero.
                for switch in (1, 0):
                    before = plan.words
                    self.assertRaisesRegex(ValueError, "staging", plan.batch, [(64, 1)], day, 1)
                    # Failed sweep reads root and flags, writes the edit,
                    # reads/writes group zero and reads the final lane.
                    self.assertEqual(plan.words - before, 1 + switch*(1 + build) + 6 + build)
                    self.assertEqual(plan.first, 1)
                    s._verify_summary(plan.directory, [day]*64 + [1])
                self.assertEqual(plan.batch([], 1, 1), [(1, 64)])

    def test_stale_root_edit_short_period_large_jump_and_terminal_day(self):
        dates = list(range(56)) + [None]*104
        s._deadline_trace(dates, [(55, [], 160), (56, [], 160), (160, [], 160)],
                          extra=(DateWindow,))
        for cut in ((1, [(1, None), (1, 3)], 160), (1, [], 55), (57, [], 160)):
            plan = DateWindow(range(160))
            plan.batch([], 0, 160)
            plan.rearm(0, 160)
            day, edits, period = cut
            plan.batch(edits, day, period)
            self.assertIsNotNone(plan.directory)
            s._deadline_trace(range(160), [(0, [], 160), cut, (200, [], 160)],
                              retries=(1,), extra=(DateWindow,))
        last = s.MAX_DAY
        for dates in ([], [None], [last], [last-2, last-1, last]):
            s._deadline_trace(dates, [(last-2, [], 3), (last, [], 1)], extra=(DateWindow,))
        plan = DateWindow([10, 11])
        before = plan.words
        self.assertRaises(ValueError, plan.batch, [(0, 3), (2, 7)], 1, 2)
        self.assertEqual((plan.dates, plan.words), ([10, 11], before))
        self.assertRaises(ValueError, DateWindow, range(1281))


if __name__ == "__main__":
    if sys.argv[1:] == ["--split"]:
        print("slots case / resident and staged u32 words: directory certify-once separate")
        for size in (160, 1280):
            for name, totals in split_rows(size):
                print(size, name, *totals)
    elif sys.argv[1:] == ["--close"]:
        print("slots case / resident and staged u32 words: directory shape certify-once")
        for size in (160, 1280):
            for name, totals in close_rows(size):
                print(size, name, *totals)
    elif sys.argv[1:] == ["--window"]:
        print("slots case / resident and staged u32 words: directory shape certify-once window")
        for size in (160, 1280):
            for name, totals in window_rows(size):
                print(size, name, *totals)
    else:
        unittest.main()
