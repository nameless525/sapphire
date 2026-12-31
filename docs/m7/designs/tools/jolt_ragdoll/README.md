# Jolt ragdolls beside the engine's

**Early evidence only.** Jolt 5.7.0 ran the falls of the engine's own `ragdoll_bench` on one Apple M5 on 27 December 2026. It qualifies nothing and is not [D2](../../m7-acceptance.md#spike-gates): no mattress, no grip and no 19-body ragdoll. The [result and its limits](../../m7-optimization.md#jolt-ragdolls) are in the optimization record.

## Files

| File | Contents |
|---|---|
| [time-1.txt](time-1.txt), [time-2.txt](time-2.txt) | Two timing runs of nine rounds. A frame is the step and its pose written. |
| [quality.txt](quality.txt) | 240 seeded falls at each of three frame rates, on flat ground, a step, a wall and a slope. |
| [pile.txt](pile.txt) | Six ragdolls dropped in a pile. |
| [checks.txt](checks.txt) | 65 checks of both arms and of the measurements. |
| [sources.sha256](sources.sha256) | SHA-256 of the benchmark's source and build files. |

The benchmark's code is not in this kit. The SHA-256 of [sources.sha256](sources.sha256) is `a54e6184984cfa0110da33b081e1a82d8f900cd5170c332772415434086ecb3a`.

## Setup

- **Control.** `xpbd-high`, `xpbd-low` and `xpbd-mobile` are the engine's own `Ragdoll` of that day, which has gone since, at Desktop-High, Desktop-Low and mobile quality. Every body matches `ragdoll_bench` to the bit. The ragdoll code is the same as at [`f8ab0a9e`](../../m7-architecture.md#m6-repairs).
- **Jolt.** The same 14 bodies, masses, inertias, joint frames, limits and starts, in Jolt's own ragdoll classes, on one thread in the [D7](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md) profile. `jolt` takes one collision step every 1/60 s and `jolt-2` two.
- **Names.** `+all` sweeps limbs (`LinearCast`), allows 5 mm of overlap in place of 20 and adds the engine's rules for coming to rest. `jolt-self` has limbs that meet each other.
- **Not equal.** Jolt has one friction number, reads twist another way at a large swing, and takes its steps by the frame's length where the engine takes more when a body is fast.
- **Host.** macOS 27.0.1, load average about 4. Clock rate and temperature were not controlled.
