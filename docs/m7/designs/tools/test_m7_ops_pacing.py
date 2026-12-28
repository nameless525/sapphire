"""D40 region pacing against the original independent Python response and receiver.

Run directly with -ISB. Use --bench for the matched Python pressure rerun and
the native writer ablations. No test asserts a timing or an engine deadline.
"""
from fractions import Fraction
from pathlib import Path
import platform
import shutil
from statistics import median
from struct import Struct
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest
from unittest.mock import patch

if __package__:
    from . import test_m7_coop_pressure as pressure
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    import test_m7_coop_pressure as pressure

TOOLS = Path(__file__).resolve().parent
SOURCE = TOOLS / "ops_pacing" / "main.rs"
NET = pressure.join.net
TRACE = Struct("<BHHI")  # local dump records only
CAP = {"wide416": 416, "stage256": 256, "stage360": 360,
       "lend360": 360, "lend416": 416, "one416": 416}
FRAME = pressure.FRAMING
BODY = 65_536
REGION = BODY + pressure.FRAME.size
GRANT = 512


def build(directory, tests):
    rustc = shutil.which("rustc") or str(Path.home() / ".cargo" / "bin" / "rustc")
    flags = [rustc, "--edition=2021", "-O", "-C", "overflow-checks=yes",
             "-C", "llvm-args=-fp-contract=off", "-D", "warnings"]
    if platform.machine().lower() in ("amd64", "x86_64"):
        flags.extend(["-C", "target-feature=-fma"])
    library = directory / "libops_core.rlib"
    # Import the actual POD and library digest helper. Only the original
    # binary's private CLI becomes dead code when it is built as an rlib.
    subprocess.run([*flags, "--crate-type=rlib", "--crate-name", "ops_core",
                    "-A", "dead_code", TOOLS / "ops_studio_core_v2.rs", "-o", library],
                   check=True, timeout=120)
    flags.extend(["--extern", f"ops_core={library}", str(SOURCE)])
    exe = directory / "ops_pacing"
    subprocess.run([*flags, "-o", exe], check=True, timeout=120)
    if tests:
        subprocess.run([*flags, "--test", "-o", directory / "pacing_tests"], check=True, timeout=120)
    return exe


def div_up(n, d):
    return (n + d - 1) // d


def body_ranges(response):
    """Absolute body intervals in the independent, fully materialized response."""
    at = 0
    while at < len(response):
        _, size = pressure.FRAME.unpack_from(response, at)
        at += pressure.FRAME.size
        yield at, at + size
        at += size


def expected_piece(mode, cap, intervals, offset, remaining):
    """A flat interval oracle independent of the native mask and local cursor."""
    n = min(cap, remaining)
    if mode == "one416":
        if any(start <= offset and offset + n <= end for start, end in intervals):
            return n, n
    elif mode.startswith("lend"):
        for start, end in intervals:
            overlap = min(end, offset + n) - max(start, offset)
            if overlap >= max(1, cap - 360):
                return n, overlap
    return min(416 if mode == "wide416" else 360, n), 0


def bounds(misses, cap, calls=None):
    """One shared 8 decimal Mbit/s queue, one microsecond per byte.

    The second figure charges separate streams for each core, root, manifest,
    request and response. The illustrative frame cost recurs at every write.
    No live traffic, retries, congestion or activation delays are included.
    """
    regions = misses * REGION
    if calls is None:
        calls = 3 * div_up(regions, cap)
    region_cost = 3 * regions + FRAME * calls
    extras = (408 * 1024, 32, 4 + 32 * 40, 33 if misses == 32 else 37)
    other_cost = sum(n + FRAME * div_up(n, cap) for n in extras)
    return region_cost, region_cost + 3 * other_cost


