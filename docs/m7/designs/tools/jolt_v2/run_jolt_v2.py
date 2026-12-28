#!/usr/bin/env python3
"""Build, 0-FMA-audit, and run the real upstream Jolt 5.7.0 C++17 + Rust FFI suite (J1..J6).

Builds strictly inside --build-dir or a TemporaryDirectory (ZERO build artifacts left in workspace).
Enforces:
  - D7 ABI flags: -DJPH_DOUBLE_PRECISION -DJPH_CROSS_PLATFORM_DETERMINISTIC
    -DJPH_OBJECT_LAYER_BITS=64 -DJPH_CACHE_LINE_SIZE=128 -fno-lto -ffp-model=precise -ffp-contract=off
  - The four result patches of ../jolt/patches, compiled from copies and linked before libJolt.a
  - Real non-inlined Rust <-> C++ extern "C" FFI boundary (-C lto=off + -fno-lto)
  - 0 FMA instructions verified via otool -tV / objdump -d across bridge objects, Rust object,
    the patched objects and libJolt.a, with the opcode table that fp_gate/ uses (fp_gate/fused.py)
  - 0 _fma/_fmaf/fma/fmaf external call relocations verified via llvm-objdump -r / objdump -r / nm -u
  - The same two scans of one compiled control with a fused opcode and a libm fma call must both
    report it, so a scan that reads the wrong column cannot report zero
  - jolt_v2_pure_check.cpp (the rules that need no Jolt) builds and passes
  - Cross-process D-01 determinism: executes compiled binary twice in independent OS processes
    and asserts identical overall_state_digest and per-workload digests.

Exit code: 0 correct, 1 correctness failure, 2 bad argument. A saving is a label in the JSON and
never changes the exit code.
"""
from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import platform
import runpy
import shutil
import subprocess
import sys
from tempfile import TemporaryDirectory

HERE = Path(__file__).resolve().parent

FUSED = runpy.run_path(str(HERE.parent / "fp_gate" / "fused.py"))
FUSED["self_test"]()
ARM64_FMA_RE = FUSED["ARM64"]
X86_FMA_RE = FUSED["X86"]
FMA_RELOC_RE = FUSED["LIBM"]

# One fused operation and one call to libm. The optimizer cannot fold either away.
FUSED_CONTROL = """#if defined(__x86_64__)
#include <immintrin.h>
float fused(float a, float b, float c) {
    return _mm_cvtss_f32(_mm_fmadd_ss(_mm_set_ss(a), _mm_set_ss(b), _mm_set_ss(c)));
}
#else
float fused(float a, float b, float c) { return __builtin_fmaf(a, b, c); }
#endif
extern double fma(double, double, double);
double called(double a, double b, double c) { return fma(a, b, c); }
"""


def find_rustc() -> str:
    found = shutil.which("rustc")
    if found:
        return found
    fallback = Path.home() / ".cargo" / "bin" / "rustc"
    if fallback.is_file():
        return str(fallback)
    raise FileNotFoundError("rustc not found in PATH or ~/.cargo/bin")


def find_cxx() -> str:
    for cand in (os.environ.get("CXX") or "clang++", "clang++", "c++", "g++"):
        found = shutil.which(cand)
        if found:
            return found
    raise FileNotFoundError("C++17 compiler (clang++/c++) not found")


def count_fused_lines(disassembly: str, pattern, type_hashes: bool = False) -> int:
    """Count fused opcodes. The opcode is the first word after the first tab: `ADDRESS<tab>OPCODE ...`.

    GNU objdump puts the raw bytes in that column unless it gets --no-show-raw-insn.
    `type_hashes`: UndefinedBehaviorSanitizer puts a marker word and a type hash, both data, in front of
    each function. The hash can look like any opcode, so the one word after the marker is not counted.
    """
    hits = 0
    after_marker = False
    for line in disassembly.splitlines():
        words = line.split("\t", 1)[1].split() if "\t" in line else []
        if words and pattern.fullmatch(words[0]) and not after_marker:
            hits += 1
        after_marker = type_hashes and words == [".long", "0xc105cafe"]
    return hits


def count_fma_instructions(binary_or_obj: Path, type_hashes: bool = False) -> int:
    arch = platform.machine().lower()
    pat = ARM64_FMA_RE if arch in ("arm64", "aarch64") else X86_FMA_RE
    if sys.platform == "darwin" and shutil.which("otool"):
        cmd = ["otool", "-tV", str(binary_or_obj)]
    elif shutil.which("objdump"):
        cmd = ["objdump", "-d", "--no-show-raw-insn", str(binary_or_obj)]
    else:
        raise FileNotFoundError("Neither otool nor objdump found for 0-FMA verification")

    res = subprocess.run(cmd, capture_output=True, text=True, check=True, timeout=120)
    return count_fused_lines(res.stdout, pat, type_hashes)


