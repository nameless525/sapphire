# Editing a watershed, scattering its bank and solving a dungeon

The [Rust harness](../procgen_core_v2.rs) runs four extra offline experiments. A raised sill can close a ford seven cells away. In a wider channel the same kind of edit changes the placement of trees, rocks and shrubs, including competitors on dry ground. A separate dungeon solver groups compatible tiles without changing which floor the player gets.

These are reproducible CPU references. Page boundaries, authored lake outlets and the placement rules are fixed. Cross-page spill reconciliation, live water, route grants, publication and device budgets require their own tests. The original twelve-kernel scorecard still runs with `--json`. Its digest is `0xe68200c7a6e8fdf8`.

## Reproduce from the repository root

Use a 64-bit target. Add `-C target-feature=-fma` on x86-64. The [wrapper](../test_m7_procgen_core_v2.py) also checks the ABI, assembly and published pins.

```sh
python3 -ISB designs/tools/test_m7_procgen_core_v2.py -v
work=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -C llvm-args=-fp-contract=off -D warnings \
  designs/tools/procgen_core_v2.rs -o "$work/procgen"
"$work/procgen" --ford-history | diff -u designs/tools/procgen_v2/ford-history.json -
"$work/procgen" --hydrology-edits
"$work/procgen" --scatter-closure
"$work/procgen" --scatter-cold
"$work/procgen" --wfc-supports
```

## What the measurements cover

These local macOS arm64 examples use rustc 1.99.0. Each entry is the median of seven process medians in microseconds. Each process alternates AB and BA across five rounds with preallocated buffers. The edit tests, 27-page batch and the three synthetic wall comparisons use one warmup and two traces per round. Static scatter and dungeon generation use two warmups and seven calls per round. Initial solves, validation of bed edits, packing and any dense retry count in the respective timings. Verification, fixture preparation and allocation happen outside. Only the deterministic values are test gates.

| Work per call | Reference | Candidate | Reference µs | Candidate µs | Output digest |
|---|---|---|---:|---:|---|
| P8 ford, first solve + 32 sill edits | full radix | repair | 10,104 | 371 | `0xbf01e97a61498b5b` |
| P8 terrain, first solve + 16 brush strokes and their undos | full radix | repair | 21,314 | 861 | `0x164ceaecd3773780` |
| P8 basin, first solve + 2 outlet edits | full radix | repair then rebuild | 901 | 947 | `0x700ea4ea82483d0c` |
| P9 one page including all mask samples | synchronous grid | conflict graph | 752 | 478 | `0x61fbc8041c485344` |
| P9 cold, one page including fresh masks | synchronous grid | priority buckets | 713 | 119 | `0x61fbc8041c485344` |
| P9 cold, 27 fresh pages | synchronous grid | priority buckets | 24,546 | 4,949 | `0xf8ec2aaad3ec60f4` |
| P9 synthetic wall | synchronous grid | verified stall | 157 | 38 | Both refuse 4,096 unknowns |
| P9 wall with one late winner, replay control | synchronous grid | failed stall check then replay | 452 | 670 | Both refuse 4,096 unknowns |
| P9 same late winner, current worker | synchronous grid | verify the page stays unresolved | 454 | 40 | Both refuse 4,096 unknowns |
| P9 bank, first solve + 32 prefiltered changes | fresh graph | graph repair | 9,276 | 1,841 | `0x87bbf1196b81bcd7` |
| P10 eight floors | per-tile supports | socket classes | 623 | 192 | `0xdc37273e11783ba7`¹ |

¹ P10 hashes the separate 1,000-floor verification run. P8 hashes every generation, including terrain, level, flat distance, D8 and catchment. P9 hashes the packed page or sequence of packed page digests. The dense basin was **5.2% slower** with repair. Use a direct solve for known dense changes. The two late-winner comparisons time the same grid separately. The measurements describe these particular traces, including repeated undos. They establish no average speedup for a campaign.

## P8 · Why a distant ford can change

[Hydrology](hydrology.rs) uses a 128 × 128 page with signed Q16 heights. Give each outlet the label `(bed, 0)`. Other cells choose the adjacent minimum `(level, flat distance, row-major ID)`. For bed `b` and chosen pair `(l, d)`, the lifted label is `(b, 0)` if `b > l`, otherwise `(l, d + 1)`. This operation preserves order and strictly increases its input pair. Every D8 arrow therefore leads to a smaller pair and ultimately to an outlet.

