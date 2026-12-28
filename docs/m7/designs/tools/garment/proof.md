# Fixed garment anchors under a draw cap

The [D5](../../subsystems/01-character-and-physics/m7-d5-garments.md) bind chooses one anchor bit per logical bucket. The same bits must work under displacement, changing layers, LOD switches, and failure of a cover witness. Two different domains matter.

* **Safety and draw counts** apply to every possible post-extent mask, including masks given zero weight by the cook. A draw claim also requires a verified physical index layout.
* **Optimality** means the greatest weighted expected number of omitted triangles among fixed-anchor choices satisfying that universal reservation and all required anchor bits. Three indices disappear with each omitted triangle. The weights describe the supplied workload. They establish neither an image-space benefit nor an elapsed-time saving.

## Visibility and the exact worst case

At each LOD, union only the certified cells contributed by visible upper layers. A nonempty bucket enters the candidate mask `K` only when **all** cells in its outward extent belong to that union. Missing proof clears the affected bits. Keep each maximal run of ones in `K` on a rail if it intersects that rail's fixed anchors `A`. The union of the retained runs is the actual hidden set `H(K,A)`. Resolve each rail separately even when drawing adjacent rails together.

Three facts follow immediately.

1. `H(K,A) ⊆ K`. An anchor cannot bridge a visible bucket or certify geometry.
2. If `K' ⊆ K`, each component of `K'` lies in a component of `K`. A surviving anchor belongs to both, hence `H(K',A) ⊆ H(K,A)`. This is the T4 implication for nested inputs. A layer replacement can change the inputs in both directions.
3. If `A' ⊇ A`, then `H(K,A') ⊇ H(K,A)` for every mask. Requiring all incumbent bits protects the prior cut pointwise for an unchanged binding. The number of draws on an individual frame can still rise within the reservation.

For comparison, choosing the longest component each frame can change the cut from `[0,11]` to `[20,27]` when the former shrinks to `[0,5]`. Both states keep the second component eligible. The second cut includes buckets outside the first cut.

A **chain** is one sequence of buckets in physical order with compatible contiguous index ranges. Adjacent rails may share a chain. Every visible run must be drawable as one span under the L2 rules for holders, material, dissolve, pass, base and indices. Split at any possible break or account for it separately. Zero-length buckets may be represented by visible placeholders that are deleted before emission. Deleting symbols from a binary sequence cannot increase the number of visible runs. A suppressed nonempty holder leaving a physical gap is a different operation and requires a break. Account independently for untrimmed merged holders, whole-part policies and all other draws.

On a chain of length `n ≥ 1`, number positions from 0. Let `α` be the largest number of pairwise nonadjacent anchors **strictly inside** the chain, excluding positions 0 and `n−1`.

**The worst number of draws is exactly `1 + α` on a complete chain with arbitrary masks.** Between each two consecutive visible runs there is an interior hidden gap. Each gap contains an anchor, and anchors from distinct gaps have at least one visible position between them. This proves the upper bound, including when the whole chain vanishes. To attain it, make just the positions of a largest independent set of interior anchors eligible. Each produces an isolated hole.

For several chains the maxima add, since those witness masks can be chosen together in the universal model. The bound remains safe for allowed erasures or a smaller reachable motion domain. Such restricted domains can have a smaller true maximum. Checking only the ends of a displacement is unsafe. With five buckets and anchors 1 and 3, nested masks `{1,2,3} → {1,3} → ∅` take **2, 3, 1** draws.

## Converting the cap to a choice of pairs

The minimum number of adjacent interior pairs covering all interior anchors is `α`. Each pair covers at most one member of any independent set. Conversely, take the leftmost uncovered anchor and pair it with its right neighbor. At the last interior position use the left neighbor instead. Each chosen leftmost anchor is at least two positions beyond the previous one. These witnesses are independent, giving the reverse inequality. For a three-position chain use the sole interior position as a singleton. Shorter chains have no interior.

Thus the two chain endpoints are free. A feasible mask can be enlarged to include both endpoints and every member of its covering pairs. It still fits by the upper bound and cannot lose hidden triangles. Conversely any such selection is feasible when the number of pairs is at most

```text
K_extra = draw cap − fixed reservation − number of nonempty chains.
```

A negative result fails admission. Enforce this for each relevant pass, including [D22](../../subsystems/03-living-world/m7-d22-character-studio-ruri-mascot.md) primary hero limits where applicable. For one common chain layout use the tightest resulting allowance. A layout change requires revalidation.

