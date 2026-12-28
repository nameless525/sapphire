#!/usr/bin/env python3
"""Offline S121 single-edge recovery sweep. Keep the engine and display trials independent."""
import argparse
from collections.abc import Mapping
from dataclasses import dataclass, replace
from fractions import Fraction
from itertools import product, zip_longest
import json
from time import process_time_ns


# One intent, two local ticks from dispatch, one credit. None is no carry.
# Zero is a gameplay carry during opening hitstop.
STEPS = (1, 1, 1, None, 0, 1, 1, 1, 1, 1)
AXES = tuple(range(9))
_HEADINGS = bytes(AXES)


@dataclass(frozen=True, init=False)
class State:
    # Explicit slots keep Python 3.9 support and the frozen dataclass API.
    __slots__ = ("phase", "credit", "queued", "expires", "accepted")
    phase: object
    credit: int
    queued: bool
    expires: object
    accepted: tuple

    # A frozen dataclass still allows replaying its generated initializer on
    # an existing instance. Construct only fresh objects for shared prefixes.
    def __new__(cls, phase=0, credit=1, queued=False, expires=-1, accepted=()):
        self = object.__new__(cls)
        object.__setattr__(self, "phase", phase)
        object.__setattr__(self, "credit", credit)
        object.__setattr__(self, "queued", queued)
        object.__setattr__(self, "expires", expires)
        object.__setattr__(self, "accepted", accepted)
        return self

    def __reduce__(self):
        return State, (self.phase, self.credit, self.queued, self.expires, self.accepted)


@dataclass(frozen=True)
class Work:
    advances: int
    projections: int = 0
    holds_reused: int = 0

    @property
    def rows(self):
        return self.advances + self.projections


def exact(t):
    return type(t) in (int, Fraction)


def valid_step(delta):
    return delta is None or (exact(delta) and 0 <= delta <= 2)


def validate(s):
    if (not isinstance(s, State) or not exact(s.phase) or s.phase < 0 or
            type(s.credit) is not int or s.credit not in (0, 1) or type(s.queued) is not bool or
            not exact(s.expires) or (s.expires != -1 and not 2 <= s.expires <= s.phase+2) or
            type(s.accepted) is not tuple):
        raise ValueError("invalid initial state")
    if s.accepted:
        a = s.accepted
        if (len(a) != 3 or s.credit != 0 or type(a[0]) is not int or a[0] < 0 or
                not exact(a[1]) or not 3 <= a[1] < 6 or a[1] >= s.phase or
                type(a[2]) is not int or a[2] not in AXES):
            raise ValueError("invalid accepted edge")


def advance(s, index, delta, press, axes):
    """Checked single transition for boundary tests."""
    validate(s)
    if (type(index) is not int or index < 0 or not valid_step(delta) or type(press) is not bool
            or type(axes) is not int or axes not in AXES):
        raise ValueError("invalid control")
    return _advance(s, index, delta, press, axes)


def _advance(s, index, delta, press, axes):
    """Same transition on all paths. Inputs checked once per sweep."""
    if delta is None:
        return replace(s, queued=press or s.queued)
    deadline = s.phase+2 if press or s.queued else s.expires
    end = s.phase + delta
    # First eligible quantum of [phase, end) intersected with [3, 6) and lifetime.
    # An empty interval on a zero carry still dispatches the buffered intent.
    local = max(s.phase, 3)
    if local < end and local < 6 and local < deadline and s.credit:
        return State(end, s.credit-1, accepted=(index, local, axes))
    return replace(s, phase=end, queued=False, expires=deadline)


def _serial(steps, root, tracks, count, share_prefix, emit):
    baseline = [root]
    if share_prefix:
        for i, delta in enumerate(steps):
            baseline.append(_advance(baseline[-1], i, delta, False, 0))
    calls = len(baseline)-1
    for press in range(count):
        for axis in AXES:
            trace = baseline[:press+1]
            for i in range(len(trace)-1, len(steps)):
                heading = (axis if tracks is None else tracks[axis][i]) if i >= press else 0
                trace.append(_advance(trace[-1], i, steps[i], i == press, heading))
                calls += 1
            emit((press, axis), trace)
    return Work(calls)


