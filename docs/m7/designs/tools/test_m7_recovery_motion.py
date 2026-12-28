"""AK16 synthetic controls. Exact lengths in mm, masses in kg and time in owner ticks."""
from dataclasses import replace
from fractions import Fraction as F
from itertools import product
from pathlib import Path
import sys
import unittest
from unittest.mock import patch

if __package__:
    from . import m7_recovery as model
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_recovery as model

State, STEPS, advance, sweep = model.State, model.STEPS, model.advance, model.sweep


def height(parts, origin, normal):
    """Project the center of mass on the moving plane's unit normal in 2D."""
    parts = tuple(parts)
    if (not parts or type(origin) not in (list, tuple) or type(normal) not in (list, tuple)
            or len(origin) != 2 or len(normal) != 2
            or any(not model.exact(x) for x in (*origin, *normal))
            or any(type(p) not in (tuple, list) or len(p) != 3 or not all(map(model.exact, p)) or p[0] <= 0 for p in parts)
            or sum(n*n for n in normal) != 1):
        raise ValueError("invalid reference frame or mass")
    total = sum(m for m, _, _ in parts)
    return sum(F(m, total) * ((x-origin[0])*normal[0] + (y-origin[1])*normal[1])
               for m, x, y in parts)


def compression(heights, touch, reference, *, end):
    """Use only the sealed interval through its independently marked rebound."""
    if type(reference) not in (list, tuple) or len(reference) != 3 or type(heights) not in (list, tuple):
        return False
    start, peak, depth = reference
    if (any(type(i) is not int for i in (touch, start, peak, end))
            or not 0 <= start < peak < end or not (0 <= touch and touch+2 <= end < len(heights))
            or abs(touch-start) > 1 or not model.exact(depth) or depth <= 0
            or not all(map(model.exact, heights[:end+1]))):
        return False
    trough = min(range(touch, end+1), key=heights.__getitem__)
    drop = heights[touch] - heights[trough]
    return (heights[end] > heights[trough] and abs(trough-peak) <= 1
            and 10*abs(drop-depth) <= depth)


def cue(steer, poses, frames):
    """Signed projections after neutral and root subtraction. Frames in present order."""
    if type(poses) not in (list, tuple):
        return False
    try:
        frames = tuple(frames)
    except TypeError:
        return False
    if (not model.exact(steer) or not 0 <= steer <= len(poses)-1
            or not all(map(model.exact, poses))
            or any(type(pair) not in (tuple, list) or len(pair) != 2 for pair in frames)
            or any(not model.exact(t) or not 0 <= t <= len(poses)-1 or not model.exact(mm)
                   for t, mm in frames)):
        return False
    onset = next((t for t, mm in enumerate(poses) if t >= steer and mm >= 5), None)
    if onset is None or onset-steer > 2 or onset+1 >= len(poses) or not poses[onset+1] >= 5:
        return False
    first = next((mm for t, mm in frames if t >= onset), None)
    return first is not None and first >= 5


def old_transition(s, index, delta, press, axes):
    """Independent handoff oracle, in whole ticks or exact half-tick subdivisions."""
    if delta is None:
        return replace(s, queued=press or s.queued)
    deadline = s.phase+2 if press or s.queued else s.expires
    for q in range(int(s.phase*2), int((s.phase+delta)*2)):
        local = F(q, 2)
        if 3 <= local < 6 and local < deadline and s.credit:
            return State(s.phase+delta, s.credit-1, accepted=(index, local, axes))
    return replace(s, phase=s.phase+delta, queued=False, expires=deadline)


class IndependentRows(model.EditableRows):
    """Control. After the first skipped key, decode each requested list separately."""
    __slots__ = ()

    def _scattered(self, press, axis):
        return self._book[press, axis]


