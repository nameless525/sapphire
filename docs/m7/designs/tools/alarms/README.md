# First alarms for residents with different bars

A ferry crew shares a shift schedule. One rider is nearly hungry, a different rider is exhausted and a third recovers before the next stop. Which alarms interrupt the schedule first? [This D24 experiment](group.rs) uses the [existing individual projection](../life_time/lib.rs) at most three times for a private forecast of up to 1,024 different people. It recovers each person's exact seven bars at the first interruption, including residuals and simultaneous alarms. No synthetic person receives a booking, a choice or an alarm.

The [commute control](../commute/needs.rs) uses this projection with its own proof that the bars stay clear of both rails. The separate shared-residual mode here identifies **the first second that needs a split** before the caller applies the step. Its worst case is much more expensive.

## Run from the kit root

```sh
cd designs/tools/alarms
work=$(mktemp -d)
rustc --edition=2021 -Dwarnings -O -Coverflow-checks=yes main.rs -o "$work/run"
"$work/run"
for checks in yes no
do
    rustc --edition=2021 -Dwarnings -O -Coverflow-checks="$checks" --test main.rs -o "$work/test"
    "$work/test" --test-threads=1
done
rustc --edition=2021 -Dwarnings --test main.rs -o "$work/debug"
"$work/debug" --test-threads=1
```

The no-argument program and tests run correctness checks only. To build [the library](lib.rs) independently, use the same directory and temporary folder.

```sh
rustc --edition=2021 -O -Coverflow-checks=yes --crate-type=rlib --crate-name=life_time ../life_time/lib.rs --out-dir "$work"
rustc --edition=2021 -O -Coverflow-checks=yes --crate-type=rlib --crate-name=alarms --extern life_time="$work/liblife_time.rlib" lib.rs --out-dir "$work"
```

## Calling contract

