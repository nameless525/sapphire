#!/usr/bin/env python3
"""Offline matched D7 contact store updates. See README.md for capture format."""
import argparse
import gzip
import hashlib
import json
from pathlib import Path
import platform
import runpy
import shlex
import shutil
from statistics import median
import subprocess
import sys
import tempfile

HERE = Path(__file__).resolve().parent
D7 = HERE.parents[1]
SCENES = (64, 1024)
WIDTHS = (1, 2, 4, 8)
MODES = ("shared", "split")
ROUNDS = 12
TICKS = 96
WARM = 24


def build(root, archive):
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("requires macOS arm64")
    probe = runpy.run_path(str(D7 / "probe.py"))
    with archive.open("rb") as f:
        data = f.read(19_474_041)
    if hashlib.sha256(data).hexdigest() != probe["SHA256"]:
        raise ValueError("Jolt archive SHA-256 mismatch")
    shutil.copy(D7 / "CMakeLists.txt", root)
    shutil.copy(HERE / "bench.cpp", root / "control.cpp")
    source = root / "source"
    source.mkdir()
    subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", source],
                   check=True, input=data, timeout=60)
    for patch in ("lifetime.patch", "stores.patch"):
        subprocess.run(["patch", "-p1", "-F0", "-i", HERE.parent / patch],
                       check=True, cwd=source, timeout=10)
    for mode in MODES:
        out = root / mode
        define = "-DM7_SEPARATE_STORES"
        subprocess.run(["cmake", "-S", root, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
                        "-DCMAKE_CXX_COMPILER=/usr/bin/c++", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
                        f"-DJOLT_SOURCE={source}", "-DGROUP_OPTIONS=1",
                        "-DCMAKE_CXX_FLAGS=" + (define if mode == "split" else ""),
                        *("-D" + opt for opt in probe["OPTIONS"].split())], check=True, timeout=60)
        required = {"-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                    "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64",
                    "-std=c++17", "-fno-rtti", "-fno-exceptions", "-O3", "-DNDEBUG"}
        files = set()
        for unit in json.loads((out / "compile_commands.json").read_text()):
            files.add(Path(unit["file"]).resolve())
            args = shlex.split(unit["command"])
            fp = [arg for arg in args if arg.startswith(("-ffp-", "-ffast-math"))]
            if (fp[-2:] != ["-ffp-model=precise", "-ffp-contract=off"] or not required <= set(args)
                    or (define in args) != (mode == "split")):
                raise ValueError(f"unexpected flags for {unit['file']}")
        if not {root / "control.cpp", source / "Jolt/Physics/PhysicsSystem.cpp"} <= files:
            raise ValueError("missing compile command")
        subprocess.run(["ninja", "-C", out, "-j4", "--quiet", "control"], check=True, timeout=420)
        # Bound the probe's disassembly and checks along with the rest of the build.
        subprocess.run([sys.executable, "-ISB", "-c",
                        "import runpy,sys; count=runpy.run_path(sys.argv[1])['count_fused']; "
                        "sys.exit(int(any(count(p) for p in sys.argv[2:])))",
                        D7 / "probe.py", out / "Jolt/libJolt.a", out / "control"], check=True, timeout=60)


def run(root, mode, scene, width, timed):
    output = root / "state.bin"
    values = subprocess.check_output([root / mode / "control", str(width), str(scene), str(WARM),
                                      str(TICKS), "time" if timed else "check", output],
                                     cwd=root, timeout=20, text=True)
    return output.read_bytes(), list(map(int, values.split()))


def verify(root):
    states = {}
    for scene in SCENES:
        ref, _ = run(root, "shared", scene, 0, False)
        pos = 0
        for _ in range(WARM + TICKS):
            start = pos
            size = int.from_bytes(ref[pos:pos+4], "little")
            pos += 4 + size
            if size == 0 or pos > len(ref):
                raise ValueError("truncated state")
        if pos != len(ref):
            raise ValueError("excess state data")
        for width in (0, *WIDTHS):
            for mode in MODES:
                if mode == "shared" and width == 0:
                    continue
                if run(root, mode, scene, width, False)[0] != ref:
                    raise ValueError(f"state mismatch in {mode} {scene=} {width=}")
        digest = hashlib.sha256(ref).hexdigest()
        print(f"{scene} pairs, {WARM + TICKS} exact states per variant, serial and {WIDTHS}: {digest}", flush=True)
        states[scene] = digest, ref[start:]
    return states


def schedule():
    cells = [(n, w) for n in SCENES for w in WIDTHS]
    for i in range(ROUNDS):
        for j in range(len(cells)):
            k = (i + j) % len(cells)
            n, w = cells[k]
            for mode in (MODES[::-1] if (i + k) % 2 else MODES):
                yield i, n, w, mode


def capture(root, states):
    rows = []
    for i, scene, width, mode in schedule():
        final, times = run(root, mode, scene, width, True)
        if final != states[scene][1]:
            raise ValueError(f"timed final state mismatch in {mode} {scene=} {width=} round {i}")
        rows.append([i, scene, width, mode, times])
    return rows