Number legal pairs in chain order, then concatenate those lists. Pair starts within a chain are `1,…,n−3` for `n ≥ 4`. An eligible component `[l,h]` in chain coordinates earns its whole weight if an endpoint already hits it, or if a selected pair starts in `[l−1,h]` clipped to the chain's legal starts. Use the singleton rule at length three. A component stays inside its own rail, so this interval spans at most **33** columns even across a rail boundary. A required anchor is the same interval construction for one position. Give it one unit of a separate leading score. Compare scores lexicographically by required bits hit, then expected triangles omitted. Refuse a result missing any required bit.

Let `D(k,j)` be the best additional score using at most `k` columns among the first `j`. The zero row and zero column are zero. Add endpoint earnings once. For weighted intervals `[l,r]`, use

```text
G(p,j) = sum of interval scores with p < l ≤ j ≤ r
D(k,j) = max( D(k,j−1),
              max over max(0,j−33) ≤ p < j of D(k−1,p) + G(p,j) ).
```

The last chosen column may be earlier than the prefix bound `p`. This can only undercount new earnings, since every interval counted by `G` starts beyond the whole prefix. Now take an optimum using `j` and let `q` be its previous choice, or 0 if absent. For `p = max(q,j−33)`, the prefix contains the earlier choices, and `G(p,j) = G(q,j)` because any interval containing `j` starts at or after `j−32`. That candidate attains the optimum. Skipping `j` covers the remaining case. This proves the recurrence and permits a 34-column ring plus one traceback byte per table entry. Terms arrive in nondecreasing order of first column. When a term opens at l, place its score in slot j−l of each column j in its interval. The prefix sum over slots 0 through j−p−1 gives G(p,j). At most 33 gain columns are live. The compiler reuses their storage after processing each column.

**Skipping predecessors without changing ties.** Fix j and k. Between two changes of G(p,j), the rightmost prefix p dominates because D(k−1,p) never decreases as p increases. Equal prefix scores retain the same plan, since the loop only updates on strict improvement. A nonzero plateau ends at p = l−1 for an interval opening at l with l ≤ j ≤ r. The zero plateau cannot beat skipping j. Mark slot j−l at every column in each term's interval. A 64-bit word handles all 33 slots, including bit 32. Visit the marked slots in ascending order to accumulate distinct positive gains, then try them in reverse, giving exactly the full scan's order of increasing p. This also preserves priority for mandatory terms. Both versions visit at most 33 predecessors per entry.

**A greedy loss.** In a six-bucket chain let triangle counts be `(1,4,5,5,4,1)` and extents be single cells. Each of four independent layers covers one distinct interior cell half the time. With two extra draws, the best first pair `{2,3}` earns 112 triangles summed over the 16 equally weighted states. Either second pair takes that to 128. The two disjoint pairs `{1,2}` and `{3,4}` earn 144. Mean omitted indices rise from 24 to 27 at the same three-draw ceiling.

## Exact component weights

One workload row fixes a rail, its level-specific triangle counts, its extents and the participating cover layers. Work in cell coordinates `0,…,B−1`, with `B ≤ 32`. For an interval of nonempty buckets `[l,h]`, the union of their extents is an interval because each extent contains its own centroid bucket. Therefore a single table query at the smallest low and greatest high gives the measure `M(l,h)` that all these buckets are eligible. Give a query containing an empty bucket, an uncertified extent or an out-of-range index measure zero. An uncertified nonempty bucket models a runtime guard. An opted-in production cook must still reject malformed or missing metadata. The measure that exactly this **maximal component** occurs is

```text
M(l,h) − M(l−1,h) − M(l,h+1) + M(l−1,h+1).
```

This removes the two possible extensions by inclusion and exclusion. Multiply by the component triangle count and row weight, then add over rows. Linearity needs no independence across components, rails, or LODs. Even mutually exclusive views or correlated motion can contribute through explicitly weighted rows with the correct marginal laws.

### Axis model

Use the continuous box `(0,Q]` for each independent latent axis, `Q = 256`. All thresholds lie on the integer grid. Unit intervals give an equivalent integer measure. These are calibrated inputs to the offline objective. Runtime coverage still needs its original L17 guard, erosion, and L21 proof. No sample grid certifies a hidden bucket. For example, if the variable x/Q represents the maximum **before** the 1/32 guard, an inclusive threshold a/Q on the clamped, guarded value pulls back to Q when a = Q and max(0, a−8) otherwise. The clamp makes the top case different. A pre-guard value exactly zero has measure zero in this model. Resolve boundary cases from the actual calibrated geometry at runtime.

* A one-axis layer covers cell `i` when `x ≤ t[i]`. Shrinking intervals give a unimodal threshold sequence, possibly with a flat peak. Combine layers on the same axis by pointwise maximum. If this produces several peaks, condition that axis on intervals between distinct thresholds, weighting each by its length. Skip the cells already covered in each resulting case. With four layers there are at most two such merged axes, each with at most `B+1` intervals.
* An independent pair of edge axes covers `i` when `x ≤ u[i]` and `y ≤ v[i]`, with `u` nondecreasing and `v` nonincreasing. The formula below requires disjoint independent axis groups after conditioning. Sharing an axis and treating its copies as independent would change the weights.

