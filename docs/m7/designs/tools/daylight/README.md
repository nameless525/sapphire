# D39 clear daylight during flight

This offline experiment replaces just the 200×100 Sky-View producer in [D39](../../subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md) `17A` and its visible-sky lookup in `17B_SKY`. [RenderCore R8](../render_core_v2.rs) is unchanged. Its CPU check compares two altitudes on a sparse grid. It misses a pole error and an error where a downward ray reaches the density floor. The [shader](sky.wgsl) includes both large-table controls and a 256×3 alternative that resolves those cases.

The [upper-sky irradiance experiment](ambient/README.md) separately tests how this continuous source lights a diffuse surface with 112 B of coefficients. Neither experiment depends on the other's rendering path. The [portable tests](../test_m7_daylight.py) cover both.

## Reproduce

From the repository root run the portable tests with Python 3.9 or newer. The second command is the kit's all-shader validation using cached Naga. Check that Naga actually ran, as its tests can skip when dependencies are missing.

```sh
python3 -ISB designs/tools/test_m7_daylight.py
python3 -ISB designs/tools/test_m7_wgsl_naga.py
```

On macOS with a Metal adapter, Rust 1.99.0, Cargo and the [locked backend](../metal/backend/Cargo.toml) dependencies cached, run the following.

```sh
python3 -ISB designs/tools/daylight/probe.py all
```

[probe.py](probe.py) copies the manifest, lock and toolchain into a temporary directory, selects edition 2021 for RenderCore and appends a wrapper exposing `hillaire_raymarch` only in that temporary copy. It builds release mode with `--offline --locked`. Use `quality` or `flight` for separate runs. To retain and check raw timings use

```sh
out=$(mktemp -d)
python3 -ISB designs/tools/daylight/probe.py bench > "$out/batches.csv"
python3 -ISB designs/tools/daylight/probe.py report < "$out/batches.csv"
```

## One height integral, three colors per term

