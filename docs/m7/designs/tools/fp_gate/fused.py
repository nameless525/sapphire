"""One table of fused opcodes, libm fma references and banned libm names for every checker in this kit.

Load it by path (`runpy.run_path`) from a script that runs with `-I`. Match OPCODES on the bare
mnemonic and LIBM on one instruction line without its label or directives. The wrappers of the eight
native suites search whole listings with ANYWHERE and the lines of `nm -u` with BANNED_LIBM. The Arm reciprocal
step instructions (`frecps`, `frsqrts`) also round once and are not listed here.
"""
from pathlib import Path
import re
import shutil
import subprocess
from tempfile import TemporaryDirectory

X86_TARGET = "x86_64-unknown-linux-gnu"

ARM64 = re.compile(
    r"^(?:fn?m(?:add|sub)|fn?m(?:ad|sb)|fnml[as]|fml[as]\w*|fmmla|fcmla"
    r"|b?f\w*mop4?[as]|bfml\w*|bfmmla|b?fvdot\w*|b?fdot|ftmad)\b", re.I)
X86 = re.compile(
    r"^(?:vfn?m(?:add|sub)\w*|vfmaddsub\w*|vfmsubadd\w*|v4fn?madd\w*"
    r"|vfc?m(?:add|ul)c(?:ph|sh)|vdpbf16ps|vdpphps)\b", re.I)
# Calls, tail jumps, GOT loads and import thunks all name the helper.
LIBM = re.compile(r"(?<![\w.$])(?:__imp_)?_*fma(?:f16|f128|f|l)?(?![\w.$])")
# Any fused opcode of either table, anywhere in an assembly listing or a disassembly.
ANYWHERE = re.compile(r"(?<![\w.$])(?:%s|%s)" % (ARM64.pattern[1:], X86.pattern[1:]), re.I)
# External math functions, as `nm -u` prints them. Their results can differ between platforms, and a rounding
# call shows that the code relies on the host's math library. macOS adds one underscore to a C name.
BANNED_LIBM = re.compile(
    r"\b_{0,3}(a?(?:sin|cos|tan)h?f?|atan2f?|sincos(?:pi)?f?(?:_stret)?|(?:sin|cos|tan)pif?|"
    r"exp(?:2|10|m1)?f?|log(?:2|10|1p)?f?|powf?|cbrtf?|hypotf?|erfc?f?|[lt]gammaf?|"
    r"fmaf?|fmodf?|remainderf?|floorf?|ceilf?|truncf?|roundf?|roundevenf?|rintf?|nearbyintf?|sqrtf?)\b")
# Known results. Every checker that loads the table can prove its own scan against these.
FUSED_ARM64 = """fmadd fmsub fnmadd fnmsub fmad fmsb fnmad fnmsb fmla fmls fnmla fnmls fmlal fmlal2
fmlalb fmlalt fmlsl fmlsl2 fmlslb fmlslt fmlall fmlallbb fmlalltt fmmla fcmla fmopa fmops fmop4a fmop4s bfmopa bfmops
ftmopa bftmopa bfmla bfmls bfmlal bfmlalb bfmlalt bfmlslb bfmlslt bfmmla fvdot fvdotb bfvdot fdot bfdot
ftmad""".split()
FUSED_X86 = """vfmadd213ss vfmsub231pd vfnmadd132ps vfnmsub231sd vfmaddsub213ps vfmsubadd213ps vfmaddss
vfmaddcph vfcmaddcph vfmaddcsh vfcmaddcsh vfmulcph vfcmulcph vfmulcsh
vfcmulcsh v4fmaddps v4fnmaddss vfmadd132bf16 vdpbf16ps vdpphps""".split()
SEPARATE_ARM64 = "fmul fadd fsub fnmul fcadd fmax fmaxnm fminnm fmov fsqrt fdiv fcvt fcmp bfcvt sdot smmla".split()
SEPARATE_X86 = "mulss addsd vmulps vaddps vsubpd vmulph vfpclassps vfixupimmps vmovaps vcvtps2ph vpdpbusd".split()
HELPERS = """bl _fma|b fmaf|bl 0x1234 <_fmaf>|adrp x0, :got:fma|ldr x0, [x0, :got_lo12:fmaf]|adrp x8, _fma@GOTPAGE
callq fmaf|jmp fma|callq fmal@PLT|callq *fma@GOTPCREL(%rip)|rex64 jmpq *fmaf@GOTPCREL(%rip)|callq *__imp_fmaf(%rip)
jmp __imp_fma|movq fma@GOTPCREL(%rip), %rax|bl fmaf16""".replace("\n", "|").split("|")
OTHER_CALLS = "bl _fmax|bl _fmaxf|callq fmal_helper|bl _my_fma|callq fma.cold|bl _fmaf2|bl __ZN3fmaE".split("|")
MATH_NAMES = """sin cos tan asin acos atan sinh cosh tanh asinh acosh atanh atan2 sincos sinpi cospi tanpi sincospi
exp exp2 exp10 expm1 log log2 log10 log1p pow cbrt hypot erf erfc tgamma lgamma fma fmod remainder
floor ceil trunc round roundeven rint nearbyint sqrt""".split()
OTHER_NAMES = """_memcpy _expand _logger _logical _catch_exp_info _cosmic _costly _posix_memalign __Unwind_Resume
__Unwind_Backtrace __tlv_bootstrap dyld_stub_binder""".split()


