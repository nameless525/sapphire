"""Optional host measurements for fixed membership and date workloads."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

if __package__:
    from ..test_m7_commute import CXX, HOST_FLAGS, RUSTC, SRC, TOOLS, build, lines, rust
else:
    sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
    from test_m7_commute import CXX, HOST_FLAGS, RUSTC, SRC, TOOLS, build, lines, rust


# Every cost row contains lookups, W15 founding labels, plane words,
# named comparisons and named hits. The last two cases miss every pin.
PRICES = {
    "exchange": [[22, 17230, 0, 0, 0], [22, 0, 1776, 0, 0], [22, 0, 0, 137, 22]],
    "month": [[28, 24562, 0, 0, 0], [28, 0, 2496, 0, 0], [28, 0, 0, 149, 28]],
    "named": [[64, 39168, 0, 0, 0], [64, 0, 4416, 0, 0],
              [64, 0, 0, 416, 64], [64, 0, 0, 416, 64]],
    "near": [[64, 129056, 0, 0, 0], [64, 0, 12672, 0, 0],
             [64, 129056, 0, 768, 0], [64, 2048, 0, 768, 0]],
    "far": [[64, 128658, 0, 0, 0], [64, 0, 12450, 0, 0],
            [64, 128658, 0, 768, 0], [64, 100000, 0, 768, 0]],
}
REPEAT = dict(exchange=2, month=1, named=64, near=16, far=16)
SCANS = dict(named=[0, 0, 0], near=[64, 1, 2048], far=[64, 50, 100_000])


def validate(output, timed):
    prices = {name: [] for name in PRICES}
    times = {name: [] for name in PRICES}
    scans = {}
    for line in output:
        kind, name, *values = line.split()
        row = list(map(int, values))
        if kind == "cost" and row[0] == len(prices[name]):
            prices[name].append(row[1:])
        elif kind == "time" and row[:2] == [len(times[name]), REPEAT[name]]:
            if len(row) != len(PRICES[name]) + 2 or min(row[2:]) <= 0:
                raise ValueError("incomplete timing pair")
            times[name].append(row[2:])
        elif kind == "scan" and name not in scans and len(row) == 4:
            # Comparison count may vary across standard library releases.
            scans[name] = row[:3]
        else:
            raise ValueError(line)
    if prices != PRICES or scans != SCANS or any(len(t) != (24 if timed else 0)
                                                for t in times.values()):
        raise ValueError("profile drift")
    return times


def sources():
    paths = [Path(__file__).resolve(), TOOLS / "test_m7_commute.py",
             TOOLS / "world_sim_core_v2.rs", TOOLS / "watch/motif.rs"]
    for root in ("world_sim_v2", "life_time", "alarms", "age_transfer",
                 "commute", "commute/orchard", "orchard_native"):
        paths += [p for p in (TOOLS / root).iterdir() if p.suffix in {".rs", ".hpp", ".cpp"}]
    return {str(p.relative_to(TOOLS)): hashlib.sha256(p.read_bytes()).hexdigest()
            for p in sorted(paths)}


def collect(timed):
    manifest = sources()
    with TemporaryDirectory(prefix="m7-commute-profile-") as folder:
        work = Path(folder)
        build(work)
        binary = rust(work, SRC / "bench.rs", "measure", "commute")
        raw = []
        for _ in range(3 if timed else 1):
            result = lines(binary, "--bench" if timed else "--check", work / "cut.bin")
            validate(result, timed)
            raw.append(result)
    if manifest != sources():
        raise ValueError("source files changed during measurement")
    return dict(sources=manifest, system=platform.system(), arch=platform.machine(),
                os_release=platform.release(), rustc=lines(RUSTC, "-Vv"), flags=HOST_FLAGS,
                cxx=lines(CXX, "--version")[0], batches=raw)


def report(data):
    if data["sources"] != sources() or len(data["batches"]) != 3:
        raise ValueError("need three runs on the current sources")
    processes = [validate(batch, True) for batch in data["batches"]]
    print(data["system"], data["arch"], data["rustc"][0])
    print("Median microseconds per complete operation across 72 ordered rounds")
    print("| Case | Prefix | Planes | Named cache | Batched cache |")
    print("|---|---:|---:|---:|---:|")
    for case in PRICES:
        rows = [r for p in processes for r in p[case]]
        values = [f"{median(ns) / REPEAT[case] / 1000:.3f}" for ns in zip(*rows)]
        print("|", case, "|", " | ".join(values + ["—"] * (4 - len(values))), "|")
    print()
    print("Median paired speed ratios relative to direct prefix and faster rounds")
    for case in PRICES:
        rows = [r for p in processes for r in p[case]]
        for i, label in enumerate(("planes", "named", "batched")[:len(rows[0])-1], 1):
            ratios = [r[0] / r[i] for r in rows]
            print(f"{case} {label} {median(ratios):.3f}x {sum(v > 1 for v in ratios)}/72")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__)
    switch = parser.add_mutually_exclusive_group()
    switch.add_argument("--bench", action="store_true", help="write three timing runs as JSON")
    switch.add_argument("--report", type=Path, help="validate and summarize a JSON run")
    args = parser.parse_args()
    if args.report:
        report(json.loads(args.report.read_text(encoding="utf-8")))
    elif args.bench:
        print(json.dumps(collect(True), sort_keys=True))
    else:
        print(*collect(False)["batches"][0], sep="\n")
