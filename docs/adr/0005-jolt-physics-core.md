# ADR 0005: Jolt Physics as the core physics backend

- **Status:** accepted by the owner. Collision and ragdolls run on it.
- **Date:** 2026-12-27

## Context

The engine had two physics stacks. `sapphire_physics` did collision on `parry3d` 0.31 behind its own types: static colliders, kinematic bodies, a move-and-collide and queries, with nothing dynamic (spec §5.14, M2 D3). `sapphire_anim` did ragdolls on an XPBD solver of the engine's own (spec §5.13, M6 A10 to A13). Both keep rule R6, no allocation in a fixed step, and give one result per architecture. The spec kept Jolt as the escape hatch, through `joltc`.

The owner decided on 27 December 2026 that Jolt Physics 5.7.0 becomes the core backend for collision and for ragdolls.

This ADR covers the native library (how Jolt is kept, built and called), collision (how queries work on it) and ragdolls.

## Decision

**Jolt's source is in the repository**, in `third_party/jolt`: upstream's commit, byte for byte, with a checksum per file ([its README](../../third_party/jolt/README.md)). Builds need no download and no submodule.

**Our changes are patches, applied to a copy at build time.** Eight are in `third_party/jolt/patches`, each held to a checksum in `patches.lock`: one gives the broadphase its memory up front, one has every query test a body's own bounds rather than trust the broadphase's wider box, one keeps Jolt from using newer instructions before `main`, so that the CPU can be checked first, one has a body start afresh in the step after its contacts are invalidated, one lets the bridge read how hard each contact pushed, and three settle exact ties by body instead of by the broadphase's order, for characters, wheels and continuous collision. The build script copies the source into `OUT_DIR` and applies them with a small strict reader of its own, so a build machine needs neither `git` nor `patch`. The other way, patched files in the tree with the diffs beside them, would leave the tree and the diffs to drift apart, and a reader couldn't tell upstream's code from ours.

**One crate builds it, `sapphire_jolt_sys` (L2)**, with the `cc` crate and no CMake, as the engine's other C++ is. It compiles Jolt and a small bridge in one build, so both see one list of definitions and flags (`build/flags.rs`):

- Double-precision positions, Jolt's cross-platform deterministic mode, 64-bit object layers and a 128-byte cache line on every target.
- No exceptions, RTTI, asserts, profiler, debug renderer or object streams, in any profile. No link-time optimization of the C++. Optimized in dev builds too, so every profile computes alike.
- **No fused multiply-add.** Clang fuses by default on arm64, and `-ffp-model=precise` turns that on, so `-ffp-contract=off` comes last. The crate sets it for every target itself: `.cargo/config.toml` does it for all C++ on arm64 (macOS, Linux, iOS, its simulator and Android), but not on Windows. The flag alone doesn't settle it under Clang: a `float_control` pragma of Jolt's turns fusing back on inside the constructor of `EPAConvexHullBuilder::Triangle`. Nothing fuses there today, and what proves it is a test that reads every instruction of the built library on arm64. x86-64's baseline has no fused instruction.
- **The build script reads its finished command line**, whether a flag is the crate's, `CXX`'s or `CXXFLAGS`'. It refuses fusing, exceptions, RTTI, link-time optimization, any `-m` flag but the few the builds need, a target for a newer CPU, the flags of Clang, GCC and MSVC that loosen the maths (listed in `build/flags.rs`), a `JPH_` definition that isn't the crate's own, one of the compiler's names for its instructions (`__AVX2__`), and any flag that takes a definition away. A flag that hides others, such as a file of them, is refused too. It can't see what a compiler reads elsewhere: MSVC's `CL` variable, or a configuration file of Clang's.
- On x86-64, SSE4.2 and POPCNT, and neither AVX nor FMA.

**A small private C ABI.** The bridge exposes worlds of boxes, spheres and capsules, a step on one thread, poses and velocities, and the state as bytes. Every function returns a status, and a bad handle, a value that isn't finite or a full world is an error. The library reports how it was built (its version, each definition and the sizes of the shared types), and Rust holds that to constants of its own. For collision it has shapes and static sets, and for ragdolls figures, both below. For rigid bodies it has solids, in spec §5.14. `joltc` is left out: it follows its own release and definitions, and most of its surface would go unused.

