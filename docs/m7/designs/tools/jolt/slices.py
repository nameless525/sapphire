#!/usr/bin/env python3
"""Offline D7 Apple Clang cross-compile control. No x86 code is executed.
Pass probe.py's pinned Jolt archive on macOS arm64 with Xcode, CMake and Ninja.
The x86 Darwin controls are compiler witnesses only, not shipping targets.
"""
import argparse
import hashlib
import json
from pathlib import Path
import platform
import re
import runpy
import shlex
import subprocess
import tempfile


HERE = Path(__file__).resolve().parent
TABLE = runpy.run_path(str(HERE.parent / "fp_gate/fused.py"))
HALF = """#include <Jolt/Jolt.h>
#include <Jolt/Math/HalfFloat.h>
auto as_half(float x) {
    using namespace JPH::HalfFloatConversion;
    return FromFloat<ROUND_TO_NEAREST>(x);
}
"""
BASE = {"__x86_64__", "__SSE4_1__", "__SSE4_2__", "__POPCNT__", "JPH_CPU_X86",
        "__SSE3__", "__SSSE3__", "JPH_DOUBLE_PRECISION",
        "JPH_USE_SSE4_1", "JPH_USE_SSE4_2", "JPH_CROSS_PLATFORM_DETERMINISTIC"}
FAST = {"__AVX__", "__AVX2__", "__BMI__", "__LZCNT__", "__F16C__", "JPH_USE_AVX",
        "JPH_USE_AVX2", "JPH_USE_TZCNT", "JPH_USE_LZCNT", "JPH_USE_F16C"}
FORBID = {"__AVX512F__", "__FMA__", "JPH_USE_FMADD", "JPH_USE_AVX512"}


def check(macros, asm, avx2, simulator):
    expected = BASE | (FAST if avx2 else set())
    bad = (expected - macros) | (macros & (FORBID if avx2 else FORBID | FAST))
    if bad:
        raise ValueError(f"unexpected ISA defines: {sorted(bad)}")
    versions = re.findall(r"(?m)^[ \t]*\.build_version\b(.*)$", asm)
    target = r"iossimulator,\s*26" if simulator else r"macos,\s*14"
    if len(versions) != 1 or not re.fullmatch(
            r"\s*" + target + r",\s*0(?:,\s*0)?(?:\s+sdk_version\s+\d+(?:,\s*\d+){1,2})?\s*", versions[0]):
        raise ValueError("wrong SDK target or deployment version")
    # Macro checks cannot catch inline instructions, local target overrides,
    # or libm FMA helper thunks (`callq fmaf` / `jmpq *fmaf@GOTPCREL(%rip)`).
    code = [line.strip() for line in asm.splitlines() if line.startswith((" ", "\t"))]
    code = [line for line in code if line and not line.startswith((".", "#"))]
    if any(TABLE["X86"].match(line) for line in code):
        raise ValueError("unexpected fused instruction")
    if any(TABLE["LIBM"].search(line) for line in code):
        raise ValueError("unexpected libm fma thunk")
    if not re.search(r"(?m)^\s*retq\b", asm) or bool(re.search(r"(?m)^\s*vcvtps2ph\b", asm)) != avx2:
        raise ValueError("unexpected half conversion")