def count_fma_relocations(binary_or_obj: Path) -> int:
    """Check object files and static archives for external _fma/_fmaf/fma/fmaf call relocations."""
    tool = shutil.which("llvm-objdump") or shutil.which("objdump")
    hits = 0
    if tool:
        res = subprocess.run([tool, "-r", str(binary_or_obj)], capture_output=True, text=True, check=True, timeout=120)
        for line in res.stdout.splitlines():
            if FMA_RELOC_RE.search(line):
                hits += 1
    nm = shutil.which("nm")
    if nm:
        res_nm = subprocess.run([nm, "-u", str(binary_or_obj)], capture_output=True, text=True, check=True, timeout=120)
        for line in res_nm.stdout.splitlines():
            sym = line.strip().split()[-1] if line.strip() else ""
            if FMA_RELOC_RE.fullmatch(sym):
                hits += 1
    return hits


def check_fma_scans(cxx: str, build_dir: Path) -> dict:
    """Both scans must find the control. A scan that cannot see it proves nothing about the rest."""
    source, obj = build_dir / "fused_control.c", build_dir / "fused_control.o"
    source.write_text(FUSED_CONTROL, encoding="utf-8")
    flags = ["-mfma"] if platform.machine().lower() in ("x86_64", "amd64") else []
    subprocess.run(
        [cxx, "-x", "c", "-std=c11", "-O2", "-fno-builtin-fma", *flags, "-c", str(source), "-o", str(obj)],
        check=True, timeout=60,
    )
    return {"opcodes": count_fma_instructions(obj), "relocations": count_fma_relocations(obj)}


# The archive named by --jolt-lib must be built with the same flags. RTTI is off, so the vptr check
# cannot run. A finding stops the program, and the run fails.
SANITIZERS = {
    "address": ["-fsanitize=address,undefined", "-fno-sanitize=vptr", "-fno-sanitize-recover=all", "-fno-omit-frame-pointer", "-g"],
    "thread": ["-fsanitize=thread", "-fno-omit-frame-pointer", "-g"],
}


# A clean program must finish and one with a fault must be reported. A sanitizer runtime that is older
# than the system can hang or crash before main(), and then says nothing about the code.
SANITIZER_CONTROL = """#include <thread>
#include <vector>
int shared;
int main(int argc, char **) {
    std::vector<int> three(3);
    volatile int at = argc > 1 ? 3 : 0;
    const int value = three.data()[at];
    if (argc > 1) {
        std::thread a([] { ++shared; }), b([] { ++shared; });
        a.join();
        b.join();
    }
    return value == 0x5AFE ? 1 : 0;
}
"""


def check_sanitizer(cxx: str, build_dir: Path, sanitize: list[str]) -> None:
    source, exe = build_dir / "sanitizer_control.cpp", build_dir / "sanitizer_control"
    source.write_text(SANITIZER_CONTROL, encoding="utf-8")
    subprocess.run([cxx, "-std=c++17", "-O1", "-pthread", *sanitize, str(source), "-o", str(exe)], check=True, timeout=120)
    try:
        clean = subprocess.run([str(exe)], capture_output=True, text=True, timeout=60)
        fault = subprocess.run([str(exe), "fault"], capture_output=True, text=True, timeout=60)
    except subprocess.TimeoutExpired:
        raise RuntimeError(f"the {sanitize[0]} runtime of {cxx} hangs on this system; set CXX to a newer clang++") from None
    if clean.returncode != 0 or fault.returncode == 0 or "Sanitizer" not in fault.stderr:
        raise RuntimeError(f"the {sanitize[0]} runtime of {cxx} does not work here (clean {clean.returncode}, fault {fault.returncode}); set CXX to a newer clang++")


def run_pure_check(cxx: str, build_dir: Path, sanitize: list[str] | None = None) -> int:
    """Build and run the check program for the rules that need no Jolt type."""
    exe = build_dir / "jolt_v2_pure_check"
    subprocess.run(
        [cxx, "-std=c++17", "-O2", "-ffp-contract=off", "-Wall", "-Wextra", "-Werror", "-pthread", *(sanitize or []),
         str(HERE / "jolt_v2_pure_check.cpp"), "-o", str(exe)],
        check=True, timeout=180,
    )
    res = subprocess.run([str(exe)], capture_output=True, text=True, timeout=1800 if sanitize else 300)
    if res.returncode != 0:
        print(res.stdout + res.stderr, file=sys.stderr)
    return res.returncode


