# Ordered shutter and mobile haze controls

Two isolated diagnostics for [D13 FM4](../../subsystems/02-rendering-and-world/m7-d13-anime-movie-studio.md), [D12 AN6](../../subsystems/02-rendering-and-world/m7-d12-anime-polish.md) and [D15 BI5](../../subsystems/02-rendering-and-world/m7-d15-biomes-weather-procedural-worlds.md). They make no engine, delivery or live pipeline changes.

## Run

From the workspace root, run `python3 -ISB designs/tools/test_m7_film_precision.py`. The [focused suite](../test_m7_film_precision.py) uses Python 3.9+ and rustc 1.99.0 with overflow checks. It needs no GPU. It checks the arithmetic, haze bounds and recorded source hashes. The [Apple M5 record](apple_m5.txt) covers two local Metal executions with the same numerical results.

To repeat the device checks on macOS with the existing cached [Metal dependencies](../metal/backend/Cargo.toml), use a fresh temporary target.

```sh
out=$(mktemp -d)
cargo build --lib --offline --locked -j2 --target-dir "$out" \
  --manifest-path designs/tools/metal/backend/Cargo.toml
deps=$out/debug/deps
rustc --edition=2024 -D warnings -O -C overflow-checks=yes -L dependency="$deps" \
  --extern wgpu="$(echo "$deps"/libwgpu-*.rlib)" \
  --extern pollster="$(echo "$deps"/libpollster-*.rlib)" \
  designs/tools/film_precision/probe.rs -o "$out/probe"
"$out/probe"
```

The [probe](probe.rs) needs a Metal adapter. A missing adapter exits 2. Add `--timing` for optional pass timestamps where supported. Native errors are reported independently. A successful run requires exact texture transport, exact integer division of the observed sums, full integer path parity, a detectable stale mask, clean dense replay and passing raster controls. A successful exit alone cannot qualify native sums or an export.

## Ordered shutter

**A correct sum can still produce the wrong exposure.** The [shader](shutter.wgsl) reads a 130×127×16 `RGBA16Float` texture array. Each 16×8 group processes a 16×16 tile. The accumulator starts at positive zero and receives one equal-weight addition per tap in ascending time order. For every count 1–16 the diagnostic checks both raw f32 sum bits and final mean bits. Each plan covers 66,040 channels × 16 prefixes = 1,056,640 comparisons per output. The first layer includes all 63,488 finite half words. Raw texture loads preserved them, including subnormals and signed zero. The host rejects nonfinite inputs before upload. The accumulated zero is canonical positive zero.

| Taps | Serial f32 result | Failure exposed |
|---|---|---|
| 4,096 then fifteen 2⁻¹² | Sum 4,096 and mean 256 | Grouping gives 4,096.00390625. Half accumulation passes this case. |
| 1 then fifteen 2⁻¹² | Sum 1.003662109375 and mean 0.0627288818359375 | Half accumulation gives 1. |
| 2, 2, 1 | Mean `0x3fd55555` | Native WGSL returned `0x3fd55556`, also the result of multiplying by a rounded reciprocal. |
| 65,504 then 2⁻²⁴ then −65,504 | Sum zero | Moving the small term last gives 2⁻²⁴. |

The M5 native control had **zero wrong sums and 248,643 wrong means per plan**. The error persisted when each addition ran in a new dispatch. At 3 taps 16,483 means differed and at 15 taps 43,444 differed. Powers of two had no misses. All four alternatives below matched every sum and mean. `Divide` and `Product` rely on verified native sums. `Pair` and `PairProduct` implement the serial rounding in unsigned integer arithmetic. Each mode is selected through one diagnostic pipeline.

