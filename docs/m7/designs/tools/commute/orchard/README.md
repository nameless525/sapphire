# The orchard shift

A grower can sell three units of bellreed at the first bloom or leave them standing. The sale pays immediately in the [commute study](../history.rs). Without replanting, the last glasswings die six entries later. A worker looking for a pollinating plot on day five finds one only in the protected orchard.

[Driver](main.cpp) · [Two-phase owner](plot.hpp) · [Replanting search](recovery.hpp) · [Controls](controls.hpp) · [Independent readback](verify.py)

## Run from the repository root

The emitter requires a POSIX host and C++17. Independent checks add Python 3.9+ and Rust 1.99.0 or compatible, with no external packages.

```sh
work=$(mktemp -d)
src=designs/tools/commute/orchard
core=designs/tools/orchard_native
clang++ -std=c++17 -O3 -ffp-contract=off -Wall -Wextra -Werror -pedantic "$src/main.cpp" -o "$work/orchard"
"$work/orchard"
"$work/orchard" protect > "$work/protect.bin"
"$work/orchard" cut > "$work/cut.bin"
"$work/orchard" plan 2 15 4
"$work/orchard" plan 7 3471 1
rustc --edition=2021 -O -C overflow-checks=yes -D warnings "$core/reader.rs" -o "$work/reader"
python3 -ISB "$src/verify.py" --native "$work/orchard" --reader "$work/reader"
```

## What the worker can see

Both controls start at absolute second 4,294,771,200 in realm 1, habitat 128, slot 0. The founding verge has six units of featured adult bellreed and three of featured adult glasswings, all other masses zero. One unit is 65,536 raw. At +100 seconds the same harvest order stages in both private banks. **The only treatment is withdrawal at phase 12.** On withdrawal the [D44 kernel](../../orchard_native/orchard.hpp) recomputes from the opening. Keeping the order removes 196,608 raw bellreed and leaves three units, below the four required for pollination.

Each later entry uses the published previous row. Blooms occupy odd entries. Without intervention the cut plot's moth mass at entries 1, 3, 5 and 7 drops to 73,728, 10,368, 205 and zero raw. In the protected plot 12,096 of the 24,192 entries pollinate. At day five +1,500 seconds, entry 3,471, the protected ceiling is four crates and the cut ceiling is zero. The public opportunity lasts from the close through the following 99 seconds. It expires at the next entry. An owner must still authorize any worker. A ceiling creates no goods. Only the actual debit supports the downstream sale.

The [consumer](../plot.rs) reads one branch in increasing time. Each stream contains exactly 2,007,936 bytes, 24,192 little-endian records of 83 bytes each, without padding or header. Record number `n` starts at one.

| Offset | Bytes | Published value |
|---:|---:|---|
| 0 | 44 | [LC5 row](../../../subsystems/03-living-world/m7-d44-living-campaigns.md#ecology) for this closing bank |
| 44 | 16 | Four BS1 totals as unsigned 32-bit masses |
| 60 | 8 | Crossing second, start plus `100 × n` |
| 68 | 8 | Registered next due second from the live wheel, crossing plus 100 |
| 76 | 2 | Committed season since founding, `n` |
| 78 | 4 | Accepted raw bellreed debit for this entry |
| 82 | 1 | Crate ceiling before the bloom's growth |

## The last chance to replant

`plan AT TARGET CEILING` asks for one planting after the sale. The arguments are entry numbers and a desired ceiling of one through four. Require `2 ≤ AT < TARGET ≤ 65535` and an odd target. This separate trial has one fully reserved planting account at one unit per raw bellreed. It has neither migration nor further claims. Stock settles **after** growth. The first pollinating bloom is entry 7 for planting at 2, entry 15 for planting at 3 or 4 and entry 29 for planting at 5 or 6. By entry 7 all moths have died. Replanting bellreed alone can no longer help.

`plan 2 15 4` returns `first_bloom=7 exact_raw=67774 safe_raw=198722 nodes=60`. The first amount is the least exact planting. The second is the least planting that still meets the ceiling for **every larger accepted delivery** through the 327,680 raw units of available room. A one-unit increase can cost a crate of potential yield.

| Planting in raw units | Adults at 7 | At 9 | At 11 | At 13 | At 15 | Ceiling at 15 |
|---:|---:|---:|---:|---:|---:|---:|
| 67,774 | 264,382 | 395,447 | 492,631 | 522,383 | 524,288 | 4 |
| 67,775 | 264,383 | 395,448 | 492,626 | 522,377 | 524,282 | 3 |
| 198,721 | 395,329 | 492,568 | 522,368 | 524,280 | 524,287 | 3 |
| 198,722 | 395,330 | 492,569 | 522,369 | 524,281 | 524,288 | 4 |

### Why the search works

Below four units the producers cannot grow. Above or at four, the moth trajectory through the first successful bloom is independent of the planted amount. Run the minimum viable planting through the real two phases. Use the [read-only forecast](../../orchard_native/README.md#arithmetic-and-bounds) to locate first success in the reserved quiet interval. The target sees `(TARGET − first) / 2` earlier producer gains. Every viable mass reaches capacity in at most six gains.

For an input `x`, set `Q = 65536`, `m = floor(x / 8)` and `F(x) = x + x(Q − m)/Q`. A gain gives `min(8Q, floor(F(x)))`. This increases within each eight-raw block up to clipping. At a fixed residue, `F(x+8) − F(x) = 16 − (x + 8m + 8)/Q > 0` for `x ≤ 8Q − 8`. Thus a contiguous interval's minimum lies at its left endpoint or the first block head inside it. Its maximum lies at its right endpoint or the last block tail. The map can jump down across a block boundary.

Propagate those inclusive bounds through the required gains. Later intervals may include unreachable masses. If the bounds straddle the requested ceiling, bisect the **original** planting interval and try again. At a singleton the bounds coincide. Search left first for the earliest qualifying amount and right first for the last failing amount. The latter plus one gives the robust amount. If none fail, the minimum viable planting suffices.

## Evidence and limits

The no-argument control compares private and published physical banks against scalar arithmetic through 65,535 paired entries. It crosses the 32-bit seconds boundary between entries 1,960 and 1,961. An ordinary one-raw harvest at season 65,535 succeeds without moving the calendar. Entry 65,536 at absolute second 4,301,324,800 is refused before writes, as the current LC5 contract requires. A longer campaign needs a different approved representation. Additional denials cover exhausted 64-bit deadlines and generations, changed orders, stale resumes, torn receipts and an underfunded planting.

The Python sweep and [Rust W15 reader](../../orchard_native/reader.rs) matched 48,384 closes and 774,144 reconstructed cohort masses. The C++ scalar control and Rust W9 output independently checked both boundaries for 262,145 viable masses, seven growth counts and four ceiling goals. All 28 pairs took at most 60 search nodes each. Scalar paid replays cover both sides of the boundaries for all five viable planting dates. Apple Clang 17 release and LLVM 23.1.4 with `-O2 -fsanitize=address,undefined,bounds -fno-sanitize-recover=all` passed on arm64.

One host trial occupies 17,536 bytes including a 16,384-byte checkpoint, the 1,096-byte owner witness and alignment. The forecast adds a 744-byte projection. Search recursion has at most 20 active levels. Include local command copies, stack frames and I/O separately. This single-writer experiment supplies neither a save format nor a scheduler cost. The counterfactual planting account is separate from the commute economy. No forecast skips a live crossing.
