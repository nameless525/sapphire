"""AK14 scalar curve reuse model. Exact cubic values with uniformly spaced handles."""
import unittest
from array import array
from bisect import bisect_left, bisect_right
from collections import Counter
from fractions import Fraction
from math import gcd, lcm
from operator import index as as_index
from pathlib import Path
from random import Random
import sys
from types import MappingProxyType
from typing import NamedTuple

if __package__:
    from . import test_m7_performance_capture as capture
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_performance_capture as capture


class Key(NamedTuple):
    time: int
    value: int
    incoming: int = -2
    outgoing: int = 3


KEYS = tuple(Key(t, (t // 30) ** 2) for t in range(0, 601, 30))
GRID = tuple(range(600))
HALF_STEPS = tuple(Fraction(2*i + 1, 2) for i in GRID)


class Gesture(NamedTuple):
    path: tuple = ("first", "pass")
    take: int = 3
    rig: int = 7
    revision: int = 12
    serial: int = 15
    grants: tuple = (11, 8)
    times: tuple = GRID
    layer: int = 1
    channel: int = 4
    evaluator: int = 2
    grid_revision: int = 6
    map_revision: int = 9
    packed: bool = False
    deferred: bool = False
    reduced: bool = True  # False retains the original grid for comparison.


class Work(NamedTuple):
    """Logical ticks rebuilt and the direct/advance work done before any reads."""
    outputs: int
    cubics: int
    advances: int = 0


class PackedRow(NamedTuple):
    """One positive denominator and immutable signed 64-bit numerators."""
    denominator: int
    data: bytes

    def __len__(self):
        return len(self.data) // 8

    def __getitem__(self, index):
        values = memoryview(self.data).cast("q")[index]
        if isinstance(index, slice):
            return tuple(Fraction(v, self.denominator) for v in values)
        return Fraction(values, self.denominator)

    def __iter__(self):
        return (Fraction(v, self.denominator) for v in memoryview(self.data).cast("q"))


class DifferenceRow(NamedTuple):
    """A regular preview span. Keep four exact samples, generate others on read."""
    denominator: int
    count: int
    data: bytes

    def __len__(self):
        return self.count

    def __getitem__(self, index):
        if isinstance(index, slice):
            return tuple(self[i] for i in range(*index.indices(self.count)))
        i = as_index(index)
        if i < 0:
            i += self.count
        if not 0 <= i < self.count:
            raise IndexError(index)
        samples = memoryview(self.data).cast("q")
        if i < 4:
            return Fraction(samples[i], self.denominator)
        # Newton's forward formula from the left endpoint. Exact wide
        # arithmetic, with no dependence on the previous playback position.
        p, q, r, s = samples
        two = i * (i-1) // 2
        three = two * (i-2) // 3
        value = p + i*(q-p) + two*(r-2*q+p) + three*(s-3*r+3*q-p)
        return Fraction(value, self.denominator)

    def __iter__(self):
        p, q, r, s = memoryview(self.data).cast("q")
        for value in (p, q, r, s):
            yield Fraction(value, self.denominator)
        d1, d2, d3 = s-r, s-2*r+q, s-3*r+3*q-p
        for _ in range(4, self.count):
            d2 += d3
            d1 += d2
            s += d1
            yield Fraction(s, self.denominator)


def pack_uniform(span, times, start, stop, deferred=False, *, reduced=True):
    """Only advance a cubic on a proved arithmetic progression."""
    if stop - start < 8 or any(type(x) is not int for x in span):
        return None
    left, right, a, b, outgoing, incoming = span
    first, second = times[start], times[start + 1]
    scale = lcm(first.denominator, second.denominator)
    width = (right - left) * scale
    # Bound every numerator by the convex hull of the four controls.
    bound = max(abs(a), abs(a + outgoing), abs(b + incoming), abs(b))
    if not reduced and (width >= 2**21 or width**3 * bound >= 2**63):
        return None
    x = first.numerator * (scale // first.denominator) - left * scale
    step = second.numerator * (scale // second.denominator) - left * scale - x
    count = stop - start
    if step <= 0 or x < 0 or x + (count-1)*step >= width:
        return None
    expected = x + left * scale + step
    for i in range(start + 2, stop):
        expected += step
        if times[i].numerator * scale != expected * times[i].denominator:
            return None

    if reduced:
        # Check every original sample first. Each normalized position
        # (x + i*step) / width is unchanged, including off-knot starts.
        unit = gcd(width, x, step)
        width, x, step = width // unit, x // unit, step // unit
        if width >= 2**21 or width**3 * bound >= 2**63:
            return None

    def sample(offset):
        if not offset:
            return width**3 * a
        y = width - offset
        return (y**3 * a + 3*y*y*offset * (a + outgoing)
                + 3*y*offset*offset * (b + incoming) + offset**3 * b)

    values = array("q", (sample(x + i * step) for i in range(4)))
    # With n < 2^21 and |sample| < 2^63, the largest Newton term
    # is below 2^129. Restrict the optional path to a signed i128 proof.
    if deferred and count < 2**20:
        return DifferenceRow(width**3, count, values.tobytes())
    p, q, r, s = values
    d1, d2, d3 = s - r, s - 2*r + q, s - 3*r + 3*q - p
    for _ in range(stop - start - 4):
        d2 += d3
        d1 += d2
        s += d1
        values.append(s)
    return PackedRow(width**3, values.tobytes())


def clean(keys, times):
    """Independent point lookup and de Casteljau evaluation."""
    values = []
    knots = [k.time for k in keys]
    for t in times:
        i = bisect_right(knots, t)
        a, b = keys[i - 1], keys[i]
        u = Fraction(t - a.time, b.time - a.time)
        row = [a.value, a.value + a.outgoing, b.value + b.incoming, b.value]
        while len(row) > 1:
            row = [(1 - u) * x + u * y for x, y in zip(row, row[1:])]
        values.append(row[0])
    return values


def resample(keys, gesture, prior=None):
    # Avoid tuple equality accepting True, floats or mutable owner fields
    # as aliases of an authorized revision. This fixture uses integer IDs.
    if (type(gesture) is not Gesture or type(gesture.path) is not tuple
            or not gesture.path or any(type(v) is not str or not v for v in gesture.path)
            or type(gesture.grants) is not tuple or not gesture.grants
            or any(type(x) is not int or not 0 <= x < 1 << 64 for x in (
                gesture.take, gesture.rig, gesture.revision, gesture.serial, *gesture.grants,
                gesture.layer, gesture.channel, gesture.evaluator, gesture.grid_revision, gesture.map_revision))
            or type(gesture.packed) is not bool or type(gesture.deferred) is not bool
            or type(gesture.reduced) is not bool
            or (gesture.deferred and not gesture.packed)):
        raise ValueError("invalid gesture")
    times = gesture.times
    old = prior[1] if prior and prior[0] == gesture else {}
    # Skip the scan only for the very same validated, immutable source sequence.
    if not old or times is not prior[0].times:
        if type(times) is not tuple or not times:
            raise ValueError("invalid source grid")
        for i, t in enumerate(times):
            if type(t) not in (int, Fraction) or (i and t < times[i - 1]):
                raise ValueError("invalid source time")
    if any(type(key) is not Key or any(type(x) not in (int, Fraction) for x in key) for key in keys):
        raise ValueError("inexact key")
    if not keys or not keys[0].time <= times[0] <= times[-1] < keys[-1].time:
        raise ValueError("invalid source range")
    blocks = {}
    outputs = cubics = advances = 0
    for a, b in zip(keys, keys[1:]):
        if a.time >= b.time:
            raise ValueError("unordered keys")
        span = a.time, b.time, a.value, b.value, a.outgoing, b.incoming
        if span in old:
            blocks[span] = old[span]
            continue
        start, stop = bisect_left(times, a.time), bisect_left(times, b.time)
        if gesture.packed:
            packed = pack_uniform(span, times, start, stop, gesture.deferred, reduced=gesture.reduced)
            if packed is not None:
                blocks[span] = packed
                outputs += len(packed)
                cubics += 4 - (times[start] == a.time)
                if type(packed) is PackedRow:
                    advances += len(packed) - 4
                continue
        row = []
        denominator = (b.time - a.time) ** 3
        for i in range(start, stop):
            t = times[i]
            if row and t == times[i - 1]:
                row.append(row[-1])
            elif t == a.time:
                row.append(Fraction(a.value))
            else:
                # Uniform time handles allow one exact division after the sum.
                x, y = t - a.time, b.time - t
                numerator = (y**3 * a.value + 3*y*y*x * (a.value + a.outgoing)
                             + 3*y*x*x * (b.value + b.incoming) + x**3 * b.value)
                row.append(Fraction(numerator, denominator))
                cubics += 1
        outputs += len(row)
        blocks[span] = tuple(row)
    return (gesture, MappingProxyType(blocks)), Work(outputs, cubics, advances)


def channels(count=52, gain=1):
    """Distinct integral controls on the source landmarks of the AK15 test."""
    return tuple(tuple(Key(t, gain * ((c+2) * (5-i*i) - c), incoming=c-2, outgoing=3-c)
                       for i, (_, t) in enumerate(capture.PerformanceCapture.source))
                 for c in range(count))


def map_take(word):
    take = capture.PerformanceCapture
    locale = take.locale[:1] + (("word", word),) + take.locale[2:]
    return capture.anchors(take.source, locale, {"grip"})


class Bake(NamedTuple):
    rows: tuple
    work: Work
    audit: tuple

    def read(self):
        return tuple(tuple(value for row in blocks.values() for value in row)
                     for _, blocks in self.rows)


def bake(inputs, *, word=24600, stride=800, reduced=True, deferred=True, revision=9, prior=None):
    """One shared AK15 mapping, AK14 playback rows, and a separate out-point audit."""
    points = map_take(word)
    end = points[-1][1]
    if (type(stride) is not int or stride <= 0 or end % stride or not inputs
            or (prior is not None and len(prior.rows) != len(inputs))):
        raise ValueError("invalid playback grid or channels")
    phases = tuple(p for p, _ in capture.stream_phases(points, range(0, end+1, stride)))
    times, audit = phases[:-1], phases[-1]
    rows = []
    outputs = cubics = advances = 0
    for channel, keys in enumerate(inputs):
        if not keys or keys[-1].time != audit:
            raise ValueError("missing out-point")
        gesture = Gesture(times=times, channel=channel, map_revision=revision,
                          packed=True, deferred=deferred, reduced=reduced)
        row, work = resample(keys, gesture, None if prior is None else prior.rows[channel])
        rows.append(row)
        outputs += work.outputs
        cubics += work.cubics
        advances += work.advances
    return Bake(tuple(rows), Work(outputs, cubics, advances),
                (audit, tuple(keys[-1].value for keys in inputs)))


def benchmark():
    """Include mapping, validation and cache construction. Measure traced bytes separately."""
    import gc
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    for case, inputs, stride, deferred in (("tiny", channels(1), 16000, True),
                                           ("overflow", channels(gain=2**60), 800, True),
                                           ("dense", channels(), 800, True),
                                           ("dense", channels(), 800, False)):
        for task in (("build", "read", "remap") if case == "dense" else ("build", "read")):
            def run(reduced):
                first = bake(inputs, stride=stride, deferred=deferred, reduced=reduced)
                if task == "build":
                    return first
                if task == "read":
                    return first, first.read()
                # Include both generations and a full read of the replacement.
                second = bake(inputs, word=24601, revision=10, prior=first,
                              stride=stride, deferred=deferred, reduced=reduced)
                return first, second, second.read()

            timings, peak = {False: [], True: []}, {}
            for reduced in (False, True):
                snapshots = run(reduced)
                if task == "build":
                    snapshots = (snapshots,)
                else:
                    snapshots = snapshots[:-1]
                for word, result in zip((24600, 24601), snapshots):
                    points = map_take(word)
                    grid = tuple(capture.independent(points, t) for t in range(0, 96000, stride))
                    if (result.read() != tuple(tuple(clean(keys, grid)) for keys in inputs)
                            or result.audit != (88000, tuple(keys[-1].value for keys in inputs))):
                        raise AssertionError((case, task, reduced))
                del snapshots, result
                gc.collect()
                tracemalloc.start()
                result = run(reduced)
                peak[reduced] = tracemalloc.get_traced_memory()[1]
                tracemalloc.stop()
                del result
            for i in range(8):
                for reduced in ((False, True) if i % 2 else (True, False)):
                    gc.collect()
                    start = process_time_ns()
                    result = run(reduced)
                    timings[reduced].append(process_time_ns() - start)
                    del result
            print(case, "deferred" if deferred else "eager", task,
                  "original/reduced process ms", *(round(median(t)/10**6, 3) for t in timings.values()),
                  "traced B", *peak.values(), flush=True)


class TakeEdits(unittest.TestCase):
    def setUp(self):
        self.gesture = Gesture()
        self.prior, work = resample(KEYS, self.gesture)
        self.assertEqual(work, Work(600, 580))

    def check(self, keys, expected, **changes):
        gesture = self.gesture._replace(**changes)
        result, work = resample(keys, gesture, self.prior)
        self.assertEqual(work, expected)
        _, blocks = result
        self.assertEqual([v for row in blocks.values() for v in row], clean(keys, gesture.times))
        return result

    def test_partial_rebuild(self):
        before, key, after = KEYS[:10], KEYS[10], KEYS[11:]
        self.check(KEYS, Work(0, 0))
        for edit, work in ((dict(value=1), Work(60, 58)), (dict(time=313), Work(60, 58)),
                           (dict(incoming=4), Work(30, 29)), (dict(outgoing=-7), Work(30, 29))):
            self.check(before + (key._replace(**edit),) + after, work)
        self.check(before + after, Work(60, 59))
        self.check(before + (Key(285, 9), key) + after, Work(30, 28))
        with self.assertRaises(ValueError):
            resample(before + (key, key) + after, self.gesture, self.prior)

    def test_same_content_has_distinct_owners(self):
        for change in (dict(path=("repeat", "pass")), dict(take=4), dict(rig=8),
                       dict(layer=2), dict(channel=5), dict(evaluator=3),
                       dict(grid_revision=7), dict(map_revision=10),
                       dict(revision=14),  # Undo restored identical keys.
                       dict(serial=16),  # Cancel and restart the same gesture.
                       dict(grants=(11, 10))):  # New gesture after regrant.
            with self.subTest(change=change):
                self.check(KEYS, Work(600, 580), **change)

    def test_retime_with_hold_exactly_on_edited_key(self):
        times = GRID[:300] + (300,) * 15 + GRID[301:330] + GRID[344:]
        # 14 repeated times, 19 distinct sampled knots (the jump skips 330).
        self.prior = self.check(KEYS, Work(600, 567), times=times)
        self.gesture = self.prior[0]
        self.check(KEYS[:10] + (Key(300, 9),) + KEYS[11:], Work(74, 58))
        self.check(KEYS[:10] + (KEYS[10]._replace(outgoing=0),) + KEYS[11:], Work(44, 29))
        self.check(KEYS[:10] + (Key(313, 9),) + KEYS[11:], Work(74, 58))
        self.check(KEYS, Work(600, 580), times=GRID)
        with self.assertRaises(ValueError):
            resample(KEYS, Gesture(times=GRID + (599, 598)), self.prior)

    def test_interior_hold_and_empty_spans(self):
        times = (Fraction(599, 2),) * 599 + (599,)
        self.prior = self.check(KEYS, Work(600, 2), times=times)
        self.gesture = self.prior[0]
        self.check(KEYS[:10] + (Key(300, 9),) + KEYS[11:], Work(599, 1))
        self.check(KEYS[:10] + (Key(299, 9),) + KEYS[11:], Work(599, 1))
        self.check(KEYS, Work(600, 2), grants=(12, 8))

    def test_no_holds_or_exact_keys(self):
        self.check(KEYS, Work(600, 600), times=HALF_STEPS)

    def test_dense_output_and_edits(self):
        self.prior = self.check(KEYS, Work(600, 80, 520), times=HALF_STEPS, packed=True)
        self.gesture, blocks = self.prior

        def resident_payload(*snapshots):
            # Count each immutable row once while both generations are live.
            rows = {id(row): row for _, cache in snapshots for row in cache.values()}
            return sum(8 + len(row.data) for row in rows.values())

        self.assertEqual(resident_payload(self.prior), 4960)
        scalar, _ = resample(KEYS, self.gesture._replace(packed=False))
        for span, row in blocks.items():
            expected = scalar[1][span]
            self.assertEqual(row[::-1], expected[::-1])
            self.assertEqual(row[-1], expected[-1])
            self.assertEqual(tuple(row[i] for i in range(len(row))), expected)
        self.check(KEYS, Work(0, 0))
        for edit, work in ((dict(time=313), Work(60, 8, 52)), (dict(value=-99), Work(60, 8, 52)),
                           (dict(outgoing=-10), Work(30, 4, 26))):
            result = self.check(KEYS[:10] + (KEYS[10]._replace(**edit),) + KEYS[11:], work)
            self.assertEqual(resident_payload(self.prior, result), 5208 if work.outputs == 30 else 5456)
        self.check(KEYS, Work(600, 600), packed=False)
        self.check(KEYS, Work(600, 80, 520), grants=(11, 10))
        new_map = self.check(KEYS, Work(600, 80, 520), map_revision=10)
        self.assertEqual(resident_payload(self.prior, new_map), 9920)
        self.check(KEYS, Work(600, 60, 520), times=GRID)

    def test_dense_mixed_denominators(self):
        times = tuple(Fraction(-11 + 3*i, 6) for i in range(16))
        self.check((Key(-2, -9, outgoing=17), Key(6, 2, incoming=-19)),
                   Work(16, 4, 12), times=times, packed=True)

    def test_deferred_scrubs_edits_and_retained_bytes(self):
        def payload(*snapshots):
            rows = {id(row): row for _, cache in snapshots for row in cache.values()}
            # Include an eight-byte count even when implied by the sample grid.
            return sum(16 + len(row.data) for row in rows.values())

        self.prior = self.check(KEYS, Work(600, 80), times=HALF_STEPS, packed=True, deferred=True)
        self.gesture, blocks = self.prior
        self.assertEqual(payload(self.prior), 960)
        for row, start in zip(blocks.values(), range(0, 600, 30)):
            expected = clean(KEYS, HALF_STEPS[start:start + 30])
            self.assertEqual(row[::-1], tuple(reversed(expected)))
            self.assertEqual(row[1:29:3], tuple(expected[1:29:3]))
            self.assertEqual([row[i-30] for i in range(30)], expected)
            for i in (-31, 30):
                with self.assertRaises(IndexError):
                    _ = row[i]
        self.check(KEYS, Work(0, 0))
        edited = self.check(KEYS[:10] + (Key(300, -10),) + KEYS[11:], Work(60, 8))
        self.assertEqual(payload(self.prior, edited), 1056)
        fresh = self.check(KEYS, Work(600, 80), grants=(12, 8))
        self.assertEqual(payload(self.prior, fresh), 1920)
        self.check(KEYS, Work(600, 80, 520), deferred=False)

    def test_deferred_mixed_grid_and_wide_arithmetic(self):
        # An internal hold invalidates only this span's difference proof.
        times = HALF_STEPS[:17] + (HALF_STEPS[16],) + HALF_STEPS[18:]
        result = self.check(KEYS, Work(600, 105), times=times, packed=True, deferred=True)
        rows = tuple(result[1].values())
        self.assertIs(type(rows[0]), tuple)
        self.assertTrue(all(type(row) is DifferenceRow for row in rows[1:]))
        big = (2**63 - 1) // (1200**3)
        keys = (Key(0, -big, outgoing=2*big), Key(600, big, incoming=-2*big))
        result = self.check(keys, Work(600, 4), times=HALF_STEPS, packed=True, deferred=True)
        row, = result[1].values()
        self.assertEqual(row[::-1], tuple(reversed(clean(keys, HALF_STEPS))))
        self.check((Key(0, 2**63), keys[1]), Work(600, 600), times=HALF_STEPS, packed=True, deferred=True)

    def test_owner_aliases_and_reinitialization(self):
        for change in (dict(layer=True), dict(grants=(11, 8.0)), dict(path=["first", "pass"]),
                       dict(serial=2**64), dict(grants=(11, 2**64)), dict(map_revision=2**64),
                       dict(serial=15.0), dict(packed=0), dict(deferred=True)):
            with self.assertRaisesRegex(ValueError, "invalid gesture"):
                resample(KEYS, self.gesture._replace(**change), self.prior)
        for mode in (True, False):
            g = self.gesture._replace(packed=True, deferred=mode)
            prior, _ = resample(KEYS, g)
            span, row = next(iter(prior[1].items()))
            with self.assertRaises(TypeError):
                prior[1][span] = ()
            row.__init__(1, bytes(32))
            self.assertEqual(tuple(row), tuple(clean(KEYS, GRID[:30])))

    def test_deferred_random_scrubbing_matches_independent_values_after_rebinding(self):
        rng = Random(4114)
        gesture = self.gesture._replace(times=HALF_STEPS, packed=True, deferred=True)
        prior = None
        for generation in (2**64 - 2, 2**64 - 1):
            keys = tuple(Key(k.time, *(rng.randrange(-10**8, 10**8) for _ in range(3))) for k in KEYS)
            gesture = gesture._replace(grants=(generation, 8))
            prior, work = resample(keys, gesture, prior)
            self.assertEqual(work, Work(600, 80))
            rows = tuple(prior[1].values())
            expected = clean(keys, HALF_STEPS)
            for i in rng.sample(range(600), 600):
                self.assertEqual(rows[i//30][i%30], expected[i])
        with self.assertRaisesRegex(ValueError, "invalid gesture"):
            resample(keys, gesture._replace(grants=(generation+1, 8)), prior)

    def test_dense_fallback(self):
        # Vary one interior time only. Endpoints and the first step still match.
        for replacement, cubics in ((Fraction(71, 4), 30), (HALF_STEPS[16], 29)):
            times = HALF_STEPS[:17] + (replacement,) + HALF_STEPS[18:]
            self.check(KEYS, Work(600, 76 + cubics, 494), times=times, packed=True)
        for value in (2**60, Fraction(-3, 2)):
            keys = (Key(0, value),) + KEYS[1:]
            self.check(keys, Work(600, 106, 494), times=HALF_STEPS, packed=True)
        self.check(KEYS, Work(7, 7), times=HALF_STEPS[:7], packed=True)
        self.check(KEYS, Work(8, 8), times=tuple(Fraction(i, 2**20) for i in range(1, 9)), packed=True)

    def test_invalid_grid_or_key_cannot_hit_prior(self):
        for times in ((), (-1,), (600,), list(GRID), (0.0,) + GRID[1:], (0, True)):
            with self.assertRaises(ValueError):
                resample(KEYS, Gesture(times=times), self.prior)
        with self.assertRaises(ValueError):
            resample((Key(0, 0.0),) + KEYS[1:], self.gesture, self.prior)


class NormalizedBake(unittest.TestCase):
    def test_exhaustive_small_steps_offsets_and_large_origins(self):
        for count in (8, 11):
            for x in range(5):
                for step in range(1, 5):
                    width = 3 * (x + count*step)
                    for unit in (1, 2**25):
                        for left in (-7, 2**72):
                            right = left + unit * width // 3
                            keys = (Key(left, -11, outgoing=19), Key(right, 5, incoming=-23))
                            times = tuple(left + Fraction(unit * (x + i*step), 3) for i in range(count))
                            expected = tuple(clean(keys, times))
                            for deferred in (False, True):
                                gesture = Gesture(times=times, packed=True, deferred=deferred)
                                (_, rows), work = resample(keys, gesture)
                                row, = rows.values()
                                self.assertEqual(row.denominator, (width // gcd(width, x, step))**3)
                                self.assertEqual(work, Work(count, 4-(x == 0), 0 if deferred else count-4))
                                self.assertEqual(tuple(row), expected)
                                self.assertEqual(row[::-1], expected[::-1])

    def test_prove_original_progression_and_all_three_factors(self):
        stride = 2**30
        times = tuple(stride*i for i in range(8))
        span = (0, 8*stride, -2, 5, 6, -8)
        self.assertEqual(pack_uniform(span, times, 0, 8).denominator, 8**3)
        # Dropping any one of width, x or step from the gcd would falsely
        # admit a grid whose normalized denominator is too large.
        shifted = tuple(t+1 for t in times)
        for grid in (shifted, tuple(range(8)), (0, *times[:-1]),
                     times[:5] + (times[4],) + times[6:],
                     times[:5] + (times[5] + Fraction(1, 2**80),) + times[6:],
                     tuple(t+stride for t in times), tuple(t-stride for t in times)):
            self.assertIsNone(pack_uniform(span, grid, 0, 8))
        self.assertIsNone(pack_uniform((0, 8*stride+1, *span[2:]), times, 0, 8))
        self.assertIsNone(pack_uniform(span, times, 0, 7))
        self.assertIsNone(pack_uniform((0, 2**21, 0, 0, 0, 0), range(8), 0, 8))
        self.assertEqual(pack_uniform((0, 2**21-1, 0, 0, 0, 0), range(8), 0, 8).denominator,
                         (2**21-1)**3)

    def test_signed_bounds_include_handles_and_deferred_count(self):
        unit = 2**30
        limit = (2**63-1) // 8**3
        times = tuple(i*unit for i in range(8))
        for sign in (-1, 1):
            for excess in (0, 1):
                peak = sign * (limit + excess)
                for keys in ((Key(0, 0, outgoing=peak), Key(8*unit, 0)),
                             (Key(0, 0), Key(8*unit, 0, incoming=peak))):
                    for mode in (False, True):
                        (_, rows), _ = resample(keys, Gesture(times=times, packed=True, deferred=mode))
                        row, = rows.values()
                        self.assertIs(type(row), tuple if excess else DifferenceRow if mode else PackedRow)
                        self.assertEqual(row[::-1], tuple(reversed(clean(keys, times))))
        # An eager row remains available when the deferred count proof ends.
        n = 2**20
        span = (0, n*unit, -1, 1, 2, -2)
        grid = range(0, n*unit, unit)
        for size, kind in ((n-1, DifferenceRow), (n, PackedRow)):
            row = pack_uniform(span, grid, 0, size, deferred=True)
            self.assertIs(type(row), kind)
            self.assertEqual(row[-1], clean((Key(0, -1, outgoing=2), Key(n*unit, 1)),
                                            (grid[size-1],))[0])

    def test_localized_playback_audit_and_remap(self):
        inputs = channels()
        prior = {}
        for word in (24600, 24601):
            points = map_take(word)
            grid = tuple(capture.independent(points, t) for t in range(0, 96001, 800))
            self.assertEqual((len(grid), grid[80], grid[-1]), (121, 64000, 88000))
            self.assertEqual(list(capture.stream_phases(points, (word, 64000, 96000))),
                             [(22000, 1), (64000, 2), (88000, 2)])
            with self.assertRaisesRegex(ValueError, "source range"):
                resample(inputs[0], Gesture(times=grid, packed=True))
            expected = tuple(tuple(clean(keys, grid[:-1])) for keys in inputs)
            for deferred in (False, True):
                kind = DifferenceRow if deferred else PackedRow
                for reduced in (False, True):
                    config = dict(word=word, deferred=deferred, reduced=reduced)
                    result = bake(inputs, prior=prior.get((deferred, reduced)), **config)
                    prior[deferred, reduced] = result
                    self.assertEqual(result.read(), expected)
                    self.assertEqual(result.audit, (88000, tuple(keys[-1].value for keys in inputs)))
                    self.assertEqual(result.work, Work(6240, 520 if reduced else 4264,
                                                       0 if deferred else 5616 if reduced else 1872))
                    counts = Counter(type(row) for _, rows in result.rows for row in rows.values())
                    self.assertEqual(counts, {kind: 156} if reduced else {kind: 52, tuple: 104})
                    for (gesture, rows), values in zip(result.rows, expected):
                        self.assertEqual(gesture.times, grid[:-1])
                        self.assertEqual(tuple(v for row in reversed(tuple(rows.values()))
                                               for v in row[::-1]), values[::-1])
                    # Same numerical phases, different clock owner. Rebuild all.
                    fresh = bake(inputs, prior=result, revision=10, **config)
                    self.assertEqual(fresh.work, result.work)
                    self.assertEqual(fresh.read(), expected)
                    self.assertEqual(bake(inputs, prior=result, **config).work, Work(0, 0))
                    k = inputs[42]
                    edited = inputs[:42] + ((k[0], k[1]._replace(incoming=99), *k[2:]),) + inputs[43:]
                    preview = bake(edited, prior=result, **config)
                    self.assertEqual(preview.work.outputs, 31)
                    self.assertEqual(preview.read(), expected[:42] + (tuple(clean(edited[42], grid[:-1])),)
                                     + expected[43:])
                    self.assertEqual(result.read(), expected)

    def test_small_and_adverse_take_and_owner_changes(self):
        for inputs, stride in ((channels(1), 16000), (channels(2, gain=2**60), 800)):
            original = bake(inputs, stride=stride, reduced=False)
            current = bake(inputs, stride=stride, prior=original)
            self.assertEqual(original.work, current.work)
            self.assertEqual(current.read(), original.read())
            self.assertTrue(all(type(row) is tuple for _, rows in current.rows for row in rows.values()))
        for overrides in (dict(stride=0), dict(stride=True), dict(stride=799), dict(word=64000),
                          dict(word=0), dict(reduced=1), dict(revision=2**64)):
            with self.assertRaises(ValueError):
                bake(channels(1), **overrides)
        with self.assertRaisesRegex(ValueError, "out-point"):
            bake((channels(1)[0][:-1],))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