- **Dense** reads every tap. **Runs** reloads only after a changed tile. The host compares all four channels across the entire materialized tile, keeps the final bit set and also ends each truncated prefix. At 16 taps this took 222,304 logical RGBA loads against 264,160 dense. All 1,056,640 channel additions remain. Building the 288 B masks here took 990,600 adjacent half-word comparisons over 2,113,280 B of input to avoid just 334,848 B of logical reads. This favors reusing an existing immutability proof over a new full scan. Incorrectly marking all tiles constant changed 56,998 of 66,040 channels. Dense replay from zero recovered all outputs.
- **Split** stores the rounded sum in one u32 word per channel between submissions. It reloads at the next tap even inside a run. Every dispatch also writes a separate diagnostic mean. The real reduction needs its division only at the end. Never resume from the mean. Before reuse, an integrating host would also need the same view, plane, occurrence, sample sequence, generation, device epoch, completed fences and unchanged filter footprint.
- Keep shutter and spatial order, matching coverage and frozen inputs. Never include a center-only repeat. Arbitrary f32 taps, unequal weights and more than 16 contributions are outside this proof. Preserve D13's generated-code inspection and refusal on an unverified path. There is no backend disassembly, full shot, device-loss, AOV or EXR qualification here.

### Integer arithmetic

[CPU control](shutter.rs). Finite half values are integral multiples of 2⁻²⁴. After j taps, the exactly representable extrema ±j·65,504 bound the rounded sum by monotonicity. Up to 16 taps its magnitude therefore needs at most 44 bits in those units. `Pair` adds signed pairs of u32 words with carry. For each addition discard k low bits to keep 24 significant bits, with 0 ≤ k ≤ 20. For k > 0, add `2^(k−1)−1` plus the retained low bit, then clear the discarded bits. Two's complement gives the distance from the lower multiple even for negative ties. The highest bit of the complemented negative pair differs from that of the absolute value only at exact powers of two, already representable. A nonzero partial can be restored from its f32 significand by shifting by `exponent_field−126` in [−23, 20]. A negative shift is exact.

`Divide` factors n as `2^s d`, d odd. For d=1 adjust the exponent by −s. Otherwise, for normalized integer significand m choose the least b with `m·2^b ≥ d·2²³`. Then `m·2^b < d·2²⁴`. The gap to that upper limit is at least `2^b > d/2`, so rounding cannot carry. Use `x = m·2^b + floor(d/2)` and `q = floor(x/d)`, with exponent adjustment `−s−b`. An odd divisor cannot have a halfway remainder. The numerator fits 28 bits.

`Product` replaces the dynamic divide with the high word of `x·C`, where the host supplies `C = ceil(2³²/d)` in the low 31 bits of the mask-control word. With `C = (2³²+e)/d` and `0 ≤ e < d`, the upward bias in the quotient is below `(d−1)/256` or equal to zero, strictly less than `1/d` for d ≤ 15. The floor is exact. Four 16×16 products and carry handling suffice, using u32 alone. Both finishes were checked against CPU f32 division on all 2²³ normalized significands × 16 counts with alternating signs. `PairProduct` combines the two integer techniques.

### Work and timing limits

Naga 30.0.2 reflects one compute entry, one 16 B uniform, three storage buffers (tile masks, sums, means), one texture and zero workgroup memory. For P pixels and n taps, the dense path reads `8Pn` useful input bytes. Native, Divide and Product execute `4Pn` f32 additions. Pair modes instead perform `4Pn` two-word additions with rounding and keep two words per channel for the accumulator alone. Finishing a non-power-of-two count uses either `4P` u32 divisions or `16P` small integer products. These are source-level counts. Register use, spills and generated instructions remain unmeasured.

| Extent | One RGBA sum plane, B | Tile masks, B | Sixteen materialized taps, B |
|---|---:|---:|---:|
| 1920×1080 | 33,177,600 | 32,640 | 265,420,800 |
| 2560×1440 | 58,982,400 | 57,600 | 471,859,200 |
| 3840×2160 | 132,710,400 | 129,600 | 1,061,683,200 |
| 4096×1716 | 112,459,776 | 110,592 | 899,678,208 |

The UHD sum alone fits 128 MiB per storage binding. Combining both outputs in that binding exceeds it. Spill and reload across 15 boundaries add `32P·15 = 3,981,312,000` useful bytes at UHD before diagnostic means, pitch, readback, overlap and queue costs. These are extent calculations. The device probe runs the small texture only.

[Timing method](timing.rs). The table shows the two runs' medians in μs per 130×127 dispatch. One warmup and twelve measured passes per mode with rotating order, 16 hot repetitions per pass. The timestamp query brackets compute only. Resolving in the same submission initially returned all zeros, so the harness waits before resolving in a new submission. Upload, mask construction, waits, readback and split submissions are excluded.

