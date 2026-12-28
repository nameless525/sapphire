# D7 collision queues and cache limits

[Back to the physics contract](../../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#contact-admission) · [Cache layout](stores.md) · [Shared capture](shared.txt) · [Separate capture](separate.txt) · [ThreadSanitizer record](tsan.txt)

Run `python3 -ISB designs/tools/jolt/queue/check.py` from the workspace root to check the two archived outputs and the [memory orders](#memory-orders) of the ring. For a live test append `--archive /path/to/jolt.tar.gz --repeats 5`. Use the [pinned Jolt archive](https://codeload.github.com/jrouwe/JoltPhysics/tar.gz/cf16769bb0ede9c45d57d06068ff0689e9702f5c), macOS arm64, Xcode tools, Git, CMake and Ninja. The runner verifies the archive, extracts into temporary storage, builds both configurations with [the D7 floating-point profile](../probe.py), checks the final binaries and compares fresh processes with the captures: byte for byte except the queued and inline counts of `stress` and `miss` rows, which depend on the thread schedule. There it checks that the two counts add up to all pairs, that the queued total is at least one full queue for each producer, and that one worker always gives the same counts. The fixture itself checks the lower bound for each queue: the first `min(arrivals, L)` pairs of a queue with `L` slots must be queued. Add `--save DIR` to keep the last output of both configurations. A 30-second per-process limit bounds the scheduling fixtures.

## What the records show

[The fixture](queue.cpp) runs a real Jolt physics update. Both profiles apply [lock-free circular `std::atomic<uint64>` pair queues](lifetime.patch) and [test-only instrumentation](hooks.patch). The first uses Jolt’s shared cache. The second enables [separate stores](stores.patch). The hooks force specific job interleavings. Never ship them. `shared.txt` and `separate.txt` hold one run each of the circular queue with Jolt 5.7.0 (Apple M5, macOS 27.0.1, Apple Clang 17.0.0, 2026-12-22). The former captures of the retired single-write (linear-cap) queue had the same rows except the queued and inline counts. Each producer queued exactly `L = floor(Q / W)` pairs there, which is the lower bound of today: 128 queued and 8,064 inline at Q = 1,024 and width 8, 341 and 7,851 at width 3. No patch here builds that queue any more. Its model runs in [test_m7_physics.py](../../test_m7_physics.py). Worker widths include the caller. Compare full state bytes, sorted pair and callback identities and per-step coverage inside the process. The printed signature is a summary only.

| Record | Reading |
|---|---|
| `stress` | Width, hot or balanced producer load, queue depth, queued and inline counts, first-step contacts, peak allocator bytes and final signature. Each of 50 rows covers two collision steps and compares a forced schedule, normal scheduling and owner-only draining with a serial reference. This scene separately funds 8,192 pairs. |
| `profile` | Width, equal P/C/Q, collision steps, contacts, peak and signature. At width 8 the 128-slot shared cache instead emits `fragmented` with only 108 contacts, 110 cached pairs and error bits 3. Owner-only consumption forces eight contexts. A freer schedule can hide this failure. |
| `miss` | Width, queued, inline, cached pairs and signature. All 16 movers have 64 broadphase overlaps apiece and no exact contacts. At P=Q=1,024 this still consumes all 1,024 pairs. The single-write queue queued exactly ⌊1,024 / W⌋ of them, 128 at width 8. The circular queue queues at least that many. |
| `overflow` | Reject 8,192 arrivals on a 1,024-pair store. |
| `handoff` | Width, two pair counts, peak and signature. Pause a reader after copying one body, drain that queue and activate the next contact with a respawned producer before completing the stale read. The stale read must then lose its claim on the slot, in each step at widths 3 and 8. In step two the new neighbour touches the mover and a nearby static shape. |
| `split` | Shared capacity, requested contacts, serial and two-context counts, cached pairs, error bits. The first context takes just one four-point contact. Test both sides of the limit. |
| `contiguous` | Shared capacity, requests, serial count and errors with one cache context. |
| `isolated` | Separate capacity, forced split contacts, pairs and errors. All 128, 512 and 1,024 four-point pairs fit. |

The 89 and 80 rows have 76 identical lines. The allocator peak is from `TempAllocatorImpl` for this scene. Price persistent stores, workers, traces, saved state, bridge and scene-specific maxima separately. The records do not establish performance. Native qualification still needs replay, platform and full arena checks.

## Queued or inline

A producer runs a pair itself when its queue is full. That is correct at any share: the pair and contact sets and the final state do not change. The share depends on how fast the other workers drain the queue, so it is not a pass or fail value. Reuse of a slot cannot make it small in general. In the `even` rows every worker is a producer with 8,192 / W pairs of its own, and at Q = 1,024 all queues together hold 1,024 pairs until the first producer finishes. In the `hot` rows Jolt starts two find-collision jobs, because there is one batch of 16 bodies. It adds more only after the broadphase query of that batch. So only one other worker can drain the queue until the batch ends. In 20 runs on a loaded machine at Q = 1,024 and width 8, the inline share of the 8,192 pairs lay between 20% and 98% for `hot` and between 72% and 84% for `even`. A limit of 1.6% is therefore not a gate that this queue can meet. That figure is 128 / 8,192, the share that the single-write queue could **queue**.

## ThreadSanitizer

```sh
python3 -ISB designs/tools/jolt/queue/check.py --archive /path/to/jolt.tar.gz --tsan
```

This builds the library and the fixture with `-fsanitize=thread` and without suppressions. [tsan.txt](tsan.txt) is the record. The runner first compiles a small program with a known race and takes the first installed compiler that reports it. The runtime of Apple Clang 17 stops with a segmentation fault on macOS 27.0.1 even for an empty program, so the record uses Clang 21 of the Command Line Tools.

- The shared, separate and [striped](stripes/README.md) builds must match the captures above and give no report at all.
- [plain.patch](plain.patch) replaces the atomic slots with ordinary 64-bit values and changes nothing else. It must give reports, and each one must name the producer's `AddHit` and the consumer's copy. This is the race that stock Jolt excludes from instrumentation with `JPH_TSAN_NO_SANITIZE`, which `lifetime.patch` removes.
- The hooks use sequentially consistent atomics, which could hide a slot race. So [reuse.cpp](reuse.cpp) runs without any hook. It passes 8,192 pairs a step through queues of 4 slots, and every state must equal that of one thread. The atomic slots must give no report at widths 2, 3, 4 and 8. The slots of `plain.patch` must give a report in every run at widths 4 and 8. The race needs a producer and two other threads, so width 2 cannot show it.
- The [timing fixture](timing/bench.cpp) also runs without hooks, with 64 and 1,024 contacts at widths 2, 4 and 8. It shows equal states and no other race. It says nothing about the slots: `plain.patch` gives no report in it either.

ThreadSanitizer sees only the schedules that ran, and an atomic slot with a wrong value is not a data race. The identity checks of the hooked fixture cover the value: each processed pair must be a produced pair, exactly once. It cannot find a missing memory order either: with all index orders relaxed every one of these runs still passes.

## Memory orders

Two checks cover the orders. The live test runs [reuse.cpp](reuse.cpp) 100 times at width 8 without ThreadSanitizer. The ring must always give the state of one thread. [relaxed.patch](relaxed.patch) relaxes the orders of both indices and must fail in at least one run. On the Apple M5 (loaded machine, 2026-12-22) the ring passed 800 of 800 runs over widths 2, 3, 4 and 8, and the relaxed ring failed in 3, 4, 12 and 73 of 200 runs each. One relaxed order at a time, 400 runs at width 8 each: 56 failures without the producer's release store, 54 without the reader's acquire load, none for the other two. So this test shows two of the four orders, and it says nothing about x86-64, where the hardware gives these orders to every load and store.

[orders.py](orders.py) covers all four, and `check.py` always runs it. It reads them from `lifetime.patch` and from the shipping [pair-ring.patch](../patches/pair-ring.patch) and lists every execution that the C++20 memory model permits for two small rings: 1 slot with 3 pairs and 2 slots with 4 pairs. No winning reader may hold a wrong pair. It must find a right pair in some of them. Four orders are needed, and the check must find a wrong pair when any one of them is missing:

| Order | Without it a winning reader can hold |
|---|---|
| Producer stores the write index with release | an older value of the slot |
| Reader loads the write index with acquire | an older value of the slot |
| Reader claims with a releasing compare-and-swap | a later pair |
| Producer loads the read index with acquire | a later pair |

A patch with other queue accesses, or with accesses in another sequence, stops the check. The model is bounded. This argument covers every size: the index only grows within a step, so a compare-and-swap from `r` to `r + 1` succeeds once. The producer writes slot `r` again only after it has read an index above `r` with acquire order, and the winner's copy comes before its releasing compare-and-swap. So the winner cannot have copied the later value, and a reader that did copy it must lose.