def _factored(steps, root, tracks, count, emit):
    # Direction is write-only on acceptance. No future button is pressed in
    # this sweep. The accepted stamp survives all remaining controls unchanged.
    baseline = [root]
    for i, delta in enumerate(steps):
        baseline.append(_advance(baseline[-1], i, delta, False, 0))
    calls, projections, holds = len(steps), 0, 0
    recent = variants = None
    for press in range(count):
        # A later press cannot accept at an earlier index. Drop scratch
        # promptly. Eviction only costs a recomputation.
        if recent is not None and recent.accepted[0] < press:
            recent = variants = None
        head = baseline[:press+1]
        for i in range(press, len(steps)):
            delta = steps[i]
            # Probe only. Keep a full baseline, never suppress a button or a
            # queued dispatch on a zero carry. Every hold still has an output.
            if i > press and (delta is None or
                              (type(delta) is int and delta == 0 and not head[-1].queued)):
                head.append(head[-1])
                holds += 1
                continue
            post = _advance(head[-1], i, delta, i == press, 0)
            calls += 1
            if not post.accepted:
                head.append(post)
                continue
            # Full post-state includes acceptance index, phase and deadline.
            # The immutable remaining step stream is local to this invocation.
            if post != recent:
                neutral = [post]
                for j in range(i+1, len(steps)):
                    neutral.append(_advance(neutral[-1], j, steps[j], False, 0))
                    calls += 1
                recent, variants = post, [None]*len(AXES)
                variants[0] = neutral
                del neutral
            for axis in AXES:
                heading = axis if tracks is None else tracks[axis][i]
                if variants[heading] is None:
                    stamp = (i, post.accepted[1], heading)
                    variants[heading] = [State(t.phase, t.credit, t.queued, t.expires, stamp)
                                         for t in variants[0]]
                    projections += len(variants[0])
                emit((press, axis), head + variants[heading])
                # A later press cannot reach this hit. With fixed axes each
                # non-neutral variant is consumed once at this press.
                if i == press and tracks is None and heading:
                    variants[heading] = None
            break
        else:
            for axis in AXES:
                emit((press, axis), head.copy())
    return Work(calls, projections, holds)


def _clean(root):
    return not (root.accepted or root.queued or root.expires > root.phase)


def _inputs(steps, root, tracks, count):
    validate(root)
    if type(steps) is not tuple or not steps or not all(map(valid_step, steps)):
        raise ValueError("invalid schedule")
    if count is None:
        count = len(steps)
    if type(count) is not int or not 0 < count <= len(steps):
        raise ValueError("invalid press span")
    if tracks is not None and (type(tracks) is not tuple or len(tracks) != len(AXES)
            or any(type(row) is not tuple or len(row) != len(steps)
                   or any(type(a) is not int or a not in AXES for a in row) for row in tracks)):
        raise ValueError("invalid direction streams")
    return count


@dataclass(frozen=True, init=False)
class Record:
    """A press changes queue, deadline and accepted stamp at most once each."""
    __slots__ = ("dispatch", "deadline", "hit", "local", "headings")
    dispatch: int
    deadline: object
    hit: int
    local: object
    headings: bytes

    def __new__(cls, dispatch, deadline, hit, local, headings):
        self = object.__new__(cls)
        object.__setattr__(self, "dispatch", dispatch)
        object.__setattr__(self, "deadline", deadline)
        object.__setattr__(self, "hit", hit)
        object.__setattr__(self, "local", local)
        object.__setattr__(self, "headings", headings)
        return self

    def __reduce__(self):
        return Record, (self.dispatch, self.deadline, self.hit, self.local, self.headings)


