# ADR 0005: Jolt Physics as the core physics backend

- **Status:** accepted by the owner. The library is built and tested. Nothing in the game uses it yet: `parry3d` 0.31 and the XPBD ragdoll solver stay live until their replacements pass.
- **Date:** 2026-12-27

## Context

The engine has two physics stacks. `sapphire_physics` does collision on `parry3d` 0.31 behind its own types: static colliders, kinematic bodies, a move-and-collide and queries, with nothing dynamic (spec §5.14, M2 D3). `sapphire_anim` does ragdolls on an XPBD solver of the engine's own (spec §5.13, M6 A10 to A13). Both keep rule R6, no allocation in a fixed step, and give one result per architecture. The spec kept Jolt as the escape hatch, through `joltc`.

The owner decided on 27 December 2026 that Jolt Physics 5.7.0 becomes the core backend for collision and for ragdolls.

This ADR covers the first piece, the native library: how Jolt is kept, built and called. It sets no rule for queries, the character controller or ragdolls. How those work on Jolt is decided with them.

## Decision

**Jolt's source is in the repository**, in `third_party/jolt`: upstream's commit, byte for byte, with a checksum per file ([its README](../../third_party/jolt/README.md)). Builds need no download and no submodule.

**Our changes are patches, applied to a copy at build time.** Five are in `third_party/jolt/patches`, each held to a checksum in `patches.lock`: one gives the broadphase its memory up front, one has every query test a body's own bounds rather than trust the broadphase's wider box, and three settle exact ties by body instead of by the broadphase's order, for characters, wheels and continuous collision. The build script copies the source into `OUT_DIR` and applies them with a small strict reader of its own, so a build machine needs neither `git` nor `patch`. The other way, patched files in the tree with the diffs beside them, would leave the tree and the diffs to drift apart, and a reader couldn't tell upstream's code from ours.

**One crate builds it, `sapphire_jolt_sys` (L2)**, with the `cc` crate and no CMake, as the engine's other C++ is. It compiles Jolt and a small bridge in one build, so both see one list of definitions and flags (`build/flags.rs`):

- Double-precision positions, Jolt's cross-platform deterministic mode, 64-bit object layers and a 128-byte cache line on every target.
- No exceptions, RTTI, asserts, profiler, debug renderer or object streams, in any profile. No link-time optimization of the C++. Optimized in dev builds too, so every profile computes alike.
- **No fused multiply-add.** Clang fuses by default on arm64, and `-ffp-model=precise` turns that on, so `-ffp-contract=off` comes last. The crate sets it for every target itself: `.cargo/config.toml` does for macOS and Linux on arm64 only. The flag alone doesn't settle it under Clang: a `float_control` pragma of Jolt's turns fusing back on inside the constructor of `EPAConvexHullBuilder::Triangle`. Nothing fuses there today, and what proves it is a test that reads every instruction of the built library on arm64. x86-64's baseline has no fused instruction.
- **The build script reads its finished command line**, whether a flag is the crate's, `CXX`'s or `CXXFLAGS`'. It refuses fusing, exceptions, RTTI, link-time optimization, any `-m` flag but the few the builds need, a target for a newer CPU, the flags of Clang, GCC and MSVC that loosen the maths (listed in `build/flags.rs`), a `JPH_` definition that isn't the crate's own, one of the compiler's names for its instructions (`__AVX2__`), and any flag that takes a definition away. A flag that hides others, such as a file of them, is refused too. It can't see what a compiler reads elsewhere: MSVC's `CL` variable, or a configuration file of Clang's.
- On x86-64, SSE4.2 and POPCNT, and neither AVX nor FMA.

**A small private C ABI.** The bridge exposes worlds of boxes, spheres and capsules, a step on one thread, poses and velocities, and the state as bytes. Every function returns a status, and a bad handle, a value that isn't finite or a full world is an error. The library reports how it was built (its version, each definition and the sizes of the shared types), and Rust holds that to constants of its own. `joltc` is left out: it follows its own release and definitions, and most of its surface would go unused.

**Only `sapphire_physics` may depend on the crate**, by any kind of dependency, and the cooker may not reach it. `xtask/layers.toml`'s new `[private]` table says so, and `cargo xtask check-layers` enforces it. No crate depends on it now.

## Consequences

- No game behaviour, replay or checksum changes with this.
- Every workspace build compiles 122 C++ files, about 15 seconds on an Apple M5. A build of a package that doesn't reach the crate compiles none of them.
- A new Jolt version is a deliberate change: replace the source, port the patches, pin the digests again.
- **x86-64 needs a CPU with SSE4.2 and POPCNT once the game links Jolt.** The engine's own Rust is built for Rust's default x86-64, which asks for SSE3 at most on Windows and SSE2 on Linux, and nothing checks the CPU at startup. Intel's CPUs have had both since 2008 and AMD's since 2011 to 2013, and Android's x86-64 ABI promises them. Before the game links the crate, either the engine's own baseline moves to `x86-64-v2` or the app checks and says so.
- **The Linux package compiles Jolt with an older GCC than Jolt asks for:** 10, where 5.7.0 wants 12. That's Steam Linux Runtime 3.0's, and its newer ones don't link there. All Jolt lacked was `__builtin_bit_cast`, which `cpp/gcc10.h` gives it, included ahead of every file as `cpp/no_contract.h` is under MSVC. The package's CI job runs the crate's tests with that compiler, digest included. A later Jolt may need more, and then the runtime's next version is the way out.
- Steps of one world run on the calling thread. More threads are a later decision.
- The digest of a falling pile is pinned for arm64 and for x86-64, where Linux and Windows agree. Both are the same value, so this pile falls alike on both, to the bit.
- A build that links the crate ships Jolt's licence: `platform/notices/notices.toml` names third-party source that one of our own crates builds.
