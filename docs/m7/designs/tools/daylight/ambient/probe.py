"""Optional D39 clear-hemisphere irradiance trial. All build output stays off-tree."""
import argparse
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
if __package__:
    from .. import harness
else:
    sys.path.insert(0, str(HERE.parents[1]))
    from daylight import harness

ARMS = ("world_l2", "sun_l2", "low_orders", "endpoint", "rebased", "monomial")
HEADER = "width,height,round,slot,arm,batch,write_ns,encode_ns,submit_wait_ns,digest".split(",")
CASES = ((2560, 1440, 24), (1600, 740, 48))


def timings(stream):
    cases = (((w, h), n) for w, h, n in CASES)
    return harness.timings(stream, HEADER, cases, ARMS, warmup=12, measured=48)


def report(results, out):
    for (w, h), arms in results.items():
        print(f"{w}x{h}, 48 paired batches, us/frame", file=out)
        print("arm          write  encode    wait   total     p95    delta vs world    delta vs low   vs endpoint", file=out)
        for name, samples in arms.items():
            totals = sorted(sample[-1] for sample in samples)
            times = [median(column) for column in zip(*samples)] + [totals[45]]
            deltas = [median(a[-1]-b[-1] for a, b in zip(samples, arms[other]))
                      for other in ("world_l2", "low_orders", "endpoint")]
            print(f"{name:10}", " ".join(f"{t:7.2f}" for t in times),
                  " ".join(f"{v:+15.2f}" for v in deltas), file=out)


def prepare(root):
    src = harness.prepare(root)
    for file in ("project.rs", "nodes.rs", "checks.rs", "cpu.rs", "diffuse.wgsl"):
        shutil.copyfile(HERE / file, src / file)
    shutil.copyfile(HERE / "gpu.rs", src / "main.rs")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("quality", "cpu-bench", "capture", "bench", "report", "all"))
    mode = parser.parse_args().mode
    if mode == "report":
        report(timings(sys.stdin), sys.stdout)
        return
    gpu = mode in ("all", "capture", "bench")
    if gpu and sys.platform != "darwin":
        parser.error("capture and bench require a Metal adapter on macOS")
    with TemporaryDirectory(prefix="m7-irradiance-") as temp:
        root = Path(temp)
        prepare(root)
        if mode in ("quality", "cpu-bench", "all"):
            subprocess.run(["rustc", "--edition=2021", "-O", "-C", "llvm-args=-fp-contract=off",
                            "-C", "overflow-checks=yes", "-D", "warnings", "src/cpu.rs", "-o", "cpu"],
                           cwd=root, check=True)
            for name in (("quality", "cpu-bench") if mode == "all" else (mode,)):
                subprocess.run([root / "cpu", name], cwd=root, check=True)
        if gpu:
            binary = harness.build(root)
            if mode != "bench":
                subprocess.run([binary, "capture"], cwd=root, check=True)
            if mode != "capture":
                data = subprocess.check_output([binary, "bench"], cwd=root, text=True)
                result = timings(data.splitlines())
                if mode == "bench":
                    sys.stdout.write(data)
                report(result, sys.stderr if mode == "bench" else sys.stdout)


if __name__ == "__main__":
    main()
