# M7 contact field and moving support probes

Three different questions arise when a hand closes around a vessel or someone stands up on a moving cushion. Is a local surface normal usable? How far along the proposed path can the hand move safely? Does a contact remain seated between two displayed samples? The probes answer each question from different evidence. No probe publishes a pose, advances time, changes a load or feeds gameplay.

Run from the repository root with Python 3.9+ and rustc on PATH or in `~/.cargo/bin`. The test runner uses a temporary directory and no downloads.

```sh
python3 -ISB designs/tools/test_m7_contact_field.py -v
python3 -ISB designs/tools/test_m7_contact_field.py --bench
```

[lib.rs](lib.rs) is an integer, safe Rust, `no_std` library with fixed arrays and no heap, callbacks, cache or mutable global state. [main.rs](main.rs) allocates the host fixture banks and reads trusted test rows. [The tests](../test_m7_contact_field.py) compare against independent arithmetic and check exact native agreement with two scalar controls. Overflow checks are enabled in optimized builds. These are restricted CPU experiments. The integer domains below are local to the probes and add no wire format, engine dependency, PSO or shipping capacity.

The caller must pin every input and assign a nonreused revision covering the complete binding, geometry, provider, calibration, coordinate frame and motion segment. A matching number alone cannot establish those facts. Recheck after any edit and refuse a missing margin, stale binding or unsupported path before changing presentation state.

## 1. A derivative can change the fallback decision

[Deformation D4 §3.2](../../subsystems/01-character-and-physics/m7-d4-deformation.md) and [D9 §1](../../subsystems/01-character-and-physics/m7-d9-soft-tissue-upgrade.md) require the raw derivative of the decoded local field. For a trilinear cell, four taps at the signs `+++,+−−,−+−,−−+` estimate

```text
ĝx = gx + (hy hz / hx) ∂²d/∂y∂z
```

and cyclic permutations. Every sign triple has product +1, so weighting the yz term by the x sign preserves it. The identity holds while all taps stay in the same cell. At the origin of `d = .004 + .30 x + 100 yz` in metres with 1 mm steps, the true norm is .30 and the estimate is .40. Only the true norm triggers the .35 guard.

This survives R8Snorm storage. Give a 12 mm cubic cell direct ±80 mm codes `q = 6 + 3 sx + sy sz` at its eight corners with signs ±1. The centre distance is 3.780 mm. Its gradient norm is 40/127 ≈ .315, while the four selected corners give .420. At 5 mm offsets strictly inside the same cell the four taps still give .402. Changing the codes to `6 + 4 sx − sy sz` reverses the disagreement at both steps.

### Decision and bounds

- `sample` checks a nonzero matching revision, a certified inclusive sample box and all eight corners in a borrowed X-fast 32³ brick. The brick occupies 32,768 B, the query ≤48 B and the returned sample 40 B. The box must include the available halo. Coordinates are integers in 1/256 voxel units from 0 through 31. At an exact internal sample plane the cell starts there. At 31 the cell starts at 30 and the upper weight is 256. These are one-sided derivatives. A seam can change the normal. Any −128 byte in the footprint refuses the sample, even if its value weight is zero.
- Pitch on each axis is 1…255 eighths of a millimetre. Direct encoding uses ±80 mm. Residual encoding uses ±12 mm and adds one supplied base sample in whole µm, magnitude ≤1 m, and one derivative per axis in multiples of 1/65,536, magnitude ≤1. The inputs describe the decoded snapshot. The probe neither fits a capsule nor proves that the snapshot matches the source mesh.
- A cascade of 11 unrounded linear mixes produces one Q24 code value and three Q16 code slopes from eight loads. Z differentiation reuses the last two plane values. Y reuses four X rows. X mixes the four edge differences. The tensor control forms all four sums directly. With 127 as the largest absolute code, the value numerator is at most `127 × 256³` and any slope numerator at most `254 × 256²`. The final mix uses two nonnegative weights summing to 256. Forming a difference times 256 first can overflow i32.
- Let B be the band in mm, s the three pitch integers, P their product, V the Q24 sum and G the Q16 sums. The exact µm denominator is `127 × 2²⁴`. The numerator is `1000 B V + base_um × denominator`. For the raw derivative use common denominator `D = 127 × 2¹⁶ P` and component numerators `Nᵢ = 8 B Gᵢ sⱼ sₖ + 127 P base_g_q16ᵢ`. Absolute distance and gradient numerators are below 2⁵² and 2⁵⁰ respectively. The i128 guard checks `400 ΣNᵢ² < 49 D²` only inside the strict 12 mm band. The left side is below 2¹¹⁰. An additional conservative refusal applies when every absolute component is below one Q16 unit, even outside the band.
- The host reports D4's signed two-clamp distance and inverse-transpose normal in f64 for a signed diagonal scale in Q12 with magnitudes .25…4. Coordinates must already be mapped into the sampled brick. The test independently uses the real-arithmetic denominator `max(‖A⁻ᵀg‖, σ_min(A⁻ᵀ))`. No f32 evaluation order, hardware filtering or CPU/GPU parity is inferred. For any refusal the caller needs a separately qualified analytic alternative or an explicit failure.

