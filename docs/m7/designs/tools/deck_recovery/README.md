# Catching a fall on a turning ferry

A rider stands 2 m off the turn axis. The ferry turns at 0.65 rad/s. She starts with zero speed relative to the deck. In the [turning case](tests.rs), the proposed second pressure point lies **260.66 mm outward and 42.30 mm along +Z** from the first. A take planting the free foot 170 mm outward fails. A take planting it at (240, 40) mm passes. Mirroring the turn reverses the longitudinal correction. Ignoring rotation asks for no step at all.

This M7 offline pilot evaluates two distinct situations. A rider still on one foot can try an authored catch step. An actor already down can choose among approved get-up takes, using the actual fallen orientation and a continuous elbow clearance test. A failed step cannot invent a fall or a new impact. Unsupported or unresolved cases return a refusal. All events, contact results and directions in this directory are synthetic.

Run from the kit root with rustc 1.99 and Python 3.9+.

```sh
python3 -ISB designs/tools/test_m7_deck_recovery.py -v
python3 -ISB designs/tools/test_m7_deck_recovery.py --benchmark
python3 -ISB designs/tools/test_m7_deck_recovery.py --cpu
```

The third command uses POSIX child process accounting. The first two require only the standard toolchains. [lib.rs](lib.rs) contains the admission path. [main.rs](main.rs) is a fixture reader and timing harness for trusted test inputs. Neither defines an engine API or asset format.

## Measure the motion in the right frame

