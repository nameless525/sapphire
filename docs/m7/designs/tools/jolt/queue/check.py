#!/usr/bin/env python3
"""Check D7 queue controls and memory orders, or rebuild both native captures from a local archive."""
import argparse
from hashlib import sha256
import importlib.util
import json
import os
from pathlib import Path
import platform
import re
import shlex
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
PATCHES = ("lifetime", "hooks", "stores")
# Clang 21 warns that -ffp-contract=off changes -ffp-model=precise, and Jolt builds with -Werror.
TSAN = "-fsanitize=thread -Wno-overriding-option"
HASH = {
    "shared": "00fe1e39ee1acf7529e9b51e28ffdfa19cea6a2958bb8d420288f0132a7ec086",
    "separate": "4a97a89d3008f675ff6e1d6d1650a12d0e9f95018661f664d40e8546808b798c",
}


def mask(row):
    """Return a row without its queued and inline counts, which depend on the thread schedule.

    stress: 8,192 pairs from one batch (hot) or one batch per job (even). miss: 1,024 pairs from one batch.
    A producer can always fill its own queue once, so the queued count has a lower bound. A pair is either
    queued or run inline. One worker has only one schedule.
    """
    fields = row.decode("ascii").split()
    if fields[0] == "stress":
        width, depth, total, at = int(fields[1]), int(fields[3]), 8192, 4
        producers = width if fields[2] == "even" else 1
    elif fields[0] == "miss":
        width, depth, total, at, producers = int(fields[1]), 1024, 1024, 2, 1
    else:
        return row
    queued, inline = map(int, fields[at:at+2])
    least = min(total, producers * (depth // width))
    if queued + inline != total or inline < 0 or queued < least or (width == 1 and queued != least):
        raise ValueError(f"impossible queued and inline counts in {row}")
    fields[at:at+2] = "*", "*"
    return " ".join(fields).encode("ascii")


def reference():
    results = {}
    for name, digest in HASH.items():
        raw = (HERE / (name + ".txt")).read_bytes()
        if sha256(raw).hexdigest() != digest:
            raise ValueError(f"unexpected {name} capture")
        results[name] = raw
    # 50 stress runs, 14 common profiles, 5 production miss rows,
    # 5 body cache refusal rows and 2 two-step handoffs must match.
    a, b = (set(map(mask, data.splitlines())) for data in results.values())
    if (len(a), len(b), len(a & b)) != (89, 80, 76):
        raise ValueError("unexpected trial coverage")
    return results


def compare_traces(actual, expected):
    """Compare fresh queue_probe output with a capture, byte for byte except what mask() removes."""
    act_lines = actual.splitlines()
    exp_lines = expected.splitlines()
    if len(act_lines) != len(exp_lines):
        return False, [f"line count {len(act_lines)} != {len(exp_lines)}"]
    diffs = []
    for idx, (al, el) in enumerate(zip(act_lines, exp_lines), 1):
        try:
            if mask(al) == mask(el):
                continue
        except (ValueError, IndexError) as exc:
            al = str(exc)
        diffs.append((idx, el, al))
    return not diffs, diffs


def load(path):
    spec = importlib.util.spec_from_file_location(path.stem, path)
    module = importlib.util.module_from_spec(spec)
    spec.loader.exec_module(module)
    return module


def unpack(archive, d, patches):
    """Extract the pinned archive, apply patches in order and return (probe module, source)."""
    probe = load(HERE.parent / "probe.py")
    archive = archive.resolve(strict=True)
    if sha256(archive.read_bytes()).hexdigest() != probe.SHA256:
        raise ValueError("unexpected Jolt archive")
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        raise ValueError("this capture needs a macOS arm64 host")
    src = Path(d) / "source"
    src.mkdir()
    subprocess.run(["tar", "-xzf", archive, "--strip-components", "1", "-C", src], check=True)
    for patch in patches:
        subprocess.run(["git", "apply", HERE / (patch + ".patch")], cwd=src, check=True)
    return probe, src


def build(probe, src, out, separated, sanitizer=None, extra="", fixtures=()):
    """Build the hooked probe in the D7 profile, or only the library and the named fixtures, which run without
    any hook. sanitizer is a C++ compiler with a working ThreadSanitizer. Return the programs."""
    sanitize = sanitizer is not None
    subprocess.run([
        "cmake", "-S", probe.HERE, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
        f"-DCMAKE_CXX_COMPILER={sanitizer or '/usr/bin/c++'}", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
        *(["-DCMAKE_OSX_SYSROOT=macosx"] if sanitize else []),
        "-DCMAKE_CXX_FLAGS=" + " ".join([extra, *([TSAN] if sanitize else [])]).strip(),
        f"-DJOLT_SOURCE={src}", "-DGROUP_OPTIONS=ON", "-DM7_QUEUE_CONTROL=ON",
        f"-DM7_SEPARATE_STORES={int(separated)}", *("-D" + x for x in probe.OPTIONS.split())
    ], check=True)
    subprocess.run(["ninja", "-C", out, "-j3", "--quiet", "Jolt" if fixtures else "queue_probe"], check=True)
    commands = json.loads((out / "compile_commands.json").read_text())
    for unit in commands:
        args = shlex.split(unit["command"])
        fp = [a for a in args if a.startswith(("-ffp-", "-ffast-math"))]
        if (fp[-2:] != ["-ffp-model=precise", "-ffp-contract=off"] or not set(extra.split()) <= set(args)
                or ("-DM7_SEPARATE_STORES" in args) != separated or ("-fsanitize=thread" in args) != sanitize):
            raise ValueError(f"compile profile drift in {unit['file']}")
    unit, = [u for u in commands if Path(u["file"]).name == "control.cpp"]
    args = shlex.split(unit["command"])
    programs = [out / Path(name).stem for name in fixtures] or [out / "queue_probe"]
    for name, exe in zip(fixtures, programs):
        subprocess.run([*args[:args.index("-o")], HERE / name, out / "Jolt/libJolt.a", "-o", exe], check=True)
    for artifact in (out / "Jolt/libJolt.a", *programs):
        if probe.count_fused(artifact):
            raise ValueError(f"fused instructions in {artifact}")
    return programs


def run(archive, repeats, expected, save=None):
    with tempfile.TemporaryDirectory() as d:
        probe, src = unpack(archive, d, PATCHES)
        for name, result in expected.items():
            exe, = build(probe, src, Path(d) / name, name == "separate")
            for trial in range(repeats):
                actual = subprocess.run([exe], stdout=subprocess.PIPE, timeout=30, check=True).stdout
                ok, diff = compare_traces(actual, result)
                if not ok:
                    raise ValueError(f"{name} trace drift on repetition {trial + 1}: {diff[:4]}")
            print(f"{name}: {repeats} runs, {len(result.splitlines())} rows each, matched except queued/inline", flush=True)
            if save:
                with (save / (name + ".txt")).open("xb") as out:
                    out.write(actual)
    # Without hooks. A missing order gives some runs another state than one thread, so relaxed.patch must fail.
    for name, patches in (("slot reuse", ()), ("slot reuse with relaxed orders", ("relaxed",))):
        with tempfile.TemporaryDirectory() as d:
            probe, src = unpack(archive, d, ("lifetime", "stores", *patches))
            reuse, = build(probe, src, Path(d) / "out", False, fixtures=("reuse.cpp",))
            failed = sum(subprocess.run([reuse, "8", "8"], stderr=subprocess.DEVNULL, timeout=30).returncode != 0
                         for trial in range(100))
        if bool(failed) != bool(patches):
            raise ValueError(f"{name}: {failed} of 100 runs failed")
        print(f"{name}: width 8, {failed} of 100 runs differ from one thread", flush=True)


def races(report):
    """Return the innermost functions of both accesses for each ThreadSanitizer report."""
    def name(frame):
        while "(" in frame:
            frame, previous = re.sub(r"\([^()]*\)", "", frame), frame
            if frame == previous:
                break
        return frame.split("::")[-1].split()[0]
    return [" / ".join(map(name, re.findall(r"(?mi)^  .*\b(?:read|write) of size \d+ at .*\n    #0 (.+)$", block)))
            for block in report.split("WARNING: ThreadSanitizer: ")[1:]]


def sanitizer(scratch):
    """Return the first C++ compiler whose ThreadSanitizer reports a known race on this system.
    The runtime of an older Xcode stops with a signal on a newer macOS, also for an empty program."""
    source, exe = Path(scratch) / "race.cpp", Path(scratch) / "race"
    source.write_text("#include <thread>\nint x;\nint main() { std::thread a([] { ++x; }), b([] { ++x; });"
                      " a.join(); b.join(); }\n")
    sdk = subprocess.check_output(["xcrun", "--sdk", "macosx", "--show-sdk-path"], text=True).strip()
    for cxx in ("/usr/bin/c++", "/Library/Developer/CommandLineTools/usr/bin/c++"):
        if not Path(cxx).exists() or subprocess.run([cxx, "-isysroot", sdk, "-std=c++17", *TSAN.split(),
                                                     source, "-o", exe]).returncode:
            continue
        done = subprocess.run([exe], capture_output=True)
        if b"WARNING: ThreadSanitizer: data race" in done.stderr:
            version = subprocess.check_output([cxx, "--version"], text=True).splitlines()[0]
            print(f"ThreadSanitizer of {cxx}, {version}", flush=True)
            return cxx
    raise ValueError("no installed compiler has a ThreadSanitizer that works on this system")


def sanitize(archive, repeats, expected):
    """The atomic ring must have no report. plain.patch removes its atomic slots and must have one, with the
    hooks and without them. This finds a race on a slot. It cannot find a missing order: see run() and orders.py."""
    env = dict(os.environ, TSAN_OPTIONS="halt_on_error=0 exitcode=0 history_size=4")

    def launch(command):
        done = subprocess.run(command, capture_output=True, timeout=1200, env=env, check=True)
        return done.stdout, races(done.stderr.decode("utf-8", "replace"))

    ring = [(name, PATCHES, name != "shared", "") for name in expected]
    ring.append(("striped", (*PATCHES, "stripes/stripes"), True, "-DM7_STRIPED_STORES"))
    ring += [(name + " plain", (*PATCHES, "plain"), name != "shared", "") for name in expected]
    with tempfile.TemporaryDirectory() as d:
        cxx = sanitizer(d)
    for name, patches, separated, extra in ring:
        control = "plain" in patches
        result = expected["separate" if separated else "shared"]
        with tempfile.TemporaryDirectory() as d:
            probe, src = unpack(archive, d, patches)
            exe, = build(probe, src, Path(d) / "out", separated, cxx, extra)
            found = []
            for trial in range(repeats):
                stdout, reports = launch([exe])
                ok, diff = compare_traces(stdout, result)
                if not ok:
                    raise ValueError(f"{name} trace drift under ThreadSanitizer: {diff[:4]}")
                if bool(reports) != control or set(reports) - {"AddHit / copy", "copy / AddHit"}:
                    raise ValueError(f"{name}: {len(reports)} reports {sorted(set(reports))[:4]}")
                found.append(len(reports))
        print(f"tsan {name}: {repeats} runs, {len(result.splitlines())} rows each, "
              + (f"reports {found}, all between AddHit and copy" if control else "no report"), flush=True)
    for name, separated in (("shared", False), ("separate", True)):
        with tempfile.TemporaryDirectory() as d:
            probe, src = unpack(archive, d, ("lifetime", "stores"))
            exe, reuse = build(probe, src, Path(d) / "out", separated, cxx, fixtures=("timing/bench.cpp", "reuse.cpp"))
            states = Path(d) / "states"
            for count in ("64", "1024"):
                reference = None
                for width in ("0", "2", "4", "8"):
                    for trial in range(repeats if width != "0" else 1):
                        _, reports = launch([exe, width, count, "0", "120", "check", states])
                        data = states.read_bytes()
                        reference = reference or data
                        if reports or data != reference:
                            raise ValueError(f"{name} without hooks, width {width}: {reports[:4]} or another state")
            for width in ("2", "3", "4", "8"):
                for trial in range(repeats):
                    _, reports = launch([reuse, width, "8"])
                    if reports:
                        raise ValueError(f"{name} slot reuse, width {width}: {reports[:4]}")
        print(f"tsan {name} without hooks: 64 and 1,024 contacts, widths 2, 4 and 8, {repeats} runs of 120 steps, "
              "states equal to one thread, no report", flush=True)
        print(f"tsan {name} slot reuse without hooks: widths 2, 3, 4 and 8, {repeats} runs of 8 steps, "
              "states equal to one thread, no report", flush=True)
        with tempfile.TemporaryDirectory() as d:
            probe, src = unpack(archive, d, ("lifetime", "stores", "plain"))
            reuse, = build(probe, src, Path(d) / "out", separated, cxx, fixtures=("reuse.cpp",))
            found = []
            for width in ("4", "8"):  # A losing reader needs a producer and two more threads.
                for trial in range(repeats):
                    _, reports = launch([reuse, width, "8"])
                    if not reports or set(reports) - {"AddHit / JobFindCollisions", "JobFindCollisions / AddHit"}:
                        raise ValueError(f"{name} plain slot reuse, width {width}: {sorted(set(reports))[:4]}")
                    found.append(len(reports))
        print(f"tsan {name} plain slot reuse without hooks: widths 4 and 8, {repeats} runs of 8 steps, "
              f"reports {found}, all between AddHit and JobFindCollisions", flush=True)


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    parser.add_argument("--archive", type=Path, help="local pinned JoltPhysics archive for native runs")
    parser.add_argument("--repeats", type=int, help="fresh processes per configuration (default 2)")
    parser.add_argument("--tsan", action="store_true", help="build and run under ThreadSanitizer instead")
    parser.add_argument("--save", type=Path, help="existing directory for the last output of each configuration")
    args = parser.parse_args(argv)
    if (args.tsan or args.save) and not args.archive or args.tsan and args.save:
        parser.error("--tsan and --save need --archive and exclude each other")
    if args.repeats is not None and (not args.archive or args.repeats < 1):
        parser.error("--repeats needs --archive and a positive count")
    expected = reference()
    print("D7 queue records: 89 shared, 80 separate, 76 identical rows.")
    print("\n".join(load(HERE / "orders.py").verify()))
    if args.archive:
        if args.tsan:
            sanitize(args.archive, args.repeats or 2, expected)
        else:
            run(args.archive, args.repeats or 2, expected, args.save)


if __name__ == "__main__":
    main()
