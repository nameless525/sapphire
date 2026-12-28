# Make the alert readable from rest

The [opening room](README.md) has a good held lean. Suppose a player cannot use it. What is the least expensive way to widen two openings so **every** command in a requested range works? The aperture centers, all play tolerances and the speed of the marker stay fixed. This problem assumes one continuous reading opportunity. A [blackout](blackout.md) requires a new analysis.

[The solver](repair.rs) changes two distinct half-extents by nonnegative whole millimetres. An edit can affect Y or Z. Each millimetre moves **both** jambs of that axis outward by one millimetre. Charge a positive integer price for that pair. Each cap applies to the increment, and the resulting half-size must still fit a positive i16. Prices fit positive u16. A zero cap disables one of the edits. Prefer a smaller first edit on a cost tie.

## The watch room from rest

Let x and y be the extra half-widths on the near and far shutter, respectively. At q = 0 the latest possible near entry is 49.5 − x/5. It must precede 48 so x ≥ 8. The worst interval from near entry to far exit has length `−1/3 + x/5 + y/15`. A closed 12-tick read needs **3x + y ≥ 186**. The opposing order, each individual opening and the remaining timeline limits already pass.

| Requested q | Caps | Prices | Winning increments | Cost |
|---|---|---|---|---:|
| 0 | 80, 0 | 1, 1 | 62, 0 | 62 |
| 0 | 20, 200 | 1, 1 | 20, 126 | 146 |
| 0 | 20, 125 | 1, 1 | Infeasible by one millimetre | — |
| 0 | 62, 200 | 4, 1 | 8, 162 | 194 |
| −127…127 | 300, 300 | 1, 1 | 215, 1 | 216 |
| −127…127 | 300, 300 | 4, 1 | 181, 103 | 827 |

For the entire control range, the left stop requires x ≥ 181 and 3x + y ≥ 646. Moving the near jambs alone by 216 also solves the equal-price case. These are optical bounds for an author. A wider opening may be unacceptable for structural, collision, stealth or access reasons.

## Exact reduction

For each pair i,j in [the projection](solve.rs), write the reduced inequality as `|a + b u| + rD < w`. It already includes the absolute-value support of the *combined* play coefficients. Over the held commands, the clipped displacement u is nondecreasing. The worst absolute value occurs at an endpoint by convexity. Let

```text
H = max over the two endpoints of |127a + b(127u)| + 127(rD − w)
```

Skip H < 0. A millimetre added to row i contributes 8000 times the speed of j, and conversely. A self-pair receives both contributions. Clear the strict inequality by requiring

```text
A x + B y ≥ floor(H / (127 × 8000)) + 1
```

A and B sum the corresponding opposite speeds. If both vanish, the selected edits cannot repair this failure. If only one is positive, the row raises a single integer lower bound. **Only one unordered pair can involve both edits.** Subtract the single-axis minima from the caps and from the coupled demand. The remaining problem is

```text
minimize P x + Q y on 0 ≤ x ≤ X, 0 ≤ y ≤ Y with A x + B y ≥ K
```

Reject a negative cap or insufficient total coverage. Return the minima when K ≤ 0. Otherwise A and B are positive. Check the first x attaining y = 0 separately. For positive y use the range

```text
L = max(0, ceil((K−BY)/A))
U = min(X, floor((K−1)/A))
y = −floor((A x−K)/B)
```

## Skip whole plateaus

After shifting by L, find the **first** minimizer of `p t + q floor((a t + b)/m)` on integers 0…n. Initially p = P, q = −Q, a = A, b = AL−K, m = B and n = U−L. Absorb the quotient of a/m into p and discard the constant quotient of b/m. Use Euclidean remainders even for a negative b.

Now 0 ≤ a,b < m. The floor rises by one at each jump. The adjacent differences in the objective are p and p+q. Take an endpoint when both are nonnegative or both negative. With no jumps, take the first minimum of the linear term alone.

For J = floor((an+b)/m) > 0, the remaining candidates are one endpoint and one point per jump. For p ≥ 0 inspect t = 0 and the **first** point of each new plateau. For p < 0 inspect t = n and the **last** point of each old plateau. Number jumps by k = 0…J−1. The respective points are

```text
t(k) = floor((m k + m − b − 1 + a) / a)
t(k) = floor((m k + m − b − 1) / a)
```

Their costs up to a constant are `q k + p t(k)`. Recurse with swapped weights and denominator a. The selected t(k) increases strictly with k, preserving the first minimum. Compare the recovered candidate with the saved endpoint. The successive divisors follow Euclidean descent. Work is quadratic in the number of openings plus logarithmic in the largest speed. No per-millimetre table is needed.

The coupled coefficients are below 2²⁹. At most 45 nonterminal divisor reductions are possible since after any initial swap the positive quotients are at least one and the smallest inputs for long descents grow as Fibonacci numbers. The product of positive quotients is bounded by the initial maximum, by telescoping consecutive dividend/divisor ratios. Even bounding each update by twice the quotient gives weight magnitudes below 2⁹¹. Candidate indices fit 15 bits. Signed i128 covers intermediates. The resulting price is stored in u64.

[Tests](tests.rs) try all 143 pairs of increments on each of 2,048 physical scenes, checking the two extreme commands against the actual gear corners until a failure. [Arithmetic checks](repair.rs) compare every point of an 8-by-8-cap grid across 172,800 price and slope combinations, including ties, zero demand and infeasibility. Wide cases use consecutive Fibonacci coefficients and extreme prices.

[The timed comparison](bench.rs) shares the geometric reduction. One control scans just the feasible first-axis interval and takes the minimum required second-axis edit directly. The other checks at most one end period of that interval. For g = gcd(A,B), shifting x by B/g decreases the required positive y by A/g. Every residue class therefore has the same cost drift. Scan the first period for zero or positive drift and the last period otherwise. Test the first feasible x at zero y separately. This shortcut is particularly strong on the watch, where the period is one.
