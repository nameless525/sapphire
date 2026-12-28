#!/usr/bin/env python3
"""Summarize the paired controls, or rerun them with --archive on macOS arm64."""
import argparse
import gzip
import hashlib
import platform
import re
import runpy
import subprocess
import tempfile
from pathlib import Path
from statistics import median

HERE = Path(__file__).resolve().parent
HEADER = b"case,round,contacts,last_reuse,table_reuse,stock_ns,typed_ns,last_ns,table_ns"
EXPECTED = {"unique": (48, 0, 0), "adjacent": (48, 48, 48), "cycle": (48, 0, 36),
            "yaw": (48, 0, 0), "reject": (0, 0, 0)}
DIGESTS = {
    "geometry.cpp": "b1a09fbe103b28a7382ae1080b2a9fecc6b9cdca7faf639c0b46507844ea878d",
    "analytic.h": "b388d2369465ae867252b501b80cd01f8ae66d2220f1ad7a9553b12e35a03938",
    "overlap.h": "36a94214f81b5612b7720b4d338da0456c0868dfc6b1d4444dc45ffd2ca7c7fd",
    "run.csv.gz": "6b562d491c4dfaabccfcc1076e453718f02b2f4e1309db811b6384fc72dc7539",
    "repeat.csv.gz": "f0b8eee4d6c99952a4ad34e0644caa6f46644d8b74ac7d90bc4e94f6ba2b380a",
}


def summarize(data):
    header, *rows = data.splitlines(keepends=True)
    if header != HEADER + b"\n" or len(rows) != 64 * len(EXPECTED):
        raise ValueError("bad header or sample count")
    print("Median/p95 ns per query, then median paired % saved by typed vs stock and table vs best other median")
    print("case           stock        typed         last       table        typed    table")
    for case, pattern in EXPECTED.items():
        times = []
        for index in range(64):
            row = rows.pop(0)
            prefix = ",".join(map(str, (case, index, *pattern))).encode("ascii")
            control, *fields = row[:-1].rsplit(b",", 4)
            if (not row.endswith(b"\n") or control != prefix or len(fields) != 4
                    or not all(re.fullmatch(rb"[1-9][0-9]{0,18}", v) and int(v) < 2**63 for v in fields)):
                raise ValueError(f"invalid {case} sample {index}")
            times.append(tuple(map(int, fields)))
        columns = list(zip(*times))
        best = min(range(3), key=lambda i: median(columns[i]))
        levels = [f"{median(c)/2048:5.1f}/{sorted(c)[60]/2048:5.1f}" for c in columns]
        gains = [median(100 * (1 - r[i]/r[j]) for r in times) for i, j in [(1, 0), (3, best)]]
        print(f"{case:9}", *levels, f"{gains[0]:8.1f} {gains[1]:8.1f}")


def capture(archive, save=None):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("requires Darwin arm64")
    probe = runpy.run_path(str(HERE.parent / "probe.py"))
    with archive.open("rb") as f:
        data = f.read(19_474_041)
    if hashlib.sha256(data).hexdigest() != probe["SHA256"]:
        raise ValueError("Jolt archive SHA-256 mismatch")
    with tempfile.TemporaryDirectory(prefix="jolt-geometry-") as scratch:
        root = Path(scratch).resolve()
        source = root / "source"
        source.mkdir()
        subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", source], input=data, check=True)
        probe["build"](root, True)
        for program in ("analytic_jolt", "geometry"):
            exe = root / program
            subprocess.run(["/usr/bin/c++", "-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                            "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64", "-I", source, "-O3",
                            "-DNDEBUG", "-std=c++17", "-Wall", "-Werror", "-fno-rtti", "-fno-exceptions",
                            "-faligned-allocation", "-pthread", "-ffp-model=precise", "-ffp-contract=off",
                            HERE / (program + ".cpp"), root / "ordered/Jolt/libJolt.a", "-o", exe], check=True)
            if probe["count_fused"](exe):
                raise ValueError("fused instruction found")
        subprocess.run([root / "analytic_jolt"], check=True)
        for name in ("run.csv.gz", "repeat.csv.gz"):
            data = subprocess.check_output([exe])
            summarize(data)
            if save:
                with (save / name).open("xb") as out:
                    out.write(gzip.compress(data, mtime=0))


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--save", type=Path, help="existing directory for new run.csv.gz and repeat.csv.gz")
    args = parser.parse_args(argv)
    if args.save and not args.archive:
        parser.error("--save requires --archive")
    if args.archive:
        capture(args.archive, args.save)
        return
    for name, digest in DIGESTS.items():
        data = (HERE / name).read_bytes()
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"{name} SHA-256 mismatch")
        if name.endswith(".gz"):
            print(name)
            summarize(gzip.decompress(data))


if __name__ == "__main__":
    main()
