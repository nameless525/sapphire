# Sapphire Engine M7 — Jolt 5.7.0 C++17 & Rust FFI Suite (`jolt_v2`)

A native benchmark, determinism and rollback suite that links against upstream Jolt Physics `5.7.0` (`libJolt.a`) in the D7 deterministic profile.

**State of the evidence.** `J1`–`J6` ran against Jolt `5.7.0` (upstream commit `cf16769bb0ed` plus the four replay patches below) on 2026-12-22 on an Apple M5 (macOS, arm64) and passed. The whole output is in [`run-2026-12-22-arm64.json`](run-2026-12-22-arm64.json). Digests, byte counts and operation counts repeat from run to run. The times come from a loaded machine and are **not quotable**. x86-64 has not been run, so equality between CPU families is not shown. **`J6` needs four small patches of Jolt** ([why](#four-patches)); `run_jolt_v2.py` compiles the four patched files and links them before the stock `libJolt.a`. `J1`–`J5` run in the same program. Their digests are the same with and without the patches.

## Files

| File | Content |
|---|---|
| `jolt_v2_pure.h` | Layouts and rules that use no Jolt type: `QbvhWindow128`, `QbvhWindowTag24`, `CharVirtualState120`, `CharVirtualContact88`, `MoverSupportSoa8V2`, `FlatRoadTile16V2`, the floating-point mode, contact slabs and their merge, the 128 KiB lane continuation, group tap admission, inertia, wheel support, voxel octants |
| `jolt_v2_delta.h` | The codec of `DeltaSnapshotV2` format 3: byte code, pair-key code, character records, `DirtySet4096`. No Jolt type |
| `jolt_v2_points.h` | Restore image, scratch layout, the delta of one point, `DeltaRingV4`, `CRC-32C`. No Jolt type and no allocation |
| `jolt_v2_records.h` | Reads and writes the character records and checks them |
| `jolt_v2_recorder.h` | `SapphirePhysicsDeltaRecorder`: takes points of a `PhysicsSystem` and goes back to one. No allocation |
| `jolt_v2_scenes.h`, `jolt_v2_session.h` | Ten modelled scenes that follow the world rules; the networked session, the gate, the broadphase shake |
| `jolt_v2_abi.h` | The `extern "C"` contract with `jolt_v2_ffi.rs` |
| `jolt_v2_common.h` | Allocation guard, timers and Jolt ABI asserts |
| `jolt_v2_bench.cpp`, `jolt_v2_rollback.cpp` | `J1`–`J5` and `J6` against Jolt |
| `jolt_v2_points.cpp`, `run_points.py` | The long tests of the restore points, and the program that builds, runs and judges them |
| `jolt_v2_ffi.rs` | Driver, `J1` loops, report |
| `jolt_v2_pure_check.cpp`, `jolt_v2_ffi_check.cpp` | Check program for the three pure headers; stand-in bridge that tests the driver |
| `run-2026-12-22-arm64.json`, `run-points-2026-12-23-arm64.json` | Output of the two runs that this page quotes |

## Build & determinism profile

- **Upstream Jolt ABI:** `JPH_DOUBLE_PRECISION`, `JPH_CROSS_PLATFORM_DETERMINISTIC`, `JPH_OBJECT_LAYER_BITS=64`, `JPH_CACHE_LINE_SIZE=128`, `JPH_DEBUG_RENDERER=OFF`, stock `cNumSplits = 32`.
- **No fused operations:** CMake groups `"SHELL:-ffp-model=precise -ffp-contract=off"` so that it does not remove one flag as a duplicate; Rust compiles with `-C lto=off -C llvm-args=-fp-contract=off` (and `-C target-feature=-fma` on `x86_64`). `run_jolt_v2.py` disassembles every object and `libJolt.a` with the opcode table in `../fp_gate/fused.py`, and looks for `fma` helper calls with `objdump -r` and `nm -u`. Both scans must first find a compiled control that contains one fused opcode and one `fma` call.
- **FFI boundary:** the bridge compiles with `-fno-lto` and `__attribute__((noinline))` on every `extern "C"` entry point; `jolt_v2_ffi.rs` compiles with `-C lto=off` and `#[inline(never)]`.
- **Floating-point mode:** the calling thread saves and restores control and status registers (`FPCR` and `FPSR`, or `MXCSR`). Each `JobSystemThreadPool` worker enters the same mode in its thread-init callback. `J2` first puts each worker in a wrong mode (flush to zero, round up), counts the entries, and reads the mode back in every contact callback of the solve.
- **Allocations:** Jolt's five allocation hooks and global `operator new` are counted while the guard is armed. Jolt requests of at most 64 KiB are served from 32 pre-committed slots. The report says "0 backing heap allocations, N served from the arena"; N is not zero.
- **Workspace:** all compilation happens in `--build-dir` or a temporary directory.

## Correctness and savings

`passed`, `all_passed` and the exit code mean correctness only (0 correct, 1 correctness failure, 2 bad argument). The 70% target gives each row a label and never fails a run: "meets target" when the smallest cut of time, work and memory reaches it, "below target" when it does not, and "no fair baseline" for a synthetic baseline.

| ID | Workload | Baseline | Candidate | What must hold |
|---|---|---|---|---|
| `J1` | `rust_cpp_ffi_mirror_bulk` | `standard`: one locked `BodyInterface` call per body, 1,024 bodies | `AddBodiesPrepare`/`AddBodiesFinalize`, one SoA commit, one dirty export of the bodies active before or after the step | Both mirrors equal, bit for bit, on every tick until all bodies sleep; equal `SaveState`; one skipped row is noticed. **Elapsed time, export only**: no step is timed. The ring is extra memory (69,632 B beside a 65,536 B mirror) |
| `J2` | `mt_determinism_bodypair_queue` | `standard`: one vector per worker, one merge, `std::sort` | `alignas(128)` worker slabs, LSD radix merge in fixed buffers, ties ordered by the four full IDs | The hash of the whole `SaveState` is equal after every one of 1,000 ticks, and the last state byte for byte, for `W in {1,2,3,4,8}`. The pile is awake in all 1,000 ticks and has an island of 128 or more contacts, which Jolt splits, in 980; one start velocity off by one bit is noticed; no contact callback runs outside the D7 floating-point mode. Whole contact records equal to a locked listener; a corrupted record is noticed; a full slab or a 17th thread fails the step. **Elapsed time.** The circular `BodyPair` ring is not part of this suite; its tests are in `../jolt/queue/` |
| `J3` | `batched_query_window_road` | `standard`: locked `NarrowPhaseQuery::CastRay`, one broadphase layer, 1,024 probes and 256 wheels at 45 km | Static windows with `handle_gen`, `epoch`, `query_mask` and `exclusion_hash` checks, `TransformedShape::CastRay` on the leaves, certified `FlatRoadTile16V2`; the moving layer is always queried | Distances within `1e-4 m` of Jolt and, for 204 free wheels, of an independent `f64` formula (`h_cyl / n_y`): `6.08e-5 m` each. The same formula with the hub position rounded to `f32` is `8.05e-4 m` off and is noticed. Each wrong tag field and a ninth leaf take the BVH path; without the moving query the wheels sink into the boxes and the check fails |
| `J4` | `character_virtual_2tier_pooled` | `synthetic`: 128 `ExtendedUpdate` movers | 32 `ExtendedUpdate` movers in both arms; 96 on support planes from ray queries on an uneven mesh, with a fallback to `ExtendedUpdate` | Positions within `2e-3 m` (worst `3.3e-6 m`); clearance (`safe_radius - radius - skin`), epoch and flags each force the fallback. This is a **smaller simulation, not a faster controller**; the report splits the parts. The stock `CharacterVirtual` of this suite does not use the bounded contact span; see "Contact memory" |
| `J5` | `m9_destruction_bs2_swap` | `standard`: full compound and voxel mesh rebuild | `ModifyShapes`, `RemoveShape` and `AdjustCenterOfMass` in place, summed inertia about the new centre of mass with `I_min >= 0.25 * I_max`, `SetInverseInertia(diagonal, rotation)`, one octant box swap | Rays and points agree in both worlds over all eight octants; centre of mass and inertia agree with `GetMassProperties()` and with the body that Jolt rebuilt, for props with off-diagonal terms; four columns reach the floor; a box in the wrong corner and a lost rotation are noticed. `DEBRIS x DEBRIS` is off in both arms |
| `J6` | `group_world_and_rollback_equiv` | `standard`: full `SaveState` copy | A restore image at the newest point and reverse deltas of format 3 behind it, restored from ring and image bytes alone | Group scratch at most 524,288 B (ragdoll floor `0.500001 * I_max`); the 95 limb contacts of the group are admitted and 17 more props (258 records) are refused with the world unchanged; every character record equals the controller and a restored twin (see "Character records"); a pending force and a pending torque are refused; full `SaveState`, `CharacterVirtual::SaveState` and gameplay bytes equal at `K`, `K+1`, `K+60` for `M in {1,4,8}`, with a limb chain, a vehicle, turned characters that stand on a ramp, a body that falls asleep in the first speculative tick and one that falls asleep in the replay, and again with 24 more bodies awake in every tick; a delta one byte over its limit is refused and changes nothing; a flipped bit in the pool or the image stops the restore before it writes; ten scenes as sessions, each equal to the run without prediction in every tick and never without a predicted tick; seven controls of the session are seen |

## Contact memory

- **Lane span.** The span has places for 256 contacts (40,960 B). The span lies inside the 128 KiB continuation that each lane already has, at byte 15,360, above the `MoveShape` spill. Spill and span take 56,320 B and leave 74,752 B for nested queries, so the span adds no page. One RAII guard takes and returns it; a second take on the same lane is an error. Entry 257 is refused, and the controller keeps its last legal position.
- **High-water mark, measured.** One `ExtendedUpdate` of the stock controller takes up to **126,080 B** from its `TempAllocator`, more than the 80,896 B that the layout holds for `MoveShape`. `MoveShape` alone takes at most 80,736 B, by the block sizes in the source. With the 64 KiB hot prefix, the 15,360 B spill and the span, the lane reaches **101,504 of 131,072 B**. It fits, with 29,568 B left.
- **Dearest path.** `WalkStairs` calls `MoveToContact`, which still holds its contact list while `UpdateSupportingContact` copies it and builds two constraints for each steep contact. `WalkStairs` also holds one normal for each contact that was active before the step. `J4` reaches it with a 0.30 m step whose 60 degree edge is cut into 150 strips, with hit reduction off. `StickToFloor` calls `MoveToContact` too, but holds no normals: a support that goes away above a steep funnel of 360 triangles takes 121,984 B.
- **Ceiling.** The block sizes in `CharacterVirtual.cpp` allow at most 126,080 B with 256 contacts, and `J4` reaches it. `J4` fails when a move takes more than this. It also covers stairs of 0.20 m and a funnel of 40 degrees, and runs each scene with and without hit reduction.
- **Contact limit.** Every controller that uses the span sets `mMaxNumHits = 255`, and `J4` and `J6` fail for a character with a higher limit. `MoveToContact` reserves `mMaxNumHits + 1` and appends the contact it moved to when the query did not return it, so a move can hold 256 contacts. A query with 254 or 255 hits is accepted and one with 256 hits is refused. With Jolt's default of 256 a legal move could need place 257. `J4` reaches 256 contacts only in moves that are refused, because one of their queries finds 256 hits. They need the scratch above too. An accepted move of `J4` holds at most 255. [character_test](../jolt/patches/character_test.cpp) shows the accepted case with 256: 255 hits and the contact of `MoveToContact`.
- **Stored contacts.** A Tier-1 mover keeps at most 16 contacts: 81,920 B for 32 movers. The stock controller of this suite does not do this. The [patch prototype](../jolt/patches/README.md) does. The [first package that builds on the controller](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#jolt-controller) builds the product patch.
- **Group impulse tap.** The tap has 256 records per collision step. Admission sums a point bound over the explicit contacts of the group (1 if either leaf is a sphere, 2 if either is a capsule or tapered capsule, else 4) and refuses more than 256 with `{needed, limit: 256}` before anything changes.

## Restore points

The suite implements the restore points of [D40](../../subsystems/05-ux-studio-and-liveops/m7-d40-desktop-scaling-coop-liveops.md#restore-points) as they are written there: ring entry, body rows, pose records, pair-key code, byte code, pace and errors. This is a kit prototype. The engine has no such code yet.

- **Memory.** The session leases the image, both parts of the pool and the phase overlay before the first tick. Each tier has the sizes of D40 and the [limits of D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#world-limits): 512, 768 and 4,096 bodies. The recorder allocates nothing; `J6` counts that. Jolt allocates short arrays inside `SaveState` and `RestoreState`, and the report counts those as served from the arena.
- **What a world must do.** `RuledWorld` in `jolt_v2_scenes.h` shows it: restore a 17 B `Global` stream into a new world, call `ResetSleepTimer` for every body that fell asleep and still exists, and name a sleeping body before gameplay moves it or changes its `allow_sleeping`. A tick that adds or removes a body or a constraint runs on confirmed input and drops the image.
- **What a restore checks.** Checksums and chain, every rule of the code, a live body for each slot, both stream walks and every gameplay record. Only then does it write. The header of the image is under its checksum too, without the pose count. The slot mask is not; it must name exactly the bodies of the rows and of the pose records.
- **Two rules of the pair-key code** go beyond the byte code: a run of equal pairs may not be split, and a pair with the tag "differs" must differ. So each delta has exactly one code.
- **A pending force or torque** at the tick boundary is refused, and `J6` checks both. Jolt's `SaveBodyState` holds force, torque and the sleep test (an `f64` offset, three spheres, a timer and a flag: 77 B). A body row leaves out the force and the torque.
- **Update errors.** Any error of `PhysicsSystem::Update` fails the run.
- **Sleeping bodies cost no contacts.** Jolt drops the contacts of a body from its cache in the step after it fell asleep, also those between two sleeping bodies. They come back when it wakes. In a world of 768 bodies, a pen of 200 crates with 500 sleeping bodies stays inside `C = P = 1,024`; when the 500 wake at once, it does not. So a scene budget must count the bodies that can be awake together.
- **New wheels.** Jolt's `Wheel` has no initial contact position, normal and lateral axis, and `SaveState` writes them until the wheel first touches something. Two peers could then have different state bytes for the same car. `clear_new_wheels` in `jolt_v2_records.h` sets them to zero once, when the vehicle is made.

### Four patches

A restore does not shrink the boxes of the broadphase tree, so a later query can report more bodies and in another order. In stock Jolt that order can decide which of two equal hits wins. The patches `character-tie`, `query-bounds`, `wheel-tie` and `ccd-tie` in [`../jolt/patches`](../jolt/patches/README.md) remove this for characters, wheels and continuous collision. Every other query needs its own [tie rule](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#collector-ties). The digest scene of that folder has no such tie and gives the same state with and without them.

`run_points.py` shows the need in two ways:

- **A point at every tick**: 696 of 1,680 sessions differ with stock Jolt and none with the patches. 452 of them have wheels on plates of equal height, 240 have continuous collision, 4 are vehicle crashes and loose heaps.
- **Another tree in every tick**: the same steps run on a tree that is built again or widened. No rollback is needed for this test. With stock Jolt 408 of 1,400 worlds differ, and each build without one of the patches differs too: 21 without `character-tie`, 1 without `query-bounds`, 198 without `wheel-tie` and 200 without `ccd-tie`. With all four none does. The control for `query-bounds` rests on one seed: the fight with seed 89 differs at tick 6, and no other of 6,000 seeds does, so 1 of 7,300 worlds differs in all. `--quick` runs this seed and its neighbours. [query_bounds_test](../jolt/patches/query_bounds_test.cpp) covers the patch directly.

## Character records

A wrong field order that the reader and the writer share gives every byte back, so a restore cannot show it. `J6` therefore checks each character record in three ways, 17,520 times:

- The record equals the getters of `CharacterVirtual` and the entries of `GetActiveContacts()` that had a collision, bit for bit. The last delta time has no getter; only the saved bytes are compared.
- A second controller, restored from the record, equals the record in the same way and saves the same bytes.
- Every field that Jolt saves takes at least two values over the run, except "had collision", which is always true in a saved contact. A field that never changes fails `J6`, because its loss would not show.

Six of the ten characters are there for this: one rides a platform that moves and turns, one walks into a sensor at half the time step, one stands on another, one meets more hits than it may keep and is dropped onto triangles that Jolt's hit reduction removed, and one pushes against a wall that may not push back, beside a body that its listener rejects. Jolt does not save a contact that the listener rejects, so a record never holds one. A saved contact with the discarded flag is a sensor.

Not covered: the back-facing flag, which the stock stream does not have, and the ground source, which the stock stream does not name. The suite derives it: a body, a peer when there is no ground body and the state is not "in air", else none.

## Sizes

Ten scenes as sessions in `J6`. The inputs of the other players come five ticks late.

| Scene | Awake | Pairs | Delta, median / largest B | Ticks between points | Pool B | Image B | Overlay B |
|---|---:|---:|---:|---:|---:|---:|---:|
| Fight | 24 | 25 | 1,979 / 8,585 | 1 | 40,756 | 13,480 | 59,955 |
| Rubble collapse, 32 pieces | 32 | 105 | 3,800 / 11,452 | 1 | 48,999 | 15,280 | 43,290 |
| Fight and collapse, 32 | 56 | 119 | 7,711 / 15,595 | 1 | 74,557 | 25,588 | 85,347 |
| Vehicle crash | 41 | 172 | 10,190 / 20,745 | 1 | 94,082 | 27,192 | 74,391 |
| Chains, motors, joints | 47 | 72 | 8,156 / 11,165 | 1 | 57,339 | 19,232 | 56,393 |
| Mobile peak in loose heaps | 200 | 164 | 30,257 / 42,235 | 1 | 177,583 | 60,328 | 158,331 |
| Dense pen | 200 | 907 | 120,193 / 126,562 | 3 | 270,466 | 147,608 | 418,400 |
| Rubble collapse, 128 pieces | 128 | 717 | 24,737 / 69,434 | 1 | 244,557 | 80,080 | 215,529 |
| Fight and collapse, 128 | 152 | 752 | 29,062 / 68,054 | 1 | 282,992 | 95,050 | 266,127 |
| Dense pen, desktop | 1,212 | 4,405 | 465,945 / 626,989 | 3 | 1,258,759 | 679,928 | 1,805,780 |

- These are the deltas that the session made, also between points two or three ticks apart. The table of D40 has the delta of one tick over the awake ticks of the undisturbed scene, from the part `sizes` of `run_points.py`.
- **The contacts decide, not the bodies.** The same 200 crates need 60,328 B in loose heaps and 147,608 B in one pen.
- **Pairs are matched by key.** At equal offsets one new pair shifts every later one. In the vehicle crash the largest delta is 20,745 B by key and 27,909 B at equal offsets.
- Bytes in use in `J6` for eight predicted ticks: 173,411 B against 737,400 B for eight full states. The report also times one point against one `SaveState`, but on a loaded machine that share changes a lot from run to run.
- The blocks that a session leases are larger: 344,064 + 344,064 B on `ML`, beside the shared overlay.

## Checks without Jolt

```sh
python3 -ISB designs/tools/test_m7_jolt_v2.py
```

This checks the source contracts, builds and runs `jolt_v2_pure_check.cpp`, and builds `jolt_v2_ffi.rs` with the stand-in bridge to test the mirror control, labels, JSON and exit codes. The numbers of the stand-in bridge are not results.

The numbers of a kept run are tested against D40 there too.

## Run against Jolt

Build Jolt `5.7.0` in the profile above, then name its source and library. There is no default path.

```sh
python3 -ISB designs/tools/jolt_v2/run_jolt_v2.py \
  --jolt-src /path/to/JoltPhysics --jolt-lib /path/to/libJolt.a --out /path/to/jolt_v2.json

SAPPHIRE_JOLT_SRC=/path/to/JoltPhysics SAPPHIRE_JOLT_LIB=/path/to/libJolt.a \
  python3 -ISB designs/tools/test_m7_jolt_v2.py --native
```

`run_points.py` has the long tests. Without a name it runs all parts, which takes minutes. `--quick` runs a selection of each part, and `--native` above does the same.

```sh
python3 designs/tools/jolt_v2/run_points.py --quick                 # with the two variables, or --jolt-src and --jolt-lib
python3 designs/tools/jolt_v2/run_points.py gate shake --jobs 3     # one or more parts
python3 designs/tools/jolt_v2/run_points.py --out /path/to/points.json
```

| Part | What it shows |
|---|---|
| `gate` | 18 scene ticks, 21 cases each (points 1 to 4 ticks apart or none; 1, 4 or 8 predicted ticks; a base up to 2 ticks before `K`), on 1, 2, 3, 4 and 8 workers, twice: 3,780 of 3,780 equal at `K`, `K+1` and `K+60`. At product sizes 375 of 378 are equal and 3 are refused because the dense pen does not fit the pool |
| `sessions`, `jitter`, `workers` | Every scene with inputs 3 to 8 ticks late; 16 input sets that also come up to 2 ticks later; the same bytes at every worker count |
| `special` | Full worlds, dense pens on `ML`, `MH` and desktop beside bodies that sleep, wake or are pushed in every tick, 400 to 3,500 bodies that wake at once, sleepers that are moved, moved and woken in one call, or change their flag, continuous collision with a listener, a fracture |
| `overflow`, `limit` | A gameplay log one record over 10,240 B is undone and the session stays exact. A pen of 350 crates, or of 200 while 500 more bodies wake, passes `C = P = 1,024` and `Update` must report it; 300 crates fit, and so do 200 with 500 sleeping bodies. With an overlay or an image far below the size of a tier the session waits and stays exact |
| `controls` | Eleven cases, each with one rule left out and each seen: pose records, gameplay log, a flipped bit, stale contacts (in two scenes), a sleeper that is moved, or moved and woken in one call, without its pose record, the live `allow_sleeping`, a kept overflow, the previous step time, the small pool |
| `patches`, `shake` | See "Four patches" |
| `flips` | 3,459,648 bits of the delta, the logs, the ring entries and the image, one at a time: all refused before a write. With the checksums made again for each damage the decoder stands alone: 83,828 refused, 269,410 give another state, which the digest of the tick shows, 91,840 change nothing that Jolt saves, and none crashes |
| `refusals` | An image with one wrong value and right checksums, 23 cases in each of four states: dead bodies, pair order, point counts, stream lengths, constraint count and index, slots, character records. Each case breaks one check of `can_write()`, and the restore must stop before it writes. The undamaged image must restore |
| `sizes` | The delta over 1 to 8 ticks, and with the contacts at equal offsets |

Keep the whole JSON next to this file when a run is quoted in a document; `--note` stores the machine, date and Jolt commit in it. `--only J2` runs one workload.

**Sanitizers.** `--sanitize address` (AddressSanitizer with UndefinedBehaviorSanitizer) and `--sanitize thread` need a `libJolt.a` built with the same `-fsanitize` flags (`-DCMAKE_CXX_FLAGS=...` and the target `Jolt` of this `CMakeLists.txt`). Set `CXX` to another clang and `SDKROOT` to its SDK when the default runtime does not work: the one in Apple clang 17 hangs or crashes on macOS 27 before `main()`. The runner therefore first checks that a clean program finishes and that a program with a fault is reported. Only the requested bytes of the suite's own arena and temporary stack are valid under AddressSanitizer.

On 2026-12-22, with Homebrew clang 23.1.4 on the same M5: `J1`–`J6` under AddressSanitizer and UndefinedBehaviorSanitizer, and `J2` under ThreadSanitizer, passed with no report. Every workload digest equals the release build, which Apple clang 17 compiled. Ten sessions, two gates and two damage runs of `jolt_v2_points.cpp`, built the same way by hand, gave no report either. `J6` has not been run under ThreadSanitizer.
