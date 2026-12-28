# ARM64 interpolation and rotation

For the [first shipping build](../../m7-plan.md#first-shipping-build), **changing compiler flags alone leaves fused instructions in the linked transform code**. Rust 1.99.0 with `-Cllvm-args=-fp-contract=off` still honors explicit ASIMD intrinsics in glam 0.33.12. The [isolated patch](unfused.patch) rounds the product before the addition or subtraction at 18 multiply-add sites (14 ASIMD, 4 scalar) and regroups `dot3` and `dot4` in SSE2 order. Its `element_sum` edits change no result. It keeps SIMD, type sizes and alignment. It changes results.

| Operation in [the probe](probe.rs) | Base FMLA | Split FMLA | Cases with changed bits out of 4,096 |
|---|---:|---:|---:|
| `Vec4::lerp` | 0 | 0 | 0 |
| `Quat * Quat` | 2 | 0 | 0 |
| `Vec3A::cross` | 1 | 0 | 2,466 |
| `Quat * Vec3` | 1 | 0 | 1,189 |
| [`Transform::lerp` rotation](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_math/src/transform.rs#L99-L109) | 7 | 0 | 2,970 |
| `det::quat_slerp` control | 0 | 0 | 0 |

Counts are static instructions in this macOS arm64 probe. Both LTO modes agree. `Vec4::lerp` uses two vector multiplies and an add. Quaternion multiplication fuses sign multipliers of ±1. Its matching outputs show why numerical tests alone miss some code violations. Cross products appear both directly and inside rotation. Spherical interpolation uses one range reduction, five sine polynomial steps and one final weighted sum. [Camera takeover](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_camera/src/director.rs#L817-L825) calls the same quaternion method. Only the transform caller was linked here.

## Integration limits

1. Leave the frozen G1 runner, its dependencies, inputs and host-specific expectations untouched. On case 0, the [M6 rotation test](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_math/src/det.rs#L748-L762) requires ASIMD to differ from the scalar result. Splitting the cross product changes x from `3fcce05f` to `3fcce05e`, matching that scalar fixture. Require the original negative comparison on M6 and test this exact equality separately on M7. Check every affected feature-off route and block unexplained drift.
2. For M7 presentation, test the reviewed path patch in the complete graph. The patch also splits the public `Vec3A` and `Vec4` methods `mul_add` and `lerp_monotonic`. Stock glam still fuses them. Audit the other resolved glam (0.34.2 via Kira) independently. Neither a source search nor this linked probe qualifies [the final shipping images](../../m7-capacity.md#evidence-and-shedding).
3. For authoritative operations use [the deterministic helpers](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_math/src/det.rs#L451-L463) and verify cross-architecture digests. Removing contraction leaves normalization different across ASIMD and SSE2. The split interpolation still differs from `det::quat_slerp` on 3,967 inputs. That helper has its own near-angle threshold, trigonometry and normalization.

## Repeat offline

Run from the research root with a local engine Git repository containing `a73ae4fcc6ec799488fe037bdacd6dceb476742e`, the cached M6 crates.io sparse index and packages, native Apple Silicon, Xcode tools (Apple LLVM 17 here), rustup with Rust 1.99.0 installed, and Python 3.9+.

```sh
python3 -ISB designs/tools/glam/verify.py /path/to/engine
```

[The verifier](verify.py) uses a temporary Git export and private Cargo cache, checks archive hashes against the pinned lock and resolves the default `game_app` normal edges. It gives `sapphire_math` the same glam features. It checks the original and patched locks, Rust flags, one codegen unit and panic abort. It keeps symbols for attribution and builds [M6 shipping](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/Cargo.toml#L482-L488) with fat LTO and then ThinLTO. It checks every four-byte slot of Mach-O `__TEXT,__text` using `llvm-objdump --macho --mcpu=apple-m1` and checks FMA imports. Without the CPU selection the local disassembler printed `.long` for `ldapr`. A missing or undecoded slot fails.

The [capture](arm64.txt) pins two runs per link. Each trace contains 4,096 records of 34 little-endian binary32 words. Each record holds quaternions a and b, t, vector v, then linear, product, rotation, cross, interpolated rotation and deterministic interpolation. The capture counts dot products whose bits differ from the SSE2 grouping and requires none in the split build. It gives two exact input/output pairs in hexadecimal. The unchanged M6 math suite must pass all 83 tests under ThinLTO before the patch and fail exactly three inherited tests after it, `glams_normalize_does_what_the_docs_say`, `quat_rotate_is_glams_on_x86_64` and `mat4_inverse_has_x86_64s_bits_on_every_architecture`. The task that adopts the patch must change those tests. The expected failures establish sensitivity and block treating the patch as a transparent compatibility change.

Patch excerpts use glam’s [MIT license](LICENSE-MIT) and [upstream notices](NOTICE).


<a id="support-replay"></a>
## Why four legacy recordings differ

[Repeat this comparison](replay.py) against the benchmark pin `a73ae4f`. It leaves the original checkout, recordings and expected host files untouched. The default command checks the retained files and recomputes the individual endpoint decisions using exact rational arithmetic with ties-to-even binary32 rounding. For the native replay add the same toolchain, complete cached dependency set and source archive prerequisites as above. The optional `--pairs` output path must be new.

```sh
python3 -ISB designs/tools/glam/replay.py
out=$(mktemp -d)
python3 -ISB designs/tools/glam/replay.py --engine /path/to/engine --pairs "$out/gjk.bin"
```

The runner uses the pinned dev profile and exports `Trail::at` after the M6 step-allocation check. With the current six-file patch, each of ten configurations ran twice on ARM64, with 52 recordings, 90,558 steps and 52 tick-zero hashes per run. It compares complete 64-bit streams across ARM64 configurations. For each configuration, [the retained digest](replay.json) hashes the ordered replay name, NUL and binary SHA-256 of its contiguous little-endian u64 stream. The archived x86-64 data supplies only 16 bits between checkpoints. A native x86-64 run with 64 bits per tick remains necessary.

| Intervention in a private source archive | Full ARM64 result |
|---|---|
| Stock crate on the same local path, non-cross patch hunks only, unmodified dispatch through the observer, or observation without changing the selected point | Stock |
| Every hunk of the current `unfused.patch` (six files, 17 hunks), or just the ASIMD `Vec3A::cross` hunk | Six changed hashes |
| Split only the inverse rotation in [mover support](support.rs) | Same six changed hashes |
| Split only the forward transform | Stock |
| Split only local Y for segment pairs | Same six changed hashes |
| Split only local X and Z for segment pairs | Stock |

The [M6 sweep](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_physics/src/narrow.rs#L150-L184) measures support in target space. A [local Y capsule](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_physics/src/shape.rs#L66-L71) has endpoints `a = -b` and `b = Y × h`. Parry 0.31.1 uses `a.dot(d) > b.dot(d)` after inverse rotation. An exact tie selects b. The second product in the ASIMD cross is fused into the subtraction. Rounding that product first changed the selected endpoint at [61 calls](../jolt/support_y/flips.csv) across 50 ticks in 13 replays, including 29 ties after splitting. These counts follow the split-Y traversal. The stock observer saw 62 such calls. The single extra call was at `ward-whole-walk` tick 9,637. Keep repeats because the new choice can change the next simplex search direction.

Only these six steps changed the closing hash. The following table compares **two ARM64 runs**. The split checkpoint file matches the pinned x86-64 file byte for byte after normalizing the architecture line. Tick 480 is the only changed step with a full-width archived x86-64 value. Each ARM64 pair rejoined on the next step.

| Recording | Tick | Event | Changed fields | Stock | Split |
|---|---:|---|---|---|---|
| arena-captain | 480 | Hit 1 → 3 | Point, normal | `6decfefbd1eb6e4a` | `4b0e998f369523b7` |
| arena-waves | 476 | Hit 1 → 2 | Normal | `206572b1dd78403b` | `0e2a17c915ea5474` |
| party-swap | 5,005 | Hit 2 → 4 | Travel, point, normal | `00219b75b248264a` | `04a56d40dd862ad2` |
| ward-whole-walk | 5,106 | Hit 1 → 6 | Point, normal | `36b8aea5d9dec364` | `e08a2616ce2be019` |
| ward-whole-walk | 9,637 | Actor 1 dodges 12 | Travel | `a76f49cb95ba0ba2` | `48638edfe7f02d6b` |
| ward-whole-walk | 11,526 | Hit 1 → 13 | Point, normal | `742510b8201fd4f1` | `ea122d9569e68b71` |

The two classes of [serialized event](https://github.com/nameless525/sapphire/blob/a73ae4fcc6ec799488fe037bdacd6dceb476742e/crates/sapphire_gameplay/src/hits/mod.rs#L683-L718) use `H, attacker, target, hurtbox, volume, subtime, travel, point[3], normal[3]` and `S, attacker, dodger, volume, subtime, travel` in the diagnostic. Floating values are raw bits. The diagnostic projects only these fields. Identities here are local to the respective scenario.

The [pair capture](pairs.rs) verifies exact signed-zero endpoints on both segments before writing. It produces 56,169 identical records across the stock wrapper, inverse-only and Y-only variants. Each 52-byte record stores 13 little-endian f32 values in call order. Read target and mover half-height, relative translation xyz, forward rotation xyzw, maximum distance and initial direction xyz. Use that exact stream for the [support selection trial](../jolt/support_y/README.md).

Use these cases to read M7’s [offline M6 reference](../../subsystems/01-character-and-physics/m7-d7-jolt-physics-core.md#inherited-query). Never update the host-specific M6 files to suppress a failure. Other operands, inputs, builds or architectures could expose more differences.