**Only `sapphire_physics` may depend on the crate**, by any kind of dependency, and the cooker may not reach it. `xtask/layers.toml`'s new `[private]` table says so, and `cargo xtask check-layers` enforces it. `sapphire_physics` names it in no public item, and all its `unsafe` is in one module, `native`.

### Collision

**The statics are one native set that never changes.** A shape (a box with no rounding, a sphere, a capsule, a mesh or a height field) is immutable and counted, and a set is made in one call from shapes, places and groups in collider order. Rust owns each through an `Arc`, so worlds share a set, a zone change swaps pointers, and an edit of the terrain makes a new set of the old shapes. Handles here are plain pointers and not a world's checked numbers: a set has no state to guard, any number of threads query one at once, and Rust's borrow is the proof that it's alive.

**Bodies stay in Rust**, in a list sorted by ID, as they were. There are few, each candidate is one call for the pair, and no answer can then depend on what was added or removed before.

**The answers are Jolt's, but for the ones below.** Distances, normals, overlaps and depths come from its narrow phase, for statics and for bodies. Contact points are the bridge's own, and a ray's is that far along it. `sapphire_physics` keeps the rules: what blocks a mover, that of two equal hits the lower target and then the lower triangle wins, and the faces a water ray passes. A query looks at every hit that could be the nearest, so the order Jolt's tree gives them in never shows.

**Where an answer would break a rule the game rests on, the bridge puts it right**, from Jolt's answer on and only there:

- **A round shape's stop.** Jolt's cast may stop short, and against something far larger than what moves, by more than its tolerance. The bridge asks Jolt for the closest points there and goes on by the gap. **The promise is about the gap: wherever a round shape's cast stops, the two are within 0.1 mm of touching, to either side.** That's Jolt's own tolerance. A cast that closes at under 0.05 of its speed, about three degrees, keeps a stop that's already within it, so along the way it can be millimetres off, and metres where it all but runs beside the surface. Over 2.6 million stops of such casts, on triangles from 1 m to 32 km, meshes, fields, boxes and round shapes, at the origin and at 8 km, the widest gap was 0.101 mm (0.001 of it rounding, on balls of 20 m) and the longest way still to go was 9.6 m. Three casts passed triangles 32 km wide while 0.10 to 0.12 mm in. It was also tested on long capsules, moving and still: to 400 m they stop within the 0.1 mm, and 2 km ones within 0.35 mm. **The promise ends at round shapes about 100 m in radius**: on balls up to that the widest gap was 0.101 mm, then 0.11 mm up to 400 m, 0.16 mm up to 1 km, 0.38 mm up to 3 km and about 0.9 mm up to 7 km.
- **A sharp box's normal and distance** come from the few directions that can part two flat shapes, at Jolt's hit.
- **Two shapes that touch along a line or over a face touch at the middle of it.** A search ends at any point of it, and a turn of 1e-4 rad took an upright capsule's point on an upright wall from one end to the other, 1.1 m away. Combat puts a hit's effect there and hashes the point. What's as near as the nearest to a millimetre counts, ten times what a stop is off by, so the point goes smoothly from the middle to the end as a shape leans: 3 cm from the end at one degree. The point can be a millimetre off either shape, and it's the same one to about a millimetre whichever of the two is swept, unless their cores meet: of 800,000 pairs the size of fighters and weapons, 5 were over 3 mm apart, and none over 6 mm. It's the middle of one triangle's part, so on a flat wall of two triangles it can still go from one's middle to the other's when a hair decides which is nearer. `parry3d`'s did that more often: 172 to 289 times in a walk of 600 steps, where this does it up to 18 times.
- **A ball touches a triangle at the nearest point of it**, by formula. Jolt's search stops where nothing is nearer by single precision, and along a triangle 20 m long and 5 mm wide that was up to 1 m away.
- **Cores that touch or all but do.** Jolt's search is off by a few ten-thousandths, so between a capsule's core and an edge nearer than that its way out was any way at all, and it left up to 0.40 m of a capsule inside. Where a core touches a face it now and then found no overlap. So under 1 cm the nearest points of a core and a triangle come by formula, in `f64`. Between a core and a box, or two cores, they always do: there Jolt's search can be centimetres off for cores that touch, and wrong altogether beside a capsule kilometres long. How far apart the two are is then what settles whether a round shape and anything else overlap, whichever of them asks. Between two boxes an overlap is Jolt's to say and a cast's start is ours, and about a micrometre in they can differ: of 20,000 boxes 1 µm deep in another, all started a cast inside and 9,291 overlapped. At 10 µm both always said so near the world's origin, and 8 km from it the overlap missed 6 of 819.
- **A core pushed through the ground leaves by the side it came from**, on meshes and on height fields. Jolt's way out is the shortest, and that can lead down through the ground. So the way out always clears the shape and needn't be the shortest: a capsule with a core 57 m long and a radius of 6.4 m, through a triangle 1 cm across, is sent 13.7 m along the triangle's normal where 6.4 m to the side would do.
- **A triangle or a box far wider than what moves** is asked by its piece nearby. Jolt searches in `f32` across the whole of it. Whether a box overlaps a wide box is asked of it whole, and of the piece only where that finds nothing: of 100,000 places 20 cm into a box 6 km wide, the whole missed 46, and with the piece none is missed. Jolt's search still answers for a box on triangles and on boxes, and it can miss a shallow overlap. Of 100,000 places each, on triangles from 40 m to 30 km wide it missed up to 14 that were 0.2 mm in, up to 3 that were 5 mm in and none at 1 cm. On faces up to 16 m wide it missed up to 2, all at 0.2 mm. A round shape misses at most 1, on triangles 200 m wide or more, at 0.2 mm.
- **A mesh is kept in parts where it lies wide**, since Jolt stores it in 21 bits an axis: 6 mm steps on ground 12 km wide. Parts also keep its tree within the 128 entries of the stack that Jolt's walk has and doesn't check. 42 levels of a tree fit, and the deepest we've seen built had 10.

