# Where can we promise a seat?

An offline M7 calculation for [the garden](README.md). One resident can still choose between a visit at bell 0 only and a visit at bell 1 only. With no public seats the worst interval is short **one**. The minimum repair costs **two** seats. A repair must be in place before the choice. One person can force a seat in two different places without ever needing two seats on a visit.

The [Rust library](solver.rs) returns both numbers, a worst interval, a minimum repair and a matching lower bound. It also answers where one more person could receive a fixed ticket. The [Python reader](visit.py) applies the rule to small visits.

## Which promises count?

Number bells from zero. Every option is a closed interval of eligible bells. Each resident may choose **one** option from their own list or pass. Choices are independent. A final request becomes known by the start of its first bell, before seats are assigned. Each request takes one interchangeable place at one eligible bell. Capacities are fixed and public. An earlier grant cannot be moved.

Write `C[t]` for public seats strictly before bell `t`. For each interval `[a,b]` calculate

```
D[a,b] = number of residents with any option contained in [a,b]
w[a,b] = D[a,b] − (C[b+1] − C[a])
```

Count the person once even if several options qualify. A witness for this particular demand is immediate. For each counted resident take the first listed option with start at least `a` and end at most `b`. Let everyone else pass. No scheduling rule can serve this profile if `w[a,b] > 0`.

Conversely, at each bell take ready requests in increasing order of deadline, breaking ties by resident ID. Assume the first missed deadline is `b`. Take the longest suffix `[a,b]` in which every available seat went to a request due by `b`. A zero-seat bell qualifies. If `a > 0`, bell `a−1` had a spare seat or served a later deadline, so no earlier release due by `b` remained pending then. All grants in the suffix and the unserved request were therefore released inside it. This forces `D[a,b]` above capacity. Thus **every profile is served by one causal rule exactly when the maximum w is nonpositive**. The proof uses only requests that have arrived.

The signed peak measures a single interval. It does not count the total number of missed requests in a bad visit. Negative values measure the least spare capacity across intervals.

**Scope.** The producer must justify the dates, independent choices and capacity. Holes in eligibility, seats shared across bells, late revelations, multiple grants per person or correlated options need separate reasoning. Combining incompatible worlds into one menu can fabricate an adverse profile. The tool grants no actual seat and never changes an owner record.

## A minimum repair and a short proof

Allow extra seats in any number at any bell, all at equal cost. Let `F[t]` be the least number needed to satisfy all intervals with right endpoint below `t`.

```
F[0] = 0
F[b+1] = max(F[b], max over 0 ≤ a ≤ b of F[a] + w[a,b])
x[b] = F[b+1] − F[b]
```

Any repair must pay at least `F[a]` before `a` and at least `w[a,b]` inside `[a,b]`. Its cumulative cost is also nondecreasing. These give the lower bounds in the recurrence. Placing the entire increment `x[b]` at bell `b` meets every bound ending there and preserves all earlier ones. Induction gives a single schedule attaining every prefix minimum.

To verify the final cost independently, trace back from the last bell. Skip a bell when `x[b] = 0`. Otherwise take the earliest maximizing start `a`, record `[a,b]` and resume at `a−1`. Each recorded deficit equals `F[b+1] − F[a]`, which may exceed the last increment. These deficits are positive, their intervals disjoint and their sum exactly `F[B]`. Every feasible calendar owes that sum even if the hostile profile differs from interval to interval. Together the schedule and this packing certify the optimum. Equivalently, `F[B]` is the maximum weight of a disjoint interval packing with weights `w`, including the empty packing.

## Sweep once for both maxima

Bucket options by end. When processing end `b`, track the greatest start seen for each resident. A person with latest start `q` contributes one unit to every start `a ≤ q`. An increase from `q` to `l` changes **only** starts `q+1 … l`. Use `q = −1` before the first option. Duplicates and dominated options do nothing.

For each active start `a` keep two scores in a shared range-add maximum tree.

