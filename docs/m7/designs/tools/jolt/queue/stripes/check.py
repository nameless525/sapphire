#!/usr/bin/env python3
"""Replay striped cache timings or rebuild and verify all three native modes offline."""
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
MODES = ("shared", "split", "striped")


def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def schedule():
    orders = list(permutations(MODES))
    cells = list(product(bench.SCENES, bench.WIDTHS))
    for i in range(bench.ROUNDS):
        for j in range(len(cells)):
            k = (i + j) % len(cells)
            n, w = cells[k]
            for mode in orders[(i + k) % len(orders)]:
                yield i, n, w, mode


bench = load(QUEUE / "timing/check.py")
bench.MODES = MODES
bench.schedule = schedule
SOURCES = (*bench.SOURCES, "../stripes/stripes.patch")


def summary(rows):
    groups = {}
    plan = list(schedule())
    if len(rows) != len(plan):
        raise ValueError("incomplete capture")
    for (i, n, w, mode, times), expected in zip(rows, plan):
        if ((i, n, w, mode) != expected or len(times) != bench.TICKS
                or any(type(t) != int or not 0 < t < 20_000_000_000 for t in times)):
            raise ValueError(f"invalid row for {expected}")
        groups.setdefault((n, w, mode), []).append(times)
    print("µs/update per mode shared/split/striped. Median paired change and faster rounds, striped vs shared then split")
    print("   n   w          p50                      p95                shared          split")
    for n, w in product(bench.SCENES, bench.WIDTHS):
        samples = [groups[n, w, m] for m in MODES]
        stats = [bench.stats(x) for x in samples]
        cells = [" ".join(f"{s[q]/1e3:7.2f}" for s in stats) for q in (0, 1)]
        for control in samples[:2]:
            delta = [100 * (sum(b) / sum(a) - 1) for a, b in zip(control, samples[2])]
            cells.append(f"{median(delta):+7.2f}% {sum(d < 0 for d in delta):2}/{bench.ROUNDS}")
        print(f"{n:4} {w:3}", *cells)


def measure(root, timed=False, save=None):
    states = bench.verify(root)
    if {n: pair[0] for n, pair in states.items()} != {
        64: "8b146e7b555d9baf88d59648ff2d31d23e43e8d94e3e1db991b545b075996177",
        1024: "da11d159de68230b32137ae0f3a4ba6471ae38a949466dccd337fc57a2cb251d",
    }:
        raise ValueError("serial trajectory drift")
    if timed:
        rows = bench.capture(root, states)
        summary(rows)
        if save:
            with save.open("xb") as f:
                f.write(bench.pack(rows, bench.digests(SOURCES)))


