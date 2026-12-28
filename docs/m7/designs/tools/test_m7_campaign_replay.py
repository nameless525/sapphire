"""S108 replay envelope and scheduling controls. All spans here are synthetic.

Integer nanoseconds. The window model only explores a possible work placement.
A device trace and independent comparison are required even when a bound fits.
"""
from collections.abc import Mapping, Set
from decimal import Decimal, InvalidOperation
from itertools import islice, product, zip_longest
from pathlib import Path
import sys
from types import MappingProxyType
import unittest


if __package__:
    from .test_m7_memory import CAPACITY, numbers, table
    from .test_m7_runtime import Pump, Row
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from test_m7_memory import CAPACITY, numbers, table
    from test_m7_runtime import Pump, Row


def ns(us):
    """Convert an exact microsecond entry from the planning tables."""
    if type(us) not in (int, str, Decimal):
        raise ValueError("expected exact microseconds")
    try:
        value = Decimal(us)
    except InvalidOperation as exc:
        raise ValueError("invalid microseconds") from exc
    if not value.is_finite() or value < 0:
        raise ValueError("use nonnegative whole nanoseconds")
    numerator, denominator = value.as_integer_ratio()
    whole, fraction = divmod(numerator * 1000, denominator)
    if fraction:
        raise ValueError("use nonnegative whole nanoseconds")
    return whole


def _cost(value):
    if type(value) is not int or value < 0:
        raise ValueError("unpriced work")
    return value


def _sequence(values):
    if isinstance(values, (str, bytes, bytearray, memoryview, Mapping, Set)):
        raise ValueError("expected ordered records")
    try:
        return iter(values)
    except TypeError as exc:
        raise ValueError("missing records") from exc


def _charges(values, count=None):
    """Snapshot each ns value once, including in a one-shot input stream."""
    source = _sequence(values)
    if count is not None:
        source = islice(source, count + 1)
    charges = tuple(_cost(x) for x in source)
    if count is not None and len(charges) != count:
        raise ValueError("incomplete comparison")
    return charges


RESTORE = ns("54.60")
LIMIT = {18: 880_000, 19: 999_999}  # R18 inclusive with restore, Deck strict without.
ROWS = table(CAPACITY, "Fixed-step workload")
CHARGES = tuple(ns(numbers(row[-1])[0]) for row in table(CAPACITY, "Campaign probe")[:-1])


def control(rid):
    if type(rid) is not int or rid not in LIMIT:
        raise ValueError("unknown replay row")
    early, _, late = [ns(x) for x in numbers(ROWS[rid - 1][8])]
    return 3 * early + late + RESTORE if rid == 18 else 4 * late


def place(work, spans, *, gross=None):
    """Offline placement of independent whole tasks within one attempt.

    Inputs (duration, release, deadline) in fixed owner order. Spans are
    disjoint, dependency-safe free intervals on a single existing helper.
    Search all subsets using earliest reachable finish per subset. Unplaced
    work is charged serially. No extension across a barrier or interrupted gap.
    """
    return _plan((work, spans), gross)


def _plan(schedule, gross):
    # Consume each field before resuming a producer that may reuse its buffers.
    fields = _sequence(schedule)
    work = []
    for row in _sequence(next(fields, None)):
        if len(work) == len(CHARGES):
            raise ValueError("one probe per owner")
        work.append(_charges(row, 3))
    spans = tuple(_charges(row, 2) for row in _sequence(next(fields, None)))
    missing = object()
    if next(fields, missing) is not missing:
        raise ValueError("invalid schedule")
    if gross is not None and sum(width for width, _, _ in work) > _cost(gross):
        raise ValueError("excess preparation")
    end = 0
    for lo, hi in spans:
        if not end <= lo < hi:
            raise ValueError("invalid helper span")
        end = hi
    if any(width <= 0 or not 0 <= release < deadline for width, release, deadline in work):
        raise ValueError("invalid task")
    states = {0: (0, ())}
    for mask in range(1 << len(work)):
        if mask not in states:
            continue
        time, plan = states[mask]
        for i, (width, release, deadline) in enumerate(work):
            if mask & (1 << i):
                continue
            for lo, hi in spans:
                begin = max(time, lo, release)
                finish = begin + width
                if finish <= min(deadline, hi):
                    key = mask | (1 << i)
                    candidate = finish, plan + ((i, begin, finish),)
                    if key not in states or candidate < states[key]:
                        states[key] = candidate
                    break
    return min(((-sum(last - first for _, first, last in plan), end, plan)
                for end, plan in states.values()))[2]


