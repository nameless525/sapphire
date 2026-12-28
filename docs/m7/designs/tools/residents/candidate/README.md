# Four-quarter resident cursor

Historical captures of 12 December; not reproducible from this tree. The [present source](../resident.rs) has since adopted the four-quarter cursor with unrolled loops, so it is now the "original" arm of a new run. The [patch](cursor.patch) restores the plain four-quarter form as the candidate. The timings below compare the earlier single-queue cursor with the plain form.

This offline candidate reduced median full-random rebuild time by **21.80–24.45% versus the original adaptive path** on the sample host. It saved **68.50–69.03% versus radix**. Neither tier reached 70% median savings against radix. The change is isolated from the [original experiment](../README.md), its records and the D24 wire format. The [grouped comparison](quad/README.md) preserves this version as a control and removes an avoidable full-table rotation from the radix comparison.

## Paired measurements

Each timing is median / nearest-rank p95 in µs. A percentage compares the two independently computed statistics of the same rank. The last column counts individual pairs with candidate time at most 30% of radix time.

| Full random | Original adaptive | Candidate | Radix | Saved vs original | Saved vs radix | ≥70% vs radix |
|---|---:|---:|---:|---:|---:|---:|
| MC [run 1](paired.csv) | 108.2 / 215.2 | 84.0 / 108.2 | 267.7 / 301.0 | 22.36 / 49.73% | 68.63 / 64.05% | 6/36 |
| MC [run 2](repeat.csv) | 107.9 / 128.7 | 84.4 / 94.5 | 272.4 / 281.1 | 21.80 / 26.58% | 69.03 / 66.38% | 5/36 |
| DA run 1 | 552.6 / 566.2 | 417.4 / 426.7 | 1,325.4 / 1,670.4 | 24.45 / 24.65% | 68.50 / 74.46% | 17/36 |
| DA run 2 | 560.2 / 592.4 | 423.5 / 449.2 | 1,345.5 / 1,700.4 | 24.39 / 24.17% | 68.52 / 73.58% | 17/36 |

The candidate beat radix in all 144 full-random pairs and reached 70% in 45. It lost once to the original adaptive path, MC run 1 pair 12, at 108,208 vs 103,875 ns. The two runs repeat seeds.