@dataclass(frozen=True, init=False)
class History:
    """Immutable single-edge state history. Reading a trace returns a fresh list."""
    __slots__ = ("root", "phases", "records")
    root: State
    phases: tuple
    records: tuple

    def __new__(cls, root, phases, records):
        self = object.__new__(cls)
        object.__setattr__(self, "root", root)
        object.__setattr__(self, "phases", phases)
        object.__setattr__(self, "records", records)
        return self

    def __reduce__(self):
        return History, (self.root, self.phases, self.records)

    def __len__(self):
        return len(self.records)*len(AXES)

    def __iter__(self):
        return product(range(len(self.records)), AXES)

    def _record(self, press, axis):
        if (type(press) is not int or not 0 <= press < len(self.records)
                or type(axis) is not int or axis not in AXES):
            raise KeyError((press, axis))
        return self.records[press]

    def at(self, press, axis, boundary):
        """Boundary zero is the root. The effect of control i first appears at i+1."""
        record = self._record(press, axis)
        if type(boundary) is not int or not 0 <= boundary < len(self.phases):
            raise IndexError(boundary)
        if boundary == 0:
            return self.root
        return self._state(record, press, axis, boundary)

    def _state(self, record, press, axis, k):
        if k > record.hit:
            stamp = (record.hit, record.local, record.headings[axis])
            return State(self.phases[k], self.root.credit-1, accepted=stamp)
        queued = press < k <= record.dispatch
        expiry = record.deadline if k > record.dispatch else self.root.expires
        return State(self.phases[k], self.root.credit, queued, expiry)

    def __getitem__(self, key):
        if type(key) is not tuple or len(key) != 2:
            raise KeyError(key)
        press, axis = key
        rec = self._record(press, axis)
        row = [self.root]
        for k in range(1, len(self.phases)):
            row.append(self._state(rec, press, axis, k))
        return row

    def editable(self):
        """Keep independent mutable lists for requested rows until this view is dropped."""
        return EditableRows(self)

    def items(self):
        """Decode in press order with only one accepted suffix set live.

        Each yielded list is independent. Keeping all the lists incurs the
        normal materialization cost. Reading one never replays the controls.
        """
        n = len(self.phases)-1
        recent = variants = None
        prefix = [self.root]
        for press, rec in enumerate(self.records):
            if press:
                prefix.append(State(self.phases[press], self.root.credit, False, self.root.expires))
            endpoint = (rec.hit, rec.local)
            if recent != endpoint:
                recent, variants = endpoint, [None]*len(AXES) if rec.hit < n else None
            head = prefix if rec.hit == press else prefix.copy()
            for k in range(press+1, rec.hit+1):
                # Reuse an unmodified hold only after the press. A carry can
                # dispatch a queued intent even when phase does not change.
                if k > press+1 and k != rec.dispatch+1 and self.phases[k] is self.phases[k-1]:
                    head.append(head[-1])
                else:
                    head.append(self._state(rec, press, 0, k))
            if variants is None:
                for axis in AXES:
                    yield (press, axis), head.copy()
                continue
            for axis, heading in enumerate(rec.headings):
                if variants[heading] is None:
                    stamp = (rec.hit, rec.local, heading)
                    variants[heading] = [State(self.phases[k], self.root.credit-1, accepted=stamp)
                                         for k in range(rec.hit+1, n+1)]
                yield (press, axis), head + variants[heading]
                # Retain a shared suffix through its final possible reader,
                # including repeated headings in this row.
                if rec.hit == press and (rec.headings is _HEADINGS or
                                         rec.headings.find(heading, axis+1) < 0):
                    variants[heading] = None


class EditableRows(Mapping):
    """Fixed keys. Reads pin a real list, including deletions and other caller edits."""
    __slots__ = ("_book", "_rows", "_ordered", "_prefix", "_press", "_head", "_tails")

    def __init__(self, book):
        self._book = book
        self._rows = {}
        self._ordered = book.items()

    def __len__(self):
        return len(self._book)

    def __iter__(self):
        return iter(self._book)

    def __contains__(self, key):
        if type(key) is not tuple or len(key) != 2:
            return False
        try:
            self._book._record(*key)
        except KeyError:
            return False
        return True

    def __getitem__(self, key):
        # Validate before probing. (False, 0) compares equal to (0, 0).
        if key not in self:
            raise KeyError(key)
        if key not in self._rows:
            press, axis = key
            if self._ordered is not None and press*len(AXES)+axis == len(self._rows):
                # The ordered decoder shares immutable states and never reads a
                # returned list back. Release its scratch on the first skipped row.
                self._rows[key] = next(self._ordered)[1]
            else:
                if self._ordered is not None:
                    self._ordered = None
                    self._prefix = [self._book.root]
                    self._press = None
                self._rows[key] = self._scattered(press, axis)
        return self._rows[key]

    def _scattered(self, press, axis):
        """Share immutable states within this history, never a caller's mutable list."""
        book = self._book
        rec = book.records[press]
        if self._press != press:
            # An unpressed prefix only grows to the furthest requested press.
            while len(self._prefix) <= press:
                phase = book.phases[len(self._prefix)]
                self._prefix.append(State(phase, book.root.credit, False, book.root.expires))
            head = self._prefix[:press+1]
            for k in range(press+1, rec.hit+1):
                if k > press+1 and k != rec.dispatch+1 and book.phases[k] is book.phases[k-1]:
                    head.append(head[-1])
                else:
                    head.append(book._state(rec, press, 0, k))
            # Within one captured schedule an identical hit fixes the entire
            # accepted suffix except for the heading. Keep at most one set.
            if self._press is None or book.records[self._press].hit != rec.hit:
                self._tails = [None]*len(AXES) if rec.headings else None
            self._head = head
            self._press = press
        if self._tails is None:
            return self._head.copy()
        heading = rec.headings[axis]
        if self._tails[heading] is None:
            stamp = (rec.hit, rec.local, heading)
            self._tails[heading] = [State(phase, book.root.credit-1, accepted=stamp)
                                    for phase in book.phases[rec.hit+1:]]
        return self._head + self._tails[heading]


