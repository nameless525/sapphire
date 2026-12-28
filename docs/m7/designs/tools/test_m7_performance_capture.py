"""AK15 synthetic timing and scalar controls. No capture, rig or reviewer evidence."""
from bisect import bisect_right
from fractions import Fraction as F
from itertools import combinations, product, zip_longest
from statistics import median
import unittest


def exact(*values):
    if any(type(v) not in (int, F) for v in values):
        raise ValueError("expected exact integer or rational")


def weight(neutral, noise, keys, sample):
    """One side, positive excursion. Flag out-of-range previews."""
    neutral = tuple(neutral)
    exact(noise, sample, *neutral)
    for knot in keys:
        exact(*knot)
    if (noise < 0 or len(keys) < 2 or keys[0] != (0, 0) or keys[1][0] <= noise
            or any(a >= b or not 0 <= u <= v <= 1
                   for (a, u), (b, v) in zip(keys, keys[1:]))):
        raise ValueError("calibration")
    d = F(sample) - median(list(map(F, neutral)))
    x = max(0, min(d, keys[-1][0]))
    for (a, u), (b, v) in zip(keys, keys[1:]):
        if x <= b:
            return u + (v - u) * F(x - a, b - a), x != d
    raise AssertionError


def align(t0, t, t1, a0, a1):
    exact(t0, t, t1, a0, a1)
    if not (t0 < t < t1 and a0 < a1):
        raise ValueError("interior marker or slate")
    return a0 + F((t - t0) * (a1 - a0), t1 - t0)


def skew(audio, motion, required):
    if not required or motion.keys() != required:
        raise ValueError("missing or extra observation")
    exact(audio)
    lo = hi = audio
    for t in motion.values():
        exact(t)
        lo, hi = min(lo, t), max(hi, t)
    return hi - lo


def worst_marker(slates, expected, rows):
    """Common start/end slates. Each observation is (device time, original)."""
    if (not expected or len(set(expected)) != len(expected)
            or len(rows) != len(expected)
            or "master" not in slates or len(slates) < 2):
        raise ValueError("missing or mismatched markers or clocks")
    a0, a1 = slates["master"]
    exact(a0, a1)
    slopes, previous = {}, {}
    for stream, (start, end) in slates.items():
        exact(start, end)
        if end <= start:
            raise ValueError("invalid slate")
        if stream != "master":
            slopes[stream] = F(a1 - a0, end - start)
        previous[stream] = start
    worst, maximum = None, -1
    for sealed, (name, observations) in zip(expected, rows):
        if name != sealed or observations.keys() != slates.keys():
            raise ValueError("incomplete marker")
        low = high = observations["master"][0]
        exact(low)
        for stream, (t, original) in observations.items():
            exact(t)
            start, end = slates[stream]
            if original is not True or not previous[stream] < t < end:
                raise ValueError("synthetic or nonmonotone marker")
            previous[stream] = t
            if stream != "master":
                mapped = a0 + (t - start) * slopes[stream]
                low, high = min(low, mapped), max(high, mapped)
        spread = high - low
        if spread > maximum:
            worst, maximum = name, spread
    return worst, maximum, maximum <= 800


def repair(left, lost, right, protected=()):
    """One maximal motion gap, with original good endpoints (time, weight)."""
    a, u = left
    b, v = right
    times = (a, *lost, b)
    exact(u, v, *times)
    if (len(lost) not in (1, 2) or b - a > 2400 or not (0 <= u <= 1 and 0 <= v <= 1)
            or any(x >= y for x, y in zip(times, times[1:]))):
        raise ValueError("manual repair")
    for start, end in protected:
        exact(start, end)
        if start > end or (start <= b and end >= a):
            raise ValueError("invalid or overlapping protected interval")
    return tuple(u + (v - u) * F(t - a, b - a) for t in lost)


