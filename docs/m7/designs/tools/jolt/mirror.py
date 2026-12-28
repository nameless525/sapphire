#!/usr/bin/env python3
"""Verify the pinned D7 mirror capture offline, or summarize a new .csv.gz.

Only --archive builds and runs the native fixture. See probe.py for dependencies.
"""
import argparse
import gzip
import hashlib
import io
import json
from pathlib import Path
import platform
import re
import runpy
import shlex
import subprocess
import tempfile
import zlib

HERE = Path(__file__).resolve().parent
SOURCE = "0e84aca317c5df4dfcb3c30d72ea7194caad64e6d357f26801ad477bc42455eb"
RAW = "200146e93cc3009ce9c89e4b29ad392f6e849b11f542f3d94e1f71f2917337e0"
REPEAT = "4fe1dcb726e2364e6fc41f0246c769ea84ff9af39a5c396b9f3c951b022374dc"
WRITES = "b2845a63188b24b57992f87ebd5a3bacc06d810dae0253c7259af5f04e29e02e"
# mirror-writes.csv holds the work of the current mirror.cpp: writes per step and the broadphase
# candidates of its 1,024 steps. Both timing captures predate the bitset, so their sample4 rows write
# all 64 actors. The current program writes four, which a new timing capture must show (dirty_mask=True).
LIMIT = 8 * 1024 * 1024  # Enough for 98,304 rows with two signed 64-bit durations.
PROFILES = {"stationary24": (24, 0), "stationary64": (64, 0), "stationary96": (96, 0),
            "moving8": (64, 8), "moving32": (64, 32), "moving63": (64, 63), "moving64": (64, 64),
            "sample4": (64, 64), "onebox": (64, 0), "solver": (64, 8), "solver64": (64, 64),
            "refresh": (64, 64)}
HEADER = b"profile,round,step,full_ns,sparse_ns,full_writes,sparse_writes,candidates\n"
VALUES = re.compile(rb"([1-9][0-9]{0,18}),([1-9][0-9]{0,18}),([1-9][0-9]?),(0|[1-9][0-9]?),(0|[1-9][0-9]?)\n")


def read_samples(path=None):
    reference = HERE / "mirror.csv.gz"
    path = path or reference
    if not path.is_file() or path.stat().st_size > LIMIT:
        raise ValueError(f"expected a regular file of at most {LIMIT} bytes at {path}")
    try:
        with gzip.open(path, "rb") as stream:
            data = stream.read(LIMIT + 1)
    except (EOFError, gzip.BadGzipFile, zlib.error) as exc:
        raise ValueError(f"invalid gzip data at {path}") from exc
    if len(data) > LIMIT:
        raise ValueError(f"expanded capture exceeds {LIMIT} bytes")
    repeat = HERE / "mirror-repeat.csv.gz"
    for source, digest in ((reference, RAW), (repeat, REPEAT)):
        if not source.is_file() or not path.samefile(source):
            continue
        if hashlib.sha256(data).hexdigest() != digest:
            raise ValueError(f"{source.stem} SHA-256 mismatch")
        if hashlib.sha256((HERE / "mirror.cpp").read_bytes()).hexdigest() != SOURCE:
            raise ValueError("mirror.cpp SHA-256 mismatch")
    return data