def capture(steps=STEPS, root=State(), tracks=None, count=None):
    """Store all state fields by change points, with no replay on readback.

    For a previously accepted or pending root, use run() and its serial fallback.
    The state archive does not replace the separately retained raw control streams.
    """
    count = _inputs(steps, root, tracks, count)
    if type(root) is not State or not _clean(root):
        raise ValueError("capture requires a clean single-edge root, use run for pending state")
    phases = [root.phase]
    for delta in steps:
        phases.append(phases[-1] if delta is None else phases[-1]+delta)
    n = len(steps)
    dispatch = hit = n
    local, headings = None, b""
    records = [None]*count
    # Scan backwards to find the next carry (including zero) and first legal
    # positive interval. Missing events use n, past every control index.
    for i in range(n-1, -1, -1):
        if steps[i] is not None:
            dispatch = i
            first = max(phases[i], 3)
            if root.credit and first < phases[i+1] and first < 6:
                hit, local = i, first
                headings = _HEADINGS if tracks is None else bytes(row[i] for row in tracks)
        if i < count:
            expiry = phases[dispatch]+2 if dispatch < n else root.expires
            if hit < n and local < expiry:
                records[i] = Record(dispatch, expiry, hit, local, headings)
            else:
                records[i] = Record(dispatch, expiry, n, None, b"")
    return History(root, tuple(phases), tuple(records))


def run(mode, steps=STEPS, root=State(), tracks=None, count=None):
    """Return all input-keyed lists, including root and every held tick.

    count limits press positions only. Remaining steps drain outstanding intents.
    Optional tracks give immutable headings by direction and absolute control
    from the chosen press onward. Earlier headings are always neutral. A live
    initial intent uses the scalar one-slot model, without queue composition.
    """
    traces = {}
    work = _produce(mode, steps, root, tracks, count, traces.__setitem__)
    return traces, work


def _produce(mode, steps, root, tracks, count, emit):
    """Deliver the same independent lists to either storage or a synchronous reader."""
    count = _inputs(steps, root, tracks, count)
    if mode not in ("cold", "prefix", "factored"):
        raise ValueError("unknown mode")
    if mode == "factored" and _clean(root):
        return _factored(steps, root, tracks, count, emit)
    return _serial(steps, root, tracks, count, mode != "cold", emit)


def sweep(shared):
    """Original ten-control comparison, retained as an independent baseline."""
    traces, work = run("prefix" if shared else "cold")
    return traces, work.advances


def compare(steps=STEPS, count=len(STEPS), root=State()):
    history = capture(steps, root, count=count)
    result = {}
    pending = accepted = 0

    def check(key, row):
        nonlocal pending, accepted
        if next(expected, None) != (key, row):
            raise ValueError(f"{mode} differs from the state archive")
        if mode == "cold":
            last = row[-1]
            pending += last.queued or last.expires > last.phase
            accepted += bool(last.accepted)

    for mode in ("cold", "prefix", "factored"):
        expected = history.items()
        work = _produce(mode, steps, root, None, count, check)
        if next(expected, None) is not None:
            raise ValueError(f"{mode} omitted a trace")
        result[mode] = dict(advances=work.advances, projections=work.projections,
                            holds_reused=work.holds_reused, rows=work.rows)
    return dict(traces=len(history), observations=len(history)*len(history.phases),
                pending=pending, accepted=accepted, work=result,
                archive=dict(phases=len(history.phases), records=len(history.records)))


def read_all(steps, count, root):
    """Build the immutable archive and read all fields into independent lists.

    The consumer retains just the archive. Collecting all lists costs extra.
    """
    history = capture(steps, root, count=count)
    seen = sum(len(row) for _, row in history.items())
    if seen != len(history)*(1+len(steps)):
        raise ValueError("incomplete readback")
    return history


