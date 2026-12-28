# Can the resident take the cup?

In the [Valley inn](../../m7-campaign.md#campaign), Maren offers a heavy cup. A resident steps in, grips the opposite side and speaks before deciding. These are synthetic controls for the contact portion of [AK20 beats 3–5](../../m7-animation.md#ak20).

Run from the kit root with Python 3.9+, a current stable Rust toolchain and `nm`. Builds stay in temporary storage.

```sh
python3 -ISB designs/tools/test_m7_load_transfer.py
python3 -ISB designs/tools/test_m7_load_transfer.py --trace > /tmp/inn.json
python3 -ISB designs/tools/test_m7_load_transfer.py --benchmark
```

| Take | What changes | Check |
|---|---|---|
| Dry | Both hands can carry the 2 kg cup alone. The receiving hand takes the full weight, then Maren lets go. | Inventory moves at tick 131. The single attaching socket changes at 132. The resident lowers the cup. |
| Wet | The receiver can sustain at most 4 × 12.5 × 0.25 = 12.5 N vertically. A solo hold requires 19.62 N. | Reject the proposed solo carry. Replay a separate two-hand descent to the counter. Custody stays with Maren. |
| Cancel | Same dry prefix through tick 125. A released choice at 126 reverses the transfer. | Resume from the same checkpoint. Retain one item, the original grip and Maren's custody. |

## What the controls prove

**Contact geometry and authority.** [Scene](scene.rs) gives each 60 kg actor 19 moving point masses. The cup is a rigid box with yaw inertia. Use 60 Hz inertial second differences. Sum each segment’s required force and its moment about the current center. Each body keeps its own mass during transfer. Include the item exactly once in the three-body problem. Keep [D3's relative momentum](../../subsystems/01-character-and-physics/m7-d3-physical-response.md#ak16-weight) separate.

[Episode](episode.rs) models a one-item confirmed ledger and an independent Stage consumer. A fresh hand reaches `65532` under the [I3 limiter](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md#effector-slots) before it takes any weight. Split the item with integer smoothstep shares `j²(27−2j)/729` over nine changes. Combining two splits gives denominator `729²`. At full retirement the outgoing share is already zero. Keep the current and next [D4 mass allocations](../../subsystems/01-character-and-physics/m7-d4-deformation.md#support-transfer) separate. The contact weights, inertial forces and attributed mass have different units.

Keep the previous socket through the switch instant. Compute the incoming local transform from both final sockets. Verify world reconstruction and neighboring samples on both sides for discrete velocity continuity. All proposed outputs remain private through validation. A failed input suppresses display and latches a cut even without an owed tick. A retry from the preceding checkpoint must use fresh authority. The test ledger accepts no Stage writes.

**Why moments matter.** A centered 600 N load on a rectangular sole with half extents 50 and 100 mm and friction 0.5 can pass net friction and pressure-point checks yet require 40 N·m of yaw. The maximum is at most `0.5 × 600 × √(0.05²+0.10²) ≈ 33.54 N·m`. At fully saturated horizontal friction, even 2 N·m of centered yaw can fail. These extend the [AK9 checks](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md) with explicit site forces. See Caron, Pham and Nakamura on [rectangular support](https://arxiv.org/abs/1501.04719) and [multiple contacts](https://arxiv.org/abs/1510.03232).

**Joint capacity.** Cut each arm and leg at three joints. For each cut sum the distal inertial and gravity moments about the joint and subtract the moments of all external forces on that subtree. Include the elbow brace on the forearm and use the opposite sign of the force on the cup at the hand. Compare the resulting moment norm with a synthetic joint limit minus 0.0001 N·m. The stationary dry receiver at tick 130 needs `9.81 × (2 × 0.095 + 0.45 × 0.050) = 2.084625 N·m` at the wrist. A reduced limit of 2 N·m fails despite adequate friction. The trace reports all 12 world-space moment vectors per actor in `joint_torque_Nm`. These are ideal joint loads without a muscle model.

**The verifier makes the decision.** [Certify](certify.rs) checks up to three bodies and 26 sites. For the supplied compressive direction `n`, force `f` and pressure cap `P`, require `0 ≤ f·n ≤ P|n|` and `|f×n| ≤ μ(f·n)`. Apply the opposite force at the identical point on the second body. Sum forces and lever-arm moments separately on every body. Integer arithmetic checks the frozen nanometre positions, normalized integer directions, thousandth-scale friction and micronewton forces. Per-axis closure tolerances are 100 µN and 100 µN·m. The cone and pressure inequalities get no slack.

For a dual test assign each body a trial linear and angular velocity. At a site let `v` be their relative point velocity. Write `d` for the unit compressive direction. Maximizing work over the friction disk at fixed pressure and then over allowed pressures gives the upper bound

```text
P max(0, v·d + μ |v×d|)
```

Sum those bounds with outward rounding. A demanded total above that sum even after deducting the full componentwise error allowance proves impossibility. A nonpositive gap is inconclusive.

[Search](search.rs) runs off-step. It proposes forces or trial velocities using a [projected accelerated iteration](https://epubs.siam.org/doi/10.1137/080716542). With `A` the signed force-to-wrench map, factor the 18-row matrix `AAᵀ+δI` once. For positive `δ` the conditioned normal matrix has eigenvalues `σ²/(σ²+δ) < 1`. This permits a unit step in the conditioned objective. Quantization and rounding margins can lose solutions. Only the original integer tests authorize a result. Exhaustion after at most 512 iterations means unknown. Even a valid alternate force assignment needs separate approval for the requested shares.

[The inn producer](dynamics.rs) constructs loads directly. It blends foot pressure inside translated rectangles, adds a zero-sum tangential pair distribution for the remaining yaw and solves opposed gripping pads in the cup frame. Check every force again. For a declared affine interval the verifier can bound products of changing normals, forces and levers using quadratic Bernstein controls. Linear endpoints alone can hide a 0.4 N·m midpoint error. Unverified intervals need independent samples or suppression. The JSON trace supplies samples only.

## Why the cup slips near the counter

Run `python3 -ISB designs/tools/test_m7_load_transfer.py --grip-limit` to read the .465 separation gap and the six repaired .466 samples. `pads_un` lists world forces on the cup in micronewtons in site order 22–25. The Python test also checks the entire original dry pressure trace at .466 after replacing only these 24 vectors.

**The hardest part comes after the handoff.** Keep Maren at μ = .500. On the fixed direct take, the first receiver friction that works in thousandths is **.466**. Standing still needs only .393. The original force proposal needs .472 for the full take. The [second proposal](grip_limit.rs) changes the four receiving forces at 177–182, leaving the feet, object path, timing, grip positions and assigned load intact. It never changes custody.

**Why .465 loses.** At 180 the receiver slows the downward motion and brakes horizontally. The cup needs 21.261090 N upward. Four pads rated at 12.5 N each could supply 23.25 N vertically at .465. [An independent check](../test_m7_load_transfer.py) even constructs a distribution that passes every pressure cap, friction cone and net force component. Its cup moment misses by over .040 N·m.

For intuition, use cup axes and let (X,Y,Z) be the required force. The four sites are at (xa,h,zb), with signs x,z = ±1, a = .020 m, b = .035 m and h = −.028 m. Zero moment about local Z forces each two-site column at sign x to carry exactly `(Y + xhX/a)/2` vertically. At 180 the heavier side needs about **11.6395 N** against **11.625 N** available. Moving weight to the light side would rotate the cup.

For the actual frozen integer inputs, give both actors zero trial velocity and the cup the world twist `(−103,75,20,715,0,3678)` in linear then angular order. This approximates rotation about the light column. [The verifier](certify.rs) returns a positive gap of **1,598,886,997,637,212** in its scaled power units after all tolerances and outward rounding. This rules out every distribution at .465 and below, including .393. A failed proposal by itself cannot do that.

**Why .466 works.** Try the old proposal first. On a slipping solo grip, let s be the sign of the heavier column, M the required yaw moment and P = 12.499 N. Set `T = (M − asZ)/b`. For each sign z, propose these local forces.

| Column | X component | Y component | Z component |
|---|---:|---:|---:|
| x = s | 0 | (Y + shX/a)/4 | −zP |
| x = −s | (X + zT)/2 | (Y − shX/a)/4 + zhZ/(2b) | −z(P − max(0,zZ)) |

The light side supplies the horizontal force. Its two Z components sum to Z. Their yaw contribution asZ plus bT gives M. The difference in vertical forces between the faces supplies the opposing moment for hZ. Rotate back, round and recheck the full three-body problem, all shares and joint limits. A second failure remains unresolved.

The Rust tests replay **265,995** tick and friction combinations over .466–1.500 inclusive. Retry counts at .466 through .472 are 6, 6, 4, 4, 3, 1 and 0. Higher coefficients need no retry. The ordinary 771 dry, wet and cancelled samples retain identical pressure fields and joint proofs. This offline study changes only the hypothetical material input. No new Stage binding, continuous pressure guarantee or permission to transfer follows.

## Costs and limits

The benchmark alternates independent reconstruction and a two-sample window for the same three immutable clips. Include ledger, placement, pose, pressure construction and verification. Compare full trace bytes. Report contact preflight separately. Timing uses single-thread elapsed time, two warmups and 13 measured batches. On POSIX a second comparison measures whole child-process user and system CPU, including startup. Search comparison counts decisions and iterations. A conditioned iteration costs more and needs factorization.

The eight logical contacts cover four feet, two grips, an elbow and the counter. The 26 force sites are internal witnesses. The step precedes shared grip admission. This control has no third actor. Stack, history, queues, additional actors and external runtime services still need capacity checks. No engine linkage, measured physical impulses, calibrated anatomy, skinned contact, speech output, device qualification, migration or release credit follows from these tests.
