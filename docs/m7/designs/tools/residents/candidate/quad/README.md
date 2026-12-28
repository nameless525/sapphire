# Resident rebuild under grouped placement and packed tie edits

Historical captures of 12 December; not reproducible from this tree. The patches apply to the [present source](../../resident.rs) and its checks pass, but it uses a newer selector. A new capture needs new work digests in [report.py](report.py).

Use this [D24](../../../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#resident-map) result to size a **private cold rebuild**. The four cursor arms share a selector and physical reservation. The two radix arms are timing controls. All six start with identical validated 16-byte owner rows. Decoding, validation, publication, rollback and recovery of other systems are outside the timer. Keep the packed format, probe accounting and on-device admission tests unchanged.

## What the comparison shows

On Apple M5, serving full random owners, the final cursor (`parity`) saved **6.40–9.51%** at the median against the [previous four-quarter cursor](../README.md) (`split`). Against the faster radix control (`compact`) it saved **70.39–71.22%**. The latter comparison measures the benefit over radix as a whole. Adding the two percentages would count work twice.

| Full random | Split µs | Parity µs | Compact µs | Saved vs split | Saved vs compact | Pairs ≥70% vs compact |
|---|---:|---:|---:|---:|---:|---:|
| 25k [first](first.csv.gz) | 83.96 / 89.67 | 76.00 / 81.38 | 263.77 / 274.29 | 9.48 / 9.25% | 71.19 / 70.33% | 594/720 |
| 25k [second](second.csv.gz) | 84.12 / 92.42 | 76.12 / 83.33 | 264.54 / 283.04 | 9.51 / 9.83% | 71.22 / 70.56% | 572/720 |
| 100k first | 428.23 / 449.42 | 400.81 / 422.33 | 1,353.44 / 1,400.25 | 6.40 / 6.03% | 70.39 / 69.84% | 558/720 |
| 100k second | 432.44 / 459.92 | 403.94 / 428.71 | 1,366.52 / 1,427.29 | 6.59 / 6.79% | 70.44 / 69.96% | 515/720 |

Each cell reports **median / nearest-rank p95**. Savings compare the separately computed statistics, using unrounded ns. Every random pair beat both radix kernels. **2,239/2,880** reached 70% against compact, **2,039/2,880** against the faster radix arm selected per pair after the fact. Parity lost to split in **56/2,880**. The 100k p95 consistently fell short of 70% against compact. Across both sizes and runs the random median gain against compact stayed above 70% when stratified by zero and nonzero spill, unlike the [prior result](../README.md#paired-measurements).

**The clustered case changed the design.** With 100k shuffled owners arriving in groups of twenty adjacent two-way ties, the natural-order disjoint-word path took 719.25 / 728.21 µs at the two medians. That was 13.02 / 13.66% slower than split. Grouping alone cost 4.80 / 4.98% versus split. Disjoint pieces added 7.84 / 8.27% versus the grouped control. Processing even homes before odd homes reduced those medians to 424.12 / 429.58 µs, 33.36 / 32.95% below split. It beat split in all 1,440 of these pairs. It still saved only 67.60 / 67.64% against compact. Nearby fields can share bytes. Visit order can separate these dependencies, but the experiment does not isolate hardware stalls.

**Adverse controls.** Against natural order (`words`) the parity build lost 2.02 / 0.08% on 100k ascending medians. 25k uses the same logical order in both builds, so differences there cannot be attributed to reordering. On 25k random data, words saved 69.02 / 69.09% versus compact. Crossing 70% on that tier depends on the measured build. Half-full, sparse, injective and sequential cases selected the unchanged direct code. The largest median loss there against split was 1.32%, at 100k capacity half full. Retain qualified direct profiles. Neither order is uniformly fastest. Do not add a distribution predictor based on these eight cases.

## Algorithms and safety conditions

- **Split** uses the [four-lane prefix proof](../README.md). **Quad** [visits four owners at a time](group.patch) while counting and scattering. Vacancies stay in place. Both admitted owner capacities divide by four. Reject a partial group before placement.
- **Words** [edits adjacent packed fields](words.patch) using a four-byte piece and zero, two or four extra bytes. Preserve all neighboring bits. At the exact 18-bit tail use the original two overlapping windows instead of accessing a byte past the extent. Cyclic ties still use scalar wrap handling. **Parity** [maps each 18-bit home offset](parity.patch) `i` in a 64-home mask to `(i >> 1) | ((i & 1) << 5)`. Invert before reading the cursor. Only the first two members of distinct ties change visit order. Fields are disjoint, each edit preserves outside bits, and later members are inserted in the original order. Never parallelize these overlapping read-modify-writes. The shared byte invalidates an assumption of disjoint stores.
- **Radix** uses the [original sorter](../../radix.rs) and [rotation](../../resident.rs#L244-L248) on spill. **Compact** keeps that order but [settles wrapped rows directly](compare.rs). Set `base=M−N`, where the sorted inputs start. If `0<c≤base`, the final `c` rows land at `[0,c)` without touching live inputs. Consume remaining sources in order. At the first gap that would overwrite an unread source, move just the unread suffix right by `c` in reverse order. For source index `i` the destination cannot exceed `i+c` because every later unwrapped source needs a distinct later bucket. The source cursor is safe after that single shift. Keep the original scatter for zero spill or `c>base`. The extra copy costs at most `N−c−1` packed reads and writes per channel on a positive spill, inside the former rotation allowance. Compact reduced the original radix medians by 3.36–3.38% at 25k and 19.22–19.88% at 100k on random data.
- **Admission** follows the [private reservation bounds](../../README.md#radix-fallback-and-physical-admission) and [per-window charges](../README.md). Charge each two- or four-byte piece up to three bucket accesses per channel, both pieces even when they overlap. Pay separately for stack, unaligned loads, stores, split lines/pages, fixed selector work and rejected attempts. Cursor scratch remains 64,192 / 256,768 B in addition to the unpublished 60,416 / 271,872 B destination. The timing-only radix arms omit the cursor and its lease check. A production fallback must reserve before use. Keep `R=C` unless a separately funded run check exists. No production switch is installed.

## Reproduce

From this directory use Python 3.9+, POSIX `patch`, and an installed Rust 1.99.0. The first command is offline and needs only Python. The [runner](run.py) applies the cumulative patches to a temporary copy. With no arguments it uses debug assertions and checked arithmetic. The captures use `rustc +1.99.0 --edition 2024 -O -Dwarnings` on macOS 27.0.1 arm64, no target overrides, affinity or thermal lock. Each run checks full capacity, fallback, short reservations, random sparsity and 48 settlement boundaries. The [offline tests](../../../test_m7_resident_settle.py) check hashes and adverse pairs as well as all 8,787 non-full sorted home histograms for table sizes 2–8 at both widths.

```sh
python3 -ISB report.py
python3 -ISB run.py
out=$(mktemp -d)
python3 -ISB run.py --capture 1 > "$out/first.csv"
python3 -ISB run.py --capture 2 > "$out/second.csv"
python3 -ISB report.py "$out/first.csv" "$out/second.csv"
```

The [harness](compare.rs) cycles through all 720 orders twice per case and tier, discarding the first cycle. Order index `(37·round+7) mod 720` is a permutation. Seeds come from two disjoint schedules. Each retained case compares all six arms on the same fixture. No outliers were dropped. Fixture creation, reference construction, byte equality, probe checks and logging are outside the timer. All final images must equal sorted-ID insertion and the independent bit audit. Compare moves, prefix, route and wrap across the cursor variants. Median averages ranks 360 and 361, p95 uses rank 684. Reproducing an input does not guarantee identical timings.
