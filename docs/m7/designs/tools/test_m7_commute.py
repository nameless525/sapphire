"""Joined native control for D24, D25, D27, D33 and D44. Use Python 3.9+.

Run with python3 -ISB designs/tools/test_m7_commute.py -v on a POSIX host
with a recent rustc and clang++ or c++. All build products are temporary.
"""
from pathlib import Path
import platform
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory
import unittest

TOOLS = Path(__file__).resolve().parent
SRC = TOOLS / "commute"
RUSTC = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
CXX = shutil.which("clang++") or "c++"
HOST_FLAGS = ["--edition=2021", "-O", "-D", "warnings", "-C", "overflow-checks=yes",
              "-C", "embed-bitcode=no", "-C", "llvm-args=-fp-contract=off"]
if platform.machine().lower() in ("x86_64", "amd64"):
    HOST_FLAGS += ["-C", "target-feature=-fma"]
LIBS = ("world", "life_time", "alarms", "age_transfer")


def rust(work: Path, src: Path, out: str, *deps: str, flags=()) -> Path:
    """Build one native target, linking only the supplied scratch libraries."""
    work = work.resolve()
    cmd = [RUSTC, *HOST_FLAGS, "-L", f"dependency={work}", *flags]
    for dep in deps:
        cmd.extend(("--extern", f"{dep}={work / ('lib' + dep + '.rlib')}"))
    subprocess.run([*cmd, src.resolve(), "-o", work / out], check=True, cwd=work, timeout=180)
    return work / out


def build(work: Path) -> Path:
    """Return libcommute.rlib and prepare orchard, protect.bin and cut.bin."""
    work = work.resolve()
    work.mkdir(parents=True, exist_ok=True)

    def library(name, source, *deps, extra=()):
        return rust(work, TOOLS / source, f"lib{name}.rlib", *deps,
                    flags=("--crate-type=lib", f"--crate-name={name}", *extra))

    library("world", "world_sim_core_v2.rs", extra=("-A", "dead-code"))
    library("life_time", "life_time/lib.rs")
    library("alarms", "alarms/lib.rs", "life_time")
    library("age_transfer", "age_transfer/main.rs")
    result = library("commute", "commute/main.rs", *LIBS)
    orchard = work / "orchard"
    subprocess.run([CXX, "-std=c++17", "-O3", "-ffp-contract=off", "-DNDEBUG",
                    "-Wall", "-Wextra", "-Werror", "-pedantic", SRC / "orchard/main.cpp",
                    "-o", orchard], check=True, cwd=work, timeout=180)
    for mode in ("protect", "cut"):
        path = work / f"{mode}.bin"
        with path.open("wb") as tape:
            subprocess.run([orchard, mode], stdout=tape, check=True, cwd=work, timeout=60)
        if path.stat().st_size != 24_192 * 83:
            raise ValueError(f"bad {mode} tape extent")
    return result


def lines(*args):
    return subprocess.check_output(args, text=True, timeout=180).strip().splitlines()


class Commute(unittest.TestCase):
    @classmethod
    def setUpClass(cls):
        scratch = TemporaryDirectory(prefix="m7-commute-")
        cls.addClassCleanup(scratch.cleanup)
        cls.work = Path(scratch.name)
        build(cls.work)
        cls.run_native = rust(cls.work, SRC / "main.rs", "run", *LIBS)

    def test_orchard(self):
        root = self.work
        reader = rust(root, TOOLS / "orchard_native/reader.rs", "reader")
        self.assertIn("24192 paired crossings", lines(root / "orchard")[0])
        subprocess.run([sys.executable, "-ISB", SRC / "orchard/verify.py",
                        "--native", root / "orchard", "--reader", reader],
                       cwd=root, check=True, timeout=180)

    def test_guards(self):
        tests = rust(self.work, SRC / "main.rs", "guards", *LIBS, flags=("--test",))
        subprocess.run([tests, "--test-threads=1"], check=True, timeout=180)

    def check_rows(self, output, expected):
        for key, fields in expected.items():
            rows = [line for line in output if line.startswith(key + " ")]
            self.assertEqual(len(rows), 1, output)
            values = dict(token.split("=", 1) for token in rows[0].split()[1:])
            self.assertEqual([values[k] for k in fields], list(map(str, fields.values())))

    def test_four_histories(self):
        output = lines(self.run_native, self.work / "protect.bin", self.work / "cut.bin")
        print(*output, sep="\n")
        self.assertIn("fragments [Bound { blocks: 75213, relaxed: 55028 }, "
                      "Bound { blocks: 98454, relaxed: 89796 }, "
                      "Bound { blocks: 99610, relaxed: 94923 }]", output)
        self.assertEqual(output.count("resume cases=15 prior_dates=6205"), 4)
        for mode, field, expected in (
                ("prefix", "labels", [7332, 24562, 25784, 7332]),
                ("prefix", "peak_labels", [1222, 17230, 17230, 1222]),
                ("planes", "words", [720, 2496, 2616, 720]),
                ("fused", "hits", [6, 28, 29, 6]),
                ("fused", "probes", [12, 149, 151, 12]),
                ("fused", "labels", [0, 0, 0, 0])):
            rows = [r.split()[1:] for r in output if r.startswith(mode + " ")]
            values = [int(dict(token.split("=") for token in row)[field]) for row in rows]
            self.assertEqual(values, expected)
        base = dict(cursor=8_400_001, peak=60, timer=16_128, grants=84, alarm=0,
                    changed=8, notices=16_129, held=8, direct=45, separate=53)
        self.check_rows(output, {
            "Protect": dict(base, rides=7_634_617, letter="false", switches="false",
                            clearance="true", hist=2665),
            "Sell": dict(base, rides=7_634_616, letter="true", switches="true",
                         clearance="false", hist=2661),
            "Withdraw": dict(base, rides=7_634_617, letter="true", switches="true",
                             clearance="true", hist=2661, alarm=1, withdrawal="Some(1287645)"),
            "Decline": dict(base, rides=7_634_616, letter="true", switches="false",
                            clearance="false", hist=2661),
        })

    def test_career_continuations(self):
        output = lines(self.run_native, "--after", self.work / "cut.bin")
        print(*output, sep="\n")
        self.assertIn("persist tickets=87564 outcomes=5648 owner=2147606041", output)
        base = dict(cursor=4_380_000_001, peak=60, rides=3_986_648_903,
                    timer=8_409_600, grants=43_800, changed=8, notices=8_409_601,
                    held=8, direct=45, separate=53)
        self.check_rows(output, {
            "Sell": dict(base, switches="true", moments=11_475_496),
            "Decline": dict(base, switches="false", moments=11_212_804),
        })

    def test_calendar_control(self):
        output = lines(self.run_native, "--long")
        print(*output, sep="\n")
        self.assertIn("ticket 4294967296 owner=2147606041", output)
        self.check_rows(output, {
            "CalendarOnly": dict(cursor=4_380_000_001, rides=3_986_656_905, peak=59,
                                 switches="false", grants=43_800, timer=8_409_600,
                                 direct=41, separate=49)
        })


if __name__ == "__main__":
    unittest.main()