def quantiles(values, percents):
    ordered = sorted(values)
    return tuple(ordered[(len(ordered)*p - 1)//100] for p in percents)


def quantile(values, percent):
    return quantiles(values, (percent,))[0]


def work(data):
    """Return the schedule-free part of a capture that summarize() accepts, one row per profile."""
    text = "profile,actors,full_writes,guarded_writes,candidates,most_candidates,candidates_sha256\n"
    rows = data.decode("ascii").splitlines()[1:]
    for i, case in enumerate(PROFILES):
        steps = [list(map(int, row.split(",")[5:])) for row in rows[i*8192:i*8192+1024]]
        counts = [step[2] for step in steps]
        digest = hashlib.sha256(",".join(map(str, counts)).encode("ascii")).hexdigest()
        text += ",".join(map(str, (case, PROFILES[case][0], *steps[0][:2], sum(counts), max(counts), digest))) + "\n"
    return text


def retained_work():
    text = (HERE / "mirror-writes.csv").read_bytes()
    if hashlib.sha256(text).hexdigest() != WRITES:
        raise ValueError("mirror-writes.csv SHA-256 mismatch")
    return text.decode("ascii")


def summarize(data, *, dirty_mask=None):
    rows = io.BytesIO(data)
    if rows.readline() != HEADER:
        raise ValueError("Unexpected mirror header")
    summary = []
    for case, (actors, writes) in PROFILES.items():
        if dirty_mask is True and case == "sample4":
            expected_writes = 4
        elif dirty_mask is False or case != "sample4":
            expected_writes = writes
        else:
            expected_writes = None
        full, sparse, savings, counts = [], [], [], []
        for batch in range(8):
            a, b = [], []
            for step in range(1024):
                row = rows.readline()
                prefix = f"{case},{batch},{step},".encode("ascii")
                values = VALUES.fullmatch(row, len(prefix))
                if not row.startswith(prefix) or not values:
                    raise ValueError(f"expected {prefix.decode()} and five canonical decimal fields")
                ns, guarded_ns, total, actual, candidates = map(int, values.groups())
                if expected_writes is None:
                    if actual not in (4, writes):
                        raise ValueError(f"Unexpected mirror sample {row!r}")
                    expected_writes = actual
                if (max(ns, guarded_ns) >= 1 << 63 or (total, actual) != (actors, expected_writes)
                        or candidates > actors or (batch and counts[step] != candidates)):
                    raise ValueError(f"Unexpected mirror sample {row!r}")
                if not batch:
                    counts.append(candidates)
                a.append(ns)
                b.append(guarded_ns)
            savings.append(100*(1-quantile(b, 95)/quantile(a, 95)))
            full.extend(a)
            sparse.extend(b)
        if not max(counts):
            raise ValueError(f"No broadphase candidates in {case}")
        ranks = (50, 95, 99, 100)
        pairs = list(zip(quantiles(full, ranks), quantiles(sparse, ranks)))
        a, b = pairs[1]
        summary.append(f"{case:12} " + " ".join(f"{x:>6}/{y:<6}" for x, y in pairs)
                       + f" {100*(1-b/a):>6.1f} {min(savings):>6.1f}..{max(savings):>5.1f}")
    if rows.read(1):
        raise ValueError("Extra mirror samples")
    print("Full/guarded ns    p50           p95           p99           max        p95 %   round range %")
    print(*summary, sep="\n")


def capture(archive):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("Requires Darwin arm64")
    if not archive.is_file():
        raise ValueError(f"expected a regular Jolt source archive at {archive}")
    probe = runpy.run_path(str(HERE / "probe.py"))
    with archive.open("rb") as stream:
        data = stream.read(19_474_040 + 1)  # One byte beyond the pinned source.
    if hashlib.sha256(data).hexdigest() != probe["SHA256"]:
        raise ValueError("Jolt source archive SHA-256 mismatch")
    with tempfile.TemporaryDirectory(prefix="jolt-mirror-") as scratch:
        root = Path(scratch).resolve()
        (root / "source").mkdir()
        subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", root / "source"],
                       input=data, check=True)
        # The ordered control verifies the archive, ABI, compiler settings and FMA scan.
        probe["build"](root, True)
        out = root / "ordered"
        commands = json.loads((out / "compile_commands.json").read_text())
        unit, = [entry for entry in commands if Path(entry["file"]).name == "control.cpp"]
        args = shlex.split(unit["command"])
        exe = root / "mirror"
        subprocess.run([*args[:args.index("-o")], HERE / "mirror.cpp", out / "Jolt/libJolt.a",
                        "-o", exe], check=True)
        if probe["count_fused"](exe):
            raise ValueError("Fused instruction in mirror executable")
        return subprocess.run([exe], stdout=subprocess.PIPE, check=True).stdout


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("samples", type=Path, nargs="?",
                        help="existing .csv.gz or new output path with --archive")
    parser.add_argument("--archive", type=Path, help="pinned Jolt source tar.gz (macOS arm64)")
    args = parser.parse_args(argv)
    try:
        if args.archive is None:
            summarize(read_samples(args.samples))
            if args.samples is None:
                row, = [r.split(",") for r in retained_work().splitlines() if r.startswith("sample4,")]
                print(f"These timings predate the bitset. The current sample4 writes {row[3]} of {row[1]} actors.")
            return
        if not args.samples:
            parser.error("--archive requires a new output path")
        if args.samples.exists() or args.samples.is_symlink():
            parser.error(f"refusing to overwrite {args.samples}")
        if not args.samples.parent.is_dir():
            parser.error(f"missing output directory {args.samples.parent}")
        data = capture(args.archive)
        summarize(data, dirty_mask=True)
        if work(data) != retained_work():
            raise ValueError("writes or candidates differ from mirror-writes.csv")
        packed = gzip.compress(data, mtime=0)
        with args.samples.open("xb") as dest:
            dest.write(packed)
    except (OSError, RuntimeError, ValueError, subprocess.CalledProcessError) as exc:
        parser.error(str(exc))


if __name__ == "__main__":
    main()
