#!/usr/bin/env python3
"""Build the retired packed contact-cache trial from the pinned offline archive."""
import argparse
import hashlib
import importlib.util
from itertools import permutations, product
import json
from pathlib import Path
import platform
import shlex
import shutil
from statistics import median
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
QUEUE = HERE.parent
D7 = QUEUE.parent
MODES = ("shared", "split", "packed")


def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def build(root, archive):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("requires macOS arm64")
    probe = load(D7 / "probe.py")
    with archive.open("rb") as stream:
        data = stream.read(19_474_041)
    if hashlib.sha256(data).hexdigest() != probe.SHA256:
        raise ValueError("Jolt archive SHA-256 mismatch")
    source = root / "source"
    source.mkdir()
    subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", source],
                   check=True, input=data, timeout=60)
    shutil.copy(D7 / "CMakeLists.txt", root)
    shutil.copy(QUEUE / "timing/bench.cpp", root / "control.cpp")
    shutil.copy(HERE / "bounds.cpp", root)
    (root / "queue").mkdir()
    shutil.copy(QUEUE / "queue.cpp", root / "queue")
    with (root / "CMakeLists.txt").open("a") as cmake:
        cmake.write("""
add_executable(bounds bounds.cpp)
target_compile_features(bounds PRIVATE cxx_std_17)
set_target_properties(bounds PROPERTIES CXX_EXTENSIONS OFF)
target_compile_options(bounds PRIVATE -fno-exceptions -fno-rtti -Wall -Werror -fno-access-control)
target_link_libraries(bounds PRIVATE Jolt)
""")

    def patch(path):
        subprocess.run(["git", "apply", path], cwd=source, check=True, timeout=15)

    for mode in (*MODES, "full"):
        if mode == "shared":
            patch(QUEUE / "lifetime.patch")
            patch(QUEUE / "stores.patch")
        if mode == "packed":
            patch(HERE / "packed.patch")
        if mode == "full":
            # All timed executables have already linked without test hooks.
            patch(QUEUE / "hooks.patch")
        out = root / mode
        extra = {"packed": "6", "full": "4294967295u"}.get(mode)
        flags = "-DM7_EXTRA_POINTS=" + extra if extra else ""
        subprocess.run([
            "cmake", "-S", root, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
            "-DCMAKE_CXX_COMPILER=/usr/bin/c++", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
            f"-DJOLT_SOURCE={source}", "-DGROUP_OPTIONS=ON", "-DM7_QUEUE_CONTROL=ON",
            f"-DM7_SEPARATE_STORES={int(mode != 'shared')}", "-DCMAKE_CXX_FLAGS=" + flags,
            *("-D" + x for x in probe.OPTIONS.split())
        ], check=True, timeout=60)
        required = {"-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                    "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64",
                    "-std=c++17", "-fno-rtti", "-fno-exceptions", "-O3", "-DNDEBUG"}
        for unit in json.loads((out / "compile_commands.json").read_text()):
            args = shlex.split(unit["command"])
            fp = [x for x in args if x.startswith(("-ffp-", "-ffast-math"))]
            points = [x for x in args if x.startswith("-DM7_EXTRA_POINTS")]
            if (fp[-2:] != ["-ffp-model=precise", "-ffp-contract=off"] or not required <= set(args)
                    or ("-DM7_SEPARATE_STORES" in args) != (mode != "shared")
                    or points != ([flags] if flags else [])):
                raise ValueError(f"unexpected flags for {unit['file']}")
        targets = ["queue_probe"] if mode == "full" else ["control"]
        if mode == "packed":
            targets.append("bounds")
        subprocess.run(["ninja", "-C", out, "-j4", "--quiet", *targets], check=True, timeout=420)
        for binary in ["Jolt/libJolt.a", *targets]:
            if probe.count_fused(out / binary):
                raise ValueError(f"fused instructions in {mode}/{binary}")
        if mode == "packed":
            subprocess.run([out / "bounds"], check=True, timeout=30)
        if mode == "full":
            queue_check = load(QUEUE / "check.py")
            ref = queue_check.reference()["separate"]
            actual = subprocess.check_output([out / "queue_probe"], timeout=30)
            ok, diff = queue_check.compare_traces(actual, ref)
            if not ok:
                raise ValueError(f"full extra-point trial disagrees with split queue capture: {diff[:4]}")
            print("80-row queue trace matched except queued/inline", flush=True)


def measure(root, timed):
    bench = load(QUEUE / "timing/check.py")
    bench.MODES = MODES
    cells = list(product(bench.SCENES, bench.WIDTHS))
    orders = list(permutations(MODES))

    def schedule():
        for i in range(bench.ROUNDS):
            for j in range(len(cells)):
                k = (i+j) % len(cells)
                for mode in orders[(i+k) % len(orders)]:
                    yield i, *cells[k], mode

    bench.schedule = schedule
    states = bench.verify(root)
    if {n: pair[0] for n, pair in states.items()} != {
        64: "8b146e7b555d9baf88d59648ff2d31d23e43e8d94e3e1db991b545b075996177",
        1024: "da11d159de68230b32137ae0f3a4ba6471ae38a949466dccd337fc57a2cb251d",
    }:
        raise ValueError("reference trajectory drift")
    if not timed:
        return
    groups = {}
    for i, n, w, mode, row in bench.capture(root, states):
        if len(row) != bench.TICKS or any(t <= 0 for t in row):
            raise ValueError("bad timer capture")
        groups.setdefault((n, w, mode), []).append(row)
    print("µs/update median and p95 [shared split packed], paired packed vs shared and vs split")
    for n, w in cells:
        samples = [groups[n, w, mode] for mode in MODES]
        stats = [bench.stats(rows) for rows in samples]
        delta = [median(100*(sum(b)/sum(a)-1) for a, b in zip(base, samples[-1]))
                 for base in samples[:-1]]
        print(n, w, *(f"{s[k]/1000:.2f}" for k in (0, 1) for s in stats),
              *(f"{d:+.2f}%" for d in delta))


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path, required=True)
    parser.add_argument("--time", action="store_true", help="also time matched solver updates")
    args = parser.parse_args()
    with tempfile.TemporaryDirectory(prefix="d7-packed-") as scratch:
        root = Path(scratch).resolve()
        build(root, args.archive)
        measure(root, args.time)


if __name__ == "__main__":
    main()
