"""Offline ED14 codegen controls. Scans full emitted assembly for fused ops and libm FMA thunks."""
import os
from pathlib import Path
import re
import runpy
import subprocess
import tempfile


SOURCE = Path(__file__).resolve().with_name("control.rs")
RUSTC = ["rustup", "run", "1.99.0", "rustc"]
TARGETS = (
    "aarch64-apple-darwin", "aarch64-apple-ios", "aarch64-linux-android",
    "x86_64-pc-windows-msvc", "x86_64-unknown-linux-gnu",
)
LTO = ("off", "fat", "thin")
ENV = dict(os.environ, RUSTUP_AUTO_INSTALL="0", MACOSX_DEPLOYMENT_TARGET="14.0",
           IPHONEOS_DEPLOYMENT_TARGET="26.0")

# ARM and x86-64 fused opcodes, plus the libm helper left by mul_add() under -Ctarget-feature=-fma.
_TABLE = runpy.run_path(str(SOURCE.with_name("fused.py")))
ARM64_FUSED, X86_FUSED, FMA_THUNK = _TABLE["ARM64"], _TABLE["X86"], _TABLE["LIBM"]
_MACHO_LOCAL_LABEL = re.compile(r"^L[A-Za-z0-9_$.]+:$")


def scan_symbol(target, lines):
    """Return every fused hardware instruction or libm FMA thunk in a symbol's assembly."""
    op_re = ARM64_FUSED if target.startswith("aarch64") else X86_FUSED
    hits = []
    for line in lines:
        if op_re.match(line) or FMA_THUNK.search(line):
            hits.append(line)
    return hits


def expected(target):
    """Pin the instruction sequences of straight-line controls by symbol."""
    bodies = {}
    for width, reg, integer in (("32", "s", "w"), ("64", "d", "x")):
        if target.startswith("aarch64"):
            fused = f"fmadd {reg}0, {reg}0, {reg}1, {reg}2"
            bodies["plain" + width] = [
                f"fmul {reg}0, {reg}0, {reg}1", f"fadd {reg}0, {reg}0, {reg}2", "ret"]
            bodies["sub" + width] = [
                f"fmul {reg}0, {reg}0, {reg}1", f"fsub {reg}0, {reg}0, {reg}2", "ret"]
            bodies["neg" + width] = [
                f"fmul {reg}0, {reg}0, {reg}1", f"fsub {reg}0, {reg}2, {reg}0", "ret"]
            bodies["tail" + width] = [fused, "ret"]
            bodies["bits" + width] = [fused, f"fmov {integer}0, {reg}0", "ret"]
            continue

        suffix = "s" + reg
        bodies["plain" + width] = [
            f"mul{suffix} %xmm1, %xmm0", f"add{suffix} %xmm2, %xmm0", "retq"]
        bodies["sub" + width] = [
            f"mul{suffix} %xmm1, %xmm0", f"sub{suffix} %xmm2, %xmm0", "retq"]
        bodies["neg" + width] = [
            f"mul{suffix} %xmm1, %xmm0", f"sub{suffix} %xmm0, %xmm2",
            f"movap{reg} %xmm2, %xmm0", "retq"]
        bodies["local_plain" + width] = [
            f"vmul{suffix} %xmm1, %xmm0, %xmm0", f"vadd{suffix} %xmm2, %xmm0, %xmm0", "retq"]
        bodies["local_fused" + width] = [f"vfmadd213{suffix} %xmm2, %xmm1, %xmm0", "retq"]
        helper = "fmaf" if width == "32" else "fma"
        move = "movd %xmm0, %eax" if width == "32" else "movq %xmm0, %rax"
        if "windows" in target:
            bodies["tail" + width] = [f"jmp {helper}"]
            bodies["bits" + width] = [
                "subq $40, %rsp", f"callq {helper}", move, "addq $40, %rsp", "retq"]
        else:
            indirect = f"*{helper}@GOTPCREL(%rip)"
            bodies["tail" + width] = [f"jmpq {indirect}"]
            bodies["bits" + width] = [
                "pushq %rax", f"callq {indirect}", move, "popq %rcx", "retq"]
    return bodies


def compile_controls(target, lto):
    args = RUSTC + [
        "--edition=2024", "--crate-type=cdylib", "--emit=asm", "--target", target,
        "-Dwarnings", "-Copt-level=3", "-Cpanic=abort", "-Ccodegen-units=1",
        "-Cllvm-args=-fp-contract=off", f"-Clto={lto}",
    ]
    if target.startswith("x86_64"):
        args.append("-Ctarget-feature=-fma")
    bodies = {}
    with tempfile.TemporaryDirectory() as out:
        subprocess.run([*args, SOURCE], env=ENV, cwd=out, check=True)
        # ThinLTO can emit multiple files. Each function has one basic block.
        for path in Path(out).glob("*.s"):
            current = None
            for line in path.read_text().splitlines():
                line = " ".join(line.split())
                if not line or line.startswith(".") or line == "@feat.00 = 0":
                    continue
                if _MACHO_LOCAL_LABEL.match(line):
                    continue
                if line.endswith(":"):
                    current = line[:-1].removeprefix("_")
                    if current in bodies:
                        raise ValueError(f"{target} {lto} duplicate {current}")
                    bodies[current] = []
                elif current is None:
                    raise ValueError(f"{target} {lto} unexpected line {line!r}")
                else:
                    bodies[current].append(line)
    return bodies


def main():
    _TABLE["self_test"]()
    version = subprocess.check_output([*RUSTC, "-vV"], env=ENV, text=True)
    if ("commit-hash: b940084d7eb6a299eb4bfeb8e34901bc051e7ac4" not in version.splitlines()
            or "LLVM version: 23.1.1" not in version.splitlines()):
        raise SystemExit(f"Unexpected compiler\n{version}")
    print(version.splitlines()[0])
    total = 0
    neg_prefixes = ("tail", "bits", "local_fused")
    for target in TARGETS:
        wanted = expected(target)
        for lto in LTO:
            actual = compile_controls(target, lto)
            expected_names = set(wanted.keys()) | {"vec4_plain32"}
            if set(actual.keys()) != expected_names:
                raise SystemExit(f"{target} {lto} symbol mismatch: "
                                 f"expected {sorted(expected_names)}, observed {sorted(actual.keys())}")
            for name in sorted(actual.keys()):
                if name in wanted and actual[name] != wanted[name]:
                    raise SystemExit(f"{target} {lto} {name}\n"
                                     f"expected {wanted[name]}\nobserved {actual[name]}")
                hits = scan_symbol(target, actual[name])
                expect_fused = name.startswith(neg_prefixes)
                if bool(hits) != expect_fused:
                    raise SystemExit(
                        f"{target} {lto} {name} FMA scan mismatch: "
                        f"expect_fused={expect_fused}, hits={hits}"
                    )
            total += len(actual)
        print(f"{target}  {', '.join(LTO)}  {len(actual)} functions each (0-FMA & thunk gate ok)")
    print(f"Verified {total} function bodies in {len(TARGETS) * len(LTO)} assembly builds")


if __name__ == "__main__":
    main()
