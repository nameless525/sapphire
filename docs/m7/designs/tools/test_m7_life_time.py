"""D24 exact need schedules. Run without options for tests, --bench for timing."""
import hashlib
import json
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

if __package__:
    from .fp_gate import fused
    from .test_m7_campaign_arcs import Inn
    from .test_m7_governor import compare_crossings, nomination
    from .test_m7_market_routes import bookings, world
else:
    if sys.flags.isolated:
        sys.path.append(str(Path(__file__).resolve().parent))
    from fp_gate import fused
    from test_m7_campaign_arcs import Inn
    from test_m7_governor import compare_crossings, nomination
    from test_m7_market_routes import bookings, world


SRC = Path(__file__).resolve().parent / "life_time"
RUSTC = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
FLAGS = ["--edition=2021", "-O", "-D", "warnings", "-C", "overflow-checks=yes",
         "-C", "embed-bitcode=no", "-C", "llvm-args=-fp-contract=off"]
X86 = ["-C", "target-feature=-fma"]
HOST_FLAGS = FLAGS + (X86 if platform.machine().lower() in ("x86_64", "amd64") else [])

# One checksum per ordered list of full outputs, supplementary to direct equality.
GOLDENS = {
    "night-25k": "59d9293c624e87b6", "staggered-100k": "07087639136a980b",
    "mh-99-runs": "8c0aaaa329576748", "183-seconds": "60116f35d53807fb",
    "183-direct": "60116f35d53807fb", "one-period": "0dee88c156ef9abe", "immediate": "c63cb3578ff3a625",
    "replace-64": "39b831e7aa6aa088", "replace-each": "5bafdc2be2e74347",
    "replace-short": "20455b8ed3649f5b", "replace-direct": "20455b8ed3649f5b",
    "late-drift": "6059d7b1f68a8125",
}


def build(tmp, tests=True):
    def compile_rust(*args):
        subprocess.run([RUSTC, *HOST_FLAGS, *args], cwd=SRC, check=True, timeout=120)

    compile_rust("--crate-type=lib", "--crate-name=life_time", "--emit=link,obj,asm",
                 "--out-dir", tmp, "lib.rs")
    link = ["--extern", f"life_time={tmp / 'liblife_time.rlib'}"]
    compile_rust(*link, "main.rs", "-o", tmp / "run")
    if tests:
        compile_rust(*link, "--test", "tests.rs", "-o", tmp / "native_tests")


def capture(tmp, timed):
    output = subprocess.check_output([tmp / "run", "--bench" if timed else "--check"],
                                     text=True, timeout=120)
    rows = [json.loads(line) for line in output.splitlines()]
    if (len(rows) != len(GOLDENS)
            or {r["case"]: r["digest"] for r in rows} != GOLDENS):
        raise ValueError("wrong workload or output")
    return rows


def source_id():
    return {p.name: hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(SRC.glob("*.rs"))}


def benchmark():
    sources = source_id()
    with TemporaryDirectory() as folder:
        tmp = Path(folder)
        build(tmp, tests=False)
        results = [capture(tmp, True) for _ in range(3)]
    if sources != source_id():
        raise ValueError("sources changed during benchmark")
    return dict(machine=platform.machine(), system=platform.system(),
                rustc=subprocess.check_output([RUSTC, "-Vv"], text=True).strip(),
                flags=HOST_FLAGS, sources=sources, processes=results)


def report(data):
    runs = data["processes"]
    if data["sources"] != source_id() or len(runs) != 3:
        raise ValueError("need three processes on the same sources")
    print(f'{data["system"]} {data["machine"]}, {data["rustc"].splitlines()[0]}')
    print()
    print("Median µs per workload over 36 alternating pairs. Savings use the median paired ratio.")
    print()
    print("| Case | Scalar µs | Prepared µs | Saved | Wins |")
    print("|---|---:|---:|---:|---:|")
    for i, (name, digest) in enumerate(GOLDENS.items()):
        batch = 128 if name == "mh-99-runs" else 1
        pairs = []
        for run in runs:
            row = run[i]
            if (len(run) != len(GOLDENS) or row["case"] != name or row["digest"] != digest
                    or row["batches"] != batch or len(row["pairs_ns"]) != 12
                    or any(type(ns) is not int or ns <= 0 for pair in row["pairs_ns"] for ns in pair)):
                raise ValueError("invalid paired workload")
            pairs.extend(row["pairs_ns"])
        old, new = [median(x) / (1000 * batch) for x in zip(*pairs)]
        saved = 100 * (1 - median(b / a for a, b in pairs))
        wins = sum(b < a for a, b in pairs)
        print(f"| {name} | {old:,.3f} | {new:,.3f} | {saved:.3f}% | {wins}/36 |")