## Bounding unrounded edges

The [edge control](edge.rs) accepts 2–8 ordered keys with integer states from 0 to Q including both endpoints and monotone UNORM16 positions. For bucket i of n, define slack at a low edge u and high edge v with one erosion m by

```text
low   i × 65535 − n × (u + m)
high  n × (v − m) − (i + 1) × 65535.
```

Each slack is nonincreasing along its own axis. The cell satisfies that edge when slack is nonnegative. The clamped displacement is min(x+8,Q) for x in (0,Q]. If the final slack is nonnegative, all x qualify, including the upper atom. If the initial slack is negative, none qualify. Otherwise let s,t be consecutive key states with slacks a ≥ 0 and b < 0. The last qualifying pre-guard coordinate, clipped at zero, is

```text
max(0, ((s−8)(a−b) + a(t−s)) / (a−b)).
```

Full cells use the intersection of both edge tests. When they share an axis take the smaller threshold. With n ≤ 32, slack magnitudes are below 2²², the denominator is positive and below 2²³, and the numerator magnitude is below 2³². The signed i64 calculation therefore preserves the exact quotient and remainder.

Take floors to obtain an inner law and ceilings for an outer law. Both preserve nested thresholds. On each draw of the same continuous coordinates the inner cover is a subset of the unrounded cover, itself a subset of the outer cover. The extent and fixed-anchor filters preserve this order. Hence for every feasible anchor policy A,

```text
inner(A) ≤ true(A) ≤ outer(A).
```

The feasible policies depend on the universal draw reservation and required bits alone. For an inner optimizer P, let U be the largest outer score among all **other saturated choices**. Each feasible choice is dominated by some saturated choice. A choice dominated by P cannot improve the true optimum over P. The rest can gain at most max(0,U−inner(P)) over P. The 32-bucket, two-draw example checks all 29 legal adjacent pairs. The [Python reader](../test_m7_garment.py) directly integrates the rational crossing locations before rounding and verifies the winner and bounds. An outer law is for pricing only.

## Summing all selected subsets without visiting each one

For cell interval `[a,b]`, let `F(a,b)` be the measure that every cell is covered. In one conditional case, expand the product of `1 − indicator(cell uncovered)` over the cells. A selected subset `S` contributes `(−1)^|S|` times the measure that every layer misses every selected cell. Subsets containing a skipped cell contribute zero. Write the selected cells in increasing order, with sentinels `−1` and `B`.

For one unimodal axis with leftmost peak `c`, the miss length is `Q − max over i in S of t[i]`. The maximum occurs at a neighbor bracketing the peak. Give the unique consecutive edge `p → q` with `p < c ≤ q` the factor `Q − max(t[p],t[q])`, using zero at both sentinels. All other edges get factor one. Let `E(p,q)` be the product of these factors over all unimodal axes. The bracketing argument fails for a merged `(128,0,128)`. The middle cell is never covered, yet the single-peak shortcut gives positive measure to full coverage. Conditioning handles this case exactly.

For an independent pair, use `u[−1] = 0`, `u[B] = Q`, `v[B] = 0`. When `u[p] < x ≤ u[q]`, the first selected cell eligible on the first axis is `q`, or there is none at the terminal sentinel. All later cells have second threshold at most `v[q]`. A miss on every selected cell therefore has area

```text
sum over consecutive edges p → q of (u[q] − u[p]) × (Q − v[q]).
```

For `m` such pairs, keep a vector indexed by subsets of the pairs. A set bit means that pair's area term has been assigned to an edge. On each edge, copy the incoming vector and, once per pair `s`, add `value[R] × area_s(p,q)` to `value[R ∪ {s}]` for each `R` lacking that bit. Then multiply the vector by `E(p,q)`. Call this linear transfer `T(p,q)`. Reading the all-bits entry after the terminal edge sums each assignment of one edge per pair exactly once. This evaluates the product of area sums.

For fixed first selected cell `i`, let `H(i,j)` accumulate signed paths whose last selected cell is `j`. Let `e` have value 1 at the empty subset and 0 elsewhere. Zero out paths selecting a skipped cell. Then

```text
H(i,i) = −T(−1,i) e
H(i,j) = −sum over i ≤ k < j of T(k,j) H(i,k)
C(i,j) = all-bits entry of T(j,B) H(i,j)
F(a,b) = F(a+1,b) + F(a,b−1) − F(a+1,b−1) + C(a,b).
```

