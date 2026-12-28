# Motion matching for a twelve-legged walker

**Search eight feet and check the load on all twelve.** Two takes can share every search coordinate and disagree on whether a ninth foot just landed. In the [carrier trial](contact.rs), ignoring that foot picks the lower-ID take and misses the landing. The full filter picks the correct take. If the carrier changes after selection, the trial rejects the whole pending exchange, including the other foot's onset.

This standalone [D38](../../subsystems/02-rendering-and-world/m7-d38-creatures-mounts-swarms.md#creature-gaits) and [D16](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#keyed-search) experiment tests a separate 24-coordinate creature index. The existing 16-coordinate K2 route stays in place. Across eight synthetic banks and the additional sign trial, the packed search and two controls matched an independent source scan on **5,184 queries**, counting 64 adverse queries. The four ten-minute images total **1,337,372 B** before allocator costs. The [host measurements](#host-results) show faster filtered queries, a much slower cook and a loss on extreme inputs. **Leave this candidate unselected for release.**

## What the matcher decides

1. At an authorized search wake, take one frozen presentation query. Pin species, clip revision, topology, feature mapping and origin of the support bits externally. In this control one bank fixes the leg count and mapping. The caller supplies a binding generation, the current clip if any, a separate exact continuation key when available and optionally the only legal next transfer key.
2. Use the [packed index](main.rs) to minimize integer cost, then persistent clip ID, then original source tick. Each clip carries a union of motion sets. Each leaf carries a different 64-bit mask. Its bits denote complete combinations of set membership, enabled state, support, lead and stance within that clip. Resolve the query against those combinations once per visited clip. An empty intersection skips a whole leaf before touching pose data. An exact transfer key still needs a row check.
3. Recover the original clip and tick. Decode the pose and its contact tracks. **Never drive a foot from the search coordinates.** Recheck every intended contact against the frozen Step 4 supports before Step 8 commit. An empty result, stale binding, revoked carrier or missing clip requires a separately qualified continuation, recovery or reported failure. A denied pose cannot change L4 travel. Never publish a partial landing or replay an onset for another view.

Only the lookup and a small synthetic handoff run here. Production wake scheduling, character state selection, transitions, animation decode, publication and recovery remain separate work. See the [encoding, bounds and error proof](proof.md).

## Inputs and controls

The [generator](gait.rs) integrates body motion at 120 Hz and samples 60 clips at 30 Hz. Each clip has 180 or 300 indexed rows, giving 10,800 or 18,000 rows per rig. The two durations share their generating laws. They count as separate banks within one synthetic experiment. Four speed bands use 0.9, 2.0, 3.8 and 6.0 leg lengths per second before modulation. The generator varies yaw, drift, phase offsets, foot lift, duty factor and acceleration. It uses explicit support masks, holes, large persistent IDs and nonconsecutive source ticks.

- The first 16 coordinates include forward displacement and lift for each searched foot. Four-legged rigs add four lateral offsets and four forward differences. Six-legged rigs add the first four lateral offsets. The last eight coordinates cover planar displacement at 0.2, 0.4 and 0.6 seconds plus final relative facing. There is no fitted projection. On twelve legs the ordered endpoint pairs are 1, 3, 4 and 6. Pairs 2 and 5 retain support bits and independent tracks.
- The filtered case (`held`) uses a different steering and phase input, trial 9 against cook trial 0. Its 512 queries per bank ask for the matching speed set, style, stance and every support bit. Load, direction, lead and continuation constraints vary. Unseen animal capture and continuous play traces remain untested.
- The `wide` control uses 128 probes with masks open across compatible clips and all supports. The eight-leg ten-minute trial adds 32 extreme vectors at the signed seven-bit limits (`corners`) and 32 repetitions of a zero query on a different bank of random ±1 rows (`shell`). Wide and adverse cases stress search. They cannot authorize a live unfiltered plant.
- The [reference](checks.rs) visits every source row, checks eligibility directly and computes signed 64-bit integer costs without any packed metadata, boxes or traversal. It separately compares an unrounded weighted score and a 16-coordinate feet-only ablation. The [direct timing control](flat.rs) instead uses compact uncompressed 32 B rows, a predicate table, clip-level filtering, ascending keys and a cheap penalty test. The third path disables the empty-interval bounds on the packed image. All three answers must match the reference, including no result. The two packed paths must also agree on the next cursor.

The normal run checks all **115,200** bank rows, every decoded feature, predicate and identity, and sample scores and bounds. The [unit tests](tests.rs) include a further 2,048 mixed-mask queries with tick holes, arbitrary inputs and partial masks. They test widths and misalignment, high-bit masks, stale seeds, ties, full tick spans, malformed bindings, image and overlap limits. The dense random bank is refused, without dropping rows.

## The quality boundary

| Filtered probes | Queries | Empty | Eligible source rows | Packed full scores | Different winner vs unrounded | Different vs feet only |
|---|---:|---:|---:|---:|---:|---:|
| Six minutes, four rigs | 2,048 | 123 | 202,519 | 86,069 | 106 | 838 |
| Ten minutes, four rigs | 2,048 | 109 | 341,130 | 138,825 | 131 | 1,001 |

The 109 ten-minute misses split 6, 10, 32 and 61 across 4, 6, 8 and 12 legs. Keeping all feet eligible exposes real holes in this synthetic corpus. An empty match agrees with the scan but fails required movement coverage. A change relative to feet only demonstrates that the trajectory matters, without proving the new take looks better.

On the ten-minute filtered probes, the [offline interval test](interval.rs) recovered the exact unrounded winner in every nonempty case. It scored **3,319** original vectors in full precision after testing the integer intervals of the eligible rows, including the seed in the score count. It needed no second full-precision score on 1,077 of 1,939 nonempty queries. The maximum was nine scores. This path requires retained source data and checks all eligible intervals. The timing and image tables exclude it.

The separate [deck test](contact.rs) searches one annotated 48-tick stride per rig, with 28 stance ticks, two cycles, a moving and yawing support and an origin change. It interpolates source terminal tracks between 30 Hz samples. At quarter ticks of the 60 Hz owner, **6,720 loaded forward coordinates** agree with the unwrapped deck-local marks within 10⁻⁸ m, including 896 checks on the four secondary feet. Substituting the rounded search values for the searched feet produces **11.125–14.500 mm** peak displacement from the first observed point of a plant. This is an analytic one-axis test. [D1](../../subsystems/01-character-and-physics/m7-d1-contact-posing.md) final skin, normal gap, penetration, reach and slip still need measurements on the actual motion.

## Host results

One ARM64 macOS 27.0.1 development host, rustc 1.99.0, LLVM 23.1.1, optimized with overflow checks off. [Raw pairs](host.csv) cover three processes. Each discards one warm round and measures 13 rounds per query family. The [harness](bench.rs) rotates and reverses the three arms through all six orders. The unit of measurement is a complete batch, including eligibility, seed checks on indexed paths, key resolution, score selection, result writes and indexed work counting. The harness checks the output vector after the clock stops. The table shows medians of 39 batch times divided by queries per batch in **µs/query**. Ranges are over those means. Individual query tails and Desktop-Low and mobile measurements remain open.

| Legs | Rows | Filtered direct | Packed boxes | Packed with gaps | Packed range | Wide direct | Wide packed |
|---:|---:|---:|---:|---:|---:|---:|---:|
| 4 | 10,800 | 0.686 | 0.463 | 0.459 | 0.409–0.740 | 16.142 | 2.158 |
| 4 | 18,000 | 1.140 | 0.675 | 0.670 | 0.612–0.982 | 26.789 | 2.913 |
| 6 | 10,800 | 0.692 | 0.428 | 0.417 | 0.387–0.623 | 16.239 | 2.327 |
| 6 | 18,000 | 1.141 | 0.617 | 0.609 | 0.561–0.892 | 26.670 | 3.040 |
| 8 | 10,800 | 0.683 | 0.389 | 0.385 | 0.347–0.612 | 16.351 | 2.021 |
| 8 | 18,000 | 1.076 | 0.567 | 0.570 | 0.506–0.871 | 26.761 | 2.688 |
| 12 | 10,800 | 0.656 | 0.387 | 0.375 | 0.354–0.568 | 16.182 | 2.001 |
| 12 | 18,000 | 1.039 | 0.517 | 0.508 | 0.459–0.766 | 26.767 | 2.578 |

On filtered queries the packed path with gaps won 311 of 312 paired batches against direct scan. There was little difference between the two packed paths on ordinary motion. Empty-interval bounds can change traversal order and even add work. The eight-leg ten-minute case scored 32,643 rows with gaps against 32,619 without.

| Adverse eight-leg batch | Direct µs/query | Boxes µs/query | With gaps µs/query | Packed wins over direct |
|---|---:|---:|---:|---:|
| All signs equally distant from zero | 25.414 | 67.573 | 1.266 | 39/39 |
| Queries at corners of the i7 cube | 26.762 | 32.702 | 32.749 | 0/39 |

The sign trial visits just 300 full scores per query with gaps, down from 18,000. At opposite extremes the query can open enough leaves to score **16,387 rows**. Unpacking then costs more than the direct scan. Preserve this negative control. Never stop at a score quota or accept a different winner to meet a deadline.

### Storage and build cost

Each packed size covers the aligned typed owner, six heap payloads, actual descriptors, metadata and guard. Both arms exclude allocator overhead. The build medians in **milliseconds** cover allocation through destruction from the same prepared source, 21 pairs with alternating order after warmup. The packed build validates every row. The direct arm assumes valid input and skips that pass.

| Legs | Rows | Direct B | Packed B | Leaves | Predicate records | Residual B | Build direct ms | Build packed ms |
|---:|---:|---:|---:|---:|---:|---:|---:|---:|
| 4 | 10,800 | 363,688 | 218,130 | 767 | 1,037 | 122,049 | 0.470 | 11.083 |
| 4 | 18,000 | 594,840 | 340,219 | 1,060 | 1,084 | 203,551 | 0.712 | 20.102 |
| 6 | 10,800 | 368,232 | 216,413 | 758 | 1,321 | 119,488 | 0.498 | 10.967 |
| 6 | 18,000 | 599,640 | 336,576 | 1,073 | 1,384 | 197,576 | 0.763 | 20.371 |
| 8 | 10,800 | 372,072 | 212,345 | 760 | 1,561 | 114,092 | 0.474 | 11.051 |
| 8 | 18,000 | 603,704 | 328,466 | 1,109 | 1,638 | 185,892 | 0.784 | 20.780 |
| 12 | 10,800 | 379,848 | 216,318 | 788 | 2,047 | 113,843 | 0.518 | 11.251 |
| 12 | 18,000 | 612,968 | 332,111 | 1,112 | 2,217 | 186,450 | 0.827 | 20.826 |

At 18,000 rows the packed images are 42.8–45.8% smaller. If both builds are charged once, the difference of median build costs divided by the difference of median filtered query costs gives about **37,000–41,300 lookups** to recover the extra time. This model omits delivery, target allocation, cache contention, generation overlap and playback. Build offline and measure the actual reuse period.

## Repeat the controls

From the repository root on ARM64, with an installed Rust compiler and no Cargo dependencies, use a temporary output directory. On x86-64 add `-C target-feature=-fma` to the compiler flags.

```sh
cd designs/tools/gait
out=$(mktemp -d)
for overflow in yes no
do
  rustc --edition=2021 -O -D warnings -C llvm-args=-fp-contract=off \
    -C overflow-checks="$overflow" main.rs -o "$out/gait"
  "$out/gait"
  "$out/gait" --report
  rustc --edition=2021 -O -D warnings -C llvm-args=-fp-contract=off \
    -C overflow-checks="$overflow" --test main.rs -o "$out/tests"
  "$out/tests" --test-threads=1 --nocapture
done
clippy-driver --edition=2021 -D warnings main.rs -o "$out/lint"
clippy-driver --edition=2021 -D warnings --test main.rs -o "$out/lint-tests"
rustfmt --edition 2021 --check main.rs
for run in 1 2 3
do
  "$out/gait" --bench > "$out/run-$run.txt"
done
```

Remove `-O` for the slower debug checks. The default and `--report` runs do no timing. `--bench` uses the same inputs and prints raw complete-batch nanoseconds in sample order. In [host.csv](host.csv), align the samples with the same index in each arm's array, numbering runs and samples from one. `flat` maps to `direct_ns`, `boxes` to `boxes_ns`, and `split` to `packed_ns`. A build produces one packed image for both indexed variants, so the build rows leave `boxes_ns` blank. Group by legs, rows and case. Divide query readings by `batch_count × 1,000` and build readings by 1,000,000. Take the median over all three runs. Compare paired raw values before rounding.

### Admission remains open

Require the [shared admission checks](../../m7-capacity.md#animation-admission), the [AK12 coverage gates](../../subsystems/02-rendering-and-world/m7-d16-studio-anime-animation.md#motion-coverage), and the D38 S122 trials on each production rig. Re-run keyed parity with approved styles, forced wakes, continuation histories, rollback, load and support changes. Measure 3.5 µs spike, 2.5 µs six-minute and 2.2 µs S30 Desktop-Low bounds on the target. Price the actual clip bank, allocator, old and new bindings, selection metadata, decoder, probes, solver and queue lifetimes together. Confirm less than 5 mm final skinned slide per load including fractional samples, preserved events and fixed replay. Reject a replacement that misses a gate. This experiment grants no capacity or timing credit.
