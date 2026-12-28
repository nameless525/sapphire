# Can the clear sky light a moving world within 112 bytes?

This optional D39 experiment uses the continuous clear-daylight source from [the sky trial](../README.md). A surface pointing straight down should receive zero diffuse irradiance from the open sky above it. A second-order spherical harmonic expansion leaks up to .028 of linear irradiance there in the trial. The proposed reader suppresses this error, even when the sun lies on the horizon. It needs the same 112 bytes of sky coefficients, an existing unit horizontal sun direction and extra fragment arithmetic. It requires **a different encoding and reader**. Keep the existing D39 contract until a joint migration is qualified.

Only use this for the unoccluded upper sky in NeutralPhysical. The test covers a plane-parallel clear atmosphere, altitude 0–8,000 m and sun vertical component 0–1. Keep direct sunlight, lower-hemisphere bounce, GI1 visibility, portal transfer, clouds, ground shadow, multiple-scattering corrections, RF1 reflections and stylized grades separate. A full sphere of constant radiance would wrongly lose all illumination on downward surfaces. An isolated overhead directional source drives the proposed reader to −.02372. A finite test of smooth skies does not prove positivity.

[Ramamoorthi and Hanrahan](https://graphics.stanford.edu/papers/envmap/) derive quadratic diffuse irradiance. [Hemispherical Lighting Insights](https://www.ppsloan.org/publications/hemilightTR.pdf#page=2) discusses the importance of hemispherical support. This trial exploits a particular additional symmetry. The sky is invariant under reflection in the vertical plane of the sun. In that frame only six of nine quadratic terms are independent. Spend the remaining three on fourth-degree terms, then enforce the value and slope at the poles without disturbing any low-order moments.

## What the CPU sends

Let v be the vertical coordinate of a unit sky direction, s the sun's vertical coordinate, φ the azimuth relative to the horizontal sun, and ρ = √(1−v²). For a given v, the clear-daylight source has the form

    L = C + (1+c²)(A+Bq)        c = a + b cos φ
    a = sv                     b = ρ √(1−s²)
    q = (41−40c)^(-3/2)

A, B and C come from the 12-node transformed integral in [project.rs](project.rs). To project every azimuth at once, compute five cosine moments fₘ = mean(q cos mφ). With D = 41−40a, E = 40b, H = (D+√((D−E)(D+E)))/2 and r = E/(2H), the denominator before exponentiation factors as H(1−r exp(iφ))(1−r exp(−iφ)). Since b ≤ 1−a, r ≤ .8. Matching the two absolutely convergent binomial series gives a [hypergeometric series](https://dlmf.nist.gov/15.2#E1) with parameters 3/2, m+3/2, m+1. Apply [Euler’s transformation](https://dlmf.nist.gov/15.8#E1) to obtain

    fₘ = H^(-3/2) r^m (1−r²)^(-2) Σⱼ Cⱼₘ (r²)^j
    C₀ₘ = (3/2)ₘ / m!
    Cⱼ₊₁,ₘ / Cⱼₘ = (j−1/2)(m+j−1/2) / ((j+1)(m+j+1))

Use terms j=0…15. The successive absolute term ratio is at most .64. The series divided by C₀ₘ is at least √(1−r²) ≥ .6. For m=0 all terms are positive. For m≥1 the negative terms are bounded by the corresponding binomial coefficients of √(1−r²). The largest |C₁₆,ₘ/C₀ₘ| for m=0…4 is .000371521 rounded up. The omitted series therefore contributes under 1.37e−6 relative error per nonzero fₘ in exact arithmetic. The higher moments vanish exactly when r=0.

With p = (1+a²+b²/2, ab, b²/4), the RGB azimuth moments Mᵢ = mean(L cos iφ), i=0,1,2, equal

    C δᵢ₀ + A pᵢ + B [p₀ fᵢ + Σⱼ₌₁,₂ pⱼ (f|i−j| + fᵢ₊ⱼ)].

Evaluate 2π ∫₀¹ dv by 24-point Gauss–Legendre. The first six integrands give J, Vₓ, Vᵧ, Qₓₓ, Qᵧᵧ and Qₓᵧ. Recover Qzz from J−Qₓₓ−Qᵧᵧ.

    M₀, ρ M₁, v M₀, ρ²(M₀+M₂)/2, v² M₀, vρ M₁

For a normal (x,y,z) with x along the horizontal sun, the standard order-two expansion of max(n·ω,0) after integration gives 3J/32 + n·V/2 + 15 nᵀQ n/32. Eliminate z² using 1−x²−y². Its six coefficients correspond to 1, x, y, x², y² and xy. The kernel's next Legendre coefficient is −3/32 since odd degrees above one vanish. The addition theorem gives three extra integrands, each multiplied by −3/32 and integrated with the same weights.

    P₄(v) M₀,  (5/8) vρ(7v²−3) M₁,  (5/16) ρ²(7v²−1) M₂
    P₄(v) = (3−30v²+35v⁴)/8

Use these as coefficients of P₄(y), xy(7y²−3), and (2x²+y²−1)(7y²−1). Modes m=3 and 4 are omitted. Pack nine f32 per channel, RGB channel-major, then one zero, in seven vec4s. The axis is separate frame data. At the zenith use any stable horizontal axis. No camera-to-CPU feedback is needed.

## Why the endpoint correction works

Let the nine coefficients above be c₀…c₈. At the downward pole the estimate has value d = c₀−c₂+c₄+c₆ and x derivative e = c₁−c₅−4c₇. Both should vanish. For a bounded upper-hemisphere source, a small tilt exposes a strip whose area and projected cosine are each first order in tilt. The up-minus-down identity I(n)−I(−n)=n·V then also fixes the upward pole and its slope.

Add −d F + e x G. Let t = y² and choose

    F = t P₃^(0,1/2)(2t−1)
    G = y t^16 P₂^(1,33/2)(2t−1) / 3.

Here P with a superscript denotes a [Jacobi polynomial](https://dlmf.nist.gov/18.5#E7). F is one at both poles and G has the sign of y there. The result is even under reversing the normal except for the original linear term. By [Jacobi orthogonality](https://dlmf.nist.gov/18.3#T1), F integrates to zero against 1, y², y⁴ after changing variable to t. The xG term integrates to zero against xy and xy³, with weight (1−t) t^(33/2). Symmetry cancels the other components. The correction preserves the spherical mean and all projections through degree four. The exponents 1 and 16 are empirical choices from a development sweep. Four squarings form t^16. [diffuse.wgsl](diffuse.wgsl) folds this correction into the nine basis values before the RGB dot products.

### Moving arithmetic to the producer

The `monomial` arm retains the three extra modes without the endpoint correction. Expand the degree-four terms on the host. For the basis `1, x, y, x², t, xy, t², xyt, x²t` the coefficient vector is

    c₀+3c₆/8+c₈, c₁, c₂, c₃−2c₈, c₄−15c₆/4−8c₈, c₅−3c₇, 35c₆/8+7c₈, 7c₇, 14c₈.

The `rebased` arm uses exactly the same correction, including both Jacobi factors. Move the polynomial expansion and the two residuals d, e to the CPU. The nine coefficients in the new order are

    d, e, c₂, c₃+12c₈, c₄+5c₆/8−c₈, c₅+4c₇, 35c₆/8+7c₈, 7c₇, 14c₈.

Multiply them by the following basis, with `u=t−1`.

    1−F, x(1+G), 1+y, x², u, x(1+y), tu, xyu, x²u

Expanding powers of t recovers the original polynomial. For example the c₇ coefficient is `−4x(1+G)+4x(1+y)+7xyu = xy(7t−3)−4xG`. The [portable tests](../../test_m7_daylight.py) check each coefficient independently over rational inputs, expand the Fourier series from the original binomial factors and verify the five low-moment constraints exactly. The [CPU evaluator](checks.rs) inverts the new packing for its comparison. The shader uses the new basis directly. Both formats carry 28 f32 including padding. Swapping the payload without switching its reader is invalid.

## Controls

Run `python3 -ISB probe.py quality` and `python3 -ISB probe.py cpu-bench` here with standalone rustc. Device modes `capture`, `bench` and `all` use the [same offline locked wgpu Metal backend](../README.md#reproduce) on macOS as the sky probe. Pipe the CSV from `bench` to `python3 -ISB probe.py report`. Builds use a temporary copy of RenderCore for det_exp_f32 and det_sqrt_f64. Transcendentals in the reference, timing controls and synthetic frame setup are diagnostic only.

The CPU reference uses 512 camera and 128 nested light midpoint samples with Beer segment weights, 96 Gauss–Legendre vertical directions and 256 mirrored azimuth pairs. Integrate the clamped cosine directly. For two skies repeat at double all four resolutions, giving .00000761 peak change over 5,004 channels. Compare the candidate against actual order-two irradiance, an equal-sized uncorrected encoding and an oracle including all degree-four modes. The latter needs eleven independent RGB coefficients under the symmetry. The order-two implementation differs from direct projection of the truncated kernel by at most .00001160 on the first cohort.

There are 45 development skies from five heights and nine solar vertical components, and 24 additional skies withheld from the exponent search. The grid spans 33 values of normal y with 18 or 19 azimuths, including the solar plane. Repeated pole directions are counted. Another 240 directions concentrate within .24 horizontal radius of straight down. Scores are linear channel RMS / peak absolute, equally weighted by sample. No clamping is applied.

| Cohort and channel count | World L2 | Three extra modes | Endpoint | Full L4 oracle |
|---|---:|---:|---:|---:|
| Development grid, 80,190 | .006354 / .028012 | .002014 / .009110 | .001384 / .009316 | .001670 / .009110 |
| Development near down, 32,400 | .016500 / .029845 | .004169 / .010575 | .000647 / .005468 | .004169 / .010575 |
| Held-out grid, 45,144 | .004649 / .024565 | .001175 / .009558 | .000941 / .009791 | .000957 / .007789 |
| Held-out near down, 17,280 | .016155 / .030426 | .004105 / .010425 | .000424 / .005358 | .004105 / .010426 |

The `monomial` reader matched the uncorrected three-mode response and `rebased` matched the endpoint correction within 1e−6 on every tested channel before any clamp. A simpler fix subtracting the L2 value at the downward pole times P₄(y) gave 1,029 development and 354 held-out values below −1e−7 near down, minimum −.00406. The proposed correction had none. Its worst grid error was slightly higher than leaving the extra modes uncorrected. A 129×129 grid of (s,v) checked Mie cosine moments against 256 mirrored pairs. The series reached 3.58e−8 peak absolute error. Direct 16-pair evaluation reached .000875 and 40 pairs reached 3.03e−8.

On the M5 CPU, median setup plus projection took 13.14 µs each for world and sun-frame L2, 13.26 µs for the three extra modes, 13.28 µs for the monomials and 13.21 µs for the rebased coefficients. Direct 40-pair evaluation with native sqrt took 13.97 µs. Direct 16 and 32 pairs took 13.62 and 13.52 µs. These are 48 warmed batches of 64 projections per arm after 16 warmups, with rotating forward and reverse order. Small timing differences on this shared host cannot establish a speed advantage for the series. Include 24×12 source iterations, the pack, 1,216 B logical read-only coefficients (36 node/weight pairs and 80 series terms in f64), 112 B output plus alignment, stack and in-flight copies. The projector performs no heap allocation.

## Metal readback and timings

The M5 test captures 128² RGBA32F values over three altitudes, five sun heights and three horizontal axes, including the zenith degeneracy and both normal poles. All 2,211,840 RGB channel comparisons **per arm** against the alternate CPU polynomial evaluation passed. The largest discrepancy was 4.96e−7. The rebased and monomial arms peaked at 4.08e−7 and 4.54e−7. Both sides share packed coefficients. The separate CPU clamped-cosine oracle measures the approximation error.

| Reader | 2560×1440 µs median / p95 | Paired change vs world | 1600×740 µs median / p95 | Paired change vs world |
|---|---:|---:|---:|---:|
| World L2 | 119.72 / 144.91 | — | 66.66 / 78.44 | — |
| Sun-frame L2 | 104.11 / 129.01 | −15.84 | 65.44 / 74.86 | −.37 |
| Three extra modes | 136.84 / 162.85 | +17.20 | 69.34 / 88.40 | +1.20 |
| Monomial | 125.95 / 150.97 | +6.29 | 68.43 / 90.94 | −.24 |
| Endpoint | 176.52 / 202.38 | +56.82 | 79.87 / 99.81 | +10.57 |
| Rebased | 159.25 / 186.26 | +39.25 | 78.98 / 97.23 | +10.15 |

Each warm batch draws 24 or 48 synthetic octahedral normal fields into RGBA16F at the larger or smaller size respectively. Rotate and reverse the arm order over 12 warmups and 48 measured batches. With zero-based round r and frame i, the sun's vertical component is (i+3r) divided by its maximum over all frames and rounds, spanning 0–1. An earlier fixed increment could exceed one after extending the test. The projector rejected that run. All numbers here use the normalized schedule.

Charge 112 B sky plus 16 B view writes per draw, CPU encode, queued transfer, reset of the diagnostic buffer, full-screen draw, one 256 B strip per draw and submission through completion. Exclude projection (priced separately above), allocation, pipeline setup and mapping. Check strip alpha, finite nonnegative data and changing digests. This is fenced throughput with a separate diagnostic pipeline per arm. No inference about frame latency, material throughput or physical DRAM traffic follows.

At 1440p the sun-frame L2 reader preserved the quadratic response and won 42/48 pairs against world L2. Moving the extra-mode expansion into the producer saved a median paired 11.04 µs with matching approximation error. Rewriting the endpoint coefficients saved 17.56 µs vs the direct endpoint reader. The latter two variants both cost more than world L2 at 1440p. A second clean build measured paired differences vs world of −16.12 µs for sun-frame L2, +6.27 µs for monomial and +39.32 µs for rebased. At 1600×740 the small monomial difference changed sign. CPU ordering also varied. In the repeat, direct 40-pair projection took 13.39 µs vs 13.44 µs for the extension.

## Integration decision

Keep this as an optional, display-only experiment. No change to D39's shipped assumptions or tier counts follows. In a candidate implementation give the reader an explicit mode tag in existing frame state. Publish sky mode, altitude, sun, daylight, weather, axis and device_epoch together, retaining previous in-flight uniforms through completion. Change only the clear upper-sky diffuse term. Preserve calibration and the engine's irradiance-versus-radiance and albedo/π convention. Keep sky-only irradiance separate from the ordered character update, terrain occlusion, direct sun, water, reflection probes, BI5, HI6 and indoor lighting. Fail back together on unsupported conditions and camera or device changes. Keep the existing analytic ML route and no extra compute. No test covers actual shader slots, a released device or power limits.

To admit a version, retain the holdout and negative tests. Compare matched neutral-gray spheres, eave undersides, roof edges, a cave entrance and character hair in the actual renderer. Sweep through sunrise, the zenith, flight and a hard transition to colored ground bounce. Disable other illumination for the isolated check, then restore it. A downward normal should receive no clear sky in isolation. Dirt, bounce and indoor lamps must remain when enabled. Check before and after film and temporal processing. Reject an axis seam, an unlit halo on an underside, erased ground response, a stale lighting generation or a cut-induced flash. Measure the real material shader, including branching and register pressure. Prefer the simpler reader where the scene or budget does not justify the added arithmetic.
