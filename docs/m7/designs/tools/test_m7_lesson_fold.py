"""D44 S104. Optional live lesson count for one Inn with one paid cook per date.

The Inn admits every event. Its histories remain the authority for payment,
amends and proof. No saved counter, extra witness index or power to book,
teach or change a tie. Offline logical accesses only, no timing credit.
"""
from copy import deepcopy
from dataclasses import dataclass, replace
from itertools import product
from pathlib import Path
import sys
import unittest

if __package__:
    from . import test_m7_campaign_continuity as reference
else:
    if sys.flags.isolated:
        sys.path.insert(0, str(Path(__file__).resolve().parent))
    import test_m7_campaign_continuity as reference


@dataclass
class Work:
    """Successful trace. Count live length checks and support accesses separately.

    Each load also checks the predecessor identity, validates the Inn header
    and compares its five scalar fields on both sides of the cut proof.
    """
    order: int = 0
    rebuild: int = 0
    proof: int = 0
    newest: int = 0
    older: int = 0
    lengths: int = 0
    reads: int = 0
    writes: int = 1  # empty owner
    additions: int = 0  # local accumulator on load

    @property
    def rows(self):
        return self.order + self.rebuild + self.proof + self.newest + self.older


def contains(rows, key, work):
    """Try the most recent independent shift first, then bisect the older prefix."""
    work.lengths += 1
    hi = len(rows) - 1
    if hi < 0:
        return False
    work.newest += 1
    tail = rows[hi]
    if key >= tail:
        return key == tail
    lo = 0
    while lo < hi:
        mid = (lo + hi) // 2
        work.older += 1
        candidate = rows[mid]
        if candidate == key:
            return True
        if candidate < key:
            lo = mid + 1
        else:
            hi = mid
    return False


def rebuild(independent, witnessed):
    """Count all matches after validation. Never stop at the second morning."""
    right = iter(witnessed)
    other = next(right, None)
    total = 0
    for key in independent:
        while other is not None and other < key:
            other = next(right, None)
        if other is None:
            break
        if other == key:
            total += 1
    return total


class Lesson:
    """Single writer. Publish the frozen Inn and its exact count as one pair."""
    def __init__(self):
        self._current = (reference.Inn(), 0)
        self.work = Work()

    @property
    def inn(self):
        return self._current[0]

    def teaching(self):
        self.work.reads += 1
        return "offer lesson" if self._current[1] >= 2 else "shorter hours"

    def morning(self, day, **terms):
        prior, total = self._current
        after = prior.morning(day, **terms)
        # Inn appends to independent only on a witnessed, completed,
        # unassisted settlement. A duplicate changes neither history.
        added = len(after.independent) - len(prior.independent)
        self.work.lengths += 2
        self.work.reads += 1
        self.work.writes += 1
        self._current = (after, total + added)

    def withdraw(self, key):
        prior, total = self._current
        after = prior.withdraw(key)
        removed = len(after.witnessed) < len(prior.witnessed)
        self.work.lengths += 2
        if removed and contains(prior.independent, key, self.work):
            total -= 1
        self.work.reads += 1
        self.work.writes += 1
        self._current = (after, total)

    def reload(self, bound, saved):
        """Reopen the current cut only. The owner retains the trusted predecessor.

        Bind by identity, then compare all saved fields with that cut. In
        production this needs the independently verified owner and branch.
        """
        if bound is not self.inn or type(saved) is not reference.Inn:
            raise ValueError("wrong owner or stale cut")
        candidate = replace(saved)  # recheck scalar types, including bool vs int
        paid = reference.check_history(candidate)
        left = reference.Reads(candidate.independent)
        right = reference.Reads(candidate.witnessed)
        reference.check_order(left, paid)
        reference.check_order(right, paid)
        checked = left.count + right.count
        if candidate != bound:
            raise ValueError("cut mismatch")
        total = rebuild(left, right)
        self.work.order += checked  # also one paid membership probe per row
        self.work.rebuild += left.count + right.count - checked
        self.work.additions += total
        # Debit both sides of equality in full even if tuples share storage.
        self.work.proof += 2 * (checked + len(candidate.resolved)
                                + len(candidate.paid) + len(candidate.repairs))
        self.work.writes += 1
        self._current = (candidate, total)