def repair_stream(frames, protected):
    """One scalar stream with explicit missing slots. None in the report means manual."""
    previous = None
    for start, end in protected:
        exact(start, end)
        if start > end or (previous is not None and start < previous):
            raise ValueError("invalid protection schedule")
        previous = start
    cursor = probes = 0
    left = None
    edits = []
    for i, (t, value) in enumerate(frames):
        exact(t)
        if i and t <= frames[i - 1][0]:
            raise ValueError("nonmonotone frame")
        if value is None:
            continue
        exact(value)
        if not 0 <= value <= 1:
            raise ValueError("invalid weight")
        first = 0 if left is None else left + 1
        if first < i:
            fill = None
            if left is not None and i - first <= 2 and t - frames[left][0] <= 2400:
                blocked = False
                while cursor < len(protected):
                    start, end = protected[cursor]
                    probes += 1
                    if end >= frames[left][0]:
                        blocked = start <= t
                        break
                    cursor += 1
                if not blocked:
                    lost = tuple(x for x, _ in frames[first:i])
                    fill = repair(frames[left], lost, frames[i])
            edits.append((first, i, fill))
        left = i
    first = 0 if left is None else left + 1
    if first < len(frames):
        edits.append((first, len(frames), None))
    return edits, probes


def scan_repairs(frames, protected, stage):
    """Single-pass inputs. Keep all staged edits private until both streams finish."""
    def intervals():
        previous = None
        for start, end in protected:
            exact(start, end)
            if start > end or (previous is not None and start < previous):
                raise ValueError("invalid protection schedule")
            previous = start
            yield start, end

    locks = intervals()
    lock = next(locks, None)
    probes = first = count = 0
    previous = left = None
    lost = []
    for count, (t, value) in enumerate(frames, 1):
        exact(t)
        if previous is not None and t <= previous:
            raise ValueError("nonmonotone frame")
        previous = t
        if value is None:
            if len(lost) < 2:
                lost.append(t)
            continue
        exact(value)
        if not 0 <= value <= 1:
            raise ValueError("invalid weight")
        gap = count - 1 - first
        if gap:
            fill = None
            if left is not None and gap <= 2 and t - left[0] <= 2400:
                while lock is not None:
                    probes += 1
                    if lock[1] >= left[0]:
                        break
                    lock = next(locks, None)
                if lock is None or lock[0] > t:
                    fill = repair(left, lost, (t, value))
            stage((first, count - 1, fill))
            lost.clear()
        first = count
        left = t, value
    if first < count:
        stage((first, count, None))
    for _ in locks:  # Unused trailing intervals still have to validate.
        pass
    return probes


