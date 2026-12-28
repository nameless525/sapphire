"""AK16 exact ordered comparison and peak controls. Run --benchmark separately."""
from fractions import Fraction as F
from itertools import zip_longest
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


CASES = {
    "fixture": (model.STEPS, 10),
    "expiry": (model.STEPS + (1,), 10),
    "whole": ((1,)*64 + (2,), 64),
    "quarter": ((F(1, 4),)*32 + (2,), 32),
    "all_hit": ((F(1, 32),)*64, 64, model.State(3)),
    "tiny": ((1,), 1),
}


def retained(steps, count, root=model.State()):
    """Original comparison policy. Retain a full dictionary for one mode at a time."""
    history = model.capture(steps, root, count=count)
    result = {}
    for mode in ("cold", "prefix", "factored"):
        traces, work = model.run(mode, steps, root, count=count)
        if len(traces) != len(history) or any(
                a != b for a, b in zip_longest(traces.items(), history.items())):
            raise ValueError(f"{mode} differs from the state archive")
        result[mode] = dict(advances=work.advances, projections=work.projections,
                            holds_reused=work.holds_reused, rows=work.rows)
        del traces
    pending = accepted = 0
    for _, row in history.items():
        pending += row[-1].queued or row[-1].expires > row[-1].phase
        accepted += bool(row[-1].accepted)
    return dict(traces=len(history), observations=len(history)*len(history.phases),
                pending=pending, accepted=accepted, work=result,
                archive=dict(phases=len(history.phases), records=len(history.records)))


def simultaneous(readers, length=64):
    """Pin inputs and check each interleaved row before releasing either reader."""
    pinned = []
    for revision in range(readers):
        steps = (F(1, 32),)*length
        tracks = tuple(tuple((a+2*i+revision) % 9 for i in range(length)) for a in model.AXES)
        pinned.append((steps, tracks, model.capture(steps, model.State(3), tracks)))
    # Independent clock in 1/32 ticks. Acceptance at the press is immediate
    # until phase 6. Later presses only create a two-tick deadline.
    headings = tuple(range(9))
    seen = 0
    for batch in zip_longest(*(book.items() for _, _, book in pinned)):
        press, axis = divmod(seen, 9)
        if press >= length or None in batch:
            raise ValueError("unequal or extra reader history")
        time = F(96+press, 32)
        for revision, (key, row) in enumerate(batch):
            if (key != (press, axis) or any(type(x) is not int for x in key)
                    or type(row) is not list or len(row) != length+1):
                raise ValueError("wrong reader key or boundary count")
            heading = headings[(axis+revision) % 9]
            if pinned[revision][1][axis][press] != heading:
                raise ValueError("wrong source revision")
            stamp = (press, time, heading) if time < 6 else ()
            deadline = -1 if stamp else time+2
            for k, state in enumerate(row):
                if (type(state) is not model.State or not model.exact(state.phase)
                        or state.phase.numerator*32 != (96+k)*state.phase.denominator
                        or state.queued is not False or type(state.credit) is not int
                        or state.credit != int(k <= press or not stamp)
                        or not model.exact(state.expires) or state.expires != (-1 if k <= press else deadline)
                        or type(state.accepted) is not tuple
                        or state.accepted != (() if k <= press else stamp)
                        or state.accepted and (type(state.accepted[0]) is not int
                                               or not model.exact(state.accepted[1])
                                               or type(state.accepted[2]) is not int)):
                    raise ValueError(f"wrong reader {revision} state at {key}, boundary {k}")
        seen += 1
        if axis == 8:
            headings = headings[2:] + headings[:2]
    if seen != length*9:
        raise ValueError("missing history")
    return pinned