def price(core, gross, schedules, retries=()):
    """One four-control comparison. Core includes all restore and extras due."""
    gross = _charges(gross, 4)
    if _cost(core) == 0:
        raise ValueError("incomplete comparison")
    total = core + sum(_charges(retries))
    for due, schedule in zip_longest(gross, _sequence(schedules)):
        if due is None or schedule is None:
            raise ValueError("incomplete comparison")
        plan = _plan(schedule, due)
        total += due - sum(end - start for _, start, end in plan)
    return total


def price_joint(core, gross, schedules, life, retries=()):
    """Charge LC10–LC16 separately on each control, outside the helper credit.

    Supply four explicit increments, including zero for verified absence.
    Each additional attempt requires (original elapsed, life increment) in ns.
    """
    total = price(core, gross, schedules) + sum(_charges(life, 4))
    for retry in _sequence(retries):
        original, increment = _charges(retry, 2)
        total += original + increment
    return total


class CampaignReplay(unittest.TestCase):
    def setUp(self):
        self.assertEqual(CHARGES, (5000, 7000, 6000, 8000, 10000, 6000))
        self.full = sum(CHARGES)
        self.none = ((), ())
        self.tasks = tuple((ns(v), 0, 31_000) for v in (3, 5, 4, 6, 8, 5))
        self.slot = self.tasks, ((0, 31_000),)

    def test_old_and_uncredited_controls(self):
        self.assertEqual((control(18), control(19)), (871_860, 1_012_360))
        for rid, credit in ((18, 12_000), (19, 16_800)):
            for k in range(5):
                cost = price(control(rid), [self.full] * k + [0] * (4-k), [self.none] * 4)
                self.assertEqual(cost, control(rid) + k * self.full)
                if k:
                    self.assertGreater(cost-credit, LIMIT[rid])
        self.assertEqual(control(19) + 4*self.full - 16_800, 1_163_560)
        self.assertEqual(control(19) + 4*self.full, 1_180_360)
        for count, first_pass in ((1, 54_361), (4, 180_361)):
            raw = control(19) + count * self.full
            self.assertEqual(raw - first_pass, LIMIT[19])
            self.assertGreater(raw - first_pass + 1, LIMIT[19])
        self.assertLessEqual(880_000, LIMIT[18])
        self.assertGreater(880_001, LIMIT[18])

    def test_one_shot_inputs_are_charged_and_placed_once(self):
        # A validation pass used to consume the retry and the helper interval.
        self.assertEqual(price(879_999, [0]*4, [self.none]*4, iter([1000])), 880_999)
        self.assertEqual(place(((5, 0, 5),), iter([(0, 5)])), ((0, 0, 5),))
        tasks = ((5, 5, 10), (4, 0, 4))
        spans = ((0, 4), (5, 10))
        self.assertEqual(place(map(iter, tasks), map(iter, spans)),
                         ((1, 0, 4), (0, 5, 10)))
        schedules = ((map(iter, tasks), map(iter, spans)) for _ in range(4))
        self.assertEqual(price(100, iter([10]*4), schedules, iter([2, 3])), 109)
        # Read each window before advancing a producer that reuses its buffer.
        def windows():
            free = []
            for window in ((), (), (), spans):
                free[:] = window
                yield tasks, free
        self.assertEqual(price(100, [10]*4, windows()), 131)
        # The schedule itself can be a stream. Only four units are available
        # when yielded. Neither later mutation can create a fifth.
        def schedule():
            task = [5, 1, 6]
            yield [task]
            task[1] = 0
            free = [0, 5]
            yield [free]
            free[1] = 6
        self.assertEqual(price(100, [5]*4, (schedule() for _ in range(4))), 120)
        with self.assertRaises(ValueError):
            price(100, [8]*4, [(iter(tasks), iter(spans))] + [self.none]*3)
        for count in (3, 5):
            with self.assertRaises(ValueError):
                price(100, [10]*4, iter([self.none]*count))

    def test_overlong_receipts_stop_at_first_excess_record(self):
        def excess(value, length):
            for _ in range(length + 1):
                yield value
            self.fail("continued past the first excess record")

        with self.assertRaises(ValueError):
            price(100, excess(0, 4), [self.none]*4)
        with self.assertRaises(ValueError):
            place([excess(1, 3)], ())
        with self.assertRaises(ValueError):
            place(excess((1, 0, 1), 6), ())
        with self.assertRaises(ValueError):
            place((), [excess(1, 2)])
        with self.assertRaises(ValueError):
            price(100, [0]*4, [excess((), 2)]*4)

    def test_exact_ns_inputs_only(self):
        self.assertEqual(ns("0.001"), 1)
        for rid in (True, 18.0, 17, 20):
            with self.assertRaises(ValueError):
                control(rid)
        for value in (True, False, 1.0, None, "?", "-0.001", "NaN", "Infinity",
                      "0.001000000000000000000000000000001"):
            with self.assertRaises(ValueError):
                ns(value)
        empty = [self.none]*4
        zeros = [0]*4
        for bad in (True, False, 1.0, -1, None, "1", Decimal(1)):
            with self.subTest(value=bad):
                with self.assertRaises(ValueError):
                    price(bad, zeros, empty)
                with self.assertRaises(ValueError):
                    price(100, [0, 0, 0, bad], empty)
                with self.assertRaises(ValueError):
                    price(100, zeros, empty, iter([1, bad]))
                for task in ((bad, 0, 5), (1, bad, 5), (1, 0, bad)):
                    with self.assertRaises(ValueError):
                        place([task], [(0, 5)])
                for span in ((bad, 5), (0, bad)):
                    with self.assertRaises(ValueError):
                        place([], [span])
                with self.assertRaises(ValueError):
                    price_joint(100, zeros, empty, [1, 2, 3, bad])
                for retry in ((1, bad), (bad, 1)):
                    with self.assertRaises(ValueError):
                        price_joint(100, zeros, empty, zeros, iter([retry]))

    def test_joint_comparison_needs_four_increments_and_complete_retries(self):
        base = 100, [0]*4, [self.none]*4
        for life in (None, (), [1]*3, [1]*5, memoryview(b"1234"),
                     MappingProxyType(dict.fromkeys(range(4), None))):
            with self.assertRaises(ValueError):
                price_joint(*base, life)
        for retries in (None, [None], [1], [(1,)], [(1, 2, 3)]):
            with self.assertRaises(ValueError):
                price_joint(*base, [0]*4, retries)
        # Life work cannot fund a helper job in an inactive campaign control.
        with self.assertRaises(ValueError):
            price_joint(100, [0]*4, [self.slot]*4, [self.full]*4)
        self.assertEqual(price_joint(*base, iter([1, 2, 3, 4]),
                                     map(iter, [(5, 6), (7, 8)])), 136)

    def test_joint_trial_limits_with_and_without_retries(self):
        # The balances are for the entire window, not per control or per retry.
        for rid, core, serial, placed in ((18, 834_260, 3740, 1740),
                                          (19, 951_960, 6039, 4039)):
            for count, schedule, balance in ((1, self.none, serial), (4, self.slot, placed)):
                base = core, [self.full]*count + [0]*(4-count), [schedule]*4
                self.assertEqual(price_joint(*base, [0]*4), LIMIT[rid] - balance)
                for delta in (-1, 0, 1):
                    for pos in range(4):
                        with self.subTest(rid=rid, count=count, pos=pos, delta=delta):
                            life = [0]*4
                            life[pos] = balance + delta
                            self.assertEqual(price_joint(*base, life), LIMIT[rid] + delta)
                    # Split the same budget across four controls and two retries.
                    retries = [(100, 50), (200, balance - 350 - 10 + delta)]
                    total = price_joint(*base, [1, 2, 3, 4], iter(retries))
                    self.assertEqual(total, LIMIT[rid] + delta)
                    self.assertEqual(total <= LIMIT[rid], delta <= 0)

    def test_trial_envelope_reconstructed_from_component_bids(self):
        ceilings = table(CAPACITY, "Replay trial ceiling")
        self.assertEqual(len(ceilings), 2)
        for row, rid in zip(ceilings, (18, 19)):
            self.assertEqual(row[0], "R" + str(rid))
            w, sf, s2, s3, extra, immersive, other, restore, one, four = (
                [ns(x) for x in numbers(cell)] for cell in row[1:])
            early, _, late = [ns(x) for x in numbers(ROWS[rid-1][6])]
            self.assertEqual(s3, [early]*3 + [late] if rid == 18 else [26_100]*4)
            self.assertGreaterEqual(w[0], ns(numbers(ROWS[rid-1][2])[0]))
            self.assertEqual((sf, s2, extra), tuple([ns(numbers(ROWS[rid-1][j])[0])] for j in (4, 5, 7)))
            self.assertEqual(restore[0], RESTORE if rid == 18 else 0)
            fixed = sum(v[0] for v in (w, sf, s2, extra, immersive, other))
            # Vary the late R18 control independently of the campaign activation.
            for offset in range(4 if rid == 18 else 1):
                steps = [fixed + x for x in s3[offset:] + s3[:offset]]
                core = sum(steps) + restore[0]
                self.assertEqual(core, {18: 834_260, 19: 951_960}[rid])
                for pos in range(4):
                    single = [self.full if i == pos else 0 for i in range(4)]
                    self.assertEqual(price(core, single, [self.none]*4), one[0])
                    self.assertLessEqual(one[0], LIMIT[rid])
            equal = {18: 11_435, 19: 12_009}[rid]
            self.assertLessEqual(price(core, [equal]*4, [self.none]*4), LIMIT[rid])
            self.assertGreater(price(core, [equal+1]*4, [self.none]*4), LIMIT[rid])
            gross = [self.full] * 4
            self.assertEqual(price(core, gross, [self.slot]*4), four[0])
            self.assertLessEqual(four[0], LIMIT[rid])
            self.assertGreater(price(core, gross, [self.none]*4), LIMIT[rid])
            # No credit for a lost lane or prefix-dependent reissue.
            self.assertGreater(price(core, gross, [self.slot]*3 + [self.none]), LIMIT[rid])
            self.assertGreater(price(core, gross, [self.slot]*4, (self.full,)), LIMIT[rid])
            # Exact minimum work removal including strict Deck equality.
            self.assertIn(f"{core + 4*self.full - LIMIT[rid]:,} ns", CAPACITY)

    def test_endpoints_and_eligibility(self):
        # One helper. Compare the reference planner against direct subset enumeration.
        for eligible in range(64):
            tasks = tuple(t for i, t in enumerate(self.tasks) if eligible & (1 << i))
            for free in range(1, 33):
                slots = ((0, free*1000),)
                plan = place(tasks, slots)
                got = sum(b-a for _, a, b in plan)
                possible = {sum(t[0]*active for t, active in zip(tasks, flags))
                            for flags in product((0, 1), repeat=len(tasks))}
                self.assertEqual(got, max(n for n in possible if n <= min(free, 31)*1000))
                self.assertEqual(len(set(i for i, _, _ in plan)), len(plan))
                self.assertTrue(all(a[2] <= b[1] for a, b in zip(plan, plan[1:])))
        self.assertEqual(place(((8, 0, 10),), ((0, 5), (6, 10))), ())
        self.assertEqual(place(((5, 6, 10),), ((0, 10),)), ())
        self.assertEqual(place(((5, 5, 10), (4, 0, 4)), ((0, 10),)), ((1, 0, 4), (0, 5, 10)))
        with self.assertRaises(ValueError):
            place(self.tasks, ((0, 7), (6, 9)))
        with self.assertRaises(ValueError):
            price(control(19), [0]*4, [self.slot]*4)
        with self.assertRaises(ValueError):
            price(control(19), [0]*3, [self.none]*3)
        with self.assertRaises(ValueError):
            price(control(19), [0]*4, [self.none]*4, (None,))

    def test_actual_calendar_windows_do_not_prove_the_pressure_case(self):
        # DA, full carries, same realm, no skip or retry. Scan every start.
        for start in range(32):
            phases = [(start+i) % 32 for i in range(4)]
            self.assertLessEqual(sum(p in (4, 12) for p in phases), 1)
            # Other five campaign probes may recur even when the fold cannot.
            pressure = [self.full if p == 12 else self.full - CHARGES[4] for p in phases]
            self.assertGreater(price(control(19), pressure, [self.none]*4), LIMIT[19])
        self.assertIn(12, [(10+i) % 32 for i in range(4)])

    def test_late_barrier_recharges_execution_but_never_debits_wall_twice(self):
        # A same-rate vote represents a confirmation barrier in the existing
        # Pump oracle. No private attempt may escape before agreement.
        for cut in range(1, 9):
            p = Pump()
            for _ in range(2):
                self.assertEqual(len(p.run(66_666_667, {}, 0)), 4)
            before = (p.paid, p.balance)
            actual = {i: Row(1 if i >= cut else 0, 20 if i == cut else None) for i in range(1, 9)}
            self.assertEqual(p.run(0, actual, 0), [])
            self.assertFalse(p.released)
            self.assertEqual(p.run(0, actual, 8, abort=cut), [cut])
            self.assertEqual(len(p.released), min(4, cut-1))
            self.assertEqual(p.run(0, actual, 8), list(range(cut, 9)))
            p.run(0, actual, 8)
            self.assertEqual(before, (p.paid, p.balance))
            clean = Pump()
            for _ in range(2):
                clean.run(66_666_667, actual, 8)
            self.assertEqual(p.released, clean.released)
            self.assertEqual(p.history, clean.history)
            self.assertEqual(len(p.released), 8)


if __name__ == "__main__":
    unittest.main()
