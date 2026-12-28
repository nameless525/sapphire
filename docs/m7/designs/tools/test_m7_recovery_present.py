"""Offline AK16 cue checks. Synthetic paired projections in mm, owner time in ticks."""
from array import array
from bisect import bisect_left
from dataclasses import dataclass
from fractions import Fraction as F
from itertools import product
from math import ceil, floor, gcd
from sys import getsizeof
from typing import NamedTuple
import unittest


def exact(values):
    for value in values:
        if type(value) is int:
            continue
        if type(value) is not F:
            raise ValueError("expected integer or rational")
        # A damaged Fraction can compare above threshold even with zero
        # denominator. Require the same canonical representation as F(n, d).
        n, d = getattr(value, "numerator", None), getattr(value, "denominator", None)
        if type(n) is not int or type(d) is not int or d <= 0 or gcd(n, d) != 1:
            raise ValueError("invalid rational")


@dataclass(frozen=True)
class Schedule:
    pins: str  # sealed build, clock, view and sample policy
    ticks: int
    rows: tuple  # (kind, owner time, wall ms), in observation order

    def __post_init__(self):
        self.validate()

    def validate(self, surfaces=None):
        if (type(self.pins) is not str or not self.pins or type(self.ticks) is not int
                or self.ticks < 1 or type(self.rows) is not tuple):
            raise ValueError("invalid schedule")
        if surfaces is not None and len(surfaces) != len(self.rows):
            raise ValueError("incomplete surface coverage")
        previous = 0
        for i, row in enumerate(self.rows):
            if type(row) is not tuple or len(row) != 3:
                raise ValueError("mutable or malformed observation")
            kind, owner, wall = row
            exact((owner, wall))
            if (type(kind) is not str or kind not in ("present", "submit", "redraw", "tap")
                    or not 0 <= owner <= self.ticks - 1 or wall < previous):
                raise ValueError("invalid observation")
            previous = wall
            if surfaces is not None:
                if kind == "present":
                    exact((surfaces[i],))
                elif surfaces[i] is not None:
                    raise ValueError("unexpected surface")

    def snapshot(self):
        """Bind by value, never by the caller's reinitializable frozen instance."""
        rows = self.rows
        # Integer-only rows already have immutable storage. Detach rational
        # times too so their source cannot change a previously bound key.
        if any(type(owner) is F or type(wall) is F for _, owner, wall in rows):
            rows = tuple((kind, F(owner) if type(owner) is F else owner,
                          F(wall) if type(wall) is F else wall) for kind, owner, wall in rows)
        return Schedule(self.pins, self.ticks, rows)


class Run(NamedTuple):
    schedule: Schedule
    steer: F
    input_ms: F
    poses: tuple
    surfaces: tuple  # signed projection per observation, None for non-presentations

    def validate(self):
        if type(self.schedule) is not Schedule or type(self.poses) is not tuple or type(self.surfaces) is not tuple:
            raise ValueError("expected sealed observations")
        # Check observations with their matching surfaces even on a cache hit.
        # A failed replay of the dataclass initializer can leave invalid fields.
        self.schedule.validate(self.surfaces)
        exact((self.steer, self.input_ms))
        exact(self.poses)  # Avoid copying a full take into positional arguments.
        if (not 0 <= self.steer <= self.schedule.ticks - 1 or self.input_ms < 0
                or len(self.poses) != self.schedule.ticks):
            raise ValueError("invalid run or incomplete coverage")


@dataclass
class Work:
    visits: int = 0
    slots: int = 0
    reads: int = 0
    writes: int = 0  # Excludes the initial fill of every slot.
    payload: int = 0  # Largest retained array payload, excluding headers and initialization scratch.


def scan(run, work):
    """Direct cue oracle. Stop at the first crossing, even on a failed hold."""
    for t, mm in enumerate(run.poses):
        if t < run.steer or mm < 5:
            continue
        if t - run.steer > 2 or t + 1 == len(run.poses) or run.poses[t + 1] < 5:
            return t, None, None, False
        for i, (kind, owner, wall) in enumerate(run.schedule.rows):
            work.visits += 1
            if kind == "present" and owner >= t:
                if wall < run.input_ms:
                    raise ValueError("presentation before input")
                return t, i, wall - run.input_ms, run.surfaces[i] >= 5
        return t, None, None, False
    return None, None, None, False


def unsigned(maximum):
    """Choose a native unsigned width that also fits the missing-row code."""
    for code in "BHIQ":
        if maximum.bit_length() <= 8 * array(code).itemsize:
            return code
    raise OverflowError("index wider than native array")