def repair_cost(repairs, residual):
    """Three committed nonpreemptible residuals in the existing legacy trace."""
    tick = Fraction(1_000_000, 60)
    fec_late = ack_late = 0
    minimum = 17 * tick
    for window, repair in repairs:
        sent = (3 + 4 * window) * tick
        solved = sent + (10_000, 33_000)[repair] + 60_000 + 3 * 3000 + 2 * residual
        ack = solved + 60_000 + 3000 + residual
        fec_late += solved >= 14 * tick
        ack_late += ack >= 17 * tick
        minimum = min(minimum, 17 * tick - ack)
    return fec_late, ack_late, minimum


def native_samples(exe):
    lines = subprocess.check_output([exe, "--bench"], text=True, timeout=60).splitlines()
    tag, *sizes = lines[0].split()
    if tag != "sizes":
        raise AssertionError("missing native layout")
    results = {}
    for line in lines[1:]:
        tag, turn, stale, mode, *rest = line.split()
        key = int(stale), mode, int(turn)
        if tag != "run" or key in results:
            raise AssertionError("unexpected sample")
        results[key] = tuple(map(int, rest))
    return tuple(map(int, sizes)), results


class OpsPacing(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        root = TemporaryDirectory(prefix="m7_ops_pacing_")
        cls.addClassCleanup(root.cleanup)
        cls.exe = build(Path(root.name), tests=True)

    def test_native_ownership_authorization_partial_completion_and_retries(self):
        result = subprocess.check_output([self.exe.with_name("pacing_tests"), "--test-threads=1"],
                                         timeout=60, text=True)
        self.assertIn("test result: ok. 5 passed; 0 failed; 0 ignored", result)

    def test_existing_pressure_controls_at_each_contiguous_budget(self):
        for width in (256, 360, 416):
            with self.subTest(width=width), patch.object(pressure, "CHUNK", width):
                # Run individual cases. A nested suite on CPython 3.9 can
                # drain the enclosing class's temporary-directory cleanups.
                cases = unittest.TestLoader().getTestCaseNames(pressure.Pressure)
                result = unittest.TestResult()
                for name in cases:
                    pressure.Pressure(name).run(result)
                self.assertEqual(result.errors + result.failures + result.skipped, [])
                self.assertGreaterEqual(result.testsRun, 4)

    def capture(self, sizes, misses, modes=CAP, grant=GRANT):
        data = tuple(bytes((i * 83 + j * 17 + (j >> 8)) & 255 for j in range(n))
                     for i, n in enumerate(sizes))
        pin, rows = pressure.setup(data)
        plans = tuple(pressure.requests(pin, rows, misses))
        expected = tuple(pin.respond(pin.manifest, req) for req, _ in plans)
        intervals = tuple(tuple(body_ranges(stream)) for stream in expected)
        masks = [int.from_bytes(req[33:], "little") for req, _ in plans]
        args = [",".join(map(str, sizes)), ",".join(map(str, masks)), str(grant)]
        stats = {}
        for mode in modes:
            trace = subprocess.check_output([self.exe, "--dump", mode, *args], timeout=60)
            cursor = count = turn = lent = 0
            outputs = [bytearray() for _ in range(3)]
            cap = min(CAP[mode], grant - FRAME)
            while cursor < len(trace):
                slot, n, direct, offset = TRACE.unpack_from(trace, cursor)
                cursor += TRACE.size
                active = [(turn + i) % 3 for i in range(3)]
                k = next(k for k in active if len(outputs[k]) < len(expected[k]))
                self.assertEqual((slot, offset), (k + 1, len(outputs[k])))
                want = expected_piece(mode, cap, intervals[k], offset, len(expected[k]) - offset)
                self.assertEqual((n, direct), want)
                self.assertTrue(0 < n <= cap and direct <= n)
                self.assertLessEqual(n - direct, 416 if mode == "wide416" else 360)
                if mode == "one416":
                    self.assertIn(direct, (0, n))
                elif not mode.startswith("lend"):
                    self.assertEqual(direct, 0)
                outputs[k].extend(trace[cursor:cursor + n])
                cursor += n
                turn = (k + 1) % 3
                count += 1
                lent += direct
            self.assertEqual(cursor, len(trace))
            for out, response, (_, hits) in zip(outputs, expected, plans):
                self.assertEqual(bytes(out), response)
                self.assertEqual(NET._assemble(pin.page, rows, hits, bytes(out)), pin.chunks)
                if out:
                    out[-1] ^= 1
                    self.assertRaises(ValueError, NET._assemble, pin.page, rows, hits, bytes(out))
            stats[mode] = count, lent
        return stats

    def test_native_trace_matches_full_sender_and_original_receiver(self):
        for stale in (0, 2, 32):
            stats = self.capture([BODY] * 32, (stale,) * 3)
            for mode, cap in CAP.items():
                expected = 15_141 if mode == "one416" and stale == 32 else 3 * div_up(stale * REGION, cap)
                self.assertEqual(stats[mode][0], expected)
        self.assertEqual(stats["lend416"], (15_126, 6_276_072))
        self.assertEqual(stats["one416"], (15_141, 6_253_344))
        self.assertEqual(stats["stage360"], (17_481, 0))
        self.assertEqual(stats["stage256"], (24_579, 0))

    def test_vectored_file_writes_preserve_all_three_independent_streams(self):
        pin, rows = pressure.setup(pressure.join.fixture(BODY)[0])
        plans = tuple(pressure.requests(pin, rows, (32, 2, 0)))
        for mode in ("wide416", "stage360", "lend416", "one416"):
            with TemporaryDirectory(prefix="m7_pacing_sink_") as root:
                line = subprocess.check_output([self.exe, "--files", mode, root], timeout=60, text=True)
                calls, partial, total = map(int, line.split())
                self.assertEqual(total, 34 * REGION)
                target = sum(div_up(n * REGION, CAP[mode]) for n in (32, 2))
                ceiling = sum(div_up(n * REGION, 360) for n in (32, 2)) if mode == "one416" else target
                self.assertTrue(target <= calls <= ceiling + partial)
                for i, (request, hits) in enumerate(plans, 1):
                    out = (Path(root) / f"peer-{i}").read_bytes()
                    self.assertEqual(out, pin.respond(pin.manifest, request))
                    self.assertEqual(NET._assemble(pin.page, rows, hits, out), pin.chunks)

    def test_split_headers_asymmetric_pages_and_fragmented_grants(self):
        for mode, cap in CAP.items():
            # Each of the first seven boundaries cuts a header at a
            # different byte, including inside both u32 fields.
            self.capture([cap - 9] * 7 + [cap * 2], (8, 1, 7), [mode])
        sizes = [0, 1, 7, 8, 55, 56, 57, 359, 360, 361, 415, 416, 417, 4096]
        for grant in (97, 103, 352, 456, 457, 512):
            self.capture(sizes, (0, 2, 14), grant=grant)
        # 32 headers and 32 five-byte bodies exactly fill 416 B, but no
        # single body supplies the 56 B needed to complete the wider loan.
        tiny = self.capture([5] * 32, (32, 32, 32))
        self.assertEqual(tiny["wide416"], (3, 0))
        self.assertEqual(tiny["lend416"], (6, 0))
        self.assertEqual(tiny["one416"], (6, 0))

    def test_storage_and_dispatch_accounting(self):
        sizes, records = native_samples(self.exe)
        self.assertEqual(sizes, (472, 416, 760, 704, 704, 80, 72, 48, 24))
        self.assertEqual(len(records), 3 * len(CAP) * 24)
        for stale in (0, 2, 32):
            for mode, cap in CAP.items():
                for turn in range(24):
                    n, sent, lent, staged, largest, parts, split, _ = records[stale, mode, turn]
                    expected = 15_141 if mode == "one416" and stale == 32 else 3 * div_up(stale * REGION, cap)
                    self.assertEqual((n, sent), (expected, 3 * stale * REGION))
                    self.assertLessEqual(staged, 416 if mode == "wide416" else 360)
                    self.assertEqual(largest, cap if stale else 0)
                    self.assertTrue(lent <= sent and (not lent or mode.startswith(("lend", "one"))))
                    self.assertTrue(n <= parts <= 3 * n)
                    if stale:
                        self.assertEqual(split, largest + (2 if mode.startswith("lend") else 1) * FRAME)
                    self.assertEqual(sent + FRAME * n, bounds(stale, cap, expected)[0])

    def test_live_priority_residual_and_saturated_link_cost(self):
        for rate in (2, 5):
            repairs = tuple(pressure.wire.repair_opportunities(rate).values())
            for residual in (352, 456, 512, 552, 555):
                fec, ack, slack = repair_cost(repairs, residual)
                self.assertEqual((fec, ack), (0, 0))
                if rate == 5:
                    self.assertEqual(slack, Fraction(5000, 3) - 3 * residual)
            for residual in (556, 608, 704, 456 * 2, 456 * 3, 512 * 3):
                self.assertEqual(repair_cost(repairs, residual)[:2], (0, 3 if rate == 5 else 0))
        self.assertEqual(bounds(32, 416)[0], 7_744_320)
        self.assertEqual(bounds(32, 360)[0], 7_970_400)


def python_pressure():
    """Rerun the original CPU and traced memory controls at both widths."""
    pin, rows = pressure.setup(pressure.join.fixture(BODY)[0])

    class Whole(pressure.Sender):
        def _piece(self, k, cursor):
            data = self.outputs[k]
            end = min(cursor.offset + pressure.CHUNK, len(data))
            return (memoryview(data)[cursor.offset:end],
                    len(self.pin.chunks) if end == len(data) else 0, 0)

    for cap in (416, 360, 256):
        with patch.object(pressure, "CHUNK", cap):
            for stale in (0, 2, 32):
                plans = tuple(pressure.requests(pin, rows, (stale,) * 3))
                expected = 3 * div_up(stale * REGION, cap)

                def trial(bounded):
                    sender = pressure.admitted(pin, plans, pressure.Sender if bounded else Whole)
                    if not bounded:
                        sender.outputs = tuple(pin.respond(pin.manifest, req) for req, _ in plans)
                    if pressure.drain(sender, lambda receipt, data: None) != expected:
                        raise AssertionError("dispatch count")

                tag = f"python {cap} {stale} {expected}"
                pressure.paired(trial, tag + " whole", tag + " cursor")


def benchmark():
    with TemporaryDirectory(prefix="m7_ops_pacing_") as root:
        exe = build(Path(root), tests=False)
        sizes, results = native_samples(exe)
        for mode in ("wide416", "stage360", "lend416", "one416"):
            with TemporaryDirectory(prefix="m7_pacing_sink_") as sink:
                counts = subprocess.check_output([exe, "--files", mode, sink], timeout=60, text=True)
                print("files", mode, counts.strip())
    print("native sizes wide/pacer/senders wide-stage-lend/pin/ticket/slices/Vec", *sizes)
    print("native stale mode calls bytes lent max-staged max-sent parts max-split median-us ratio-to-wide region-us with-core-us")
    for stale in (0, 2, 32):
        for mode, cap in CAP.items():
            runs = [results[stale, mode, i] for i in range(24)]
            ratio = median(row[-1] / max(1, results[stale, "wide416", i][-1]) for i, row in enumerate(runs))
            print("native", stale, mode, *runs[0][:-1], median(r[-1] for r in runs) / 1000,
                  round(ratio, 3), *bounds(stale, cap, runs[0][0]))
    for rate in (2, 5):
        repairs = tuple(pressure.wire.repair_opportunities(rate).values())
        for residual in (352, 456, 512, 552, 555, 556, 608, 704, 912, 1368, 1536):
            print("repair", rate, len(repairs), residual, *repair_cost(repairs, residual))
    python_pressure()


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        benchmark()
    else:
        unittest.main()