1. Validate the next generation, nonempty sorted unique edits, old bed values and protected outlets before writing. A raised bed above its old filled level breaks its old drainage proof. Follow the old arrows backwards. Stop only **above** the largest raised bed. At the first such step the old route still resets distance to zero. At equality a new flat can extend arbitrarily far.
2. A lowered dry cell can improve a route across the old divide. Seed it and the invalidated cells from outlets and retained neighbours. Retained labels are upper bounds, since the old paths outside the invalidated region remain available or improve. Settle every improvement with an indexed min-heap. Monotone lift makes the smallest pending pair final. A submerged edit below or at the old level can leave all labels unchanged while still changing depth.
3. Reselect D8 directions on the touched cells and their one-cell rim, including ties. Both destinations of a changed arrow can gain or lose flow. Include the old destinations, then follow new arrows to outlets. Contributions entering this set from outside are unchanged. Sum them at the boundary and use indegrees to accumulate the rest in topological order.

The 32 ford edits visit 256 labels, 960 directions and 1,024 sums across all successful repairs. The 3 × 3 strokes of ±25 cm and their undos visit 660, 1,392 and 3,901. Each phase counts its own cells. These totals exclude the first solve and failed attempts. Both basin edits exhaust scratch and reuse the same buffers for a complete flood. Neither can publish partial work.

Both timed arms retain flat distance. All 69 complete images also match the ordinary radix path on its published fields and a separate binary heap, FIFO and reverse-order accumulation on every field. Other tests include all 512 binary states of a 3 × 3 extreme-height patch, mixed signed batches, recovery after heap, direction and downstream journal exhaustion and a one-unit Q16 sill change that reverses flow 48 cells away without changing that cell's level.

### Static crossing contract

[ford-history.json](ford-history.json) records edge 1 from node 2 to quay 0 with cost 1. Each history row is `[generation, edge, open_bit]`. A sill at (3, 64) sets the level at (10, 64) to 2.25 m, 4 m and 2.25 m across three generations. The bed stays at 2 m. The ford allows depth ≤ 0.5 m. A separate bridge probe requires level strictly below the 3 m deck. Both reopen. The catchment of 836 cells measures contributing area in cell units. It supplies no current speed or discharge.

Always sample both raw bed and filled level for a new crossing. This is a cook input for WS1. BI6/IS7 own live conditions and WS2 must revalidate current route authority. A static bit alone cannot grant passage.

## P9 · Why dry ground can change

[Scatter](scatter.rs) generates one candidate per eligible 4 m cell, with a 64 × 64 interior and a 16-cell halo. Three rolling rows suffice to test all actual conflicts once. At two-cell separation even the nearest positions are 1,025 Q8 units apart, so the generated classes require a tree at one endpoint for a conflict. Authored landmarks with wider radii remain a separate pass.

Orient every conflict from higher priority to lower. An undecided vertex cannot have a lower accepted neighbour, since it would have blocked that neighbour at acceptance. Thus only incoming arcs matter. Store 24 destination masks per row and shift the accepted and waiting bits along each offset. Accept candidates with no incoming blocker, remove those with an incoming winner and keep the rest waiting. Unknown external neighbours still block acceptance. An unresolved interior or an overflowing output rejects the candidate page.

The static comparison includes 36,864 mask samples, 62,951 geometric tests in the graph, seven synchronous rounds and 797 accepted objects. Replaying Philox for accepted cells preserves the reference's Morton order and packed output. The historical P9 comparison against dart throwing remains separate, including its higher work and payload.

For mask-only edits, start with all conflicts, including dormant candidates. Reopen changed bits and their lower-priority descendants through enabled vertices. A vertex blocked in both masks cuts propagation. Every remaining vertex sees the same incoming decisions, so induction in priority order gives the same final choices as a fresh solve. Repack the whole interior. Rebuild on a different seed, page, class rule or radius.

