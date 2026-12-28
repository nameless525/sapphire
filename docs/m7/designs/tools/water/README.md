# G8 water height at a displaced point

A hull samples a horizontal location `x`. A wave displaces its rest point `q` both horizontally and vertically. The [G8 host experiment](../world_render_v2/city_crowd_biome.rs) reconstructs that rest point, including on the first tick after a spawn. A stateless control also checks the normal and material velocity. [D15](../../subsystems/02-rendering-and-world/m7-d15-biomes-weather-procedural-worlds.md) owns the ocean contract and the separate visible seam test.

## Reproduce

From the repository root on Apple ARM64 with Rust 1.99.0, run the matched trial and all 19 G8 tests. On x86-64 add `-C target-feature=-fma` to both builds. The [native harness](../test_m7_world_render_core_v2.py) checks the complete suite and its pins.

```sh
out=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings designs/tools/world_render_core_v2.rs -o "$out/world"
"$out/world" --kernel G8 --json
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings --test designs/tools/world_render_core_v2.rs -o "$out/test"
"$out/test" g8_ --test-threads=1 --nocapture
```

## What the comparison measures

Both arms use 64 craft × 8 Gauss–Legendre nodes along a 5 m keel. They share the same start, eight-band evaluation, predictor, full 2×2 Newton update, straight ice profile and recovery rule. The reference samples displacement and height directly at the proposed point. The candidate can finish one evaluation earlier if a bound covers the **new** horizontal residual and the error of the extrapolated height. One unit of work evaluates one wave at one rest point. The hash covers both arms’ heights, heave, first moment, offsets and predictors for all three trials, and the four surface states. The current G8 pin is `0xffc27e26654c40a4`.

| Trial | Waves, direct → candidate | Median µs, direct → candidate | Candidate range, µs | Worst height error across both arms, mm |
|---|---:|---:|---:|---:|
| Warm after 60 ticks | 8,128 → 4,360 | 39.08 → 20.81 | 20.76–52.82 | 0.00349 |
| Cold, same field | 11,728 → 8,176 | 110.99 → 81.47 | 35.65–83.90 | 0.00404 |
| All 512 cold nodes need recovery | 24,576 → 20,480 | 110.49 → 88.86 | 88.51–195.82 | 0.00018 |

Shared Apple ARM64 host, 2026-12-24. Eleven process medians, each taken over nine alternating AB/BA rounds of three calls, with a warm-up pair and untimed full-output hashes. A separate historical binary ran between samples in alternating order. Cold here means zero predictor state. The CPU could be warm or contended. Preflight, patch coefficients, resetting the seeds, sampling, heave and moments are timed. The 46.8% warm reduction compares the medians. The median within-pair reduction was 46.4%. Large timing ranges preclude a device claim. **The M12 24 µs combined allocation remains open**, including the ML water target, swimmers, forces and the extra full-surface sample.

Both arms book 21,784 B on this 64-bit host. The scene including coefficients occupies 3,560 B, the prepared patch 944 B, counters 24 B, three vector headers and node and craft arrays 16,968 B, and one evaluation's named arrays and result 288 B. These are reserved data sizes. Allocator overhead, compiler stack and registers need separate measurement. Harness copies, the comparator and oracle storage are outside a single arm. The tick writes into preallocated arrays.

The 64-point independent midpoint comparison differs by at most 0.000020 m of mean height and 0.000074 m² of first moment. The [M12 hull integration](../../subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md) still needs clipped volumes, roll and pitch torque, drag and station admission. The separate M6 control uses five different points per hull, four Newton steps and up to four halvings per step, with a constant weight per craft. It costs 42,624 wave evaluations. The earlier comparison against that control had pin `0x23e0522891500df7`, 264.43 → 41.93 µs, 42,624 → 4,376 waves and 4,352 → 22,272 B. Its scalar 512-node row compared 33,152 → 18,688 B for the node data. Keep those figures historical.

## Geometry and a tighter contraction constant

Write `θᵢ = kᵢ·q − ωᵢ t + φᵢ`, `eᵢ = kᵢ/‖kᵢ‖`, `bᵢ = Aᵢ chopᵢ`. Let `d = Σ bᵢ eᵢ cos θᵢ` and `h = Σ Aᵢ sin θᵢ`. The horizontal map is `q + w d` and the height is `g = w h`. Evaluate the clamped smoothstep `w = u²(3−2u)` at signed **rest-space** distance divided by radius `R`, with the ratio clamped to [0,1]. The fixture uses a fixed plane and a distance gradient of norm at most one. Hence `G = 1.5/R` bounds the slope and `K = 6/R²` bounds its Lipschitz constant, including at the two ends.

For `D = Σ|bᵢ|`, `A = Σ|Aᵢ|`, `L = Σ|bᵢ|‖kᵢ‖` and `H = Σ|Aᵢ|‖kᵢ‖`, the coarse bounds are `L + DG` and `H + AG`. Retain the D15 radius and `L < 0.95` admission rule. A stronger bound accounts for direction. The identity

```text
6(1 − w²) − 36u²(1 − u)² = 6(1 − u)³(1 + 3u + 4u³)
```

implies `‖∇w‖² ≤ α²(1−w²)` with `α² = 6/R²`. For nonzero bands set `mᵢ = max(‖kᵢ‖, α)`. Form

```text
M = Σ |bᵢ| mᵢ eᵢ eᵢᵀ
N = Σ |bᵢ| ‖kᵢ‖² eᵢ eᵢᵀ / mᵢ
c = α² Σ |bᵢ| / mᵢ
```