def build(root, archive):
    probe = load(D7 / "probe.py")
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("requires macOS arm64")
    data = archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != probe.SHA256:
        raise ValueError("unexpected Jolt archive")
    source = root / "source"
    source.mkdir()
    subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", source], check=True, input=data)
    shutil.copy(D7 / "CMakeLists.txt", root)
    shutil.copy(QUEUE / "timing/bench.cpp", root / "control.cpp")
    (root / "queue").mkdir()
    shutil.copy(QUEUE / "queue.cpp", root / "queue")

    with (root / "CMakeLists.txt").open("a") as cmake:
        cmake.write("""
if(M7_CHECK_STRIPES)
    add_executable(bounds bounds.cpp)
    target_compile_features(bounds PRIVATE cxx_std_17)
    set_target_properties(bounds PROPERTIES CXX_EXTENSIONS OFF)
    target_compile_options(bounds PRIVATE -fno-exceptions -fno-rtti -Wall -Werror -fno-access-control)
    target_link_libraries(bounds PRIVATE Jolt)
endif()
""")
    shutil.copy(HERE / "bounds.cpp", root)

    def patch(path):
        subprocess.run(["git", "apply", path], cwd=source, check=True)

    patch(QUEUE / "lifetime.patch")
    patch(QUEUE / "stores.patch")
    patch(HERE / "stripes.patch")

    def compile_target(out, target):
        subprocess.run(["ninja", "-C", out, "-j4", "--quiet", target], check=True, timeout=420)
        for binary in (out / "Jolt/libJolt.a", out / target):
            if probe.count_fused(binary):
                raise ValueError(f"fused instructions in {binary}")

    for mode in MODES:
        out = root / mode
        striped = mode == "striped"
        split = mode != "shared"
        subprocess.run([
            "cmake", "-S", root, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
            "-DCMAKE_CXX_COMPILER=/usr/bin/c++", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
            f"-DJOLT_SOURCE={source}", "-DGROUP_OPTIONS=ON", "-DM7_QUEUE_CONTROL=ON",
            f"-DM7_SEPARATE_STORES={int(split)}", f"-DM7_CHECK_STRIPES={int(striped)}",
            "-DCMAKE_CXX_FLAGS=" + ("-DM7_STRIPED_STORES" if striped else ""),
            *("-D" + x for x in probe.OPTIONS.split())
        ], check=True)
        required = {"-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                    "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64",
                    "-std=c++17", "-fno-rtti", "-fno-exceptions", "-O3", "-DNDEBUG"}
        for unit in json.loads((out / "compile_commands.json").read_text()):
            args = shlex.split(unit["command"])
            fp = [x for x in args if x.startswith(("-ffp-", "-ffast-math"))]
            if (fp[-2:] != ["-ffp-model=precise", "-ffp-contract=off"] or not required <= set(args)
                    or ("-DM7_SEPARATE_STORES" in args) != split or ("-DM7_STRIPED_STORES" in args) != striped):
                raise ValueError(f"unexpected flags for {unit['file']}")
        compile_target(out, "control")
        if striped:
            compile_target(out, "bounds")
            subprocess.run([out / "bounds"], timeout=30, check=True)

    # The three independent timed executables have already linked without hooks.
    patch(QUEUE / "hooks.patch")
    out = root / "striped"
    compile_target(out, "queue_probe")
    queue_check = load(QUEUE / "check.py")
    expected = queue_check.reference()["separate"]
    for _ in range(3):
        actual = subprocess.check_output([out / "queue_probe"], timeout=30)
        ok, diff = queue_check.compare_traces(actual, expected)
        if not ok:
            raise ValueError(f"striped queue trace disagrees with separate stores: {diff[:4]}")
    print("Three 80-row queue runs matched except queued/inline", flush=True)


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path, help="local pinned JoltPhysics archive")
    parser.add_argument("--time", action="store_true", help="collect a new timing sweep after native checks")
    parser.add_argument("--save", type=Path, help="save fresh timings as a new .json.gz file")
    args = parser.parse_args()
    if args.time and not args.archive:
        parser.error("--time requires --archive")
    if args.save and (not args.time or args.save.exists()):
        parser.error("--save requires --time and a new path")

    for path, digest in {
        "stripes.patch": "044c0d7653c046eb3f1a6380f9207900737d14caeb46523a2166def93a912c68",
        "bounds.cpp": "af42d9f53e9acca2a873f3b78b692a745def08f548c6f63adb47f0496042c04d",
        "../queue.cpp": "f482d588ab025b49121e95d870ea0caf91b979e770a23725fcdc48e729eaa9f2",
        "../hooks.patch": "1275c71926cbe9a2d3659c7f4e49fe3d178f7eb045c4051a9cad9e001042bb20",
        "../lifetime.patch": "e7539d8c13f7d65eb74aef75e6e0719510f74fa20e514a0faa3deb4d859d3d28",
        "../stores.patch": "711c887fe9e53da793901f6814628d3bf25791e9130da333c4f1b5a31646498f",
        "../timing/check.py": "a8c5b5255e9c451d80d50b53917c4aeecd6d390f88d9ef0213df908ed01e7b2a",
        "../timing/bench.cpp": "50dc6ec42956d129241b5574aa050a8bbfb626667bade6fef99a45f1a379dc88",
        "../../CMakeLists.txt": "f923ef470529de3e3b36da6f46c48a27444b3fd11f47e8b71cf47cf595e231e9",
        "../../probe.py": "5ed9193aa850ea70ea568925e820a8d68b3ded72dc3b3b5f26fa05c1a16ac6f4",
        "capture.json.gz": "952a1bebf660a62b9ec461436970cf75d68e597a440d2c4d65b8b2c347f6b5ec",
        "repeat.json.gz": "6ab63460573fa3fafe7fc1bbe0af8dc8e33e9f1d2bfbfaa97f78c06c75a863bc",
    }.items():
        if hashlib.sha256((HERE / path).read_bytes()).hexdigest() != digest:
            raise ValueError(f"unexpected SHA-256 for {path}")
    for name in ("capture.json.gz", "repeat.json.gz"):
        print(name)
        summary(bench.unpack((HERE / name).read_bytes(), bench.digests(SOURCES)))
    if args.archive:
        with tempfile.TemporaryDirectory(prefix="d7-stripes-") as scratch:
            root = Path(scratch).resolve()
            build(root, args.archive)
            measure(root, args.time, args.save)


if __name__ == "__main__":
    main()