| Score at start a | Root maximum minus C[b+1] |
|---|---|
| `C[a] + D[a,b]` | Worst original deficit ending here |
| `C[a] + F[a] + D[a,b]` | Required prefix cost before comparing with the previous cost |

Open start `b` before processing the options due there. Earlier updates cannot touch this new leaf. All scores are nonnegative and ties go left, so unopened zero leaves to the right never win. Each increment climbs the two boundary paths, adding one to wholly interior siblings. A uniform increment affects both scores and cannot change the winning child. Keep it at that node and include it when rebuilding maxima. No downward propagation or recursion is needed.

For `M` options, `B` bells and `L ≤ M` strict increases, work is **O(M + (B + L) log(B+1))** and storage **O(M + B)**. Deadline buckets take linear time. With more than four resident IDs per option, two stable ten-bit radix passes on event positions compact the IDs that occur. This avoids clearing a large table for empty menus. The backward pass is linear because the recovered intervals are disjoint.

### When a short scan costs less

With many requests at a few dates the tree can spend most of its time updating the same paths. An alternative keeps a histogram of residents by latest start. Move one count on each strict increase. A descending suffix sum then gives the trapped demand for each start at this end. Subtract each bell's capacity during the same scan. Compare the result both alone and with the prefix cost, replacing on ties to keep the earliest start. This takes `B(B+1)/2` scan steps in total.

The library chooses separately for each sweep. Set `h = max(1, ceil(log₂ B))`. Use the histogram if the number of scan steps is at most **both** `6h(B+L)` and 67,108,864. Otherwise use the tree. The first inequality preserves the work bound above. The second also caps the forced histogram control used in the harness.

The factor six is a performance heuristic. A tree update at one level can touch two child records and a parent, nominally 96 bytes together. A suffix step uses one count, capacity and trace entry, nominally 16 bytes together. Actual traffic depends on locality and compiler choices. The pilot timings below motivated testing both paths. The rule guarantees the work bound, without guaranteeing the faster path on every input.

If the decision is the same for `L = 0` and `L = M`, take it immediately. Otherwise count strict increases in deadline order, stopping when the histogram qualifies. Clear and reuse those counters. This charges at most one extra linear pass. Duplicate entries can raise `M` without raising `L`. Reordering tied events may alter work and method choice but leaves every returned field unchanged.

## A fixed ticket and a change of plan

After the reported repair, an extra ticket at `j` removes one seat from every interval containing `j`. It is safe exactly when there is a seat there and no **tight** interval covers it. Tight means that demand equals repaired capacity. At end `b`, if the second root gives `F[b+1]` after subtracting `C[b+1]`, every maximizing start gives a tight interval. Keep the earliest one even when the value merely ties the previous cost. It covers all other tight intervals ending there. Scanning backward with the smallest such start seen so far marks their union. Store the next safe date in each suffix for constant-time `ticket(first,last)` queries.

This answers one **new** ticket with the proposed repairs held fixed. For a resident already in the input, remove their menu first. Use the actual capacity including all approved changes and subtract seats already committed. If this new solve still calls for extra seats, the mask assumes those repairs too. Intersect the safe dates for the remaining residents with every option that must stay open to the applicant. If the applicant has already selected a single option, use only its dates. Two individually safe tickets can compete for the same spare seat. Recompute after each commitment.

### If the repairs can move

The optional `sensitivity` query runs the sweep again on the reversed calendar. Let `G[t]` be the optimum for bells from `t` onward and `P = F[B]`. Consider each edit separately.

* **Add k public seats at j.** Every packing covering `j` loses exactly `k` in weight. The heaviest packing avoiding it has weight `F[j] + G[j+1]`, by splitting around the date. The new minimum is `max(P−k, F[j]+G[j+1])`. The number of useful additions is therefore `P−F[j]−G[j+1]`.
* **Promise one new ticket at j.** Equivalently add one resident with only the singleton option `[j,j]`. Each packing covering `j` gains one. The new minimum is `P+1` if any optimal packing covers `j`, otherwise `P` by integrality. A singleton with no public seat is covered by the same calculation.