For unit vectors x and y, apply Cauchy–Schwarz to each sine/cosine pair in `yᵀ ∂(wd) x`, then to the weighted sum. Its square is at most `(yᵀ M y)(w² xᵀ N x + (1−w²)c)`. The host uses the smaller of `L + DG` and `√(λmax(M) max(λmax(N), c))`, with a numerical guard, for `Lw`. Two orthogonal unit-frequency bands with 0.45 m of chop each give `Lw ≈ 0.45` at R = 27 m. The coarse bound is 0.95. In exact arithmetic a 0.9 m initial error bound contracts to 50 µm in 13 versus 192 fixed-point iterations. This is an iteration bound only.

## When a result may publish

Use `r = q + wd − x`, `J = I + w ∂d + d ⊗ ∇w`, `∇g = w ∇h + h ∇w`. The displaced height gradient solves `Jᵀ p = ∇g`. The velocity here differentiates at fixed q and fixed profile. The 20 B predictor stores the symmetric part of the last sampled J and the horizontal velocity. It only proposes a start. Preserve those bytes and the 8 B offset `q − x` on restore. For a fresh station or a changed body or profile revision, start cold. The full liquid query uses a fixed cold start. The derivative control at the collar midpoint has `J_zx − J_xz = 0.0375`.

Since `Lw < 1`, the inverse exists by contraction and rest error is bounded by `‖r‖/(1−Lw)`. Let `Hw = H + AG`, `Md = Σ|bᵢ|‖kᵢ‖²`, `Mh = Σ|Aᵢ|‖kᵢ‖²`. A proposed step s of length at most 0.25 m can avoid resampling only with both of these bounds.

```text
Bq = (‖r + Js‖₁ + ½ (Md + 2LG + DK) ‖s‖² + εstep) / (1−Lw)
Bh = Hw Bq + ½ (Mh + 2HG + AK) ‖s‖² + εstep
```

Require `Bq ≤ 0.125 mm` and `Bh ≤ 0.020 mm` before the final f32 height store. The linear residual remains in the formula even for partial steps. A direct sample uses the residual bound with evaluation error and adds height evaluation error. After three fast proposals the initial recovery radius is at most 10 m, from the 6 m offset limit and 4 m maximum chop. Each recovery step either has a certified bound at most `Lw B + εeval` or uses `q ← x − wd(q)` with that same bound. With `Lw ≤ 0.975`, `Hw ≤ 4.251`, 640 such updates bound the remaining position error by 1.72 µm and height error below 7.4 µm. The limit is 644 wave-vector evaluations per node including the final sample. A failed certificate returns no result and leaves the station untouched. Admission must price the tail before using a profile in a real-time build.

## Range and adverse checks

The checked domain has finite inputs, active `‖k‖` in [10⁻⁶, 8] rad/m, `|ω| ≤ 32`, `|φ| ≤ 8`, A ≤ 2 m, D ≤ 4 m, H ≤ 4, origin and signed shore offset within ±65,536 m, each local target component within ±21,000 m and tick ≤ 2³⁷. [The shared reducer](phase.rs) subtracts whole revolutions of 60τ from the two-limb product of tick and angular speed, then divides the remainder by 60. Even near the upper tick limit this keeps the large-product rounding error out of the local phase. Test `t45` includes independent decimal remainders through a 40-year seek and the maximum tick. It also checks an oblique wave at steepness 0.934 and three different origins against a high-precision root at 40 years.

For binary64 round-to-nearest with contraction off, the spatial origin dot has absolute product sum below 742,000 and the local dot below 238,000. The accumulated phase allowance is 2×10⁻⁹ rad. For example, six operations at 742,016 contribute less than 5×10⁻¹⁰, and four at 238,016 less than 1.1×10⁻¹⁰. Include the τ multiple and quadrant reduction. The 60τ low limb is below 1.4×10⁻¹⁴ in magnitude and the revolution count below 2³⁴, so rounding the low product costs below 3×10⁻²⁰. The nearest-quadrant residual has magnitude below 0.786. Taylor degrees 11 and 12 leave less than 7.1×10⁻¹² truncation error. The tie and sign sweep measures 2.57×10⁻¹¹ maximum absolute sine or cosine error against a separate recurrence. Multiplying by D or A leaves room for direction normalization, the planar distance dot, smoothstep and eight-term reductions inside `εeval = 2×10⁻⁸ m`. The step allowance `εstep = 6×10⁻⁸ m` also covers the derivative error multiplied by up to 0.25 m. Add below 0.24 µm for the height store. The host adds 10⁻¹⁰ to the slope and curvature bounds. These are engineering margins on this finite profile. Recheck interval bounds on cooked blends, new math modes or shader implementations.

The independent reference iterates displacements with a separate Taylor recurrence on the world phase. The cold single-wave checks also bisect the monotone equation. With `x=0, b=A=0.30, k=3, φ=2`, the former three-step exit missed by 65.137449 mm. The checked solve misses by 0.000119 mm. The old eight-band stress field carries 0.305093 m in bands 4–7. The visual cook rejects it at its 0.04 m cap. A separate legal eight-band crossing after ten hours has 0.000939 mm maximum error. Among 2,048 oblique storm trials with stale guesses and a high-curvature zero-chop ripple, 817 took recovery, 365 fixed-point steps ran and maximum error was 0.000703 mm. Repeat with curved shorelines, actual filtered channels, all accepted weather blends, dual views and device shaders before qualification.
