# At the quay after dusk

This opt-in [HI1](../../subsystems/02-rendering-and-world/m7-d39-open-world-gi-upscaling-flight-underwater.md) experiment asks whether a paid oil delivery can light a waiting-room wall through an open shutter. It uses the [Valley public board](../valley/visibility.py) and a synthetic diffuse enclosure. It changes no engine asset, save, binding, GI1 default, PSO budget or core cook.

```sh
python3 -ISB designs/tools/interior_light
python3 -ISB designs/tools/interior_light --native --json
python3 -ISB designs/tools/test_m7_interior_light.py
python3 -ISB designs/tools/test_m7_wgsl_naga.py
```

The plain example needs Python 3.9+ only. The second and third commands use standalone rustc. The last command also needs the kit's cached Naga dependencies to run the shader checks.

| Date 3, local board | Lamp room | Ticket hall | Waiting room | Bay window |
|---|---:|---:|---:|---:|
| Oil delivered, all shutters open | 204.247 | 67.688 | 1.114 | 0.040 |
| Oil delivered, first shutter shut | 204.251 | 67.742 | 0 | 0 |
| Missed dusk, all open | 0 | 0 | 0 | 0 |
| Missed dusk, blue window lit | 0.0014 | 0.0226 | 1.416 | 16.347 |

Values show the red channel of indirect irradiance in linear fixture units. The local wall can brighten slightly when the shutter closes because its inward-facing surface replaces the opening. No value decays over subsequent frames. The independent bay source can light the room after the lamp goes dark.

## What the proof covers

[Cook](cook.py) uses eight baffled rooms in a chain. Each contains left and right groups of surfaces. One static receiver per room represents the left group. There is one source per pair of rooms and one binary shutter between consecutive pairs. Each of the eight configurations gets a complete synthetic reciprocal exchange matrix. Its rows include self-exchange and lose four units of area per room to the exterior. The renderer receives only the certified wall response. Moving walls, continuous shutters, arbitrary sun directions, added lamps and mirror transport are outside this fixture.

For every color use area `Aᵢ`, symmetric exchange `Cᵢⱼ`, emitting reflectance `ρⱼ` and incident source matrix `D`. Then `Tᵢⱼ = Cᵢⱼ ρⱼ / Aᵢ`, `B = T D` and `X = B + T X`. Direct light stays separate. Right groups cannot see each other, so `H = (I − Trr)⁻¹` is diagonal. Eliminate those hidden groups exactly before solving the eight receiver equations.

```text
T′ = Tll + Tlr H Trl                 B′ = Bl + Tlr H Br
dᵢ = 1 − T′ᵢᵢ                      Rᵢ = B′ᵢ / dᵢ
Uᵢⱼ = T′ᵢⱼ / dᵢ for j ≠ i          Uᵢᵢ = 0
Y = R + U Y                         Xleft = Y
```

Compare the full 16-group solve, a separate 160-step bounce sum, and one uniform zone per room with **identical aggregate exchange and incident irradiance**. With all shutters open, the uniform model predicts 133.855 red at the lamp-room receiver versus 204.247 from the split model. This is a counterexample to certifying image accuracy from a small solve residual.

The offline checker works in exact rationals on the decoded f32 coefficients `Ŷ`. It enforces nonnegative finite values, positive paths by graph reachability, exact zeros otherwise, no subnormal nonzero products, `min d ≥ 1/16` and `q = ‖U‖∞ ≤ 1/2`. The four RGB spectra use integer intensities 0…4096 divided by 4096. The lamp can only be off or fully on. Four f32 products and three adds per scalar give `γ = 7 / (2²⁴ − 7)` under ordinary rounding.

* With `E = |R + U Ŷ − Ŷ|`, each coefficient error is at most `h₀ = ‖E‖∞ / (1 − q)`. For any admitted spectrum the absolute error is at most `h₀ + γ ‖Ŷ‖∞`.
* On positive paths start with this uniform coefficient bound and on structural zeros start at zero. Apply `h ← E + U h` twelve times offline. Each step preserves the upper bound by positivity. Require `h < Ŷ` on positive paths. The maximum of `(h + γ Ŷ) / (Ŷ − h)` there bounds relative error for every nonzero result by nonnegative superposition. Doubling a very small coefficient passes the absolute test alone and fails this one.

Across all 24 color/configuration matrices, minimum d exceeds 0.3286, q is below 0.06662, worst residual is below 0.000004792 and peak is below 204.251. The **f32 bounds** are 0.00009034 absolute and 0.0000007451 relative. They cover this model through the host f32 result. The 768 coefficients include 372 exact structural zeros. Ten of the other 396 round to zero as binary16 even at unit input.

## Publication and cost

