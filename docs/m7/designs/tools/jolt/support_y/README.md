# Picking the support endpoint of a local Y segment

This [standalone candidate](main.rs) targets the **moving capsule core** in [`narrow::measure`](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_physics/src/narrow.rs#L150-L161). [M6 shape conversion](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_physics/src/shape.rs#L66-L71) uses `parry3d` 0.31.1 `Capsule::new_y`. Its segment has endpoints `a = -b`, `b = Y * h`. Return the **original endpoint by index** to preserve its signed zeros. Keep the forward transform and simplex unchanged. This experiment assumes M7's separately rounded rotation. Leave G1 replay arithmetic alone.

## Decision and proof

Use finite, validated inputs and finite intermediates with round-to-nearest-even and gradual underflow. Restrict the optimization to this segment construction and bounded directions for which the entire rotation is known finite. If that guarantee is unavailable, evaluate and validate the full rotation. An infinite omitted X or Z would invalidate the zero products. Keep the [D7 query contract](../../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#inherited-query) for other operations.

For inverse relative rotation `q = (v,w)`, cache `v`, `s = w*w - dot(v,v)`, `u = w*2` and `h` for this immutable pose. Rebuild on rotation or height change. Every dot adds the first two products before the third. Round each operation to binary32 without contraction.

```text
y = (d.y*s + v.y*(dot(d,v)*2)) + (v.z*d.x - v.x*d.z)*u
p = h*y
index = 0 if p < 0 else 1
```

The X and Z products in both endpoint dots are signed zeros. Adding them cannot change any nonzero result. Rounding is symmetric under negation, so the two dots are numerically `-p` and `p`. For either zero sign, the strict comparison fails and selects `b`. **Keep the multiply.** With identity rotation, `d = (1, −2⁻¹⁴⁹, 0)` and `h = 0.001`, the product rounds to negative zero. Testing `y < 0` picks the wrong endpoint. With `h = 1` the subnormal survives and selects `a`. No deadband applies.

## Reproduce

Run from this directory with Rust 1.99.0 installed. The executable needs no external crate, engine checkout or network.

```sh
out=$(mktemp -d)
rustc +1.99.0 --edition 2024 -O -Dwarnings --emit asm,link --out-dir "$out" main.rs
"$out/main"
"$out/main" --bench
"$out/main" --bench
```

Both optimized paths matched an independently stepped scalar oracle on all **425,663** rows, including 79,042 ties and 160 negative-zero local Y results. The test compares raw Y bits and endpoint indices. A diagnostic reduction with a fourth product masked to positive zero, `(x+y)+(z+0)`, changed 80 Y zero signs and zero indices. Canonicalizing zeros only at the comparison boundary removed those bit differences. A Y-only sign test failed on 621 positive-height rows.

- [61 captured decisions](flips.csv) come from 13 replay names, retaining duplicates. Each numeric field is a decimal binary32 bit pattern. The ARM64 M6 diagnostic selected segment–segment calls and logged every endpoint change when substituting only separately rounded local Y in the mover support ([replay probe](../../glam/replay.py), arm `y`). These are selected counterexamples, with 49 distinct numeric rows. The driver reconstructs both the fused cross subtraction used by `glam` 0.33.12 ASIMD and the split computation. All 61 endpoint changes reproduce, including 29 split ties. The fused instruction is confined to that negative control.
- Two explicit underflow cases supplement 25,600 Cartesian cases, including signed zeros, tiny and negative heights, and degenerate inputs outside engine admission. Another 100,000 normalized random pairs each generate three additional directions around cancellation, solving in binary64 and trying the rounded coordinate and its two neighbors.

## Local timing

macOS 27.0.1 ARM64, rustc 1.99.0, LLVM 23.1.1. Each [first](first.txt) and [repeat](second.txt) run records 12 alternating pairs per chain length after warming both arms. Even pairs run full first. Each arm repeats 16,384 decisions 256 times. Each pose starts with a fixed input and each index selects the next direction from a prebuilt pair. The timer includes pose setup, selection and index stores. The inverse quaternion is input to both arms. Input generation, oracle checks and allocation are outside. Every arm's final output is checked in order.

| Directions per pose | First median ns per decision, full → Y | Repeat median ns, full → Y | Median time saved, first / repeat |
|---:|---:|---:|---:|
| 1 | 1.1135 → 0.7867 | 1.0991 → 0.7678 | 29.35% / 30.15% |
| 4 | 1.3615 → 0.8549 | 1.3384 → 0.8449 | 37.21% / 36.87% |
| 16 | 6.6169 → 3.3371 | 6.6062 → 3.3184 | 49.57% / 49.77% |
| 64 | 8.6955 → 6.2563 | 8.5947 → 6.2121 | 28.05% / 27.72% |

Divide the median arm nanoseconds by 4,194,304. Savings use unrounded medians. The full control inlines all three components and both endpoint dots. In the emitted 16-direction loop LLVM hoisted pose invariants in **both** arms and retained the X and Z work in the full arm. Neither loop contains fused FP instructions. The synthetic chains allow compiler unrolling and overlap across poses. Their timings exclude forward transforms, GJK iterations and the surrounding engine. Require integrated parity and profiling on target devices before adoption.