The target is the R8 plane-parallel gas model for an observer 0–8,000 m above its density floor, sun elevation 0–π/2 radians. R8 clamps camera density at ground, extends every view 45 km and every solar ray 28 km, uses an empirical ambient term and omits a solar disc. See [Bruneton's separation of phase functions](https://ebruneton.github.io/precomputed_atmospheric_scattering/atmosphere/functions.glsl.html) and [Hillaire's sky and atmosphere technique](https://doi.org/10.1111/cgf.14050) for related approaches. The equations and checks below target R8 specifically.

For unit view `d` and sun `l` let `v=d.y`, `c=clamp(dot(d,l),−1,1)`, `u=c²` and `q=(1+40(1−c))^(−3/2)`. At fixed atmosphere, height and sun elevation, the camera density and both transmissions in R8 depend only on v. Pull the angular terms outside the integral. With `g=0.8` the Mie denominator contains `(1+g²−2gc)^(3/2) = 0.008 / q`. For each RGB channel the result is

```text
L = C + (1+u)(A + B q)
A = Σ 14 T ds · βR ρR S · 3/(16π)
B = Σ 14 T ds · βM ρM S · 3·0.36/(8π·2.64·0.008)
C = Σ 14 T ds · βR ρR · 0.08
```

T is transmission at the start of a camera interval, S is the sampled sunlight at its midpoint and `ds=2812.5 m`. Both legs retain RGB extinction `βR ρR + 1.11 βM ρM + βO ρO`. The large angular control already factors phase out of the inner loop. It keeps R8's center knots and `0.48π` angular limit, so the pole still samples a lower, azimuth-dependent ring. `remap` uses the same 200×100 texel count but includes endpoints on both axes and stores radiance at half chord distance `√((1−c)/2)` and signed `√|v|`. Its lookup uses one bilinear sample.

For nonnegative sun elevation let `D=3500 l.y`. R8 uses eight sun heights `h+(j+½)D`. The sum for scale H factors into `exp(−h/H) Σ exp(−(j+½)D/H)`. Prepare the two scalar sums once per sun. The triangular ozone profile is the sum of positive ramps at 10, 25 and 40 km with weights `(1,−2,1)/15000`. For each knot k put `p=h−k`. The last `n=clamp(floor(p/D+8.5),0,8)` samples are nonnegative. Their mean index plus half is `8−n/2`, so the sum is `n(p+D(8−n/2))`. A tie includes a zero. Below `D=1e−8 m` use `8ρO(h)`, introducing at most `32D/15000` absolute density-sum error. This shortcut requires a non-descending solar path.

### Two filtered reads

The `abc` control stores A, B, C by row at 256 endpoint knots. In column i use `r=2i/255−1` and `v=r|r|`. Its reader samples all three row centers at `x=(128+127.5 sign(v)√|v|)/256`. `dual` instead stores `P=C+A`, `Q=¾(C+2A)` and B. For `t=4u/(3+u)` sample `mix(P,Q,t)` at `(x,(½+t)/3)` and B at `(x,2.5/3)`. Multiply the first by `1+u/3` and add `(1+u)qB`. Indeed `(1+u/3)(1−t)=1−u` and `(1+u/3)t·¾=u`, so the first term recovers `C+(1+u)A` exactly before quantization. Horizontal interpolation commutes with this identity. Both weights are nonnegative. `_pack` entries explicitly pack and unpack half pairs before the render-target write. This comparison measures the net effect of conversion on one device.

The single RGBA16F table shrinks from 160,000 to 6,144 logical bytes. Each of three rows still integrates its own column. The discrete producer runs 12,288 camera steps, versus 320,000 camera and 2,560,000 nested sun steps in `original`. No shaded-pixel count, physical allocation, bandwidth or frame-time saving follows from these counts alone.

All densities and transmissions are in [0,1] in the mathematical model. The positive camera weights sum to at most 45 km before multiplication by 14. For the continuous path the transformed quadrature integrates the linear Jacobian exactly and the tail weight cannot exceed its length. With the largest R8 coefficients, `A≤1.245`, `B≤5.123` and `C≤1.669`. Since `0≤q≤1`, every unrounded radiance is below 14.41, and every small-table entry below 5.13. This gives ample binary16 range for the stated model. It gives no guarantee on rounding error or changed lighting coefficients.

### Align the downward knots with the ground

`floor_pack` keeps exactly 256 columns. At eye height y the j-th midpoint reaches the floor at `v=−y/((j+½)ds)`. Its density has a slope discontinuity there. Uniform interpolation across that change can dominate the error. The 16 breakpoints need only 16 of the 128 nonpositive knots.

* Columns 0…75 use `v=−y/(ds(½+i/5))`. Every fifth column is an exact crossing. More negative slopes than the first crossing give the same clamped column. At high altitude some knots extend below −1 as guards. These evaluate scalar heights only. The phase always uses the physical direction.
* Columns 75…127 continue linearly in v from the last crossing to zero. Columns 127…255 use `v=((i−127)/128)²`. Five intervals per crossing leave 52 intervals before the horizon. This split is an empirical choice.
* For descending rays define `a=−v ds/y`. Recover `i=max(0,5(1/a−½))` above `a=1/15.5` and `i=127−52·15.5a` otherwise. The formulas meet at 75. For upward rays use `i=127+128√v`. The shader guards the divisions. At ground every downward column is identical. Sample at `(i+½)/256`. The changed mapping needs a matching producer and reader.

### Separate continuous target

`air` and `air_pack` replace step-start transmission with continuous attenuation. `air_remap` uses the same integration with the large one-read layout. These change brightness and need separate art review. For an exponential density over a linear segment of height range D, the mean equals the lower-end density times `E(D/H)` where `E(x)=(1−exp(−x))/x`. The camera uses endpoint density differences divided by x except below `1/32`, where `1−x/2+x²/6` has remainder bounded by `x³/24`. Solar means use `expm1` on the host. For a positive ramp starting at `p=low−k` the mean is `max(p,0)+½D clamp((p+D)/D,0,1)²` by trapezoid or triangle area. At zero rise use the lower value.

Integrate the source along the above-ground length b with 12-point Gauss–Legendre on [0,1]. Map `t=bu²` ascending or `t=b(1−u²)` descending and multiply weights by `2bu`, concentrating samples at lower altitude. If the ray reaches ground the remaining length a contributes `T(b) a E(a σground)` times its constant source. This analytical tail preserves the reference convention. Opaque geometry must still clip the visible sky.

## M5 readback

[main.rs](main.rs) draws separate fragment programs via wgpu 30.0.2 Metal, then verifies positive finite RGB and alpha one over full RGBA32F diagnostic captures. [score.rs](score.rs) compares each channel against the actual 16×8 R8 Rust march or, for `air*`, an independent continuous integral. The latter uses binary64, 512 camera × 128 solar midpoints in unwarped distance, with constant-medium Beer weight on every camera segment. Every 31st row was repeated at 2048×512. Across 188,160 channels the difference was RMS 0.00000907, peak 0.00005248. This measures convergence on a subset.

For heights 0, 50, 2,500, 4,500 and 8,000 m use sun elevations 0, 1e−7, 0.01, 0.35, π/4, 1.4 and π/2 radians. Each 256×192 product grid combines 192 regular azimuths including both seam endpoints with 64 concentrated near the sun and 128 regular elevations including both poles with 64 concentrated at solar elevation. This gives 1,720,320 rays per arm. RMS pools RGB errors per sample, without solid-angle weighting. Peak relative error is the largest absolute error divided by its positive reference channel. PQ max applies the 203-nit paper white, 10-bit PQ code scale to the regular 192×128 region before rounding, without grading or compositing. These are sample maxima.

| Producer | RMS vs target | Peak relative | RMS vs continuous | PQ max | Floor RMS | Floor peak relative |
|---|---:|---:|---:|---:|---:|---:|
| original | .0065723 | 32.909% | .0317874 | 27.8016 | .0106546 | 2.320% |
| fast_sun | .0065723 | 32.909% | .0317874 | 27.8016 | .0106546 | 2.320% |
| remap | .0007093 | 1.263% | .0311444 | 1.3008 | .0042519 | 1.195% |
| abc | .0003906 | .231% | .0312633 | .2462 | .0022882 | .793% |
| dual | .0004326 | .234% | .0312464 | .2495 | .0023339 | .796% |
| dual_pack | .0002439 | .210% | .0315188 | .2199 | .0017752 | .752% |
| floor_pack | .0002420 | .115% | .0315140 | .1203 | .0004252 | .097% |
| air_remap | .0007089 | 1.262% | .0007089 | 1.2921 | .0027859 | .533% |
| air | .0003957 | .164% | .0003957 | .1720 | .0010437 | .165% |
| air_pack | .0002228 | .228% | .0002228 | .2371 | .0005469 | .127% |

The floor columns are a separate 223,872-ray stress set. For each 200 m increment through 8,000 m, solar angles 0, 0.01, 0.35 rad and 128 azimuths spaced 0.002 rad about the sun, test every physical direction at which a discrete camera midpoint reaches ground. Many such rays would be occluded. These inputs deliberately expose a discontinuity in the derivative of the model. `floor_pack` reduces the sampled peak on this set by almost eightfold relative to `dual_pack`. With the continuous model, explicit packing improves pooled RMS but raises the peak on the main grid.

### Motion and cuts

For each of four 64-frame tracks draw 128×40 rays per frame at 0.0008×0.0005 rad spacing. The first three climb 2.5 m per frame, equivalent to 150 m/s at 60 Hz. Start at the horizon at ground, pan across grazing rays from 2,420 m and turn around the pole from 4,340 m. The last switches between 5 m at low sun and 4,500 m at high sun every 16 frames. Rebuild for each frame. Score the signed PQ residual for each fixed pixel and channel and its change over adjacent frames within each track. This isolates representation error while the reference itself moves. It does not simulate exposure, display quantization or temporal reconstruction.

| Peak PQ residual / peak adjacent residual change | Horizon | Grazing | Pole | Cuts |
|---|---:|---:|---:|---:|
| original | 1.135 / .137 | 1.797 / .189 | 3.114 / .318 | .995 / .977 |
| remap | .396 / .145 | .691 / .162 | .109 / .107 | .269 / .240 |
| dual_pack | .093 / .097 | .261 / .131 | .089 / .144 | .084 / .135 |
| floor_pack | .089 / .124 | .088 / .146 | .089 / .144 | .077 / .112 |
| air_remap | .388 / .168 | .610 / .160 | .107 / .107 | .272 / .242 |
| air_pack | .097 / .090 | .158 / .082 | .082 / .145 | .090 / .093 |

Using the preceding `air_pack` image at the three cuts instead of refreshing gives peak error 345.241 codes. This is a stale-image control. The pole turn also shows a real tradeoff. `remap` has a smaller peak adjacent error than `floor_pack` there.

## Fenced timings

Each arm stages a 48 B uniform per frame including the host preparation of **both** lighting models, encodes commands, submits through completion, draws a full-screen pinhole sky in RGBA16F and copies one aligned 32-pixel strip per frame. All this work including queued writes and clearing the destination buffer is timed. Mapping, validation, hashing, allocation, bind group and pipeline creation are outside. Each batch has its own fence, 24 frames at 2560×1440 and 48 at smaller sizes. Dynamic refreshes on every frame with changing observer and sun. Held fixes the observer and sun and bakes once per batch. Both rotate the camera.

Rotate through ten arms in paired forward and reverse order. After 20 warmup rounds retain 40 rounds per resolution and mode. Each arm occupies every slot four times. The reported p95 is nearest-rank on **batch averages**. The report also gives median paired percentage change vs original and counts wins against the matching large remap. All strips were positive and finite with correct alpha. Each arm's digest changed between consecutive rounds. The CSV verifier checks ordering, coverage and complete records.

Two M5 runs on a shared host gave the following microseconds per frame at 2560×1440. The repeat had substantially higher host setup and encoding costs. These are wall-clock batch measurements.

| Producer | Dynamic median / p95 | Held median / p95 | Repeat dynamic / held medians |
|---|---:|---:|---:|
| original | 240.14 / 286.33 | 148.41 / 175.11 | 285.66 / 191.78 |
| fast_sun | 178.82 / 227.51 | 146.56 / 170.80 | 226.83 / 190.28 |
| remap | 129.99 / 177.18 | 96.80 / 101.66 | 175.88 / 140.63 |
| abc | 130.39 / 172.49 | 118.60 / 143.70 | 177.24 / 163.10 |
| dual | 132.47 / 182.38 | 120.00 / 147.04 | 181.72 / 165.81 |
| dual_pack | 132.91 / 190.45 | 120.05 / 145.44 | 179.34 / 165.20 |
| floor_pack | 138.95 / 208.85 | 125.99 / 150.98 | 188.37 / 169.32 |
| air_remap | 133.13 / 177.23 | 96.69 / 121.76 | 179.47 / 139.45 |
| air | 133.83 / 182.79 | 120.11 / 137.67 | 186.12 / 164.14 |
| air_pack | 134.67 / 178.78 | 120.26 / 145.06 | 179.44 / 165.54 |

The accuracy candidate for R8 is `floor_pack`. At 1440p its median paired reduction vs `original` was 42.2% dynamic and 15.2% held on the first run, then 38.1% and 12.9%. It beat `remap` in only 9/40 dynamic and 1/40 held pairs on the first run. Prefer to test `remap` first when frame cost dominates. At 1600×740 dynamic, `original`, `remap` and `floor_pack` were 158.32, 100.88 and 100.08 µs on the first run. Small differences there do not justify a speed claim. The three-read `abc` control also shows that two reads alone do not establish a performance win.

A further clean build using the [shared device helpers](device.rs) reproduced every grid, crossing and motion metric above at the reported precision. The original / remap / floor_pack medians were 235.60 / 125.39 / 134.93 µs dynamic and 147.51 / 95.66 / 125.15 µs held at 1440p.

## Integration boundary

The experiment uses one fragment pass for the table and one for the sky, one 48 B uniform block in the probe layout, one clamp-linear sampler, one sampled texture, explicit LOD zero and no compute, storage textures, frame history or simulation traffic. Its diagnostic color writes alpha one to catch missed pixels. A candidate in D39 would replace the existing neutral clear-day producer and reader together, honor reverse-Z `GreaterEqual` with depth writes disabled after opaques and preserve scene alpha. Certify the actual bind layouts, format capabilities, PSO budget, layer ownership and pipeline costs before selecting any path. ML keeps the analytical sky. There is no mobile timing inference.

* Key the table on the full altitude, sun elevation, atmosphere, selected representation, sky mode and device epoch. Rebuild on changes before sampling. Orientation and sun azimuth alone need only transform the unit directions into the solar frame. Validate and publish table plus matching reader parameters atomically, and retire the previous backing only after its fence. Reject stale captures after cuts or device recovery.
* This experiment does not change transmittance or multi-scatter resources, aerial perspective, clouds, local air, shadows, probes, lamps, post, temporal history or gameplay. Keep the existing path for stylized skies, negative sun elevation, spherical geometry, horizontally varying media and other unsupported inputs. Direct sunlight, artistic twilight, physical validation, image review and mixed-frame pacing remain separate gates.
* A fully visible sky and a CPU-fenced batch on one adapter do not price partially occluded scenes, upstream dependencies, motion under the real camera or platform power and thermal limits. Recheck the precision of filtering, half conversion and trig on each target. In particular, a small logical table can cost more per visible pixel than a single fetch from a larger one.