# The four result patches of ../jolt/patches. Restore points need them: with stock Jolt a result can depend on the order
# in which the broadphase reports bodies, and that order depends on earlier steps, which no saved state holds.
PATCH_DIR = HERE.parent / "jolt" / "patches"
RESULT_PATCHES = {
    "character-tie": "Jolt/Physics/Character/CharacterVirtual.cpp",
    "query-bounds": "Jolt/Physics/Collision/NarrowPhaseQuery.cpp",
    "wheel-tie": "Jolt/Physics/Vehicle/VehicleCollisionTester.cpp",
    "ccd-tie": "Jolt/Physics/PhysicsSystem.cpp",
}


def compile_cpp(cxx: str, source: Path, build_dir: Path, jolt_src: Path, sanitize: list[str] | None = None, limit: int = 600) -> Path:
    """Compile one file with the D7 flags. The flags are in the order in which a later one wins."""
    out = build_dir / f"{source.stem}.o"
    subprocess.run([
        cxx,
        "-DJPH_CACHE_LINE_SIZE=128",
        "-DJPH_CROSS_PLATFORM_DETERMINISTIC",
        "-DJPH_DOUBLE_PRECISION",
        "-DJPH_OBJECT_LAYER_BITS=64",
        f"-I{jolt_src}",
        f"-I{HERE}",
        "-O3",
        "-DNDEBUG",
        "-std=c++17",
        "-fno-rtti",
        "-fno-exceptions",
        "-fno-lto",
        "-faligned-allocation",
        "-pthread",
        "-ffp-model=precise",
        "-ffp-contract=off",  # after -ffp-model, so that it wins; newer clang warns about the pair
        "-Wall",
        "-Wextra",
        "-Werror",
        "-Wno-unknown-warning-option",
        "-Wno-overriding-option",
        *(sanitize or []),
        "-c", str(source), "-o", str(out),
    ], check=True, timeout=limit)
    return out


def compile_patched_jolt(cxx: str, build_dir: Path, jolt_src: Path, sanitize: list[str] | None = None, limit: int = 600) -> dict[str, Path]:
    """Apply each result patch to a copy of its file and compile it. The objects are linked before libJolt.a, whose own
    copies of these files are then not used. --jolt-src and --jolt-lib stay stock and are not changed."""
    root = build_dir / "patched"
    shutil.rmtree(root, ignore_errors=True)
    objects = {}
    for name, file in RESULT_PATCHES.items():
        target = root / file
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copyfile(jolt_src / file, target)
        # Outside a repository, git apply works on plain files and refuses any fuzz
        subprocess.run(["git", "apply", str(PATCH_DIR / f"{name}.patch")], cwd=root, check=True, timeout=60,
                       env=dict(os.environ, GIT_CEILING_DIRECTORIES=str(build_dir.resolve())))
        if target.read_bytes() == (jolt_src / file).read_bytes():
            raise RuntimeError(f"{name}.patch changed nothing")
        objects[name] = compile_cpp(cxx, target, build_dir, jolt_src, sanitize, limit)
    return objects


def link_cpp(cxx: str, exe: Path, objects: list[Path], jolt_lib: Path) -> None:
    subprocess.run([cxx, *map(str, objects), str(jolt_lib), *(["-framework", "Foundation"] if sys.platform == "darwin" else ["-pthread"]), "-o", str(exe)],
                   check=True, timeout=180)


