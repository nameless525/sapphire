# Why no eligible integer winner can be lost

This argument covers the [24-coordinate bank](main.rs) and its checked, immutable input domain. [The control report](README.md) separates that guarantee from unrounded motion quality and from the time taken to find the answer.

## Domain and order

One frozen binding supplies 1–18,000 rows, at most 64 clips and at most 256 distinct 64-bit membership sets. The key is an unsigned 64-bit persistent clip ID and an unsigned 32-bit source tick. Sort clips by ID, retain the smallest tick in each, allow holes and reject duplicate keys or a tick span above 32,767. A clip fixes rig, style, load and direction tags. The rig selector here is just 4, 6, 8 or 12 legs. Production needs an external topology and mapping binding.

Each feature and query coordinate is an integer in [−64, 63]. The offline generator expresses distances in measured leg lengths. Forward, lift, extra lateral and extra forward-difference weights are 64, 190, 84 and 146 respectively. The last difference is over one 30 Hz sample. At horizon number j in 1…3, planar weights are 28/j and 34/j. The final unit facing components both get 52. The stored binary32 weights widen once into the synthetic generator. Round to nearest, ties to even. The fixture checks that none of its stored coordinates clipped. A clipped source would invalidate the separate unrounded-score proof below.

For an eligible row use the lexicographic minimum of

```text
(sum_i (q_i - x_i)^2 + static + switch, clip_id, source_tick)
```

The static penalty is a multiple of five in 0…35. The query supplies an optional active clip. Its rows pay no switch and every other row pays 18. All terms are nonnegative. The maximum is 24 × 127² + 53 = 387,149, strictly below the initial sentinel 387,150. Differences fit signed bytes. The decoder widens before squaring and accumulating in i32. The [source scan](checks.rs) computes all integer distances independently in i64. Extra bonuses or history-dependent costs require fresh bounds.

## Cook and bit budget

The cook partitions within a clip. Start at the axis of greatest integer variance numerator. Sort by coordinate and source key, then make four balanced projection passes. Each pass uses the vector between the two halves' means, computed with scale 64 and truncation toward zero. Recurse into the two halves until at most five rows remain. At 18,000 rows the largest sum of squares times count is bounded by 18,000² × 64² in i64. A scaled sum has magnitude at most 18,000 × 64² and a projection at most 24 × 64 × 8,128 in i32. These are heuristics for locality. No candidate can disappear through a partition decision.

Take a dynamic program over that order. For each contiguous length n in 1…64, get the exact low and high per axis. Give axis i width `bit_length(high_i - low_i)`, zero for a constant. Let stride be the sum of widths rounded up to bytes. Minimize the sum of `1024 × (64 + n × stride) + 140 × n²`, preferring the earlier cut on equality. The first term prices one descriptor and its stream, the second discourages long scans. This minimizes that objective on the fixed order only. Refuse an oversized result. Reordering within one leaf for predicate and key locality leaves its ranges unchanged.

Pack the unsigned deltas from each axis low, least significant bit first, beginning each row on a byte. Each delta is in 0…127. The field width represents every possible delta exactly. The [checked reader](decode.rs) rejects values above the true axis range and any nonzero final padding. At query time form one decode plan per opened leaf. Eight consecutive fields occupy at most 7 + 8 × 7 = 63 bits including a misaligned start. Three possibly overlapping little-endian u64 loads therefore suffice for all 24 axes. The last group's base is at most byte 14. A checked 32-byte window starting at any legal row is inside the stream plus its charged 32-byte guard. Masks discard neighbours, including at zero stride. No pointer casts or architecture intrinsics are needed.

| Charged component | Bytes | Limit or encoding |
|---|---:|---|
| Owner | 256 on this host | 128 B header with generation, counts, weights and reserved bytes, six slice owners, alignment to 64 |
| Clip | 136 each | Bounds, gaps, keys, tags, sets, enabled predicates and ranges |
| Leaf | 64 each | 48 B bounds, u64 local predicate mask, u32 stream offset, u16 first row, u8 count and stride. Up to 1,152 leaves |
| Predicate | 5 each | u8 set index, little-endian u16 with 12 support bits and bit 15 for valid, u8 lead and u8 stance. Up to 64 per clip and 2,560 per bank |
| Set | 8 each | Full membership bits, up to 256 sets |
| Row metadata | 3 each | Low 15 bits for tick offset, three for static/5 and six for the local predicate |
| Delta stream | Actual bytes + 32 | At most 217,744 B including the guard |

The maxima are independent. The [binding validator](bind.rs) also adds the combined extents and rejects above 350,208 B. For the four-leg ten-minute image the terms are 256 + 8,160 + 67,840 + 5,420 + 960 + 54,000 + 203,551 + 32 = **340,219 B**. Its 9,989 B remainder must cover any additional local charges. The four ten-minute images leave 235,492 B of the 1,572,864 B species index pool. Even the smallest ten-minute image cannot overlap those four during replacement. Include all live versions in admission until retirement, plus every track, fallback and other user of the 32 MiB mobile clip bank. The test sums separate image sizes with zero extra costs. It does not measure process memory or simultaneous residency.

