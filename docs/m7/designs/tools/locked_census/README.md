# Ten active orchards at one bloom

This [joint admission](../../m7-capacity.md#joint-admission) experiment tests the LC5 part of the 79-unit collision. It compares two native implementations of the same [D44 bloom](../../subsystems/03-living-world/m7-d44-living-campaigns.md#ecology). The result supports testing a four-habitat kernel on the target devices. **It grants no governor price or release credit.**

Run from the repository root with Python 3.9+ and Clang with vector extensions on a little-endian 64-bit host.

```sh
python3 -ISB designs/tools/locked_census/run.py
```

[Driver](run.py) · [C++17 kernels and harness](bloom.cpp) · [Captured host sample](sample.txt) · [Independent scalar oracle](../test_m7_regional_ecology.py)

## What ran

The fixed ten habitats are 128–137 in realm 7, due together at second 100, ordinal zero. All forty trophic lanes have positive featured adults and young, zero ordinary biomass, capacity 8Q and zero interactions. Q is 65,536. The first four producer/moth totals are (8,4), (2,4), (4,2) and (4,3.5) units. Other rows cover near-threshold raw values, mortality and growth. The input generator fixes its seed. There is no harvest, claim, disturbance or route/transfer effect on growth. Frozen post-growth routes remain legal.

* The **old** control is an optimized one-habitat implementation of each phase written for this test. It allows ordinary cohorts, uses the dynamic D28 reciprocal and interaction matrix, skips trivial divisions and knows bloom and the absent orders just as the candidate does. This is a design baseline. The shipping engine has yet to supply its paired kernels.
* The **column** candidate stores the same twelve mass fields, packed identity and flags, ordinal and deadline as columns within each 640 B generation. BS1 continues to hold four arrays of 256 signed totals per generation. Each SIMD vector spans habitats. Packet calls load and store just their active interval. Ten rows take three preparation and three fold calls at width four, each split 4/4/2. Count the last two as a full packet. Count every interrupted run, retry, phase and owner separately.
* At bloom, maturity puts every lane's opening total into its featured adults. Preparation reads producer and moth totals, updates cover, fruit set, ceiling, ordinal and deadline, and clears featured young for predator and apex. It records the ten ceiling candidates in ten bytes. Plot selection, actual yield consumption and all publication stay with their owners.
* The private pre-growth view **requires a new staging representation**. Hold the unchanged published BS1 totals through the last reader. For ready rows use those totals as both private totals and featured adults, with all other cohorts zero. Read only initialized metadata from the private columns. A save or hash at this point must expand the logical rows and totals as in `stageArchive`. Ignore stale mass bytes. Keep phase, selected and ready masks, pins and generation together. A runtime requiring immediate physical writes of all staged rows and totals cannot use this quote.
* The fold materializes all four BS1 outputs and finishes all twelve mass columns. With K = 8Q the inner normalized mass is `x >> 3`. For rate `s × Q`, where s is −1, 0 or 1, the multiplier is `s × (Q − (x >> 3))`. The signed widened product shifts down by 16 with floor rounding, including for mortality. Clamp to [0,8Q]. Surviving adults are the smaller of opening and closing mass. The remainder is featured young. Producers never lose in this profile and the top two lanes have zero rates. Both controls include the integer step. Keep the ordinary BS1 appointment and avoid claiming a second saving for it.

The **canonical** preparation control writes full D44 and BS1 rows immediately. The **retained** control uses a 32 B side record per packet, indexed by packet start (320 B reserved, 96 B touched at 4/4/2). It requires matching preparation and fold cuts and writes canonical rows in the fold. Both are excluded alternatives. At width four their single-call preparation medians were 10.086 and 3.702 ns against 2.942 ns for one old preparation. The selected column path has no packet side record. The harness holds separate reference, candidate and comparison banks so it can compare bytes.

## When the shortcut is valid

In the prototype a full certificate checks the actual opening columns and BS1 totals, all ten identities, common valid season and deadline, cover bits, masses and rules. A clean read lease must name the actual bank and match generation, rules revision, season and due time. Check the frozen bloom, order, disturbance and growth predicates and require a clear dirty mask. The certificate and lease are 40 B each on this host. Fund reader lifetime, masks, revisions and simultaneous copies separately.

Assume an exclusive writer between leases. Mark a changed row dirty before any write. Refresh only a validated dirty row against the certified common calendar. A failed check leaves it dirty. Invalidate and rebuild on remap, generation, calendar or rule changes. Reject stale or copied guards and any unsupported predicates. The trial tests these checks in memory. The independent calendar lease rejects even a synchronized one-second error across all ten rows. Actual lease acquisition, writer interception, immutable revisions, phase tracking and publication still need integration. Pay validation and maintenance where they happen. A same-step refresh or full scan cannot take the clean-read price. Reserve the generic path beforehand or decline an unsupported composition before commitment.

## Checks and measurements

The driver reads the actual 4/4/2 staged and folded outputs and compares all totals, canonical 64 B records and ceiling bytes to Python. The separate LC15 check freezes route 9 from 128 to 129 for one unit against the opening. With territory limits (1,4,8) it compares both post-growth settlements. Veto moves zero and permission moves 65,536 raw units. With a five-unit request, the destination limits the transfer to two units at (1,4,8) and the source limits it to one at (1,7,8). A veto moves zero. Compare the entire expected state, receipts and empty stocking set. LC15 work is outside the timed LC5 jobs.

The native checks compare 100,010 rows including zero, single-raw-unit, threshold, random and capacity cases. They examine staged and folded bytes, untouched prefixes/suffixes and unselected BS1 cells. All 401 possible contiguous partitions of ten rows at widths 1–4 were crossed with all 401 fold partitions on the fixed fixture. The harness also rejects invalid inputs and stale guards. The current harness also checks a staged export for each of the 401 preparations and checks all 34 legal offset and length pairs in isolation. It initializes destinations with sentinel values so omitted writes cannot silently inherit the reference result. The bloom profile leaves no ordinary adults, so a separate case gives the scalar fold equal ordinary and featured halves. It checks that the odd unit follows the season that was committed before the crossing. The new write checks, wider route controls and independent synchronized-clock rejection were added after the original timing capture. A [repeat with that check enabled](repeat.txt) measured 5.154 and 7.043 ns for the two four-wide phase medians. The partial-packet maxima varied between runs. An additional host run under Clang undefined-behavior sanitization completed without diagnostics.

**Captured Dec 12 with the previous kernel; `bloom.cpp` has since changed its scalar fold and its abort checks.** The old scalar fold now does more work, so the ratios below do not describe the present source. A new capture of every table on this page is due on an idle host.

**Captured timings in ns.** Each observation averages 50,000 calls or ten-row passes after 256 warmups. The timed kernel order is shuffled for 31 rounds with noinline calls and compiler memory barriers. The auxiliary controls run separately. Times come from the steady clock on one warm arm64 host. P95 and maxima describe these averages. They do not bound individual job latency. `single` starts at 128, favorable to the old fold because that row has no net change. `pooled` includes every legal starting offset at each width. `ten` times the full pass including tails.

| All ten rows | Preparation median / p95 | Fold median / p95 |
|---|---:|---:|
| Old scalar paired with width four | 26.622 / 27.096 | 57.123 / 58.075 |
| Column, ten single calls | 14.549 / 14.943 | 24.464 / 24.940 |
| Column, 3/3/3/1 | 8.196 / 8.455 | 17.466 / 17.855 |
| Column, 4/4/2 | 5.156 / 5.258 | 7.133 / 7.268 |

| One call across offsets | Preparation p95 / max | Fold p95 / max |
|---|---:|---:|
| Old, one habitat | 3.243 / 3.606 | 5.617 / 7.008 |
| Column, one | 1.492 / 1.897 | 2.521 / 2.826 |
| Column, two | 1.651 / 4.682 | 2.896 / 9.201 |
| Column, three | 2.699 / 5.009 | 5.282 / 6.122 |
| Column, four | 1.983 / 2.111 | 3.297 / 3.694 |

Among column widths the slowest p95 occurs at three rows. The two-row preparation and fold maxima and the three-row preparation maximum exceeded their scalar counterparts. Price each shape from target evidence, including slow tails. Never divide the ten-row elapsed time by a guessed work-unit duration.

**Separate costs.** Median clean guard, single dirty-row refresh and ten-row certification took 0.961, 3.001 and 22.323 ns. Per ten-row generation the median detail import and export took 18.828 and 20.464 ns. The ready pre-growth export took 24.283 ns including private totals. The ceiling bytes are already staged. The column trial assumes resident inputs. Pay both conversions when needed, including both generations at a save or restore. None of these timings includes the rest of a save, hashing, cold access, governor dispatch, interruption, undo, plot consumption or serial publication. Check those costs, whole-step latency and all required device profiles independently.

## Separate eight-row experiment

Run [the second driver](wide.py) from the repository root. The first command prints warm host timings. The second checks the same cases under Clang’s undefined behavior and bounds sanitizers, with timing disabled.

```sh
python3 -ISB designs/tools/locked_census/wide.py
python3 -ISB designs/tools/locked_census/wide.py --sanitize
```

[The eight-row kernel](wide.cpp) processes exactly eight contiguous ready habitats in one native entry per phase. Each entry inlines two of the same four-row operations used by the column control. Loads and stores support unaligned vector starts. A ten-row run can use 8/2 instead of 4/4/2. Keep the original one-, two-, three- and four-row entries for tails and interrupted runs. A five-, six- or seven-row interval still needs a split. Never round a partial interval up to eight or span an owner, readiness or lease boundary. Preparation and fold still require separate admission. The entry offers no scheduler checkpoint between the two four-row operations. Mark a packet complete only after both halves finish.

The driver compares the actual 4/4/2, 8/2, 1/8/1 and 2/8 exports byte for byte, then checks the common result with the D44 and LC15 Python oracles. On the fixed fixture the native harness checks all 37 legal starts and lengths in isolation against poisoned destinations and rejects illegal ranges. It enumerates the 512 possible break masks and accepts 406 partitions using lengths 1, 2, 3, 4 or 8. Each preparation is exported before testing all 406 independent folds, giving 164,836 combinations. All three eight-row starts also match the scalar reference on 10,001 ten-row fixtures.

Apple Clang 17 passed the undefined behavior and bounds run. A separate AddressSanitizer build stalled at startup with that toolchain. The native `--check` passed with LLVM 23.1.4 at `-O2 -fsanitize=address,undefined -fno-sanitize-recover=all` using the Xcode SDK and linker.

In [the paired arm64 capture](wide.txt), each sample averaged 50,000 executions of the indicated cut after 256 warmups. The 31 rounds shuffled phases, offsets and cuts. Each phase for 4/4/2 used three entries. At 8/2 each used two. Median preparation over ten rows fell from 5.224 to 5.052 ns, and median fold from 7.226 to 7.169 ns. The corresponding p95 values were 5.742 and 5.210 ns for preparation, 7.636 and 7.403 ns for fold. These small differences do not establish a device speedup.

At offset one, folding eight rows took a median 6.618 ns in one entry against 6.582 ns in two four-row entries. Reversing 8/2 to 2/8 raised the ten-row fold median to 7.648 ns. Splitting 1/8/1 raised it to 10.771 ns. Test both the offset and tail on the target. Include interruption, lease, dispatch and publication costs before quoting a price. **No new governor price is assumed.**

## Mixed replay

The [mixed test](mixed.py) builds [C++17](mixed.cpp) with Clang. It compares phase outputs with the Python D44 trial, checks changed inputs, then times the original-order fixture under a warm open route. Five arms cover twenty rotated fixtures and two verdicts. Two ordered arms require twenty consecutive, typed directory records in the original order and separately exercise both verdicts without a prebuilt address table. Reject changed or rotated entries. No charge reduction follows from a timing sample.

```sh
python3 -ISB designs/tools/locked_census/mixed.py
python3 -ISB designs/tools/locked_census/mixed.py --sanitize
python3 -ISB designs/tools/locked_census/mixed.py --portable --sanitize
```

The last two commands check bounds and undefined behavior without timing the instrumented binary. Compare the [original four arms](mixed.txt) with the [scope of the measurements](../../m7-admission.md#native-comparison). The native test omits the other owners and production scheduler.

In [mixed.txt](mixed.txt) and [growth.txt](growth.txt), **exact** denotes the original typed directory order. Both captures populate the 246 ordinary habitats with four nonzero masses from [the dense arithmetic fixture](../test_m7_native_fold.py). Only the ten detailed habitats in the timed input have the saved opening values. The [saved incident](../test_m7_prefix_resume.py) opens each ordinary habitat `k` with `(k, 0, 0, 0)` in raw units.

### Prospective census widths

Run the [physical dispatch tests](../test_m7_census_width.py) and the native controls independently.

```sh
python3 -ISB designs/tools/test_m7_census_width.py
python3 -ISB designs/tools/locked_census/mixed.py --widths
python3 -ISB designs/tools/locked_census/mixed.py --widths --sanitize
python3 -ISB designs/tools/locked_census/mixed.py --widths --portable --sanitize
```

The [two captures](widths.txt) compare one scalar arm with six vector arms. Each arm performs twenty numeric directory searches, a freeze, eligibility checks, both growth halves, preparation, fold, route settlement and a final copy. Keep four habitats per vector. Change only the number of habitats per BS1 call and the two detail cuts among vector arms. The 8/2 arm performs one uninterrupted eight-row preparation and a separate tail. Its eight-row fold consumes the grown totals in one call, followed by the two-row tail. Never combine the phases.

For each ordinary input family, twenty directory rotations with corresponding orchard fixtures and two route verdicts gave **280 comparisons**. Check the 332 read bytes, prepared, folded and settled banks, ten ceilings at each cut and the transfer. Saved fixture zero transposes all 256 opening totals to columns before timing and checks both settled outcomes against [the independent scalar incident](../test_m7_incident_frontier.py). The other nineteen fixtures vary the orchards. Only fixture zero with the route open enters timing. The sanitizer runs check parity without timing.

| BS1 width | Each detail pass | BS1 calls | Detail calls | Prospective WU | Saved median / p95 ns, first run |
|---:|---|---:|---:|---:|---:|
| 32 | 4/4/2 | 8 | 6 | 62 | 430.22 / 900.15 |
| 32 | 8/2 | 8 | 4 | 60 | 426.03 / 895.22 |
| 64 | 4/4/2 | 4 | 6 | 58 | 423.05 / 883.71 |
| 64 | 8/2 | 4 | 4 | 56 | 424.03 / 880.53 |
| 128 | 4/4/2 | 2 | 6 | 56 | 423.83 / 877.48 |
| 128 | 8/2 | 2 | 4 | 54 | 423.26 / 881.06 |

Every arm runs 101 shuffled rounds of 1,024 warm calls after 32 warmups per round. On saved inputs, the median paired reduction from 32 with 4/4/2 to 128 with 8/2 was 2.16% and 1.94% across the two ARM64 runs. Pair average elapsed times within each round before taking the median ratio. Even the p95 batch averages were roughly twice the medians. These timings cannot price a dispatch or bound individual service latency.

**Separate accounting test.** Assume all twenty name searches have already been paid after withdrawal and freeze. Retain 22 debits, one validation, 19 owner calls covering 26 results, two ordinary care calls, one guard, publication, yield and fish. That consumes 48 before either native pass or either detail pass. Charge each additional physical call one hypothetical WU. Even one call per phase would require 52, above MC. On DA, lowering both native widths by one in either 56-unit case costs 58. A compulsory cut after the first row of one half costs 57. Use the narrowest width and union of mandatory cuts across unresolved paths. Require independent prices, ordered dispatch and both peers' approval before the first debit. Only the uninterrupted listed shapes were timed.

The existing signed incident remains at **62** and refuses these changes. The Python controls check the physical schedule, both route and treatment decisions, the step-42 cut and independent service limits separately. Neither test runs the complete scheduler, peer recovery or publication. Keep allocation, checkpoint latency, scalar fallback, staging, input conversion, other owners and target contention in the release trial.

### Four habitats per growth vector

Keep all eight BS1 jobs of 32 habitats, both barriers and all 1,024 trophic updates. Only the growth arithmetic changes within each pair. Load the four pre-growth columns before storing any result. The chunk starting at 128 takes the ten prepared orchards in groups of 4/4/2, two ordinary rows and five more groups of four. All other chunks take eight groups of four. Use the existing banks and 56 B of constant limits for the periodic zero-capacity lane. Include code footprint, spills and any new validation in target measurements.

The ordinary path requires the exact [mixed profile](../test_m7_native_fold.py), mass in `[0, 8Q]`, fixed matrix and per-row capacities. For positive rates the inner and outer floors combine to shifts of 17 and 19 bits on the products by 10,922 and 21,845. For the negative rates, subtracting a floor gives `ceil(floor(m/4)/4) = (m+12)>>4` and `ceil(floor(a/2)/16) = (a+30)>>5`. Keep every interaction floor separate. The largest absolute interaction product is `971 × 524,288`. The combined multiplier lies in `[−19,048, 32,768]`, so multiplying by 32,768 fits signed 32 bits. On arm64, non-rounding `SQDMULH(x, u × 32768)` gives `floor(x × u / Q)` without saturation. Other hosts and `--portable` use widened products. Orchard growth retains its separate 64-bit product. Bind these rules to the immutable generation and validate the mass bound before use. A changed rule, due set or layout needs its own proof or funded scalar path.

The [paired arm64 capture](growth.txt) compares the same freeze, eligibility, reads, preparation, fold, transfer and final copy. Each statistic describes 31 averages of 1,024 warm calls. The ranges use three default runs. Every arm matched all Python cuts for its accepted fixtures. The native sweep compared each of 524,289 individual ordinary masses per lane plus 1,024 randomized banks with both separate and aliased output. Joint mass combinations remain sampled.

| Same work in each pair | Scalar median ns, first run | Vector median ns, first run | Median time reduction over three runs |
|---|---:|---:|---:|
| BS1a | 609.619 | 84.757 | 86.1% |
| BS1b | 607.381 | 86.466 | 85.7–85.8% |
| Directory and scalar preparation/fold | 1,453.653 | 398.396 | 72.5–72.6% |
| ORD1 and 4/4/2 | 1,391.073 | 346.720 | 74.8–75.2% |
| Original five scans and 4/4/2 | 1,376.953 | 335.652 | 75.5–75.9% |

Forced widened products on the same host showed large timing variance. Directory replay medians fell 57.4–68.2%, and one ORD1 vector maximum exceeded its control. Recheck on each target under contention, including cold memory, simultaneous owners, synchronization and individual tails. These timings leave the injected **79 WU** unchanged and establish no whole-step or release result.

### Ordinary rows with only producers

On the [saved incident](../test_m7_incident_frontier.py), the 246 ordinary habitats have masses `(k, 0, 0, 0)`. Compare [the guarded replay](sparse.py) with the current four-habitat vector loop. Both pay the same twenty numeric searches, freeze, eligibility checks, eight BS1 jobs of 32 rows, ten detailed preparations and folds, migration and final copy. Keep both growth halves and all 1,024 lane outputs.

Use the exact bounded rates, capacities, matrix, season, masks and immutable source above. While freezing, set one bit per ordinary row whose last three masses are not all zero (`nonEmpty[4]`, 32 B, in [mixed.cpp](mixed.cpp)). Each job tests only its span of that mask: 22 rows after the ten orchards in the job beginning at 128 and 32 in every other job. Any set bit selects the full vector calculation for the span. The orchard path is unchanged.

For an accepted span, the producer’s only nonzero interaction coefficient multiplies zero. Use the existing exact producer growth and clamp. Every other lane has zero opening mass and therefore zero gain under the bounded multiplicative law, even when its interaction with the producer is nonzero. Explicitly store those three zero outputs. This removes 738 general lane calculations on the saved opening. Keep the full input and recipe validation even for empty lanes. Additive terms, changed coefficients, unproved bounds, different layouts or intervening writes require separate evidence or a funded fallback.

```sh
python3 -ISB designs/tools/locked_census/sparse.py
python3 -ISB designs/tools/locked_census/sparse.py --sanitize
python3 -ISB designs/tools/locked_census/sparse.py --portable --sanitize
```

These runs predate the mask. They tested the first row and then combined whole columns, so the table does not describe the present source. [Two warm host runs](sparse.txt) use Darwin 27.0.0 arm64, Apple Clang 17.0.0 and 101 shuffled rounds per input. Each sample averages 1,024 calls after 32 warmups. The table compares the same 4/4/2 preparation and fold in both arms. Changes are median paired ratios within rounds.

| Ordinary input | Existing → guarded median ns, first run | Paired change, first / second |
|---|---:|---:|
| Saved opening | 393.80 → 300.38 | −23.70% / −23.71% |
| Random producer masses only | 400.07 → 306.11 | −23.33% / −23.42% |
| Alternating producer-only and dense jobs | 396.69 → 340.78 | −14.09% / −13.97% |
| Dense | 393.27 → 394.12 | +0.53% / +0.52% |
| One raw unit at the first ordinary row of each job | 394.78 → 397.05 | +0.71% / +0.70% |
| One raw unit at the last ordinary row of each job | 396.00 → 412.60 | +4.27% / +3.98% |

All 960 comparisons per run matched the 332 lookup bytes, prepared, folded and settled banks, ceilings and transfer across six input families, 20 fixtures, two route verdicts and four arms. Saved fixture zero also matched the independent scalar incident at both verdicts. Native tests sweep all 524,289 producer masses and place a single raw unit in each of the other three columns at every position, checking the branch even where the zero-capacity output hides a difference. Both ordinary and forced widened arithmetic passed bounds and undefined-behavior checks. Repeat on actual workloads before selecting this specialization. Keep the existing loop available for dense mixes and budget the late veto. These times exclude activation, validated input conversion, owner calls, dispatch, interruption, peer comparison and live publication. No tariff, appointment or admission changes.
