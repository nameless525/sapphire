"""AK16 complete reads. Emit Darwin arm64 whole-child peak RSS samples as JSON.

python3 -ISB designs/tools/m7_recovery_peak.py > /tmp/recovery_peak.json
Each sample includes startup, libtest, the pinned input and one complete read.
"""
from hashlib import sha256
from itertools import permutations
import json
import os
from pathlib import Path
import subprocess
import sys
from tempfile import TemporaryDirectory, TemporaryFile


HERE = Path(__file__).resolve().parent / "experiments"
SOURCES = {
    "recovery.rs": "2ea3a79ba52bf189643aaf10dd67e23ae6372296505c121335890869a347c178",
    "recovery_view.rs": "d2c62eed0968200dd111e51566e079f0f489a194327a4489e0e0d425139bc7d3",
}
ARMS = ("rolling", "archive", "view", "phases")
CHECKSUMS = {"hit": 1574330671090775351, "depleted": 10247165780793390086,
             "uneven": 15953621744014182587}
TEST = "recovery_view::peak_read"

# Reuse the exact input construction in complete_read. In particular, never
# run verify_all or inspect a Packed value in a measured child.
PROBE = """
#[test]
fn peak_read() {
    let case = std::env::var("AK16_PEAK_CASE").unwrap();
    let arm = std::env::var("AK16_PEAK_ARM").unwrap();
    let (credit, uneven) = match case.as_str() {
        "hit" => (true, false),
        "depleted" => (false, false),
        "uneven" => (true, true),
        _ => panic!(),
    };
    let n = 1024;
    INPUT
    let run: fn(&Case) -> Sweep = match arm.as_str() {
        "rolling" => rolling,
        "archive" => archived,
        "view" => viewed,
        "phases" => phases,
        _ => panic!(),
    };
    let result = black_box(run(black_box(&c)));
    assert_eq!(result.rows, 9216);
    println!("{case} {arm} {} {}", result.rows, result.checksum);
}
"""


def build(work):
    for name, digest in SOURCES.items():
        data = (HERE / name).read_bytes()
        if sha256(data).hexdigest() != digest:
            raise ValueError(f"{name} differs from the complete-read experiment")
        (work / name).write_bytes(data)
    compiler = ["rustc", "--edition=2021", "-O", "-D", "warnings", "recovery.rs"]
    subprocess.run([*compiler, "--test", "-o", "tests"], cwd=work, check=True)
    env = os.environ.copy()
    env.pop("AK16_BENCHMARK_ROWS", None)
    report = subprocess.check_output([work / "tests"], env=env)
    if b"test result: ok. 12 passed; 0 failed; 0 ignored; 0 measured; 0 filtered out;" not in report:
        raise RuntimeError(report)
    subprocess.run([*compiler, "-o", "native"], cwd=work, check=True)
    subprocess.run([sys.executable, "-ISB", HERE.parent / "test_m7_recovery_native.py",
                    "--native", work / "native"], check=True, stdout=sys.stderr)

    view = work / "recovery_view.rs"
    source = view.read_text()
    start = source.index("let u = n as Time;", source.index("fn complete_read()"))
    end = source.index("let expected = verify_all(&c);", start)
    with view.open("a") as module:
        module.write(PROBE.replace("INPUT", source[start:end]))
    subprocess.run([*compiler, "--test", "-o", "probe"], cwd=work, check=True)
    return str(work / "probe")


def child(binary, case, arm):
    args = [binary, "--exact", TEST, "--show-output", "--test-threads=1"]
    env = dict(os.environ, AK16_PEAK_CASE=case, AK16_PEAK_ARM=arm)
    with TemporaryFile() as output:
        redirect = (os.POSIX_SPAWN_DUP2, output.fileno(), 1)
        pid = os.posix_spawn(binary, args, env, file_actions=[redirect])
        _, status, usage = os.wait4(pid, 0)
        output.seek(0)
        lines = output.read().decode().splitlines()
    expected = f"{case} {arm} 9216 {CHECKSUMS[case]}"
    if (os.waitstatus_to_exitcode(status) != 0 or usage.ru_maxrss <= 0
            or lines.count(f"test {TEST} ... ok") != 1 or lines.count(expected) != 1):
        raise RuntimeError(f"{case} {arm} status={status} output={lines!r}")
    return usage.ru_maxrss


def measure():
    system, _, release, _, machine = os.uname()
    if (system, machine) != ("Darwin", "arm64"):
        raise RuntimeError("requires Darwin arm64 with ru_maxrss in bytes")
    rustc = subprocess.check_output(["rustc", "--version"], text=True).strip()
    hashes = {**SOURCES, "m7_recovery_peak.py": sha256(Path(__file__).read_bytes()).hexdigest()}
    orders = list(permutations(ARMS))
    cases = {case: dict(checksum=value, rss_bytes={arm: [] for arm in ARMS})
             for case, value in CHECKSUMS.items()}
    with TemporaryDirectory() as directory:
        binary = build(Path(directory))
        for case in cases:
            for arm in ARMS:
                child(binary, case, arm)
        for order in orders:
            for case in cases:
                for arm in order:
                    cases[case]["rss_bytes"][arm].append(child(binary, case, arm))
    return dict(version=1, system=system, release=release, machine=machine, rustc=rustc,
                sha256=hashes, positions=1024, rows=9216, warmups_per_job=1,
                orders=orders, cases=cases)


if __name__ == "__main__":
    print(json.dumps(measure(), indent=2))