1. Bind a nonempty ordered slice of at most 1,024 immutable opening values to `Group::new(now, rows)`. Keep rank, durable ID, membership, owner generations and permission checks together at the caller. The group borrows the slice. `subset` rebuilds extrema on a contiguous range at the current cut and preserves its exact past clipping.
2. Bind `Recipe::new(segments, bands)` to one repeating schedule and seven inclusive quiet intervals. Require independent lanes, identical rates, phase and outside cuts for everyone. Preserve the absolute origin. Guard the rails too if saturation has an observable effect. Cut at every outside dependency, including a change of weather or membership, coupled predicate, appointment, observation, random draw or unresolved effect. Restore from the exact bars and original phase. Rebuild derived state on restore.
3. `project` chooses the direct individual kernel for at most one period and prepares a summary for longer horizons. Share `recipe.prepare()` with `project_prepared` for many private queries. Use these two methods only for individually reconstructible bars or with an independent proof of valid shared storage. Their `split` field is always zero. `project_shared` additionally verifies the opening low bytes and watches for the first loss of sharing.
4. Read `Event { at, hit, split, work }`. Both ends of the interval are inclusive. The masks are lane unions in the [individual kernel's order](../life_time/README.md). `next.ties()` emits exact actor ranks and their masks at this cut. `next.stop(i)` gives the absolute second, seven full values and mask for rank i. A nonzero `split` requires a funded split or exact exceptions **before** applying the step. The returned values are private predictions at that second. `common_residuals()` certifies only its current endpoint.
5. Preserve every outside event due on the same boundary. [D25](../../subsystems/03-living-world/m7-d25-worldsim-governor-platform.md) owns exact rational ordering and funding. Revalidate after each effect and acknowledge any armed guard before resuming. A forecast issues no work, grant or time advance.

## Why two endpoint vectors suffice

Write `M = 65,280` and `x = 256 × byte + residual`. At every prefix the per-lane evolution is monotone in x, including through saturation and reversals. The lane's minimum and maximum therefore remain the images of its opening minimum and maximum. Each endpoint belongs to some real member. Each lane can have a different witness. Everyone is inside an inclusive interval exactly when both endpoints are inside it. This equivalence holds **at each prefix**, so taking the earlier of the two first hits is exact. A conjunction across lanes or actors would invalidate the argument.

Project the minimum vector. Limit the maximum query to that answer. If the maximum stops earlier, project the minimum again to its date. The two results now agree on the cut. A homogeneous group takes one query. Check the opening before either query.

For each lane keep the image endpoints L and H and the pivot p in the opening coordinates. The full readback is

```text
q(x) = L + min(max(x − p, 0), H − L).
```

Initially p is the minimum. A common translation followed by a clamp preserves the slope-one interval, possibly shortening it at either end. If the new width is positive, that surviving slope has the old offset `L − p` plus the **unclipped** total translation d. Consequently `p' = p + L' − L − d`. A zero width stays constant, so the pivot can be set to zero. This also proves that `0 ≤ p' ≤ M − (H' − L')`. Computing the pivot modulo 65,536 is exact because this interval contains only one representative of its residue. Time and guard arithmetic never wrap.

Every complete period contributes the same sum to d from any phase. Sum the remaining suffix and wrapped prefix in one segment traversal. Use exact elapsed durations modulo 65,536 for this sum only. All clipping and alarm dates still come from `life_time`. The combination recovers bars even when a very long interval would overflow an ordinary product.

## First loss of shared residuals

Two people at 65,279 and 65,023 share low byte 255. Adding two produces 65,280 and 65,025 with different low bytes. Comparing only the final extrema also fails. Starting from 100, 356 and 65,124, apply +200 then −512. The final values are 0, 44 and 64,768. The endpoints agree modulo 256 while the middle member differs.

Start from certified common residuals. A lane's width `w = H − L` is a multiple of 256. It cannot grow under a common clamped translation. Until it first shrinks, a positive step shortens it exactly when the new minimum exceeds `M − w`. A negative step shortens it exactly when the new maximum falls below w. Intersect the minimum's quiet band with `[0,M−w]` and the maximum's with `[w,M]`. Both contain their respective opening endpoints if the opening was quiet. The same individual kernel now finds the earliest alarm **or** width loss, even inside a skipped period.

At that first shrinking step all unclipped values have the same new low byte. All clipped values share the approached rail. If any values remain unclipped, the opposite endpoint is one of them. Thus the low bytes still agree precisely when the new width is divisible by 256. Apply this test to every lane and preserve any real alarms on the same second. Repeat only after a quiet whole-byte loss. Zero-width lanes stay together. Whole-byte rates preserve byte-aligned openings even on clipping, so those lanes need no width guard.

A quiet retry consumes at least 256 units of width. With opening widths `wᵢ`, the bound is `1 + Σ(wᵢ / 256) ≤ 1,786` iterations independent of elapsed time. The adversarial test attains the bound. Seven successive steps add 256 to one different lane each, then two common steps subtract and add one. The initial range is full on every lane. All 1,785 losses are quiet. A final iteration reaches the outside date. Removing the last two recipe steps makes the byte-alignment proof applicable and leaves just two individual probes.

## Sparse edits and ordered ties

[The optional index](index.rs) uses 32 leaves of 32 raw slots with a live mask per leaf. Each node stores live count, extrema, pivot and a sufficient residual certificate. Parent maps apply after child maps. For a child with minimum L and pivot p followed by a parent with pivot r, the first surviving slope starts at `p + max(0, r − L)` whenever the image is nonconstant. Evaluate the parent on both child endpoints for the new extrema.

- Updating a single slot pushes at most ten child maps along five levels, materializes at most 32 live values, rebuilds one leaf and merges five ancestor pairs. Masked slots contribute nothing. Rank and select use five ancestor or child counts plus one mask, with at most 31 low-bit clears for selection.
- A forecast borrows the index exclusively. Dropping it discards the prediction. `advance` updates only the private root, date and revision, refusing an unresolved split. Replacing a slot also consumes a revision, even when bytes match. Stale or exhausted revisions, invalid replacements and empty forecasts fail before mutation. The caller still owns identity, external revisions and restore. Use `materialize` to recover current live values and masks before releasing scratch.
- Traverse left before right. A node whose projected extrema are quiet contains no alarms. Otherwise at least one member there has a real alarm. With T tied people, at most `min(63, 1 + 10T)` nodes and `min(N, 32T)` live members need checking. Quiet calls traverse nothing. With all slots live, a single tie visits 11 nodes and 32 rows. All 1,024 ties visit 63 nodes and all rows. The fallback `Group::ties` scans the whole group on any hit.

## Work and memory

For P recipe segments, binding reads P for validation and P for translation data. External preparation reads another P. Binding the immutable group visits N rows. Each forecast iteration uses at most three projections of at most 2P segment visits plus one summary check each, and at most P more visits for translation. A private call builds at most one plan internally. A shared-width iteration can validate two new patterns and prepare both. `Work` counts these separately. After a private jump, uncertain low bytes can require a full opening readback for shared mode. One indexed read applies at most six maps.

64-bit size assertions cover a 96 B group, 128 B recipe including the normal pattern, 104 B prepared plan, 48 B event including 32 B work, and 42 B per map. Add 24 B per external segment and 14 B per opening row. The optional 3,064 B index includes 63 nodes of 46 B, 128 B masks, slice, date, revision and padding. Add 136 B for a forecast, 6 B for refinement counts and up to 14,336 B for its external scratch rows. Never infer spare Pool 3 bytes from these sizes.

The separate `no_std` library forbids unsafe code. A checked optimized aarch64-apple-darwin object with embedded bitcode disabled had 18,856 B of text before linking the individual kernel or instantiating caller-specific tie callbacks. Its `Index::new` frame alone used 6,048 B. Recheck stack peaks including return storage, nested calls and the at-most-six-level tie walk on each target. Assembly-only builds also succeeded for iOS and Android ARM64, Windows and Linux x86-64. These are host compiler checks.

## Differential evidence

[The city fixture](main.rs) groups 25,000 and 75,000 synthetic openings separately in 99 groups, with four start offsets and a 43,200-second night crossing `2³²`. The first three high bytes identify every member uniquely. Low bytes vary too, so this is a private, individually backed forecast. The prepared individual reference shortens later horizons as soon as an earlier alarm appears and reprojects previously later results to the exact shared cut. Full comparison matched all 100,000 timestamps, seven-bar states, masks and ordered ties. The reference made 110,800 calls and the candidate made 198 extremal calls. The latter still reads the openings, reconstructs the output and checks ties.

[The tests](tests.rs) also compare whole-second stepping, every signed rate and legal opening in a paired sweep, weather changes one second before, on and after a crossing, 20,000 generated changes of schedule, clipped subsets, restored next seconds, wrapped phases through `u64::MAX`, 3,584 indexed edit rounds, sparse and full ties, all-masked groups, capacity plus one and exhausted revisions.

## Host measurements

Run [paired timings](bench.rs) separately. [The driver](timings.py) records source hashes, flags and three fresh processes. Each workload checks full equality before timing and after each of 12 alternating pairs per process. Inputs, output capacity, comparisons and printing are outside the timers. Cold binding, preparation when used and output stores are included. Each raw row alternates reference and candidate nanoseconds, regardless of execution order.

```sh
python3 -ISB timings.py --bench > "$work/local.json"
python3 -ISB timings.py --report "$work/local.json"
```

The first five rows compare the existing individual kernel with immutable groups over 100,000 people. `night-ties` returns every group date and ordered tie without untied bars. The other four write complete stops. Both arms use direct projection for the 183-second cases. `opening-all` arms every member immediately. `singleton-183` forces 100,000 groups of one.

The last four rows compare linear regrouping with the optional index on one 1,024-person group, including initial scratch copy and index construction. Each round replaces the prior exceptional slot and writes 1, 32 or 1,024 slots, then forecasts from the edited opening and records all ties. The two-edit and dense-tie workloads each contain 256 rounds, the 33-edit workload 128, and the 1,025-edit workload 16. Dense ties return all members. The other edit workloads have one tie each.

[Recorded host run](alarms_arm64.json) on Darwin arm64 rustc 1.99.0 (b940084d7 2026-09-28). Reproduce the table with `python3 -ISB timings.py --report alarms_arm64.json`. Times are medians per complete workload. The ratio is the median of the 36 paired ratios. Smaller than one favors the candidate.

| Workload | Reference µs | Candidate µs | Candidate / reference | Faster pairs |
|---|---:|---:|---:|---:|
| night-all | 2,281.52 | 1,042.69 | 0.455 | 36/36 |
| night-ties | 2,080.94 | 980.40 | 0.474 | 36/36 |
| direct-183 | 1,048.23 | 1,026.92 | 0.996 | 20/36 |
| opening-all | 643.12 | 1,027.62 | 1.608 | 0/36 |
| singleton-183 | 1,177.29 | 5,744.29 | 4.840 | 0/36 |
| two-edits | 2,399.42 | 259.48 | 0.108 | 36/36 |
| dense-ties | 2,527.94 | 1,668.08 | 0.657 | 36/36 |
| 33-edits | 1,208.15 | 1,298.48 | 1.057 | 2/36 |
| 1025-edits | 159.42 | 4,696.23 | 29.464 | 0/36 |

For these inputs the private group forecast helped on the long shared night. The short direct workload was close and grouping regressed with immediate alarms and singletons. The extra index helped for two writes per forecast even when every member tied. Rebuilding linearly won most 33-write pairs and every full-rewrite pair. Keep individual service for singletons and short or early-exit profiles, and the linear path for heavy edits. These are fixture-specific comparisons. Choose a path only by a qualified deterministic profile. No live wall clock selects simulation behavior.

## Remaining obligations

This is a private offline [WS1](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md) control. The city test alone has a 1,400,000 B opening witness and the full-output benchmark reserves two 2,400,000 B arrays. No new resident field, scheduled operator, memory allocation, calendar shortcut or production budget follows from these results. Preserve all raw ID and ticket rules, paid residual and exception storage, separate service and work caps, exact deadlines, callbacks, promotion, rollback, save and publication checks. A lost certificate or an unfunded split requires existing funded exact service or pre-mutation refusal of optional work. [Acceptance](../../m7-acceptance.md) still requires full owner replay, zero lateness, allocation guards and device measurements.
