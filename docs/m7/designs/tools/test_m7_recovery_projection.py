"""AK16 offline 3D measurements. Exact metres, kilograms and 60 Hz owner crossings."""
from collections.abc import Iterator
from dataclasses import dataclass
from fractions import Fraction as F
from math import gcd, lcm
import sys
from typing import NamedTuple
import unittest


class Crossing(NamedTuple):
    tick: int
    support: tuple  # identity, generation, path revision
    origin: tuple
    basis: tuple  # world directions of the local axes
    normal: tuple  # fixed in support space
    body: tuple  # (identity, mass, final world center) in reduction order
    load: tuple
    cut: bool = False  # includes pending cuts through zero-crossing holds


class Reading(NamedTuple):
    mass: F
    center: tuple
    height: F
    momentum: tuple
    change: tuple


@dataclass
class Work:
    frames: int = 0
    visits: int = 0
    mass_adds: int = 0
    projections: int = 0
    momenta: int = 0
    changes: int = 0
    probes: int = 0
    hits: int = 0
    stationary: int = 0
    report_probes: int = 0
    report_hits: int = 0
    stored_keys: int = 0
    scaled: bool = False

    def arithmetic(self):
        if self.scaled:
            raise ValueError("the rational operation model excludes integer grid conversions")
        # 4 dot products + 1 cross product to check the frame. Each part
        # contributes three multiplies and three adds. Per channel divide,
        # translate, rotate and project. p uses 60*M once for all axes.
        return (29*(self.frames-self.hits) + 6*self.visits + self.mass_adds
                + 26*self.projections - 5*self.stationary + 7*self.momenta + 3*self.changes)


def dot(a, b):
    return a[0]*b[0] + a[1]*b[1] + a[2]*b[2]


def exact(x):
    if type(x) is int:
        return True
    if type(x) is not F:
        return False
    n, d = getattr(x, "numerator", None), getattr(x, "denominator", None)
    return type(n) is int and type(d) is int and d > 0 and gcd(n, d) == 1


def seal_checkpoint(state, prior):
    """Detach just the validated evidence that a later tail will read."""
    sample, keys, pair = state

    def freeze(vector):
        if all(type(x) is int for x in vector):
            return vector
        return tuple(F(x) if type(x) is F else x for x in vector)

    frame = sample._replace(origin=freeze(sample.origin), basis=tuple(map(freeze, sample.basis)),
                            normal=freeze(sample.normal), body=(), load=())
    if prior and keys == prior[1]:
        keys = prior[1]
    elif any(type(m) is F for _, m in keys):
        keys = tuple((k, F(m) if type(m) is F else m) for k, m in keys)
    return frame, keys, pair


def validate(s, prior, work, checked):
    """Only sweep supplies a checked frame, from its fully validated baseline."""
    def vector(v):
        return type(v) is tuple and len(v) == 3 and all(map(exact, v))

    if (type(s) is not Crossing or type(s.tick) is not int or s.tick != (prior.tick+1 if prior else 0)
            or type(s.cut) is not bool or type(s.support) is not tuple or len(s.support) != 3
            or any(type(x) is not int or x < 0 for x in s.support)):
        raise ValueError("invalid crossing")
    if (type(s.basis) is not tuple or len(s.basis) != 3
            or not all(map(vector, (*s.basis, s.origin, s.normal)))):
        raise ValueError("invalid vector")
    if prior and not s.cut and s.support == prior.support and s.normal != prior.normal:
        raise ValueError("changed landing normal")
    work.frames += 1
    if checked is not None:
        work.probes += 1
    if (checked is not None and not s.cut and not checked.cut
            and (not prior or prior.support == s.support)
            and s.tick == checked.tick and s.support == checked.support
            and s.origin == checked.origin and s.basis == checked.basis and s.normal == checked.normal):
        work.hits += 1
    else:
        x, y, z = s.basis
        if (dot(s.normal, s.normal) != 1 or dot(x, x) != 1 or dot(y, y) != 1 or dot(x, y)
                or z != (x[1]*y[2]-x[2]*y[1], x[2]*y[0]-x[0]*y[2], x[0]*y[1]-x[1]*y[0])):
            raise ValueError("invalid frame")
    # The fixture binds body slots 0..18. Payload slots follow in source order.
    seen = set()
    if type(s.body) is not tuple or type(s.load) is not tuple or len(s.body) != 19:
        raise ValueError("incomplete body")
    for i, part in enumerate(s.body + s.load):
        if type(part) is not tuple or len(part) != 3:
            raise ValueError("invalid part shape")
        key, mass, point = part
        if (type(key) is not int or key in seen or (key != i if i < 19 else key < 19)
                or not exact(mass) or mass <= 0 or not vector(point)):
            raise ValueError("invalid part")
        seen.add(key)
    return tuple((key, mass) for key, mass, _ in s.body + s.load)


