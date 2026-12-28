# P2 · The contact that changed when the box moved one metre

In [D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) both the tree and the warm cache can reject a shape before asking the [scalar solver](overlap.rs) about it. Agreement between the first two can hide a shared miss. Check each directly against the third.

## A reproducible miss

Take a unit cube rotated 45° about Y. Store the rows of its world-to-local map as `(a,0,−a)`, `(0,1,0)` and `(a,0,a)` with `a = f32(1/√2) = 0.7071067690849304`. Set the center to `(s−a,0,0)`. The previous leaf builder placed the right edge at `s`. Start an upright capsule at `(s+0.25+10⁻⁸,0,0)` with radius 0.25 m and half-height 0.5 m.

The local gap at the lower end is `√2 (a(a + 0.25 + 10⁻⁸) − 0.5) − 0.25 ≈ −1.84818 × 10⁻⁸ m`. The query overlaps the shape used by the solver. The old box rejected it at either sign of `s = ±0.5`. With a window at zero the two positive ranks tied at 14,336, letting the solver run. On the negative side the ranks −14,336 and −14,337 separated them. The new leaf must cover the actual frame **before** the outward conversion to binary16.

## Bound the error of the stored frame

Use finite inputs in the fixture's coordinate range, nonnegative dimensions, ordinary binary64 arithmetic and no contraction. Let `A` be the matrix as stored, `h` the half extents and `p` a point of the capsule's central segment relative to the box center. For an exact local hit there is a decomposition `Ap = b + u` with `|b| ≤ h` componentwise and `‖u‖₂ ≤ r`. Write

```text
E = ‖I − AᵀA‖∞            maximum absolute row sum, rounded up
n = 1 + E/2                upper bound on every column norm
e = |Aᵀ| h                 nominal box support
R = 4.5 m                  upper bound on query radius and half-height
```

From `p = Aᵀ(b + u) + (I − AᵀA)p` it follows that `|pₖ| ≤ eₖ + nr + E‖p‖∞`. When `E < 1/2` the maximum satisfies `‖p‖∞ ≤ M = (max e + nR)/(1 − E)`. The capsule's query box already includes `r`. Add only `(n−1)R + EM` and the rounding allowance below to each component of `e`.

If the frame fails this check, use a full-range leaf and decline the cache fill. For a larger capsule, bypass the window and visit all eligible leaves directly. A wide bound cannot authorize a hit. The live layer, exclusion and geometry checks still decide.

## Rounding budget

Let `ε = 2⁻⁵²` and `L = 2R`. The products of two widened binary32 entries are exact. On accepted frames the absolute dot-product sums are below 1.51 by Cauchy–Schwarz, using the diagonal tests. Two additions per dot product, diagonal subtraction and the row sum fit the `32ε` increment on each row of the defect.

For `m = ‖p‖∞`, the segment parameter is in `[0,L]`. Each row has one-norm below 2.13. Subtracting the center, projecting and adding the segment offset cost at most `16ε(m+L)` per local component. Rounding the clamped differences, squares and nonnegative sums adds at most `6εr` in radius, with any subnormal remainder covered by the fixed allowance in `L`. Bound the Euclidean local error by `40ε(m+L)`. In the component inequality this adds at most `50ε(m+L)`. Solving again with `1−E > 1/2` expands the result by at most `101ε(M+L)`. The implementation reserves `512ε(|centerₖ|+M+L)` to include the remaining support, division and world endpoint rounding.

## Replay

Run `python3 -ISB designs/tools/test_m7_physics_core_v2.py` from the kit root. The [adversarial controls](adversarial.rs) cover both edges at zero and at ±50 km, one real miss beyond each, a large probe and a degenerate frame. Another check uses the inverse of each of 131,072 generated frames to construct an extreme point of the local box plus a ball along a chosen world axis. Move the probe by −100, −10, 0, 10 and 100 nm along that axis. Compare both returned contact counts and distances directly to the scalar call.

On the ARM64 run 328,815 of 655,360 probes hit. The old leaf test alone would have discarded 105,464 of those hits. Both corrected paths agreed with every scalar answer. These are deliberately selected boundary cases. They establish a failure mode and exercise the repair. They give no estimate of its frequency in play or of the accuracy of a production shape, contact normal or penetration depth.
