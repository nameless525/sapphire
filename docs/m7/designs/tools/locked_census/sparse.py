"""D28 host comparison for ordinary producer-only chunks. No dispatch or WU credit."""
import argparse
from pathlib import Path
import platform
import random
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
sys.path.insert(0, str(HERE))
import mixed
import test_m7_incident_frontier as incident


ARMS = ("scalar-detail", "scalar-guard", "442-detail", "442-guard")


def families():
    saved = tuple(incident.prefix.TOTAL.iter_unpack(incident.prefix.NATIVE))
    yield "saved", saved
    yield "dense", None
    rng = random.Random(44128)
    producer = tuple((rng.randint(0, mixed.eco.CAP), 0, 0, 0) for _ in range(256))
    yield "producer", producer
    yield "alternating", tuple(row if k//32 % 2 == 0 else mixed.native.ordinary(k)
                               for k, row in enumerate(producer))
    # Exactly one raw unit in the first or last ordinary row of each chunk.
    # The ordinary rows of the chunk at 128 begin at 138.
    for which, slots in (("first", {138 if k == 128 else k for k in range(0, 256, 32)}),
                         ("last", set(range(31, 256, 32)))):
        yield which, tuple((p, 0, 0, int(k in slots)) for k, (p, *_) in enumerate(producer))


def measure(binary, blob, name):
    raw = subprocess.check_output([binary, "--sparse-bench"], input=blob, timeout=60)
    samples = [[None]*101 for _ in ARMS]
    for line in raw.splitlines():
        r, i, ns = line.split()
        r, i, ns = int(r), int(i), float(ns)
        if not (0 <= i < len(ARMS) and 0 <= r < 101 and samples[i][r] is None and ns > 0):
            raise ValueError("unexpected timing sample")
        samples[i][r] = ns
    if any(None in row for row in samples):
        raise ValueError("missing timing sample")
    for i in (0, 2):
        current, trial = samples[i:i+2]
        change = 100*(median(a/b for a, b in zip(trial, current))-1)
        quantiles = [sorted(arm)[k] for arm in (current, trial) for k in (50, 95, 100)]
        print(f"{name:11} {ARMS[i]:13}", *(f"{v:8.2f}" for v in quantiles), f"{change:+7.2f}%")


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--portable", action="store_true", help="use widened Clang vectors")
    parser.add_argument("--sanitize", action="store_true", help="bounds and UB checks without timing")
    args = parser.parse_args()
    compiler = ["clang++", "-O3", "-std=c++17", "-Wall", "-Wextra", "-Werror", "-ffp-contract=off"]
    if args.portable:
        compiler.append("-DM7_PORTABLE_GROWTH")
    if args.sanitize:
        compiler.extend(["-fsanitize=undefined,bounds", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer"])
    print(platform.system(), platform.release(), platform.machine())
    print(subprocess.check_output(["clang++", "--version"], text=True).splitlines()[0])
    print(" ".join(compiler), "mixed.cpp")
    with tempfile.TemporaryDirectory(dir="/private/tmp" if sys.platform == "darwin" else None) as root:
        binary = Path(root) / "sparse"
        subprocess.run([*compiler, HERE / "mixed.cpp", "-o", binary], check=True, timeout=120)
        subprocess.run([binary, "--sparse-check"], input=mixed.inputs(0)[0], check=True, timeout=60)
        print("All 524289 producer masses, every single-unit veto position, separate and aliased outputs matched.")
        fixtures = []
        for name, data in families():
            cases = [mixed.inputs(k, data) for k in range(20)]
            blob, groups, rows = cases[0]
            if name == "saved":
                banks = mixed.opening(rows, data)
                mass = tuple(mixed.native.totals(banks.mass[0], k) for k in range(256))
                detail = tuple((k, bytes(banks.detail(0)[mixed.native.span(k)])) for k in mixed.native.KEYS)
                if (groups, mass, detail) != (incident.j.IMAGE.data, data, incident.prefix.DETAIL):
                    raise ValueError("different saved opening")
                for permit in (False, True):
                    settled = mixed.reference(rows, permit, data)["settled"]
                    totals = tuple(mixed.native.totals(settled, k) for k in range(256))
                    if totals != incident.scalar_census(permit)[0]:
                        raise ValueError("different scalar incident result")
                print("Saved fixture zero matched both independent scalar incident results.")
            print(name, end=" ")
            mixed.verify_replays(binary, cases, "--sparse-dump", ARMS, data)
            fixtures.append((name, blob))
        if args.sanitize:
            return
        print("101 shuffled rounds x 1024 calls, 32 warmups. Numeric directory. No WU credit.")
        print("family      detail          base ns median/p95/max   trial ns median/p95/max   paired change")
        for name, blob in fixtures:
            measure(binary, blob, name)


if __name__ == "__main__":
    main()