def gapped_edits(n):
    """Skip just one row, plus an adverse order that alternates presses."""
    keys = tuple(product(range(n), model.AXES))
    gap = keys[:7] + keys[8:]
    repeated = tuple(tuple((2*i) % 9 for i in range(n)) for _ in model.AXES)
    varying = tuple(tuple((a+2*i) % 9 for i in range(n)) for a in model.AXES)
    positive = (F(2, n),)*n
    for name, steps, root, tracks, order in (
            ("changing", positive, State(3), varying, gap),
            ("repeated", positive, State(3), repeated, gap),
            ("interleaved", positive, State(3), repeated, sorted(gap, key=lambda k: k[1])),
            ("delayed", (None,)*(n-1)+(1,), State(3), varying, gap),
            ("depleted", positive, State(3, 0), varying, gap)):
        yield name, _edit_methods(name, steps, root, tracks, order)


def _edit_methods(name, steps, root, tracks, order):
    def edit(factory, check=False):
        rows = factory(model.capture(steps, root, tracks))
        for key in order:
            row = rows[key]
            if check and row != original[key]:
                raise ValueError(f"{name} differs before editing {key}")
            row.pop()
        if check and isinstance(rows, model.EditableRows) and len(rows._rows) != len(order):
            raise ValueError("skipped row was pinned")
        return rows

    methods = {"collected": lambda: edit(lambda book: dict(book.items())),
               "independent": lambda: edit(IndependentRows),
               "shared": lambda: edit(model.EditableRows)}
    original, _ = model.run("cold", steps, root, tracks)
    expected = {key: row if key == (0, 7) else row[:-1] for key, row in original.items()}
    for cls in (lambda b: dict(b.items()), IndependentRows, model.EditableRows):
        if list(edit(cls, True).items()) != list(expected.items()):
            raise ValueError(f"{name} differs after editing")
    del original, expected
    return methods


