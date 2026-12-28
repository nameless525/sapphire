# D7 static compound overlap window

These results timed the retired 192 B window. The current 128 B window has no timings yet. On this host, the four-wide test alone saved 17.69–26.93% against stock on the three coherent grid walks. It also beat the extra horizontal rejection pass in all 72 paired rounds on those walks. The fast walk and ninth-leaf overflow offered no consistent practical saving. These synthetic overlaps do not determine frame cost, cache residency or how often the engine can use this path.

## Reproduce offline

Run from the workspace root with Python 3.9 or newer.

```sh
python3 -ISB designs/tools/jolt/window/check.py
python3 -ISB designs/tools/jolt/window/check.py --archive /path/to/jolt.tar.gz
python3 -ISB designs/tools/jolt/window/check.py --archive /path/to/jolt.tar.gz --time
```

The first command verifies the source and all records by SHA-256 and reports round medians and paired savings. The second builds in a fresh temporary directory and requires the output of two fresh processes to equal [verify.txt](verify.txt), the untimed differential of the current 128 B window. The third runs the differential and timing in two fresh processes. It checks the counters against verify.txt and the scenes and checksums against run.txt, and requires equal reuse counters in both processes. Add `--save DIR` to keep both outputs as run.txt and repeat.txt in another directory.

Native runs require macOS arm64, Xcode, CMake 3.22+, Ninja and a local copy of the unmodified [Jolt 5.7.0 source archive](https://codeload.github.com/jrouwe/JoltPhysics/tar.gz/cf16769bb0ede9c45d57d06068ff0689e9702f5c). [The D7 probe](../probe.py) pins its digest and builds the ordered Release configuration. The captures used Apple Clang 17.0.0 on macOS 27.0.1 arm64. The checker scans the linked executable for fused instructions.

## What the window retains

Each private trial is bound to a single immutable, unit-scale static compound of boxes. A unit-scale capsule with half-axis 0.5 m and radius 0.3 m requests overlaps without faces. Use Jolt's base-relative transforms to compute the root-local query box including separation. On a miss, round its minimum minus 0.5 m down to a 0.125 m grid. The resulting 2 × 4 × 2 m window must contain the entire box expanded by 0.5 m per side.

Gather up to nine unfiltered indices in native order before any callback. Fall back to stock at the root for an invalid window, a ninth leaf, an index outside u16 or bounds outside the finite binary16 range. Otherwise retain up to eight leaves. Recheck containment, the handle and the optional tag, run the live root filter, select candidates and use native child dispatch in traversal order. A generation change triggers a fresh fill here. The timed loop checks a fixed tag. The far-world check changes its epoch, query mask and exclusion hash and requires a refill each time. The fixture never rebinds a root or changes dispatch.

- **128 B trial** holds an 8 B generation handle, an 8 B packed anchor (three 20-bit coordinates in 0.125 m units and a 4-bit count), eight u16 indices and two groups of four 3D boxes in 96 B of binary16 bounds. This is the layout of this bench, not D7's window struct.
- **24 B tag** holds the handle, topology epoch, query mask and exclusion hash. Reuse needs all four to match.
- **Outside the 128 B trial** are the tag, a transient miss counter, nine u32 indices during fill, query and traversal temporaries, filters, collectors and the test harness. The 64 B alignment gives no guarantee that a trial occupies dedicated hardware cache lines.

Within 60 m of the root origin the bounds stay root-local and match Jolt's own binary16 bounds bit for bit. Farther out they are relative to the window center.

Jolt rounds its leaf bounds outward to binary16. In the first probe, query min X 15.874548912 lies above the float maximum 15.874099731 and below its rounded maximum 15.875. Stock invokes both root and child filters with zero hits. Testing the original float box would lose that child callback.

## Checks and measurements

Compare each variant to stock on four sets of 10,000 queries plus one replay of each of the six 4,096-query walks. In verify.txt the **64,576** comparisons per variant include 42,506 reuses, 7,969 fills and 14,101 stock fallbacks. The replay keeps trying after misses to exercise the fallback and fill logic. Compare ordered filter subtypes, body and subshape IDs, hit IDs, collector context body, both points, axis and depth as raw words, hit count and final early-out fraction. Vary child yaw, base offset, generation, separation allowance, rejection and early termination.

[run.txt](run.txt) and [repeat.txt](repeat.txt) timed the retired 192 B layout. In both, grid cases have N × N boxes at 2 m spacing. Stride is the x step in units of 1/256 m before reflection. Zero stride uses N coincident boxes. Each mode warms up once per case. All six mode orders occur twice across 12 recorded rounds. Each round averages four cold-start passes of 4,096 queries per mode. Three consecutive non-reuses, including fills, switch the rest of that pass to stock. The warmup line gives stock fallbacks, fills, reuses and a rolling checksum of child IDs and depths. Every round checks checksum equality.

Each data row gives the round and mean ns/query for stock, coarse plus SIMD, and SIMD alone. The checker reports median times and the median of within-round savings, `100 × (1 − new/old)`. Positive values favor the new path. Timing includes the live default filter and checksum collector. It excludes scene and input construction, trace comparison, broadphase, locking, streaming and controller work. No casts, mutable worlds, multithreaded behavior, allocation guard or cross-platform parity were tested.