To find the union of **all** optimum packings, including zero-weight intervals, take the earliest tight start at each end `b` only when `F[b+1]+G[b+1] = P`. A best prefix, that interval and a best suffix then form an optimum. Conversely, replacing either side of an interval in an optimal packing cannot improve it. Its start must attain the prefix recurrence and its end must pass this equality. The earliest tied start covers all such intervals ending there. One backward scan recovers the union.

**Example.** Public seats are `[1,0,0]`. One resident can choose `[0,1]` or `[1,2]`. The latest repair adds one seat at 2. A new ticket at 0 would then strand the first choice. Move the extra seat to 1 and the ticket at 0 works for both choices, still at cost one. The fixed-ticket mask is `000`. The reoptimized costs are `1 2 2`.

## Interface

Use [solver.rs](solver.rs) as a module or standalone library. `analyze(&capacity, residents, &choices)` gives the report. `sensitivity` takes the same arguments and returns the report plus one `Effect` per bell. Neither operation mutates its inputs.

The [command-line reader](bells.rs) accepts an ASCII batch on stdin with `--cases` or `--effects`. Begin with `m7-bells 1 Q`. For each of the `Q` calendars give a line `B R M`, a line with exactly `B` public capacities and then `M` lines `resident first last`, in any order. Residents are numbered `0 … R−1`. Empty menus, repeated options and zero-capacity bells are valid. Require `0 ≤ first ≤ last < B`. Integers are unsigned decimal, leading zeros allowed. Separate fields with ASCII whitespace, lines by LF or CRLF. A final newline is optional. Reject extra fields or lines.

| Quantity | Limit |
|---|---:|
| Input | 64 MiB |
| Calendars | 1–65,536 |
| Bells | At least one per calendar, at most 262,144 total |
| Residents | 0–1,048,576 total |
| Options | 0–2,097,152 total |
| Capacity of one bell | 0–4,294,967,295 |

The bell, resident and option limits also apply to a single library call. Seat prefixes are below 2⁵⁰, a resident contributes at most one per interval and each option can be counted in at most one member of a disjoint packing. Thus a repair is bounded by `M`, the signed scores fit in 64 bits and the counters and indices in 32. The supported target has at least 32-bit `usize`. The tree has twice the next power of two above or equal to `B` nodes. On a 64-bit host with 32-byte nodes it needs at most 16 MiB, in addition to inputs, buckets, trace, reports and allocator overhead.

One space-separated result line per calendar gives

```
peak first last demand seats minimum x0 … x(B−1) count [a b deficit]… mask
```

* The first five fields describe the original interval with greatest signed deficit, breaking ties by earliest end then earliest start.
* `minimum` is the sum of the next `B` additions. Then `count` triples list the disjoint lower bound chronologically.
* `mask` is a single string of `B` bits, one per bell in order. A 1 marks a safe new ticket on the reported repaired calendar.
* `--effects` appends `B` pairs `useful with_ticket`. The latter is the full minimum including the fixed new ticket if repairs may move.
* Invalid input or a failed solver allocation returns status 2 before any rows are emitted. Treat any nonzero status, including output failure, as unresolved. Discard partial output.

For the example above, input and standard output are

```
m7-bells 1 1
3 1 2
1 0 0
0 0 1
0 1 2
```

```
1 1 2 1 0 1 0 0 1 1 1 2 1 000
```

The extended line ends with `000 0 1 1 2 1 2`.

## Reproduce from the repository root

```sh
out=$(mktemp -d)
src=designs/tools/bells
rustc --edition=2021 -D warnings -O -C overflow-checks=yes "$src/bells.rs" -o "$out/bells"
"$out/bells"
rustc --edition=2021 -D warnings -O -C overflow-checks=yes --test "$src/bells.rs" -o "$out/tests"
"$out/tests" --test-threads=1
printf 'm7-bells 1 1\n3 1 2\n1 0 0\n0 0 1\n0 1 2\n' | "$out/bells" --effects
"$out/bells" --bench
```