class Witnesses:
    __slots__ = ("rows", "ends")

    def __init__(self, rows, ends):
        self.rows = rows  # One-based observation ordinals. Zero means missing.
        self.ends = ends  # Inclusive integer endpoints, or None for direct addressing.

    def lookup(self, tick):
        if type(tick) is not int or tick < 0:
            raise ValueError("expected nonnegative integer onset")
        slot = tick if self.ends is None else bisect_left(self.ends, tick)
        ordinal = self.rows[slot] if slot < len(self.rows) else 0
        return ordinal - 1 if ordinal else None


def first_present(schedule, work):
    """Only a new high-water mark can claim a range of integer onsets."""
    ticks, n = schedule.ticks, len(schedule.rows)
    row_code, end_code = unsigned(n), unsigned(ticks - 1)
    row_size, end_size = array(row_code).itemsize, array(end_code).itemsize
    # Even one range per observation must fit more cheaply than a dense table.
    sparse = n * (row_size + end_size) + getsizeof(array(end_code), 0) < ticks * row_size
    rows = array(row_code, [0]) * (n if sparse else ticks)
    ends = array(end_code, [ticks - 1]) * n if sparse else None
    work.slots += len(rows) + (n if sparse else 0)
    work.payload = max(work.payload, len(rows) * row_size + (n * end_size if sparse else 0))
    start = 0
    ranges = 0
    for i, (kind, owner, _) in enumerate(schedule.rows):
        work.visits += 1
        if kind != "present" or owner < start:
            continue
        last = floor(owner)  # The schedule checked the exact, unrounded bound.
        if sparse:
            ends[ranges] = last
            rows[ranges] = i + 1
            ranges += 1
            work.writes += 2
        else:
            for t in range(start, last + 1):
                rows[t] = i + 1
            work.writes += last + 1 - start
        start = last + 1
    return Witnesses(rows, ends)


def sweep(runs, indexed):
    work, results, bound = Work(), [], None
    for run in runs:
        run.validate()
        if not indexed:
            results.append(scan(run, work))
            continue
        if bound != run.schedule:
            first = None  # Release the previous buffers before allocating the next pair.
            bound = run.schedule.snapshot()
            first = first_present(bound, work)
        onset = next((t for t in range(ceil(run.steer), bound.ticks)
                      if run.poses[t] >= 5), None)
        i = elapsed = None
        if (onset is not None and onset <= run.steer + 2 and onset + 1 < bound.ticks
                and run.poses[onset + 1] >= 5):
            work.reads += 1
            i = first.lookup(onset)
            if i is not None:
                elapsed = bound.rows[i][2] - run.input_ms
                if elapsed < 0:
                    raise ValueError("presentation before input")
        results.append((onset, i, elapsed, i is not None and run.surfaces[i] >= 5))
    return results, work


