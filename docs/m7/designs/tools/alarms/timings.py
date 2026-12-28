"""Optional local timings for the alarms control, with complete output comparisons."""
import argparse
from hashlib import sha256
import json
from pathlib import Path
import platform
import shutil
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
FLAGS = ["--edition=2021", "-O", "-Dwarnings", "-Coverflow-checks=yes",
         "-Cembed-bitcode=no", "-Cllvm-args=-fp-contract=off"]
CASES = ("night-all", "night-ties", "direct-183", "opening-all", "singleton-183",
         "two-edits", "dense-ties", "33-edits", "1025-edits")


def sources():
    paths = [*sorted(HERE.glob("*.rs")), HERE / "../life_time/lib.rs", HERE / "timings.py"]
    return {p.relative_to(HERE).as_posix(): sha256(p.read_bytes()).hexdigest() for p in paths}


def capture(exe):
    stdout = subprocess.check_output([exe, "--bench"], text=True, timeout=120)
    lines = stdout.splitlines()
    if len(lines) != len(CASES):
        raise ValueError("missing timing cases")
    results = []
    for line, case in zip(lines, CASES):
        name, *times = line.split()
        if name != case or len(times) != 24:
            raise ValueError("unexpected timing cases")
        results.append(list(map(int, times)))
    return results


def benchmark():
    stamp = sources()
    rustc = shutil.which("rustc") or str(Path.home() / ".cargo/bin/rustc")
    version = subprocess.check_output([rustc, "-Vv"], text=True, timeout=30).strip()
    with tempfile.TemporaryDirectory() as tmp:
        exe = Path(tmp) / ("control.exe" if platform.system() == "Windows" else "control")
        subprocess.run([rustc, *FLAGS, "main.rs", "-o", exe], cwd=HERE, check=True, timeout=120)
        runs = [capture(exe) for _ in range(3)]
    result = dict(machine=platform.machine(), system=platform.system(), compiler=version,
                  flags=FLAGS, sources=stamp, cases=list(CASES), processes_ns=runs)
    validate(result)
    return result


def validate(data):
    runs = data["processes_ns"]
    if (data["sources"] != sources() or data["flags"] != FLAGS or data["cases"] != list(CASES)
            or len(runs) != 3 or any(len(r) != len(CASES) for r in runs)
            or any(len(row) != 24 or any(type(x) is not int or x <= 0 for x in row)
                   for r in runs for row in r)):
        raise ValueError("require the same sources, flags and 36 pairs per case")


def report(data):
    validate(data)
    print(data["system"], data["machine"], data["compiler"].splitlines()[0])
    print("| Workload | Reference µs | Candidate µs | Candidate / reference | Faster pairs |")
    print("|---|---:|---:|---:|---:|")
    for i, case in enumerate(CASES):
        times = [x for run in data["processes_ns"] for x in run[i]]
        old, new = times[::2], times[1::2]
        ratios = [b / a for a, b in zip(old, new)]
        print(f"| {case} | {median(old)/1000:,.2f} | {median(new)/1000:,.2f} | "
              f"{median(ratios):.3f} | {sum(x < 1 for x in ratios)}/36 |")


if __name__ == "__main__":
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    options = parser.add_mutually_exclusive_group(required=True)
    options.add_argument("--bench", action="store_true")
    options.add_argument("--report", type=Path)
    args = parser.parse_args()
    if args.bench:
        print(json.dumps(benchmark()))
    else:
        report(json.loads(args.report.read_text(encoding="utf-8")))