class Residency(unittest.TestCase):
    def test_full_and_streamed_reports_are_identical(self):
        for name, case in CASES.items():
            with self.subTest(name=name):
                self.assertEqual(model.compare(*case), retained(*case))

    def test_reject_every_mode_with_bad_delivery(self):
        produce = model._produce
        for target in ("cold", "prefix", "factored"):
            for damage in ("omit", "duplicate", "order", "boundary"):
                def inject(mode, steps, root, tracks, count, emit):
                    if mode != target:
                        return produce(mode, steps, root, tracks, count, emit)
                    rows = []
                    work = produce(mode, steps, root, tracks, count,
                                   lambda key, row: rows.append((key, row)))
                    if damage == "omit":
                        rows.pop()
                    elif damage == "duplicate":
                        rows.append(rows[-1])
                    elif damage == "order":
                        rows[0], rows[1] = rows[1], rows[0]
                    else:
                        rows[1][1][1] = model.State(42)
                    for key, row in rows:
                        emit(key, row)
                    return work

                with self.subTest(target=target, damage=damage), patch.object(model, "_produce", inject):
                    with self.assertRaisesRegex(ValueError, target):
                        model.compare()

    def test_retiring_and_live_readers_preserve_each_sampled_heading(self):
        for steps, tracks, book in simultaneous(2):
            cold, _ = model.run("cold", steps, book.root, tracks)
            for key, row in book.items():
                self.assertEqual(row, cold[key])
                row.clear()

    def test_overlap_rejects_duplicate_revision_or_exchanged_readers(self):
        books = [book for _, _, book in simultaneous(2, 3)]
        for pair in ((books[0], books[0]), books[::-1]):
            with patch.object(model, "capture", side_effect=pair), self.assertRaisesRegex(
                    ValueError, "wrong reader"):
                simultaneous(2, 3)

    def test_overlap_rejects_a_single_bad_delivery_before_release(self):
        original = model.History.items
        for damage in ("extra", "missing", "order", "short", "root", "middle", "last", "rounded"):
            def inject(book):
                rows = list(original(book))
                if book.records[0].headings[0] == 1:
                    if damage == "extra":
                        rows.append(rows[-1])
                    elif damage == "missing":
                        rows.pop()
                    elif damage == "order":
                        rows[0], rows[1] = rows[1], rows[0]
                    elif damage == "short":
                        rows[0][1].pop()
                    elif damage == "rounded":
                        # The rounded local time compares equal to the exact one.
                        rows[0][1][1] = model.State(F(97, 32), 0, accepted=(0, 3.0, 1))
                    else:
                        k = {"root": 0, "middle": 2, "last": 3}[damage]
                        rows[0][1][k] = model.State(42)
                return iter(rows)

            with self.subTest(damage=damage), patch.object(model.History, "items", inject):
                with self.assertRaises(ValueError):
                    simultaneous(2, 3)


def benchmark():
    import gc
    import os
    from statistics import median
    import tracemalloc
    if tracemalloc.is_tracing():
        raise RuntimeError("run outside an existing allocation trace")

    def measure(fn, *args):
        gc.collect()
        tracemalloc.start()
        try:
            kept = fn(*args)
            return tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()

    for name, case in CASES.items():
        if model.compare(*case) != retained(*case):
            raise AssertionError(name)
        print(name, "retained", measure(retained, *case), "streamed", measure(model.compare, *case))
    for n in (1, 2):
        print("readers", n, "with inputs", measure(simultaneous, n))

    # Darwin reports child ru_maxrss in bytes. Measure fresh interpreters with
    # tracing off so the tracing machinery itself cannot inflate the peak.
    if sys.platform == "darwin":
        samples = []
        for _ in range(8):
            args = [sys.executable, "-ISB", model.__file__, "--dense"]
            redirect = (os.POSIX_SPAWN_OPEN, 1, os.devnull, os.O_WRONLY, 0)
            pid = os.posix_spawn(args[0], args, os.environ, file_actions=[redirect])
            _, status, usage = os.wait4(pid, 0)
            if status:
                raise RuntimeError("dense child failed")
            samples.append(usage.ru_maxrss)
        print("dense child median peak RSS", median(samples[1:]))


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark"]:
        benchmark()
    else:
        unittest.main()