class RecoveryPresent(unittest.TestCase):
    def compare(self, runs):
        expected, direct = sweep(runs, False)
        actual, indexed = sweep(runs, True)
        self.assertEqual(actual, expected)
        self.assertEqual(len(actual), len(runs))
        return actual, direct, indexed

    def test_directional_sweep(self):
        schedule = Schedule("A", 64, tuple(("present", t, F(50*t, 3)) for t in range(1, 64, 2)))
        runs = []
        for tick in range(60):
            for axis in range(8):
                steer = tick + F(axis % 2, 2)
                onset = ceil(steer) + axis % 3
                poses = tuple(5 if t >= onset and (axis != 3 or t != onset + 1) else 0
                              for t in range(64))
                surfaces = tuple(4 if axis == 6 or t < onset else 5 for _, t, _ in schedule.rows)
                runs.append(Run(schedule, steer, tick * F(50, 3), poses, surfaces))
        results, direct, indexed = self.compare(runs)
        self.assertEqual(sum(ok for *_, ok in results), 300)
        self.assertEqual(indexed, Work(32, 64, 360, 64, 64))
        self.assertEqual(direct.visits, 5790)

    def test_catchup_regression_tie_and_surface_loss(self):
        rows = (("tap", 3, 11), ("submit", 4, 12), ("redraw", 5, 13),
                ("present", 2 - F(1, 10**30), 20), ("present", 6, 170),
                ("present", 2, 171), ("present", 6, 172))
        run = Run(Schedule("A", 7, rows), 0, F(1, 3), (0, 0, 5, 5, 0, 0, 0),
                  (None, None, None, 5, 5 - F(1, 10**30), 6, 6))
        visible = run._replace(surfaces=(None, None, None, 5, 5, 6, 6))
        results, _, work = self.compare([run, visible, run])
        self.assertEqual(results, [(2, 4, F(509, 3), ok) for ok in (False, True, False)])
        self.assertEqual(work, Work(7, 7, 3, 7, 7))

    def test_fractional_deadline_first_crossing_and_missing_witnesses(self):
        run = Run(Schedule("A", 5, (("present", 3, 70),)), 1, 0, (0, 0, 0, 5, 5), (5,))
        runs = [run, run._replace(steer=1 - F(1, 10**30)),
                run._replace(poses=(0, 5, 4, 5, 5)), run._replace(poses=(0,)*5),
                run._replace(poses=(0, 0, 0, 0, 5), steer=4),
                run._replace(schedule=Schedule("A", 5, ()), surfaces=())]
        results, _, _ = self.compare(runs)
        self.assertEqual(results, [(3, 0, 70, True)] +
                         [(t, None, None, False) for t in (3, 1, None, 4, 3)])

    def test_rebind_on_changed_order_status_wall_time_or_pins(self):
        a, b = ("present", 2, 60), ("present", 1, 60)
        schedules = [Schedule("A", 4, rows) for rows in
                     ((a, b), (b, a), (a, a), (("redraw", 2, 60), a),
                      (("redraw", 2, 60), ("present", 2, 61)))]
        schedules.append(Schedule("B", 4, schedules[-1].rows))
        runs = [Run(s, 2, 0, (0, 0, 5, 5), (None if s.rows[0][0] == "redraw" else 4, 5))
                for s in schedules]
        results, _, work = self.compare(runs)
        self.assertEqual([i for _, i, _, _ in results], [0, 1, 0, 1, 1, 1])
        self.assertEqual([ms for _, _, ms, _ in results], [60, 60, 60, 60, 61, 61])
        self.assertEqual(work, Work(12, 24, 6, 18, 4))

    def test_replayed_initializer_cannot_keep_the_old_display(self):
        def stream(ticks):
            schedule = Schedule("player", ticks, (("present", 1, 1), ("present", 3, 3)))
            run = Run(schedule, 1, 0, (0,) + (5,)*(ticks-1), (5, 5))
            yield run
            schedule.__init__("companion", ticks, (("present", 0, 1), ("present", 3, 3)))
            yield run._replace(surfaces=(5, 0))

        for ticks, payload in ((4, 4), (4096, 6)):
            expected, _ = sweep(stream(ticks), False)
            actual, work = sweep(stream(ticks), True)
            self.assertEqual(expected, [(1, 0, 1, True), (1, 1, 3, False)])
            self.assertEqual(actual, expected)
            self.assertEqual(work, Work(4, 8, 2, 8, payload))

    def test_equal_schedule_reuses_only_ordinals(self):
        def stream():
            rows = (("present", 1, 10), ("present", 3, 30))
            schedule = Schedule("A", 4, rows)
            run = Run(schedule, 1, 0, (0, 5, 5, 5), (5, 5))
            yield run
            schedule.__init__("A", 4, (("present", F(1), 10), ("present", 3, F(30))))
            yield run._replace(poses=(0, 0, 5, 5), input_ms=7, surfaces=(5, 4))
            yield run._replace(poses=(0, 5, 4, 5))
            yield run._replace(schedule=Schedule("A", 4, rows), input_ms=8, surfaces=(4, 5))

        actual, work = sweep(stream(), True)
        self.assertEqual(actual, sweep(stream(), False)[0])
        self.assertEqual(actual, [(1, 0, 10, True), (2, 1, 23, False),
                                  (1, None, None, False), (1, 0, 2, False)])
        self.assertEqual(work, Work(2, 4, 3, 4, 4))

    def test_span_alone_rebinds_dense_to_sparse(self):
        rows = (("present", 1, 10), ("present", 3, 30))
        runs = [Run(Schedule("A", ticks, rows), 2, 0, (5,)*ticks, (0, 5))
                for ticks in (4, 4096)]
        actual, _, work = self.compare(runs)
        self.assertEqual(actual, [(2, 1, 30, True)]*2)
        self.assertEqual(work, Work(4, 8, 2, 8, 6))

    def test_nested_time_aliases_and_failed_reinitialization(self):
        def stream():
            owner, wall = F(1), F(3)
            schedule = Schedule("A", 4, (("present", owner, 1), ("present", 3, wall)))
            run = Run(schedule, 1, 0, (0, 5, 5, 5), (5, 0))
            yield run
            owner._numerator = 0
            yield run
            wall._numerator = 4
            yield run

        actual, work = sweep(stream(), True)
        self.assertEqual(actual, sweep(stream(), False)[0])
        self.assertEqual(actual, [(1, 0, 1, True), (1, 1, 3, False), (1, 1, 4, False)])
        self.assertEqual(work, Work(6, 12, 3, 12, 4))
        schedule = Schedule("A", 4, (("present", 1, 1), ("present", 3, 3)))
        with self.assertRaises(ValueError):
            schedule.__init__("A", 4, (("present", 1, 1), ("present", 4, 3)))
        for indexed in (False, True):
            with self.assertRaises(ValueError):
                sweep([Run(schedule, 1, 0, (0, 5, 5, 5), (5, 5))], indexed)

    def test_lookup_rejects_wrapped_and_noninteger_onsets(self):
        for ticks in (4, 4096):
            first = first_present(Schedule("A", ticks, (("present", ticks-1, 1),)), Work())
            for bad in (-1, False, 1.5):
                with self.assertRaises(ValueError):
                    first.lookup(bad)

    def test_damaged_rational_cannot_prove_a_cue(self):
        for n, d in ((5, 0), (5, -1), (5., 1), (True, 1), (10, 2)):
            bad = F(5)
            bad._numerator, bad._denominator = n, d
            with self.assertRaises(ValueError):
                Schedule("A", 4, (("present", 1, bad),))
            run = Run(Schedule("A", 4, (("present", 1, 2),)), 1, 0, (0, 5, 5, 5), (5,))
            for indexed in (False, True):
                for changes in (dict(steer=bad), dict(poses=(0, bad, 5, 5)), dict(surfaces=(bad,))):
                    with self.assertRaises(ValueError):
                        sweep([run, run._replace(**changes)], indexed)

    def test_all_short_schedules_against_first_eligible_row(self):
        events = (("present", 0), ("present", F(3, 2)), ("present", 2),
                  ("present", 4), ("submit", 3), ("redraw", 4), ("tap", 2))
        for ordering in product(events, repeat=3):
            rows = tuple((kind, owner, i) for i, (kind, owner) in enumerate(ordering))
            expected = [next((i for i, (kind, owner) in enumerate(ordering)
                              if kind == "present" and owner >= t), None) for t in range(5)]
            work = Work()
            first = first_present(Schedule("A", 5, rows), work)
            self.assertEqual([first.lookup(t) for t in range(5)], expected)
            self.assertEqual(work, Work(3, 5, 0, 5 - expected.count(None), 5))
            # Same rows in a long take exercise compact endpoints and a missing tail.
            sparse = first_present(Schedule("A", 4096, rows), Work())
            self.assertEqual([sparse.lookup(t) for t in range(5)], expected)
            self.assertIsNone(sparse.lookup(4095))

    def test_long_dense_and_sparse_displays(self):
        poses = (5,) * 4096
        for stride, visits, indexed in ((1, 129088, Work(4096, 4096, 64, 4096, 8192)),
                                        (256, 544, Work(16, 32, 64, 32, 48))):
            rows = tuple(("present", t, t) for t in range(stride - 1, 4096, stride))
            schedule = Schedule("A", 4096, rows)
            surfaces = (5,) * len(rows)
            runs = [Run(schedule, t, t, poses, surfaces) for t in reversed(range(0, 4096, 64))]
            results, direct, work = self.compare(runs)
            self.assertTrue(all(ok for *_, ok in results))
            self.assertEqual(direct.visits, visits)
            self.assertEqual(work, indexed)

    def test_last_row_ordinal_never_aliases_missing(self):
        for n, width in ((255, 1), (256, 2), (65535, 2), (65536, 4)):
            rows = (("tap", 2, 0),) * (n - 1) + (("present", 1, 1),)
            first = first_present(Schedule("A", 3, rows), Work())
            self.assertEqual(first.rows.itemsize, width)
            self.assertEqual(first.lookup(1), n - 1)
            self.assertIsNone(first.lookup(2))

    def test_bad_inputs_including_unused_tail(self):
        a = ("present", 2, 60)
        for kind in ("present", "submit", "redraw", "tap"):
            for owner in (2 + F(1, 10**30), 1500):
                with self.assertRaises(ValueError):
                    Schedule("A", 3, (a, (kind, owner, 61)))
        for b in (("other", 3, 61), ("present", 3, 59), ("present", 2.0, 60),
                  ("present", -1, 61), list(a)):
            with self.assertRaises(ValueError):
                Schedule("A", 4, (a, b))
        run = Run(Schedule("A", 4, (a, a)), 0, 0, (5, 5, 0, 0), (5, 5))
        for changes in (dict(steer=True), dict(steer=3 + F(1, 10**30)),
                        dict(input_ms=61), dict(surfaces=(5,)), dict(schedule=None),
                        dict(surfaces={0:float("inf"), 1:5}), dict(poses={i:5 for i in range(4)}),
                        dict(surfaces=(5, None)), dict(poses=(5, 5, 0, float("nan")))):
            for indexed in (False, True):
                with self.assertRaises(ValueError):
                    sweep([run, run._replace(**changes)], indexed)


if __name__ == "__main__":
    unittest.main()
