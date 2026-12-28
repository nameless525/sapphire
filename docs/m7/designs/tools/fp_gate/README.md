# ED14 Rust FMA controls

Run `python3 -ISB designs/tools/fp_gate/verify.py` from the research root. Requires Python 3.9+, rustup, Rust 1.99.0 (`b940084d7`, LLVM 23.1.1) and the five target standard libraries already installed. The [checker](verify.py) compiles only [control.rs](control.rs) in temporary directories. Missing targets, missing functions and changed instruction sequences fail the run.

Each target uses `--crate-type=cdylib --emit=asm`, optimization level 3, one codegen unit, panic abort and `-Cllvm-args=-fp-contract=off`. x86-64 also uses `-Ctarget-feature=-fma`. The results below held for both `f32` and `f64` under LTO off, fat LTO and ThinLTO.

| Target | `x * y + z` | `x.mul_add(y, z)` | Same result returned via `to_bits()` |
| --- | --- | --- | --- |
| `aarch64-apple-darwin` | `fmul`, `fadd` | `fmadd` | `fmadd`, `fmov` |
| `aarch64-apple-ios` | `fmul`, `fadd` | `fmadd` | `fmadd`, `fmov` |
| `aarch64-linux-android` | `fmul`, `fadd` | `fmadd` | `fmadd`, `fmov` |
| `x86_64-pc-windows-msvc` | scalar multiply, add | direct `jmp` to helper | direct `callq` to helper |
| `x86_64-unknown-linux-gnu` | scalar multiply, add | `jmpq` through GOT | `callq` through GOT |

The x86 helpers are `fmaf` for `f32` and `fma` for `f64`. With a function-local `#[target_feature(enable = "fma")]`, the ordinary expression still used two instructions and the explicit operation emitted `vfmadd213ss` or `vfmadd213sd` on both x86 targets.

The 15 builds checked 189 functions. A zero-FMA gate should accept the 117 separate operations and reject 48 fused instructions and 24 helper references, including 12 tail jumps. This fixture checks compiler output before native linking. [ED14](../../m7-capacity.md#evidence-and-shedding) still needs actual linked images, helper resolution, dispatch variants and generated code under each shipping profile. No target code runs here.

[The table](fused.py) serves every checker in this kit. It holds the fused opcodes and the libm names that the eight native suites may not import, and it tests itself against known good and bad names. Its `x86_64_faults` compiles a suite to plain `x86_64-unknown-linux-gnu` assembly on any host and searches it with both tables, because `floor` and `round` are one instruction on ARM64 and a libm call there. The search is skipped with a message when that standard library is not installed. It runs no x86-64 code.