def build_and_run(
    jolt_src: Path,
    jolt_lib: Path,
    build_dir: Path | None = None,
    out_json: Path | None = None,
    audit_libjolt_fma: bool = True,
    sanitize: str | None = None,
    only: str | None = None,
    note: str | None = None,
) -> dict:
    if not (jolt_src / "Jolt" / "Jolt.h").is_file():
        raise FileNotFoundError(f"Jolt headers not found under {jolt_src}")
    if not jolt_lib.is_file():
        raise FileNotFoundError(f"libJolt.a not found at {jolt_lib}")

    cxx = find_cxx()
    rustc = find_rustc()
    ar = shutil.which("ar") or "/usr/bin/ar"
    san = SANITIZERS[sanitize] if sanitize else []
    sdk = os.environ.get("SDKROOT")
    if san and sdk:
        # A clang from a package can name another SDK in its configuration, and brings libc++ headers
        # that the system library does not match: take both from the SDK that the caller names.
        san = [*san, "-isysroot", sdk, "-nostdinc++", "-isystem", str(Path(sdk) / "usr/include/c++/v1")]
    limit = 3600 if sanitize else 600

    def _exec_in(bdir: Path) -> dict:
        bdir.mkdir(parents=True, exist_ok=True)
        bridge_a = bdir / "libjolt_v2_bridge.a"
        rust_o = bdir / "jolt_v2_ffi_rust.o"
        exe = bdir / "jolt_v2_ffi"

        bench_o = compile_cpp(cxx, HERE / "jolt_v2_bench.cpp", bdir, jolt_src, san, limit)
        rollback_o = compile_cpp(cxx, HERE / "jolt_v2_rollback.cpp", bdir, jolt_src, san, limit)
        patched = compile_patched_jolt(cxx, bdir, jolt_src, san, limit)
        if bridge_a.exists():
            bridge_a.unlink()
        subprocess.run([ar, "rcs", str(bridge_a), str(bench_o), str(rollback_o)], check=True, timeout=60)

        rust_common = [
            rustc,
            "--edition=2021",
            "-O",
            "-C",
            "lto=off",
            "-C",
            "llvm-args=-fp-contract=off",
            "-D",
            "warnings",
        ]
        if platform.machine().lower() in ("x86_64", "amd64"):
            rust_common.extend(["-C", "target-feature=-fma"])

        subprocess.run(
            [*rust_common, "--emit=obj", str(HERE / "jolt_v2_ffi.rs"), "-o", str(rust_o)],
            check=True,
            timeout=120,
        )

        cxx_stdlib = "c++" if sys.platform == "darwin" else "stdc++"
        link_cmd = [
            *rust_common,
            str(HERE / "jolt_v2_ffi.rs"),
            "-L",
            f"native={bdir}",
            "-L",
            f"native={jolt_lib.parent}",
            "-l",
            "static=jolt_v2_bridge",
            "-l",
            f"static={jolt_lib.stem.removeprefix('lib')}",
            "-l",
            cxx_stdlib,
            *(arg for obj in patched.values() for arg in ("-C", f"link-arg={obj}")),
            # rustc passes -nodefaultlibs, and then clang leaves its sanitizer runtime out
            *(["-C", "linker=" + cxx, "-C", "default-linker-libraries=yes", "-C", "link-arg=" + san[0]] if san else []),
            # rustc does not hand SDKROOT on to another linker
            *(["-C", "link-args=-isysroot " + sdk] if san and sdk else []),
            "-o",
            str(exe),
        ]
        subprocess.run(link_cmd, check=True, timeout=180)

        if san:
            check_sanitizer(cxx, bdir, san)
        pure_check_rc = run_pure_check(cxx, bdir, san)

        # Zero-FMA disassembly + relocation/symbol audit across every object & libJolt.a
        control = check_fma_scans(cxx, bdir)
        scans_work = control["opcodes"] > 0 and control["relocations"] > 0
        fma_bench = count_fma_instructions(bench_o, bool(san))
        fma_rollback = count_fma_instructions(rollback_o, bool(san))
        fma_patched = sum(count_fma_instructions(obj, bool(san)) for obj in patched.values())
        fma_rust = count_fma_instructions(rust_o, bool(san))
        fma_jolt = count_fma_instructions(jolt_lib, bool(san)) if audit_libjolt_fma else 0

        reloc_bench = count_fma_relocations(bench_o)
        reloc_rollback = count_fma_relocations(rollback_o)
        reloc_patched = sum(count_fma_relocations(obj) for obj in patched.values())
        reloc_rust = count_fma_relocations(rust_o)
        reloc_jolt = count_fma_relocations(jolt_lib) if audit_libjolt_fma else 0

        total_fma = fma_bench + fma_rollback + fma_patched + fma_rust + fma_jolt
        total_fma_relocs = reloc_bench + reloc_rollback + reloc_patched + reloc_rust + reloc_jolt

        # Execute twice in independent OS processes to verify D-01 cross-process determinism
        command = [str(exe), "--json", *(["--only", only] if only else [])]
        r1 = subprocess.run(command, capture_output=True, text=True, timeout=limit)
        sys.stderr.write(r1.stderr)
        if not r1.stdout.strip().startswith("{"):
            raise RuntimeError(f"jolt_v2_ffi run 1 failed (rc={r1.returncode}):\n{r1.stderr}\n{r1.stdout}")
        d1 = json.loads(r1.stdout)

        r2 = subprocess.run(command, capture_output=True, text=True, timeout=limit)
        if not r2.stdout.strip().startswith("{"):
            raise RuntimeError(f"jolt_v2_ffi run 2 failed (rc={r2.returncode}):\n{r2.stderr}\n{r2.stdout}")
        d2 = json.loads(r2.stdout)

        cross_proc_det = d1["overall_state_digest"] == d2["overall_state_digest"] and all(
            w1["digest"] == w2["digest"] for w1, w2 in zip(d1["workloads"], d2["workloads"])
        )

        d1["fma_audit"] = {
            "tool": "otool -tV + objdump -r + nm -u" if sys.platform == "darwin" else "objdump -d --no-show-raw-insn + objdump -r + nm -u",
            "arch": platform.machine(),
            "jolt_v2_bench_o_fma": fma_bench,
            "jolt_v2_rollback_o_fma": fma_rollback,
            "patched_jolt_o_fma": fma_patched,
            "jolt_v2_ffi_rust_o_fma": fma_rust,
            "libjolt_a_fma": fma_jolt,
            "total_fma": total_fma,
            "jolt_v2_bench_o_relocs": reloc_bench,
            "jolt_v2_rollback_o_relocs": reloc_rollback,
            "patched_jolt_o_relocs": reloc_patched,
            "jolt_v2_ffi_rust_o_relocs": reloc_rust,
            "libjolt_a_relocs": reloc_jolt,
            "total_fma_relocs": total_fma_relocs,
            "control_opcodes_found": control["opcodes"],
            "control_relocs_found": control["relocations"],
            "libjolt_a_scanned": audit_libjolt_fma,
            "passed": (scans_work and total_fma == 0 and total_fma_relocs == 0),
        }
        d1["cross_process_determinism"] = {
            "run1_digest": d1["overall_state_digest"],
            "run2_digest": d2["overall_state_digest"],
            "passed": cross_proc_det,
        }
        d1["result_patches"] = sorted(patched)
        d1["pure_check_passed"] = pure_check_rc == 0
        d1["sanitizer"] = " ".join(san[:1]) or None
        d1["host"] = f"{platform.system()} {platform.release()} {platform.machine()}"
        d1["note"] = note
        # Correctness only. Savings are labels.
        d1["all_passed"] = bool(
            d1["all_passed"]
            and d2["all_passed"]
            and r1.returncode == 0
            and r2.returncode == 0
            and pure_check_rc == 0
            and d1["fma_audit"]["passed"]
            and cross_proc_det
            and d1["total_steady_allocs"] == 0
        )
        return d1

    if build_dir is not None:
        result = _exec_in(build_dir)
    else:
        with TemporaryDirectory(prefix="sapphire_jolt_v2_build_") as td:
            result = _exec_in(Path(td))

    if out_json is not None:
        out_json.parent.mkdir(parents=True, exist_ok=True)
        out_json.write_text(json.dumps(result, indent=2) + "\n", encoding="utf-8")

    return result


