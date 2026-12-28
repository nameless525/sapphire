# Jolt on the D1 query step

**Early evidence only.** Jolt 5.7.0 ran the [D1 whole step](../../m7-acceptance.md#query-bench) on one Apple M5 on 27 December 2026. It qualifies nothing. The [result and its limits](../../m7-optimization.md#jolt-query) are in the optimization record.

## Files

| File | Contents |
|---|---|
| [time-1.txt](time-1.txt), [time-2.txt](time-2.txt) | Two runs at 18:41 and 18:42. Seven rounds of 2,000 steps for each arm and crowd, as round percentiles in ns, then medians in µs. |
| [split-1.txt](split-1.txt), [split-2.txt](split-2.txt) | Mean time by operation in the same two runs. |
| [answers.txt](answers.txt) | Seven scripts of 2,200 steps in lockstep. Lists every kind of difference between the two libraries. |
| [sources.sha256](sources.sha256) | SHA-256 of the 25 source and build files of the benchmark. |

The benchmark's code is not in this kit. The SHA-256 of [sources.sha256](sources.sha256) is `4bb273701d9c21529f841132d51187b30049da39a72430a124e3feaa3bda390d`. The files were hashed ten minutes after the runs. All of them are older than the executable. The raw samples were not kept here, so the percentiles cannot be recomputed from this folder.

## Setup

- **Control.** `parry` is the engine's own `PhysicsWorld` with parry3d 0.31.1. Its physics code is the same as at [`f8ab0a9e`](../../m7-architecture.md#m6-repairs).
- **Jolt.** `jolt` is the engine's mover ported to Jolt's queries. `jolt-cv` moves with Jolt's `CharacterVirtual` instead. That is another mover and not equal work.
- **Build.** Jolt commit `cf16769bb0ed` in the [D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) profile: double precision, cross-platform deterministic, 64-bit object layers and no fused operations. It has the four [tie patches](../jolt/patches/README.md) `ccd-tie`, `character-tie`, `query-bounds` and `wheel-tie`. It does not have `broadphase-reserve`. Rust 1.99.0, Apple clang 17.0.0, CMake 4.1.2.
- **Equal work.** Before each step, outside the stopwatch, both arms put the moving bodies where the engine has them. Boxes keep sharp corners. Each Jolt step ends with `PhysicsSystem::Update`.
- **Host.** macOS 27.0.1, load average about 4. Clock rate and temperature were not controlled. The clock ticks every 42 ns.
