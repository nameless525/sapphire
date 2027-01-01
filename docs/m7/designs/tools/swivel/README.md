# Keep hold of the cup when a utensil passes

In the [inn handoff](../load_transfer/README.md), the resident swivels one elbow by **12°** to clear a passing tip while both palms stay on the cup. The arm starts moving at tick 104, returns to rest at tick 123 and leaves the decision at 126 open. The dry handoff, wet descent and cancellation all replay. The wet binding is a separate take. Only the dry tape can change to cancel at 126.

From the kit root, use Python 3.9+, current stable Rust and `nm`. All builds use temporary storage.

```sh
python3 -ISB designs/tools/test_m7_swivel.py
python3 -ISB designs/tools/test_m7_swivel.py --trace
python3 -ISB designs/tools/test_m7_swivel.py --overlay | python3 -ISB designs/tools/load_transfer/swivel_studio.py
python3 -ISB designs/tools/test_m7_swivel.py --benchmark
```

The 24-knot JSON uses metres, degrees and the dry take’s **discrete** moment norms in N·m. The overlay adds that record under `swivel` to the edited three-take trace. The pipe checks [Studio's display copy](../load_transfer/swivel_studio.py).

## What the motion has to anticipate

* **The trap.** Greedy braking toward neutral runs out of approved moves on 107→108. An [independent check](enclose.py) clears neutral through 108. Even off the grid, a swivel from rest at ≤10,800°/s² can then turn at most 1.5° by 109. A point nine tenths of the way from wrist to elbow travels at most `0.9 r π/120`. Adding that to its neutral distance leaves over 1 mm of overlap with the tapered forearm envelope.
* **The load.** In a [separate 36-edge test](pulse.rs) a uniform two-link arm sees a 30→45→30 N pulse. A 30 N plan replayed under the real pulse stays below 16 N·m at every shoulder knot but exceeds **19.62 N·m at 5.5**, against an 18 N·m cap. Planning with the pulse starts the turn three ticks earlier. At tick 10 the arm can continue to 20° or back out at 16°. Both return to rest. A 55 N pulse yields no certified plan.
* **The choice.** Even with no obstruction, two final edges to rest at +4° or −4° require opposite speeds at their only common angle, 0°. Each exit is reachable after a five-edge preparation. No preparation keeps both open. [Tests](tests.rs) reject the angle-only intersection and compare every state and cost with [direct enumeration](reference.rs).

## Derivation

[The solver](solve.rs) uses the [elbow circle of Tolani, Goswami and Badler](https://www.ambarish.com/paper/Tolani_Goswami_Badler_IK.pdf#page=12) and [backward reachability](https://rvl.cs.toronto.edu/backwards-reachability/). The shoulder is the origin, the wrist is `W = d n`, and the elbow is `E = h n + r p`. For lengths a,b take `h = (a²−b²+d²)/(2d)`, `r² = a²−h²` and `p = (cos θ, sin θ, 0)` in an orthonormal frame. Reject degeneracy. The chart covers −32° through +31°. The fixtures allow the nonnegative half.

For fractional time u on a 60 Hz edge, integer speed indices k,j ∈ [−2,2] differ by at most one. Velocity in degrees/s is `120[k+(j−k)u²(3−2u)]`. Integrating gives `θ(u)=θ₀+2ku+(j−k)u³(2−u)`, in degrees. The angle advances k+j cells without reversing and acceleration vanishes at each end. One speed change contributes exactly `32π²` to the integral of squared angular acceleration in radians. This cost measures swivel smoothness alone.

**Moving clearance.** Model a tapered link from fixed A to E by spheres at fraction t with radii varying linearly. Use R for the initial radius plus tip radius and Δ for the link’s radius change. For tip center P, squared separation minus squared radii is

```text
B − 2tH + Ct²
B = |P−A|² − R²       C = |E−A|² − Δ²       H = (P−A)·(E−A) + RΔ
```

For positive B require H below the minimum of `(B+Ct²)/(2t)` on (0,1]. This is √(BC) if B<C and (B+C)/2 otherwise. For fixed t and angle, squared separation during affine tip travel falls below linear interpolation by `u(1−u)|chord|²`. Test the two endpoints and midpoint with B reduced by total tick travel squared / 16, covering both half chords. Inflating one midpoint sphere by half travel instead needs a 14° turn in the regression. The two half chords still reject a clear 240 mm parallel pass.

**Torque over the edge.** Use radians here. Let G be apparent gravity, F and M the external force and couple at W, m the two link masses summed, and f the forearm mass. Measure rod fraction from the fixed end toward E. Its mean is ½ and its second moment s is ¼ for midpoint masses or ⅓ for uniform rods. Integrating distal moments gives

```text
Aₑ = r [α(n × p) − ω²p]
Tₛ = [msE + f(½−s)W] × Aₑ − ½[mE + fW] × G − W × F − M
Tₑ = (W−E) × [f(½−s)Aₑ − ½fG − F] − M
```

At fixed angle, torque is affine in acceleration, squared speed and load. Bound its norm at the corners of their enclosing box, using both affine load endpoints. In the rotating basis the squared norm minus cap squared reduces to `c + b·p − (z·p)²`. For any x the upper bound `c+x²+(b−2xz)·p` follows by completing a square. Try x = z·p at −32°, 0° and 31°. Any successful tangent suffices. All clearance and torque tests now reduce to linear projections of p. Guard each projection by 0.008727 times its coefficient norm for half a degree, plus 10⁻⁹ in its own units. Require every cell traversed. The floating-point guard is empirical.

**Keep all choices alive.** A word records 64 allowed starting angles per speed transition. Shift viable successor words back by k+j, intersect with each edge mask, then union possible controls. At a player choice intersect the suffix sets at the **same** angle, speed and remaining budget. By induction a prefix bit permits every exit, each with its own continuation. Minimize worst-case changes, then distance after braking toward neutral. All exits require rest, so the remaining change count is `|k|+2q`. Only speeding up consumes a pair. For eight changes store q=0…3 for all speeds plus q=4 only at rest. This costs 21 words (168 B) per layer versus 360 B for nine uncompressed budget layers. Optimality applies only to the retained graph. Empty sets mean unknown. Never advance a failed path.

## Can the elbow hide the mark?

The arm and the [eye track](../fixation/README.md) overlap at 120–125. Check each eye against **the entire stripe** before choosing a gaze path. In world mm every point of every possible ray satisfies X ≥ 34, Y ≥ 1294 and 2Y−X ≥ 2550. Check the two endpoints with the head depth guard. Each inequality is affine, so it holds along a ray and across linearly moving endpoints.

On the [three edited tracks](../test_m7_swivel.py), all resident arm centers through the wrists and the passing tip satisfy 2Y−X ≤ 2260. A ball of radius 43 spends at most 43√5 in this projection. Even using that radius for every section, the separation is greater than 86 mm. Maren's arm centers through the wrists stay at X ≤ −34. With radius 43 that leaves 25 mm. All opposed pressure strips stay below Y = 1241, leaving 53 mm.

[Directed intervals](enclose.py) bound the actual curved elbow and tip through the last authored swivel edge. Use affine center tracks for the remaining arm and pad proxies in this check at 120–132. The half-spaces certify only these shapes. Keep the separate eye solver for the costume strips. The result says nothing about the utensil shaft, modeled fingers beyond the pads, hair, cloth or final rig decoding.

## Independent checks and costs

[Inn replay](inn.rs) compares **771** accepted frames with [unchanged Stage playback](../load_transfer/episode.rs). Each take changes 18 right elbow poses and 20 sole force distributions, including neighboring accelerations. All 60 old force witnesses fail the edited demands. Grips, other joint positions, both mass ledgers, inventory, owner and next Stage state agree. [Python](../test_m7_swivel.py) reruns the original geometry, pad sweep, dynamics, joint and transaction tests on the overlay.

Check the selected paths with directed integer intervals at scale 10¹⁸, 32 subdivisions per edge, world-space cross products and direct quadratic minimization. The ideal taper clears the 17 mm tip by **at least 5 mm** and the arm and tip clear the counter by 25 mm. Conservative shoulder/elbow upper bounds are 22.876/7.838 N·m. The pulse alternatives clear by at least 2 mm with bounds of 16.372/8.550 N·m.

[Packed playback](packed.rs) uses a [test adapter](access.rs) appended to a temporary copy of AnimCore v2. Warm the bend from ticks 0–101 and advance only on actual knots. In each of 23,552 bins, bound each pole component by its midpoint ± (1.5 × maximum angular travel from center + 2.5×10⁻⁷). Bound octahedral normalization and folded codes with monotone f32 operations, including both signs across zero. Run the unchanged [K5 fitter](../motion/limb.rs) on all 132,302 candidate code/history pairs including repeats. Guarded errors are under 0.062 mm at the elbow, 0.044 mm at the wrist and 0.068 mm between packed and reconstructed tips. The uniform 43/38 mm capsules retain 11.57 mm clearance after allowing for tip travel. This assumes the pole guard and exact prior-knot history. Quantized motion lacks a continuous torque proof.

Local single-thread elapsed medians on shared macOS arm64, rustc 1.99.0, optimized with overflow checks. Four warmups and 16 measured rotating batches per arm. These timings exclude compilation, diagnostics, interval and packed audits, serialization and Studio.

| Work | First arm | Second arm |
|---|---:|---:|
| 23-edge inn plan, 256/batch | 3.703 µs fresh | 2.759 µs reuse |
| 10 common + 2 × 26 branch edges, 256/batch | 15.410 µs fresh | 7.202 µs reuse |
| Inn suffix table alone, 512/batch | 4.371 µs direct | 0.142 µs packed |
| All edges blocked, 512/batch | 0.253 µs direct | 0.142 µs packed |
| Three accepted takes, 771 frames/batch | 2.148 µs/frame original | 2.168 µs/frame edited |

Reuse retains nine masks keyed by exact previous load in a fixed model. Scan the 64 centers. Binary projection search with reuse took 4.782 and 8.794 µs here. The inn needs 2,392 B of transitions, 4,032 B of suffixes, 48 B of path and a 256 B compiler before other temporaries. Playback measures the ledger, triplets and verified drafts with a prepared path. The two playback ranges overlapped.

Use this as a private [D1](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md#traversal-contacts) proposal before the [inn handoff](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#inn-transfer) is admitted. Fixed shoulder and wrist, a nonrotating frame, synthetic caps, up to four affine spheres and 64 edges per span are deliberate limits. A real [D8](../../subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md#traversal-reach) corner needs moving supports and a coupled-body proof. The utensil shaft, surrounding people, skin, real joint limits and device costs remain outside this [D16](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#limb-lock) control. No [AK20](../../m7-animation.md#ak20) qualification follows.