A wider channel with a 3 m bank supplies the wet mask. Any wet 2 m sample blocks its 4 m cell. The first rise changes 109 eligibility bits, reopens 146 vertices and changes 39 acceptance bits, **11 outside the changed mask**. Both timers receive identical prefiltered masks and exclude P8 and mask conversion. The full grid independently checks every cut. Tests compare signed pages, 128 mask changes including full replacements, a 92-round chain and recovery after an unresolved halo or overfull pack.

### Cold pages without a saved graph

Use the [cold worker](scatter_cold.rs) for newly generated trees, rocks and shrubs. Keep the graph session for repeated mask edits with a stable page and key. Retain the synchronous grid as the independent decision check and the separate wider-radius path for authored landmarks. Only a successful page can publish.

**Priority and distance.** Start with a 74 × 74 window and 48 buckets ordered by class and the top four priority bits. Every live neighbour has equal or smaller radius. For a point at Q8 coordinate `p` and solver radius `r`, visit only cells intersecting the open interval `(p−r,p+r)` on each axis. Test the exact squared distance. Accumulate lower conflicts in a 25-bit mask. A live higher conflict in the same bucket defers the candidate before any write. Replaying the full 64-bit key for these ties keeps the global cell order, including signed coordinates. Winners reject their lower neighbours. Waiting candidates pass uncertainty downwards. A later winner can still reject a waiting candidate.

**Proof at the border.** Mark a candidate uncertain if any exterior point could be within the largest generated radius of 1,628 Q8 units. In descending priority order, a definite rejection has a definite higher winner. A definite win has only rejected higher conflicts and no possible exterior blocker. Both decisions therefore remain true in the full window. Replay every other interior root against the actual 96 × 96 window, including the original unknown two-cell rim. A higher winner always overrides uncertainty. Any remaining unknown interior returns the exact refusal count.

Cap deferrals at one extra pop per eight short-window cells, 684 in total. Below 2,048 uncertain page cells, use the ordinary full-window dependency walk. For denser cases first check whether every eligible known cell has a higher conflicting neighbour. If so, there are no first winners, no rejections and no later changes. The descending wall stalls here.

**A winner outside the page.** Raising the priority of the last known corner defeats the first check at centre 8,464. The original replay remains separately measured as `late_winner`. It makes 196,717 eligibility checks after the short sweep and charges 553,565 solve visits. The current `late_winner_cut` makes 9,216 checks and charges 47,752 visits including the first attempt. Both refuse exactly 4,096 unknowns. Across the seven host processes, the current worker ranged from 40 to 41 µs and replay from 663 to 973 µs.

To certify that the page stays unresolved, take all eligible points through padded row 79, the last page row. Include true rim points in these rows. Require every known point in this set and every known point touching it to have a higher conflict inside the set. Before the first win in or touching the set, all its members must still be waiting. Any earlier rejection would require an earlier such win. That first winner would therefore still be blocked. The true rim can never win.

A missing witness among the first 7,176 known centres already rules out this certificate. Later failures have established every required blocker through row 77, because conflicts span at most two cells. Recheck rows 78 and 79 using only blockers through row 79. For rows 80 and 81, require such a blocker only when a conflict crosses into the set. Use the larger of the two radii. The worker retains the six needed rows, 76 through 81, by cycling over 20 rows in 3,840 of its existing 5,476 words. The certificate makes no additional source calls. If it fails, use the original full 16-cell halo and charge every attempt.

**Bounds.** The short sweep uses at most 6,160 pops, the first probe checks at most 8,464 known centres and the ordinary walk uses at most 18,432 visits. Its 16-bit memo entries double as parent links. The extra certificate checks at most 368 centres and 92 × (19 + 14 + 10 + 5) = 4,416 cached slots. On success each of at least 2,048 unknown page roots would have required a final walk visit scanning all 25 slots. Skipping that work and the 4,608-word memo clear saves at least 53,072 charged visits even after the extra 4,784. A failed certificate can add up to those 4,784 visits. Tests include a one-unit change across an open radius, multiple winners beyond a striped page, a failed certificate followed by successful packing and a closed page that needs 182 synchronous rounds.

