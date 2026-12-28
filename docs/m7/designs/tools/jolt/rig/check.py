#!/usr/bin/env python3
"""Run the optional two-link control with a local ordered D7 build or pinned source archive."""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import runpy
import shlex
import subprocess
import tempfile

HERE = Path(__file__).resolve().parent
FLAGS = ("-DJPH_CACHE_LINE_SIZE=128 -DJPH_CROSS_PLATFORM_DETERMINISTIC -DJPH_DOUBLE_PRECISION "
         "-DJPH_OBJECT_LAYER_BITS=64 -O3 -DNDEBUG -std=c++17 -fno-rtti -fno-exceptions").split()
FP = ["-ffp-model=precise", "-ffp-contract=off"]


def headers(build):
    units = json.loads((build / "compile_commands.json").read_text())
    roots = {}
    for unit in units:
        path = Path(unit["file"])
        if path.name in ("MassProperties.cpp", "Ragdoll.cpp"):
            args = shlex.split(unit["command"])
            fp = [arg for arg in args if arg.startswith(("-ffp-", "-ffast-math"))]
            if not set(FLAGS) <= set(args) or fp[-2:] != FP:
                raise ValueError(f"expected ordered D7 flags for {path}")
            roots[path.name] = path.parents[3]
    if len(roots) != 2 or len(set(roots.values())) != 1:
        raise ValueError("missing or inconsistent Jolt sources in compile_commands.json")
    return roots["Ragdoll.cpp"]


def main(argv=None):
    parser = argparse.ArgumentParser(description=__doc__, allow_abbrev=False)
    source = parser.add_mutually_exclusive_group(required=True)
    source.add_argument("--build", type=Path, help="trusted ordered build with compile_commands.json")
    source.add_argument("--archive", type=Path, help="unmodified Jolt 5.7.0 tar.gz")
    args = parser.parse_args(argv)
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        parser.error("requires macOS arm64")
    probe = runpy.run_path(str(HERE.parent / "probe.py"))
    with tempfile.TemporaryDirectory(prefix="jolt-rig-") as scratch:
        root = Path(scratch).resolve()
        build = args.build
        if args.archive:
            data = args.archive.read_bytes()
            if hashlib.sha256(data).hexdigest() != probe["SHA256"]:
                parser.error("Jolt archive SHA-256 mismatch")
            (root / "source").mkdir()
            subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", root / "source"],
                           input=data, check=True)
            probe["build"](root, True)
            build = root / "ordered"
        exe = root / "split"
        subprocess.run(["/usr/bin/c++", *FLAGS, "-I", headers(build), "-Wall", "-Werror",
                        "-faligned-allocation", "-pthread", *FP, HERE / "split.cpp",
                        build / "Jolt/libJolt.a", "-o", exe], check=True)
        if probe["count_fused"](exe):
            raise ValueError("fused instruction found")
        subprocess.run([exe], check=True)


if __name__ == "__main__":
    try:
        main()
    except (OSError, ValueError, subprocess.CalledProcessError) as exc:
        raise SystemExit(str(exc)) from exc