def configure(root, options, name, avx2, f16c, simulator=False):
    out = root / name
    target = root / f"{name}.cmake"
    target.write_text("set(CMAKE_SYSTEM_NAME " + ("iOS" if simulator else "Darwin") + ")\n"
                      "set(CMAKE_SYSTEM_PROCESSOR x86_64)\n")
    switches = dict(SSE4_1=True, SSE4_2=True, AVX=avx2, AVX2=avx2, LZCNT=avx2, TZCNT=avx2,
                    F16C=f16c, AVX512=False, FMADD=False)
    subprocess.run(["cmake", "-S", HERE, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
                    "-DCMAKE_CXX_COMPILER=/usr/bin/c++", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
                    "-DCMAKE_DISABLE_PRECOMPILE_HEADERS=ON", f"-DCMAKE_TOOLCHAIN_FILE={target}",
                    "-DCMAKE_OSX_ARCHITECTURES=x86_64", "-DGROUP_OPTIONS=ON", f"-DJOLT_SOURCE={root / 'source'}",
                    "-DCMAKE_OSX_SYSROOT=" + ("iphonesimulator" if simulator else "macosx"),
                    "-DCMAKE_OSX_DEPLOYMENT_TARGET=" + ("26.0" if simulator else "14.0"),
                    *("-D" + option for option in options.split()),
                    *(f"-DUSE_{key}={'ON' if value else 'OFF'}" for key, value in switches.items())], check=True)
    commands = json.loads((out / "compile_commands.json").read_text())
    for path in (root / "source/Jolt/Physics/PhysicsSystem.cpp", HERE / "control.cpp"):
        unit, = [row for row in commands if Path(row["file"]).resolve() == path]
        args = shlex.split(unit["command"])
        if args[-4] != "-o" or args[-2:] != ["-c", unit["file"]]:
            raise ValueError("unrecognized CMake compile command")
        # Reuse each real target's options and replace only its input and output.
        def compile_half(*mode):
            result = subprocess.run([*args[:-4], "-g0", "-x", "c++", *mode, "-"],
                                    cwd=unit["directory"], input=HALF, stdout=subprocess.PIPE,
                                    text=True, check=True)
            return result.stdout
        defines = set(re.findall(r"^#define (\w+)", compile_half("-E", "-dM"), re.M))
        asm = compile_half("-S", "-o", "-")
        check(defines, asm, avx2, simulator)
        print(name, path.name, "vcvtps2ph" if avx2 else "fallback", flush=True)


def self_test():
    """Offline negative-control verification for FMA opcodes and libm fma/fmaf thunks."""
    ok_asm = ".build_version macos, 14, 0\n\tmulss %xmm1, %xmm0\n\taddss %xmm2, %xmm0\n\tretq\n"
    check(BASE, ok_asm, False, False)
    TABLE["self_test"]()
    bad = [f"\t{op} %xmm2, %xmm1, %xmm0\n" for op in TABLE["FUSED_X86"]]
    bad += [f"\t{line}\n" for line in TABLE["HELPERS"]]
    for bad_insn in bad:
        try:
            check(BASE, ".build_version macos, 14, 0\n" + bad_insn + "\tretq\n", False, False)
        except ValueError:
            continue
        raise AssertionError(f"slices.py missed forbidden sequence: {bad_insn.strip()}")
    print(f"slices.py self-test passed ({len(bad)} fused opcodes and libm fma references caught)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", nargs="?", type=Path)
    parser.add_argument("--self-test", action="store_true", help="verify FMA & libm thunk scanner offline")
    args = parser.parse_args()
    if args.self_test:
        self_test()
        return
    if args.archive is None:
        parser.error("archive path required unless --self-test is passed")
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        parser.error("requires Darwin arm64")
    pin = runpy.run_path(str(HERE / "probe.py"))
    with args.archive.open("rb") as stream:
        data = stream.read(19_474_041)  # One byte beyond the pinned archive.
    if hashlib.sha256(data).hexdigest() != pin["SHA256"]:
        parser.error("Jolt source archive SHA-256 mismatch")
    with tempfile.TemporaryDirectory(prefix="jolt-slices-") as scratch:
        root = Path(scratch).resolve()
        (root / "source").mkdir()
        subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", root / "source"], input=data, check=True)
        configure(root, pin["OPTIONS"], "simulator", False, False, simulator=True)
        configure(root, pin["OPTIONS"], "avx2-f16c-off-control", True, False)
        configure(root, pin["OPTIONS"], "avx2-explicit", True, True)


if __name__ == "__main__":
    main()