**Wrap changes the comparison.** In 44 of the 45 full-random pairs reaching 70% savings, at least one entry crossed bucket zero. The [radix control](../radix.rs) calls the shared [scatter routine](../resident.rs#L244-L248) with the spill count c. Only when c is nonzero does it rotate the packed image by reversing the whole table, the first c buckets and the remaining M − c buckets. The cursor places each code directly at its cyclic destination. These extra radix passes help explain the larger savings on DA with wrap and the high DA p95 savings. The timing data cover the whole kernel and do not isolate reversal cost.

| DA full random | Run | Candidate median, µs | Radix median, µs | Saved vs radix | ≥70% vs radix |
|---|---:|---:|---:|---:|---:|
| Zero wrap | 1 | 413.2 | 1,279.7 | 67.71% | 0/19 |
| Zero wrap | 2 | 417.7 | 1,304.6 | 67.98% | 0/19 |
| Nonzero wrap | 1 | 418.3 | 1,645.8 | 74.58% | 17/17 |
| Nonzero wrap | 2 | 424.2 | 1,665.3 | 74.53% | 17/17 |

The other cursor cases also improved over original adaptive. Across runs and tiers median savings were 12.66–18.24% ascending, 19.71–23.12% at 95% capacity and 12.08–14.97% wrapped. Among all 576 cursor pairs two were slower than the original. Direct cases used unchanged logic and show timing variation, including a 10.20% median regression on MC half in run 2 and 14.94% worse DA sequential p95 in run 1. Use the report below for all cases. These host kernel timings cannot qualify a device, a mixed workload or a restore deadline.

## Reproduce offline

From this directory, with Rust 1.99.0 already installed, check the two captured files and run the parity suite. The [report](report.rs) checks case and round order, seeds, live counts, expected routes, probe, wrap, move and prefix bounds, fixture relationships, equality of the first ten fields and positive times. Its second table groups full-random pairs by wrap. Run 1 and run 2 each contain 576 measurements per method.

```sh
out=$(mktemp -d)
rustc +1.99.0 --edition 2024 -O -Dwarnings report.rs -o "$out/report"
"$out/report" paired.csv repeat.csv
sh run.sh --check
```

To collect two new samples, use the same shell and output directory.

```sh
sh run.sh > "$out/a.csv"
sh run.sh > "$out/b.csv"
"$out/report" "$out/a.csv" "$out/b.csv"
```

The [build script](run.sh) copies [resident.rs](../resident.rs) and [radix.rs](../radix.rs) into a fresh temporary directory, applies [cursor.patch](cursor.patch), then includes the unpatched adaptive methods under separate names for the paired control. The parity suite passes on the present source. No target-specific flags, affinity or thermal controls were used on the arm64 macOS 27.0.1 host, rustc b940084d7, LLVM 23.1.1.

The [harness](paired.rs) cycles through all six orders of original adaptive, candidate and radix. It uses six warmups then 36 retained rounds per case, with the original fixtures and seed schedule. The median averages ranks 18 and 19. Rank 35 is p95. No outliers are removed. Each method receives identical rows with preallocated buffers and logical cap 16N. Fixture creation, allocation, reference generation, auditing, comparison and logging are outside timing. Only the two adaptive methods model physical admission.

Every timed call checks the full packed output and probe total against by-ID insertion with a bitwise audit. Both adaptive methods must match on route, probes, moves, wrap counter and prefix cost. The original checks include exact and short budgets, short leases, carry, wrap and quadratic cases. Additional tests cover all four quarter boundaries, a backlog persisting over entire quarters, ties of 16/17, repaired peaks of 4,095/4,096 and randomized live counts and vacancies. The first capture shared 448 fixture rows with the [original records](../samples.csv), covering 28 distinct seeds × eight cases × two tiers. All 448 matched on live count, route, probes, wrap, adaptive moves and prefix.

## Why the result is equivalent

**Four sweeps.** The two supported table sizes are divisible by 256. Process four equal contiguous quarters in lockstep on one thread, keeping each queue independent. In a quarter of length L with T rows, write e for its final backlog when started empty. The update `q ← max(0, q + a − 1)` gives `F(b) = max(e, b + T − L)` for starting backlog b. Induction extends the formula by one home because the constant branch is exactly the next zero-start backlog. Composing the four maps gives `max(c, b + N − M)`, with c obtained by composing once from zero. Since N < M, c is the unique cyclic fixed point for any distribution.

Replay these four summaries from c. Repair each quarter from its actual incoming backlog until it agrees with its zero-start sweep. At the last home recover the original count using that quarter's own e. Equal states have equal continuations. The actual backlogs dominate the local zero-start backlogs pointwise, so a local overflow implies a cyclic overflow. The repair checks every changed peak. The same 4,095 limit, exact corrected sum of backlogs plus N, wrap count and radix fallback therefore apply even when a backlog crosses several boundaries.

**Packed placement.** Each assigned field is disjoint and starts clear. The DA scatter ORs the code into an in-bounds four-byte window, using the original write for the final bucket. Sort two contiguous codes, then insert the third by comparing its unsigned ID to both sorted IDs. Each crossed ID contributes one move. Adjacent 16/18-bit pairs and triples span four to eight bytes. Loading the first and last four bytes and merging them before writing preserves outside bits and makes overlapping stores agree. Wrapped groups use the ordinary cyclic operations, as do insertions after the third.

**Bounds.** The scratch arrays are unchanged at 64,192 / 256,768 bytes for cursors and masks. Four fixed sets of local counters and iterators require separate stack qualification. Counting costs M + 2N cursor accesses, the sweep 2M, correction at most 3M, scatter 2N and the two tie scans at most 2N. Mask reads and writes cost M/32.

**Separate access qualification.** The original charge assumes two-byte MC and up-to-three-byte DA single-bucket operations. The original MC path already writes four bytes for a contiguous pair. This variant also uses potentially unaligned four-byte windows for MC triples, DA pairs and triples, and DA scatter. A device binding must explicitly support and cost these windows, including split accesses across cache lines or pages, before enabling this variant. Keep this variant disabled where only the original operations are qualified. The harness models a qualified host and has no production dispatch.

By byte count each four-byte window needs at least two original bucket credits per channel for both tiers. Charge **three reads and three writes per window** to also cover a window touching parts of three fields. Charge both words in a pair or triple even if identical or overlapping. Require a fresh reservation if this conversion understates measured target costs.

Each group of length l ≤ 16 needs at most six bucket charges per channel for the pair and six more if it has a third member. Later insertions cost at most i+1 per channel for zero-based i = 3 through l−1. Even at l = 16 the total is at most 142 per channel, under 9l across all lengths. Wrapped scalar cases fit this bound too. With scatter at most 3N more, the cursor path still fits the original 15N write and 22N read allowances plus the separately budgeted prefix and clears. ID reads for ties also fit the same bound. All fallback decisions precede scatter. The original private lease, owner fencing, run-limit and publication caveats remain in force.
