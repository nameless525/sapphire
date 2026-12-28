# A rotation that keeps coasting

When a character turns and the next clip takes over, the old velocity should wind down smoothly. Before fading to the target pose, accumulated travel may level off. It must never reverse just because the next time sample is a little later.

[The K3 implementation](coast.rs) calculates two scalars once per actor. Both use binary64 intermediates and narrow once. The active joints still use the compact 12-byte state. Keep finite inputs, round-to-nearest-even, gradual underflow and the [same instruction restrictions](../test_m7_anim_core_v2.py) on playback and capture. For the complete pose contract see [D16](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#coast-join).

## Two ways to catch a backward step

At damping 1, consecutive binary32 times `0x3a83126e` and `0x3a83126f` formerly gave 0.000999999931 and 0.000999510288 seconds. One side of the join used elapsed time. The other used one minus a reciprocal cubic. At larger times the cubic is also biased. At 1,440°/s with damping 8 after 250 ms it loses over 2° of integrated rotation. The replacement loses less than 0.00001° on that example. This is an isolated angle before the final fade, which has already reached its destination at the end of a 250 ms blend.

The earlier fade formed its small tail by subtracting from 1 in binary32. At `0x350637bd` (about 5 × 10⁻⁷) it returned −1.1920929 × 10⁻⁷. At `0x3ec00000` and its successor it decreased from 0.275207520 to 0.275207460. Both inputs are far from the clamped ends. Keep all three failures alongside the ordinary frame-rate tests.

## Order and accuracy of the coast

Clamp time `t` to nonnegative and the rate `y` to at least the binary32 value of 10⁻⁶. The effective time at zero is positive zero. Otherwise the integral and the algebraic form used to evaluate it are

```text
d = (1 − exp(−yt)) / y = 1 / (y + y/r)
r = exp(yt) − 1
z = min(yt, 32) / 128
```

Use the first nine terms after the constant in the Taylor series at `z`. Each multiplication and addition in the positive Horner form preserves order. Apply `r ← r(2+r)` seven times. Each step squares `1+r` without rounding that sum near 1. As time increases, `r` can only rise or stay fixed. Dividing `y` by `r` reverses the order. Adding `y` and taking the reciprocal reverses it again. Narrowing is monotone. For positive finite binary32 inputs after clamping, the smallest `z` is above 2⁻¹⁷⁶ and the largest `r` below 8 × 10¹³. Even the reciprocal for the smallest time fits binary64.

For `0 < z ≤ 1/4` the degree-nine polynomial `P` including the constant has `0 ≤ 1 − P/exp(z) ≤ z¹⁰/10!` by Taylor's theorem. Squaring seven times gives relative deficit at most `δ = 128 z¹⁰/10!` in the exponential. The corresponding relative deficit in the integral is bounded by

```text
δ / ((1 − δ) (exp(128z) − 1)) ≤ z⁹ / ((1 − δ) 10!) < 1.06 × 10⁻¹².
```

This bound concerns truncation. For rounding, each term in the positive Horner sum sees at most 18 binary64 roundings including rounded coefficients. With `ε = 2⁻⁵³`, an upper error factor `(1+ε)ⁿ` becomes at most `(1+ε)^(2n+2)` under a doubling, and the lower factor obeys the analogous inequality. Seven steps give an exponent at most 2,558. The reciprocal form adds fewer than ten such factors, allowing for inversion. The resulting relative roundoff is below 3 × 10⁻¹³ before narrowing. The cap at 32 omits less than `1.27 × 10⁻¹⁴ / y` seconds of tail. These small bounds still allow crossing a binary32 rounding midpoint. The test against the independent binary64 `expm1` oracle therefore allows one binary32 step. Only the test executable calls that oracle.

## Order of the fade

On the lower half use `h(s) = s³(10 + s(6s − 15))`. Its derivative is `30s²(1−s)²`. For adjacent positive binary32 inputs `s < s' ≤ 1/2` the gap is at least `s·2⁻²⁴`, so the exact values differ by at least `7.5s³·2⁻²⁴`. Each evaluation has absolute rounding error below `128ε s³`. The inner factors stay in [−15,−12] and [4,10], and even the smallest nonzero cube is normal in binary64. Since `s' ≤ 2s`, rounding cannot invert this ordering. The zero and midpoint are exact. In the upper half `s = 1 − u` is exactly representable and decreases as `u` increases. Complement the smaller tail once, then narrow. Plateaus at either end are allowed. The C² claim is for the continuous polynomial.

## Repeat the checks

From the kit root on ARM64, run the standard tests and the optional exhaustive order check. On x86-64 also pass `-C target-feature=-fma` to `rustc`.

```sh
python3 -ISB designs/tools/test_m7_anim_core_v2.py
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off \
  -D warnings designs/tools/motion/sweep.rs -o /tmp/m7-sweep
for rate in 0.000001 8 11.7 3.4028235e38 ; do /tmp/m7-sweep "$rate" ; done
```

On Apple M5 with rustc 1.99.0 the [sweep](sweep.rs) included positive zero and both endpoints. The counts are over representable inputs, which are densely concentrated near zero. They do not estimate the incidence in a game.

| Sweep | Inputs per run | Former failures | Replacement failures |
|---|---:|---:|---:|
| Fade from 0 to 1 | 1,065,353,217 | 19,982,156 negative values and 10,917,753 backward steps | 0 |
| All nonnegative finite times at rates 0.000001, 8 and 11.7 | 2,139,095,040 per rate | 1 backward step at each rate | 0 |
| All nonnegative finite times at the largest finite rate | 2,139,095,040 | 0 | 0 |

The sweep checks order and bounds at the four named rates. The shorter suite samples accuracy across eleven rates. Neither replaces replay, high-spin clip tests, artist review, cross-target parity or the error budget for the complete motion including packed velocity, wrapping, interpolation and pose reconstruction.