[D3 §5.3](../../subsystems/01-character-and-physics/m7-d3-physical-response.md#ak16-weight) measures apparent motion relative to the landing support on the owner clock. Keep its body and loaded channels. Use [D8 §3.2](../../subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md#carrier-path) for each confirmed placement. For the inertial comparison in [D16 §5.1](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md), [Frame::inertial](capture.rs) uses physical seconds. On a smooth horizontal segment let `J(x,z)=(z,−x)`, `R=cos θ I+sin θ J`, `s=θ′`, local owner seconds `u`, and `r=u′`. For translation `o` and center `q(u)`,

```text
x′  = o′ + s J Rq + R qᵤ r
x″ = o″ + s′ J Rq − s² Rq + 2s J R qᵤ r + R(qᵤᵤ r² + qᵤ r′).
```

A held local pose still needs centripetal force. A 60 kg rider at 2 m and 1 rad/s needs 120 N horizontally. At friction 0.2 only 117.72 N is available. A local difference alone misses this. Inputs are one-sided derivatives. Split at cuts, impacts, path, mass, support or rate changes. Never extrapolate a live carrier or turn a computed force into a kick.

## Solve for the load shift before testing the takes

[Input::plan](capture.rs) is the narrow case of constant yaw speed, constant horizontal translation acceleration `a`, a level plane, constant center height `h`, no other forces and zero angular momentum rate about the center. Opening axes coincide with world axes. Both pressures follow the same rigid path. The hypothetical turn continues indefinitely. This is a boundedness test for an authored model. Actual ferry receipts can leave that model at any instant.

Set `g=9.81`, `w²=g/h`, `y=x−o`, and `P(t)` to the combined pressure point in deck coordinates. For `y″=w²(y−RP)−a`, the divergent component `ξ=y+y′/w` stays bounded exactly when

```text
ξ(0) = a/w² + ∫₀^∞ w exp(−wt) R(t) P(t) dt.
```

Hold `P=p` through `T` physical seconds. Then ramp linearly by `Δ` over `L=6/60` s. Keep both contacts, with the new foot carrying 3/4 of the weight at the end. Substitution into the integral gives

```text
D = w(w I − sJ)⁻¹
E = q + (dq + s Jq)/w − a/w² − Dp
M = R(T) D² [I − exp(−wL) R(L)]
Δ = exp(wT) wL M⁻¹ E
new foot pressure = p + Δ/(3/4).
```

Here `dq` is relative velocity in physical seconds. The last bracket is invertible because the norm of its subtracted operator is strictly below one. The slope term matters even on a stationary ferry. At `h=1.09 m`, `p=q=0`, `dq=(.3,0) m/s` and `T=.2 s`, instantaneous full transfer would ask for 182.21 mm. The finite, partial transfer asks for 281.21 mm.

For each affine pressure segment a particular solution is `a/w² + R[b P + 2s b J P′/(w²+s²)]` with `b=w²/(w²+s²)`. Match position and velocity using the two homogeneous exponentials. The final growing term vanishes by construction. [Motion::at](capture.rs) evaluates position, velocity and acceleration analytically. It uses integer subticks of 1/(60 × 16,384,000) s to choose the segment before conversion. The trace covers the opening through 15 ticks after transfer. The pilot uses unit owner rate for this step. It assumes the approved single-support window and initial unloaded foot already exist.

At a load fraction `l`, assign fractions `1−l` and `l` of `m(fₓ,g,f_z)` to the two pressure sites, where `f=x″`. Apply equal opposite forces to the deck at those same points for the report. The resultant acts through `RP` relative to the translating origin. Since `f=(g/h)(y−RP)`, its line passes through the center, cancelling all three moments. The deck path is prescribed. No deck dynamics are simulated. A rail taking load, varying height, external moments, noncoplanar grips or other bodies need independent wrench evidence such as the separate [load transfer study](../load_transfer/README.md).

### Continuous friction check

On an affine interval of duration `d`, `f″=w²(f−b₀)` where `b₀=a−s²RP+2s J R P′`. Let `C` bound its norm by the triangle inequality, `E` be the larger endpoint force per kg and `F=max |f|`. An interior maximum of squared norm requires `f·f″≤0`, implying `F≤C`. A second bound follows from the chord deviation `d² max|f″|/8`. With `k=(wd)²/8<1`,

```text
F ≤ min(max(E,C), (E + k C)/(1−k)).
```

After transfer the force is a constant, a rotating vector and a decaying vector. Bound the last two by their norms. For an unresolved tail, check eight more 1/16 s intervals with the continuous bound and apply the smaller remaining decay bound thereafter. On an indefinitely turning path the steady supremum is `|a|+w²(1−b)|p+Δ|`. A sampled violation or excessive steady supremum gives `Slip`. An upper bound below the friction limit gives `Fits`. Reserve 10⁻⁸ m/s² on each side and keep `Review` otherwise. The stance check refuses both negative outcomes. The formulas are exact in real arithmetic. The binary64 implementation uses fixed degree-18 series on reduced arguments, tested against independent functions, with no interval proof of machine rounding.

**Negative control.** With the [late alignment input](../test_m7_deck_recovery.py), the opening and both joins stay below 1.81485 m/s². So does the final orbit. The rotating and decaying forces align after the transfer. At 0.55 s the demand exceeds 1.849 m/s². The extra check reports `Slip`. In the ordinary ferry example friction 0.10 fails, 0.15 remains unresolved and 0.20 passes. A failed model never establishes that every possible different step would fail.


## From a pressure point to a legal take

[Takes::choose](lib.rs) borrows a validated bank with 1–32 ordered variants. It compares exact nonzero run, actor, occurrence, impact, support, actor and support generations, path, geometry, binding, mass-set and take revisions and cut serial. The report preserves the full fall sample, already accepted direction, phase and variant ordinal. A missing required trace is invalid. Stale identity refuses the evaluation. A physically failed candidate can yield to the next eligible ordinal. A nine-bit direction mask and half-open phase belong to each variant. The caller owns any grant, binding lifetime, cuts, support revocation, immutable snapshot and final publication. Repeat checks even on a held frame. A pure call has no persistent state, event emission or response advance.

**Catch.** In the pilot envelope a step stays on the free side, 120 mm or more laterally from the old plant and within 520 mm horizontally. Require the pressure point inside the new sole with 45 and 90 mm inset half-extents. These are synthetic values. Neither an individual leg's IK nor the whole body's reach follows from them. The unpinned foot follows the quintic smoothstep horizontally and `40 × 64 u³(1−u)³` mm vertically. Both velocity and acceleration vanish at the ends. The upper bound on speed uses derivatives 1.875 times horizontal distance and 138 mm per normalized interval vertically. Reject above 2.5 m/s.

[Pin evidence](pins.rs) keeps both resolved foot slots at each owner tick under [D1](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md#effector-slots) and its [rule for a moment on one foot](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md#short-support). Require approval for the existing bipedal exception. The old foot stays fully engaged. For qualification tick `k∈[7,15]`, the free foot lands at `k−6` with zero contact weight. Its independent on-patch flag must already be true. The next six increments of 10,922 give exactly 65,532 at `k`. The new load is still zero at that instant. Transfer follows over the next six ticks. Keep the witnesses through `k+21`. Check support-local sole centers in integer micrometres against the original target with strict distance below 149 µm, leaving a micrometre for nearest rounding. This samples the proposed path and pins. It cannot establish D8's live total slide requirement.

**Down.** The [AK16b control](matcher.rs) uses eight distinct pelvis tilts with two brace sides per tilt. Bind checks 16 unique pose IDs, side order, Q14 norms in [16,383,16,385], absolute inter-axis dot ≤30,000 and exact quarter-turn equivalence within each pair. Other banks require independent binding and a direct scan. For current axes `u,f` and authored axes `U,F`,

```text
a = uₓUₓ + u_z U_z + fₓFₓ + f_z F_z
b = uₓU_z − u_z Uₓ + fₓF_z − f_z Fₓ
score = u_y U_y + f_y F_y + floor(sqrt(a²+b²)).
```

Yawing the template by a positive quarter turn maps `(a,b)` to `(b,−a)`, preserving the exact integer score. Score each eligible pair once and reconstruct the second heading only when needed. Check each side independently. Validated norms bound `a²+b² ≤ (2×16,385²)² < 2⁵⁹`. Widen before multiplication and correct the binary64 square root seed using exact neighboring squares. The normalized pair gives the visual yaw. For a zero pair use a validated prior or default quarter turn. Within a group prefer the highest legal score, then lowest index. Only the first legal **outer** variant can win. Free-hand bits never waive obstruction checks. If no pair survives static filtering intact, the pilot uses the ordinary scan.

**Obstructions.** Up to four stationary blocker spheres in the same rigid frame include proxy radius and the declared error envelope. Measure in mm relative to the first plant for a step or the recovery origin for a get-up. For either elbow use `(±250,450−z²/640,z)` with `−400≤z≤400` in the selected yaw frame. Test the full parabolic arc. The foot and elbow use continuous interval boxes with known height extrema, 1 µm extra inflation and at most eight bisection levels, hence ≤511 nodes per path and blocker. Unresolved leaves block. The left-side midpoint rail forces the opposite arm even when both endpoints are clear. A carried item occupying that arm leaves the two-take control unfit. This proof covers those proxies only. An incompatible moving rail, hand load, body, garment, other geometry or uncertain path needs the ordinary conservative checks or a safe exit.

## Independent challenges and host costs

[Native tests](tests.rs) and the [Python reference](../test_m7_deck_recovery.py) passed on arm64 macOS 27.0.1, rustc 1.99.0 with Python 3.9.6 and 3.15.3. The runner builds optimized with overflow checks, contraction disabled and warnings denied. On x86-64 it also disables FMA. The library uses fixed-size values and borrowed slices. The host object had no allocator or banned math imports. Library assembly for arm64 macOS, iOS, iOS simulator and Android, and x86-64 Linux, Android and Windows MSVC had no instruction-line matches against the kit's [fused and banned math patterns](../fp_gate/fused.py). Only the host executed.

* Fourteen native tests include every 16-bit eligibility mask against the direct scan, 40,000 integer square-root checks, all nine headings over ten active phases, expiry, stale identities, mirrored obstructions, late fallback to ordinal 31 and 238 single-field faults across a 34-sample step.
* Nine Python tests include the native suite. Independent five-point world-position differences cover 384 instantaneous transports. Gauss–Legendre quadrature and fourth-order integration cover 193 step proposals, with 128 friction fits, 61 slips and four unresolved. Compare the proposed point to the integral within 3×10⁻¹⁰ m and sample the continuous force bound. Two traces provide 278 quarter-tick force checks, verifying opposite forces, pressure positions, moment closure below 10⁻⁹ N·m and separately integrated acceleration.
* Compare Q14 scores and yaw to arbitrary-precision integers and solve the cubic distance derivative for blocker clearance. Of 2,048 seeded cases, 1,890 lie outside a declared 5.1 mm leaf ambiguity band, including 77 refusals. Cover exact and near tangency separately. The remaining 158 have no independent winner claim.

[Elapsed samples](benchmark_arm64.txt) rotate the three algorithms for three warmups and 15 measurements of 128 batches × 256 queries. [Process CPU samples](cpu_arm64.txt) rotate separate children for one warmup and nine measurements of 1,048,576 queries per child using user plus system time including launch, setup, checks and output. Both compare all returned records, including refusals. Work counters are compiled out of timed loops. Rows use the fixed bank and a reproducible sequence of sampled orientations, eligibility and obstacles. Each cell shows median elapsed / process CPU ns per query. These are warm synthetic comparisons on a shared host. They exclude the surrounding production work.

| Case | Direct scan | Paired | Paired with deferred sweeps |
|---|---:|---:|---:|
| Both arms free | 68.66 / 100.61 | 36.67 / 60.48 | 52.56 / 73.87 |
| Rail | 82.08 / 123.41 | 50.17 / 80.15 | 54.99 / 84.63 |
| One hand | 54.51 / 81.71 | 56.17 / 93.64 | 112.17 / 175.44 |
| Mixed | 33.83 / 56.76 | 33.34 / 49.85 | 43.94 / 73.38 |
| Every path blocked | 369.17 / 237.26 | 219.19 / 207.06 | 639.33 / 409.20 |
| One candidate | 7.40 / 17.63 | 11.76 / 18.58 | 12.26 / 19.48 |

The direct reference visits only eligible bits in ascending order and skips the sweep if an incumbent already wins. Paired scoring halves the open and rail work from 4,096 scores to 2,048, with exactly the same 861 rail sweeps. Under mixed masks the count drops from 1,385 to 1,207. One hand and sparse inputs save none. Deferred sweeps cut the rail count to 483 at the cost of rescoring. With every path blocked they still issue all 4,096 sweeps and compute 9,216 scores. Keep that alternative out of selection. The mixed difference and the elapsed blocked ratio are unstable under load. The 50 ns matcher target remains open.

Measured separately, elapsed medians were 61.20 ns for the bank bind, 179.59 ns to bind 32 step variants including the bank, 60.03 ns for a turn plan, 433.70 ns for first-ordinal step success, 7,884.60 ns for 31 last-sample failures before ordinal 31 and 3,584.80 ns to plan and read 34 reactions. For the last measurement the range was 1,017.90–6,894.08 ns. Each probe runs three warmups and 15 samples with repetition counts in the capture. Never add their medians into a frame estimate.

**Storage on this host.** A 256 B pose bank, 8 B standalone bank borrow, 32 B take binding including that borrow, 56 B per variant, 32 B per matcher context and 32 B per blocker. A key-bearing fall is 176 B, the call context 112 B and the full report 296 B. The turn plan holds 304 B, including its 112 B proposal. One reading is 176 B. Each trace descriptor is 96 B plus 36 B per tick. At 32 independent spans × 37 samples that is 45,696 B in traces alone. These are offline payloads. Charge compiler stack including subdivision, aligned storage, provenance directories, alternatives, pins, old revisions, actual clips, readers and replay separately.

Keep [AK16 and S121](../../m7-animation.md#ak16) open. There is no body controller, impact or root writer, prediction of the player's next input, AK5a query, Jolt pass, PD response, rail load, renderer, new package or device result here. Preserve [D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) event ownership, actual physical fall evidence, accepted D36 timings and interruptions, current support and permission checks, full pose and final visual witness checks, independent views and all AK19 budgets. A missed required take stays a failure.