def exhaustive(samples, work, hoist=False, checked=()):
    """Calculate each channel independently once per crossing. Keep prior outputs."""
    rows = []
    previous = masses = None
    for i, s in enumerate(samples):
        keys = validate(s, previous, work, checked[i] if checked else None)
        same = keys == masses
        continuous = same and not s.cut and s.support == previous.support
        row = []
        for channel, parts in enumerate((s.body, s.body + s.load)):
            work.visits += len(parts)
            if hoist and same:
                total = rows[-1][channel].mass
            else:
                work.mass_adds += len(parts)
                total = sum((m for _, m, _ in parts), F(0))
            world = [sum(m*p[a] for _, m, p in parts) / total for a in range(3)]
            dx, dy, dz = (world[j]-s.origin[j] for j in range(3))
            center = tuple(dx*x + dy*y + dz*z for x, y, z in s.basis)
            nx, ny, nz = s.normal
            height = center[0]*nx + center[1]*ny + center[2]*nz
            work.projections += 1
            p = dp = ()
            if continuous:
                last = rows[-1][channel]
                scale = 60*total
                p = tuple(scale*(center[a]-last.center[a]) for a in range(3))
                work.momenta += 1
                if last.momentum:
                    dp = tuple(p[j]-last.momentum[j] for j in range(3))
                    work.changes += 1
            row.append(Reading(total, center, height, p, dp))
        rows.append(tuple(row))
        previous, masses = s, keys
    return tuple(rows)


REPORT_LIMIT = 64  # Temporary keys per sweep. Never caps the output.


