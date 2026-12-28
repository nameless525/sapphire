# How much of a sleeve can one extra draw hide?

**Two neighboring anchors can cost the same as one.** In the [six-bucket cuff](cases.rs), with three draws available, the best first pair lands in the middle. Taking that pair and adding the next best hides 24 indices on average. Planning both pairs together hides **27**. Both choices meet the same worst-case cap under every possible coverage mask.

This standalone [M7 D5 L16](../../subsystems/01-character-and-physics/m7-d5-garments.md) experiment chooses fixed trim anchors at cook or bind time. It keeps one mask per rail, across all weighted exposure states and LODs. The [proof](proof.md) separates three guarantees.

- **No new permission to hide.** Only certified current coverage of the entire outward bucket extent makes that bucket eligible. An anchor selects a connected eligible component. With a fixed binding, shrinking the eligible set can only shrink the actual cut.
- **A hard draw reservation.** A contiguous compatible chain needs one baseline draw and one more for every mutually nonadjacent interior anchor in a largest such set. This bound covers arbitrary post-extent masks, including failures and states absent from the workload. [The recorded decisions](vectors.txt) include a concrete complete-chain mask attaining each bound.
- **A precise optimization target.** Maximize expected omitted triangles under that universal reservation. Require an incumbent anchor mask when preserving every previous cut is important. At fixed eligibility, the resulting hidden set contains the prior one on every frame. The unconstrained optimum can lose individual frames. Either version can raise the draw count on a frame.

## A decision that survives rounding