def benchmark(steps, count=len(STEPS), root=State()):
    """Interleave modes. Measure CPU, warmed peak and post-collection peak separately."""
    functions = {
        "cold": lambda: run("cold", steps, root, count=count),
        "prefix": lambda: run("prefix", steps, root, count=count),
        "factored": lambda: run("factored", steps, root, count=count),
        "archive": lambda: capture(steps, root, count=count),
        "archive_read": lambda: read_all(steps, count, root),
    }
    return _measure(functions, len(steps))


def benchmark_edits(steps, count, root=State(), *, all_rows=False, reverse=False):
    """Pin one row per heading or every row, then compare all keys and states."""
    tracks = tuple(tuple((a+2*i) % 9 for i in range(len(steps))) for a in AXES)
    keys = tuple(product(range(count), AXES)) if all_rows else tuple(
        (axis*(count-1)//8, axis) for axis in AXES)
    if reverse:
        keys = keys[::-1]

    def edit(rows, original=None):
        for key in keys:
            row = rows[key]
            if original is not None and row != original[key]:
                raise ValueError(f"history differs before editing {key}")
            row.pop()
        return rows

    functions = {
        "factored": lambda ref=None: edit(run("factored", steps, root, tracks, count)[0], ref),
        "collected": lambda ref=None: edit(dict(capture(steps, root, tracks, count).items()), ref),
        "on_demand": lambda ref=None: edit(capture(steps, root, tracks, count).editable(), ref),
    }
    original = run("cold", steps, root, tracks, count)[0]
    expected = original.copy()
    for key in keys:
        expected[key] = original[key][:-1]
    for name, fn in functions.items():
        if any(a != b for a, b in zip_longest(expected.items(), fn(original).items())):
            raise ValueError(f"{name} changed the edited history")
    del original, expected
    return _measure(functions, len(steps))


def _measure(functions, length):
    import gc
    from statistics import median
    import tracemalloc
    if tracemalloc.is_tracing():
        raise RuntimeError("run the benchmark outside an existing tracemalloc session")
    modes = tuple(functions)
    times = {name: [] for name in modes}
    repeats = 10 if length <= 16 else 1
    for cycle in range(24):
        for offset in range(len(modes)):
            name = modes[(cycle+offset) % len(modes)]
            fn = functions[name]
            start = process_time_ns()
            for _ in range(repeats):
                fn()
            cost = (process_time_ns()-start) / (1000*repeats)
            if cycle >= 3:
                times[name].append(cost)

    def peak(fn, clear):
        gc.collect()
        if not clear:
            for _ in range(3):
                fn()
        tracemalloc.start()
        try:
            retained = fn()
            return tracemalloc.get_traced_memory()[1]
        finally:
            tracemalloc.stop()

    return {name: dict(median_cpu_us=round(median(times[name]), 2),
                       traced_peak_bytes=peak(fn, False), after_gc_bytes=peak(fn, True))
            for name, fn in functions.items()}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--benchmark", action="store_true", help="time and trace Python sweeps")
    parser.add_argument("--edits", action="store_true", help="measure sparse and full mutable reads")
    parser.add_argument("--dense", action="store_true", help="add long, fractional and all-hit sweeps")
    args = parser.parse_args()
    cases = dict(fixture=(STEPS, 10), through_expiry=(STEPS + (1,), 10))
    if args.dense:
        cases.update(long=((1,)*64 + (2,), 64), fractional=((Fraction(1, 4),)*32 + (2,), 32),
                     all_hit=((Fraction(1, 32),)*64, 64, State(3)))
    data = {key: compare(*case) for key, case in cases.items()}
    data.update(qualification="unverified", scope="offline single-edge control only")
    if any(data[key]["pending"] for key in cases if key != "fixture"):
        raise ValueError("drain left a pending intent")
    if args.dense and data["all_hit"]["accepted"] != 64*len(AXES):
        raise ValueError("missing in-window acceptance")
    if args.benchmark:
        for key, case in cases.items():
            data[key]["python"] = benchmark(*case)
    if args.edits:
        for key, case in cases.items():
            data[key]["edit_nine"] = benchmark_edits(*case)
            data[key]["edit_all"] = benchmark_edits(*case, all_rows=True)
            data[key]["edit_reverse"] = benchmark_edits(*case, all_rows=True, reverse=True)
    print(json.dumps(data, indent=2))


if __name__ == "__main__":
    main()
