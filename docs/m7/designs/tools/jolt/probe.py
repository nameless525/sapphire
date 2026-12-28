#!/usr/bin/env python3
"""Offline D7 control for macOS arm64, Xcode, CMake >= 3.22, Ninja and Python >= 3.9.
Pass the unmodified .tar.gz from
https://codeload.github.com/jrouwe/JoltPhysics/tar.gz/cf16769bb0ede9c45d57d06068ff0689e9702f5c
The negative control must expose fused instructions. This is a standalone
archive and fixture check. It does not certify the patched engine or SDKs.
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
SHA256 = "4a6b3fed152fd0fa3d9a855f0e8ed06e74ecd5fa1021ae2e1fc3249c30d769bd"
OPTIONS = """
DOUBLE_PRECISION=ON CROSS_PLATFORM_DETERMINISTIC=ON OBJECT_LAYER_BITS=64
DISABLE_CUSTOM_ALLOCATOR=OFF ENABLE_OBJECT_STREAM=OFF USE_STATIC_MSVC_RUNTIME_LIBRARY=OFF
INTERPROCEDURAL_OPTIMIZATION=OFF CPP_EXCEPTIONS_ENABLED=OFF CPP_RTTI_ENABLED=OFF
ENABLE_INSTALL=OFF BUILD_SHARED_LIBS=OFF JPH_BUILD_SHARED_LIBS=OFF OVERRIDE_CXX_FLAGS=OFF
JPH_USE_DX12=OFF JPH_USE_VK=OFF JPH_USE_MTL=OFF JPH_USE_CPU_COMPUTE=OFF
DEBUG_RENDERER_IN_DEBUG_AND_RELEASE=OFF DEBUG_RENDERER_IN_DISTRIBUTION=OFF
PROFILER_IN_DEBUG_AND_RELEASE=OFF PROFILER_IN_DISTRIBUTION=OFF FLOATING_POINT_EXCEPTIONS_ENABLED=OFF
"""
TABLE = runpy.run_path(str(HERE.parent / "fp_gate/fused.py"))
FUSED, FMA_RELOC = TABLE["ARM64"], TABLE["LIBM"]
FMA_THUNK = re.compile(r"^[ \t]*[a-f\d]+:[ \t]+(?:bl?|adrp|ldr)\s.*?" + FMA_RELOC.pattern, re.M)


def count_fused(path):
    result = subprocess.run(["xcrun", "llvm-objdump", "--mcpu=apple-m1", "-h", "-d",
                             "--disassemble-zeroes", "--no-show-raw-insn", path],
                            capture_output=True, text=True, check=True)
    asm = result.stdout
    sizes = re.findall(r"^\s*\d+\s+\S+\s+([a-f\d]+)\s+[a-f\d]+\s+TEXT$", asm, re.M)
    ops = re.findall(r"^[ \t]*[a-f\d]+:[ \t]+(\S+)", asm, re.M)
    # Every arm64 instruction takes four bytes. Include linker stubs.
    if (result.stderr or "ret" not in ops or sum(int(s, 16) for s in sizes) != 4 * len(ops)
            or any(op.startswith((".", "<")) or op in ("unknown", "invalid") for op in ops)):
        raise RuntimeError(f"Unexpected disassembly for {path}")
    fused = sum(bool(FUSED.match(op)) for op in ops) + len(FMA_THUNK.findall(asm))
    # Static archives (.a) hold unlinked .o members whose external bl targets live in
    # relocation tables / undefined symbols rather than resolved stub names.
    if Path(path).suffix == ".a":
        relocs = subprocess.run(["xcrun", "llvm-objdump", "-r", path],
                                capture_output=True, text=True, check=True)
        fused += len(FMA_RELOC.findall(relocs.stdout))
    return fused


def build(root, grouped):
    out = root / ("ordered" if grouped else "negative")
    subprocess.run(["cmake", "-S", HERE, "-B", out, "-G", "Ninja", "-DCMAKE_BUILD_TYPE=Release",
                    "-DCMAKE_CXX_COMPILER=/usr/bin/c++", "-DCMAKE_EXPORT_COMPILE_COMMANDS=ON",
                    f"-DJOLT_SOURCE={root / 'source'}", f"-DGROUP_OPTIONS={int(grouped)}",
                    *("-D" + option for option in OPTIONS.split())], check=True)
    subprocess.run(["ninja", "-C", out, "-j4", "--quiet", "control"], check=True)
    commands = json.loads((out / "compile_commands.json").read_text())
    required = {root / "source/Jolt/Physics/PhysicsSystem.cpp", HERE / "control.cpp"}
    if not required <= {Path(unit["file"]).resolve() for unit in commands}:
        raise RuntimeError("Missing Jolt or fixture compile command")
    expected = ["-ffp-model=precise", "-ffp-contract=off"]
    for unit in commands:
        args = shlex.split(unit["command"])
        fp = [arg for arg in args if arg.startswith(("-ffp-", "-ffast-math"))]
        flags = expected if grouped or Path(unit["file"]).name == "control.cpp" else expected[::-1]
        required_flags = {"-DJPH_CACHE_LINE_SIZE=128", "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
                          "-DJPH_DOUBLE_PRECISION", "-DJPH_OBJECT_LAYER_BITS=64",
                          "-std=c++17", "-fno-rtti", "-fno-exceptions", "-O3", "-DNDEBUG"}
        if fp[-2:] != flags or not required_flags <= set(args):
            raise RuntimeError(f"Unexpected flags: {unit['command']}")
        if Path(unit["file"]).resolve() in required:
            print(out.name, unit["command"], flush=True)
    counts = [count_fused(out / name) for name in ("Jolt/libJolt.a", "control")]
    print(out.name, "fused archive=%d linked=%d" % tuple(counts), flush=True)
    if any(bool(count) == grouped for count in counts):
        raise RuntimeError("Unexpected fused instruction control")
    samples = out / "samples.bin"
    subprocess.run([out / "control", samples], check=True)
    return samples.read_bytes()


def compare(negative, ordered):
    # 64 bodies, 1,000 ticks, 64 bytes per sample in each profile.
    if len(negative) != 3 * 64000 * 64 or len(negative) != len(ordered):
        raise RuntimeError("Incomplete trajectory")
    for profile, c in enumerate((128, 512, 1024)):
        start = profile * 64000 * 64
        indices = [i for i in range(start, start + 64000 * 64, 64)
                   if negative[i:i+64] != ordered[i:i+64]]
        if not indices:
            raise RuntimeError(f"Expected the negative control to perturb C={c}")
        tick, body = divmod((indices[0] - start) // 64, 64)
        print(f"C={c} cross-build differing samples={len(indices)}/64000 "
              f"first tick={tick+1} body={body+1} (1-based)")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("archive", type=Path)
    args = parser.parse_args()
    if (platform.system(), platform.machine()) != ("Darwin", "arm64"):
        parser.error("requires Darwin arm64")
    data = args.archive.read_bytes()
    if hashlib.sha256(data).hexdigest() != SHA256:
        parser.error("Jolt source archive SHA-256 mismatch")
    for tool in ("/usr/bin/c++", "cmake", "ninja"):
        subprocess.run([tool, "--version"], check=True)
    with tempfile.TemporaryDirectory(prefix="jolt-d7-") as scratch:
        root = Path(scratch).resolve()
        (root / "source").mkdir()
        subprocess.run(["tar", "-xzf", "-", "--strip-components=1", "-C", root / "source"], input=data, check=True)
        compare(build(root, False), build(root, True))


if __name__ == "__main__":
    main()
