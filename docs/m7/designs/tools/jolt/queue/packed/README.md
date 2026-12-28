# D7 packed contact cache (retired)

D7 and D8 retired this patch. Keep it as a record of the capacity arithmetic, not as an option. The [patch](packed.patch) stores each cached manifold at its requested size. At 1,024 sphere contacts with six extra point slots, the isolated reservation falls from **27 to 17 pages** of 16 KiB. This trial needs a certified point limit before a world starts. Keep the [separate stores](../stores.md) or another qualified layout where the proof or the timing is missing.

## Admission and allocation

Apply after the [circular atomic queue](../lifetime.patch) and [two-store](../stores.patch) changes. Use one storage variant per build. Keep the [striped experiment](../stripes/README.md) separate. The patch retains the hash maps, bucket counts, pair slots, contact records, solver and map publication order.

Keep P for pairs, M for manifolds, C for solver constraints and Q for in-flight pairs. Require a fifth bound E on the sum of `max(0, n − 1)` across all manifold insertions with n points in one write generation. Zero through four points require 80, 80, 108, 136 and 164 B. A zero-point CCD key consumes one record. Count every inserted copy, sensor, CCD key, unreduced leaf contact and multipart restore entry. Include simultaneous attempts and every allowed schedule. Preserve separate proofs for constraint additions and peak live rows.

Define `M7_EXTRA_POINTS` together with `M7_SEPARATE_STORES`. Each cache uses the lesser of that build-wide limit and `3M`. Preserve the selected limit and format in the world profile, ABI fingerprint and recovery path. Budget it on both stores. Do not infer an upper bound from an average, a previous tick or the number of bodies. A third four-point manifold exceeds E = 6 even if many records remain. Refuse unproved workloads before mutation. Retain the existing [recovery requirements](../../../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#contact-admission) for any unexpected failure.

A lock-free 64-bit atomic stores record count in the high half and extra point count in the low half. Each writer checks both limits and claims one record and its extras together with a compare-and-swap. An accepted prefix `(m,e)` starts at byte `80m + 28e`. The next prefix advances exactly by the record size. All offsets have four-byte alignment. The largest in-range end is `80M + 28E ≤ 164M`. Retain the prior ceiling `M ≤ 26,188,792`. A failed reservation leaves both counts unchanged and returns no offset, so neither half passes its limit or wraps. Reset only after writers, readers and removal callbacks drain.

## Page accounting

Both generations together request `2 × (40P + 80M + 28E + 4 ceil_pow2(P) + 4 ceil_pow2(C))` bytes for records and buckets. The ARM64 probe checks two 96 B cache headers inside a 1,296 B physics system, up 32 B over separate stores and 64 B over shared. Charge that embedded increase once plus eight backing headers of 16 B. [Independent arithmetic](../../../test_m7_physics_queue.py) for P = M = C = 1,024 gives these lower bounds.

| Variant | Records and buckets | With headers and incremental world size | Pages |
|---|---:|---:|---:|
| Separate fixed slots | 434,176 B | 434,336 B | 27 |
| Packed, E = 6 | 262,480 B | 262,672 B | 17 |
| Packed, E = 3,072 | 434,176 B | 434,368 B | 27 |

At E = 289 the 17-page sum leaves 8 B. One more extra point exceeds it. Recheck allocator alignment, individual rounding, actual world high water, old generations and staging overlap. The table measures neither RSS nor spare physics budget. Solver scratch, tap and other reservations remain unchanged.

For this equal-size calculation require effective P = C = M between 4 and 8,521,760 inclusive. Jolt rounds P and C up to at least four and limits the 504 B constraint array to a 32-bit byte count. A larger independently configured M requires the [separate limits](../stores.md#admission-and-safety) and bucket counts for the actual P and C.

## Native checks

Run on macOS ARM64 with the [pinned local Jolt 5.7.0 archive](../README.md), Xcode tools, CMake 3.22+, Ninja, Git and Python 3.9+. The runner verifies the archive digest, builds in temporary directories and checks compiler flags and fused instructions. Omit `--time` to run only the native correctness controls. The Python tests require no archive.

```sh
python3 -ISB designs/tools/test_m7_physics_queue.py
python3 -ISB designs/tools/jolt/queue/packed/check.py --archive /path/to/jolt.tar.gz --time
```

The [bounds fixture](bounds.cpp) exercises 32 writers, near-limit offsets, both exhaustion orders, cache clearing, duplicate lookups and two 616 B round trips with zero through four points. It also checks a failed final CCD restore in a disposable manager. The old read store is cleared even after refusal. A separate two-sphere trial keeps contact through two zero-delta calls and sees exactly one removal across two positive idle steps. These native checks use test-only access to private fields. Restore and serialization are offline observations.

A fresh build with E capped at `3M` must match all 80 rows of the [separate queue trace](../separate.txt) except the queued and inline counts, including four-point saturation and forced reader pauses. The small E = 6 configuration does **not** admit those four-point loads. Each timed variant separately matches the pinned [sphere trajectories](../timing/README.md) byte for byte for 120 updates in serial and at widths 1, 2, 4 and 8.

## Host cost

These timings used the retired single-write version of `lifetime.patch`. Repeat them with the circular queue before using them for selection.

No capture of this table was kept, so nothing can check it.

The [runner](check.py) uses the existing solver benchmark with 64 or 1,024 moving spheres against one floor. The measured interval includes the entire Jolt Update. The three variants run in all six orders twice in fresh processes. Keep 96 timings per process after 24 warmups. Check the final state every time. Each percentage is the median paired change of 12 per-process means. Positive means slower. The table shows the last two clean builds on this shared Apple Clang 17 host. Background load, clock policy and thermals were uncontrolled.

| Contacts | Width | Packed vs shared | Packed vs separate |
|---:|---:|---:|---:|
| 64 | 1 | −0.73% / −1.95% | −0.71% / +0.65% |
| 64 | 2 | +5.53% / +8.09% | +2.84% / +1.88% |
| 64 | 4 | +5.06% / +5.79% | +1.42% / +0.54% |
| 64 | 8 | +3.02% / +4.28% | +0.18% / +0.13% |
| 1,024 | 1 | +0.85% / +1.94% | −2.36% / +0.64% |
| 1,024 | 2 | +4.97% / +10.54% | −4.57% / +0.95% |
| 1,024 | 4 | +7.89% / +10.51% | −0.46% / +0.46% |
| 1,024 | 8 | +7.64% / +9.18% | +4.71% / −1.60% |

At 1,024 spheres and width eight the pooled packed p95 was 477.42 / 459.58 µs, against 443.62 / 461.96 µs for separate slots. A first development run under concurrent compilation gave +7.49% against shared and +3.16% against separate for the same cell. These measurements support a memory tradeoff only. They do not establish a latency bound, race freedom, mixed-scene fit or target qualification. Retain the full four-point, release, rollback and platform gates.