def weekly(adverse):
    """Replay the same 156 appointments. Charge each settlement only once.

    The second Inn, equality checks and reference decisions are test oracles.
    Payroll verification, history edits and paging are common work outside
    this comparison. Charge the extra cut comparison solely to the fold.
    """
    lesson = Lesson()
    full = reverse = 0
    for expected, restored in reference.relief(adverse=adverse):
        day = expected.last_day
        if day == lesson.inn.last_day:
            lesson.withdraw((day, "Kit"))
        else:
            week = (day % 365 - 1) // 7
            assisted = week % 2 == 1 if adverse else week % 4 == 0
            lesson.morning(day, worker="Kit", assisted=assisted)
        if restored:
            lesson.reload(lesson.inn, deepcopy(lesson.inn))
        if lesson.inn != expected or lesson.teaching() != expected.teaching():
            raise AssertionError("changed history or lesson decision")
        a, b, _ = reference.compare(expected, restored=restored)
        full += a
        reverse += b
    return full, reverse, lesson.work


class LessonFold(unittest.TestCase):
    def check(self, lesson):
        inn, total = lesson._current
        dates = {day for day, worker in inn.independent if (day, worker) in inn.witnessed}
        self.assertEqual(total, len(dates))
        self.assertEqual(lesson.teaching(), inn.teaching())

    def test_every_prefix_and_reload(self):
        for schedule in product(range(5), repeat=5):
            lesson = Lesson()
            for day, event in enumerate(schedule):
                worker = "Kit" if day % 2 else "player"
                lesson.morning(day, worker=worker, completed=event != 0,
                               witnessed=event != 1, assisted=event == 2)
                self.check(lesson)
                if event == 3:
                    lesson.withdraw((day, worker))
                    self.check(lesson)
            lesson.reload(lesson.inn, deepcopy(lesson.inn))
            self.check(lesson)

    def test_delayed_and_repeated_corrections(self):
        lesson = Lesson()
        lesson.morning(0, attended=False)
        lesson.morning(0, worker="Kit")
        for day in range(1, 9):
            lesson.morning(day, assisted=day == 3)
        paid = lesson.inn.paid
        for key in ((0, "player"), (0, "Kit"), (3, "player"), (8, "player"),
                    (2, "player"), (5, "player"), (1, "player"), (4, "player"),
                    (7, "player"), (6, "player")):
            lesson.withdraw(key)
            self.check(lesson)
            before = lesson._current
            probes = lesson.work.newest, lesson.work.older
            lesson.withdraw(key)
            lesson.morning(key[0], worker=key[1])
            self.assertEqual((lesson.work.newest, lesson.work.older), probes)
            self.assertEqual(lesson._current, before)
            self.assertEqual(lesson.inn.paid, paid)
        self.assertEqual((lesson.work.newest, lesson.work.older), (9, 20))

    def test_rejected_update_or_reload_keeps_the_pair(self):
        lesson = Lesson()
        lesson.morning(1)
        stale = lesson.inn
        lesson.morning(2)
        now = lesson.inn
        held = lesson._current
        for key in ((True, "player"), (1.0, "player"), [2, "player"]):
            with self.assertRaises(ValueError):
                lesson.withdraw(key)
            self.assertIs(lesson._current, held)
        with self.assertRaises(ValueError):
            lesson.morning(2, worker="Kit")
        self.assertIs(lesson._current, held)
        alias = replace(now, witnessed=((True, "player"), now.witnessed[1]))
        self.assertEqual(alias, now)  # ordinary equality alone misses the bad day
        for bound, saved in ((stale, now), (deepcopy(now), now), (now, stale), (now, alias),
                             (now, replace(now, paid=list(now.paid))),
                             (now, replace(now, witnessed=([1, "player"],))),
                             (now, replace(now, independent=now.independent[::-1])),
                             (now, replace(now, paid=now.paid[:1])),
                             (now, now.withdraw((1, "player")))):
            with self.assertRaises(ValueError):
                lesson.reload(bound, saved)
            self.assertIs(lesson._current, held)
            self.check(lesson)
        lesson.reload(now, deepcopy(now))
        lesson.withdraw((1, "player"))
        self.check(lesson)
        held = lesson._current
        with self.assertRaises(ValueError):
            lesson.reload(lesson.inn, now)  # same day and payroll, stale witness
        self.assertIs(lesson._current, held)

    def test_matching_weekly_traces(self):
        full, reverse, work = weekly(False)
        self.assertEqual((full, reverse, work.rows), (21372, 972, 1738))
        self.assertEqual(work, Work(order=276, rebuild=274, proof=1188, lengths=312,
                                    reads=312, writes=160, additions=117))
        full, reverse, work = weekly(True)
        self.assertEqual((full, reverse, work.rows), (18639, 18803, 1369))
        self.assertEqual(work, Work(order=164, rebuild=164, proof=964, newest=77,
                                    lengths=543, reads=466, writes=237, additions=5))


if __name__ == "__main__":
    unittest.main()