**A ray against a triangle is the engine's own test**, over the triangles Jolt finds near it. Jolt's own let a ray fall between two triangles that share an edge, in this crate's own test of that. **On a sphere or a capsule it's the engine's own too**, in `f64`: Jolt's works in single precision from where the ray starts, and from 15 m off it met a capsule 3 cm in radius up to 8.6 mm from where it is, or missed it. On a box the ray is Jolt's.

**A height field is a shape of our own in Jolt**, over the engine's 16-bit heights, hole bits and diagonal. Jolt's own rounds heights again, cuts holes by sample and not by square, and wants a square grid.

**What needs no library stays plain Rust**: the mover, the water rays' faces, the `f64` probe of a mesh, and the tools' views of the statics, over a small tree of boxes.

### How near it is to what it replaced

Both builds ran the same scripts in step, each from the same poses, and we counted moves that ended over 1 mm and over 1 cm apart. M6's own build, started 0.01 mm to the side, is the yardstick, and the limit is 1.5 times its count. The rounds were set aside before anyone had run them: 28 of 2,200 steps in each scene.

| Scene | Over 1 mm | Over 1 cm |
|---|---:|---:|
| The benchmark's script | 1.07 | 0.87 |
| The same at 8 km | 0.17 | 0.51 |
| Moves in any direction | 1.31 | 1.17 |
| Terrain with holes | 1.33 | 1.43 |
| The same at 8 km | 0.55 | 1.02 |
| A mesh 12 km wide | 0.67 | 0.62 |