**Why the distance cannot drive a sweep.** In an 8 mm cell set the corner codes to `4 + 3 sz − 100 X Y`, where X,Y are 0 or 1. From the lower XY corner at mid Z, the usable local derivative has magnitude .4724. The identity-scale distance is 2.520 mm. On the diagonal `X=Y=t` at mid Z the code is `4−100 t²`, reaching zero after only `8√2/5 ≈ 2.263 mm`. A full step by the reported distance crosses the surface.

## 2. A certified prefix for curved motion

[Finger posing D1 I18](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md) needs separate geometric evidence for the whole motion. `sweep` takes two simultaneous quadratic Bézier centre paths in one frame. Radii plus an explicit, independently certified outward margin must enclose the moving geometry throughout. Include fit, interpolation, rotation, quantization and any other deviation on both objects. An absent margin or mismatched revision refuses the query. Setting the margin to zero asserts exact enclosures. Three free samples of a rotating arm do not establish them.

World coordinates are in sixteenths of a millimetre within ±50 km. Subtract corresponding controls before any products. Each relative component must be within ±875 mm and total inflated radius R at most 256 mm. Write the relative controls as A, B, C and `q(X,Y) = X·Y − R²`. Three times the degree-four Bernstein controls of squared separation minus squared radius are

```text
[3 q(A,A), 3 q(A,B), q(A,C)+2 q(B,B), 3 q(B,C), 3 q(C,C)]
```

The Bernstein basis is nonnegative. Positive ends and nonnegative interior controls prove strict clearance across the closed interval. Otherwise bisect left first with de Casteljau sums scaled by 16. The scalar control instead bisects the quadratic, multiplies its coordinates and radius by a common 4 and re-forms the quartic at each visited node. Both check the root before setting up subdivision.

- Give the pair a remaining split allowance of 0…8. Spend it across the entire tree. At most 17 nodes are examined. The first undecided interval ends the search. `through = Some(k)` proves the closed prefix through k/256. Zero proves only the opening instant. `None` means the opening instant also lacks clearance. A short prefix is inconclusive about impact. Exact tangency cannot pass as strict clearance.
- Debit all splits against the owning search cap. Check every surviving blocker, use the minimum certified prefix and keep D1's independent bracket, angle, damping, current-pose and stable-ID requirements. The four-blocker control divides eight splits equally. Three local blockers permit a longer prefix than the earlier fourth blocker. The library does no broadphase or root refinement. Uncertain cases require the normal hold, repair or unfit path.
- At depth eight a control is bounded by `3(3 × 14000² + 4096²) × 16⁸ = 7,792,495,092,257,783,808`, within i64. The scalar coordinates stay within `14000 × 4⁸` in i32. A fixed stack holds at most eight right siblings including time bounds, ≤384 B. A quartic is 40 B. Sweep input and proof are ≤88 B and ≤6 B. These are data sizes, excluding compiler frames, spills and surrounding storage.

The reference test reconstructs the controls on every candidate interval from five exact squared distances. It covers moving blockers, tangency, initial overlap, exhausted budgets and rebases. One trajectory touches only at 1/3. All 257 dyadic samples clear, yet the proof stops at 85/256. A recovering arm follows `(±250, 200+1000 u(1−u), 800(u−.5))` mm toward a stationary blocker at `(±250,450,0)` with 100 mm combined radius. Both endpoints clear. Only the opposite side certifies the complete interval.

## 3. The seat can separate between displayed frames

[D4 §3.3](../../subsystems/01-character-and-physics/m7-d4-deformation.md) freezes settled samples before K. [D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) provides a separate physical path. For an explicitly **linear** displayed interpolation, `support` checks one ordered triangle and target witness on a single uninterrupted segment. Use one common patch frame and subtract the witness from each vertex at both endpoints. XZ is the horizontal projection and Y the signed height. The relative coordinates are in eighths of a millimetre with X,Z within ±40 mm and Y within ±32 mm. The contact revision must stay identical and nonzero. Deduct a supplied upper bound on combined vertical error from the tolerance, which is at most 2 mm. Independently establish that the projected witness remains in this triangle under any source uncertainty.