On this host the search uses a 256 B parent queue and one 96 B decode plan at a time. The caller's query is 160 B, a cursor 32 B and the measurement counters 48 B. These figures exclude other locals, in-place sort stack, spills, staged pose, active pins, history and reader lifetimes. The search uses slices, fixed local storage and in-place sorting. With the host release flags and `--emit=asm`, the Apple ARM64 prologues reserve 160 + 448 B in `Bank::search` and a further 160 + 912 B in `Bank::traverse`. Those nested frames total 1,680 B including saves, locals and spills. Do not add the queue and plan again. The alternate sort call stack and outer caller still need measurement. Enforce the engine step allocation guard and measure complete worker storage before admission. The offline cook allocates vectors for sorting, cuts, source verification and the image. None of the proof, raw-oracle or held-out buffers are query indices.

## Eligibility and bounds

The [validator](bind.rs) walks the entire candidate against a separately sorted list of original keys before returning it. It checks header identity, ordered and nonempty ranges, reserved bits, guard, exact coverage, unique row keys, checked tick addition, source tags, predicates, penalties, reconstructed rows, both levels of bounds, empty intervals, set unions and all local predicate masks. A malformed image fails as a unit. These are typed internal data structures. A serialized format would also need its own untrusted-input reader.

For each clip the query first checks rig equality, intersections for style, load and direction, motion set intersection, and any required transfer clip. A live predicate must be enabled, intersect the requested set, lead and stance masks, and match every cared-for support bit. The filtered trials care about all feet. For a fully open request the precomputed enabled mask excludes disabled and empty-set rows. Each leaf's mask covers every local predicate used by its rows. Intersecting with live bits cannot discard an eligible row. A hit still requires checking the row's predicate bit and any exact transfer key.

Only an exact continuation can seed the cost. Check the generation, current active clip, independently supplied continuation key, rank, leaf ownership and lane bounds. Resolve the key from metadata, recheck the complete filter and score the row with the current query. A failed seed check leaves the search unseeded. Skip only the exact row already scored. Interpolated poses have no seed. A stale query generation returns no result.

For each clip and axis, collect all occupied signed seven-bit coordinates in a u128. Between the minimum L and maximum H choose adjacent occupied values a and b with the widest separation. Take a = b for a single value. No row lies in the open interval (a,b). The coordinate distance to the admissible union [L,a] ∪ [b,H] is

```text
d = max(0, L - q, q - H, min(q - a, b - q))
```

Sum squared distances over axes. Every row belongs to the product of these unions, even if no row jointly attains the minima. This is a valid lower bound. The boxes-only comparison uses [L,H]. Add the clip minimum static cost and the exact switch. Sort the packed queue by `(lower << 6) | rank`, which fits i32. Since ranks follow increasing persistent IDs, `(lower, ID, first_tick)` lower-bounds the entire remaining queue in lexicographic order. Only then is stopping on equality safe.

At a leaf take the maximum of the clip distance bound and ordinary distance to the leaf box. Adding both would double-count. Add the minimum applicable penalties. Prune a leaf or an individual row only on a **strictly worse score**. Resolve any equal final score by the full source key. This also permits an earlier physical inversion to defeat a late seed. Worst case, every row still needs a full score.

## When floating-point rank matters

The [offline interval control](interval.rs) compares against unrounded weighted binary64 inputs in the reference's evaluation order. Assume finite original query values of magnitude below 128 and independently checked absolute reconstruction error at most ½ on every stored coordinate. In units of 1/256, represent the query by its outward floor and ceiling [l,h] and an integer feature x by [256x−128, 256x+128]. The squared separation sum is a lower bound in units of 1/65,536 after adding the equally scaled penalties.

```text
d = max(0, 256x - 128 - h, l - 256x - 128)
lower = 65536 × (static + switch) + sum_i d_i²
```

Start with the exact raw score of the integer winner. Check every other eligible interval. Skip a candidate only if its lower bound exceeds `ceil(65536 × incumbent) + 2`. Recompute all remaining scores from the original source in fixed order. Keep ties and update the incumbent. Under the stated bounds all separations are below 193 and all totals below 2²⁰. Each binary64 subtraction has absolute error below 2⁻⁴⁵, its propagation and product rounding together below 2⁻³⁵ per square, and each addition below 2⁻³³. Even 24 such terms give error below 2⁻²⁷ per score. Two extra scaled units exceed the combined rounding allowance. The largest scaled sum fits i64. This fallback needs the original values and performs extra work even for a certified winner. Keep it offline unless separately priced. Without the input proof, use the exhaustive reference where raw rank is required.