Each selected cell contributes one minus sign. The last line sums all nonempty subsets by their unique first and last cells and includes the empty subset once. Initialize every empty interval with the full unconditioned volume of the remaining axes. The table takes `O(B³ (m+1) 2^m)` operations per conditional case. Weight conditioned cases by their interval lengths and pad unused axes by factors of `Q` to obtain the common denominator `Q^8 = 2^64`.

All edge terms are nonnegative before the inclusion and exclusion signs. On one path each axis contributes at most `Q`, and the partial sum of areas for a pair is at most `Q²`. Each vector entry thus sums at most `2^32` path contributions bounded by `2^64` apiece. The signed accumulations fit `i128`. With at most 1,024 rows, positive 16-bit weights and at most `floor((2^32−1)/3)` triangles per row, the aggregate triangle numerator is below `2^121`. Keep the required-bit count separate.

## Independent check by the first uncovered cell

The [second evaluator](first_gap.rs) works entirely with nonnegative counts. Directly enumerate unit slabs for any shared axis first and mark its covered cells fixed. Each remaining independent layer has one interval, possibly empty. For an interval exactly [l,h], the layer's mass is

```text
single   max(0, min(t[l],t[h]) − max(t[l−1],t[h+1]))
pair     (u[l]−u[l−1]) × (v[h]−v[h+1]).
```

Use zero at the outside neighbors. The single formula follows from unimodality. It requires both endpoints to be covered and both neighbors to be uncovered. The pair formula chooses the first and last eligible cells on different axes. Assign leftover mass to the empty interval with end −1.

Fix the first cell l. For layer a let A(a,k) count intervals ending before k, including empty. Let R(a,j,k) count intervals strictly to the right of j and ending before k. For layer set S, let G(k,S) count outcomes where all its intervals end before k and they cover [l,k) together with the fixed cells.

An outcome violating coverage has a unique first gap j. It cannot be a fixed cell. Because no interval covers j, every layer lies entirely to its left or right. Put the empty interval on the left. Write T for the layers on the left. They alone, together with the fixed cells, must cover [l,j). This partitions every failure once, giving

```text
G(k,S) = product over a in S of A(a,k)
         − sum over nonfixed l ≤ j < k and T ⊆ S of
              G(j,T) × product over a in S outside T of R(a,j,k).
```

At k = l only the first product remains. To extend the unrestricted coverage probability from [l,k) to [l,k+1), subtract failures first occurring at k. Use the same inner sum with j = k and the right bound replaced by B. If k is fixed there is nothing to subtract. Each inner sum over subsets uses one pass per layer, adding the smaller subset's value times its right count to the corresponding larger subset. This costs `O(B³ (L+1) 2^L)` for L remaining layers. Unlike the signed path calculation it never multiplies by a bracketing peak factor. The two methods share the final extent and component conversion. The separate product check classifies actual bucket masks directly.

## Runtime mask arithmetic

The [range table](cover.rs) stores, for each i, masks of valid buckets with low endpoint at least i and with high endpoint at most i. Intersect the corresponding masks for each maximal covered cell interval, then union the results. A contiguous extent fits inside the union of covered cells exactly when it fits inside one such component. An empty or uncertified bucket belongs to neither table. The direct control checks each bucket's extent mask individually.

To filter K by A, put X = K AND A. Add K and X modulo 2³². At a set bit of K with anchor bit a and incoming carry c, the outgoing carry is a OR c. It can also be read as a OR the complemented sum bit. At any zero of K the summands are both zero, so the carry stops. This procedure therefore marks the suffix of each run starting at its first anchor. Applying it on reversed bits marks the prefix ending at its last anchor. Their union is the desired whole-component filter. Discard terminal carries to keep opposite ends of a rail separate. The alternate implementation visits one run at a time.

## Verifying the decision independently

The [Python reader](../test_m7_garment.py) integrates the supplied laws by direct products of threshold intervals. It also checks the chosen anchors without using the pair reduction. In an arbitrary mask shrink each hidden component to one anchor. This cannot decrease the number of visible runs, and any subset of anchors can itself be the hidden mask. Thus an adversary scanning buckets may choose visibility everywhere, or omit a bucket only at an anchor. Keep the worst draw counts ending visible and ending hidden. Start a new chain with a break and charge the first visible run. For a fixed prefix, these two counts determine every future draw decision. The last chosen anchor determines whether a new anchor hits each weighted component for the first time. Group prefixes by those three values and keep the highest score in each group. This verifies both the global optimum and the explicit complete-chain worst-case witness in [the recorded examples](vectors.txt).

## Production boundary

The certificate ends at the fixed anchors and the declared chain envelope. Before adopting any result, verify per-level physical ranges and every pass against L2, preserve D4 motion and weld history, and run T1–T9 including pressure, temporal, pool and pixel checks. A changed source, holder map, cover proof, recipe, or draw layout needs revalidation before publication. A failed proof retains the prior admitted revision or requires a separately qualified fallback.