[Controls](checks.rs) enumerate every pair of subsets of the six windows on three bells and every 0–2 capacity vector. For these 110,592 inputs they scan menus literally and enumerate all 64 repair vectors with entries 0–3, including the forced-ticket and added-seat cases. Three places at a date suffice even with the ticket. Separately, compare causal service with exhaustive assignments on 21,952 dated profiles and calendars. A seeded differential covers 2,048 larger inputs, duplicates, reversed input order and independent single-date edits. The exhaustive menu and seeded cases compare both forced methods and automatic selection, including both sweep directions. Tests also exercise both sides of the selection threshold, the histogram ceiling, unequal forward and reverse choices, malformed batches, sparse IDs and the maximum dimensions.

[Optional timings](bench.rs) compare the tree, histogram and automatic selection. All three paths bucket unsorted options, allocate fresh storage and recover the same complete report. Compare every field after each timed solve. Exclude workload generation, text I/O, comparisons and destruction of the returned report. Rotate the three methods over a warm batch and nine measured batches. Report minimum, median and maximum batch means in nanoseconds. The fixture prints the number of interval cells scanned and the number of strict increases sent to the tree. Each resident draws eight options, each of length at most `span`. The repeated case copies each draw 32 times. These are offline synthetic workloads.

The two pilot runs compared the forced methods alone. At 64 and 512 bells the histogram took about 0.15 ms against 1.17–1.36 ms for the tree. At 8,192 bells the tree took 1.54–2.16 ms against 22.65–22.76 ms for the histogram. After adding selection, the repeat also includes duplicate-heavy and uneven calendar sizes.

### Two runs with selection enabled

These are medians in **µs per calendar** for run 1 / run 2 on the shared ARM64 macOS host, using rustc 1.99.0 and the optimized build with overflow checks above. All timed reports matched in full. The first five shapes also ran in the pilot. The final two exercise repeated options and a non-power-of-two horizon.

| Workload | Bells | Options | Strict increases | Choice | Histogram | Tree | Automatic |
|---|---:|---:|---:|---|---:|---:|---:|
| Busy | 64 | 65,536 | 55,505 | Histogram | 145.2 / 132.5 | 1,217.4 / 1,219.9 | 147.4 / 126.9 |
| Local | 512 | 32,768 | 32,078 | Histogram | 149.2 / 148.8 | 1,184.7 / 1,176.9 | 151.7 / 154.4 |
| District | 2,048 | 32,768 | 32,583 | Histogram | 1,494.4 / 1,493.6 | 1,576.9 / 1,597.4 | 1,507.8 / 1,502.3 |
| Sparse | 8,192 | 32,768 | 32,730 | Tree | 22,634.2 / 22,654.7 | 2,115.0 / 2,089.3 | 2,080.6 / 2,124.2 |
| Wide | 8,192 | 32,768 | 19,390 | Tree | 22,711.8 / 22,729.8 | 1,507.9 / 1,501.3 | 1,503.5 / 1,485.8 |
| Repeated | 1,024 | 65,536 | 2,019 | Tree | 582.5 / 583.0 | 295.4 / 299.0 | 326.9 / 329.1 |
| Uneven | 3,073 | 32,768 | 32,492 | Tree | 3,261.3 / 3,256.8 | 1,722.2 / 1,708.3 | 1,674.2 / 1,724.4 |

The selector chose the lower-median method on all seven shapes in both runs. At 8,192 bells the histogram scans 33,558,528 intervals. The tree processes at most 32,730 increases on those inputs, plus the bell openings. Automatic selection took 1.49–2.12 ms there.

The cost of deciding is most visible on the repeated case. Only 2,019 of 65,536 options raise a latest start. The selector reads them all before choosing the tree, which adds 10.1–10.7% to the median versus forcing the tree. Every other automatic median was within 4.3% of the faster forced median. Small differences include measurement noise. These results concern the standard report on these inputs, excluding text I/O and the optional reverse sweep.