def main(argv: list[str] | None = None) -> int:
    ap = argparse.ArgumentParser(description="Build and run Sapphire M7 Jolt 5.7.0 v2 suite (J1..J6)")
    ap.add_argument("--jolt-src", type=Path, default=os.environ.get("SAPPHIRE_JOLT_SRC"))
    ap.add_argument("--jolt-lib", type=Path, default=os.environ.get("SAPPHIRE_JOLT_LIB"))
    ap.add_argument("--build-dir", type=Path, default=None, help="Optional persistent build dir (outside workspace)")
    ap.add_argument("--out", type=Path, default=None, help="Optional JSON output path")
    ap.add_argument("--skip-libjolt-fma", action="store_true", help="Skip scanning libJolt.a for FMA (still scans v2 objs)")
    ap.add_argument("--sanitize", choices=sorted(SANITIZERS), help="address (with undefined) or thread; build libJolt.a with the same flags")
    ap.add_argument("--only", choices=[f"J{i}" for i in range(1, 7)], help="Run one workload")
    ap.add_argument("--note", help="Text kept in the JSON: machine, date, Jolt commit, load")
    args = ap.parse_args(argv)

    if not args.jolt_src or not args.jolt_lib:
        ap.error("--jolt-src and --jolt-lib (or SAPPHIRE_JOLT_SRC / SAPPHIRE_JOLT_LIB) are required")

    result = build_and_run(
        jolt_src=Path(args.jolt_src),
        jolt_lib=Path(args.jolt_lib),
        build_dir=args.build_dir,
        out_json=args.out,
        audit_libjolt_fma=not args.skip_libjolt_fma,
        sanitize=args.sanitize,
        only=args.only,
        note=args.note,
    )
    print(json.dumps(result, indent=2))
    return 0 if result["all_passed"] else 1


if __name__ == "__main__":
    raise SystemExit(main())