| Taps | Native | Divide | Product | Pair | PairProduct | PairProduct with runs |
|---|---:|---:|---:|---:|---:|---:|
| 1 | 11.54 / 11.55 | 11.98 / 11.98 | 11.96 / 11.98 | 31.25 / 31.20 | 31.23 / 31.21 | 31.58 / 31.65 |
| 3 | 16.22 / 16.22 | 21.76 / 21.75 | 19.26 / 19.29 | 59.88 / 59.91 | 57.04 / 56.98 | 55.54 / 55.65 |
| 8 | 26.87 / 26.76 | 27.30 / 27.29 | 27.30 / 27.25 | 111.76 / 111.69 | 111.74 / 111.72 | 106.69 / 106.67 |
| 15 | 42.25 / 30.42 | 48.37 / 34.48 | 39.42 / 32.56 | 193.22 / 153.98 | 176.11 / 139.26 | 180.43 / 134.89 |
| 16 | 31.85 / 31.88 | 32.16 / 31.69 | 32.13 / 28.17 | 142.73 / 135.42 | 142.79 / 131.84 | 135.38 / 116.58 |

Product saved about 2.5 μs over Divide in the three-tap fixture. Larger counts varied widely even for equivalent power-of-two paths. At 15 taps, run reuse lost in one execution and won in the other. Prefer the simplest qualified finish until the intended adapter, compiler, sample counts, extents and actual run distributions are measured.

## Mobile haze

**Eight metres alone cannot bound the error.** Consider an eye at the origin and vertices (−4,0,4), (4,0,4), (0,2,4) in metres. At homogeneous extinction 0.25 m⁻¹, both base vertices give `exp(−√2)`. The midpoint gives `exp(−1)`. The difference is 0.12476271, and even the interior centroid misses by 0.09178805. At 0.02 m⁻¹ the midpoint still misses by 0.03008812.

[Selection control](haze.py). Keep the 8 m edge check as an early veto. `choose` defaults to inline fragment fog. Its vertex candidate needs an explicitly enabled frozen draw, positive camera depth, valid geometry, one or two smooth layers, a common constant scattering color S, a known receiver RGB range, a display gain bound, a numerical error allowance and an explicit empty hazard list. A failed triangle vetoes the entire draw. Use the same receiver and coverage in either mode. Apply haze once, preserving alpha. Never add another resolve.

Disable the candidate on uncertain projection, clipping, varying precision, changing source, local lighting, volume boundaries, water or unbounded skin and canopy motion. Recompute or expand bounds for every view, pose, deformation, LOD, lighting or exposure change. Unsupported profiles stay with the complete BI5 evaluation. The small analytic oracle handles clamped heights but does not implement local lights or water. The scalar T proof assumes the same T drives the attenuation and scatter. Independently interpolated scatter or a different blend convention needs its own error bound.

### Why the bounds hold

For eye-relative point p, set `r = length(p)`, y = vertical component, z = a positive lower depth bound. For a layer with density `σ exp(−β max(0,y−base))`, A(y) is the density averaged along the ray, integrating the layer at heights `t y`, t in [0,1]. Sum A across layers. Then `τ = r A(y)` and `T = exp(−τ)`. A ray family crossing a clamped layer boundary falls back. Wholly below the base, use β = 0.

Perspective-correct weights λ give a surface point p. The linear Taylor terms cancel when interpolating T. If every tangential second derivative in unit directions is bounded in magnitude by H, the error is at most `H R²/2`. Indeed `Σ λᵢ ‖pᵢ−p‖²` equals the squared radius about any center averaged with λ, minus the point's squared distance to that center. Use an enclosing disk of radius R. The smallest disk has diameter equal to the longest edge D for right/obtuse triangles, otherwise it is the circumcircle. `R² ≤ D²/3` also works.

For unit tangent direction v write `u = ∂ᵥr`, `w = ∂ᵥy`. Then

```
∂ᵥτ  = A u + r A′ w
∂ᵥ²τ = A(1−u²)/r + 2 A′ u w + r A″ w²
∂ᵥ²T = T ((∂ᵥτ)² − ∂ᵥ²τ)
```

