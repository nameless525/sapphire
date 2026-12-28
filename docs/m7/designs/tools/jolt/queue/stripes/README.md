# D7 striped contact cache

These timings used the retired single-write version of `lifetime.patch`. Repeat them with the circular queue before using them for selection.

At 1,024 persistent one-point contacts and width 8, striping took **13.71% and 14.29% less update time than separate stores** across two runs. The original shared cache was still faster. The striped trial retained all 128, 512 and 1,024 four-point contacts in the [forced capacity tests](../README.md). Width 4 had the lowest median update time at 1,024 contacts. At 64 contacts, width 1 won.

## Reservation and capacity

Apply [stripes.patch](stripes.patch) after [lifetime.patch](../lifetime.patch) and [stores.patch](../stores.patch). Define both `M7_SEPARATE_STORES` and `M7_STRIPED_STORES` for all translation units. The [separate store limits and admission rules](../stores.md) still apply. The only change to Jolt's hash map is to deduce the allocator context type in `Create`. Map publication and the two backing stores stay intact.

Each generation owns eight stripes. For either store with N slots, stripe i covers the half-open interval from floor(iN/8) to floor((i+1)N/8). A find job or CCD job starts at its logical job index modulo eight. Restore starts at zero. The two indices in a job's context advance independently. Respawns start from their logical index and use the same atomic counters until the generation is cleared.

On insertion, a relaxed load checks the end before a relaxed atomic increment reserves one index. Only a returned index below the end can become a byte offset. A failed check or racing increment advances to the next stripe. Success leaves the job on that stripe. Failure after a full turn implies every range was exhausted because no counter decreases before quiescent clear. Suspension before the increment holds no space. Suspension after a successful increment holds exactly one slot. The map still needs the original job barriers before consumers use completed values or clearing can start.

The endpoints use 64-bit multiplication. Keep the [32-writer bounds](../stores.md) on both counts and the original job handoff ordering. A racing writer that increments past the end will see exhaustion on its next precheck by atomic coherence. A range can overshoot by at most 32 slots. No offset is formed for overshoot. Manifolds use 164 bytes even at zero points, and pairs use 40 bytes.

## Memory

The eight pairs of counters sit on 128-byte strides. Each 8-byte pair has 8-byte alignment so it never crosses a 128-byte line. One additional 128-byte block per generation holds both counts and separates the first counter pair from preceding state. No extra heap allocations are needed over separate stores.

| Measured bytes on arm64 | Shared | Separate | Striped |
|---|---:|---:|---:|
| ManifoldCache | 64 | 80 | 1,232 |
| ContactConstraintManager | 232 | 264 | 2,560 |
| PhysicsSystem | 1,232 | 1,264 | 3,568 |
| Job ContactAllocator | 32 | 32 | 20 |

PhysicsSystem retains 16-byte alignment. Charge the nested increase once. If the shared world is already funded, 434,176 bytes of records and buckets at P = M = C = 1,024, plus 2,336 embedded bytes and eight 16-byte headers leave **5,728 bytes** of 27 × 16,384 before rounding and other arena costs. The temporary stack and the 8,192-pair stress profile need separate funding.

## Native checks

[The bounds test](bounds.cpp) checks ABI, arithmetic ceilings, 1,056 restarts over small capacities, nine 32-thread races, correct refusal, duplicate lookup, and two independent 616-byte save/restore cycles with zero through four points. Clang's private access override applies only to this test. The [queue fixture](../queue.cpp) with [hooks](../hooks.patch) matches the [separate capture](../separate.txt) in three fresh processes, except the queued and inline counts, which depend on the thread schedule. The match covers every other field, including handoffs and full four-point capacity. The [ThreadSanitizer run](../README.md#threadsanitizer) covers this build too and gives no report.

All three uninstrumented builds use the same patched source. The shared build defines neither store switch. The split build defines only `M7_SEPARATE_STORES`. The [timing fixture](../timing/bench.cpp) matched the pinned serial state at all 120 ticks for both scenes and each mode, serially and with pool widths 1, 2, 4 and 8. The checker scans each archive and linked binary for fused instructions.

The [first capture](capture.json.gz) and [repeat](repeat.json.gz) use the same binaries on one macOS arm64 host. Each scene and width runs all six possible orders of three fresh processes twice. Each process warms up for 24 ticks, times 96 updates, then checks its final state. The table reports the median of 12 within-round changes in mean update time, computed as 100 × (striped / control − 1). Positive means slower.

| Contacts | Width | vs shared, first / repeat | vs separate, first / repeat |
|---:|---:|---:|---:|
| 64 | 1 | +2.51% / +3.20% | +1.56% / +2.73% |
| 64 | 2 | +0.11% / +0.64% | −10.49% / −9.82% |
| 64 | 4 | +1.19% / +0.47% | −6.76% / −6.93% |
| 64 | 8 | +1.43% / +0.52% | −3.02% / −1.62% |
| 1,024 | 1 | +2.34% / +2.71% | +1.37% / +1.50% |
| 1,024 | 2 | +11.54% / +11.72% | −3.26% / −3.60% |
| 1,024 | 4 | +9.54% / +9.55% | −7.64% / −7.38% |
| 1,024 | 8 | +6.11% / +6.42% | −13.71% / −14.29% |

The one-point fixture measures Jolt updates with independent islands. The host scheduler and thermals were uncontrolled. Production replay, hardware memory traces, interactions between islands and other devices remain open. These timings provide no tail guarantee.

## Reproduce offline

The first command checks file digests and summarizes the two saved runs, including pooled p50 and p95 in microseconds. The second rebuilds and verifies the fixtures. The third also times a fresh run. Add `--save /path/to/new.json.gz` to keep the raw rows in [the timing format](../timing/README.md), here 288 rows per run.

```sh
python3 -ISB designs/tools/jolt/queue/stripes/check.py
python3 -ISB designs/tools/jolt/queue/stripes/check.py --archive /path/to/jolt.tar.gz
python3 -ISB designs/tools/jolt/queue/stripes/check.py --archive /path/to/jolt.tar.gz --time
```

Use Python 3.9 or later. Native runs require macOS arm64, Xcode tools, CMake 3.22+, Ninja, Git, tar and the local [pinned Jolt archive](../../probe.py).
