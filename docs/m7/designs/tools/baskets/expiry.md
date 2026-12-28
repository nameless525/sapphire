# When does a fifth hook help?

[Try the recall](../../m7-valley-lab.html#hook) in **The fourth hook**. Expand **When does a fifth hook help?** and compare the two boats on mornings 40, 44, 46 and 56.

At the end of harvest 39 the orchard offers another basket. The four-hook shed turns it away. A fifth hook would hold it. But the boat takes older stock first, and on morning 46 basket 39 is seven days old. It expires before it ever carries a crate. Four hooks were enough to fill all 38 second orders.

Now suppose the weaver recalls basket 37 before sailing on morning 40. It is in the middle of the larger rack, between 36 and 38. On morning 44 the crew finally takes 39. On morning 56 the shed with five hooks can still send basket 53. With four hooks the last order goes short.

| Available hooks from opening | Ordinary orders filled | With the recall | Basket 39 |
|---:|---:|---:|---|
| 1 | 30 | 30 | Turned away |
| 2 | 36 | 35 | Turned away |
| 3 | 37 | 36 | Turned away |
| 4 | 38 | 37 | Turned away |
| 5 and above | 38 | 38 | Expires in the first run, used in the second |

This is a fixed-calendar supply question. Take the two opening spares and every morning request and evening offer from the [paid study](README.md). Number a basket by the date it was made. A return from 37 can leave through 43 inclusive. Expire it before service on 44. A special recall takes effect after scheduled expiry and before the boat loads. At capacity one, only the first opening spare fits. With at most 58 offers including opening stock, capacities above 58 cannot differ from 58. The [independent checks](../test_m7_shelf.py) keep a literal FIFO for each size. In the ordinary case the three- and four-hook stores also match both paid trials at every opening, departure and close.

**Boundary of the result.** A fresh common timeline is required if a loss changes prices, product quality, future decisions, delivery time, substitution or the order of service. Sizes are separate alternatives. Nobody can move a promise or a basket from one to another. The study confers no payment, replacement, consent or forecast on an actor. The full [D27 owner](../../subsystems/03-living-world/m7-d27-physicalized-objects-synthesis-trade.md) decides the exact expiry instant under its local clock. Here the input is the resulting total order.

## All capacities, one list of identities

The [sparse exception calculation](capacity.md) can ignore successful ordinary operations only while age and identity cannot affect future counts. A recall breaks that premise. Feed **every** offer, withdrawal and retirement to the following construction instead.

Start with empty stores of capacity k = 0 through K. Each offer has a fresh increasing serial and identical priority in all stores. Each store admits one unit if it fits, takes its oldest unit on demand, and removes a recalled serial if still present. These stores are nested as **ordered subsequences**. Their lengths s(k) have increments `b[j] = s(j) − s(j−1)` equal to zero or one.

- At an offer the free space k − s(k) never decreases. The first store with a vacancy and every larger one accept. Set the first zero bit and call its position a, the item's admission threshold.
- On a demand, clear the first set bit. Two adjacent nonempty queues either serve the same head or the larger queue serves its one extra item. In either case the smaller remaining queue is a subsequence. If one queue is empty, the other has at most one item.
- On a recall, every store holding the item loses it. By nesting these stores form an upper interval. At its lower endpoint the item was exactly the extra item between adjacent queues. Clearing just that endpoint bit preserves both invariants.

Let Q be the actual FIFO at K. Keep **only Q**, with each item's original a. For size k filter Q to offers with a ≤ k. The last s(k) items of this filtered list are exactly that store's contents.

This suffix statement holds initially. An admission appends to the eligible lists and stores. A demand deletes Q's oldest. If that element was in a smaller store it was also its head. If it was outside the suffix, removing it leaves the suffix in order and serving the smaller head just shortens the suffix. Recalling an element anywhere in Q removes it from each suffix that contained it and preserves all other suffixes. These four cases prove the rule by induction.

A small counterexample shows why simply storing an item on each occupied bit fails. Offer 1 and 2, serve, then offer 3. Size one holds [3], size two holds [2,3]. Both admission thresholds of 1 and 3 were one. Serve again. Size one is empty and size two holds [3]. A recall of 3 must now clear **bit two**.

## Any recall without moving the other labels

For a serial i in Q define N(k,i) as the number of items in Q **newer** than i whose admission thresholds are at most k. Then

```text
P(k,i) = s(k) > N(k,i)
first store retaining i = max(aᵢ, least k with P(k,i))
```

P means there is at least one surviving item at or before i. This is an upper interval by nesting. Once k also reaches aᵢ, item i is in the filtered list, and the suffix must include it. Although the signed difference s−N may rise and fall before reaching a positive value, its **sign test** is monotone. Searching an ordinary cumulative count would use the wrong invariant.

The [Python implementation](../valley/baskets/shelf.py) couples two indexes on the same [Fenwick intervals](https://onlinelibrary.wiley.com/doi/10.1002/spe.4380240306). Each interval holds a stock-bit sum and a path-compressed binary tree of the active serials *admitted* there. To seek the first positive prefix, add a block’s stock sum and subtract its newer count. Skip the block exactly when the resulting prefix still fails. Delete the item from the admission index at aᵢ and change the stock index at the computed endpoint. Neither index needs to relabel any other item.

To read the oldest item at one size, select the s(k)-th newest serial in its disjoint prefix blocks. Descend the radix trees together. Count right children before left children, handling skipped levels as a single shared bit. For a full map of next sailings, start at the smallest nonempty store. If its head is i, the next change is at the first capacity satisfying P(k,i−1). Each reported interval covers an actual change of identity. A single demand can have many different passengers or batches.

With W-bit serials, a lookup or change touches O(W log(K+1)) tree positions, and h different next items cost O((h+1) W log(K+1)). Each active serial is in at most `floor(log₂ K)+1` trees. A tree with m leaves has m−1 internal nodes. Empty buckets disappear. These are structural bounds. Python dictionaries add overhead and expected-time access. This is an offline reference. Zero, out-of-order or reused offer serials and future recalls are refused. Recalling a serial already absent has no stock effect.

When all ranks or heads are needed together, [one backwards scan](retention.md) recovers them. The same scan writes an exact checkpoint using K+1 words. Its [admission test](retention.md#the-image-and-its-exact-admission-test) checks whether *any* legal event sequence with arbitrary recalls could have produced it. The [ordered case](retention.md#why-ordered-expiration-still-needs-identity-information) alone can encode every permutation of K ranks even when every size ends full.

## Earliest expiration with no rank searches

When all stocks expire in arrival order, only Q's oldest can be the next retirement. Maintain A[j], the count of active items in Q originally admitted at j. Let H be the largest j where b[j] = 1 but A[j] = 0, or zero if there is no such j. For the oldest item whose admission threshold is a, the first size which still holds it is simply

```text
r = max(a, H).
```

To see why, take the prefix sum D(k) of A−b. It is the number of earlier deletions still separating the eligible list from its surviving suffix, so D(k) ≥ 0 and D(K) = 0. After k reaches a, the oldest survives exactly when D(k) = 0. If all entries agree, r = a. Otherwise the last nonzero entry of A−b must be negative and can only equal −1. This is precisely H. All D(k) from H onward are zero and D(H−1) = 1. When H > a this rules out the oldest at H−1 and therefore at every smaller capacity. When H ≤ a the oldest survives immediately upon admission.

This gives a chronological fast path. Track the first empty, first occupied and last occupied-with-zero-admissions positions in a word hierarchy. Update just the admission and changed positions. The queue holds original thresholds in order. No item’s current effective rank needs to be rewritten, even when one withdrawal changes the head at every capacity. A batch of expirations still costs one removal per live unit.

## Native controls

The three methods answer different questions. For one queue keep the direct implementation. For a large set of capacity alternatives choose by what can happen to the stock.

| Events | Control | State on this 64-bit host | What one service reports |
|---|---|---:|---|
| Chronological expiration, k ≤ 64 | [One word per mask](expiry_word.rs) | 424 B | Lowest size served and pick at 64 |
| Chronological expiration, all k | [64-way summary](expiry.rs) | 8P + 16W + 24I bytes of payload | Lowest size served and pick on the unbounded queue |
| Arbitrary out-of-order recall, k ≤ 4,096 | [Serial and threshold planes](recall.rs) | 96,560 B at K = 4,096 plus a 1,024 B work mask | Lowest size served and requested pick, or all heads before serving |

For the unbounded run P is peak stock, W = ceil(P/64) and I is the sum of successively rounding W up after division by 64, through the first one. Set I = 0 for W ≤ 1. A summary node stores three 64-bit masks. The unbounded queue needs no explicit serial array as its current contents are consecutive. The 64-store can refuse an arrival where the unbounded queue accepts, so it keeps the actual serials. Skip a stale cutoff in O(1) and spend at most six 64-way levels per changed item for 32-bit ordinals. A cutoff can remove a whole queue. The [peak preflight](expiry.rs) and workspace guards precede use. Retry on a larger reservation or restart from empty with the bounded version if all requested sizes fit. Changing the reference queue mid-run would give the wrong identities.

For arbitrary recalls use `W = ceil(K/32)` chronological words of 64 positions each. Leave holes on removal. When 2K positions have been used, pack the surviving ≤ K items in order before appending. Space lasts at least K appends between repacks. Each of up to twelve planes stores one bit of the original admission minus one. Intersect those planes with the newer live positions to update the count when descending through candidate sizes, using the same monotone sign test as the sparse control. A service changes one stock bit and removes one item at K. Smaller stores may select **different items**. Use `item` before serving for specific sizes, or [`memberships`](recall_image.rs) for all next picks.

Rank, item and inverse lookup use O(W(1 + log K)) word operations. An ordinary offer uses O(W + log K), with an occasional O(K(1 + log K)) repack. The fixed state is `48 + 754W` bytes rounded up to eight. The work mask adds `8W` bytes. At 1,024 sizes these are 24,176 and 256 B. There is no heap allocation in the live index. Stack frames, input/output, owner records, tests, timings and allocation overhead are separate throughout.

### Ordered expiry timings

Apple M5, Rust 1.99.0, optimized with overflow checks, microseconds per entire warmed prepared trace. The medians pool five processes with ten rotations each, both orders. All arms score admitted, served and spoiled counts summed across their requested sizes. The direct arms run one physical queue at size 64, eight queues at multiples of eight or all 64. Both threshold arms score 1 through 64. The last computes thresholds even beyond 64. The timer includes reset, work and scoring. Preparation, peak discovery, allocation, I/O and retaining output are separate. The direct arms trust the prepared input. Both threshold arms still validate events.

| Tape | Events | Peak P | Payload B | Direct 1 | Direct 8 | Direct 64 | Bounded | Unbounded |
|---|---:|---:|---:|---:|---:|---:|---:|---:|
| Mixed | 250,000 | 112 | 952 | 746.42 | 1,615.50 | 8,310.85 | 1,323.48 | 1,982.10 |
| Stale cutoff | 250,000 | 1 | 24 | 136.38 | 684.06 | 5,994.15 | 320.42 | 409.19 |
| Advance one at a time | 254,097 | 4,097 | 33,888 | 120.48 | 595.17 | 4,844.96 | 159.10 | 1,503.12 |
| Repeated replacement | 300,002 | 100,000 | 825,632 | 184.79 | 986.31 | 6,973.67 | 698.77 | 2,186.88 |
| Three bands | 699,069 | 262,149 | 2,164,376 | 367.67 | 1,949.31 | 13,151.96 | 327.77 | 4,715.31 |

The [ordered controls](expiry_checks.rs) include 171,369 nine-event histories, a 200,000-event comparison at every size through 94, gaps at the 64-store, a 100,000-item repeated label, top-level mask boundaries, short buffers and exhausted ordinals. [The timing source](expiry_bench.rs) fixes the five tapes.

### Arbitrary recall timings

On the same M5 with checked arithmetic, each [prepared trace](recall_bench.rs) has 32,768 events. Each cell is the median ns per original event in five processes of eight rotated rounds. Time includes updates, identity probes, score accumulation and compaction. Allocation, preparation, formatting, I/O and final comparisons are separate.

For a **single size**, both arms accumulate changes and all picks at K. For **all sizes**, both accumulate the total number of changed stores plus the picked serial at one independently requested capacity per service. The direct control repeats the optimized physical deque at each size, reusing its storage and using binary search for a named recall. The index accumulates K+1−r changes per finite threshold r in one pass. Requesting K separate serials per service would be a different workload.

| K | Tape | Direct K | Index K | Direct all | Index all | Ratio for all sizes |
|---:|---|---:|---:|---:|---:|---:|
| 64 | Mixed | 10.160 | 19.860 | 463.926 | 23.582 | 19.67× |
| 64 | Shuffle | 12.621 | 15.075 | 507.334 | 15.248 | 33.27× |
| 64 | Turnover | 1.275 | 5.049 | 81.315 | 12.272 | 6.63× |
| 64 | Drain | 6.272 | 13.153 | 219.835 | 15.747 | 13.96× |
| 256 | Mixed | 11.710 | 28.823 | 1,809.272 | 33.991 | 53.23× |
| 256 | Shuffle | 15.301 | 20.350 | 2,359.462 | 20.343 | 115.98× |
| 256 | Turnover | 1.275 | 6.010 | 319.029 | 15.584 | 20.47× |
| 256 | Drain | 7.417 | 18.254 | 962.542 | 22.245 | 43.27× |
| 1,024 | Mixed | 15.013 | 45.741 | 7,492.260 | 56.545 | 132.50× |
| 1,024 | Shuffle | 21.908 | 23.554 | 11,914.502 | 23.619 | 504.44× |
| 1,024 | Turnover | 1.267 | 10.696 | 1,261.382 | 18.387 | 68.60× |
| 1,024 | Drain | 9.517 | 36.829 | 4,573.201 | 42.466 | 107.69× |

All tapes begin with a fill. Mixed follows with 50% offers, 23% services, 2% gap recalls and 25% attempts to recall a live item. Shuffle alternates recalls and replacements. Turnover alternates services and replacements. Drain repeats a fill, K service and replacement pairs, and a random drain. The single physical queue won all 480 single-size pairs. The index won all 480 all-size pairs. A compaction or many expirations on one date can still be expensive. These throughput ratios are relative to independent replays, with no guarantee for one event.

### Capturing a whole image

A more direct comparison asks the **same index** for every rank, then writes exactly the same K+1 words. Give the point approach a free, precomputed list of live serials. Both approaches clear and write the output. Loading includes validating and rebuilding the query state. Receipts use five processes, one warmup then six rotated batched rounds per case. Times are medians of 30 batch means in µs, with preparation and post-timer comparison excluded.

| Capacity | History | Live | Point queries | Backward scan | Load |
|---:|---|---:|---:|---:|---:|
| 64 | Turnover | 64 | 1.257 | 0.255 | 0.317 |
| 1,024 | Turnover | 1,024 | 106.271 | 3.688 | 5.895 |
| 4,096 | Just filled | 4,096 | 22.417 | 3.688 | 26.359 |
| 4,096 | Turnover | 4,096 | 1,265.188 | 13.162 | 26.531 |
| 4,096 | Every other item recalled after turnover | 2,048 | 641.479 | 9.236 | 17.958 |
| 4,096 | Four survivors from a fresh fill | 4 | 0.356 | 0.365 | 10.042 |

Turnover means K services each followed immediately by an offer after the initial fill. Every positive size now has a different next pick. At four survivors copying the image dominates. The point approach wins 18 of 30 paired batches in that sparse row. These are local control results, with no device target or release credit.

## Reproduce

```sh
python3 -ISB designs/tools/m7_valley.py recall
python3 -ISB designs/tools/test_m7_shelf.py --deep
work=$(mktemp -d)
for name in expiry recall
do
    src="designs/tools/baskets/$name.rs"
    rustc --edition=2021 -O -D warnings -C overflow-checks=yes "$src" -o "$work/$name"
    "$work/$name" --check
    for run in 1 2 3 4 5
    do
        "$work/$name" --bench > "$work/$name-$run.txt"
    done
done
for run in 1 2 3 4 5
do
    "$work/recall" --bench-image > "$work/image-$run.txt"
done
```

The larger run checks all 78,125 seven-command words after one initial offer, mixed traces with high serial bits and irregular recalls, and both fixed calendars across all 59 sizes. The study borrows the idea of evaluating nested sizes together from [multilevel memory evaluation](https://research.ibm.com/publications/evaluation-of-multilevel-memories). FIFO cache replacement can break inclusion. This proof relies on **refusing** a full-store arrival and on common withdrawal requests.