Take one 32-bucket sleeve, two layers and a two-draw cap. Each edge has four monotone keys. Use a 223/65,535 rail margin and the clamped 1/32 exposure guard. [Inverting each segment](edge.rs) gives a conservative inner threshold and an optimistic outer threshold. **Only the inner threshold can authorize a cut in this control.** The [bound](proof.md#bounding-unrounded-edges) applies even when the true crossing falls between grid values.

With separate controls on all four edges, choose buckets **22 and 23** plus the two free ends. The inner law guarantees at least **462.417** expected omitted triangles. Every other saturated adjacent pair earns at most **442.079**, even using its optimistic law. The decision therefore maximizes the unrounded score. Any unsaturated choice can be extended to a saturated pair without losing reward.

Link the second layer's two edges to the same control and the argument stops working. The optimistic score of a competing pair rises above the chosen pair's conservative score. The Python verifier re-integrates both examples with exact rational arithmetic. It finds a single winning pair in the independent case and three tied starts in the linked case.

| Second layer | Inner winner score | True optimum | Best competing upper bound | Optimal pair starts |
|---|---:|---:|---:|---|
| Independent | 462.417694 | 465.183762 | 442.078888 | 22 |
| Linked | 578.750000 | 580.677049 | 583.621094 | 22, 23, 24 |

All scores are expected omitted triangles under independent uniform pre-guard coordinates, rounded for display. The linked case illustrates why counts of layers alone cannot determine their joint coverage.

## What gets compiled

The [validated input](main.rs) supplies 1–64 rails of 1–32 buckets, up to 1,024 weighted rows in total, and a common physical chain layout. A row fixes triangle counts, outward extents, participating layers and a motion law. A missing runtime certificate leaves its bucket visible. The prototype trusts the supplied chain breaks and calibrated geometry. Prove them on the actual mesh before use.

The [optimizer](bind.rs) spends at most one extra draw per chosen adjacent interior pair. A component receives its whole weight when a pair touches it. This becomes a weighted interval problem over possible pair starts. The optimizer handles one global budget across all rails and gives required anchor bits priority. It rejects an insufficient reservation. It binds the prepared data and plan to the same immutable actor. The [independent Python verifier](../test_m7_garment.py) instead scans individual bucket choices and tracks two adversarial costs, ending visible and ending hidden.

The continuous motion model admits four layers and eight independent coordinates with thresholds in units of 1/256. A layer can use one shared axis or its own pair of independent edge axes. Multiple layers on one shared axis can produce separated peaks. The compiler integrates those exactly. A pair sharing either coordinate with another edge is outside this pilot and is refused. Row weights can express mixtures. The runtime mask still needs measured L17 maxima, the guard, the one calibrated erosion and L21 geometry evidence.

Three integer controls compute the same weighted components.

1. [Peak and edge integration](moments.rs) expands inclusion and exclusion by the first and last selected cell. A single axis contributes at the edge bracketing its peak. Two independent edges contribute a sum of disjoint areas. A subset of the edge pairs records which terms have been assigned.
2. [First uncovered cell](first_gap.rs) counts failures by the first cell missed and the layers lying strictly to its left. It uses positive counts and a different recurrence.
3. [Direct product](moments.rs) partitions axes at distinct thresholds, coalesces duplicate intersections, then repeatedly merges the two smallest signature lists by union until two remain. It tests actual bucket masks directly. It refuses over 2²⁴ final products per row. In the full eight-axis case each layer has 529 possible masks, counting empty. The raw product has 78,310,985,281 terms. Two layers together can make any mask with at most two runs, giving 1 + C(33,2) + C(33,4) = 41,449 distinct unions. The last two lists still have 1,718,019,601 combinations. The peak calculation needs at most 5,456 predecessor visits on this row, each carrying up to 16 subset entries. These are different operations. Both analytic methods run on the full input.

A fourth arm chooses per row. The rule compares the number of coordinate boxes before merging with a count of candidate transfers. For n buckets and m edge pairs the latter is C(n+2,3) × (m+1) × 2^m, multiplied by the slab counts of repeated axes. Pick Product when the box count is no larger and fits its limit, otherwise use Peaks. Every mask merge preserves or reduces the input box count, so this choice cannot trigger a product-limit refusal. It predicts work, with no speed guarantee. The rule uses Product on all rows for `cuff`, `sleeves`, `mobile`, `street` and `shared`, on 5 of 24 rows for `coat` and on no rows elsewhere.

## What the fixtures exercise

All counts, profiles and index ranges are synthetic. [The generator](cases.rs) gives each of the first four outfits below two rows per rail with weights 7 and 3. The coarse row changes both extents and exposure and includes empty buckets. The cap includes the fixed reservation. The small cases exercise the [modular hero](../../subsystems/03-living-world/m7-d22-character-studio-ruri-mascot.md) draw limits with a deliberately compatible primary chain. They do not establish that a real modular character fits.

| Fixture | Rails × bands | Chains | Fixed draws | Cap | Layers |
|---|---:|---:|---:|---:|---|
| mobile | 2 × 16 | 1 | 0 | 2 | 2 lifted edges |
| primary | 2 × 24 | 1 | 0 | 3 | 4 lifted edges |
| street | 6 × 20 | 2 | 8 | 14 | 3 lifted edges |
| coat | 12 × 32 | 3 | 14 | 28 | 4 lifted edges |
| sleeves | 2 × 8 | 1 | 0 | 3 | 1 cuff per arm, 2 fastening positions |
| cuff | 1 × 6 | 1 | 0 | 3 | 4 independent half-time singletons |
| long | 1 × 32 | 1 | 0 | 3 | 4 broad peaks |
| shared | 1 × 32 | 1 | 0 | 3 | 2 peaks on one axis, a third peak and an edge pair |
| steps | 1 × 32 | 1 | 0 | 3 | 4 independent pairs with stepped thresholds |
| twins | 1 × 32 | 1 | 0 | 3 | 4 independent pairs with all 32 thresholds distinct per edge |

The [runtime experiment](cover.rs) compares direct extent masks with a transposed endpoint table. It also compares visiting components with two directional carries that mark the suffix and prefix of each anchored run. Both feed the same maximal, physically contiguous span emitter. There is no per-frame heap allocation in this emitter. The slower scalar check rebuilds eligibility and physical index ranges from individual cells and buckets. The 600-frame check makes five requests per frame, with a different LOD for the shadow, and separately checks a merged coarse holder. This is a CPU range check.

## Where pairs help

The `sleeves` control isolates a switch. Each of two compatible forearms has eight buckets of 96 quads each. Each bucket's extent includes its neighbors. After erosion the cuff covers three adjacent cells for 224/256 of the lift coordinate. Only the central bucket qualifies. The second fastening position moves this center by one bucket. Both positions have equal weight. The compiler must choose once for both.

With the same three-draw ceiling, optimizing one interior anchor per extra draw hides **168 triangles** on average. Retaining those anchors and allowing adjacent pairs hides **336**. Expected submitted triangles on the represented rings fall from 2,904 to 2,736, a **5.79% decrease**. Greedy pairing also recovers the entire opportunity here. This fixture favors the pair rule by construction. The `cuff` control separately exposes the cost of greedy order.

The following values are expected omitted triangles. `Available` counts every eligible component before the anchor filter. `Single` optimizes the same weights with one interior anchor per extra draw. `Kept` requires those incumbent bits. `Greedy` chooses adjacent pairs by exact marginal gain and breaks ties by earliest start. `Exact` has no incumbent requirement. Every column except Available must fit the same cap. Values come from `--report`.

| Case | Available | Single | Kept | Greedy | Exact |
|---|---:|---:|---:|---:|---:|
| cuff | 9.000 | 7.375 | 9.000 | 8.000 | 9.000 |
| sleeves | 336.000 | 168.000 | 336.000 | 336.000 | 336.000 |
| mobile | 818.702 | 458.335 | 458.335 | 458.386 | 458.386 |
| primary | 1,826.579 | 1,246.372 | 1,246.372 | 1,261.764 | 1,263.356 |
| street | 4,111.727 | 2,619.482 | 2,619.521 | 2,602.101 | 2,627.839 |
| coat | 11,625.807 | 5,406.773 | 5,421.741 | 5,454.756 | 5,454.756 |
| long | 3,300.975 | 3,298.205 | 3,298.205 | 3,298.207 | 3,298.338 |
| shared | 1,980.801 | 1,970.430 | 1,970.430 | 1,970.430 | 1,970.430 |
| steps | 1,783.998 | 1,752.914 | 1,752.914 | 1,751.853 | 1,752.914 |
| twins | 1,453.092 | 1,387.862 | 1,387.862 | 1,377.317 | 1,390.817 |

The `coat` reservation leaves over half the eligible triangles visible. The result is optimal for the arbitrary-mask promise. A tighter, proven reachable domain could admit more anchors. Treat `Greedy` as a useful competitor. It ties the optimum on four of the ten cases and loses to the strict single rule on three.

### Changing the motion law

The replay uses 4,096 frames per case. Four triangle waves move together, at offsets, at triple speed or in opposition. Every 37 frames one reading disappears. Every 113 frames all readings disappear. Rows alternate every 23 frames. They switch fastening positions on `sleeves` and LOD profiles on the other outfits.

| Case | Single total | Kept total | Exact total | Frames where Exact omitted less than Single |
|---|---:|---:|---:|---:|
| sleeves | 677,568 | 1,354,560 | 1,354,560 | 0 |
| mobile | 1,527,743 | 1,527,743 | 1,528,087 | 0 |
| primary | 4,085,885 | 4,085,885 | 4,147,502 | 1,001 |
| street | 8,736,757 | 8,736,849 | 8,860,152 | 953 |
| coat | 17,570,391 | 17,672,369 | 17,778,527 | 836 |

The totals count omitted triangles over time. Kept loses **zero** frames. The check requires every resulting visible range to be contained in an old visible range. Its largest observed draw count increases from two to three on `sleeves`. The complete three-draw reservation matters. On `coat`, Kept saves 101,978 additional triangle submissions across the replay. Unconstrained Exact saves 208,136 but loses to Single on 836 individual frames.

## Paired host results

One ARM64 macOS 27.0.1 development machine, rustc 1.99.0 with LLVM 23.1.1, optimized with overflow checks off. The [raw data](host.csv) contain 1,620 paired batches from three processes. The [harness](bench.rs) checks answers and discards a warm batch per arm. Each process uses all 24 permutations for four arms, or all six permutations twice when Product refuses. The unit below is the **median of complete batch means in µs per actor**. Wins compare unrounded times within each matched batch. Ranges refer to batch means. No individual frame percentile follows from these results.

### Compile the whole plan

Each arm starts from the same prepared input rows and includes validation, allocation, weight construction, the same exact pair selection, worst-case witness, rescore and destruction. Edge inversion, geometry certification and graphics work are outside the clock. Each arm of the full eight-axis control uses four repetitions per batch. The other cases range from one to 512.

| Case | Peaks | First gap | Product | Adaptive | Peaks faster than Product |
|---|---:|---:|---:|---:|---:|
| cuff | 2.0184 | 4.8553 | 1.6985 | 1.7213 | 0/72 |
| sleeves | 5.8922 | 6.4124 | 3.3162 | 3.4007 | 0/72 |
| mobile | 10.5273 | 17.3483 | 6.2891 | 6.4271 | 0/72 |
| primary | 21.5312 | 211.7032 | 156.5157 | 21.7500 | 72/72 |
| street | 45.5156 | 135.9009 | 66.6874 | 67.1562 | 72/72 |
| coat | 215.3955 | 2,736.8335 | 1,727.2080 | 406.4795 | 72/72 |
| long | 10.9791 | 114.7814 | 176.4896 | 11.0678 | 72/72 |
| shared | 51.9166 | 231.5311 | 59.8594 | 59.9480 | 72/72 |
| steps | 58.6670 | 142.3125 | 147.7710 | 58.8540 | 72/72 |
| twins | 120.9324 | 166.3438 | refused | 121.6979 | — |

On `coat`, the median paired Product/Peaks time ratio is **8.01**. On `long` it is **16.09**. Peaks loses every pair on `cuff`, `sleeves` and `mobile`. The adaptive rule avoids those losses relative to Peaks but loses every pair to Peaks on `street`, `shared` and `coat`. On `coat` it chooses Product for five rows, and its complete median is nearly double Peaks. Use the first-gap method as an independent correctness check. These measurements do not establish a universal fastest route.

### Choose anchors from the same weights

The [exact loop](bind.rs) visits only the ends of equal-gain intervals. [The proof](proof.md#converting-the-cap-to-a-choice-of-pairs) covers the tie rule. The following fresh pairs include the full predecessor scan in the same binary. Both exact arms must return identical plans. Single and Greedy can change the answer. Times include interval construction, planning, reconstruction and witness checks. They are separate measurements from the full compile.

| Case | Single | Greedy | Full scan | Exact with skips | Skips faster than full scan |
|---|---:|---:|---:|---:|---:|
| cuff | 0.6395 | 0.4953 | 0.6137 | 0.6208 | 18/72 |
| sleeves | 1.0619 | 0.8343 | 1.3220 | 1.0721 | 72/72 |
| mobile | 1.7855 | 1.1514 | 2.5293 | 1.7920 | 72/72 |
| primary | 3.4225 | 1.8320 | 5.6048 | 3.4694 | 72/72 |
| street | 7.5221 | 4.7435 | 20.6107 | 7.7618 | 72/72 |
| coat | 33.3543 | 18.5832 | 135.6927 | 34.8438 | 72/72 |
| long | 2.6774 | 1.0755 | 3.2754 | 2.6605 | 72/72 |
| shared | 1.8411 | 0.9701 | 2.7975 | 1.8392 | 72/72 |
| steps | 1.7044 | 0.8896 | 2.6748 | 1.7061 | 72/72 |
| twins | 3.3193 | 1.4678 | 3.7917 | 3.3997 | 72/72 |

Skipping equivalent choices cuts the median paired time by about **74%** on `coat`. It adds work on the tiny `cuff` case. Greedy is cheaper on all ten inputs. Its quality loss depends on the workload, as the six-bucket counterexample demonstrates.

### Resolve one changed actor

Each batch performs 2,048 complete local resolves on the 12-rail `coat` level with the same anchors and exposure vectors. The timer includes threshold reduction, extent checks, anchor filtering, range generation and local cap checks. It excludes marker projection, fit, physical pressure, draw-list publication, uploads and all GPU work. Inputs span 1–256 for varied, 196–256 for lift, and 1–48 for worn. The benchmark stores both extent representations together and uses one at a time.

| Exposure | Direct and runs | Direct and carries | Table and runs | Table and carries | Direct carries faster than direct runs |
|---|---:|---:|---:|---:|---:|
| varied | 0.2238 | 0.1758 | 0.2387 | 0.2094 | 72/72 |
| lift | 0.1509 | 0.1366 | 0.1569 | 0.1564 | 72/72 |
| worn | 0.1696 | 0.1529 | 0.1563 | 0.1563 | 72/72 |

The direct carry filter wins all **216** pairs against direct run scanning. Median paired reductions range from **9.5% to 21.6%**. On varied exposure, direct carries range from 0.1730 to 0.1927 µs per actor against 0.2138 to 0.2904 for direct runs. The larger endpoint table does not improve the carry median on any of these workloads. Prioritize the direct carry path for target tests. The partial CPU result leaves the full 5 µs resolve gate open.

## Storage and work

On the ARM64 host, the retained decision uses **4 B of anchor bits per rail**. The experiment keeps another 4 B per rail for the worst-case witness and a 96 B plan owner. The combined timing fixture uses 536 B per rail and level, including both extent alternatives, a sample reference, control fields and 136 B of index endpoints and mask. The direct table uses 128 B. The transposed table uses 256 B. The output holds 28 ranges and two counters in 240 B. Each sample occupies 56 B before its 8 B buckets and 132 B layer records. The 24 samples for `coat` have 20,160 B of logical payload including their records.

Offline compilation costs substantially more. The 40 B prepared owner references a 16,384 B weight matrix per rail. Peak integration stores up to 561 triangular gap entries of 24 B, plus signed tables, subset rows, axis data and shared-axis lists. The direct control can retain two 279,841-entry buffers even after duplicate removal, 17,909,824 B of requested payload. Its final combination limit applies after these merges.

At the 64-rail ceiling, 2,048 buckets in one chain allow 2,045 pair starts. The selection recurrence needs at most 34,848 B for 33 live gain columns, 30,464 B for its value ring and 57,288 B for traceback. The sparse loop adds 33 occupancy words and 33 slots for distance and score, another 1,848 B of logical scratch. Also charge the weighted intervals, candidate pairs and rail maps. A term is 48 B and a candidate is 32 B. Before filtering, 64 × (528 + 32) possible component and mandatory terms would occupy 1,720,320 B. These figures describe logical payload or explicit buffer requests. Vector slack, allocator bookkeeping, stack frames, duplicate control data, competing jobs, overlapping generations and process high water remain separate charges.

## Repeat the checks

From the repository root, use a trusted rustc 1.99.0 installation and Python 3.9 or later. No Cargo dependencies or network access are needed. The default executable does no timing.

```sh
cd designs/tools/garment
out=$(mktemp -d)
for overflow in yes no
do
  rustc --edition=2021 -O -D warnings -C overflow-checks="$overflow" main.rs -o "$out/garment"
  "$out/garment"
  "$out/garment" --report
  python3 -ISB ../test_m7_garment.py -v --native "$out/garment"
  rustc --edition=2021 -O -D warnings -C overflow-checks="$overflow" --test main.rs -o "$out/tests"
  "$out/tests" --test-threads=1
done
rustfmt --edition 2021 --check main.rs
clippy-driver --edition=2021 -D warnings main.rs -o "$out/lint"
clippy-driver --edition=2021 -D warnings --test main.rs -o "$out/lint-tests"
```

The 15 [Rust tests](tests.rs) include complete small anchor and eligibility enumerations, the width-33 predecessor, the final band, the disjoint-winner failure, all four-slab points of eight axes, 256 mixed profiles, invalid extents and axes, and arithmetic limits. The Python tests can also run on the stored vectors alone. The optional executable check compares its `--proof` bytes with that snapshot before independently verifying the plans.

The [snapshot](vectors.txt) is decimal text. Each `curve` gives the linked-axis flag, winning mask, lower optimum, upper optimum and best competing upper score. Each `actor` gives name, cap, fixed reservation, worst count, score and available weight. Its `rail` lines give a chain-start flag, required mask, chosen mask and worst-case eligibility witness. A `row` begins with its weight, followed by triangle count, low extent and high extent for every bucket. The endpoints 255 and 255 denote no extent. Each layer lists one or two axis IDs, then its threshold arrays in axis order. Scores are integer numerators over 2⁶⁴ before normalization by the sum of row weights.

For the paired timings, use the final overflow-off executable from the loop. The [collector](bench.rs) emits raw batch nanoseconds. The [reader](host.py) checks round numbers, batch sizes, process counts and balanced ordering. Its comparison column A means Peaks for `bind`, the exact skipped loop for `choose`, and direct run scanning for `resolve`. The two percentages give median paired savings of each arm relative to A and of A relative to that arm, respectively. Compare its summaries with the archived readings.

```sh
for run in 1 2 3
do
  "$out/garment" --bench > "$out/run-$run.csv"
done
python3 -ISB host.py --combine "$out/run-1.csv" "$out/run-2.csv" "$out/run-3.csv" > "$out/host.csv"
python3 -ISB host.py --source "$out/host.csv"
python3 -ISB host.py
```

## Acceptance boundary

A real binding must validate the physical order, all possible material and pass breaks, whole-part policies, merged holders and remaining actor draws for every LOD. Charge the tightest applicable allowance. A changed layout, generation or cover witness requires revalidation before publication. Reserve pressure, deformation, welds, predecessor history and placement independently. The experiment neither edits the engine nor grants timing, image, memory or release credit. Run D5 T1–T9 on actual content, including the uncut ID and depth oracle, full pass parity, pressure, allocation and history checks across targets. Leave this candidate unselected pending those results.