**These rounds were run three times, and gave these figures each time.** The first run was on the design as it was finished. An outside review then found faults that no round shows: shapes that fell through a mesh far from its own origin, ways out that left a capsule inside, and rays off by millimetres. The second run was on the code with those put right. A second review found contact points that jumped along a line, and a way out up to 0.8 mm short on a triangle 12 km wide. The third run was on the code with those put right: of 739,200 moves in the six scenes one more ended over 1 mm and over 1 cm apart, on the benchmark's script. Only contact points have changed since: over 600,000 small worlds of casts, overlaps and moves, every other answer has the same bits. Nothing was changed for the figures' sake, before them or after. That the figures are the same is no slip: on the seven rounds we tuned on, in three of the scenes, the first review's fixes moved 96 of 92,400 moves' ends, the furthest by 4 µm.

**And call by call, from the same poses**, over seven rounds of the benchmark's script, how far 99 in 100 of the answers are at most from M6's:

| Call | Distance, m | Normal | Contact point, m |
|---|---:|---:|---:|
| A ball's cast | 1.7e-6 | 2.6e-4 | 5.0e-5 |
| A capsule's cast | 9.5e-7 | 1.3e-4 | 0.25 |
| A box's cast | 9.5e-7 | 1.7e-6 | 0.67 |
| The deepest overlap | 3.6e-7 | 2.6e-6 | 1.9e-6 |

A capsule's and a box's points are that far off because the two touch along a line or over a face there: M6 had some point of it, and this has the middle.

An earlier version of this design missed the limit over 1 mm on the first seven rounds we tuned on: 1.51 on the benchmark's script and 1.55 in any direction. The sample was made larger after that. On those seven the finished one gives 1.37 and 1.42.

**The other way was to measure every pair in Rust**, in `f64` by formula, with Jolt only finding what to measure. We built that too. It stays nearer to M6 (0.88 and 0.80 over 1 mm on the first and third rows), and it means keeping a narrow phase of our own beside Jolt's. The owner chose Jolt's answers.

### Ragdolls

**A figure is one character's bodies, its joints and its ground, in a Jolt world of its own.** Each character has its own clock, may be frozen, and is stepped by its own job. Several who hold on to each other share one, by the same code: it only has more room. The bodies are made once and moved at each start. The joints (a cone with a twist, and a hinge) are remade in place at each start. Once it's made, nothing allocates.

**The ground is one static shape of our own**, over fixed room for 128 boxes, spheres, capsules, planes and triangles. New ground changes what the shape holds and touches no heap and no tree. Jolt's narrow phase meets each piece as it would its own shape, and an edge that two triangles of one surface share is no edge to catch on.

**The rules stay the engine's.** `sapphire_ragdoll` (L4) has the damping, the drives and the rules for coming to rest, and Jolt solves contacts, joints and limits. The profiles that the cook makes are in `sapphire_pose_formats`, since the cooker may not reach physics.

**Drives are the engine's own rule**, not Jolt's motors: each body is turned toward its target in the world's space, and nothing pushes back on its parent. In the benchmark before this, motors by frequency never came back to the pose, and by stiffness only did with two steps.

Five of Jolt's answers aren't used as they are. A test in `sapphire_jolt_sys` holds each but the last, which `sapphire_ragdoll`'s `joints_keep_to_their_limits` does:

- Its contact points can miss how deep a limb is across an edge: 3 mm where the limb is 28 mm in. Then its one deepest point is used instead.
- Its way out of a box with sharp edges is now and then the wrong one. A figure's boxes and its ground's have edges rounded by up to 1 cm.
- Where two triangles meet, its shortest way out of each may lead over the seam into the other. A limb driven down across a seam went through the ground, and one on top of a wall was thrown off its face. So such a way counts by its length: a limb deep in both goes up. One already over half its width deep in the top of a wall, beside its face, may still be thrown off.
- It lets go of a limb whose middle is behind a triangle, and ground that came up 6 cm under a fall dropped the body through it. So the triangle nearest its middle lifts it out in front, if the middle is behind it by no more than its inner radius and 5 cm. A deeper one is let by, so a wall of one side can be passed from behind. Only the nearest counts, since a limb beside a thin wall is behind the wall's other side. Two places are left where it doesn't hold: a notch narrower than a right angle, its sides over 45° steep, may let a limb through its bottom, and a floor beside a wall whose foot goes down through it lets a limb by once the limb's middle is further under the floor than it is from the wall (from a little deeper, if the limb is in the wall as well).
- It puts a fifth of what's wrong right in each pass over positions, for contacts and joints alike, and an arm caught under a chest stayed past its limits for most of a second. A figure's joints take a half. Its contacts take a quarter, since Jolt works out a contact's four points from one place, and with more the limb hops.

