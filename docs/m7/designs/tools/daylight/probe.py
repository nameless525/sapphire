"""Optional M7 Metal experiment. Build off-tree using the kit's cached, locked backend."""
import argparse
from pathlib import Path
import shutil
from statistics import median
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent
if __package__:
    from . import harness
else:
    sys.path.insert(0, str(HERE.parent))
    from daylight import harness

ARMS = ("original", "fast_sun", "remap", "abc", "dual", "dual_pack", "floor_pack", "air_remap", "air", "air_pack")
CASES = ((2560, 1440, True), (1600, 740, True), (512, 288, True), (2560, 1440, False), (1600, 740, False))
HEADER = "width,height,dynamic,round,slot,arm,batch,setup_ns,encode_ns,submit_wait_ns,digest".split(",")


def timings(stream):
    cases = ((key, 24 if key[0] == 2560 else 48) for key in CASES)
    return harness.timings(stream, HEADER, cases, ARMS, warmup=20)


def report(results, output):
    for (w, h, dynamic), arms in results.items():
        print(f"{w}x{h} {'dynamic' if dynamic else 'held'}, {4 * len(ARMS)} paired batches, us/frame", file=output)
        print("arm             setup  encode    wait   total     p95  vs original   wins vs remap", file=output)
        for name, samples in arms.items():
            totals = sorted(s[-1] for s in samples)
            p95 = totals[(95 * len(samples) - 1) // 100]
            times = [median(column) for column in zip(*samples)] + [p95]
            vs_original = median(a[-1] / b[-1] - 1 for a, b in zip(samples, arms["original"]))
            control = "air_remap" if name.startswith("air") else "remap"
            wins = sum(a[-1] < b[-1] for a, b in zip(samples, arms[control]))
            print(f'{name:12}', " ".join(f"{t:7.2f}" for t in times),
                  f"{vs_original:10.1%} {wins:12}", file=output)


def prepare(root):
    src = harness.prepare(root)
    for file in ("sky.wgsl", "main.rs", "score.rs"):
        shutil.copyfile(HERE / file, src / file)
    with (src / "r8.rs").open("a", encoding="utf-8") as f:
        f.write("\npub(crate) fn exact(h:f32,e:f32,az:f32,s:f32)->[f32;3] { hillaire_raymarch(h,e,az,s,16) }\n")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("mode", choices=("all", "quality", "flight", "bench", "report"))
    args = parser.parse_args()
    if args.mode == "report":
        report(timings(sys.stdin), sys.stdout)
        return
    if sys.platform != "darwin":
        parser.error("a Metal adapter on macOS is required for device runs")
    with TemporaryDirectory(prefix="m7-daylight-") as temp:
        root = Path(temp)
        prepare(root)
        binary = harness.build(root)
        for mode in (("quality", "flight", "bench") if args.mode == "all" else (args.mode,)):
            if mode != "bench":
                subprocess.run([binary, mode], cwd=root, check=True)
                continue
            csv_text = subprocess.check_output([binary, mode], cwd=root, text=True)
            results = timings(csv_text.splitlines())
            if args.mode == "bench":
                sys.stdout.write(csv_text)
            report(results, sys.stderr if args.mode == "bench" else sys.stdout)


if __name__ == "__main__":
    main()
