# Which order can one extra place save?

[A harvest in the Valley](README.md) is a useful test because counting deliveries hides most of what changes. The carpenter fits one more hook. On 18 different mornings the boat carries the same quantity as before but takes a different basket. Only the nineteenth changed withdrawal feeds an additional guest. Identical stock on the last night hides the extra meal.

[Trace the handoffs](../../m7-valley-lab.html#hook) by opening **Trace the extra basket**. To read the same payments and handoffs independently of the browser, run these checks from the kit root.

```sh
python3 -ISB designs/tools/m7_valley.py stock
python3 -ISB designs/tools/test_m7_baskets.py --deep
```

## Three questions, three costs

| Question | Input | Calculation |
|---|---|---|
| Which orders become possible at each larger capacity? | The misses and spills from one run | A stack of boundary positions, independent of the maximum capacity under consideration |
| When would a purchase first help? | The same ordered misses and spills | One interval per spill and possibly one final interval |
| Which basket actually moves, and who gets paid? | Two confirmed, independently settled histories | One displaced item between dates, plus the inputs and the reported changes |

Use these results only while external work is fixed. Each incoming item must be interchangeable for service, with no loss from age or delay. Orders consume one item and expire immediately if it is absent. Resolve simultaneous events in owner order. The morning boat cannot use the evening return. A new purchase can change agreement terms, the harvest, consent or the next order in a real economy. Stop at that first difference and replay the owners. A storage estimate alone cannot authorize an order, a job or a debited account.

## 1. Only feed the exceptions

Run the original owner once at capacity B. Compare an installation of k extra places starting with the **same contents**. Let s be baseline stock and d the extra stock in the larger store. The invariant is `0 ≤ d ≤ k`.

* An ordinary deposit succeeds in both worlds because `s < B` implies `s+d < B+k`. An ordinary withdrawal succeeds in both worlds because `s > 0` implies `s+d > 0`. Either way d stays put.
* At a full-store spill, `s = B`. The larger store can accept exactly when `d < k`, increasing d by one.
* At a missed withdrawal, `s = 0`. The larger store can serve exactly when `d > 0`, decreasing d by one.

Thus the extra stock itself is an initially empty store of capacity k on the **sparse** stream of baseline spills (+) and misses (−). The retained outputs can include all scheduled dates. The calculation needs only the exceptions in their original order. It also applies when missed demands leave immediately and unused service tokens last indefinitely. For [perishable stock and individual recalls](expiry.md), feed every operation instead. It does not apply to a replacement cache, a wallet with credit, a rescheduled job or stock with a changing lifetime.

## 2. All larger capacities in one pass

Imagine a row of bits, one per added place, initially all zero. On + fill the first zero. On − clear the first one if any. This is the seat rule of [Mucciconi, Sasada, Sasamoto and Suda’s box-ball carrier, section 2.1](https://www.cambridge.org/core/journals/forum-of-mathematics-sigma/article/relationships-between-two-linearizations-of-the-boxball-system-kerovkirillovreshetikhin-bijection-and-slot-configuration/24D773C52EF01F6C1A4954BA9EA23CE4). Here it runs on exceptions from a confirmed baseline.

Count the ones in the first k positions. If an event cannot find a suitable bit in that prefix, its capacity-k store is full or empty exactly when it should be. Otherwise the first suitable bit is inside the prefix and the count changes by one. Induction proves that the prefix count is d for every k. Consequently the changed position j is the **least** extension that accepts this event. Every extension of at least j also accepts it. If no occupied position exists, no amount of new storage cures this shortage. A histogram of j over misses followed by a prefix sum gives the service curve. There is no need to materialize that curve to answer a question about one order.

The first three exceptions in the early purchase are easy to inspect.

| Harvest | Baseline | Extra bits after this date, low end first | Least additional capacity |
|---:|---|---|---:|
| 24 | Spill | `100…` | 1 |
| 39 | Spill | `110…` | 2 |
| 56 | Miss | `010…` | 1 |

The bits describe differences in counts. **Bit 1 does not identify basket 24.** A wider mathematical rack can require longer than six dates of usable life. The paid experiment only admits the actual three- and four-hook histories and verifies every use date.

### A bounded stack

Store just the positive indices i where bit i differs from bit i+1, in descending order. The tail is all zero, so parity of the stack length gives the first bit. For a single event, if bit 1 already has the desired value, pop the smallest boundary b and set `j = b+1`. With no boundary that case is an unserved miss. Otherwise j is 1. Toggle boundary j by popping it if present at the top and pushing it otherwise. This is constant work. In particular a million consecutive spills keep just one boundary.

Let Φ be the sum of the stored indices. At j = 1 the sum changes by ±1. At j > 1 the old boundary j−1 disappears and j is added or removed. The increase is at most one. After N input exceptions, depth m satisfies

```text
m(m+1)/2 ≤ Φ ≤ N
m ≤ floor((sqrt(8N+1) − 1) / 2)
```

This bound is attained by m spills, then m−1 misses, m−2 spills, and so on down to a single event. The remaining boundaries are m, m−1, …, 1. At N = 1,000,000 the maximum depth is 1,413. The positions alone use 5,652 bytes at four bytes per position. Inputs, the stack cursor, counters, output ranges and any optional histogram are additional. A one-bit-per-position representation for the same horizon needs 125,000 bytes. Both are exact.

### Very large runs

[The reference implementation](../valley/baskets/capacity.py) consumes a run of equal events without expanding units. Skip a prefix already equal to the desired value. Flip as much as possible of the opposite run. Report each contiguous stretch of changed positions as one increasing range. Repeat until the count is gone or only empty seats remain on a miss. Pop each boundary passed and push at most one new boundary. That is linear total work in the number of input runs plus output spans, even for a quantity near 2⁶⁴. An unmatched suffix has no finite threshold. It is explicit in Python and can be recovered from the original length and the sum of the finite spans.

For a nonempty run let c be the number of boundaries popped, a the number appended, and d equal one if the first bit initially differs from the desired value. Let s count **finite** output ranges. Each emitted interval uses one left and one right endpoint. The leftmost can start at 1 without a stored boundary, accounting for d. All others either consume a boundary or end at the single new one. Hence `2s = c + a + d`. Over R positive-length runs starting empty, this gives at most `floor((3R−1)/2)` finite spans. Indeed `2Σs = 2Σa + Σd − final_depth` and if every run appends, final depth is at least one. For 1,413 alternating runs of decreasing lengths followed by 1,009 misses the bound is attained. Exactly 2,120 finite ranges cover a million events except for a final 302 misses that no larger store can serve.


## 3. When and which

For one place, a new hook has no effect until the first baseline spill on or after installation. From then until the next miss the extra place stays occupied. Another overflow cannot use it. The next miss consumes the surplus and restores identical inventory. If a date has both a miss and a spill, first spend the old extra item, then consider the new one. The earliest saved order therefore lies **strictly after** the first saved return. Group installation dates before the same spill and attach the next miss to the entire group. Continue after each spill. The grouped calculation is linear in the exceptions plus the number of intervals.

Use a separate, identity-preserving check for one new slot. During each unequal interval the larger FIFO equals the smaller FIFO plus one item in arrival order. A common withdrawal removes the same head unless the extra item comes first. In that case the larger queue takes the extra item and the smaller queue's old head becomes the next extra item. With an empty smaller queue the larger queue spends the extra item and the two queues coincide again. This is an induction on the two queues. Neither the count bits nor the morning inventories by themselves explain where the last item came from.

For another way to audit the result, regard a second order and the spare used to fill it as a matched pair. Remove the common pairs. The remainder consists of [alternating paths and cycles](https://web.cs.dal.ca/~nzeh/Teaching/4113/book/matching/bipartite_maximum_matching/augmenting_paths.html). On a cycle both queues would pair exactly the same subset of items and orders, each in arrival order. There is only one such pairing, and its common pairs have already been removed. Hence here the remainder consists solely of paths. No proper nonempty subset of one path can be exchanged between the two ledgers while keeping both ledgers one-to-one. At the first interior vertex where only one incident edge is exchanged, two edges would land in one ledger. This gives a minimal unit for comparing the two matchings. It does not make a partial history legal under the game rules.

| Hook fitted in the morning | First spare kept | Changes before the saved order | First extra crate |
|---|---:|---:|---|
| 1–24 | 24 | 18 substitutions | 56, using 53 |
| 25–39 | 39 | 8 substitutions | 56, using 53 |
| 40–56 | None | 0 | None before the cut |

These timing intervals are conditional on unchanged receipts and timely installation. The live policies in the paid fixture install at 1 and 25 only. The latter acts on a spill already observed. Access to all 56 dates is a Studio privilege. Never give the crew a future date readout.

The [identity walk](../valley/baskets/capacity.py) compares openings, withdrawals, closing carriers, head age, shipping, actual work, household transfers, the carpenter's two coins, contract, reserve obligations and habitat output to the independently settled alternative. A different sale, amount, lesson, appointment, crop or withdrawal invalidates the explanation. Before a carrier expires or any future action begins to depend on its identity, require a full replay. The [deep suite](../test_m7_baskets.py) checks all commission mornings, all 65,535 sign histories through length 15 against an independent bit vector, all 16,384 words of length 14 against explicit stores at three starting states, the tight million-event case and the full unsigned run-length limit.

## When the stack pays for itself

Use one direct counter for one proposed capacity. For individual events with a hard limit of 64 added places, one machine word is a strong control. The stack is useful when the largest useful capacity is unknown, or when a few large operations change many thresholds at once. Grouping is optional. A run can still inspect the entire current stack, so budget a single burst separately from the linear total.

The [Rust control](capacity.rs) uses caller-supplied storage. The unit path needs 5,652 B of `u32` boundaries for one million changes. On the same workload the grouped `u64` path reserves 11,304 B for boundaries and 16,968 B for 707 reusable 24-byte spans. This 28,272 B excludes slice descriptors, frame, input and retained output. A short span array or position overflow must leave both state and destination intact. The [test module](capacity_checks.rs) drives the output one slot short, checks both integer limits and compares every prefix of every length-15 history against explicit stores.

Measured time in **microseconds per million original changes** on one Apple M5, with Rust 1.99.0. Each cell is the median of 80 measurements in five processes. The last column computes all capacity thresholds, clipping only the final score. The middle two columns stop at 64.

| Prepared input | Direct at 64 | Direct 1–64 | One word | Stack |
|---|---:|---:|---:|---:|
| Mixed, individual | 1,396 | 6,072 | 1,046 | 3,183 |
| Alternating, individual | 1,397 | 5,475 | 993 | 644 |
| Staircase, individual | 1,396 | 5,549 | 323 | 2,801 |
| Mixed, 499,119 runs | 629 | 2,742 | 2,384 | 2,883 |
| Staircase, 1,414 runs | 1.785 | 7.762 | 46.800 | 5.293 |

The [benchmark](capacity_bench.rs) rotates all eight arms in both directions after warmup. It scores accepted spills and withdrawals over the requested capacities. Preparation, run discovery, retention, later stock queries and I/O are outside the timer. Divide the `batch_*_ns` columns by `batch_reps` to recover nanoseconds per grouped replay. The harness separately reserves 5 MB on the host stack for prepared inputs.

```sh
d=$(mktemp -d)
rustc --edition=2021 -O -C overflow-checks=yes -D warnings designs/tools/baskets/capacity.rs -o "$d/capacity"
"$d/capacity" --check
for run in 1 2 3 4 5
do
    "$d/capacity" --bench > "$d/$run.txt" || exit 1
done
```
