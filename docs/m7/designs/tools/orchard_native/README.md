# D44 orchard census and read-only forecast

[C++17 kernel](orchard.hpp) · [Controls](checks.hpp) · [Driver](orchard.cpp) · [Python differential](../test_m7_orchard_native.py) · [Rust readback](reader.rs) · [Host timings](benchmark.hpp)

This experiment joins the [D44 orchard](../../subsystems/03-living-world/m7-d44-living-campaigns.md#ecology) to the [D28 mobile census](../../subsystems/03-living-world/m7-d28-biosphere-sdf-portals-colossal.md#mc-census-backing). Every live crossing keeps both appointments. The forecast has no publication authority.

## Reproduce

From the repository root on a POSIX host, use Python 3.9+, a C++17 compiler and optionally Rust 1.99.0 or compatible. The first Python command runs the independent controls. Omit the Rust build and the `--reader` argument for the C++ and Python comparison alone.

```sh
work=$(mktemp -d)
src=designs/tools/orchard_native
clang++ -std=c++17 -O3 -Wall -Wextra -Werror -pedantic "$src/orchard.cpp" -o "$work/orchard"
rustc --edition=2021 -C overflow-checks=yes -D warnings "$src/reader.rs" -o "$work/reader"
python3 -ISB designs/tools/test_m7_orchard_native.py
python3 -ISB designs/tools/test_m7_orchard_native.py --native "$work/orchard" --reader "$work/reader"
for run in 1 2 3 4 5
do
    "$work/orchard" --bench > "$work/run-$run.txt" || exit 1
done
```

The combined gate matched 1,024 pairs of phase-4 and phase-12 results, 4,096 forecasts, 16,274 W15 row readbacks and every one of the 1,572,867 W9 authored growth inputs. The C++ and Python comparison checks both packed planes, masks, live seconds and links, LC5 bytes, debits, ceilings and stock payments. W15 re-encodes the LC5 rows and reconstructs all sixteen masses. The trials cover all 1,000 legal combinations of active count, first-half count, selected prefix and prepared prefix for one to ten slots. LLVM 23.1.4 also passed the differential with `-O2 -fsanitize=address,undefined,bounds -fno-sanitize-recover=all`.

## One cut

The owner supplies an immutable revision, exact opening witness and sorted roster. Every active row uses the same clock. Even opening ordinals enter bloom, odd ordinals enter a resting season, each 100 seconds apart. An ordinary census preserves ordinal, deadline and pollination. The synchronized domain-7 bucket uses the [Python wheel prefix](../test_m7_regional_ecology.py) and the [44-byte LC5 format](../m7_lc5.py). Each slot binds the full roster even in a partial save. Check `juv = OY + FY` and derive `OA = total − juv − FA` before use.

Phase 4 completes keys below 128 and prepares an early prefix of keys 128–255. Ready rows have matching private totals, juveniles, partitions and effects. The live deadline stays at the opening until phase 12. Resume rechecks frozen commands, including unprepared slots, and replays ready work into local scratch for comparison. A late veto reruns the affected ordered claims from the opening. Each of at most two adult claims takes its full amount or zero. Reserved bellreed stock settles last up to remaining room, costing one account unit per raw unit. All territory limits equal capacity. Invalid bindings, malformed flags, stale or torn banks, a held destination, insufficient funds and calendar overflow deny the operation before writes. Tests mutate each of 108 wheel bytes and each participating cohort and plane byte in a suspended cut.

The 4,096 B base and 9,472 B aligned slab contain two generations of 3,072 B total and juvenile planes at `3 × (4 × key + species)`. Controls, blight B and unrelated cells stay untouched. The host's 15,872 B live fixture includes these buffers, the 912 B page, 1,024 B seasonal bank, 320 B effects, a 32 B stamp, two controls and alignment. Add the 600 B opening witness, 480 B owner inputs and 10 B veto mask. Cold restore uses a 16,384 B checkpoint in place of the live fixture, including a further frozen input copy. The forecast returns 744 B. These sizes exclude stack frames, test copies, allocator overhead and other owners. No full save layout or simultaneous pool fit is established.

The trial assumes an exclusive writer, valid external authorizations and reservations. Other BS1 cells, live wheel dispatch, migrations, plot consumption, receipt deduplication, rollback, network publication and scheduler costs remain outside it.

## Arithmetic and bounds

At bloom, maturation leaves only adults. Capacity is `K = 8Q`, with `Q = 65,536` and zero interactions. Growth changes at most one species total. Success selects producer growth. Failure selects moth growth or decline. For mass `x`, let `o = floor(x/8)`. The signed explicit rule gives `min(K, x + floor(x(Q−o)/Q))` on growth and `floor(x·o/Q)` on decline. The W9 aggregate stage law stays separate.

With two adult weights, the two nonzero Hamilton remainders sum to `x`. For delta magnitude `d` and featured mass `f`, take the featured share as `floor((d·f + floor((x−b)/2))/x)`. Set `b=0` if featured wins an exact tie, otherwise `b=1`. Gains compare positions 0 and 1. Losses compare 0 and 2 in the four-cohort order. Rotate by the committed opening season. Subtraction gives the ordinary share. Zero changes and single-sided cases avoid division. The numerator fits in 39 bits.

The forecast requires an externally certified interval with no commands, disturbances, external reactions, schedule changes or intervening observations. It declines a request reaching the first blocked second. It returns the final partition, clock, first pollination and moth extinction offsets, success count and sum of crate ceilings. A ceiling creates no goods.

1. Exhausting raw totals in recurrence order gives at most 20 declining blooms to zero for `0 < x < K`. Exactly `K` survives. Growing totals reach capacity in at most 23 blooms, or six from `x ≥ 4Q`.
2. Producers below the featured threshold stay fixed. Otherwise moths grow until their featured threshold or a fixed point. Only starting totals 1–12 and 20 take over 19 growth blooms to capacity. Enumerating all 111 splits there shows every successful switch takes at most 19. Once switched, moths stay fixed. Producers take at most six more growth blooms.
3. After an unchanged bloom, all mass is adult and all later bloom decisions repeat. Each intervening resting season takes the second cover step in the same direction and clears pollination. Producer growth already requires enough adults. Thus one initial resting step and 26 bloom evaluations suffice per row, including the final proof of stability. Starting at ordinal 1 with four units of featured producers and **one raw featured moth** reaches that bound. The forecast still accounts for every ceiling and the exact final parity.

## Shared arm64 host observations

Apple Clang 17, measured with the build above. Each timing is the median of 60 batch means in ns for ten rows, from five processes with 12 rounds after warmup. Cycle arms use all six execution orders twice per process, 16,384 calls per arm per round and eight fixed inputs. All pay the same validation, stamp and wheel reset, physical staging and publication. The scalar arm uses literal Hamilton apportionment. The paired arm uses the two divisions from [the earlier kernel](../locked_census/bloom.cpp) in exactly the same compact fold as the single-division arm. The earlier 64 B experiment has a different wire and cost boundary.

| Cycle | Scalar | Paired | Single | Single faster than paired | Mixed splits per eight cycles |
|---|---:|---:|---:|---:|---:|
| Ordinary | 189.50 | 188.89 | 189.10 | 19/60 | 0 |
| Featured only | 388.60 | 290.79 | 293.43 | 12/60 | 0 |
| Mixed | 470.93 | 296.45 | 280.74 | 60/60 | 72 |
| Claims, vetoes and stock | 676.33 | 472.01 | 450.85 | 57/60 | 88 |
| Same with checkpoint and restore | 1,048.72 | 772.29 | 740.23 | 55/60 | 120 |

The one-division change helped mixed rows here. It cost slightly more in both cases with zero mixed splits. Restore includes the extra comparison and recomputation, with no file I/O.

| Forecast horizon | Direct ns | Bounded ns | Evaluations, direct → bounded |
|---|---:|---:|---:|
| 1 | 190.53 | 193.95 | 10 → 10 |
| 16 | 1,071.12 | 768.20 | 160 → 51 |
| 256 | 9,708.09 | 777.44 | 2,560 → 52 |
| 65,535 | 2,105,823.00 | 779.31 | 655,350 → 52 |

Both forecasts use the same single-division fold. They alternate order, with repetitions scaled by horizon or measured evaluation count. The one-step query cost more with the bound. Counts refer to full row evaluations, excluding paired cover writes and tail arithmetic. Shared-host variation was visible, including a 1,156 ns process median for the single restore. These observations grant no device timing, governor price or permission to skip a live crossing.