def fused(mnemonic, x86):
    return bool((X86 if x86 else ARM64).match(mnemonic))


def x86_64_faults(source):
    """Fused opcodes and libm calls that `source` compiles to on plain x86-64, one listing line each.

    `--emit=asm` needs the target's standard library and no linker. None means that this library is not
    installed. Directives and labels are left out: a string or a function of the kernel may hold any name.
    """
    rustc = shutil.which("rustc") or str(Path.home() / ".cargo" / "bin" / "rustc")
    target = ["--target", X86_TARGET]
    libdir = subprocess.run([rustc, "--print", "target-libdir", *target], capture_output=True, text=True, timeout=60)
    if libdir.returncode or not list(Path(libdir.stdout.strip()).glob("libstd-*.rlib")):
        return None
    with TemporaryDirectory(prefix="sapphire_x86_64_") as tmp:
        listing = Path(tmp) / "kernel.s"
        subprocess.run(
            [rustc, "--edition=2021", "-O", "-C", "overflow-checks=yes", "-C", "llvm-args=-fp-contract=off",
             "-C", "target-feature=-fma", "-D", "warnings", *target, "--emit=asm", str(source), "-o", str(listing)],
            check=True, timeout=600)
        lines = [line.split("#", 1)[0].strip() for line in listing.read_text("utf-8", errors="replace").splitlines()]
    code = [line for line in lines if line and not line.startswith(".") and not line.endswith(":")]
    if not any(line.startswith("call") for line in code):
        raise ValueError(f"no code in the {X86_TARGET} listing of {source}")
    return [line for line in code if ANYWHERE.search(line) or BANNED_LIBM.search(line)]


def self_test():
    """Raise unless the table accepts and rejects its own controls."""
    for x86, yes, no in ((False, FUSED_ARM64, SEPARATE_ARM64), (True, FUSED_X86, SEPARATE_X86)):
        wrong = [op for op in yes if not fused(op, x86)] + [op for op in no if fused(op, x86)]
        if wrong:
            raise ValueError(f"fused opcode table is wrong for {wrong}")
    wrong = [s for s in HELPERS if not LIBM.search(s)] + [s for s in OTHER_CALLS if LIBM.search(s)]
    if wrong:
        raise ValueError(f"libm fma pattern is wrong for {wrong}")
    for ops, found in ((FUSED_ARM64 + FUSED_X86, True), (SEPARATE_ARM64 + SEPARATE_X86, False)):
        wrong = [op for op in ops if bool(ANYWHERE.search(f"1000: 1f000820 \t{op}\tx0, x1\n")) != found]
        if wrong:
            raise ValueError(f"the search of a whole listing is wrong for {wrong}")
    names = [n + f for n in MATH_NAMES for f in ("", "f")]
    lines = [form % n for n in names for form in ("                 U %s", "_%s", "                 U %s@GLIBC_2.29")]
    lines += ["__sincos_stret", "___sincos_stret", "___sincosf_stret", "___exp10"]
    wrong = [s for s in lines if not BANNED_LIBM.search(s)] + [s for s in OTHER_NAMES if BANNED_LIBM.search(s)]
    if wrong:
        raise ValueError(f"banned libm names are wrong for {wrong}")
