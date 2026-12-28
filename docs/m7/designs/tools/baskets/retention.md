# One word per capacity

[The fifth hook](expiry.md) asks which shed can always send a basket on time. Here the question is harder. Freeze the calendar mid-season, name the exact basket every shed would send **next**, and preserve every possible continuation including a recall by name.

For an upper size K of 4,096 the [standalone Rust control](recall.rs) answers all those identity questions from **32,768 bytes of contents and an 8-byte watermark**. It can reject an impossible snapshot without reading the event tape. Even an ideal fixed-length encoding would save only twelve bits under the stated interface.

This is a developer comparison of alternatives. A possible history need not be the player's history. Replaying the actual source and checking its bindings remain mandatory for an authoritative action. The image is a logical array of words, with no version, checksum, clock, owner, future events or durability metadata.

## All next picks in one pass

Start empty and compare **every** FIFO size 0 through K. An offer has a fresh, positive, strictly increasing serial and is refused at every full store. A common service request removes the oldest item where one exists. A recall removes one named serial wherever still held. Sizes see the same requests even if a smaller store lost a sale. No replacement of a full store's oldest item, local rerouting or feedback into the input tape is allowed.

Use the [nesting and suffix rules](expiry.md#all-capacities-one-list-of-identities). In the largest queue each live item has an immutable admission threshold `a` and a current **rank** `r`, the least capacity still holding it. An item is present from `r` through K. Current ranks are distinct and are exactly the set bits of the stock difference vector. They may change after a service even if the corresponding serial survives.

Walk the largest queue from newest to oldest, starting with a copy of the stock bits. For the current item i, let H be the least bit still set.

```text
r = max(a[i], H)
clear bit r
if r == H:
    emit i as the next pick for sizes r through (next least bit or K+1) − 1
emit i as present for all sizes r through K
```

**Why this works.** All ranks of strictly newer items have been removed. H is therefore the smallest capacity holding i or anything older. Below H, i is absent. Below its own admission, i is also absent. At the larger of the two bounds it is eligible and some item this old or older survives. The stored items are a suffix of eligible offers in the largest queue, so the suffix contains i. This proves the rank. If r exceeds H an older item always goes first. Otherwise i goes first until the next smallest rank still belonging to an older item. There are no overlaps or gaps from the first nonempty size to K.

[`memberships`](recall_image.rs) needs one forward-only word cursor for H and visits live IDs by reverse bit scan. With the default `W = ceil(K / 32)` chronological words and n live items it takes O(W + n) word operations, 8W bytes of temporary storage and one callback per live serial. It does not need K binary searches. The [sparse Python control](../valley/baskets/shelf.py) can be preferable for a huge K with very few changes of head.

The output can genuinely need K different names. Fill the largest store. Repeat a withdrawal and an offer K times. Every surviving admission is one, yet size k holds the k newest offers. Each positive size picks a different serial.

## The image and its exact admission test

Store the last offered serial in word 0, including offers rejected everywhere. Write each live serial at its current rank and zero everywhere else. The largest queue is just the nonzero entries in increasing serial order. The k-store is the same ordering restricted to words 1 through k. These queues and the last serial determine every subsequent transition and validity check.

To resume, rebuild with each current rank as a fresh admission threshold. Every eligible list is now exactly its stored suffix. The same update rules apply from here on. Neither original admissions nor previously consumed identities are needed. [`image` and `from_image`](recall_image.rs) use this equivalence. The latter builds a private result, reuses the future gate array for the serial ordering and sorts in place. Loading takes O(K + n log(n+1)) time. The live query index, sort stack and external image are separate costs.

**Structural checks alone are insufficient.** Consider `[4, 3, 0, 0, 4]`, with last serial 4. Each ID is at least its own rank. To put 4 at rank four, all three earlier offers must have extended the largest occupied prefix. But offer 3 ended at rank one. It could not have extended it.

After checking length, the last offered serial, and uniqueness of all nonzero entries, sort survivors by increasing ID. Run this test using only one small counter.

```text
lost = 0
for each (id, rank) in that order:
    need = rank + lost
    if id < need: reject
    if id > need: lost += 1
accept
```

The addition is at most 2K regardless of the serial width. Rejection leaves the previous state untouched. The test is **necessary and sufficient for some legal history with arbitrary recalls**, even when the serial space has gaps.

### Proof by constructing the missing history

Let H bound the largest rank *ever reached* through the last processed surviving serial z. Initially both are zero. An offer can extend the historical maximum by at most one. Between z and the next survivor with ID t there are at most `t − z − 1` other offers. Thus immediately before t the bound is `D = min(K, H + t − z − 1)`.

At the moment of t, every store at or above the historical maximum has accepted the same past offers and has identical contents. From then on, younger arrivals cannot change the earlier portion of any of those queues. A recall or service acts identically on their common older portion. Therefore the final rank r of t cannot exceed the maximum reached by its own date. Also its rank cannot fall below its original admission because no smaller store can later acquire it. If t extends the historical maximum, that extension cannot be past r. Necessarily

```text
r ≤ D + 1
new H = max(D, r)
```

These bounds can be attained simultaneously. Maintain a fully occupied prefix through H, with already chosen survivors at their required ranks and disposable items in other positions. Use enough intervening IDs to fill up to D. When r ≤ D, it has not been claimed by another survivor. Recall that placeholder and immediately replace it with t. When r = D+1, offer t directly. Either way the prefix now extends through the new H. No service is needed. At the end, if the prescribed last serial exceeds the last survivor, offer it and recall it if admitted. Clear all remaining placeholders by name. The empty case also works, with no offers when the watermark is zero.

The counter version maintains `H = min(K, z − lost)`. A strict excess `t > r + lost` means a replacement instead of an extension. Equality extends the prefix by one. Saturation at K cannot affect acceptance because all ranks are bounded by K. This gives the code above without adding large IDs.

## Exact bit cost

Fix K in 1 through 4,096. Allow the full set of positive 64-bit IDs. An index must answer identity queries, resume from the stored state alone, and preserve the difference between an absent past ID and a future ID. Index and decoder know K. This counts the minimum bits of a **fixed-length state**, without a time restriction on the encoder. It does not price random access or runtime scratch.

Set `U = 2^64` and `L = K+1`. The minimum is

| Range | Required bits | Array implementation |
|---|---:|---:|
| K = 1 | 128 | 128 |
| K = 2 through 4,096 | `64L − floor(log₂ L)` | `64L` |
| K = 4,096 | 262,196 | 262,208 |

**Lower bound.** Fill the K ranks with placeholders 1 through K. Choose L distinct larger serials. For each of the first K, in increasing time order, recall the placeholder at its desired rank and offer the real item. It takes that unique vacancy. Any permutation can be installed. Offer the last serial while full. It is rejected but determines the next legal serial. These states are distinguishable by membership, or by asking about the larger of two different watermarks.

The count is `choose(U−1−K, L) × K!`, which equals the product of `U−m` for m from K+1 to 2K+1 divided by L. It is at least `U^L × (1 − L(2K+1)/U) / L`. Write `d = floor(log₂ L)`. The fractional loss is smaller than 1/8192 and `L ≤ 2^(d+1) − 1` with `2^(d+1) ≤ 8192`. Therefore the count exceeds `2^(64L−d−1)`.

**Upper bound.** Even ignoring reachability, at watermark t an array with n nonempty ranks has at most `choose(K,n) × (t)ₙ` possibilities. Here `(t)ₙ` is the falling factorial. Sum over t from zero through U−1 using `Σ (t)ₙ = (U)ₙ₊₁ / (n+1)`. For the resulting upper count F,

```text
L F = G(L) − 1
G(l) = Σ for j = 0..l of choose(l,j) (U)ⱼ
```

For L = 3 this gives `3F = U³ + 2U`, so `F < U³/2`. For L ≥ 4 start with `G(4) = U⁴ − 2U³ + 5U² + 1 < U⁴`. Pascal's identity multiplies each summand of G(l) by `1 + U − j` to obtain G(l+1). In comparison with `U G(l)` only j = 0 adds a positive excess, one unit. The j = 2 term alone more than cancels it. Thus `F < U^L/L ≤ 2^(64L−d)`. This matches the lower bound after rounding to whole bits. At K = 1 all `U(U+1)/2` possibilities are reachable, exceeding 127 bits.

Encoding by an ordinal in the finite set proves sufficiency. The control uses whole words and needs no large-integer coding. With a trusted external watermark the contents alone still require 64K bits in the worst case. Choose K arbitrary distinct real IDs above K and below `U−1`, replace placeholders, then offer `U−1` while full. This leaves at least `(U−2K−1)^K > 2^(64K−1)` different contents with the same watermark.


## Why ordered expiration still needs identity information

Even if withdrawals are the only service and **only the oldest** can expire, a one-pass index answering all change thresholds needs at least `ceil(log₂(K!))` bits in the worst case when the serial space supports `2K²−K` offers. This holds for consecutive serials and a fixed final stock. At 4,096 the lower bound is 43,251 bits before addressing or search.

Fill all stores. Arrange the largest queue on a circle of K fixed positions, with a cursor at its head. Every step retires that head and appends a new item in the same position, moving the cursor one place clockwise.

- **Expire and replace.** Every store holding the oldest loses it. Its rank is the single new vacancy bit. The replacement gets the same rank. No rank moves on the circle.
- **Serve and replace.** Each store serves its own head. For every surviving item the new rank is the larger of its old rank and the smallest strictly older rank. The item survives exactly at sizes that held both it and at least one older item. If the retired head had rank m > 1, rank m now belongs to the first clockwise position of rank below m. Before that position all higher ranks stay fixed. After it the earlier minimum is smaller than m, so no higher rank moves there either. Some lower ranks can move. Rank one enters in the vacated position.

Fix the desired positions of ranks K down to 2. Give each rank exactly two laps. Only serve if the cursor is on the current rank m and m is off target. Otherwise expire and replace. The first lap finds m. Whenever m moves it advances to the next position among the ones still free, skipping all fixed higher ranks. The cursor reaches it again before passing it. At most one further lap reaches any desired free position. Once there, the remaining rotations keep m fixed. The final remaining position holds rank one.

All K! permutations therefore occur after exactly `2K(K−1)` replacements, with **the same last K live serials** and the same head alignment. One common cutoff through the last serial reveals the ranks in order. Distinct permutations must have left distinct states if neither old outputs nor input can be reread. The operation counts include keeping the circle full even while rotating it.

## Controls

- [Native physical queues](recall_checks.rs) check the decoder and all head intervals against literal stores at every prefix of 21,147 length-eight histories, plus compactions, high IDs, holes and turnover up to K = 4,096. The continuation check edits the saved and uninterrupted arms alike, comparing outputs and logical images. Original gates and private storage layout can differ.
- `exact_image_language` starts from physical queues. At each last ID 1 through 8 it offers that ID after any earlier watermark, then closes the result under all recalls and services to exhaustion. For K from 1 through 6 it compares all 193,128 distinct positive partial assignments of IDs to ranks with those reachable sets, with 18,098 accepted. Separate denials exercise duplicates, future and malformed images, wrong lengths and the maximum serial. No production reachability rule generates the oracle.
- [Python](../test_m7_shelf.py) constructs every ordered-expiry permutation through K = 5, or K = 6 with `--deep`. Its independent integer check recomputes the bit bounds for every K through 4,096 in deep mode. For the upper count use the exponential generating function `exp(x) (1+x)^U`. Its derivative gives `G(l+1) = (U+1−l)G(l) + l G(l−1)`.

See [native measurements and commands](expiry.md#native-controls) for times and costs. The image addresses the alternatives on **one common tape**. The full game also needs changing prices, dependencies, dates, clocks, save transactions and the evidence behind player choices. None is included in this floor.