**Order and cost.** The upper 12 of the 24 significant Morton bits interleave the two 6-bit cell coordinates. With at most one tree per cell there can be no tie. A presence map distinguishes an all-zero record from an empty cell. Traverse that map in order and use the same cluster encoder. Non-trees stay in raster order. The tests compare all interior decisions and both wire arrays across 484 signed page and seed pairs, then check shuffled worker assignments, adjacent decoded radii, threshold ties, changed masks, output limits and recovery.

The single page uses 21,904 terrain samples, 35,438 solve visits and 8,645 packing visits, totalling **65,987**. The solve charges bucket heads, cells, pops, all scanned slots including dead ones, priority replays, propagation writes and the interior scan. It also charges every attempted stall scan, boundary check, retry clear, rescan, vertex visit and neighbour lookup. The `cut_slots` count is already part of `grid_slots`. Packing charges the page scan, presence map clear and read, object replays and emissions, Morton compaction, group reads including failed extensions, slots and cluster writes. These are algorithmic events. The historical grid and dart work counters omit mask generation and charge different events. They cannot give a work ratio here.

The 27-page batch uses three seeds over the same signed 3 × 3 region, with fresh masks and no saved decisions. Five roots across four pages retry. In the separate fresh-mask dart pairing, darts took 222 µs and the cold worker took 113 µs. Darts produced 1,274 different placements with no page seam guarantee. The cold result retains 797 objects, including 504 trees in 210 clusters. Keep the historical P9 score and its adverse comparison intact.

## P10 · Exact grouped supports

[Dungeon propagation](wfc.rs) uses five socket classes. For each direction store one tile mask per socket in spare compatibility rows 48–52. For a domain, union the opposite masks whose source masks intersect it. Both the original and grouped support functions distribute over union. Equality on all 48 singletons in each direction proves equality on every domain. A failed check requires the per-tile path. Collapsed cells still use one lookup. Queue order, MRV, draws, trail and undo stay fixed.

The work counter falls from 738,134 to 247,554 on the eight timed floors. The separate verification compares all emitted bytes and search outcomes on 1,000 seeded floors. A socket walk checks boundaries, access to the key, no exit bypass before unlocking and full reachability after unlocking. It records 431 backtracks, 543 restarts and zero fallbacks.

## Worker storage and boundary fixes

Storage below counts the owned data and reserved vector capacities on this 64-bit build. P8 and P9 include vector headers and structural padding. These are worker budgets, excluding allocator overhead, incidental call stacks, fixtures, validation oracles and separate caller inputs. Peak process memory and simultaneous job admission require separate measurements.

| Worker | Bytes | Scope |
|---|---:|---|
| P8 repair or dense retry | 149,776 | 149,504 planes + 240 control + 8 generation + 24 cursor. The caller supplies the 65,536-byte bed plane, terrain descriptor and strokes. |
| P9 cold | 48,436 | 27,380 B reused for scheduling, retry and Morton order, 20,640 B reserved wire capacity and 416 B controls including vector headers. |
| P9 static graph | 74,288 | Includes packed outputs and sorting space. The full grid uses 182,576 on this basis, or 182,440 under historical payload accounting. |
| P9 mask session | 77,376 | Additional live and dirty rows plus key and origin. The caller supplies a 1,536-byte eligibility mask. The P8 wet handoff uses 512 bytes. |
| P10 scratch | 16,304 | The separate 2,632-byte ROM includes 2,048 bytes of compatibility rows. A wire floor takes 4,096 bytes. |

P8 reuses the 2,048-byte visited vector as 1,024 two-ended slots shared by a journal and a heap. Queue positions temporarily occupy dead sum bits. A retained 32-bit word fits 15 bits for a sum up to 16,384, 14 for a distance up to 16,383 and three transient flags. Only this page uses the compact directory. The larger ordinary flood still uses full-width sums.

[Terrain and settlement checks](proc_pcg.rs) also cover signed cliffs, overflowing deposits, malformed placement links and full-width seeds. P7 compares unsigned height differences, stages complete next heights in the old delta storage and refuses unrepresentable material before committing a step. P11 validates sibling lists before unlinking and reduces seeds before the eight-template cycle. P10 now takes the mathematical remainder before adding the floor offset. With the maximum 64-bit seed on floor 1 the key's x coordinate is 4. Previously that case overflowed a checked build and an unchecked 64-bit build could produce 6. Recheck any fixtures made with that unchecked profile.
