# D7 contact store timing

These timings used the retired single-write version of `lifetime.patch`. Repeat them with the circular queue before using them for selection.

[Separate stores](../stores.md) reduced usable throughput in these two scenes. They took longer than the shared cache in **92 of 96** paired rounds and **86 of 96** after a clean rebuild. With 1,024 one-point contacts at width 8 the penalty was **22.53%** and **21.78%**. Width 4 gave the lowest median update time at that load for both variants. At 64 contacts, width 1 won. Keep the [capacity result](../README.md) separate from any claim of a speedup.

## Measured update cost

Positive changes mean slower with separate stores. Each percentage is the median of 12 paired changes in mean update time, `100 × (split / shared − 1)`. Each p95 uses the nearest rank of all 1,152 individual updates for that build, scene and width. Arrows run from shared to separate stores.

| Contacts | Width | Change, first / repeat | First p95, µs | Repeat p95, µs |
|---:|---:|---:|---:|---:|
| 64 | 1 | +1.51% / +0.83% | 24.75 → 27.04 | 24.83 → 26.79 |
| 64 | 2 | +9.67% / +10.72% | 37.50 → 41.33 | 38.46 → 41.75 |
| 64 | 4 | +7.81% / +7.53% | 35.04 → 37.12 | 36.08 → 43.96 |
| 64 | 8 | +6.13% / +4.53% | 64.67 → 66.12 | 63.79 → 64.33 |
| 1,024 | 1 | +1.04% / +1.04% | 401.17 → 404.58 | 404.92 → 408.29 |
| 1,024 | 2 | +15.44% / +15.42% | 425.79 → 489.58 | 424.46 → 486.46 |
| 1,024 | 4 | +18.51% / +17.76% | 278.33 → 323.50 | 326.21 → 324.21 |
| 1,024 | 8 | +22.53% / +21.78% | 333.58 → 401.75 | 336.71 → 403.29 |

At 1,024 contacts and width 4, the repeat p95 slightly favored separate stores despite the higher paired cost. The host scheduler, clock rates and thermals were uncontrolled. The two runs share a machine. Individual ticks in a round are correlated. These samples do not establish a tail bound or isolate the cost of atomic reservations from changes in memory layout.

## Controls and scope

Both variants use the [lifetime patch](../lifetime.patch) and the [conditional store patch](../stores.patch), without instrumentation hooks. Only the split build defines `M7_SEPARATE_STORES`. Both set pair, manifold, constraint and in-flight limits to 1,024 for comparison, with 2,048 body slots. The shared allocator can borrow space across record types. Its configured counts do not guarantee that many contacts for arbitrary manifolds.

The [fixture](bench.cpp) places 64 or 1,024 moving spheres on one static floor and disables sleeping and sphere-to-sphere collisions. Each sphere contributes one cached pair and one single-point manifold. One point requires 80 manifold bytes in the shared cache and a 164-byte reservation in the split cache. This exercises persistent contact traffic with independent islands. Four-point contacts, CCD, sensors, churn, interacting stacks, the engine scheduler and other platforms remain unmeasured here.

Before timing, compare every complete Jolt `SaveState` byte stream over 120 ticks against a shared `JobSystemSingleThreaded` reference. Check both builds in serial and on Jolt's native pool at widths 1, 2, 4 and 8 including the caller. Parse the contact stream to check every pair, manifold, point count and absence of CCD records. Pin each reference trajectory by SHA-256 over the concatenated snapshots, each prefixed with its little-endian 32-bit length. Every update, including warmups and timings, must return zero errors, retain all movers and release the temporary stack. Every timed process must match the reference final state.

Each pair runs in consecutive fresh processes, alternating which variant goes first over 12 rounds. The starting scene and width rotate each round. Discard 24 warmup ticks and keep the next 96 per process. Time just `PhysicsSystem::Update` at 1/60 s with one collision step using a steady clock. This includes scheduling, collision and solving. Setup, validation, serialization and output are outside the interval. No outliers are removed.

## Reproduce offline

Run from the workspace root with Python 3.9 or newer. The first command checks file hashes and summarizes [the first run](capture.json.gz) and [the repeat](repeat.json.gz), including p99 and maxima. Each gzip JSON file holds 192 rows in execution order. The fields are zero-based round, sphere count, pool width, variant and 96 update times in nanoseconds. A new capture also stores the digests of its sources, and the checker refuses one whose sources have changed.

```sh
python3 -ISB designs/tools/jolt/queue/timing/check.py
python3 -ISB designs/tools/jolt/queue/timing/check.py --archive /path/to/jolt.tar.gz
python3 -ISB designs/tools/jolt/queue/timing/check.py --archive /path/to/jolt.tar.gz --time
```

The second command rebuilds and verifies both variants. The third also collects a fresh run. Append `--save /path/to/new.json.gz` to keep it in a new file. Rebuilds require macOS arm64, Xcode tools, CMake 3.22+, Ninja, tar, patch and the unmodified Jolt 5.7.0 archive pinned in [probe.py](../../probe.py). The runner uses temporary directories, a 420-second limit per Ninja build and a 20-second limit per fixture process. It checks the ordered Release flags and scans each archive and executable for fused instructions. Both captures used macOS 27.0.1 arm64, Apple Clang 17.0.0, CMake 4.1.2 and Ninja 1.13.2.
