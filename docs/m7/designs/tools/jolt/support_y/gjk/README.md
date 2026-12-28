# Y-only mover support inside Parry GJK

The [candidate](../README.md) matched the full separately rounded transform on **56,169 segment-pair measures** and **165,471 mover support calls**. The stock ARM64 transform gave nine different closest-point results on the same inputs. Keep the stock arithmetic for M6 replay compatibility.

## Workload and checks

The [capture](../../../glam/pairs.rs) records both segment half-heights, relative translation, forward quaternion, distance limit and initial direction at the [M6 measure boundary](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_physics/src/narrow.rs#L150-L161). It validates the endpoint order and zero signs against `Capsule::new_y`. Across 52 recordings the [replay tool](../../../glam/README.md#support-replay) produced the same ordered input stream for stock dispatch through the probe, split inverse and split local Y. There are 42,549 distinct 52-byte rows. Keep repeats. The [driver](main.rs) checks length and SHA-256 before loading any case.

Both arms build identical rotation caches per measure. The control computes all three local coordinates and calls Parry’s `Segment::local_support_point`, which compares two endpoint dots. The candidate computes only local Y, multiplies by the half-height and picks the original endpoint with a strict comparison against zero. Both apply the same separately rounded forward transform. The target remains a Parry segment. Each call seeds a fresh `VoronoiSimplex` with `CsoPoint::from_shapes` and runs `gjk::closest_points` with the captured distance limit and exact distance enabled.

Before timing, the driver checks the direction, endpoint and transformed support bits in order, including discarded supports. It checks local Y, the endpoint and the transformed point against an uncached split implementation. The two arms match through all **46,147 ties**. There were 6,693 measures with two mover calls, 45,835 with three, 3,635 with four, four with five and two with ten, counting the seed.

The driver compares the GJK variant and all returned fields by raw bits, including both witnesses, the normal, the derived distance and any axis returned on an early exit. Results were 34,219 closest pairs, 21,941 beyond range, nine intersections and zero proximity results. The untimed native ARM64 control changed seven target witnesses, eight mover witnesses, nine normals and three distances across nine closest pairs, with no class changes. A distance-only test would miss six differences.

## Cold endpoint cache

Candidate W adds [two lazy slots](cold.rs) to the Y-only mover. It starts empty for **every** measure, including repeated input rows. The complete relative pose, segment, arithmetic mode and endpoint ordering are immutable through the seed and GJK loop. End the cache lifetime on return, even on early exit. Restrict admission to the validated capsule pair and [finite split arithmetic](../README.md#decision-and-proof) above. Other descriptors keep the full path.

Compute the rounded local-Y product on **every** support. Both signs of zero select the original b endpoint. Only then test the selected slot. On a miss, perform the original separately rounded rotation and translation, store the resulting three binary32 words and set that slot's bit. On a hit, return the stored words. Under these invariants the forward transform has exactly the same inputs as on the first access. Inductively the seed and every subsequent simplex update see the same support bits. A change to translation alone would invalidate both slots.

The [native record](cold.txt) counts executions at the forward transform in the audited candidate. The count for each measure equals its number of distinct endpoint indices. The replay used **104,973 transforms for 165,471 calls**, omitting 60,498 transforms (36.56%). The support count, endpoint tests and simplex work are unchanged.

| Captured sequence | Measures | Transforms per measure | Transforms omitted per measure |
|---|---:|---:|---:|
| Same endpoint throughout | 7,365 | 1 | 1 or 2 |
| Two calls, different endpoints | 2,818 | 2 | 0 |
| Both endpoints over 3–10 calls | 45,986 | 2 | 1–8 |

The two ten-call measures each saved eight transforms. Separate direct controls cover zero and one call, repeated and alternating endpoints and the negative subnormal direction from the [underflow case](../README.md#decision-and-proof). At unit height the product survives and selects a. At height 0.001 it rounds to negative zero and selects b on a miss and a hit. The zero- and one-call controls perform zero and one transform respectively.

The stack payload costs 24 B plus a one-byte valid mask. On this ARM64 build the slots occupy 28 B with padding, and the complete uninstrumented mover grows from 32 B to 64 B. Charge **32 B extra per active measure** on this ABI. The slots need no allocation or shared state. Trace vectors, counters and hashing belong to the proof harness. Initialization, branches, loads and stores can outweigh the saved arithmetic, especially when neither slot is reused. Retain W for testing against strict Y-only on integrated workloads and target devices. This Parry probe cannot qualify Jolt or alter G1 playback.

The audited arm compares each ordered direction, original endpoint and transformed support against the full oracle, including discarded points. Both audited and plain cache arms match every returned field bitwise. The record retains the nine stock ARM64 counterexamples as zero-based row indices and unsigned bit patterns for both witnesses, normal and distance. Its final SHA-256 covers the ordered Rust debug strings of the full oracle steps, one space, the cached result and a line feed per row. The checker pins the sources, lockfile and output and repeats the native proof twice. The [independent tests](../../../test_m7_campaign_gjk.py) reconstruct the operation totals and stock differences from the record.

### W versus strict Y-only

On ARM64 macOS 27.0.1 with Rust 1.99.0 and LLVM 23.1.1, W took less time in all 32 paired full-stream measurements. The [first run](cold-first.txt) had separate arm medians of **77.143 → 59.212 ns/measure**. The [repeat](cold-second.txt) had **77.272 → 59.058 ns/measure**. The table gives the median and full range of paired savings, computed per pair as `100 × (1 − cold_ns / axis_ns)`. All samples are included. Two slower Y-only arms in the repeat (pairs 4 and 14) widened its range.

| Ordered input | Rows | First median [range] | Repeat median [range] |
|---|---:|---:|---:|
| Complete capture | 56,169 | 23.43% [22.64–24.27%] | 23.62% [22.85–41.18%] |
| Same endpoint | 7,365 | 22.61% [21.54–23.39%] | 22.62% [21.87–25.60%] |
| Both, two calls | 2,818 | 20.95% [19.86–21.81%] | 20.93% [17.45–23.76%] |
| Both, three calls | 42,345 | 24.41% [23.73–25.09%] | 24.42% [23.37–37.44%] |
| Both, four to ten calls | 3,641 | 13.32% [3.56–15.70%] | 13.50% [13.08–14.04%] |

The verifier launches the [driver](timing.rs) in two independent processes. Each measures the complete capture followed by four disjoint subsets selected with the full oracle, retaining order and duplicates. Each group warms both arms once, then runs 16 alternating pairs with Y-only first on even pairs. One arm repeats the group `ceil(449352 / rows)` times. Every scan exposes its output to the optimizer barrier. Every warmup and timed arm checks its final output against all oracle result bits outside the timer. Both uninstrumented release paths build a fresh mover per measure and share the target, dynamic dispatch, seed, simplex loop, result conversion and output buffer. W pays for initialization and all slot traffic. Loading, subset selection, allocation and auditing are excluded. The stream has no zero- or one-call GJK rows, so those direct controls remain untimed.

**The two-call mixed subset had zero hits and still ran faster.** The release disassembly shows a conditional select (`csel`) for the Y-only endpoint address and a conditional branch (`b.pl`) plus mask tests in W. The timing includes these code-generation differences. It cannot isolate the benefit of omitting forward transforms. Subsetting also changes branch history and working-set size. Use the complete stream as the primary host comparison and retest against a branch-matched uncached control before attributing gains to reuse. No engine, Jolt, frame-time or device gain follows from these measurements.

## Native timing

The historical timings below compare full support with Y-only support. Neither arm uses W.

On ARM64 macOS 27.0.1 with Rust 1.99.0 and LLVM 23.1.1, Y-only support reduced the elapsed time of the captured GJK calls in all 32 pairs. The control already caches the rotation terms. Savings measure only the additional effect of specializing the endpoint decision.

| Run | Full median ns/measure | Y-only median ns/measure | Median paired savings | Paired range |
|---|---:|---:|---:|---:|
| [First](first.txt) | 85.763 | 79.114 | 7.65% | 7.07–9.45% |
| [Repeat](second.txt) | 85.548 | 79.102 | 7.53% | 6.49–10.45% |

Each pair contributes one saving of `100 × (1 − axis_ns / full_ns)` percent. The range spans the smallest and largest observed savings. The two time columns use separate medians.

Each process first checks output without instrumentation, warms both arms, then runs 16 alternating pairs with the full arm first on even pairs. Each timed arm scans the ordered input eight times for 449,352 measures. Timings include pose cache construction, support dispatch, simplex setup and iteration, result conversion and stores. Every scan exposes its output to the optimizer barrier. The final output of each arm is checked in order outside the timer. Input loading, shape creation, allocations and trace collection are excluded.

Both arms share a single GJK implementation. In the release binary, LLVM inlined target selection for the seed. Mover dispatch for the seed and both support calls in the GJK loop remained indirect. The two mover support bodies contained 94 and 66 ARM64 instructions, respectively. The Y-only body retained a multiply immediately before its zero comparison. The [checker](verify.py) looks for fused multiply-add instructions in both scan and mover support bodies, the common measure wrapper and the GJK function.

The timings cover a fixed stream of segment-pair calls on one host. They exclude other shape types, sweep stepping, the rest of the simulation and the cost of deciding eligibility. Limit this candidate to validated local Y segments and finite, bounded inputs under the [split arithmetic contract](../README.md#decision-and-proof). Require integrated replay parity and target-device profiling before adoption.

## Reproduce offline

Run here. The first two commands check retained records using Python 3 alone. The remainder regenerates the pinned stream in scratch, builds the probe and repeats the checks on native ARM64 macOS with Xcode command-line tools, Rust 1.99.0 and the [cached M6 dependencies](../../../glam/README.md).

```sh
python3 -ISB verify.py
python3 -ISB -m unittest discover -s ../../.. -p test_m7_campaign_gjk.py
out=$(mktemp -d)
python3 -ISB ../../../glam/replay.py --engine "$(git rev-parse --show-toplevel)" --pairs "$out/gjk.bin"
python3 -ISB verify.py --pairs "$out/gjk.bin"
```

Add `--bench-cold` to the last command to repeat W versus Y-only, or `--bench` for the original full versus Y-only timings. The [lockfile](Cargo.lock) uses package versions and checksums from the M6 pin, including Parry 0.31.1 and glam 0.33.12. The runner stages cached packages, uses frozen Cargo with a temporary target directory and builds with release ThinLTO and `-Cllvm-args=-fp-contract=off`. The native negative control still uses explicit fused operations from stock glam.