def stats(group):
    ticks = sorted(t for row in group for t in row)
    p95, p99 = [ticks[(p * len(ticks) - 1) // 100] for p in (95, 99)]
    return median(ticks), p95, p99, ticks[-1]


def summary(rows):
    groups = {}
    plan = list(schedule())
    if len(rows) != len(plan):
        raise ValueError("incomplete capture")
    for (i, n, w, mode, times), expected in zip(rows, plan):
        if ((i, n, w, mode) != expected or len(times) != TICKS
                or any(type(t) != int or not 0 < t < 20_000_000_000 for t in times)):
            raise ValueError(f"invalid sample at {expected}")
        groups.setdefault((n, w, mode), []).append(times)
    print("µs/update, shared and split at median, p95, p99 and max. Paired median cost change, split wins")
    print("pairs width     p50             p95             p99              max           change     wins")
    slower = 0
    for scene in SCENES:
        for width in WIDTHS:
            a, b = [groups[scene, width, mode] for mode in MODES]
            delta = [100 * (sum(y) / sum(x) - 1) for x, y in zip(a, b)]
            slower += sum(x > 0 for x in delta)
            costs = [f"{x/1000:7.2f} {y/1000:7.2f}" for x, y in zip(stats(a), stats(b))]
            print(f"{scene:4} {width:3}", *costs, f"{median(delta):+7.2f}%    {sum(x < 0 for x in delta):2}/{ROUNDS}")
    print(f"Split slower in {slower}/{len(rows)//2} paired rounds")


def pack(rows, sources):
    """Keep the digests of the timed sources with the rows, so a later pin cannot hide a mismatch."""
    return gzip.compress(json.dumps({"sources": sources, "rows": rows}, separators=(",", ":")).encode(), mtime=0)


def unpack(raw, sources):
    """Return the rows. Report whether they came from the current sources."""
    data = json.loads(gzip.decompress(raw))
    if isinstance(data, list):
        print("no source digests, timed the retired single-write queue")
        return data
    if data["sources"] != sources:
        raise ValueError("capture came from other sources")
    return data["rows"]


SOURCES = ("bench.cpp", "../lifetime.patch", "../stores.patch", "../../CMakeLists.txt", "../../probe.py")


def digests(names):
    return {name: hashlib.sha256((HERE / name).read_bytes()).hexdigest() for name in names}


def main():
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path, help="rebuild both variants and verify trajectories")
    parser.add_argument("--time", action="store_true", help="also run fresh interleaved measurements")
    parser.add_argument("--save", type=Path, help="write fresh .json.gz to a new file")
    args = parser.parse_args()
    if args.time and not args.archive:
        parser.error("--time requires --archive")
    if args.save and (not args.time or args.save.exists()):
        parser.error("--save requires --time and a new path")

    for name, digest in {
        "bench.cpp": "50dc6ec42956d129241b5574aa050a8bbfb626667bade6fef99a45f1a379dc88",
        "../lifetime.patch": "e7539d8c13f7d65eb74aef75e6e0719510f74fa20e514a0faa3deb4d859d3d28",
        "../stores.patch": "711c887fe9e53da793901f6814628d3bf25791e9130da333c4f1b5a31646498f",
        "../../CMakeLists.txt": "f923ef470529de3e3b36da6f46c48a27444b3fd11f47e8b71cf47cf595e231e9",
        "../../probe.py": "5ed9193aa850ea70ea568925e820a8d68b3ded72dc3b3b5f26fa05c1a16ac6f4",
        "capture.json.gz": "fdbfabacc429e4cb873eec33966b01fc34e0250bd9434ee91ac944627fa91bd6",
        "repeat.json.gz": "3ccce3ec6a5a4e8b6fd65cce2ffa0fab0bd932f82fec5ac6b8c0ca6ccd6368cf",
    }.items():
        if hashlib.sha256((HERE / name).read_bytes()).hexdigest() != digest:
            raise ValueError(f"SHA-256 mismatch for {name}")
    for name in ("capture.json.gz", "repeat.json.gz"):
        print(name)
        summary(unpack((HERE / name).read_bytes(), digests(SOURCES)))
    if args.archive:
        with tempfile.TemporaryDirectory(prefix="d7-stores-") as scratch:
            root = Path(scratch).resolve()
            build(root, args.archive)
            states = verify(root)
            if {n: digest for n, (digest, _) in states.items()} != {
                64: "8b146e7b555d9baf88d59648ff2d31d23e43e8d94e3e1db991b545b075996177",
                1024: "da11d159de68230b32137ae0f3a4ba6471ae38a949466dccd337fc57a2cb251d",
            }:
                raise ValueError("trajectory disagrees with saved run")
            if args.time:
                rows = capture(root, states)
                print("Fresh capture")
                summary(rows)
                if args.save:
                    with args.save.open("xb") as f:
                        f.write(pack(rows, digests(SOURCES)))


if __name__ == "__main__":
    main()