* [View](view.py) uses a dedicated `LocalView("quay")` per audience. Only its verified date-3 lamp boolean enters the matrix. No price, donor data, route or inferred sailing controls it. Supply the live owner stamp, local eligibility, device and near-ready content at prepare, submit and present. Advance the public release on aperture changes, restoration and remount. Keep the original GI1 prefix and three resolved ambient spectra fixed per attempt. Unknown means no payload. A stale attempt cannot replace a newer one and a submitted slot stays pinned until its own fence. The example assumes serialized owner calls and trusted live cuts. It cannot revoke images already presented. A production renderer must also reject stale temporal histories and character slices.
* A shutter separates independent blocks. Enumerate connected intervals of 1…4 room pairs. Each length L needs `L²` records of two RGB triples. Only bit-identical blocks from the complete solves can share bytes. The sum `4 + 3×4 + 2×9 + 16 = 50` gives 1,200 B plus a 64 B plan, down from 3,072 B dense. The [native control](native.rs) charges another 32 B for eight material indices, 20 B for input and 144 B for output. Per view, read 8 B of spans and 96…384 B of coefficients plus keys and input. Apply 24…96 scalar multiplies and 0…72 adds, plus source checks, conversion and packing. No solve, path walk or allocation in the native application.
* The [fragment probe](receiver.wgsl) models a **new opt-in version** of the [GI1 view](../world_render_v2/creatures_openworld.rs) at G2 @16. Bytes 0…111 stay intact. A tag, active bits and two zero words precede eight 16 B rows at byte 128. Require a complete static census, at most 256 uses in the pilot, with distinct raw material indices modulo eight and no alias to another room, dynamic object or outdoor use. Check G2 @3 array length, slot activity and the full original key in the shader. Replace only indirect diffuse. An unsupported receiver keeps ordinary GI1. Disabled content keeps the old zero tail and original shader.
* An illustrative two-generation host reservation is `2×(1,296 + 16)` B with generation and count headers, plus two `96 + 256` B view records for identities, flags, input and pinned UBOs, plus two 256 B upload spans. Total 3,840 B before page rounding, cold asset copies, publication, census, stack and allocator costs. No claim on spare GI1 scratch. Reusing the existing two device UBOs needs layout approval and matching lifetimes. Neither host nor device reservation is approved here.

A loaded Darwin arm64 run with rustc 1.99.0 gave the following median nanoseconds per view over nine rotating samples of 131,072 calls after warmup. Each variant produced identical bytes on 256 inputs. Times include checks of native input ranges and packing. They exclude the Python owner replay, publication, upload and GPU. The dense control is faster on the mixed and open traces. Individual samples reached 40.574 ns.

| Trace | Dense | Shared spans | Shared spans with direct all-open block |
|---|---:|---:|---:|
| Closed | 11.144 | 10.414 | 12.415 |
| Eight masks equally | 12.169 | 12.317 | 13.179 |
| Open | 11.177 | 14.791 | 12.613 |

## Optional Metal readback

The following standalone test reuses the existing [locked backend](../metal/backend/Cargo.toml) in a temporary build. It needs a Metal adapter and cached crates. The ordinary Python unit tests exercise synthetic verifier inputs only.

```sh
probe=$(mktemp -d)
src=designs/tools/interior_light
mkdir "$probe/src"
cp designs/tools/metal/backend/Cargo.toml designs/tools/metal/backend/Cargo.lock "$probe/"
cp "$src/receiver.wgsl" "$probe/src/"
cp "$src/readback.rs" "$probe/src/main.rs"
cargo build --manifest-path "$probe/Cargo.toml" --locked --offline
python3 -ISB "$src/readback.py" --fixture > "$probe/input"
"$probe/target/debug/m7-metal-backend" < "$probe/input" > "$probe/pixels"
python3 -ISB "$src/readback.py" --verify "$probe/pixels" --direct toward-zero
```

On one Apple M5 with wgpu 30.0.2, all 4,096 RGBA32F pixels matched byte for byte, including inactive slots, a large invalid index, alias attempts and shortened binding ranges. Direct RGBA16F failed the default nearest-even test (omit `--direct toward-zero` to reproduce). Of 16,384 components, 481 in 281 pixels were one half step lower. **All** matched conversion toward zero on these nonnegative inputs. A second fragment explicitly packing and unpacking two half pairs before storing matched nearest-even throughout. Peak absolute differences versus f32 were 0.123688 direct and 0.024445 explicitly packed. Both lost the same ten faint unit contributions. The explicit conversion is a diagnostic. Its work has no core allocation.

This tests a 64 × 64 probe. It leaves actual geometry and path-traced comparisons, dynamic shadows, actors, HDR composition, R11 storage, adaptation, rollback across temporal filters, frame cost, energy and device qualification open.