**Limbs of one character meet each other**, but not a body they're jointed to, nor one they overlap in the character's rest pose. Ragdolls don't meet each other.

## Consequences

- The rules of every query and move are as they were, and most answers from one pose differ from `parry3d`'s in their last digits. Some differ by more: contact points along a line or a face, shallow stops, and the few moves counted above. Each step starts where the last one ended, so two runs of a script grow apart, to metres in a thousand steps. The older of the checksum's two scripts does that by itself: started 0.01 mm to one side, `parry3d`'s own run was over 1 m from itself at some hundredth step in 26 of 40 tries, and this one is in 38. So checksums that hold positions move, once an architecture, and say nothing of how near the two are.
- Every build that reaches physics compiles 126 C++ files, about 15 seconds on an Apple M5. A build of a package that doesn't reach the crate compiles none of them.
- A new Jolt version is a deliberate change: replace the source, port the patches, pin the digests again.
- **x86-64 needs a CPU with SSE4.2 and POPCNT.** The engine's own Rust is built for Rust's default x86-64, which asks for SSE3 at most on Windows and SSE2 on Linux, so the first world of a process checks the CPU and refuses by name, before any of Jolt's code runs. Intel's CPUs have had both since 2008 and AMD's since 2011 to 2013, and Android's x86-64 ABI promises them.
- **The Linux package compiles Jolt with an older GCC than Jolt asks for:** 10, where 5.7.0 wants 12. That's Steam Linux Runtime 3.0's, and its newer ones don't link there. All Jolt lacked was `__builtin_bit_cast`, which `cpp/gcc10.h` gives it, included ahead of every file as `cpp/no_contract.h` is under MSVC. The package's CI job runs the tests of `sapphire_jolt_sys`, `sapphire_physics` and `sapphire_ragdoll` with that compiler, digests included. A later Jolt may need more, and then the runtime's next version is the way out.
- A fixed step's collision takes about a tenth longer than it did, and about a fifth on a mesh 12 km wide. Rays take four times as long and overlaps twice, and a world two to three times as long to build (spec §5.14 has the figures).
- **A shallow overlap can be missed on wide triangles.** Of 100,000 places each, a box on triangles 40 m wide and more missed up to 14 at 0.2 mm in, 3 at 5 mm and none at 1 cm, and a capsule up to 4 at 0.2 mm and none at 1 mm. On triangles and boxes smaller than that it was 2 at most, at 0.5 mm or less. `parry3d`'s build missed thousands at 0.2 mm in on ground kilometres wide.
- A mesh's and a height field's data is held twice: by Jolt for its queries, and by Rust for rays, the probe and the tools.
- A ragdoll's fall is one result per architecture. The one pinned drop is the same on arm64 and x86-64, as the older solver's was, but nothing promises that for every fall. Nothing in the simulation sees it.
- A ragdoll holds about 280 kB, where the older solver's held about 40, so a fight keeps a few a kind and lends them out. A process may hold 256.
- A frame of a ragdoll is at most six steps. In a frame of 1/15 s they are longer, and a hard landing may show a limb a few centimetres in the ground for that frame, and a joint rest up to about 10° past a limit.
- The older solver stays in `sapphire_anim` as the reference for tests. When it goes is the owner's decision.
- Steps of one world run on the calling thread. More threads are a later decision.
- The digest of a falling pile is pinned for arm64 and for x86-64, where Linux and Windows agree. Both are the same value, so this pile falls alike on both, to the bit. The one ragdoll drop that `sapphire_ragdoll`'s `tests/drops.rs` pins comes to rest in the same pose on both, to the bit.
- A build that links the crate ships Jolt's licence: `platform/notices/notices.toml` names third-party source that one of our own crates builds.