# Synthetic local hours, independent of the campaign evidence log.
FULL = 255 * 256
BED = 49_709 * 86_400 + 20 * 3600 + 15 * 60
SHIFT = BED + 12 * 3600
NIGHT = [(2700, -1, 2, 0, 0, 1, 0, 0),
         (1800, 0, 1, -1, 0, 0, 0, 1),
         (900, -1, -1, 0, -1, -1, 0, -1)]
BANDS = [(4097, FULL), (1025, FULL), (1, FULL)] + [(0, FULL)] * 4


def request(q, *, origin=BED, now=BED, through=SHIFT, bands=BANDS, spans=NIGHT):
    words = [origin, now, through, *q]
    for row in [*bands, *spans]:
        words.extend(row)
    return " ".join(map(str, words)) + "\n"


class LifeTimeTests(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        folder = TemporaryDirectory()
        cls.addClassCleanup(folder.cleanup)
        cls.tmp = Path(folder.name)
        build(cls.tmp)

    def project(self, *lines):
        out = subprocess.check_output([self.tmp / "run", "--project"], text=True,
                                      input="".join(lines), timeout=20)
        self.assertEqual(len(out.splitlines()), len(lines))
        return [json.loads(line) for line in out.splitlines()]

    def test_native_differential(self):
        out = subprocess.check_output([self.tmp / "native_tests", "--test-threads=1"],
                                      text=True, timeout=120)
        self.assertIn("test result: ok. 13 passed; 0 failed; 0 ignored", out)

    def test_kernel_object(self):
        source = (SRC / "lib.rs").read_text(encoding="utf-8")
        self.assertIn("#![forbid(unsafe_code)]", source)
        self.assertIn("#![no_std]", source)
        self.assertNotRegex(source, r"\b(alloc|std|f32|f64|unsafe)\b")
        asm = (self.tmp / "life_time.s").read_text(encoding="utf-8")
        self.assertNotRegex(asm, fused.ANYWHERE)
        if shutil.which("nm"):
            names = subprocess.check_output(["nm", "-u", self.tmp / "life_time.o"],
                                            text=True, timeout=30)
            self.assertNotRegex(names, fused.BANNED_LIBM)
            self.assertNotRegex(names, r"malloc|calloc|realloc|rust_alloc|rust_dealloc")

    def test_other_installed_targets_compile_without_fused_math(self):
        # Assembly only. An installed compiler target is not a device run.
        root = Path(subprocess.check_output([RUSTC, "--print", "sysroot"], text=True).strip())
        for target in ("aarch64-apple-ios", "aarch64-linux-android", "x86_64-pc-windows-msvc",
                       "x86_64-unknown-linux-gnu"):
            if not any((root / "lib/rustlib" / target / "lib").glob("libcore-*.rlib")):
                continue
            with self.subTest(target=target):
                path = self.tmp / (target + ".s")
                cpu = X86 if target.startswith("x86") else []
                subprocess.run([RUSTC, *FLAGS, *cpu, "--target", target, "--crate-type=lib",
                                "--emit=asm", SRC / "lib.rs", "-o", path], check=True, timeout=120)
                asm = path.read_text(encoding="utf-8")
                self.assertIn("project", asm)
                self.assertNotRegex(asm, fused.ANYWHERE)
                self.assertNotRegex(asm, fused.BANNED_LIBM)

    def test_full_output_parity_and_work(self):
        first = capture(self.tmp, False)
        self.assertEqual(capture(self.tmp, False), first)
        cases = {r["case"]: r for r in first}
        for name, visits, hits in [("night-25k", 18246, 11954),
                                   ("staggered-100k", 457840, 47805)]:
            self.assertEqual((cases[name]["visits"], cases[name]["hits"]), (visits, hits))
        crew = cases["mh-99-runs"]
        self.assertEqual((crew["citizens"], crew["queries"], crew["skipped"]), (100000, 99, 792))
        self.assertEqual(cases["replace-short"]["builds"], 25000)
        self.assertEqual(cases["replace-64"]["builds"], 391)
        for name in ("183-direct", "replace-direct"):
            self.assertEqual(cases[name]["builds"], 0)
            self.assertEqual(cases[name]["checks"], 0)
        for name in ("183-seconds", "replace-short", "immediate"):
            self.assertEqual(cases[name]["skipped"], 0)

    def test_cli_refuses_bad_rate_or_tail(self):
        valid = request([FULL] * 7)
        for line in [valid.replace("-1", "-32769", 1), valid.strip() + " 91",
                     valid.strip() + " malformed", "\n"]:
            result = subprocess.run([self.tmp / "run", "--project"], input=line, text=True,
                                    capture_output=True, timeout=10)
            self.assertEqual((result.returncode, result.stdout), (2, ""))

    def test_inn_cover_and_rent_at_0815(self):
        # Authored choice here only. The player calls out on a low hunger bar
        # through 08:15 inclusive. Kit is available and completes a missed shift.
        for opening in [32895, 32896, 32897]:
            q = [opening, 12000, 25123, 35000, 52331, 34001, 64301]
            cut = 1 << 32
            stop, saved = self.project(request(q), request(q, through=cut))
            resumed, = self.project(request(saved["q"], now=cut))
            fields = ("at", "q", "hit")
            self.assertEqual([stop[k] for k in fields], [resumed[k] for k in fields])
            self.assertEqual(stop["at"], SHIFT - int(opening == 32895))
            self.assertEqual(stop["hit"], int(opening <= 32896))
            at_shift = stop
            if stop["at"] < SHIFT:
                # The owner acknowledges the alarm. Do not omit the last second.
                at_shift, = self.project(request(stop["q"], now=stop["at"],
                                                 bands=[(0, FULL), *BANDS[1:]]))
            self.assertEqual(at_shift["at"], SHIFT)
            self.assertEqual(at_shift["q"], [opening - 28800, 62400, 10723, 27800, 64380, 34001, 64380])
            present = stop["hit"] == 0
            inn = Inn().morning(1, attended=present)
            if not present:
                inn = inn.morning(1, worker="Kit")
            worker = "player" if opening > 32896 else "Kit"
            self.assertEqual(inn.paid, ((1, worker),))
            self.assertEqual(inn.morning(1, worker=worker), inn)
            self.assertEqual(inn.grievance, worker == "Kit")
            # After a three-unit berth and two-unit interpreter. A negative
            # margin is a pending shortfall, never an unauthorized rent debit.
            margin = 8 - 3 - 2 + 2 * int((1, "player") in inn.paid) - 4
            self.assertEqual(margin, 1 if present else -1)

    def test_rate_change_and_threshold_in_the_same_funding_unit(self):
        # The global clock starts just short of 08:15. An external effect is
        # dated on a 2x clock. All three versions nominate the same integral U.
        rate = 1 << 16
        d = 60 * rate**2
        gap = rate**2 - 13
        carry = d - gap
        alarm = nomination(gap, rate, (1, 0, 0, 23, 1))
        q = [32896, 12000, 25123, 35000, 52331, 34001, 64301]
        for offset in (-1, 0, 1):
            change = nomination(2 * (gap + offset), 2 * rate, (0, 1, 1, 1, 1))
            funded, whole, frac, scale, _ = change
            self.assertEqual(funded, alarm[0])
            self.assertEqual(compare_crossings(change, alarm) < 0, offset <= 0)
            # Only completed absolute seconds at the exact external instant.
            through = SHIFT - 1 + (carry + whole * rate + frac * rate // scale) // d
            stop, = self.project(request(q, through=through))
            self.assertEqual((stop["at"], stop["hit"]), (through, int(offset >= 0)))
            if offset < 0:
                # The owner replaces the last rate before the second completes.
                # Do not reuse the forecast through the end of the funding unit.
                resumed, = self.project(request(stop["q"], now=through, origin=through,
                                                 spans=[(1, 0, 0, 0, 0, 0, 0, 0)]))
                self.assertEqual((resumed["hit"], resumed["q"][0]), (0, 4097))

    def test_sailing_and_alarms_keep_the_owner_cut(self):
        # D24's withdrawn rider, courier and dinner guest. An alarm at departure
        # must neither undo a withdrawal nor substitute for attendance.
        departure = BED
        spans = [(60, -1, 0, 0, 0, 0, 0, 0), (60, 0, 0, 0, 0, 0, 0, 0)]
        start = departure - 11 * 60
        rows = self.project(*[
            request([4096 + 360 + i, *([20000] * 6)], origin=start, now=start,
                    through=departure, spans=spans) for i in range(3)])
        self.assertEqual([(r["at"], r["hit"]) for r in rows], [(departure, 1), (departure, 0),
                                                                   (departure, 0)])
        saved = bookings().checkpoint()
        for lit in (False, True):
            occurrence = world._Occurrence.restore_pinned(saved, saved)
            decisions, _ = occurrence.publish(23 if lit else 0)
            riders = [(row.cit, row.ticket, ok) for row, ok in decisions if type(row) is world._Rider]
            self.assertEqual(riders, [(23, 2**32 - 1, False), (24, 2**32, lit),
                                      (25, 2**32 + 1, False)])
            self.assertEqual(occurrence.charges, {1: 7})
            paid = occurrence.checkpoint()
            replay = world._Occurrence.restore_pinned(paid, paid)
            with self.assertRaisesRegex(ValueError, "already served"):
                replay.publish(23)
            self.assertEqual(replay.checkpoint(), paid)


if __name__ == "__main__":
    if sys.argv[1:] == ["--bench"]:
        print(json.dumps(benchmark(), indent=2))
    elif len(sys.argv) == 3 and sys.argv[1] == "--report":
        report(json.loads(Path(sys.argv[2]).read_text(encoding="utf-8")))
    else:
        unittest.main()
