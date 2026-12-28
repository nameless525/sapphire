#!/usr/bin/env python3
"""Validate paired QBVH captures offline. Supply a local Jolt archive to rebuild."""
import argparse
import hashlib
from pathlib import Path
import platform
import re
import runpy
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
# verify.txt holds the untimed differential of the current 128 B window. run.txt and repeat.txt are
# timings of the retired 192 B window, so their window counters differ.
DIGESTS = {
    "bench.cpp": "c799688a24a38bb6a3ce6890ee322db9f73f201d4dcc9a9e5df03ca72189d4bd",
    "verify.txt": "0dba7960ee3a5ea6e111fe1a566d566c8fcd849648f05c94756c11eeeb2799d8",
    "run.txt": "3664d7d368213b759ce273cd6b249e57b6470af4acf218c9ef8b76e83530aac0",
    "repeat.txt": "592f5674dde96495c5b5e3677da010cf064dfeb5ea095a34553b19611d4e2c67",
}


def pinned(name):
    data = (HERE / name).read_bytes()
    if hashlib.sha256(data).hexdigest() != DIGESTS[name]:
        raise ValueError(f"{name} SHA-256 mismatch")
    return data.decode("ascii").splitlines()


def warmup(line):
    """Split a warmup row into its query total, checksum and exact counters."""
    match = re.fullmatch(r"native=(\d+) fills=(\d+) reuse=(\d+) checksum=(\d+)", line)
    if not match:
        raise ValueError(f"invalid counters {line}")
    *counts, checksum = map(int, match.groups())
    return sum(counts), checksum


def summarize(lines, reference, current=None):
    """Report one capture. With current (the rows of verify.txt) the run uses the 128 B window. Its
    counters must match those rows. Its scenes, query totals and checksums must match the reference."""
    live = current is not None
    head = current[:5] if live else reference[:5]
    if len(lines) != 5 + 6 * 14 or lines[:5] != head:
        raise ValueError("incomplete capture or different differential counters")
    print("Median ns/query and paired % saved (wins in 12 rounds)")
    print(" N stride   stock  coarse    SIMD    coarse/stock    SIMD/stock    SIMD/coarse")
    for offset in range(5, len(lines), 14):
        scene, counts = (list(rows[offset:offset+2]) for rows in (lines, reference))
        if live:
            scene[1], counts[1] = warmup(scene[1]), warmup(counts[1])
        if scene != counts:
            raise ValueError(f"different scene, counters or checksum at line {offset+1}")
        _, tiles, stride, *_ = lines[offset].split()
        rows = []
        for i, row in enumerate(lines[offset+2:offset+14]):
            index, *values = row.split(" ")
            if (index != str(i) or len(values) != 3
                    or not all(re.fullmatch(r"(?:0|[1-9][0-9]{0,18})\.[0-9]{5}", v) for v in values)):
                raise ValueError(f"invalid sample {row}")
            times = tuple(map(float, values))
            if not all(0 < x < 2**63 for x in times):
                raise ValueError(f"invalid sample {row}")
            rows.append(times)
        levels = [f"{median(col):7.2f}" for col in zip(*rows)]
        pairs = []
        for new, old in ((1, 0), (2, 0), (2, 1)):
            saved = [100 * (1 - r[new] / r[old]) for r in rows]
            pairs.append(f"{median(saved):+8.2f} ({sum(s > 0 for s in saved):2d})")
        print(f"{tiles[6:]:>2} {stride[7:]:>6}", *levels, *pairs)


def check_differential(lines, current):
    if lines != current:
        raise ValueError("differential did not reproduce")


def rebuild(archive, timed, reference, current, save=None):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("requires macOS arm64")
    probe = runpy.run_path(str(HERE.parent / "probe.py"))
    with archive.open("rb") as f:
        data = f.read(19_474_041)
    if hashlib.sha256(data).hexdigest() != probe["SHA256"]:
        raise ValueError("Jolt archive SHA-256 mismatch")
    with tempfile.TemporaryDirectory(prefix="jolt-window-") as scratch:
        root = Path(scratch).resolve()
        source = root / "source"
        source.mkdir()
        subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", source], input=data, check=True)
        probe["build"](root, True)
        exe = root / "bench"
        flags = [] if timed else ["-DWINDOW_VERIFY_ONLY"]
        subprocess.run(["/usr/bin/c++", *flags, "-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                        "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64", "-I", source, "-O3", "-DNDEBUG",
                        "-std=c++17", "-Wall", "-Werror", "-g", "-fno-rtti", "-fno-exceptions", "-ffp-contract=off",
                        "-faligned-allocation", "-pthread", "-ffp-model=precise", "-ffp-contract=off",
                        HERE / "bench.cpp", root / "ordered/Jolt/libJolt.a", "-o", exe], check=True)
        if probe["count_fused"](exe):
            raise ValueError("fused instruction found")
        first = None
        for name in ("run.txt", "repeat.txt"):
            raw = subprocess.check_output([exe], text=True, cwd=root)
            lines = raw.splitlines()
            if timed:
                summarize(lines, reference, current)
                counters = [row for row in lines if row.startswith("native=")]
                if first not in (None, counters):
                    raise ValueError("window counters differ between fresh processes")
                first = counters
                if save:
                    with (save / name).open("x", encoding="ascii") as out:
                        out.write(raw)
            else:
                check_differential(lines, current)
            print("Passed 64,576 comparisons per variant")


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path)
    parser.add_argument("--time", action="store_true", help="also collect two fresh timing runs")
    parser.add_argument("--save", type=Path, help="existing directory for new run.txt and repeat.txt")
    args = parser.parse_args(argv)
    if args.save and not args.time:
        parser.error("--save requires --time")
    if args.time and not args.archive:
        parser.error("--time requires --archive")
    pinned("bench.cpp")
    reference, current = pinned("run.txt"), pinned("verify.txt")
    print("verify.txt", current[-1])
    print("run.txt and repeat.txt timed the retired 192 B window")
    print("run.txt")
    summarize(reference, reference)
    print("repeat.txt")
    summarize(pinned("repeat.txt"), reference)
    if args.archive:
        rebuild(args.archive, args.time, reference, current, args.save)


if __name__ == "__main__":
    main()
