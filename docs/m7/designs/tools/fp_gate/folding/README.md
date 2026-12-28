# ED14 CPU shader constant folding

Naga folds a constant WGSL `fma` on the CPU before validation. A scan of the resulting shader IR can therefore miss a multiply-add that ran during shader preparation. A call with a function parameter survives as `MathFunction::Fma`.

Run from the research root with Python 3.9+, rustup, Rust 1.99.0 and cached Cargo dependencies.

```sh
out=$(mktemp -d)
git -C /path/to/engine show a73ae4fcc6ec799488fe037bdacd6dceb476742e:Cargo.lock > "$out/Cargo.lock"
python3 -ISB designs/tools/fp_gate/folding/verify.py "$out/Cargo.lock"
```

`--lint FILE.wgsl` flags every f16 `fma` call whose arguments name no runtime binding.

[The runner](verify.py) copies the lock from engine `a73ae4fcc6ec799488fe037bdacd6dceb476742e` into a temporary crate. It checks the compiler commit and both lock hashes, before and after Cargo prunes the copy. All 31 registry packages in the reduced lock match the engine versions and checksums. The offline build uses two jobs, the dev profile, Naga's `wgsl-in` feature and `-Cllvm-args=-fp-contract=off`. [The probe](control.rs) parses [the WGSL](control.wgsl), validates with `SHADER_FLOAT16` and checks literal types and bits. The engine uses these APIs at `crates/sapphire_render/src/shaders.rs:896–934`.

## Observed on aarch64-apple-darwin

| Constant expression | Naga `fma` | Naga `x * y + z` | One rounding to the input format |
| --- | --- | --- | --- |
| Half inputs `3e00 × 3c01 + 8001` (hex bits) | `0x3e02` | `0x3e02` | `0x3e01` |
| Cancellation, half, k = 10 | `0x8010` | `0x0000` | −2⁻²⁰ |
| Cancellation, f32, k = 23 | `0xa8800000` | `0x00000000` | −2⁻⁴⁶ |
| Cancellation, AbstractFloat, k = 52 | −2⁻¹⁰⁴ | +0 | −2⁻¹⁰⁴ |

The first product is exactly halfway between `0x3e01` and `0x3e02`. Subtracting 2⁻²⁴ puts the exact result just below that midpoint. In units of 2⁻²⁴, the product is `1536 × 1025 × 16`, the f32 spacing is 2 and the half spacing is 16,384. The independent integer reference rounds to nearest, ties to even. Rounding first to f32 restores the midpoint, then half rounds up to the even neighbor. Splitting the arithmetic gives the same bits on this input alone.

The cancellation cases distinguish those paths. For `(1 + 2⁻ᵏ)(1 − 2⁻ᵏ) − 1`, the exact residual is −2⁻²ᵏ. Rounding the product to the input precision first gives 1 and loses the residual. WGSL `const_assert` checks the abstract results before their exact conversion to f32 for inspection (`0x8b800000` and `0x00000000`). Naga stores AbstractFloat in Rust `f64`. Its parser rejects the separate concrete `fma(1.0lf, 1.0lf, 1.0lf)` constant.

Naga 30.0.2 `src/proc/constant_evaluator.rs:241–250,1747–1754` calls `mul_add` for these three kinds. For half, `half` 2.7.1 `src/num_traits.rs:407–409` widens to f32, calls `mul_add` and narrows. Replacing it with direct single-round half changes the first result. Replacing it with split arithmetic changes the cancellation results.

This synthetic fixture measures host evaluation only. It establishes neither execution by a shipped shader nor any GPU rounding guarantee. Check host instruction and helper use separately on each linked build with its actual dependency features. The [assembly controls](../README.md) cover that distinction at compiler output.