Let `Bᵢ(u) = detXZ(vⱼ(u), vₖ(u))` for cyclic indices. Each B is quadratic. Require all three strictly positive across the interval. For Bernstein controls a,b,c this means positive endpoints and either b ≥ 0 or ac > b². Edge contact, reversal and collapse require separate handling. Now `A = Σ Bᵢ` is strictly positive, so with remaining tolerance L the continuous height check reduces to two cubic inequalities

```text
Σ Bᵢ(u) (L ± vᵢ.y(u)) ≥ 0
```

For cubic Bernstein controls a,b,c,d put `t = u/(1−u)`. The sign inside is that of `a+3bt+3ct²+dt³`. Reject negative ends. Nonnegative controls pass. At a zero end factor out the endpoint root and check the remaining quadratic on the nonnegative half-line, reversing the coefficients if necessary. With positive ends and a negative interior control, a negative interval exists exactly when the cubic has three distinct real roots. Its root product is negative and three negative roots would give all positive coefficients. Thus two of those roots must be positive. Accept zero discriminant as a possible tangency. The exact nonpositive-discriminant test is

```text
(ad−bc)² ≥ 4(ac−b²)(bd−c²)
```

Scaling the controls by six keeps all coefficients integral. Each magnitude is bounded by `9 × 4 × 320² × (256+16) < 2³⁰`. The products and differences fit i64, and the final comparison uses i128 below 2¹²⁴ in magnitude. The support input is ≤96 B and two cubic rows need 64 B. Work is fixed with no time subdivision. The Python control instead reconstructs the power basis and evaluates extrema by exact signs of quadratic radicals.

**A missed lift.** Supply the following two endpoint triangles relative to the target in eighths of a millimetre.

```text
P = ((−20,−10,−20), (140, 54,−20), ( −20,−10,140))
Q = ((−100,42,−20), ( 57,−22,−23), (−102, 42,140))
```

All 17 samples at multiples of 1/16 pass with maximum 2 mm. At 17/32 the gap is `1665395833/830449472 ≈ 2.005415 mm`. Both directions fail the cubic check. A fixed-XZ example with exact endpoint locks misses by 3.125 mm at midpoint.

Only the displayed vertical residual of the declared triangle and target is checked. This leaves the analytical L12 shoulder and mesh fit, triangle selection, tangential lock, normals, forces, load ownership, nonlinear trajectories, changes of carrier, histories and the actual D7 substeps open. Split at genuine cuts and feature changes. Refuse uncertain coverage. A redraw or stale sample cannot justify a new support. No result qualifies a device, profile, engine hook or release gate.

## Reproduction and timing

One shared macOS arm64 host run with rustc 1.99.0 used `-O -D warnings -C overflow-checks=yes -C embed-bitcode=no -C llvm-args=-fp-contract=off`. Both methods receive the same inputs. Each pair runs 256 scans per arm, after a warm pair, with order alternating over 12 timed pairs. Timings are wall-clock nanoseconds per query. Ratios are the median of paired reference/trial times. The driver checks full output equality before timing, including refusal reasons and exact prefixes.

| Workload | Rows | Reference median ns | Trial median ns | Paired ratio | Trial faster |
|---|---:|---:|---:|---:|---:|
| Tensor vs fused point | 4,096 | 18.701 | 13.848 | 1.479× | 10/12 |
| Recompute vs split quartic | 4,096 | 45.301 | 29.091 | 1.605× | 12/12 |
| Same sweep bank, zero splits | 1,752 | 10.852 | 10.599 | 1.033× | 7/12 |
| Same sweep bank, eight splits | 1,324 | 105.979 | 51.456 | 2.152× | 12/12 |

The fixed seed mixes direct and residual reads in a single warm brick. 3,999 pass the point guard. The synthetic motion bank includes crossings, tangencies and distant paths. It produces 11,653 splits and 2,705 full prefixes. Zero-split work is shared and has no algorithmic saving. Scheduling noise was visible, with paired ratios of 0.923–2.136 for points and 1.300–2.091 for mixed sweeps. No timing threshold decides the tests. Point timing excludes the f64 host diagnostic and base generation. Sweep timing excludes fitting, proof of the margin, gathering and resolution. No triangle timing, cross-architecture parity or production saving is claimed.