class RecoveryMotion(unittest.TestCase):
    def test_loaded_center_and_relative_momentum(self):
        self.assertEqual(height(iter([(80, 0, 900)]), (0, 0), (0, 1)), 900)
        samples = []
        for i, (nx, ny) in enumerate(((0, 1), (F(3, 5), F(4, 5)), (1, 0))):
            origin = (100*i, 200*i)
            # Body descends 100 mm, carried load stays at fixed relative height.
            points = [(m, origin[0]+h*nx, origin[1]+h*ny)
                      for m, h in ((60, 1000-100*min(i, 1)), (20, 1200))]
            samples.append(height(points, origin, (nx, ny)))
        self.assertEqual(samples, [1050, 975, 975])
        p = [80*60*(b-a)/1000 for a, b in zip(samples, samples[1:])]
        self.assertEqual(p[1]-p[0], 360)
        self.assertNotEqual(height(points, (0, 0), (0, 1)), samples[-1])
        self.assertNotEqual(height(points[:1], origin, (1, 0)), samples[-1])

    def test_inclusive_depth_timing_plateau_and_missing_rebound(self):
        for drop in (89, 90, 110, 111):
            h = [1000, 1000, 1000-drop, 1000-drop, 1000]
            self.assertEqual(compression(h, 1, (0, 1, 100), end=4), drop in (90, 110))
            self.assertFalse(compression(h, 1, (0, 4, 100), end=4))
            self.assertFalse(compression(h, 1, (3, 2, 100), end=4))
            self.assertFalse(compression(h[:-1], 1, (1, 2, 100), end=3))
            self.assertFalse(compression(h, 1, (1, 2, 0), end=4))

    def test_timing_failures_on_valid_reference_intervals(self):
        self.assertFalse(compression([1000, 1000, 900, 900, 900, 1000], 1, (0, 4, 100), end=5))
        self.assertFalse(compression([1000, 1000, 1000, 900, 1000], 2, (0, 3, 100), end=4))
        self.assertTrue(cue(0, [0, 5, 5], iter([(1, 5)])))

    def test_catch_up_first_present_and_fractional_deadline(self):
        poses = [0, 4, 5, 5, 6]
        presented = [(F(3, 2), 4), (4, 5)]
        self.assertTrue(cue(0, poses, presented))
        self.assertFalse(cue(0, poses, [(4, 4), (4, 6)]))
        self.assertFalse(cue(0, poses, []))
        self.assertFalse(cue(0, [0, 4, 5, 4, 6], presented))
        self.assertFalse(cue(0, [0]*5, presented))
        self.assertFalse(cue(F(1, 2), [0, 0, 4, 5, 5], presented))

    def test_root_only_motion_cannot_mask_a_frozen_body(self):
        roots = [0, 10, 20, 30]
        neutral = 100
        landmarks = [r + neutral for r in roots]
        relative = [x - r - neutral for x, r in zip(landmarks, roots)]
        self.assertTrue(cue(0, [x-neutral for x in landmarks], [(3, 30)]))
        self.assertFalse(cue(0, relative, [(3, 0)]))

    def test_response_through_switch_and_hold(self):
        # One joint. A downgrade at tick 2 hands delivery to the new owner.
        sources = ((1, 7), (2, 8), (2, 9))

        def deliver(pumps):
            tick, log = 0, []
            for owed in pumps:
                for _ in range(owed):
                    tick += 1
                    owner = "Bodies" if tick == 1 else "Springs"
                    log.extend((key, owner) for when, key in sources if when == tick)
            return log

        expected = [(7, "Bodies"), (8, "Springs"), (9, "Springs")]
        self.assertEqual(deliver([1, 0, 0, 1]), expected)
        self.assertEqual(deliver([2]), expected)
        self.assertNotEqual(deliver([1]) + deliver([2]), expected)
        self.assertNotEqual(list(dict(sources).values()), [key for key, _ in expected])

    def test_buffer_uses_carry_axes_and_never_spends_twice(self):
        queued = advance(State(3), 0, None, True, 8)
        self.assertEqual(advance(queued, 1, 1, False, 2).accepted, (1, 3, 2))
        stopped = advance(queued, 1, 0, False, 2)
        self.assertEqual(stopped, State(3, expires=5))
        resumed = advance(stopped, 2, 1, False, 1)
        self.assertEqual(resumed, State(4, 0, accepted=(2, 3, 1)))
        self.assertEqual(advance(stopped, 2, 1, False, 1), resumed)
        self.assertEqual(advance(resumed, 3, 1, False, 1), replace(resumed, phase=5))
        self.assertFalse(advance(State(3, 0), 0, 1, True, 1).accepted)
        self.assertEqual(advance(State(2), 0, 2, True, 1).accepted, (0, 3, 1))

    def test_every_prefix_against_cold_run_and_hand_tabulated_window(self):
        cold, full = sweep(False)
        reused, shared = sweep(True)
        self.assertEqual(reused, cold)
        self.assertEqual((len(cold), full, shared), (90, 900, 505))
        # Opening phase 3 is held through controls 3 and 4, then sampled at 5.
        for (press, axes), trace in reused.items():
            expected = {2: (5, 3), 3: (5, 3), 4: (5, 3), 5: (5, 3),
                        6: (6, 4), 7: (7, 5)}.get(press)
            self.assertEqual(trace[-1].accepted, expected + (axes,) if expected else ())
            self.assertEqual(trace[-1].credit, int(expected is None))

    def test_original_and_extended_sweeps(self):
        for extra, prefix_rows, advances, projections in (((), 505, 47, 96), ((1,), 596, 55, 120)):
            steps = STEPS + extra
            ref, cold = model.run("cold", steps, count=10)
            baseline, old = model.run("prefix", steps, count=10)
            fast, work = model.run("factored", steps, count=10)
            self.assertEqual(len(fast), 90)
            self.assertEqual(len({id(t) for t in fast.values()}), 90)
            self.assertEqual(fast, baseline)
            self.assertEqual(fast, ref)
            self.assertEqual((cold.rows, old.rows), (90 * len(steps), prefix_rows))
            self.assertEqual(work, model.Work(advances, projections, 6))
            for (press, axis), trace in fast.items():
                self.assertEqual(len(trace), len(steps)+1)
                expected = State()
                self.assertEqual(expected, trace[0])
                for i, delta in enumerate(steps):
                    expected = old_transition(expected, i, delta, i == press, axis if i >= press else 0)
                    self.assertEqual(trace[i+1], expected)
                self.assertEqual(trace[-1].expires > trace[-1].phase, press == 9 and not extra)
            self.assertTrue(fast[3, 8][4].queued)
            self.assertFalse(fast[4, 8][4].queued)
            self.assertEqual(fast[3, 8][5], State(3, expires=5))
            self.assertEqual(fast[3, 8][6], fast[4, 8][6])
            self.assertNotEqual(fast[3, 8][6], fast[4, 7][6])
            fast[3, 8].pop()
            self.assertEqual(fast[4, 8], ref[4, 8])

    def test_changing_axis_at_dispatch_and_acceptance(self):
        tracks = tuple(tuple((a + 2*i) % 9 for i in range(len(STEPS))) for a in range(9))
        fast, _ = model.run("factored", tracks=tracks)
        self.assertEqual(fast, model.run("cold", tracks=tracks)[0])
        self.assertEqual(fast[3, 2][6].accepted, (5, 3, 3))  # 8 pressed, 1 dispatched, 3 accepted
        self.assertEqual(fast[1, 2][6].accepted, ())
        self.assertEqual(fast[2, 2][6].accepted, (5, 3, 3))
        self.assertFalse(fast[8, 1][-1].accepted)  # Close is excluded.
        repeated = ((8,)*10,)*9
        same, work = model.run("factored", tracks=repeated)
        self.assertEqual(work.projections, 12)
        self.assertEqual(same, model.run("cold", tracks=repeated)[0])

    def test_small_exhaustive_and_pending_fallback(self):
        tracks = tuple(tuple((i+a) % 9 for i in range(4)) for a in range(9))
        for steps in product((None, 0, F(1, 2), 1, 2), repeat=4):
            for root in (State(F(5, 2)), State(4, 0)):
                fast, _ = model.run("factored", steps, root, tracks)
                self.assertEqual(fast, model.run("cold", steps, root, tracks)[0])
                book = model.capture(steps, root, tracks)
                self.assertEqual(tuple(book.items()), tuple(fast.items()))
                edits = book.editable()
                for key in reversed(fast):
                    self.assertEqual(edits[key], fast[key])
                    edits[key].clear()
                # Compare against discrete sampling, independent of the shared kernel.
                for press in range(4):
                    expected = root
                    for i, delta in enumerate(steps):
                        a = tracks[3][i] if i >= press else 0
                        expected = old_transition(expected, i, delta, press == i, a)
                        self.assertEqual(fast[press, 3][i+1], expected)
        for root in (State(3, queued=True), State(3, expires=5), State(4, 0, accepted=(0, 3, 1))):
            with self.assertRaises(ValueError):
                model.capture(root=root)
            self.assertEqual(model.run("factored", root=root), model.run("prefix", root=root))
            self.assertEqual(model.run("factored", root=root)[0], model.run("cold", root=root)[0])

    def test_archive_every_boundary_and_independent_lists(self):
        for steps, count in ((STEPS, 10), (STEPS+(1,), 10), ((1,)*64+(2,), 64),
                             ((F(1, 4),)*32+(2,), 32)):
            cold, _ = model.run("cold", steps, count=count)
            book = model.capture(steps, count=count)
            self.assertEqual((len(book.phases), len(book.records), len(book)),
                             (len(steps)+1, count, 9*count))
            self.assertEqual(tuple(book), tuple(cold))
            rows = list(book.items())
            self.assertEqual(rows, list(cold.items()))
            self.assertEqual(len({id(t) for _, t in rows}), len(book))
            for key, row in rows:
                self.assertEqual(book[key], row)
                self.assertEqual([book.at(*key, i) for i in range(len(row))], row)
                row.clear()
                self.assertEqual(book[key], cold[key])
            pending = sum(t[-1].queued or t[-1].expires > t[-1].phase for t in cold.values())
            self.assertEqual(pending, 9 if steps == STEPS else 0)

    def test_dense_all_headings_hit_at_distinct_press_times(self):
        steps = (F(1, 32),)*64
        root = State(3)
        book = model.capture(steps, root)
        self.assertEqual(len(book), 576)
        for (press, axis), row in book.items():
            stamp = (press, 3+F(press, 32), axis)
            self.assertEqual(row[press], State(stamp[1]))
            self.assertEqual(row[press+1], State(stamp[1]+F(1, 32), 0, accepted=stamp))
            self.assertEqual(row[-1], State(5, 0, accepted=stamp))
            self.assertEqual(book.at(press, axis, 64), row[-1])
        result = model.compare(steps, 64, root)
        self.assertEqual((result["observations"], result["accepted"], result["pending"]),
                         (37440, 576, 0))
        # Every acceptance has a distinct timestamp and heading. No saving
        # in eager constructions is possible by sharing accepted suffixes.
        self.assertEqual(result["work"]["prefix"]["rows"], result["work"]["factored"]["rows"])

    def test_archive_fractional_expiry_and_sampled_heading(self):
        tiny = F(1, 10**30)
        for offset in (-tiny, 0, tiny):
            root = State(1+offset)
            steps = (None, 0, 2, 1, 2)
            tracks = tuple(tuple((i+a) % 9 for i in range(len(steps))) for a in range(9))
            book = model.capture(steps, root, tracks)
            self.assertEqual(dict(book.items()), model.run("cold", steps, root, tracks)[0])
            self.assertTrue(book.at(0, 4, 1).queued)
            self.assertEqual(book.at(0, 4, 2).expires, 3+offset)
            self.assertEqual(book[0, 4][-1].accepted, (2, 3, 6) if offset > 0 else ())
        for steps in ((None,)*8, (None, 0, None), (0, 1, None, 0, 2)):
            root = State(F(3), expires=3)
            tracks = ((8,)*len(steps),)*9
            book = model.capture(steps, root, tracks)
            self.assertEqual(tuple(book.items()), tuple(model.run("cold", steps, root, tracks)[0].items()))

    def test_archive_immutable_roundtrip_and_bad_keys(self):
        import copy
        import pickle
        book = model.capture()
        for restored in (copy.deepcopy(book), pickle.loads(pickle.dumps(book))):
            self.assertEqual(restored, book)
            self.assertEqual(list(restored.items()), list(book.items()))
        self.assertEqual(replace(book.root, phase=3), State(3))
        with self.assertRaises(AttributeError):
            book.root.phase = 3
        with self.assertRaises(AttributeError):
            book.records[0].hit = 0
        for key in ({0, 1}, 3, (1,), (True, 0), (0, False), (0, 9), (-1, 0), (10, 0)):
            with self.assertRaises(KeyError):
                book[key]
        for boundary in (-1, True, 1.0, len(STEPS)+1):
            with self.assertRaises(IndexError):
                book.at(0, 0, boundary)

    def test_edit_views_preserve_identity_order_and_original_state(self):
        steps = (None, 0, F(1, 2), None, 2, F(1, 2), 2)
        tracks = tuple(tuple((a+2*i) % 9 for i in range(len(steps))) for a in model.AXES)
        root = State(F(5, 2), expires=F(5, 2))
        book = model.capture(steps, root, tracks)
        baseline = model.run("cold", steps, root, tracks)[0]
        keys = list(book)
        for order in (keys, keys[::-1], keys[:4]+keys[4::2]+keys[5::2]):
            rows = book.editable()
            self.assertEqual(list(rows), keys)
            self.assertTrue(all(k in rows for k in keys))
            self.assertFalse(rows._rows)  # Key inspection does not pin lists.
            for key in order:
                row = rows[key]
                self.assertEqual(row, baseline[key])
                self.assertIs(row, rows[key])
                row.clear()
                self.assertEqual(rows[key], [])
            self.assertEqual(len({id(t) for t in rows.values()}), len(book))
            for bad in ((False, 0), (0, F(1)), (1., 2), (3, 9), (0, []), [1, 2]):
                self.assertNotIn(bad, rows)
                with self.assertRaises(KeyError):
                    rows[bad]
            self.assertEqual(dict(book.editable()), baseline)
            self.assertEqual(dict(book.items()), baseline)

    def test_gapped_edits_and_repeated_heading_suffixes(self):
        for name, methods in gapped_edits(8):
            with self.subTest(name=name):
                self.assertEqual(list(methods["shared"]().items()), list(methods["collected"]().items()))
        book = model.capture((None, 0, 1, None, 1), State(3), ((8,)*5,)*9)
        view = book.editable()
        first, other = view[1, 7], view[0, 3]
        self.assertIsNot(first, other)
        self.assertIs(first[-1], other[-1])
        self.assertNotEqual(first[1], other[1])  # different queue history before the common hit
        first.clear()
        self.assertEqual(view[1, 7], [])
        self.assertEqual(other, book[0, 3])
        self.assertEqual(view[1, 5], book[1, 5])

    def test_benchmark_checks_the_removed_sample_before_the_edit(self):
        get = model.EditableRows.__getitem__

        def damaged(view, key):
            fresh = key not in view._rows
            row = get(view, key)
            if fresh and key == (0, 0):
                row[-1] = State(42)
            return row

        with patch.object(model.EditableRows, "__getitem__", damaged), patch.object(
                model, "_measure", side_effect=AssertionError("timing a wrong result")):
            with self.assertRaisesRegex(ValueError, "before editing"):
                model.benchmark_edits(STEPS, 10)

    def test_reinitializing_one_returned_state_cannot_change_other_traces(self):
        book = model.capture(root=State())
        baseline = model.run("cold", root=State())[0]
        book[0, 0][0].__init__(phase=51, credit=0)
        book.records[0].__init__(0, -1, 0, 3, b"")
        book.__init__(State(81), (), ())
        self.assertEqual(dict(book.items()), baseline)
        for mode in ("prefix", "factored"):
            traces = model.run(mode, root=State())[0]
            traces[2, 1][1].__init__(phase=51, credit=0)
            self.assertEqual(traces, baseline)

    def test_benchmark_does_not_stop_callers_tracing(self):
        import tracemalloc
        active = tracemalloc.is_tracing()
        if not active:
            tracemalloc.start()
        try:
            with self.assertRaises(RuntimeError):
                model.benchmark(STEPS)
            self.assertTrue(tracemalloc.is_tracing())
        finally:
            if not active:
                tracemalloc.stop()

    def test_invalid_controls_and_evidence(self):
        for root in (State(-1), State(3, -1), State(3, True), State(0, expires=100),
                     State(4, accepted=(0, 3, 1)), State(3, 0, accepted=(0, 3, 1))):
            with self.assertRaises(ValueError):
                model.run("factored", root=root)
        for delta in (-1, True, 3, float("nan"), F(5, 2)):
            with self.assertRaises(ValueError):
                advance(State(), 1, delta, True, 0)
        with self.assertRaises(ValueError):
            model.run("factored", tracks=((9,)*10,)*9)
        with self.assertRaises(ValueError):
            height([(80, 0, 900)], (0, 0), (0, 0, 1))
        for bad in (float("nan"), float("inf"), True):
            self.assertFalse(compression([1000, bad, 900, 950], 0, (0, 2, 100), end=3))
            self.assertFalse(compression([1000, 900, 950], 0, (0, 1, bad), end=2))
            self.assertFalse(cue(0, [0, 5, 5], [(bad, 0), (2, 5)]))
            self.assertFalse(cue(0, [0, 5, 5], [(2, bad)]))
        self.assertFalse(cue(0, [0, 5, 5], [(1500, 5)]))
        for malformed in (None, [None], [(1,)], [(1, 5, 0)], [{1: 0, 5: 0}]):
            self.assertFalse(cue(0, [0, 5, 5], malformed))
        self.assertFalse(compression([1000, 960, 961, 900, 901], 0, (0, 1, 100), end=2))
        self.assertTrue(compression([1000, 900, 901, 700, 901], 0, (0, 1, 100), end=2))
        self.assertFalse(compression([1000, 900, 901], 0, (0, 1, 100), end=3))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark-edits"]:
        for label, methods in gapped_edits(64):
            print(label, model._measure(methods, 64))
    else:
        unittest.main()
