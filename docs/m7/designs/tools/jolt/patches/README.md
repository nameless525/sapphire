# D7 patch prototypes

Fourteen small patches for Jolt 5.7.0 (commit `cf16769bb0ede9c45d57d06068ff0689e9702f5c`), each with a test. They show which parts of the [D7 patches](../../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#41-core--dual-shell-policy) work as written. **This is a kit prototype. D1 and D3 still build the product patch**, its lock file and its Rust bindings.

Each patch applies alone to the pinned source, and all fourteen apply in the order of the table. With a patch in place but not turned on, the scene in [digest.cpp](digest.cpp) gives the same state as stock after every one of 1,000 ticks, with 1 to 8 workers. The scene has no exact tie, so this holds for the four tie patches too, which are always on.

| Patch | Files | Lines | Turned on by | Test |
|---|---:|---:|---|---|
| [crush-load](crush-load.patch) | 2 | +6 −0 | [crush_load.h](crush_load.h) | [crush_test](crush_test.cpp) |
| [manifold-key](manifold-key.patch) | 2 | +21 −3 | `PhysicsSystem::SetManifoldKeyFunction` | [manifold_key_test](manifold_key_test.cpp) |
| [group-tap](group-tap.patch) | 3 | +41 −0 | `PhysicsSystem::SetSolvedContactTap` with [group_tap.h](group_tap.h) | [group_tap_test](group_tap_test.cpp) |
| [restore-preflight](restore-preflight.patch) | 4 | +57 −1 | `CanRestoreContacts`, before `RestoreState` | [restore_test](restore_test.cpp) |
| [contact-identity](contact-identity.patch) | 6 | +83 −2 | `PhysicsSettings::mForgetInvalidatedContacts` | [identity_test](identity_test.cpp) |
| [lean-state](lean-state.patch) | 2 | +4 −0 | always | [lean_test](lean_test.cpp) |
| [velocity-flush](velocity-flush.patch) | 3 | +11 −4 | `JPH_VELOCITY_FLUSH` | [flush_test](flush_test.cpp) |
| [broadphase-reserve](broadphase-reserve.patch) | 6 | +84 −13 | `JPH_BROADPHASE_RESERVE` | [broadphase_test](broadphase_test.cpp) |
| [pair-ring](pair-ring.patch) | 2 | +34 −16 | always | [ring_test](ring_test.cpp) |
| [character-span](character-span.patch) | 2 | +244 −18 | `CharacterVirtual::ContactScope` | [character_test](character_test.cpp) |
| [character-tie](character-tie.patch) | 1 | +7 −2 | always | [character_tie_test](character_tie_test.cpp) |
| [query-bounds](query-bounds.patch) | 1 | +42 −8 | always | [query_bounds_test](query_bounds_test.cpp) |
| [wheel-tie](wheel-tie.patch) | 1 | +24 −8 | always | [wheel_tie_test](wheel_tie_test.cpp) |
| [ccd-tie](ccd-tie.patch) | 1 | +19 −7 | always | [ccd_tie_test](ccd_tie_test.cpp) |

`lean-state` adds two fields to the saved vehicle, so the vehicle bytes differ from stock. `velocity-flush` changes results when it is on. Both need new reference digests. The four tie patches change the result only at an exact tie or where a box was cut too early, so a scene that has one needs a new digest too. `contact-identity` saves the marked bodies when it is on, so save and restore with the same setting.

## Run

```sh
python3 check.py                                  # sizes in this file against the patches
python3 check.py --archive JoltPhysics.tar.gz     # build and test everything, D7 profile
python3 check.py --archive JoltPhysics.tar.gz --mutants
python3 check.py --archive JoltPhysics.tar.gz --tsan
python3 check.py --archive JoltPhysics.tar.gz --unit-tests
```

`--source` takes an unpacked copy instead of the archive and `--only <patch>` limits the run. Stock must fail the rollback tests of `restore-preflight` and `lean-state` and the tests of the four tie patches, and without its suppression must give a ThreadSanitizer report. `--mutants` puts 22 faults into the patches, one at a time, and the tests must find each. These are the negative controls.

## What the tests found

Apple M5, macOS, arm64, 2026-12-22. x86-64 has not been run.

- **Crush load.** The reader needs read access only, no change to the solver. An intact prop can be static and is then never awake, so "awake destructible body" misses it. The candidate is a destructible body in a cached pair that has a manifold. Hits found by continuous collision have no contact points and give no record. Sensors are skipped.
- **Manifold key.** A material key alone merges two chunks of one material. The key must hold the chunk too. The reduced collector keeps 32 manifolds, so 36 different tiles under one plate lose four.
- **Group tap.** Every solved manifold arrives once, with large island splitting on or off. 256 points are accepted and 257 refused. Jolt gives each admitted constraint a dense index, but its order depends on the threads, and the solver lists hold only the byte offset when the impulses are stored. So the tap uses the index of the leaf contact.
- **Restore preflight.** The saved stream has no totals at its start, and the bodies are restored before the contacts. The caller must know the totals, from one walk over the stream or stored beside it, and check them before `PhysicsSystem::RestoreState`.
- **Contact identity.** In stock, the mark of `InvalidateContactCache` survives `RestoreState`, and a mark that is pending at `SaveState` is not saved. Both change the replay. The patch saves the pending marks with the contacts, sets them again and clears every other mark. The caller must put the old shape back before `RestoreState`, because the restore drops the mark that this makes.
- **Order of the calls.** The added and removed calls of one pair can come in either order in one update. After a swap the added call of the new contact comes first and the removed call of the old one last, both with the same native key. A pair that parts and meets again in two collision steps gives removed, then added. A listener with a set loses the swapped pair, a listener that counts does not. With two collision steps a contact that is added in the first can be removed in the second, so a removed call belongs to the oldest open contact of its key and not always to the identity from before the swap. [D8](../../../subsystems/01-character-and-physics/m7-d8-ananta-world-physics.md#contact-count-rule) has the rule.
- **Velocity flush.** NaN must pass through, or the filter hides an error. Without the flush the test counts subnormal velocities of rigid bodies, soft body vertices and rods.
- **Node reserve.** 200 updates of a full world make no allocation. A batch of 100 bodies still makes one. No fixed pool covers unlimited single additions between two updates: a full tree takes 702 remove and add pairs at 64 bodies and 5,118 at 1,024, and the next pair aborts. The pool is `2 × max_bodies` nodes, rounded up to pages of 256. The caller needs a limit.
- **Pair ring.** No ThreadSanitizer report. Producers fill the ring faster than it drains: with 15,721 pairs a tick and `Q = 1,024`, 93 to 95% are handled inline, with `Q = 16,384` 14 to 28%. The share depends on the thread schedule. The results do not.
- **Character span.** Set `mMaxNumHits = 255`, because the default of 256 leaves no place for the contact that `MoveToContact` can add. 254 and 255 contacts are accepted and a query with 256 hits is refused. After a full query the added contact takes the last of the 256 places, which is legal. A character with a limit of 256 is refused at the start of the scope. A refusal stays set for the whole step. A refused step may already have pushed a body, so the caller must drop the whole step. With more than 16 resting contacts, the trimmed ones are reported as removed and added again. The ground contact stays even if it is the shallowest. `SetRestingContactStorage` refuses storage that is too small for the present contacts. A state with more contacts than the storage makes every later scope fail until a state that fits is restored. The listener map takes another 21,520 B per lane for 512 contacts.

- **Order of the broadphase.** A restore puts back the bodies, not the boxes of the tree. A later query can then report more bodies and in another order, and in stock Jolt that order can pick the winner of a tie. This is a difference after a rollback, not between worker counts. The four patches remove this for characters, wheels and continuous collision:
  - `character-tie`, `wheel-tie` and `ccd-tie`: of two hits at the same fraction the lower (body, sub-shape) wins, for characters, all three wheel testers and continuous collision.
  - A cast must not stop too early either, or the equal hit never arrives. The wheel casts keep `1e-4` of room in the early-out fraction. Continuous collision does not prune by the box at all, because a cast against a rounded shape can report a hit well before the two boxes touch.
  - `query-bounds`: `CollideShape`, `CastShape` and the `CastRay` with a collector test the exact bounds of each reported body again, and the two shape queries widen their query box on each axis by 1 mm plus 2^-21 of its largest coordinate, because 1 mm alone is less than one `f32` step from 16,384 m on. A `CastRay` that returns only the closest hit is not changed. None of these orders equal hits: at the common corner of four tiles each returns any of the four, depending on the tree. The caller needs its own [tie rule](../../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#collector-ties).
- **How often a tie matters.** The long tests are in [run_points.py](../../jolt_v2/run_points.py). With a point at every tick 696 of 1,680 sessions of stock Jolt end in another state, and none with the four patches. Each build without one of the patches fails there as well; the README of [jolt_v2](../../jolt_v2/README.md#four-patches) has the counts.

Jolt's own 639 unit tests pass with asserts off on stock, with all patches in place, and with the velocity flush and the broadphase reserve on. With `mForgetInvalidatedContacts` on, exactly one fails, `TestSwitchUseManifoldReduction`: it expects a persisted contact after `InvalidateContactCache`, and the patch reports a new one. `--unit-tests` requires that failure. The manifold key, the tap and the contact scope have no default that turns them on, so the unit tests run without them.

With asserts on, the last run gave the same results. Earlier runs sometimes failed on a loaded machine: 6 of 38 on stock, 1 of 3 with all patches in place and 3 of 37 with the flush and the reserve on. Every recorded message is `No jobs available!` in `PhysicsDeterminismTests`, where the test pool holds 2,048 jobs. The message of one failure with the flush and the reserve on was not kept. `--unit-tests` returns 1 for such a run, so read the message before you repeat it.

## Specified, not built

No prototype covers these parts. The package that builds one must pass its test.

| Part | Test to pass |
|---|---|
| Contact store of 40 + 80 + 28 bytes | The digest scene is equal to stock at 1 to 8 workers. The last pair, manifold and extra point of each pool are accepted and the next is refused. Compounds, continuous-collision keys, save and restore are covered. No ThreadSanitizer report. |
| Soft to soft hook of patch (c) | Two soft props press on each other: total momentum stays within the authored tolerance and the state is equal at 1 to 8 workers. With the hook off, the state is equal to stock. |
| Deterministic tree partitioning | Bodies with equal centers and with far outliers, added in different orders, give the same tree and never exceed the depth of the stacks. |
| Stack guards | In a release build, entry 32 of the build stack and entry 128 of the abort stack are accepted. The next entry is refused and no memory outside the stack changes. |
| Controller ties | Contacts with equal depth and fraction on two bodies, and on two sub-shapes of one body, give the same move and the same contact order for each order of body creation and with an untouched third body. |