**Whole-draw envelope.** Use β equal to the greatest active falloff. The ray integral gives `abs(A′) ≤ βA` and `0 ≤ A″ ≤ β²A`. The first and last terms of `∂ᵥ²τ` are nonnegative. Bound their sum against the opposing squared-gradient term by the larger magnitude and add the cross term separately. Thus H is bounded by `exp(−τ) [max(τ²,τ)(1/z+β)² + 2τβ/z]`. The two scalar maxima obey `4/e² < 13/24` and `1/e < 3/8`. With `x = βz`, a density-independent transmittance bound follows.

```
error_T ≤ min(1, R² (13 + 44x + 13x²) / (48 z²))
```

A short near-radial chord centered at τ ≈ 2 reaches 99.89% of this bound in the homogeneous test. Reducing the coefficient by 1% would fail.

This uses five conservative inputs per draw (D², R², lower depth, lower and upper relative heights). With certified bounds the comparison can be cross-multiplied. No exponential, square root or triangle loop is required at selection. The fixture builder computes exact rational geometry on the CPU. Five independent f32 values would take 20 B per draw before alignment if supplied separately. Outward rounding, reuse of existing bounds and dynamic maintenance remain integration work.

**Tighter triangle calculation.** Use `abs(u) ≤ sqrt(1−h²/r_max²)` for distance h from the eye to the plane, and `abs(w) ≤ sqrt(1−n_y²)` for unit face normal n. Bound the first two derivatives of each active A by `σβ/2` and `σβ²/3`, integrating t and t² respectively. Lower-bound A with `exp(−s) ≥ max(0,1−s)`. For a resulting lower bound t on τ, use `T ≤ 1/(1+t+t²/2+t³/6+t⁴/24)`. Keep the opposing signs above and add the mixed term in magnitude. The reference control drops the directional limits, adds the absolute curvature terms and uses `D²/3`. The selector computes with fractions and outward square roots.

For each receiver channel L, the displayed input is `LT + S(1−T)`. The same T bounds the attenuation change by `abs(L) error_T`, the scatter change by `abs(S) error_T` and their combined change by `abs(L−S) error_T`. Maximize that last coefficient over both endpoints of every channel. Add the combined arithmetic and transport allowance for both paths, then multiply by the display transform's Lipschitz gain over the covered range. Reject above the supplied tolerance. The test's unit gain, `2⁻¹⁶` allowance and `1/255` tolerance are synthetic. The production display and contrast bounds are unknown.

### Raster checks and work

The [raster probe](raster.rs) and [shader](haze.wgsl) drew four triangles into a 256×128 single-sample `RGBA32Float` diagnostic. The CPU independently projected centers and intersected rays. Coverage matched exactly. Peak absolute T deviations from analytic rays follow.

| Triangle | Covered centers | Vertex | Fragment |
|---|---:|---:|---:|
| 8 m, σ 0.25 | 1,152 | 0.12297685 | 0.00000007 |
| 8 m, σ 0.02 | 1,152 | 0.02963399 | 0.00000008 |
| 1 m, σ 0.25 | 18 | 0.00245611 | 0.00000003 |
| Tilted, z = 4 / 8 / 6 m, σ 0.02, β 0.35 | 288 | 0.01042395 | 0.00000047 |

On the tilted triangle, affine screen interpolation alone differed from the perspective reference by 0.01280325. Rounding vertices to half before f32 interpolation changed the result by 0.00020683, above the fixture's numerical allowance. That channel tests explicit half packing. Native half varyings remain unqualified.

The CPU tests also cover 11,648 perspective samples and 108 synthetic views (1280×590, 60° vertical field, three density profiles, six depths and six edge lengths). Counting one optical evaluation per covered center or submitted vertex gives 695,634 for inline fog, 688,556 with the meshlet envelope, 668,874 with the ordinary curvature bound and 652,472 with the tighter triangle bound. Of 80 draws admitted by the tighter check, 18 covered three centers or fewer. The edge-only path would use just 324 vertex evaluations but fails the counterexample. Charge geometry, qualifiers, interpolation, divergence and helper work separately. These counts and M5 raster results establish no mobile timing, calibrated display quality, PSO fit, MSAA or full BI5 parity. S22, S23 and S28 still need representative device captures.
