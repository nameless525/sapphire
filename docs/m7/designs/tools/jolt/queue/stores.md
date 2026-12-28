# D7 contact cache capacity trial

[stores.patch](stores.patch) separates Jolt's pair and manifold storage. It trades one atomic reservation per insertion and unused space in short records for predictable capacity across job schedules. It retains Jolt's hash maps, bucket policy, allocator implementation, key/value layouts and solver. This is an opt-in native experiment.

## Build

Use a clean extraction of the Jolt 5.7.0 archive pinned by [probe.py](../probe.py). Apply [lifetime.patch](lifetime.patch), [hooks.patch](hooks.patch) and [stores.patch](stores.patch) in order with `patch -p1` at the extraction root. Use [queue.cpp](queue.cpp) as the fixture in the [ordered Release build](../CMakeLists.txt) with the probe's options and `GROUP_OPTIONS=1`. Rebuild all translation units, including the fixture, with the same definitions.

- Leave `M7_SEPARATE_STORES` undefined for the shared 4,096-byte block control.
- Define `M7_SEPARATE_STORES` to reserve one manifold slot per configured constraint slot by default. For CMake, pass `-DCMAKE_CXX_FLAGS=-DM7_SEPARATE_STORES`.
- An additional `-DM7_MANIFOLD_SLOTS=513`, for example, sets a **build-wide** slot count independent of solver capacity. Use a matching fixture for an override. The standard capacity sweep assumes the default. Worlds with different requirements must each be priced at the selected count.

## Admission and safety

For each write generation, including all parts of a restore, bound successful insertions needed for body pairs (`P`) and manifolds (`M`) separately from simultaneous solver constraints (`C`). Use effective `P,C ≥ 4` after Jolt's minimum. Include empty candidate pairs, cached copies, all unreduced child contacts, sensors and new CCD callback keys. One pair can need several manifolds. A sensor or a new CCD key can need a manifold without a solver constraint. A CCD lookup hit reuses the existing entry. Include potential duplicate insertion attempts on concurrent misses. Queue depth does not bound these counts.

Both caches bind each map to its own allocator. Every find job, respawn, CCD job and restore receives a pair context. It reserves a 40-byte block at 8-byte alignment only when inserting a pair. Each manifold creation uses a fresh 164-byte context with 4-byte alignment. Jolt requests 80, 80, 108, 136 or 164 bytes for zero through four points. The unused tail expires with that context. Counts outside zero through four fail before size arithmetic. All paths retain the caller's counters and error bits. Pair links and solver handles continue to index the manifold map. Clearing the old read cache resets both cursors after removal callbacks.

Since both strides are multiples of alignment, reservation number `i` starts at `40i` or `164i` from its own aligned base, starting at zero. No schedule-dependent padding or partially usable last block remains. The capacities are hard limits with no borrowing. The [allocator](https://github.com/jrouwe/JoltPhysics/blob/v5.7.0/Jolt/Core/LockFreeHashMap.inl#L39-L116) checks before its atomic add. Allow 32 extra increments for racing writers, using the pinned `PhysicsUpdateContext::cMaxConcurrency` and quiescent restore. Check in wide arithmetic before narrowing.

- `40(P + 32) ≤ UINT32_MAX` and `164(M + 32) ≤ UINT32_MAX` imply `P ≤ 107,374,150` and `1 ≤ M ≤ 26,188,792`. This headroom protects the cursor and end calculation. It adds no backing bytes.
- Jolt's `504C ≤ UINT32_MAX` gives `C ≤ 8,521,760` here. Count at most one solver allocation attempt per successful manifold insertion. Only the first `C` attempts can use constraint offsets. Successful cache counts and the next powers of two fit 32 bits. Manifold buckets remain capped by `ceil_pow2(C)` even if `M > C`, so recheck chain lengths and contention.

These are arithmetic ceilings. Preflight the actual world, arena, worker bound and restore input before mutation. Invalid slot overrides fail compilation. Oversized initialization inputs trip a release abort guard because Jolt's `Init` returns void. Reject any update error or failed restore and discard partial state. A callback can fire even when caching or constraint creation fails.

## Cost on macOS arm64

Both generations together request `2 × (40P + 164M + 4 ceil_pow2(P) + 4 ceil_pow2(C))` bytes for records and buckets. With the default and equal capacities of 128, 512 and 1,024 this gives 54,272, 217,088 and 434,176 bytes respectively. The 8,192-pair stress case with `M = C = 1,024` needs 1,064,960 bytes.

The measured `ManifoldCache` grew from 64 to 80 bytes, `ContactConstraintManager` from 232 to 264 and `PhysicsSystem` from 1,232 to 1,264. Charge that nested **32-byte increase once** per world, plus two additional backing allocations. D7's 16-byte headers add another 32 bytes before allocator rounding and alignment. `LFHMAllocatorContext` is 24 bytes and `ContactAllocator` remains 32 bytes. Check actual stack use and arena high water per target.

## Native controls

On macOS 27.0.1 arm64 with Apple Clang 17, the ordered builds passed the probe's flag and fused-instruction checks. The four-point box fixture used one pair per manifold. The forced schedule gives one pair to the first context and all remaining pairs to the second. Cells show the last successful count.

| P = C | Shared serial | Shared forced | Separate serial and forced |
|---:|---:|---:|---:|
| 128 | 125 | 106 | 128 |
| 512 | 502 | 483 | 512 |
| 1,024 | 1,004 | 985 | 1,024 |

Serial shared demand is `208n − 4` bytes because the next pair needs four alignment bytes after each full manifold. In the forced shared case the first job keeps its entire 4,096-byte block. The second needs `208(n − 1) − 4` bytes. One more pair at each forced boundary raised `ManifoldCacheFull`. With separate stores, serial and forced full-cap runs matched on pair and contact sets and final serialized state.

Additional local checks used scratch fixtures against the same patched archive. These observations are separate from the standard queue sweep.

- At each separate-store limit, one more four-point pair produced `BodyPairCacheFull` (2). Raising only P by one produced `ManifoldCacheFull` (1).
- With `P = 514, M = 513, C = 512`, 512, 513 and 514 overlapping box pairs produced error masks 0, 0, 1 for sensors and 0, 4, 5 for solved contacts. Bit 4 is `ContactConstraintsFull`.
- A direct cache check covered zero through four points, duplicate lookup, invalid point counts −1 and 5, exact strides and clear/reuse. Two save/restore cycles each matched all 616 serialized bytes.
- A compile-only check accepted a manifold override of 26,188,792 and rejected 0, −1, 0.5 and 26,188,793.
- Four isolated linear-cast spheres over boxes with `P = M = C = 4` produced four CCD keys, zero discrete pair bytes and 656 manifold bytes. A world round trip matched all 957 bytes. A fifth sphere produced five callbacks, four stored keys and error 1. The queue's broadphase-finalization counters precede CCD.

The [ThreadSanitizer run](README.md#threadsanitizer) gives no report for either store. Signed replay, production admission, scheduler coverage, target memory traces and timing with the circular queue remain open. The extra atomics, adjacent cursors and reduced pair/manifold locality can change throughput.