def dense_take(gaps):
    frames = ((2400 * i + dt, v) for i in range(gaps)
              for dt, v in ((0, 1), (800, None), (1600, 0)))
    locks = ((4800 * i + 2000, 4800 * i + 2300) for i in range(gaps // 2))
    return frames, locks


def profile_repairs(gaps=8192):
    """Host-only allocation probe. Both paths send every edit to the same digest."""
    import gc
    from hashlib import sha256
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run outside an active trace")
    peaks = {}
    results = []
    for path in ("buffered", "streamed"):
        gc.collect()
        tracemalloc.start()
        try:
            frames, locks = dense_take(gaps)
            sink = sha256()

            def stage(edit):
                sink.update(repr(edit).encode("ascii"))

            if path == "buffered":
                edits, probes = repair_stream(list(frames), list(locks))
                for edit in edits:
                    stage(edit)
                del edits
            else:
                probes = scan_repairs(frames, locks, stage)
            results.append((probes, sink.digest()))
            peaks[path] = tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()
    if results[0] != results[1]:
        raise AssertionError("different probes or repair output")
    return peaks


def check_map(points):
    if len(points) < 2:
        raise ValueError("missing endpoints")
    for i, (x, y) in enumerate(points):
        exact(x, y)
        if i and (x <= points[i - 1][0] or y <= points[i - 1][1]):
            raise ValueError("anchor order")


def anchors(source, locale, locks):
    # Each reader may lend a row until its next advance. Pair the complete
    # streams once, including unequal tails, and retain only the exact map.
    ids, locks = set(), frozenset(locks)
    points = []
    for left, right in zip_longest(map(tuple, source), map(tuple, locale)):
        if left is None or right is None:
            raise ValueError("correspondence")
        (k, x), (other, y) = left, right
        if type(k) is not type(other) or k != other or k in ids:
            raise ValueError("correspondence")
        ids.add(k)
        if k in locks and x != y:
            raise ValueError("moved lock")
        points.append((x, y))
    if not locks <= ids:
        raise ValueError("correspondence")
    check_map(points)
    return tuple(points)


def stream_phases(points, times, *, fold_origin=True):
    # Bind the map on submission, before the first lazy timestamp arrives.
    # Reuse a cooked map directly. Detach editable or borrowed point rows.
    if type(points) is not tuple or any(type(row) is not tuple for row in points):
        points = tuple(map(tuple, points))
    check_map(points)
    return _walk_phases(points, times, fold_origin)


def _walk_phases(points, times, fold_origin):
    span = 0
    previous = points[0][1]
    for t in times:
        exact(t)
        if not previous <= t <= points[-1][1]:
            raise ValueError("out of span or seek")
        while span + 2 < len(points) and t >= points[span + 1][1]:
            span += 1
        (a, u), (b, v) = points[span:span + 2]
        # Fold the origin into the numerator before constructing a rational.
        width = v - u
        offset = (t - u) * (b - a)
        if fold_origin and type(a) is int and type(width) is int and type(offset) is int:
            phase = F(a * width + offset, width)
        else:
            phase = a + F(offset, width)
        yield phase, span
        previous = t


def sweep(points, times):
    phases, span = [], 0
    for phase, span in stream_phases(points, times):
        phases.append(phase)
    return phases, span


def independent(points, t):
    check_map(points)
    exact(t)
    xs, ys = zip(*points)
    if not ys[0] <= t <= ys[-1]:
        raise ValueError("outside take")
    i = min(bisect_right(ys, t), len(ys) - 1)
    return F(xs[i - 1] * (ys[i] - t) + xs[i] * (t - ys[i - 1]), ys[i] - ys[i - 1])


def jaw(claim, cue, floor, lip_limit):
    """Scalar fixture. One unit of jaw causes 10 mm of residual lip gap."""
    owner, speech, closure = cue
    exact(speech, closure, floor, lip_limit)
    if lip_limit < 0 or not all(0 <= v <= 1 for v in (speech, closure, floor)):
        raise ValueError("jaw limits")
    drive = speech * (1 - closure) if claim is not None and claim == owner else 0
    resolved = max(drive, floor)
    if 10 * resolved > lip_limit:
        raise ValueError("incompatible seal")
    return resolved


class PerformanceCapture(unittest.TestCase):
    source = (("in", 0), ("word", 22000), ("grip", 64000), ("out", 88000))
    locale = (("in", 0), ("word", 24600), ("grip", 64000), ("out", 96000))

    def compare_repairs(self, frames, locks):
        expected = repair_stream(frames, locks)
        staged = []
        probes = scan_repairs(iter(frames), iter(locks), staged.append)
        self.assertEqual((staged, probes), expected)
        return expected

    def test_reject_inexact_and_nonfinite_inputs_before_comparison(self):
        points = anchors(self.source, self.locale, {"grip"})
        for bad in (float("nan"), float("inf"), -float("inf"), 0.5, True, "1"):
            with self.subTest(bad=bad):
                self.assertRaises(ValueError, skew, 1, {"face": bad}, {"face"})
                self.assertRaises(ValueError, skew, bad, {"face": 1}, {"face"})
                self.assertRaises(ValueError, align, 0, bad, 2, 0, 10)
                self.assertRaises(ValueError, repair, (0, 0), (bad,), (2, 1))
                self.assertRaises(ValueError, repair, (0, 0), (1,), (2, 1), [(bad, 5)])
                self.assertRaises(ValueError, weight, (0,), bad, ((0, 0), (2, 1)), 1)
                self.assertRaises(ValueError, jaw, 1, (1, 1, bad), 0, 10)
                self.assertRaises(ValueError, jaw, 1, (1, 1, 0), 0, bad)
                locale = self.locale[:1] + (("word", bad),) + self.locale[2:]
                self.assertRaises(ValueError, anchors, self.source, locale, {"grip"})
                self.assertRaises(ValueError, sweep, points, (bad,))
                self.assertRaises(ValueError, independent, points, bad)
                self.assertRaises(ValueError, sweep, [(0, 0), (bad, 2)], (1,))

    def test_asymmetry_even_median_and_bad_spans(self):
        neutral = (9, 8, 12, 14)
        left = ((0, 0), (10, F(1, 2)), (20, F(3, 4)))
        right = ((0, 0), (20, F(1, 2)))
        self.assertEqual(weight(neutral, 2, left, 26), (F(51, 80), False))
        self.assertEqual(weight(neutral, 2, right, 26), (F(31, 80), False))
        self.assertEqual(weight(neutral, 2, left, 31), (F(3, 4), True))
        for bad in (left + left[-1:], left + ((24, 0),), ((0, 0), (2, 1))):
            self.assertRaises(ValueError, weight, neutral, 2, bad, 13)

    def test_slates_and_common_drift(self):
        # Marker just over 800 samples late. Rounding first would pass.
        t = 2**60
        late = align(t, t + 49601, t + 96000, 100, 48100)
        self.assertEqual(late, F(49801, 2))
        required = {"face", "finger", "body"}
        self.assertGreater(skew(24100, dict.fromkeys(required, late), required), 800)
        self.assertEqual(round(late) - 24100, 800)
        self.assertRaises(ValueError, skew, 24100, {"face": late}, required)
        self.assertRaises(ValueError, align, 8, 9, 8, 0, 100)
        self.assertRaises(ValueError, align, 8, 9, 10, 100, 0)
        slates = dict.fromkeys(required | {"master"}, (-1000, 1000))
        for offsets in product((-800, -400, 0, 400, 800, F(1601, 2)), repeat=3):
            expected = max(abs(a - b) for a, b in combinations((0,) + offsets, 2))
            times = dict(zip(sorted(required), offsets))
            self.assertEqual(skew(0, times, required), expected)
            row = {k: (v, True) for k, v in dict(times, master=0).items()}
            self.assertEqual(worst_marker(slates, ("m",), [("m", row)]),
                             ("m", expected, expected <= 800))

    def test_whole_take_marker_order_and_worst_pair(self):
        t = 2**60
        slates = {"master": (0, 48000), "face": (t, t + 96000), "body": (0, 24000)}
        names = ("early", "middle", "late")
        rows = [(k, {"master": (a, True), "face": (t + a * 2 + 800, True),
                     "body": ((a - 400) // 2, True)})
                for k, a in zip(names, (12000, 24000, 36000))]
        self.assertEqual(worst_marker(slates, names, rows), ("early", 800, True))
        rows[1][1]["face"] = (t + 48801, True)
        spread = align(t, t + 48801, t + 96000, 0, 48000) - align(0, 11800, 24000, 0, 48000)
        self.assertEqual(spread, F(1601, 2))
        self.assertEqual(worst_marker(slates, names, rows), ("middle", spread, False))
        for ids, observed in (((), []), (names, rows[:-1]), (names, rows[::-1]),
                              (names, rows[:1] * 3), (names[:1] * 3, rows[:1] * 3)):
            self.assertRaises(ValueError, worst_marker, slates, ids, observed)
        for changed in (dict(body=(5800, True)), dict(body=(24000, True)),
                        dict(face=(t + 48000, False)), dict(master=(24000, False)),
                        dict(body=(12000, 1)), dict(face=(float("nan"), True)),
                        dict(extra=(24000, True))):
            bad = rows[:1] + [("middle", {**rows[1][1], **changed})] + rows[2:]
            with self.subTest(changed=changed):
                self.assertRaises(ValueError, worst_marker, slates, names, bad)
        for stream in slates:
            bad = [(k, {s: v for s, v in row.items() if s != stream}) for k, row in rows]
            self.assertRaises(ValueError, worst_marker, slates, names, bad)
            self.assertRaises(ValueError, worst_marker, dict(slates, **{stream: (1, 1)}), names, rows)

    def test_repair_original_bracket_and_protected_edges(self):
        self.assertEqual(repair((0, 1), (600, 1600), (2400, 0)), (F(3, 4), F(1, 3)))
        for lost, end in (((800, 1600), F(4801, 2)), ((1, 2, 3), 4), ((2, 2), 4), ((4,), 4)):
            self.assertRaises(ValueError, repair, (0, 0), lost, (end, 1))
        for lock in ((-1, 0), (100, 200), (2400, 2401)):
            self.assertRaises(ValueError, repair, (0, 0), (800,), (2400, 1), [lock])

    def test_ordered_protection_sweep_against_scalar(self):
        frames = [(2400 * i + dt, v) for i in range(64)
                  for dt, v in ((0, 1), (800, None), (1600, 0))]
        sparse = [(4800 * i + 2000, 4800 * i + 2300) for i in range(32)]
        for locks in ([], sparse, [(0, 0), (1600, 3200), (3200, 3200)],
                      [(1, 220000), (100, 150)], [(t, t) for t, _ in frames]):
            expected = []
            for i in range(0, len(frames), 3):
                try:
                    fill = repair(frames[i], (frames[i + 1][0],), frames[i + 2], locks)
                except ValueError:
                    fill = None
                expected.append((i + 1, i + 2, fill))
            actual, probes = self.compare_repairs(frames, locks)
            self.assertEqual(actual, expected)
            self.assertLessEqual(probes, len(expected) + len(locks))
            if locks == sparse:
                self.assertTrue(all(fill is not None for _, _, fill in expected))
                self.assertEqual((len(expected) * len(locks), probes), (2048, 95))

    def test_maximal_runs_and_invalid_schedules(self):
        frames = [(-1, None), (0, 1), (600, None), (1600, None), (2400, 0),
                  (3000, None), (3200, None), (4000, None), (4600, 1),
                  (5000, None), (F(14001, 2), 0), (7600, None)]
        edits, _ = self.compare_repairs(frames, [])
        self.assertEqual(edits, [(0, 1, None), (2, 4, (F(3, 4), F(1, 3))),
                                 (5, 8, None), (9, 10, None), (11, 12, None)])
        self.assertEqual(self.compare_repairs(frames[:1], []), ([(0, 1, None)], 0))
        shared = [(0, 0), (800, None), (1600, 1), (2400, None), (3200, 0)]
        self.assertEqual(self.compare_repairs(shared, [(1600, 1600)]),
                         ([(1, 2, None), (3, 4, None)], 2))
        for bad in ([(1, 0)], [(2, 3), (1, 2)], [(1, 2), (9000, False)]):
            self.assertRaises(ValueError, repair_stream, frames, bad)
            self.assertRaises(ValueError, scan_repairs, iter(frames), iter(bad), [].append)
        for frame in ((7600, 1), (8000, True), (8000, 2), (None, None)):
            self.assertRaises(ValueError, repair_stream, frames + [frame], [])
            self.assertRaises(ValueError, scan_repairs, iter(frames + [frame]), (), [].append)

    def test_dense_take_and_long_dropout(self):
        frames, locks = dense_take(8192)
        edits, probes = self.compare_repairs(list(frames), list(locks))
        self.assertEqual((len(edits), probes), (8192, 12287))
        self.assertTrue(all(fill == (F(1, 2),) for _, _, fill in edits))
        # A long run still fits the width limit. Never fill just its first two slots.
        frames = [(0, 1)] + [(F(i, 8), None) for i in range(1, 8193)] + [(1025, 0)]
        self.assertEqual(self.compare_repairs(frames, []), ([(1, 8193, None)], 0))
        # Even after staging a valid edit, validate the unused tail before committing.
        staged = []
        self.assertRaises(ValueError, scan_repairs, [(0, 1), (1, None), (2, 0)],
                          iter([(3, 4), (5, 4)]), staged.append)
        self.assertEqual(staged, [(1, 2, (F(1, 2),))])

    def test_dense_phase_arithmetic(self):
        base = 2**60
        for shift in (base, -base, F(1, 7)):
            points = [(shift + i * 811, shift + i * 799) for i in range(129)]
            # Skip an interval, repeat a knot and straddle it by less than one sample.
            times = [shift + i * 799 + dt for i in range(2, 128)
                     for dt in (-F(1, 3), 0, 0, F(1, 3), 17)]
            times.append(points[-1][1])
            actual = list(stream_phases(points, times))
            self.assertEqual(actual, list(stream_phases(points, times, fold_origin=False)))
            self.assertEqual([s for _, s in actual],
                             [s for i in range(2, 128) for s in (i - 1, i, i, i, i)] + [127])
            for (x, _), t in zip(actual, times):
                self.assertEqual(x, shift + F((t - shift) * 811, 799))

    def test_shared_phase_distinct_channels(self):
        points = anchors(self.source, self.locale, {"grip"})
        times = range(0, 96001, 800)
        phases, advances = sweep(points, times)

        def curve(channel, x):
            return F(channel + 1, 52) * (x / 88000) ** 2

        expected = [curve(c, independent(points, t)) for t in times for c in range(52)]
        actual = [curve(c, x) for x, _ in stream_phases(points, times) for c in range(52)]
        self.assertEqual(actual, expected)
        self.assertEqual((len(expected), len(phases), advances, len(actual)), (6292, 121, 2, 6292))
        self.assertEqual(sweep(points, [y for _, y in points])[0], [x for x, _ in points])
        edge = F(24600)
        probes = [edge - F(1, 3), edge, edge, edge + F(1, 3)]
        self.assertEqual(sweep(points, probes)[0], [independent(points, t) for t in probes])
        for invalid in ((-1,), (96001,), (64000, 0)):
            self.assertRaises(ValueError, sweep, points, invalid)
        revised = anchors(self.source, self.locale[:1] + (("word", 24601),) + self.locale[2:], {"grip"})
        self.assertNotEqual(sweep(points, probes)[0], sweep(revised, probes)[0])
        self.assertEqual(sweep(revised, probes)[0], [independent(revised, t) for t in probes])

    def test_missing_reversed_collapsed_and_locked_cues(self):
        a, b, c, d = self.locale
        for invalid in ((a, c, d), (a, c, b, d), (a, ("word", 64000), c, d),
                        (a, b, ("grip", 64001), d), (a, ("word", 64001), c, d)):
            self.assertRaises(ValueError, anchors, self.source, invalid, {"grip"})
        self.assertRaises(ValueError, anchors, (a, a), (a, a), set())
        self.assertRaises(ValueError, anchors, self.source, self.locale, {"missing"})

    def test_import_and_lazy_playback_pin_one_map_despite_borrowed_rows(self):
        def rows(values):
            buffer = []
            for value in values:
                buffer[:] = value
                yield buffer
            buffer.clear()

        sealed = anchors(rows(self.source), rows(self.locale), {"grip"})
        self.assertEqual(sealed, ((0, 0), (22000, 24600), (64000, 64000), (88000, 96000)))
        for left, right in ((self.source[:-1], self.locale), (self.source, self.locale[:-1])):
            self.assertRaises(ValueError, anchors, rows(left), rows(right), {"grip"})

        times = (0, 24000, 24600, 64000, 96000)
        expected = [(independent(sealed, t), i) for t, i in zip(times, (0, 0, 1, 2, 2))]
        self.assertEqual(list(stream_phases(rows(sealed), times)), expected)
        editable = list(map(list, sealed))
        pending = stream_phases(editable, iter(times))
        editable[1][1] = 12000
        self.assertEqual(next(pending), expected[0])
        editable[1] = [21000, 13000]
        self.assertEqual(list(pending), expected[1:])
        self.assertNotEqual(list(stream_phases(editable, times)), expected)

    def test_closure_before_floor_and_stale_occurrences(self):
        # Actor, turn, language and request generation. Other fields fixed.
        live = ("a", 3, "en", 9)
        cue = (live, F(4, 5), F(3, 4))
        self.assertEqual(jaw(live, cue, F(1, 10), 2), F(1, 5))
        self.assertEqual(jaw(live, cue, F(3, 10), 3), F(3, 10))
        self.assertRaises(ValueError, jaw, live, (live, 1, 1), F(1, 10), 0)
        for other in (None, ("b", 3, "en", 9), ("a", 4, "en", 9),
                      ("a", 3, "ja", 10), ("a", 3, "en", 11)):
            self.assertEqual(jaw(other, cue, F(1, 10), 1), F(1, 10))


if __name__ == "__main__":
    unittest.main()
