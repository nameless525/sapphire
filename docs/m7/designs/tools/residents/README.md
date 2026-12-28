# CompactReverseMap v1 private rebuild

This offline Rust experiment compares six implementations of the [D24 resident map](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#resident-map): direct, by ID, heap, radix, adaptive and columnar. Only the adaptive and columnar entry points model a physical reservation. Use the others as controls. All start from the **same validated, fenced owner image** and a trusted count `N`. Each `CitizenHot16` carries a full unsigned ID at offset 12, zero for vacancies. The table has `M = 30,208 / 120,832` packed LE 16/18-bit entries and owner capacity `C = 25,000 / 100,000`. Every result stays private. This fixture uses `R = C`. Smaller run limits require a separate, funded cyclic run check.

See the [four-quarter cursor](candidate/README.md) and the [six-arm comparison](candidate/quad/README.md) for stronger controls, the 18-bit clustered regression and the final order change. Keep the captures separate. The figures below describe the original build.

## Reproduce

From this directory, check the recorded runs offline with Python 3.9 or newer. The [record tests](../test_m7_resident_records.py) verify all four file hashes, compare every deterministic field between runs and independently recompute the timing statistics.

```sh
python3 -B summarize.py
python3 -B summarize.py repeat
python3 -B ../test_m7_resident_records.py
```

For fresh measurements, run in this directory with Rust 1.99.0 already installed. The harness uses the Rust and Python standard libraries. The sample host ran macOS 27.0.1 on arm64, rustc `b940084d7`, LLVM 23.1.1. No target-specific compiler flags, CPU affinity or thermal controls.

```sh
out=$(mktemp -d)
rustc +1.99.0 --edition 2024 -O -Dwarnings resident.rs -o "$out/resident"
"$out/resident" --check
"$out/resident" --bench > "$out/samples.csv"
"$out/resident" --stress > "$out/stress.csv"
python3 -B summarize.py "$out"
```

The summarizer checks the [ordinary](samples.csv) and [pathological](stress.csv) record formats, round order, seeds, routes, counter bounds and timing fields before reporting either dataset. The Rust harness checks all packed bytes and the exact logical probe count against scalar insertion in unsigned ID order. It unpacks the reference bit by bit to audit slots, vacancies, H2, cyclic distances and wrap. For the quadratic stress inputs it constructs the expected run directly from inverse hashes. `--check` includes empty, singleton, 16/17 ties, displacement 4,095/4,096 before and after wrap, simultaneous cursor carries, a misleading scalar prefix, exact logical budgets, one-probe-short denial and each physical reservation short by one unit. The [Python oracle](../test_m7_resident_map.py) covers wire validation and future operations.

## Paths and bounds

- **Direct** inserts in slot order into the packed image. **By ID** first sorts 64-bit ID/slot pairs in an auxiliary `8C` bytes. Both use the same canonical Robin Hood rule, check the logical cap before each probe and count displacements. The benchmark gives the faster scalar baseline credit at each percentile.
- **Heap** sorts slots by (home, unsigned ID) in the final `N` packed buckets. **Radix** produces the same order using the unused prefix of the output. Both pass over sorted homes to find the spill across zero. With `end = 0`, update `end = max(home, end) + 1` and set `c = max(end − M, 0)`. Repeat with initial `end = c` and place each item at `end − 1 − c`, filling every gap with zero. The destination at rank `i` is at most `M − N + i`, since the remaining `N − i − 1` destinations fit after it. A right rotation by `c` via three reversals restores cyclic positions. This permits the private image to overwrite its own input tail.
- **Adaptive** tries direct insertion first, within a `4N` probe budget, when 16 strided samples, their successors and the last row of `rows[0..N]` show consecutive IDs. For any other `N ≥ 256` it marks the homes of the first live rows in the mask. Below 30% load it reads 256 rows and allows 64 repeated homes, because a few repeats are normal there and direct insertion is cheapest. From 30% load it reads `floor(C/32)` rows and allows none. One repeat more selects the cursor algorithm below. Otherwise it inserts directly. The tables below measured the earlier selector. A misleading sample cannot force a quadratic walk. If the consecutive-ID trial uses up its `4N` probes and the actual budget is larger, restart privately with the cursor algorithm. Stop all other scalar work at `T = min(probe budget, 16N)` and restart privately with radix if the budget is larger. Reject when the actual budget itself is used up. The reservation includes discarded work.

### Cursor algorithm

Count rows per home in a `u16[M]` array. More than 16 at any home selects radix. Sweep the counts `a` once starting at backlog `q = 0`. Store each incoming `q`, flag empty homes in bit 15, mark repeated homes in a separate `M`-bit vector, then advance `q = max(0, q + a − 1)`. Fall back to radix if the peak exceeds 4,095. The outgoing backlog of a sweep starting at `b` is `max(c, b + N − M)`, where `c` is the result starting at zero. This follows by expanding the recurrence. Since `N < M`, its unique fixed point is `c`. Start at `c` and repair the prefix until the two sweeps agree. For each nonempty home the original count is `next_q + 1 − q`. Empty markers resolve the ambiguous zero-to-zero case. Apply the same peak gate during repair. Every unit waiting at a boundary corresponds to a displaced step, so `P = N + sum(corrected incoming q)` exactly. Reject if `P` exceeds the negotiated logical cap.

At home `h`, its sorted group belongs at `h + q` onward modulo `M`. Scatter slot codes directly there in arbitrary input order, using the low 12 cursor bits for displacement. Add `4097` modulo `2^16` per placement to advance that offset and count placements in the upper bits. Only the last addition can carry out of either field. Subtracting `4097` modulo `2^16` recovers the preceding cursor, including the exact last displacement and group size minus one. Visit only repeated homes, compare the first pair and insertion-sort any remainder by unsigned ID. The MC contiguous pair can swap via one 32-bit rotation. DA and wrapped pairs preserve every shared bit.

### Radix fallback and physical admission

[radix.rs](radix.rs) stores `H = M/128` coarse counts, then absolute cursors and ends, in the first `4H` bytes. It scatters slot numbers to the packed tail. Each coarse group gets 128 fine counters and temporary entries for up to 1,800 / 7,200 rows. Scatter by exact home and insert each tie in unsigned ID order. A larger group or a tie above 16 uses in-place most-significant-digit partitioning, first by low home then by up to four ID bytes. Insertion leaves have at most 16 rows. Temporary prefix use is at most `4 × (H + max(128 + row limit, 256 + 4 × 512))`, or **10,160 / 33,088 B** inside a minimum gap of 10,416 / 46,872 B. The bounded call stack has at most five partition levels.

The [candidate](resident.rs) reserves each of these maxima before touching the private output. Let `D = M + 4 × 256 × floor(N/17)` bound digit buckets across all recursive splits. There are at most `floor(N/17)` disjoint non-leaf groups per ID level. A split consumes two packed and owner reads plus one write per row, at most four prefix accesses per row and six per digit. A sorted leaf of length `l ≤ 16` costs at most `l − 1 + l(l − 1)/2` accesses per channel. Include the coarse passes, abandoned fine counting before a heavy group, both final scans and rotation. These bounds also cover the cursor route's tie passes.

| Private charge | Conservative units per attempt |
|---|---:|
| Packed bucket reads | `T + 22N + 2M + 3V` |
| Full owner ID reads | `34 + 4C + T + 22N` |
| Packed bucket writes including clears | `T + 15N + 4M + 3V` |
| Cursor or mask accesses | `6M + 6N + 4V + 3M/64 + 2·max(256, ⌊C/32⌋)` |
| Four-byte prefix accesses | `4H + 27N + 3M + 6D` |
| Extra cursor and mask bytes | `2M + M/8` |

`V = C − N` counts vacant rows, which the branchless count and scatter also visit. The selector adds at most `max(256, ⌊C/32⌋)` one-bit tests and sets plus one mask clear. A packed write includes preserving neighboring bits, with a read-modify-write of up to three bytes for DA. Cursor and mask accesses have respective widths two and eight bytes. The physical counts are conservative reservations. The access tally below checks them. `P` is a separate logical compatibility gate. Denied work consumes its reservation and publishes nothing. Count private stack, controls, validated owners and output separately. No operation here uses gameplay credits.

The cursor and mask arrays total **64,192 / 256,768 B**, exceeding the *entire* WS1b capture workspace by 6,848 / 159,488 B. Require a separate off-step lease or prove that one / four contiguous 64 KiB decoder outputs are aligned and fenced after their last reader. Charge the full four / sixteen 16 KiB pages and any additional overlap under [D24 physical admission](../../subsystems/03-living-world/m7-d24-world-scale-living-simulation.md#trial-restore). The columnar entry `fast_soa` reads a 4 B ID per row. Its radix fallbacks need full rows, so its reservation adds a `16C` staging buffer (400,000 / 1,600,000 B). `--bench` times it as `soa_ns`. No capture of it is retained yet. The harness preallocates separate buffers for all methods and verification. It establishes neither that alias nor a target stack bound. No additional live map, serialized field or runtime allocation is proposed.

### Access tally

[count.patch](count.patch) is a test-only build. It counts packed reads and writes, owner reads, cursor or mask accesses and prefix accesses in the scalar, cursor, columnar and radix paths. `--check` then asserts after each call that every count is within the reservation, over the ordinary, dense, half, sparse and pathological cases and the edge cases. A case with 256 paired rows takes the cursor at the lowest load, where vacant rows cost the most. Apply it to a private copy.

```sh
out=$(mktemp -d)
cp resident.rs radix.rs count.patch "$out/"
(cd "$out" && patch -s -F 0 < count.patch)
rustc +1.99.0 --edition 2024 -O -Dwarnings "$out/resident.rs" -o "$out/resident"
"$out/resident" --check
```

The closest case uses 99.4 / 99.9% of the owner reads, 65.7 / 65.3% of the packed reads, 65.3 / 67.9% of the packed writes, 71.2 / 68.4% of the cursor or mask accesses and 12.3 / 12.2% of the prefix accesses. Without its `4V` term the cursor bill is too small and the check stops. The `3V` terms of the packed bills have slack: no case here needs them. The tally does not count the staging writes of the columnar fallback, whose bytes the reservation holds.

## Host measurements

Historical: these runs used the selector and cursor of 12 December. The present selector sends half-full tables to the cursor and keeps sparse ones direct. A new capture is due on an idle host.

Two complete runs, each with two warmups then 32 measurements per case. Run `python3 summarize.py repeat` for the [second sample](repeat/samples.csv) and [stress repeat](repeat/stress.csv). Each round uses the same input for all methods. Alternate direct, adaptive, by-ID, radix, heap with its reverse. Pair seeds vary the ID permutation or shuffle, except sequential IDs. Generate random unique IDs from xorshift32, filter zero and poison and check uniqueness. Ascending reorders the same random IDs by value. Injective assigns distinct homes. Wrapped places two IDs at each of 20 consecutive homes in regularly spaced groups, with the first 40-entry run spanning zero. It has `P = 11N` and 20 wrap crossings. Dense, half and sparse use 95%, 50% and 1/16 of owner capacity with shuffled vacancies.

Each timed ordinary method includes building from preallocated storage under `P ≤ 16N`. Exclude fixture generation, wire validation, allocation, comparison, disk, logging and publication. Check the complete packed image and cost after **every** timed call. A companion execution measures selection, counting, sweep and scatter with tie sorting. Report median and nearest-rank p95 (31st of 32) independently. No outliers removed. The table shows primary **median / p95 in µs** and the percentage reduction versus the lower of the two scalar statistics at that percentile.

| Rows and distribution | Direct | By ID | Adaptive | Reduction |
|---|---:|---:|---:|---:|
| MC full random | 429.7 / 478.9 | 557.8 / 610.0 | 110.2 / 119.3 | 74.4 / 75.1% |
| DA full random | 2,257.5 / 2,358.0 | 2,969.9 / 3,094.1 | 577.2 / 605.1 | 74.4 / 74.3% |
| MC ascending | 393.1 / 410.6 | 366.9 / 397.1 | 93.0 / 104.1 | 74.7 / 73.8% |
| DA ascending | 2,079.8 / 2,152.1 | 2,177.8 / 2,276.5 | 497.0 / 513.5 | 76.1 / 76.1% |
| MC wrapped | 1,282.8 / 2,183.0 | 1,512.2 / 3,621.1 | 128.4 / 581.7 | 90.0 / 73.4% |
| DA wrapped | 5,386.6 / 5,588.2 | 5,911.1 / 6,181.5 | 809.3 / 843.4 | 85.0 / 84.9% |
| MC dense | 531.4 / 786.2 | 704.6 / 1,174.8 | 154.2 / 316.4 | 71.0 / 59.8% |
| DA dense | 1,795.8 / 1,952.5 | 2,457.7 / 2,568.0 | 569.1 / 609.3 | 68.3 / 68.8% |
| MC sequential | 81.2 / 101.8 | 109.9 / 157.0 | 85.2 / 142.9 | −5.0 / −40.3% |
| DA sequential | 374.9 / 428.2 | 501.2 / 530.2 | 405.6 / 461.9 | −8.2 / −7.9% |

**Full random.** In the second run the reductions versus scalar were 74.3 / 74.5% MC and 74.5 / 71.9% DA. Across both runs, adaptive saved at least 70% in **127 of 128 pairs against the faster scalar** (`min(direct_ns, by_id_ns)`) and **1 of 128 against radix**. Radix was the fastest of all four controls in every pair. All methods used the same input and produced identical packed bytes and probe counts. Only adaptive models a physical reservation.

The table compares adaptive with radix using `100 × (1 − adaptive / radix)` at each independently computed percentile. Adaptive was slower in one pair, DA repeat pair 20, taking 2,252,875 ns against 1,427,333 ns for radix (+57.84%).

| Full random | Primary median | Primary p95 | Repeat median | Repeat p95 |
|---|---:|---:|---:|---:|
| MC savings vs radix | 59.64% | 59.92% | 60.06% | 61.31% |
| DA savings vs radix | 58.50% | 65.80% | 60.59% | 53.91% |

Primary median logical probes were 84,501.5 / 341,341. Median direct moves were 45,229 / 184,693.5 and median cursor tie shifts were 5,160 / 20,665.5. The move fields count Robin Hood displacements on the direct route and tie inversions on the cursor route. Neither measures total traffic. Primary median selection, histogram, sweep and placement costs were 0.9, 12.9, 25.5 and 69.5 µs MC or 2.0, 61.2, 101.6 and 407.2 µs DA. Radix alone took 273.0 / 1,391.0 µs median, heap 2,788.5 / 16,958.5 µs.

**Limitations.** Prefer a prequalified direct profile for cheap distributions under its funded probe cap. The adaptive selector uses the same scalar loop there, yet measured regressions remain. Primary injective, half and sparse median changes range from 0.9% saved to 2.7% slower. Sequential DA was 10.9% slower on the repeat. Host timing varied visibly across runs, including MC wrapped p95 of 581.7 then 114.3 µs and DA sequential p95 of 461.9 then 1,281.6 µs. At 95% capacity repeat median savings were only 67.8 / 68.8%. This experiment does not establish regression-free performance, mixed service timing or end-to-end restore. The DA random kernel alone exceeds the 0.168 / 0.317 ms mapped restore estimates on this host. Requalify the actual devices, workloads and overlapping memory before adopting any profile.

**Quadratic controls.** MC uses the final home and H2 zero. DA uses both fingerprints on the final six homes. Enumerate Meso IDs by inverse hash in home then unsigned ID order. At `P = 312,512,500 / 4,999,816,593` the adaptive radix fallback accepted exact bytes in 278.4 / 2,754.4 µs median and 290.2 / 2,826.2 µs p95. At `P−1` it denied after the private build in 277.9 / 2,751.4 µs median and 289.1 / 2,833.7 µs p95. The heap control took 1,813.1 / 11,199.1 µs median. Scalar insertion deliberately stopped at `16C` probes in 579.6 / 2,924.3 µs median. The stop is a denial under a different budget. No quadratic wall-clock speedup is inferred.

## Heap sift trial

For a separate [packed heap comparison](sift.patch), apply the patch only to a private copy. Keep the frozen controls and all limits above. The [Python oracle](../test_m7_resident_bulk.py) exercises both sift orders, the logical search cap, smaller cyclic run caps and the original physical reservation. These native heap arms require validated bindings and `R = C`. Neither supplies the adaptive entry point’s physical admission checks.

Carry one parent’s unsigned ID, home and slot down the heap. Promote the larger child into each hole and write the parent only in its final position. At 16 bits compare the parent at every level. At 18 bits, stop immediately if the parent beats both children. Otherwise promote children to a leaf and repair upward, stopping below the first promoted child because it already won. For `d ≥ 1` child levels inspected, including a final comparison without a move, at most `1 + 2d + (d−1) = 3d` bucket and owner reads apiece and `d + (d−1) + 1 = 2d` writes fit the same reservation. An immediate stop needs at most three reads per channel and no writes. Preserve every neighboring packed bit.

Run from this directory with the toolchain above.

```sh
out=$(mktemp -d)
cp resident.rs radix.rs "$out/"
patch -s -F 0 "$out/resident.rs" < sift.patch
rustc +1.99.0 --edition 2024 -O -Dwarnings "$out/resident.rs" -o "$out/resident"
"$out/resident" --check
"$out/resident" --sift > "$out/sifts.csv"
```

The optional command alternates the two arms for two warmups and 32 measured pairs at each of 18 size/distribution combinations. Check the whole table and exact search count after each call and a one-probe-short denial on the first warmup. Use the same packed output, poisoned before each arm. Apply no time credit to another kernel, a live map, allocation, input qualification, publication or campaign work.

Two local Rust 1.99.0 runs reduced the median full random heap time by 4.9% and 5.4% at 16 bits, 7.6% and 7.9% at 18 bits. Collision reductions were 4.2% and 4.6% at 16 bits, 15.3% and 15.8% at 18 bits. The trial was faster in 567 and 562 of the respective 576 pairs. Some individual pairs regressed. The faster existing cursor and radix candidates retain their own requirements and results. Measure on target before changing a restore profile.