def scaled_centers(s, readings, work):
    """Use one exact length unit while accumulating integral masses."""
    # Pick an exact grid each crossing. No fixed precision or rounding.
    origin = s.origin
    work.visits += len(s.body)+len(s.load)  # Include the denominator pass.
    denominators = [v.denominator for _, _, point in s.body+s.load for v in point]
    unit = lcm(*denominators, *(v.denominator for v in origin))
    ax, ay, az = (v.numerator * (unit // v.denominator) for v in origin)
    rotation = lcm(*[v.denominator for axis in s.basis for v in axis])
    basis = [[v.numerator * (rotation // v.denominator) for v in axis] for axis in s.basis]
    mx = my = mz = mass = 0
    for i, group in enumerate((s.body, s.load)):
        work.visits += len(group)
        if readings:
            total = readings[i].mass
            mass = total.numerator
        else:
            work.mass_adds += len(group)
            mass += sum(m for _, m, _ in group)
            total = F(mass)
        for _, m, (x, y, z) in group:
            mx += m*x.numerator * (unit // x.denominator)
            my += m*y.numerator * (unit // y.denominator)
            mz += m*z.numerator * (unit // z.denominator)
        offset = (mx-mass*ax, my-mass*ay, mz-mass*az)
        denominator = mass*unit*rotation
        center = (F(dot(basis[0], offset), denominator), F(dot(basis[1], offset), denominator),
                  F(dot(basis[2], offset), denominator))
        yield total, center


def difference(a, b, scale):
    return F((a.numerator*b.denominator - b.numerator*a.denominator)*scale,
             a.denominator*b.denominator)


def fraction_centers(s, readings, work):
    total, moment = F(0), [0, 0, 0]
    for i, group in enumerate((s.body, s.load)):
        if readings:
            total = readings[i].mass
        for _, m, point in group:
            work.visits += 1
            if not readings:
                total += m
                work.mass_adds += 1
            for a in range(3):
                moment[a] += m*point[a]
        offset = (moment[0]/total-s.origin[0], moment[1]/total-s.origin[1],
                  moment[2]/total-s.origin[2])
        x, y, z = s.basis
        center = dot(x, offset), dot(y, offset), dot(z, offset)
        yield total, center


def observe(s, prior, work, checked=None, pool=None, scaled=False):
    """One immutable prefix endpoint. Never reuse a world transform or rounded COM."""
    previous, masses, readings = prior or (None, None, ())
    keys = validate(s, previous, work, checked)
    same = keys == masses
    history = readings if same and s.support == previous.support and not s.cut else ()
    row = []
    calculate = scaled_centers if scaled and all(type(m) is int for _, m in keys) else fraction_centers
    for i, (total, center) in enumerate(calculate(s, readings if same else (), work)):
        work.projections += 1
        p = dp = ()
        if history:
            last = history[i]
            # Same mass, fixed normal, recomputed local center. Both differences
            # must already exist and be zero. Empty histories are not zeros.
            if (pool is not None and last.change and center == last.center
                    and not any(last.momentum) and not any(last.change)):
                work.stationary += 1
                row.append(last)
                continue
            a, b, c = last.center
            if calculate is scaled_centers:
                scale = 60*total.numerator
                p = (difference(center[0], a, scale), difference(center[1], b, scale),
                     difference(center[2], c, scale))
            else:
                scale = 60*total
                p = scale*(center[0]-a), scale*(center[1]-b), scale*(center[2]-c)
            work.momenta += 1
            if last.momentum:
                a, b, c = last.momentum
                dp = p[0]-a, p[1]-b, p[2]-c
                work.changes += 1
        height = center[1] if scaled and s.normal == Y else dot(center, s.normal)
        row.append(Reading(total, center, height, p, dp))
    if pool is None:
        return s, keys, tuple(row)
    if history and row[0] is history[0] and row[1] is history[1]:
        return s, keys, history
    pair = tuple(row)
    work.report_probes += 1
    # Intern only the immutable output. Inputs and history bindings never
    # come from this table. A full table keeps emitting every new value.
    saved = pool.setdefault(pair, pair) if len(pool) < REPORT_LIMIT else pool.get(pair, pair)
    work.report_hits += saved is not pair
    work.stored_keys = len(pool)
    return s, keys, saved


def check_fork(base, fork):
    if type(fork) is not tuple or len(fork) != 2:
        raise ValueError("invalid fork")
    i, tail = fork
    if (type(i) is not int or not 0 <= i < len(base) or type(tail) is not tuple
            or len(tail) != len(base)-i):
        raise ValueError("incomplete schedule")


def sweep(base, forks, mode, *, reuse_frames=False):
    """Inputs are immutable prefix references plus complete, independently replayed tails."""
    if mode not in ("cold", "hoisted", "fused", "shared", "rolling", "compact", "scaled"):
        raise ValueError("unknown measurement mode")
    rolling = mode in ("rolling", "compact", "scaled")
    if not rolling:
        base = tuple(base)
        if not base:
            raise ValueError("incomplete schedule")
        forks = tuple(forks)
        for fork in forks:
            check_fork(base, fork)
    work = Work(scaled=mode == "scaled")
    checked = base if reuse_frames and not rolling else ()
    if mode in ("cold", "hoisted"):
        outputs = [exhaustive(base, work, mode == "hoisted")]
        for i, tail in forks:
            outputs.append(exhaustive(base[:i] + tail, work, mode == "hoisted", checked))
        return outputs, work
    pool = {} if mode in ("compact", "scaled") else None
    checkpoints = [None]
    for sample in base:
        state = observe(sample, checkpoints[-1], work, pool=pool, scaled=mode == "scaled")
        checkpoints.append(seal_checkpoint(state, checkpoints[-1]) if rolling else state)
        del sample, state
    if len(checkpoints) == 1:
        raise ValueError("incomplete schedule")
    if rolling:
        del base
    if rolling and reuse_frames:
        checked = tuple(state[0] for state in checkpoints[1:])
    baseline = tuple(state[2] for state in checkpoints[1:])
    outputs = [baseline]
    for fork in forks:
        if rolling:
            check_fork(baseline, fork)
        i, tail = fork
        if mode == "fused":  # Same arithmetic and checks, recompute every prefix.
            i, tail = 0, base[:i] + tail
        prior = checkpoints[i]
        row = list(baseline[:i])
        for j, s in enumerate(tail, i):
            prior = observe(s, prior, work, checked[j] if checked else None, pool, mode == "scaled")
            row.append(prior[2])
        outputs.append(tuple(row))
        # Release this nonempty input tail before requesting the next one.
        del fork, tail, prior, s
    return outputs, work


def read_sweep(ticks, prefixes, base, forks, *, reuse_frames=False):
    """Scaled trial with an independently supplied schedule and one-shot readers.

    Every fork is (zero-based ordinal, prefix length, crossing iterator).
    Stage results privately until each reader and the fork list end exactly.
    """
    if (type(ticks) is not int or ticks < 1 or type(prefixes) is not tuple
            or any(type(i) is not int or not 0 <= i < ticks for i in prefixes)
            or not isinstance(base, Iterator) or not isinstance(forks, Iterator)):
        raise ValueError("invalid reader schedule")

    def take(source, label, position):
        try:
            return next(source)
        except StopIteration:
            raise ValueError(f"short {label} at {position}") from None

    def finish(source, label):
        try:
            next(source)
        except StopIteration:
            return
        raise ValueError(f"extra {label}")

    work, pool = Work(scaled=True), {}
    checkpoints = [None]
    for j in range(ticks):
        state = observe(take(base, "baseline", j), checkpoints[-1], work, pool=pool, scaled=True)
        checkpoints.append(seal_checkpoint(state, checkpoints[-1]))
        del state
    finish(base, "baseline")
    del base
    baseline = tuple(state[2] for state in checkpoints[1:])
    outputs = [baseline]
    for ordinal, i in enumerate(prefixes):
        fork = take(forks, "fork list", ordinal)
        if (type(fork) is not tuple or len(fork) != 3
                or type(fork[0]) is not int or fork[0] != ordinal
                or type(fork[1]) is not int or fork[1] != i
                or not isinstance(fork[2], Iterator)):
            raise ValueError(f"invalid fork {ordinal}")
        tail = fork[2]
        prior = checkpoints[i]
        row = list(baseline[:i])
        final = ordinal + 1 == len(prefixes)
        for j in range(i, ticks):
            checked = checkpoints[j + 1][0] if reuse_frames else None
            state = observe(take(tail, "tail", j), prior, work, checked, pool, scaled=True)
            if final:
                # Only this private frame and its mass bindings retire. Keep
                # the baseline output, all earlier traces and the live history.
                checkpoints[j + 1] = None
            # The producer can reuse any nested rational on the next read,
            # even the final exhaustion probe. Preserve both difference histories.
            prior = seal_checkpoint(state, prior)
            row.append(prior[2])
            del state
        finish(tail, "tail")
        outputs.append(tuple(row))
        del tail, fork, prior, row
    finish(forks, "fork list")
    return outputs, work


# The platform both turns and translates. Local y is the landing normal.
X, Y, Z = (1, 0, 0), (0, 1, 0), (0, 0, 1)
BASES = ((X, Y, Z), ((F(4, 5), F(-3, 5), 0), (F(3, 5), F(4, 5), 0), Z), (Y, Z, X))


def crossing(t, direction=(0, 0)):
    basis = BASES[t % 3]
    origin = (t*7, t*t, -t)

    def place(x, y, z):
        return tuple(o + x*a + y*b + z*c for o, a, b, c in zip(origin, *basis))

    h = F(10-min(t, 2), 10)
    dx, dz = direction
    body = tuple((i, 3, place(F(i-9+dx, 100), h, F(dz, 100))) for i in range(19))
    return Crossing(t, (7, 1, 0), origin, basis, Y, body, ((19, 19, place(0, 2, 0)),))


def approach():
    # Two approach crossings seed change before the first interruption.
    base = tuple(map(crossing, range(12)))
    forks = ((i, tuple(crossing(t, (x, z)) for t in range(i, 12)))
             for i in range(2, 12) for x in (-1, 0, 1) for z in (-1, 0, 1))
    return base, forks


def benchmark_baseline():
    """Same sealed scaled path with and without a materialized baseline."""
    import gc
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run without an active allocation trace")
    for n, fork in ((12, 11), (512, 511), (512, 0)):
        def run(pinned, mode="scaled"):
            base = map(crossing, range(n))
            if pinned:
                base = tuple(base)
            tails = ((i, tuple(crossing(t, (1, 0)) for t in range(i, n))) for i in (fork,))
            return sweep(base, tails, mode, reuse_frames=mode != "cold")[0]

        expected = run(True, "cold")
        times = {False: [], True: []}
        for i in range(8):
            for pinned in (bool(i % 2), not i % 2):
                gc.collect()
                start = process_time_ns()
                result = run(pinned)
                elapsed = process_time_ns() - start
                if result != expected:
                    raise AssertionError("baseline replay mismatch")
                if i >= 2:
                    times[pinned].append(elapsed / 1e6)
                del result
        for pinned in (True, False):
            gc.collect()
            tracemalloc.start()
            try:
                result = run(pinned)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            if result != expected:
                raise AssertionError("traced replay mismatch")
            print(n, fork, "pinned" if pinned else "stream", "peak_bytes", peak,
                  "median_cpu_ms", round(median(times[pinned]), 3), flush=True)
            del result


def benchmark_tail():
    """Price retained inputs, a held tail alone and full one-pass consumption."""
    import gc
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run without an active allocation trace")
    modes = ("held", "tail-held", "reader")
    for n, prefix, varying in ((12, 11, False), (512, 511, False),
                               (512, 0, False), (512, 0, True)):
        def run(mode):
            base = map(crossing, range(n))
            tail = (crossing(t, (t + 1, -t) if varying else (1, 0)) for t in range(prefix, n))
            if mode == "reader":
                return read_sweep(n, (prefix,), base, iter(((0, prefix, tail),)), reuse_frames=True)
            if mode != "tail-held":
                base = tuple(base)
            # Produce the tail after measuring the baseline, as in --benchmark-baseline.
            forks = ((i, tuple(tail)) for i in (prefix,))
            return sweep(base, forks, "cold" if mode == "cold" else "scaled",
                         reuse_frames=mode != "cold")

        expected = run("cold")[0]
        cost = run("held")[1]
        times = {mode: [] for mode in modes}
        for cycle in range(9):
            for index in range(3):
                mode = modes[(cycle + index) % 3]
                gc.collect()
                start = process_time_ns()
                result, work = run(mode)
                elapsed = process_time_ns() - start
                if result != expected or work != cost:
                    raise AssertionError("tail replay mismatch")
                if cycle >= 3:
                    times[mode].append(elapsed / 1e6)
                del result, work
        for mode in modes:
            gc.collect()
            tracemalloc.start()
            try:
                result, work = run(mode)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            if result != expected or work != cost:
                raise AssertionError("traced tail replay mismatch")
            print(n, prefix, "varying" if varying else "fixed", mode, "peak_bytes", peak,
                  "median_cpu_ms", round(median(times[mode]), 3), "report_pairs",
                  len({id(r) for trace in result for r in trace}), flush=True)
            del result, work


def benchmark(*, scaled=False):
    """Charge complete live output, checkpoints and scratch. Never time tracing."""
    import gc
    from statistics import median
    from time import process_time_ns
    import tracemalloc

    if tracemalloc.is_tracing():
        raise RuntimeError("run without an active allocation trace")
    modes = ("rolling", "compact", "scaled") if scaled else ("shared", "rolling", "compact")
    sources = ("prebuilt", "pinned", "one-pass")
    for source in sources + (("changing",) if scaled else ()):
        def run(mode):
            if source in ("prebuilt", "changing"):
                return sweep(base, forks, mode, reuse_frames=True)
            samples, tails = approach()
            if source == "pinned":
                tails = tuple(tails)
            return sweep(samples, tails, mode, reuse_frames=True)

        def check(result):
            if result[0] != reference:
                raise AssertionError("measurement mismatch")

        base, stream = approach()
        forks = tuple(stream)
        if source == "changing":
            def change(samples):
                return tuple(s._replace(load=((19, F(s.tick+1, 3), Y),)) for s in samples)

            base = change(base)
            forks = tuple((i, change(tail)) for i, tail in forks)
        reference = sweep(base, forks, "cold")[0]
        if source in ("pinned", "one-pass"):
            del base, forks
        times = {mode: [] for mode in modes}
        for mode in modes:
            check(run(mode))
        for cycle in range(6):
            for j in range(3):
                mode = modes[(j+cycle) % 3]
                gc.collect()
                start = process_time_ns()
                result = run(mode)
                times[mode].append((process_time_ns()-start)/1e6)
                check(result)
                del result
        for mode in modes:
            gc.collect()
            tracemalloc.start()
            try:
                result = run(mode)
                peak = tracemalloc.get_traced_memory()[1]
            finally:
                tracemalloc.stop()
            check(result)
            print(source, mode, "peak_bytes", peak, "median_cpu_ms", round(median(times[mode]), 3),
                  "report_pairs", len({id(r) for trace in result[0] for r in trace}), flush=True)
            del result


class RecoveryProjection(unittest.TestCase):
    def test_reader_retains_every_branch_and_every_result(self):
        base, source = approach()
        forks = tuple(source)
        expected = sweep(base, forks, "cold")[0]
        for reuse in (False, True):
            readers = ((ordinal, i, iter(tail)) for ordinal, (i, tail) in enumerate(forks))
            result = read_sweep(12, tuple(i for i, _ in forks), iter(base), readers,
                                reuse_frames=reuse)
            self.assertEqual(result, sweep(base, forks, "scaled", reuse_frames=reuse))
            self.assertEqual(result[0], expected)
            self.assertEqual((len(result[0]), sum(map(len, result[0]))), (91, 1092))
        self.assertEqual(read_sweep(12, (), iter(base), iter(())), sweep(base, (), "scaled"))

    def test_reader_rejects_bad_contract_before_consuming_a_tail(self):
        def unreadable():
            self.fail("read past invalid schedule")
            yield

        for ticks, prefixes in ((True, (0,)), (0, ()), (1, [0]), (1, (False,)), (1, (-1,)),
                                (1, (1,)), (1, (0, 1))):
            with self.assertRaisesRegex(ValueError, "invalid reader schedule"):
                read_sweep(ticks, prefixes, unreadable(), unreadable())
        a = crossing(0)
        for bad in ((False, 0, unreadable()), (0, False, unreadable()), (1, 0, unreadable()),
                    (0, 1, unreadable()), (0, 0, (a,)), (0, 0), [0, 0, unreadable()], None):
            with self.assertRaisesRegex(ValueError, "invalid fork"):
                read_sweep(1, (0,), iter((a,)), iter((bad,)))
        for source, error in (((), "short baseline"), ((a, a), "extra baseline")):
            with self.assertRaisesRegex(ValueError, error):
                read_sweep(1, (0,), iter(source), unreadable())
        with self.assertRaisesRegex(ValueError, "short fork list"):
            read_sweep(1, (0, 0), iter((a,)), iter(((0, 0, iter((a,))),)))
        with self.assertRaisesRegex(ValueError, "extra fork list"):
            read_sweep(1, (), iter((a,)), iter(((0, 0, unreadable()),)))

    def test_reader_rejects_late_failure_without_publishing_any_branch(self):
        base = tuple(map(crossing, range(6)))
        visible = sweep(base, (), "scaled")
        original = visible

        def broken(last, failure=None):
            yield from base[1:-1]
            yield from last
            if failure:
                raise failure
            if last:
                self.fail("reader consumed beyond the first invalid crossing")

        def branches(tail):
            yield 0, 1, iter(base[1:])
            yield 1, 1, tail
            self.fail("reader continued to another branch")

        for source, error, text in (
                (broken(()), ValueError, "short tail"),
                (broken((base[-1], None)), ValueError, "extra tail"),
                (broken((base[-2],)), ValueError, "invalid crossing"),
                (broken((base[-1]._replace(body=()),)), ValueError, "incomplete body"),
                (broken((base[-1],), OSError("late read")), OSError, "late read")):
            with self.assertRaisesRegex(error, text):
                visible = read_sweep(6, (1, 1), iter(base), branches(source), reuse_frames=True)
            self.assertIs(visible, original)
            self.assertEqual(visible, sweep(base, (), "scaled"))
        # A fresh retry starts from the baseline and preserves the first branch.
        result = read_sweep(6, (1, 1), iter(base),
                            iter(((0, 1, iter(base[1:])), (1, 1, iter(base[1:])))))
        self.assertEqual(result[0], visible[0] * 3)

    def test_reader_detaches_nested_evidence_before_resuming(self):
        base = tuple(map(crossing, range(6)))

        def tail():
            mass = F(19)
            for j in range(1, 6):
                yield base[j]._replace(load=((19, mass, X),))
                mass._numerator += 1

        rows, _ = read_sweep(6, (1,), iter(base), iter(((0, 1, tail()),)), reuse_frames=True)
        expected = tuple(base[j]._replace(load=((19, F(18 + j), X),)) for j in range(1, 6))
        self.assertEqual(rows, sweep(base, ((1, expected),), "cold")[0])
        self.assertEqual([r.mass for _, r in rows[1]], [76, 76, 77, 78, 79, 80])
        self.assertFalse(any(r.momentum for pair in rows[1][2:] for r in pair))

        def tilt():
            normal = (F(0), F(1), 0)
            yield base[0]._replace(normal=normal)
            normal[0]._numerator, normal[1]._numerator = 1, 0
            yield base[1]._replace(normal=normal)

        with self.assertRaisesRegex(ValueError, "changed landing normal"):
            read_sweep(2, (0,), iter(base[:2]), iter(((0, 0, tilt()),)), reuse_frames=True)

    def test_approach_and_interrupt_sweep(self):
        base, stream = approach()
        forks = tuple(stream)
        expected, cold = sweep(base, forks, "cold")
        hoisted, cached = sweep(base, forks, "hoisted")
        actual, fast = sweep(base, forks, "shared")
        self.assertEqual(actual, expected)
        self.assertEqual(hoisted, expected)
        self.assertEqual(sum(map(len, actual)), 1092)
        self.assertEqual(cold, Work(1092, 42588, 42588, 2184, 2002, 1820))
        self.assertEqual(fast, Work(507, 10140, 20, 1014, 1012, 1010))
        self.assertEqual((cold.arithmetic(), cached.arithmetic(), fast.arithmetic()),
                         (406042, 367003, 112041))
        for mode, counts, operations in (
            ("hoisted", Work(1092, 42588, 3549, 2184, 2002, 1820, 1080, 1080), 335683),
            ("fused", Work(1092, 21840, 1820, 2184, 2002, 1820, 1080, 1080), 209466),
            ("shared", Work(507, 10140, 20, 1014, 1012, 1010, 495, 495), 97686),
            ("rolling", Work(507, 10140, 20, 1014, 1012, 1010, 495, 495), 97686),
            ("compact", Work(507, 10140, 20, 1014, 452, 450, 495, 495, 560, 227, 174, 53), 89286),
        ):
            actual, work = sweep(base, iter(forks), mode, reuse_frames=True)
            self.assertEqual(actual, expected)
            self.assertEqual(work, counts)
            self.assertEqual(work.arithmetic(), operations)
            if mode in ("shared", "rolling", "compact"):
                pairs = {id(r) for trace in actual for r in trace}
                self.assertEqual(len(pairs), 53 if mode == "compact" else 507)
        actual, work = sweep(base, iter(forks), "scaled", reuse_frames=True)
        self.assertEqual(actual, expected)
        self.assertEqual((work.frames, work.visits, work.stored_keys), (507, 20280, 53))
        with self.assertRaises(ValueError):
            work.arithmetic()

    def test_frame_proof_scope_and_raw_types(self):
        a, b = map(crossing, range(2))
        for edit in (dict(support=(8, 1, 0)), dict(support=(7, 2, 0)),
                     dict(support=(7, 1, 1)), dict(origin=Z), dict(basis=(Y, Z, X)),
                     dict(cut=True)):
            forks = [(1, (b._replace(**edit),))]
            rows, work = sweep((a, b), forks, "shared", reuse_frames=True)
            self.assertEqual(rows, sweep((a, b), forks, "cold")[0])
            self.assertEqual((work.probes, work.hits), (1, 0))
        # A different valid normal on the first crossing needs its own check.
        rows, work = sweep((a,), [(0, (a._replace(normal=X),))], "shared", reuse_frames=True)
        self.assertEqual((work.probes, work.hits), (1, 0))
        self.assertNotEqual(rows[0][0][0].height, rows[1][0][0].height)
        for edit in (dict(tick=False), dict(origin=(False, 0, 0)), dict(support=(7, True, 0)),
                     dict(normal=(0, 1.0, 0)), dict(basis=((True, 0, 0), Y, Z))):
            self.assertEqual(a._replace(**edit), a)  # Ordinary equality is unsafe.
            with self.assertRaises(ValueError):
                sweep((a,), [(0, (a._replace(**edit),))], "shared", reuse_frames=True)

    def test_stream_cannot_rewrite_an_already_checked_frame_or_mass(self):
        for mode in ("rolling", "compact", "scaled"):
            component = F(1)
            sample = crossing(0)._replace(basis=((component, 0, 0), Y, Z))

            def damage():
                yield 0, (sample,)
                component._numerator = 2
                yield 0, (sample,)

            with self.assertRaisesRegex(ValueError, "invalid frame"):
                sweep((sample,), damage(), mode, reuse_frames=True)

            mass = F(19)
            base = tuple(crossing(t)._replace(load=((19, mass, X),)) for t in range(3))

            def replace_mass():
                mass._numerator = 20
                yield 2, (base[2],)

            rows, _ = sweep(base, replace_mass(), mode, reuse_frames=True)
            self.assertEqual(rows[0][2][1].mass, 76)
            self.assertEqual(rows[1][2][1].mass, 77)
            self.assertEqual([r.momentum for r in rows[1][2]], [(), ()])

    def test_noncanonical_rational_evidence(self):
        a = crossing(0)
        for n, d in ((1, 0), (1, -1), (2, 2), (True, 1), (1.0, 1)):
            x = F(1)
            x._numerator, x._denominator = n, d
            for changed in (a._replace(basis=((x, 0, 0), Y, Z)),
                            a._replace(load=((19, x, Y),)), a._replace(load=((19, 19, (x, 0, 0)),))):
                for mode in ("cold", "shared", "rolling", "compact", "scaled"):
                    with self.assertRaises(ValueError):
                        sweep((a,), [(0, (changed,))], mode, reuse_frames=True)

    def test_baseline_visited_once_and_bound_before_next_sample(self):
        for mode in ("rolling", "compact", "scaled"):
            def baseline():
                mass = F(19)
                for i in range(3):
                    yield crossing(i)._replace(load=((19, mass, X),))
                    mass._numerator += 1

            rows, _ = sweep(baseline(), ((2, (crossing(2),)),), mode, reuse_frames=True)
            self.assertEqual([r.mass for _, r in rows[0]], [76, 77, 78])
            self.assertEqual([r.mass for _, r in rows[1]], [76, 77, 76])
            self.assertFalse(any(r.momentum for trace in rows for pair in trace for r in pair))
            with self.assertRaisesRegex(ValueError, "incomplete schedule"):
                sweep(iter(()), (), mode)

            def invalid():
                yield crossing(0)
                yield crossing(2)
                self.fail("baseline continued after missing tick")

            with self.assertRaisesRegex(ValueError, "invalid crossing"):
                sweep(invalid(), (), mode)

    def test_local_motion_and_seeded_transfer(self):
        base = tuple(map(crossing, range(6)))
        rows, _ = sweep(base, [], "shared")
        body, loaded = rows[0][2]
        self.assertEqual(body, Reading(57, (0, F(4, 5), 0), F(4, 5), (0, -342, 0), (0, 0, 0)))
        self.assertEqual(loaded, Reading(76, (0, F(11, 10), 0), F(11, 10), (0, -342, 0), (0, 0, 0)))
        self.assertEqual(rows[0][3][1].change, (0, 342, 0))
        for edit in (dict(cut=True), dict(support=(8, 1, 0)), dict(support=(7, 2, 0)),
                     dict(support=(7, 1, 1)), dict(load=()), dict(load=((20, 19, X),)),
                     dict(load=((19, 18, Z), (20, 1, Y))),
                     dict(body=((0, 2, X), (1, 4, Y)) + base[2].body[2:])):
            tail = tuple(s._replace(**edit) for s in base[2:])
            if "cut" in edit:
                tail = (tail[0],) + base[3:]
            forks = [(2, tail)]
            actual, _ = sweep(base, forks, "shared")
            self.assertEqual(actual, sweep(base, forks, "cold")[0])
            self.assertEqual(actual, sweep(base, forks, "compact", reuse_frames=True)[0])
            self.assertEqual(actual, read_sweep(6, (2,), iter(base), iter(((0, 2, iter(tail)),)),
                                                reuse_frames=True)[0])
            for channel in zip(*actual[1]):
                self.assertEqual((channel[2].momentum, channel[2].change, channel[3].change), ((), (), ()))
                self.assertTrue(channel[3].momentum and channel[4].change)

    def test_no_rounded_world_or_support_reuse(self):
        s = crossing(0)
        offset = 2**56
        tiny = F(1, 2**24)
        points = tuple((k, m, (0, offset+tiny, 0)) for k, m, _ in s.body)
        a = s._replace(origin=(0, offset, 0), body=points)
        b = a._replace(tick=1, origin=(0, offset+tiny, 0))
        c = b._replace(tick=2, basis=(Y, Z, X))
        rows = sweep((a, b, c), [], "shared")[0][0]
        self.assertEqual(rows, exhaustive((a, b, c), Work()))
        self.assertEqual(rows, sweep((a, b, c), (), "compact")[0][0])
        self.assertEqual(rows, sweep((a, b, c), (), "scaled")[0][0])
        self.assertEqual(rows[0][0].height, tiny)
        self.assertEqual(rows[1][0].momentum, (0, -60*57*tiny, 0))
        self.assertNotEqual(rows[1][1].center, rows[2][1].center)

    def test_scaled_loop_cut_mixed_denominators_and_mass_forms(self):
        # The same local sample after a cut starts fresh derivative history.
        # Equal integer and rational masses must compare exactly across paths.
        source = crossing(1)
        normal = (F(3, 5), F(4, 5), 0)
        base = []
        for i in range(9):
            phase = i % 3
            body = tuple((k, F(m) if i % 2 else m,
                          (x+F(phase, k+3), y-F(phase, k+7), z+F(phase, k+13)))
                         for k, m, (x, y, z) in source.body)
            base.append(source._replace(tick=i, cut=i in (3, 6), body=body, normal=normal,
                                        basis=BASES[phase], origin=(F(phase, 17), 0, 0)))
        tail = tuple(s._replace(load=((19, F(13, 7), X),)) for s in base[1:])
        expected = sweep(base, ((1, tail),), "cold")[0]
        rows, _ = sweep(base, ((1, tail),), "scaled", reuse_frames=True)
        self.assertEqual(rows, expected)
        for channel in zip(*rows[0]):
            for i in (3, 6):
                self.assertEqual((channel[i].momentum, channel[i].change), ((), ()))
                self.assertTrue(channel[i+1].momentum)
                self.assertFalse(channel[i+1].change)
                self.assertTrue(channel[i+2].change)

    def test_no_prefix_and_every_mass_changed(self):
        def trace(side):
            return tuple(crossing(t, (side, 0))._replace(
                support=(7, 1, 1+side), load=((19, F(t+1, 3), Y),)) for t in range(12))

        base, forks = trace(1), [(0, trace(-1))]
        expected, cold = sweep(base, forks, "cold")
        actual, fast = sweep(base, forks, "shared", reuse_frames=True)
        self.assertEqual(actual, expected)
        compact, cost = sweep(base, forks, "compact", reuse_frames=True)
        self.assertEqual(compact, expected)
        self.assertEqual((cost.stationary, cost.report_probes, cost.report_hits), (0, 24, 0))
        self.assertEqual(cold, Work(24, 936, 936, 48, 0, 0))
        self.assertEqual(fast, Work(24, 480, 480, 48, 0, 0, 12, 0))
        self.assertEqual((cold.arithmetic(), fast.arithmetic()), (8496, 5304))

    def test_pool_overflow_and_exact_equality(self):
        a = crossing(0)
        # Distinct centers whose rational hashes collide. Keep the first key
        # usable after capacity and preserve uncached duplicates as well.
        shifts = [sys.hash_info.modulus, *range(1, REPORT_LIMIT + 2), 0, REPORT_LIMIT + 1]
        forks = [(0, (a._replace(origin=(x, 0, 0)),)) for x in shifts]
        rows, work = sweep((a,), iter(forks), "compact")
        self.assertEqual(rows, sweep((a,), forks, "cold")[0])
        self.assertEqual((work.stored_keys, work.report_hits), (REPORT_LIMIT, 1))
        self.assertEqual(hash(rows[0][0]), hash(rows[1][0]))
        self.assertNotEqual(rows[0], rows[1])
        self.assertIs(rows[0][0], rows[-2][0])
        self.assertEqual(rows[-3], rows[-1])

    def test_stationary_body_and_moving_load(self):
        base = tuple(map(crossing, range(9)))
        change = base[6]._replace(load=((19, 19, X),))
        forks = [(6, (change, *base[7:])), (6, (base[6]._replace(cut=True), *base[7:]))]
        rows, work = sweep(base, forks, "compact", reuse_frames=True)
        self.assertEqual(rows, sweep(base, forks, "cold")[0])
        self.assertTrue(work.stationary)
        self.assertIs(rows[1][6][0], rows[1][5][0])
        self.assertNotEqual(rows[1][6][1], rows[1][5][1])
        self.assertFalse(rows[2][6][0].momentum)

    def test_validate_before_reading_another_tail(self):
        a, b = map(crossing, range(2))

        def tails():
            yield 1, (b,)
            yield 1, (b._replace(body=b.body[:-1]),)
            self.fail("read beyond the failed crossing")

        for mode in ("rolling", "compact", "scaled"):
            with self.assertRaisesRegex(ValueError, "incomplete body"):
                sweep((a, b), tails(), mode, reuse_frames=True)

    def test_fork_must_be_an_immutable_pair_before_unpacking(self):
        a, b = map(crossing, range(2))
        for mode in ("cold", "hoisted", "fused", "shared", "rolling", "compact", "scaled"):
            for fork in ({1: None, (b,): None}, [1, (b,)], iter((1, (b,))),
                         None, (1,), (1, (b,), 0)):
                with self.subTest(mode=mode, shape=type(fork).__name__):
                    with self.assertRaisesRegex(ValueError, "invalid fork"):
                        sweep((a, b), iter([(1, (b,)), fork]), mode, reuse_frames=True)

    def test_bad_evidence_even_at_an_identical_fork(self):
        a, b = map(crossing, range(2))
        for mode in ("cold", "shared", "rolling", "compact", "scaled"):
            with self.assertRaises(ValueError):
                sweep((a, b), [(1, ())], mode)
        for i, tail in ((True, (b,)), (1, [b])):
            with self.assertRaises(ValueError):
                sweep((a, b), [(i, tail)], "shared", reuse_frames=True)
        for edit in (dict(body=list(b.body)), dict(load=([19, 19, Y],)), dict(tick=2), dict(tick=0), dict(normal=X), dict(normal=(1, 1, 0)),
                     dict(basis=(X, Y, X)), dict(basis=(Y, X, Z)), dict(body=b.body[:-1]),
                     dict(load=b.load*2), dict(load=((0, 1, Y),)),
                     *(dict(load=((19, m, X),)) for m in (0, -1, True, 19.0, float("nan"))),
                     dict(origin=(1, 2, float("inf")))):
            for mode in ("cold", "shared", "rolling", "compact", "scaled"):
                with self.assertRaises(ValueError):
                    sweep((a, b), iter([(1, (b,)), (1, (b._replace(**edit),))]), mode,
                          reuse_frames=mode != "cold")


if __name__ == "__main__":
    if sys.argv[1:] == ["--benchmark-tail"]:
        benchmark_tail()
    elif sys.argv[1:] == ["--benchmark-baseline"]:
        benchmark_baseline()
    elif sys.argv[1:] in (["--benchmark"], ["--benchmark", "--scaled"]):
        benchmark(scaled="--scaled" in sys.argv)
    else:
        unittest.main()
