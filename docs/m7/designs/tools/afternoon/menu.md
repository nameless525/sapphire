# Which choices can wait?

An offline [LC17 / S116](../../m7-native-life.md#depth) study. Suppose a visitor can pack a shuttle **or** a lap. One plan keeps the sail workshop open and another keeps the lens workshop open. A list of reachable stops gives both names. Can the visitor pack once and still decide between them at the square?

[The afternoon fixture](visit.py) supplies the histories. [The Rust evaluator](menu.rs) answers two different questions at every decision.

* **Adaptive width** is the largest number of options the visitor can keep in every outcome. Their names can depend on what happens.
* **Named menus** are the inclusion-maximal sets the visitor can promise before those outcomes. Every subset of a reported menu also works. Two reported menus can require different plans.

For example, if one stock outcome leaves sail and lens and another leaves sail and stars, width is two. Only sail is guaranteed by name. One plan for a menu must support **each** requested second activity followed by free rest. It never needs to fit **all** the second activities into one day.

## Order the decisions

Freeze the reviewed activity keys and assign one bit per key. For a gate `g`, write `D(g)` for the family of requests the visitor can keep open, and `w(g)` for adaptive width. A request is a subset of bits.

| Gate | Meaning | D | w |
|---|---|---|---|
| `E m` | One actual prefix at the choice, with rest available | All subsets of mask `m` | Number of set bits |
| `X` | No route to rest | Empty family | −1 |
| `P i …` | Pick one plan with the information available now | Union of child families | Maximum child width |
| `A i …` | Cover every possible reply in scope | Intersection of child families | Minimum child width |

These rules follow by asking whether a **single specified request** can be met. `P` needs one witness for that entire request. Taking the bitwise union of alternative purchase masks could invent a witness. `A` needs a witness in every reply. Subsequent decisions may vary only if the visitor can tell those replies apart. Asking instead for at least `k` options gives the width recurrence. `E 0` accepts the empty request. `X` rejects even that.

[One test](menu_checks.rs) has three prepayments and three possible worlds. Payment *i* loses activity *i* in world *i* and keeps all three elsewhere. Without a signal any pair works and no triple works. A public signal separating one world from the other two **before** paying lets the visitor pick a payment whose matching world is excluded. All three now work. The same signal after paying leaves the three pairs.

To recover a policy for request `S`, at `P` take the first child with a reported superset of `S`. Recurse through every child of `A`. Check `S` directly at the exit. Use the threshold on child widths instead for an adaptive policy. Preserve the original action, observation and source links at each occurrence, even for identical answers.

**Boundary.** The evaluator checks a finite decision graph. Its producer must certify the initial history, eligibility, costs, timings, rest and visitor-visible information. Keep hidden distinctions together until a real observation separates them. A graph exposing the wrong facts or omitting an adverse outcome can give a perfectly calculated false promise. The numbers grant no stock, booking, knowledge or release credit.

## Evaluate many related menus

Every family is closed under taking subsets. With up to six activities the entire family fits in one 64-bit word. Position `m` records acceptance of the mask `m`. Use OR for `P` and AND for `A`. A mask is dominated exactly when some immediate one-bit extension belongs to the family. Six shifts, each restricted to positions lacking the corresponding bit, mark every dominated mask.

For larger inventories the general method uses a decision diagram over the **requested bits** within each game gate. Split on the highest supported bit `x`. The low child omits it. The high child removes it from requests containing it. Downward closure implies `H ⊆ L`. An empty high child can be dropped. Retain a word for the low six positions.

### Share the part that still needs a decision

Represent an edge by a core family and a disjoint mask `F` of independent options. Every core request can be combined with any subset of `F`. For example, all 32 activities available together need only the singleton core containing zero and an all-ones mask.

* If every maximal request contains `F`, those bits can be removed and stored on the edge. Any certified request extends to a maximal one, so adding any of those bits preserves membership.
* Before combining two edges, remove their common independent options from **both** operands. Union and intersection both distribute over this shared factor. Cache the smaller operation and put the options back once. Edits changing only those options can reuse the same calculation.
* On a split, an independent bit yields equal children. An unsupported bit yields an empty high child. Otherwise follow the stored children. Combine like children recursively. Lift identical children with `x` free, or move the common independent bits of both children onto the new parent edge.
* Within a terminal, let `W = Σ 2ᵐ` for core requests `m`, and `U = Σ 2ˢ` for subsets `s` of the free mask. Expand by ordinary unsigned multiplication `W × U`. The supports are disjoint, so `m+s = m OR s`. Each exponent has a unique decomposition and is at most 63. There is no carry or overflow.

The two direct-mapped caches compare complete operation or cell keys. Eviction can duplicate work. A collision can never identify two different keys. No correctness step depends on a canonical diagram.

### Recover maximal names by equality alone

Write `M(D)` for the maximal masks of a family. At one split, after restoring child factors,

```
M(parent) = (M(L) ∖ M(H)) followed by {h OR x | h ∈ M(H)}
```

All high maxima survive. A maximal low mask covered by any high request must equal that request, since the latter also belongs to the low family. It must then be maximal in the high family. This proves the subtraction rule. Adding disjoint constant bits preserves numeric order. A single sorted merge cancels equal masks, and the upper half follows in order because `x` is the highest bit. Decode each needed cell once. Rows can share that result and restore their own independent options on readout.

### When the list itself is short

With 7–12 activities, try a short list of maximal masks if there are at most two edges per gate on average. Prefer diagram sharing if the first 16 gates have at least four exits and those exits contain on average more than three quarters of the activities appearing in them. These are cost heuristics. Changing a gate order can affect time, never the result.

* For a choice among up to eight singleton or closed replies, sort the masks in eight slots. A proper superset must occur later. Discard any mask covered later, keeping the last duplicate. A zero pad cannot add a request to a nonempty family, and an all-closed fork stays closed. For larger choices maintain maximal masks after each insertion.
* At an intersection, AND singleton masks directly. Otherwise split the activity bits into at most six high and six low. Each input maximum accepts the Cartesian product of its two lists of submasks. OR the corresponding low words per high block. Intersect these small tables one reply at a time. A block survives exactly when low zero survives, since the families are downward closed. Suppress each nonmaximal mask by testing its immediate low and high extensions. Always compute adaptive width independently.
* Two arrays of 64 words, 32 maximal masks and eight sorting slots suffice for this step. Beyond 32 simultaneous maxima or a total of 1,048,576 general input mask expansions, discard the attempt and evaluate the whole graph with the diagram. Each expansion sees at most 32 maxima or 64 high submasks. Gate and edge scans and the emission limit still apply. No external row is written during a trial.

The diagram also avoids a merge when a free bit present in every low maximum appears in no high request. Equality across the branches is impossible. Append the sorted low span, then the high span with the split bit restored. Keep charging both lengths even on this shortcut.

## A stress case with a checkable answer

Place 32 workshops in a ring. Weather selects one of two alternating matchings. An announced shortage affects a single pair in that matching. The visitor chooses which member to give up. Every outcome leaves **31** options. To promise names ahead of the shortage, avoid both endpoints together on every possible shortage edge.

For one weather outcome the maximal menus independently choose one endpoint per pair. That gives 65,536 menus per weather and **4,294,967,296** candidate intersections for a direct product. A dense membership table for one gate alone would take 512 MiB.

Together the two outcomes require a maximal independent set of the ring. Consecutive selected workshops must be two or three positions apart. With `k` selected there are `32 − 2k` long gaps. Choose a labelled starting point and their positions, then divide by the `k` possible starts per set. For `k = 11…16`, the counts `32 × choose(k, 32 − 2k) / k` are 32, 1,320, 4,224, 2,288, 224 and 2. The [differential](menu_checks.rs) checks all **8,090** final menus for validity, strict order and these counts. All 99 gates together emit 139,290 masks.

## Work limits

For `--cases`, use one ASCII graph. Header `m7-menu 1 B N` gives 1–32 activity bits and 1–65,536 gates. Supply one row per gate, using the syntax above. Child IDs are one-based and strictly earlier. Each fork needs at least one child. IDs can repeat. Masks and IDs are unsigned decimal. Output row `i width count mask…` lists masks in strictly increasing numeric order.

| Charged quantity | Ceiling |
|---|---:|
| Input bytes / child references | 16 MiB / 1,048,576 |
| Cells including empty and unit / recursive combine calls including hits | 1,048,576 / 16,777,216 |
| Decode charge / emitted masks counting repeated rows | 8,388,608 / 4,194,304 |
| Slots per cache | 262,144 |

Size each cache to twice the arc count rounded up to a power of two, clamped to 64 through 262,144. Charge terminal maxima and both input lengths of every new merge. The pool of decoded 32-bit masks is bounded by this charge. The small one-word path skips the caches and cell pool. Its work is linear in gates, arcs and emitted masks. For the diagram add cache initialization, combine calls and decode charges. Recursion removes at least one high bit per split, at most 26 splits. Game depth never consumes recursive stack.

A poor bit order can multiply the number of cells. Even a compact graph can ask for every 16-of-32 menu. For instance, track whether at least `k` of the first `i` bits are missing, by picking between the prior `k` case and the intersection of the prior `k−1` case with an exit forbidding bit `i`. The output alone can exceed the limits. Invalid input, allocation refusal in the evaluator or exhausted work returns an error before any result rows are written. Treat it as unresolved. Never drop choices or silently truncate a family.

## Reproduce

Run from the repository root. No Cargo dependencies. Timing is optional.

```sh
out=$(mktemp -d)
src=designs/tools/afternoon
rustc --edition=2021 -D warnings -O -C overflow-checks=yes "$src/menu.rs" -o "$out/menu"
"$out/menu"
rustc --edition=2021 -D warnings -O --test "$src/menu.rs" -o "$out/tests"
"$out/tests" --test-threads=1
python3 -ISB "$src/visit.py" --cases > "$out/visit"
"$out/menu" --cases < "$out/visit" > "$out/rows"
PYTHONPATH=designs/tools python3 -BS -c 'import sys; from afternoon import visit; sys.stdout.buffer.write(visit.corpus().expected())' | cmp - "$out/rows"
"$out/menu" --bench-cases < "$out/visit"
"$out/menu" --bench
```

The untimed checks ask the original graph a Boolean question for every subset and every width threshold in 2,048 seeded small graphs. They also test 512 graphs at 32 bits, every ordered pair of the 168 downward families on four bits under both joins, one-slot cache collisions, malformed input, exact limits and one unit short.

[The timing harness](menu_bench.rs) compares sorted explicit antichains with duplicate and equal-rank shortcuts, word-blocked bitmaps, and the diagram with and without removing common independent bits before cache lookup. For six or fewer bits compare the specialized single-word path in place of the last ablation. The explicit control stops at 4,194,304 simultaneous candidates, 33,554,432 total candidates or 134,217,728 dominance tests. The bitmap control stops at 8,388,608 words or 134,217,728 child-word reads. Skipped controls have no time.

Each invocation builds fresh tables and reads every returned mask and width. Check all rows outside the timed region. Exclude scenario generation, input parsing, policy recovery and text output. Rotate method order after a warm batch and report minimum, median and maximum of nine batch means. Report vector capacities in bytes at completion, separately from the shared graph. These exclude allocator overhead, temporary growth, stack and the harness. Measure peak resident memory and device costs separately.

| Sweep | What changes |
|---|---|
| Sparse, busy | 1,024 visits, each with four replies and six preparations per reply. Draw 12 activity bits with probability 1/8 or 1/2. Both graphs have 29,696 gates. |
| Repairs | Repeat a 12-stall ring for every subset of five unrelated options. Common factors can change even when the restrictions stay fixed. |
| Adjacent, apart | Keep the same 16-stall ring. Order bits around the ring or place all even stalls before all odd ones. |
| Wide | The 32-stall ring above. |

## Measurements on Apple M5

The [eight trials](menu_times.csv) used Rust 1.99.0 on arm64 with the optimized flags above. Entries in µs are medians of the eight within-process medians. Each trial checked complete answers. The final column uses the method selected by the evaluator, including its cost of selection for graphs above six bits. For the five-bit input the harness calls the same single-word routine directly.

| Graph | Explicit lists | Full bitmap | Diagram without pulling out common bits | Diagram | Selected |
|---|---:|---:|---:|---:|---:|
| 534 gates from the afternoon | 10.484 | 5.044 | — | 6.349 | **2.840** |
| Sparse | 591.855 | 782.500 | 1,614.896 | 1,581.771 | **273.625** |
| Busy | 1,944.979 | 1,941.979 | 9,716.604 | 8,930.854 | **549.104** |
| Repairs | 654.458 | 1,011.979 | 24.729 | 14.271 | 14.125 |
| Adjacent | 358.500 | 43.349 | 4.926 | 3.070 | 2.989 |
| Apart | 355.685 | 46.715 | 5.692 | 3.078 | 3.005 |
| Wide | Candidate limit | Bitmap limit | 100.666 | 91.812 | 91.813 |

The two 12-bit trials use 737,280 B of final vector capacity each, versus 4,382,720 and 15,392,768 B in the diagram. Even the faster of the two simple controls took at least twice as long as the selected method on both trials. On the four ring graphs the selector **uses the diagram**. Small differences between those two columns reflect measurement variation. On a synthetic late overflow in a separate debug-assertions probe the restart cost time, 10.27 ms versus 9.77 ms for the diagram alone. Keep all three controls when changing the distribution of activities or gate order.
