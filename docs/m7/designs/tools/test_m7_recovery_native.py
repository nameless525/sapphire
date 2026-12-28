"""Differential checks for experiments/recovery.rs. Supply an explicitly built binary."""
from fractions import Fraction as F
from itertools import zip_longest
import os
from pathlib import Path
import subprocess
import sys
import unittest

if __package__:
    from . import m7_recovery as model
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import m7_recovery as model


def schedules():
    state = model.State
    yield "fixture", 1, model.STEPS, 10, state(), None
    yield "through_expiry", 1, model.STEPS+(1,), 10, state(), None
    yield "long", 1, (1,)*64+(2,), 64, state(), None
    yield "fractional", 4, (F(1, 4),)*32+(2,), 32, state(), None
    yield "all_hit", 32, (F(1, 32),)*64, 64, state(3), None
    tracks = tuple(tuple((a//3+2*i) % 9 for i in range(8)) for a in model.AXES)
    yield ("paused", 2, (None, 0, F(0), F(1, 2), None, 2, F(1, 2), 2), 8,
           state(F(5, 2), expires=F(5, 2)), tracks)
    yield "depleted", 1, (2, None, 0, 2, 2), 5, state(credit=0), None
    yield "queued", 1, (None,)*8, 8, state(), None
    yield "sparse", 1, (1,)*65, 1, state(), None
    for name, offset in (("before", -1), ("tie", 0), ("after", 1)):
        yield name, 10**30, (None, 0, 2, 1, 2), 5, state(1+F(offset, 10**30)), None


def units(t, scale):
    scaled = t*scale
    if scaled.denominator != 1:
        raise ValueError("inexact clock")
    return scaled.numerator


def expected():
    for name, scale, steps, count, root, tracks in schedules():
        for (press, axis), row in model.capture(steps, root, tracks, count).items():
            for k, s in enumerate(row):
                fields = [name, press, axis, k, units(s.phase, scale), s.credit,
                          int(s.queued), units(s.expires, scale)]
                if s.accepted:
                    index, local, heading = s.accepted
                    fields.extend((index, units(local, scale), heading))
                yield (" ".join(map(str, fields))+"\n").encode("ascii")


def overlap_expected():
    """Independent all-hit oracle in 1/32-tick units. Rotate both streams in order."""
    headings = tuple(range(9))
    for press in range(64):
        for axis in range(9):
            # Both readers accept immediately. Each stamp survives to the end.
            for name, heading in (("retiring", headings[axis]), ("live", headings[(axis+1) % 9])):
                stamp = f"0 0 -32 {press} {96+press} {heading}"
                for k in range(65):
                    tail = "1 0 -32" if k <= press else stamp
                    yield f"{name} {press} {axis} {k} {96+k} {tail}\n".encode("ascii")
        headings = headings[2:] + headings[:2]


def compare(lines, reference):
    count = 0
    for count, (actual, wanted) in enumerate(zip_longest(lines, reference), 1):
        if actual != wanted:
            raise ValueError(f"state {count} expected {wanted!r}, got {actual!r}")
    return count


class NativeEvidence(unittest.TestCase):
    def test_timing_rows_bind_both_producer_flags_and_the_actual_samples(self):
        lines = []
        for n, credit in SWEEPS:
            key = f"positions={n} credit={credit}"
            lines.extend((f"roll=false {key} samples_ns={[9, 2, 1, 4, 5, 3, 7, 8, 6]}",
                          f"restamp=false {key} median_ns=5"))
        self.assertEqual(len(sweep_samples("cached", lines)), 3)
        for other in ("previous", "rolling"):
            with self.assertRaises(ValueError):
                sweep_samples(other, lines)
        for bad in (lines[:-1], lines + lines[:2], lines[2:] + lines[:2],
                    [lines[0].replace("64", "65"), *lines[1:]],
                    [lines[0].replace("true", "false"), *lines[1:]],
                    [*lines[:-1], lines[-1].replace("median_ns=5", "median_ns=6")]):
            with self.assertRaises(ValueError):
                sweep_samples("cached", bad)
        for replacement in ("true,", "9.0,", "0,", "-9,", "", "9, 9,"):
            with self.subTest(replacement=replacement), self.assertRaises(ValueError):
                sweep_samples("cached", [lines[0].replace("9,", replacement), *lines[1:]])

    def test_exact_integer_clock(self):
        self.assertEqual(units(F(3, 2), 2), 3)
        self.assertEqual(units(F(1, 10**30), 10**30), 1)
        with self.assertRaises(ValueError):
            units(F(1, 3), 2)

    def test_truncation_order_fields_and_extra_output(self):
        a, b = b"fixture 0 0 0 0 1 0 -1\n", b"fixture 0 0 1 1 1 0 2\n"
        lines = expected()
        self.assertEqual([next(lines), next(lines)], [a, b])
        self.assertEqual(compare((a, b), (a, b)), 2)
        for bad in ((a,), (a, b[:-1]), (b, a), (a, b, b), (a, b.replace(b" 2", b" 3"))):
            with self.assertRaises(ValueError):
                compare(bad, (a, b))

    def test_changed_heading_and_deadline_tie(self):
        cases = {name: (steps, root, tracks, count)
                 for name, _, steps, count, root, tracks in schedules()}
        for name in ("paused", "before", "tie", "after", "sparse", "depleted", "queued"):
            args = cases[name]
            book = model.capture(*args)
            self.assertEqual(list(book.items()), list(model.run("cold", *args)[0].items()))
        self.assertEqual(model.capture(*cases["paused"])[0, 8][-1].accepted, (5, 3, 3))
        for name in ("before", "tie", "after"):
            self.assertEqual(bool(model.capture(*cases[name])[0, 0][-1].accepted), name == "after")

    def test_each_reader_requires_its_own_stamp(self):
        lines = overlap_expected()
        retiring = [next(lines) for _ in range(65)]
        live = [next(lines) for _ in range(65)]
        self.assertEqual(retiring[1], b"retiring 0 0 1 97 0 0 -32 0 96 0\n")
        self.assertEqual(live[1], b"live 0 0 1 97 0 0 -32 0 96 1\n")
        duplicate = [line.replace(b"retiring", b"live") for line in retiring]
        damaged = live[:-1] + [live[-1][:-2] + b"7\n"]
        for bad in (retiring + duplicate, retiring + damaged, live + retiring):
            with self.assertRaises(ValueError):
                compare(bad, retiring + live)

    def test_resume_at_equal_phases_preserves_queue_and_dispatch(self):
        _, _, steps, count, root, tracks = next(s for s in schedules() if s[0] == "paused")
        row = model.capture(steps, root, tracks, count)[0, 8]
        # Holding, dispatch on integer zero, then a fractional zero share a phase.
        self.assertEqual(row[1], model.State(F(5, 2), queued=True, expires=F(5, 2)))
        self.assertEqual(row[2], model.State(F(5, 2), expires=F(9, 2)))
        self.assertEqual(row[3], row[2])
        for boundary in (1, 2, 3):
            state = row[boundary]
            for i in range(boundary, len(steps)):
                state = model.advance(state, i, steps[i], False, tracks[8][i])
                self.assertEqual(state, row[i+1])
            self.assertEqual(state.accepted, (5, 3, 3))


def check_evidence(binary, flag, reference, required):
    with subprocess.Popen([binary, flag], stdout=subprocess.PIPE) as child:
        count = compare(child.stdout, reference)
        if child.wait() or count != required:
            raise ValueError(f"incomplete native {flag}")
    return count


def check(binary):
    for flags in ([], ["--dense"]):
        report = subprocess.check_output([sys.executable, "-ISB", model.__file__, *flags])
        if subprocess.check_output([binary, *flags]) != report:
            raise ValueError("native report differs")
    if subprocess.check_output([binary, "--overlap"]) != b"readers=2 observations=74880\n":
        raise ValueError("incomplete overlap")
    count = check_evidence(binary, "--evidence", expected(), 90288)
    overlap = check_evidence(binary, "--overlap-evidence", overlap_expected(), 74880)
    print(f"Native AK16 matched 2 reports, {count} ordered states and {overlap} overlapping observations.")


def benchmark(binary):
    from statistics import median
    if sys.platform != "darwin":
        raise RuntimeError("this child RSS measurement uses Darwin byte units")
    oracle = [sys.executable, "-ISB", model.__file__]
    jobs = {"python_dense": oracle+["--dense"], "native_dense": [binary, "--dense"],
            "python_fixture": oracle, "native_fixture": [binary],
            "overlap": [binary, "--overlap"], "evidence": [binary, "--evidence"],
            "overlap_evidence": [binary, "--overlap-evidence"]}
    readings = {name: [] for name in jobs}
    order = list(jobs)
    for iteration in range(8):
        for name in order:
            args = jobs[name]
            redirect = (os.POSIX_SPAWN_OPEN, 1, os.devnull, os.O_WRONLY, 0)
            pid = os.posix_spawn(args[0], args, os.environ, file_actions=[redirect])
            _, status, usage = os.wait4(pid, 0)
            if status:
                raise RuntimeError(f"{name} failed")
            if iteration:
                readings[name].append((usage.ru_maxrss, 1000*(usage.ru_utime+usage.ru_stime)))
        order.append(order.pop(0))
    for name, trials in readings.items():
        peak, cpu = map(median, zip(*trials))
        print(name, "rss_bytes", peak, "cpu_ms", round(cpu, 3))


def row_child(binary, test, mode):
    import tempfile
    if sys.platform != "darwin":
        raise RuntimeError("this child RSS measurement uses Darwin byte units")
    env = dict(os.environ, AK16_BENCHMARK_ROWS=mode)
    # Single-threaded libtest prepends the case name to the first line.
    # Pin its normal parallel format while selecting exactly one test.
    args = [binary, "--exact", f"tests::{test}_dense", "--nocapture", "--test-threads=2"]
    with tempfile.TemporaryFile() as output:
        redirect = (os.POSIX_SPAWN_DUP2, output.fileno(), 1)
        pid = os.posix_spawn(binary, args, env, file_actions=[redirect])
        _, status, usage = os.wait4(pid, 0)
        output.seek(0)
        lines = output.read().decode().splitlines()
    if status:
        raise RuntimeError(f"{test} failed")
    return lines, usage.ru_maxrss, 1000*(usage.ru_utime+usage.ru_stime)


def benchmark_rows(binary):
    """Hot synchronous sweeps and separate whole-process peaks for each producer."""
    from statistics import median
    readings = {"cached": [], "restamped": []}
    for iteration in range(10):
        for name in (reversed(readings) if iteration % 2 else readings):
            producer = "previous" if name == "restamped" else "cached"
            samples, peak, cpu = sweep_child(binary, producer)
            if iteration:
                readings[name].append((*map(median, samples), peak, cpu))
    for name, trials in readings.items():
        short, dense, depleted, peak, cpu = map(median, zip(*trials))
        print(name, "hit64_ns", short, "hit1024_ns", dense, "depleted1024_ns", depleted,
              "child_rss_bytes", peak, "child_cpu_ms", round(cpu, 3))


SWEEPS = ((64, "true"), (1024, "true"), (1024, "false"))


def sweep_samples(name, lines):
    """Both producer flags, dimensions, sample counts and medians must agree."""
    import json
    flags = {"cached": ("false", "false"), "previous": ("true", "false"), "rolling": ("true", "true")}
    stamp, roll = flags[name]
    pairs = [line for line in lines if line.startswith(("roll=", "restamp="))]
    if len(pairs) != 2 * len(SWEEPS):
        raise ValueError(f"{name} omitted or repeated a sweep")
    rows = []
    for i, (n, credit) in enumerate(SWEEPS):
        case = f"positions={n} credit={credit}"
        key, _, values = pairs[i * 2].partition(" samples_ns=")
        if key != f"roll={roll} {case}":
            raise ValueError(f"{name} sweep order or rolling flag changed")
        samples = json.loads(values)
        if not isinstance(samples, list) or len(samples) != 9 or any(type(ns) is not int or ns <= 0 for ns in samples):
            raise ValueError(f"{name} invalid timings")
        if pairs[i * 2 + 1] != f"restamp={stamp} {case} median_ns={sorted(samples)[4]}":
            raise ValueError(f"{name} median or heading policy changed")
        rows.append(samples)
    return rows


def sweep_child(binary, name):
    """Require raw samples and both producer flags even for the two-arm median report."""
    test = "cached" if name == "cached" else "restamped"
    mode = "rolling" if name == "rolling" else "previous"
    lines, peak, cpu = row_child(binary, test, mode)
    return sweep_samples(name, lines), peak, cpu


def benchmark_rolling(binary, *, include_cache=False):
    """With three arms, balance every ordering four times after one warm-up."""
    from itertools import permutations
    from statistics import median
    names = ("cached", "previous", "rolling") if include_cache else ("previous", "rolling")
    trials = {name: [] for name in names}
    orders = list(permutations(names))
    for iteration in range(25):
        for name in orders[iteration % len(orders)]:
            samples, peak, cpu = sweep_child(binary, name)
            if iteration:
                trials[name].append((*samples, peak, cpu))
    for name, data in trials.items():
        *batches, peaks, cpus = zip(*data)
        print(name, "child_rss_bytes", median(peaks), "max_rss_bytes", max(peaks),
              "child_cpu_ms", round(median(cpus), 3))
        for (n, credit), runs in zip(SWEEPS, batches):
            times = sorted(ns for batch in runs for ns in batch)
            # Nearest-rank p99 of the pooled per-batch measurements.
            print(name, "positions", n, "credit", credit, "samples", len(times),
                  "median_ns", median(times), "p99_ns", times[(99*len(times)-1)//100])


class ReadEvidence(unittest.TestCase):
    def test_whole_reader_process_peaks_match_independent_children(self):
        from hashlib import sha256
        from itertools import permutations
        from statistics import median
        import json

        here = Path(__file__).resolve().parent
        raw = (here / "recovery_peak_arm64.json").read_bytes()
        self.assertEqual(sha256(raw).hexdigest(),
                         "311cdd0fa31fd637023327f6919dec31eb5e5110cf06f98e6549a039ca9c7ff6")
        capture = json.loads(raw)
        sources = (here / "experiments" / "recovery.rs", here / "experiments" / "recovery_view.rs",
                   here / "m7_recovery_peak.py")
        self.assertEqual(capture["sha256"], {
            src.name: sha256(src.read_bytes()).hexdigest() for src in sources
        })
        self.assertEqual([capture[k] for k in (
            "version", "system", "machine", "positions", "rows", "warmups_per_job"
        )], [1, "Darwin", "arm64", 1024, 9216, 1])
        arms = ("rolling", "archive", "view", "phases")
        self.assertEqual(capture["orders"], list(map(list, permutations(arms))))
        checksums = {"hit": 1574330671090775351, "depleted": 10247165780793390086,
                     "uneven": 15953621744014182587}
        self.assertEqual(set(capture["cases"]), set(checksums))
        article = (here.parent / "m7-animation.md").read_text(encoding="utf-8")
        for case, expected in checksums.items():
            record = capture["cases"][case]
            self.assertEqual(record["checksum"], expected)
            readings = record["rss_bytes"]
            self.assertEqual(set(readings), set(arms))
            for sample in readings.values():
                self.assertEqual(len(sample), 24)
                self.assertTrue(all(type(n) is int and n > 0 for n in sample))
            peaks = [median(readings[key]) for key in arms]
            self.assertIn(" → ".join(f"{x:,.0f}" for x in peaks) + " B", article)
            a, b, c = (f"**{1 - peaks[-1]/base:.2%}**" for base in peaks[:-1])
            self.assertIn(f"Selected phases saved {a}, {b} and {c} against the first three readers", article)

    def test_whole_reader_samples_match_sources_payloads_and_summary(self):
        from hashlib import sha256
        from statistics import median
        import json
        import re

        here = Path(__file__).resolve().parent
        run = (here / "recovery_reads_arm64.txt").read_bytes()
        self.assertEqual(sha256(run).hexdigest(),
                         "f0b6f3785af433f581793fd21c175e9c862f2a4a7b5e481b7f188f494cf1b8ed")
        for name, expected in (
            ("recovery.rs", "2ea3a79ba52bf189643aaf10dd67e23ae6372296505c121335890869a347c178"),
            ("recovery_view.rs", "d2c62eed0968200dd111e51566e079f0f489a194327a4489e0e0d425139bc7d3"),
        ):
            self.assertEqual(sha256((here / "experiments" / name).read_bytes()).hexdigest(), expected)
        article = (here.parent / "m7-animation.md").read_text(encoding="utf-8")
        iterator = iter(run.decode("ascii").splitlines())
        cases = (
            ("64 hit (µs)", 64, "true", "false", 9177086842965779257),
            ("1,024 hit (ms)", 1024, "true", "false", 1574330671090775351),
            ("1,024 depleted (ms)", 1024, "false", "false", 10247165780793390086),
            ("1,024 uneven (ms)", 1024, "true", "true", 15953621744014182587),
        )
        columns = ("rolling", "archive", "view", "phases")
        values = {name: [[] for _ in columns] for name, *_ in cases}
        for number in range(1, 4):
            self.assertEqual(next(iterator), f"run {number}")
            for name, n, credit, uneven, digest in cases:
                self.assertEqual(next(iterator), f"positions={n} credit={credit} uneven={uneven} "
                                 f"observations={9*n*(n+1)} checksum={digest}")
                sizes = (96*(n+1), 16*(n+1) + 64*n, 16*(n+1), 2*(n+1) if uneven == "true" else 0)
                for label, size, series in zip(columns, sizes, values[name]):
                    line = next(iterator)
                    match = re.fullmatch(rf"{label} payload_bytes={size} median_ns=([0-9]+) samples_ns=(.+)", line)
                    self.assertIsNotNone(match, line)
                    samples = json.loads(match[2])
                    self.assertEqual(len(samples), 24)
                    self.assertTrue(all(type(x) is int and x > 0 for x in samples))
                    self.assertEqual(int(match[1]), int(median(samples)))
                    series.append(int(match[1]))
        self.assertIsNone(next(iterator, None))
        for name, n, *_ in cases:
            times = [median(column) for column in values[name]]
            cells = [name] + [f"{ns/(1000 if n == 64 else 1000000):.3f}" for ns in times]
            cells.extend(f"{1-times[-1]/base:.2%}" for base in (min(times[:2]), times[2]))
            self.assertIn("| " + " | ".join(cells) + " |", article.splitlines())


class SweepEvidence(unittest.TestCase):
    arms = ("cached", "previous", "rolling")
    tools = Path(__file__).resolve().parent

    @classmethod
    def setUpClass(cls):
        text = (cls.tools.parent / "m7-animation.md").read_text(encoding="utf-8")
        cls.report = text.partition("**Prebuilt native recovery.**")[2].partition("```")[0]

    def test_native_schedule_and_scratch_counts(self):
        traces, states = {}, {}
        for name, _, steps, count, _, _ in schedules():
            self.assertNotIn(name, traces)
            traces[name] = 9 * count
            states[name] = traces[name] * (len(steps) + 1)
        self.assertIn(f"{sum(states.values()):,} states", self.report)
        self.assertIn(f"{2 * states['all_hit']:,} overlap observations", self.report)
        # Only the ordinary five fixtures execute in --dense, in three modes.
        dense = ("fixture", "through_expiry", "long", "fractional", "all_hit")
        vectors = 3 * sum(traces[name] for name in dense)
        slots = 3 * sum(states[name] for name in dense)
        self.assertIn(f"{vectors:,} temporary row vectors covering {slots:,} state slots", self.report)

        n = 1024
        suffixes = sum(range(1, n + 1))
        self.assertIn(f"{9 * n * (n + 1):,} boundary observations", self.report)
        self.assertIn(f"{n + suffixes:,} advances and {8 * suffixes:,} projections", self.report)
        self.assertIn(f"{suffixes:,} prefix states", self.report)
        # Measured Rust 1.99 ARM64 layout. Excludes Vec headers and allocator overhead.
        row = 96 * (n + 1)
        self.assertIn(f"{2 * row:,} B at 96 B per state", self.report)
        self.assertIn(f"one {row:,} B row", self.report)

    def synthetic_run(self, runner, **kwargs):
        """Exercise a real benchmark driver without starting native processes."""
        from contextlib import redirect_stdout
        from io import StringIO
        from unittest.mock import patch

        launches = []

        def child(_binary, test, mode):
            arm = {("cached", "previous"): "cached", ("restamped", "previous"): "previous",
                   ("restamped", "rolling"): "rolling"}[test, mode]
            launches.append(arm)
            i = self.arms.index(arm)
            trial = launches.count(arm) - 1 or 999  # A conspicuous discarded warm-up.
            lines = []
            for j, (n, credit) in enumerate(SWEEPS):
                offset = 10000 * i + 1000 * j
                times = [offset + 1] * 4 + [offset + 10 * trial + k for k in range(1, 6)]
                key = f"positions={n} credit={credit}"
                lines.extend((f"roll={str(mode == 'rolling').lower()} {key} samples_ns={times}",
                              f"restamp={str(test == 'restamped').lower()} {key} median_ns={times[4]}"))
            return lines, 100 * trial + i, trial + i

        output = StringIO()
        with patch(__name__ + ".row_child", child), redirect_stdout(output):
            runner("unused", **kwargs)
        return launches, output.getvalue().splitlines()

    def test_paired_rows_require_samples_and_report_medians_of_medians(self):
        from unittest.mock import patch

        launches, rows = self.synthetic_run(benchmark_rows)
        self.assertEqual(launches, ["cached", "previous", "previous", "cached"] * 5)
        self.assertEqual(rows, [
            "cached hit64_ns 51 hit1024_ns 1051 depleted1024_ns 2051 child_rss_bytes 500 child_cpu_ms 5",
            "restamped hit64_ns 10051 hit1024_ns 11051 depleted1024_ns 12051 child_rss_bytes 501 child_cpu_ms 6",
        ])
        summaries = [f"restamp=false positions={n} credit={credit} median_ns=5" for n, credit in SWEEPS]
        with patch(__name__ + ".row_child", return_value=(summaries, 100, 1)), self.assertRaises(ValueError):
            benchmark_rows("unused")

    def test_balanced_launches_warmup_and_pooled_percentiles(self):
        from collections import Counter
        from itertools import permutations

        for arms in (self.arms[1:], self.arms):
            launches, rows = self.synthetic_run(benchmark_rolling, include_cache="cached" in arms)
            width = len(arms)
            self.assertEqual(len(launches), width * 25)
            self.assertEqual(tuple(launches[:width]), arms)
            orders = Counter(tuple(launches[i:i+width]) for i in range(width, len(launches), width))
            self.assertEqual(orders, {order: 4 if width == 3 else 12 for order in permutations(arms)})
            report = iter(rows)
            for arm in arms:
                i = self.arms.index(arm)
                self.assertEqual(next(report), f"{arm} child_rss_bytes {1250.0+i} max_rss_bytes {2400+i} "
                                 f"child_cpu_ms {12.5+i}")
                # After 96 low samples, ranks 108/109 are 32/33 and rank 214 is 243.
                # Taking the median of child medians instead would give 126.
                for j, (n, credit) in enumerate(SWEEPS):
                    offset = 10000 * i + 1000 * j
                    self.assertEqual(next(report), f"{arm} positions {n} credit {credit} samples 216 "
                                     f"median_ns {offset + 32.5} p99_ns {offset + 243}")
            self.assertIsNone(next(report, None))

    def test_three_retained_runs_match_the_published_table(self):
        from collections import defaultdict
        from decimal import Decimal, ROUND_HALF_UP
        from hashlib import sha256
        from statistics import median

        # Only run summaries survive. Bind the measured Rust source and even
        # those rows which do not contribute to the reported medians.
        source = (self.tools / "experiments/recovery.rs").read_bytes()
        # The full-read comparison appends one test-only module declaration.
        # Match every byte of the earlier producer measured here independently.
        addition = b"\n#[cfg(test)]\nmod recovery_view;\n"
        self.assertTrue(source.endswith(addition))
        self.assertEqual(sha256(source[:-len(addition)]).hexdigest(),
                         "42bf06821d51796822103ecb99513cbfdbd45df91d0240cabb7b37f742d5af30")
        data = (self.tools / "recovery_sweeps_arm64.txt").read_bytes()
        self.assertEqual(sha256(data).hexdigest(),
                         "1b3e7ee15c9cc05761f5d8650cbefccf728524da42c530bdaa1556cf93f3fd79")
        lines = iter(data.decode("ascii").splitlines())
        rss, cpu, hot, tail = (defaultdict(list) for _ in range(4))
        for run in range(1, 4):
            self.assertEqual(next(lines), f"run {run}")
            for arm in self.arms:
                fields = next(lines).split()
                self.assertEqual(fields[:2] + fields[3::2],
                                 [arm, "child_rss_bytes", "max_rss_bytes", "child_cpu_ms"])
                peak, maximum, elapsed = map(Decimal, fields[2::2])
                self.assertTrue(0 < peak <= maximum and elapsed > 0)
                rss[arm].append(peak)
                cpu[arm].append(elapsed)
                for n, credit in SWEEPS:
                    key, middle, label, p99 = next(lines).rsplit(" ", 3)
                    self.assertEqual(key, f"{arm} positions {n} credit {credit} samples 216 median_ns")
                    self.assertEqual(label, "p99_ns")
                    self.assertTrue(0 < Decimal(middle) <= int(p99))
                    hot[arm, n, credit].append(Decimal(middle))
                    tail[arm, n, credit].append(int(p99))
        self.assertIsNone(next(lines, None))

        def display(ns, n):
            value = Decimal(ns) / (1000 if n == 64 else 1_000_000)
            return str(value.quantize(Decimal("0.001"), rounding=ROUND_HALF_UP))

        labels = ("All hit, 64 positions (µs)", "All hit, 1,024 (ms)", "Depleted, 1,024 (ms)")
        for (n, credit), label in zip(SWEEPS, labels):
            cells = [label]
            for arm in self.arms:
                key = (arm, n, credit)
                cells.append(f"{display(median(hot[key]), n)} / {display(median(tail[key]), n)}")
            gain = 1 - median(hot["rolling", n, credit]) / median(hot["cached", n, credit])
            self.assertIn(" | ".join([*cells, f"{gain:.2%}"]), self.report)
        worst = max(tail["rolling", 1024, "false"])
        self.assertIn(f"{display(worst, 1024)} ms", self.report)
        old, new = median(cpu["cached"]), median(cpu["rolling"])
        self.assertIn(f"{old:.3f} to {new:.3f} ms ({1 - new / old:.2%})", self.report)
        old, new = median(rss["cached"]), median(rss["rolling"])
        self.assertIn(f"{1 - new / old:.2%}, from {old:,.0f} to {new:,.0f} B", self.report)


if __name__ == "__main__":
    if sys.argv[1:2] == ["--native"]:
        import argparse
        parser = argparse.ArgumentParser(allow_abbrev=False)
        parser.add_argument("--native", type=Path, required=True)
        parser.add_argument("--benchmark", action="store_true")
        args = parser.parse_args()
        path = str(args.native.resolve(strict=True))
        check(path)
        if args.benchmark:
            benchmark(path)
    elif len(sys.argv) == 3 and sys.argv[1] == "--benchmark-rows":
        benchmark_rows(str(Path(sys.argv[2]).resolve(strict=True)))
    elif len(sys.argv) == 3 and sys.argv[1] in ("--benchmark-rolling", "--benchmark-sweeps"):
        benchmark_rolling(str(Path(sys.argv[2]).resolve(strict=True)), include_cache=sys.argv[1] == "--benchmark-sweeps")
    else:
        unittest.main()
