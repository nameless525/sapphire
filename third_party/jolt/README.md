# Jolt Physics 5.7.0

The C++ source of [Jolt Physics](https://github.com/jrouwe/JoltPhysics), which `crates/sapphire_jolt_sys` builds into the engine's native physics library ([ADR 0005](../../docs/adr/0005-jolt-physics-core.md)).

| | |
|---|---|
| **Author** | Jorrit Rouwe and contributors |
| **Version** | 5.7.0, commit `cf16769bb0ede9c45d57d06068ff0689e9702f5c` |
| **Archive** | <https://codeload.github.com/jrouwe/JoltPhysics/tar.gz/cf16769bb0ede9c45d57d06068ff0689e9702f5c> |
| **SHA-256 of the archive** | `4a6b3fed152fd0fa3d9a855f0e8ed06e74ecd5fa1021ae2e1fc3249c30d769bd` |
| **License** | MIT, see [LICENSE](LICENSE). A build that links the library ships it in its notices |

## What is here

- `Jolt/` is upstream's folder, byte for byte. **Never edit a file in it.** A change goes in `patches/`.
- `SHA256SUMS` lists every vendored file. `sapphire_jolt_sys`' `vendored` test holds the tree to it, so an edit, a lost file or an extra one fails.
- `patches/` holds our changes, and `patches/patches.lock` each one's SHA-256.

Left out, since nothing the library compiles includes it:

| Left out | Why |
|---|---|
| `Compute/`, `Shaders/` | GPU compute, which only the hair simulation uses |
| `Physics/Hair/` | The hair simulation. `RegisterTypes()` doesn't name it |
| `Renderer/` | The debug renderer, included only under `JPH_DEBUG_RENDERER` |
| `ObjectStream/ObjectStream*In`, `*Out`, `*.cpp` but `SerializableObject.cpp`, `ObjectStreamTypes.h`, `GetPrimitiveTypeOfType.h`, `TypeDeclarations.cpp` | Serialization to files, compiled only under `JPH_OBJECT_STREAM` |
| `Jolt.cmake`, `Jolt.natvis`, `*.gliffy` | CMake's file list, a Visual Studio visualizer and a drawing |
| Everything outside `Jolt/` but the license | Samples, tests, documents and build files |

What's left is every `.cpp` that `Jolt.cmake` compiles without those options, 121 of them, and the headers beside them.

## The patches

The build copies `Jolt/` into Cargo's `OUT_DIR` and applies the patches there, so the tree here stays upstream's. The crate's build script applies them itself and needs neither `git` nor `patch`. It fails if a patch isn't the locked one, or if one line of a hunk isn't where the patch says.

| Patch | Files | What it does |
|---|---|---|
| `broadphase-reserve` | `FixedSizeFreeList.{h,inl}`, `BroadPhaseQuadTree.{h,cpp}`, `QuadTree.{h,cpp}` | Under `JPH_BROADPHASE_RESERVE`, which the build defines, the broadphase takes its nodes and scratch memory at `Init`, so `PhysicsSystem::Update` never allocates |
| `character-tie` | `CharacterVirtual.cpp` | Of two hits at the same fraction, the lower (body, sub-shape) wins, whatever order the broadphase gives them in |
| `query-bounds` | `NarrowPhaseQuery.cpp` | Every query tests each reported body's own bounds again. A box in the tree can be wider than its body, by how the body moved before, and no body is found or missed for that |
| `wheel-tie` | `VehicleCollisionTester.cpp` | `character-tie`'s rule for a wheel's casts |
| `ccd-tie` | `PhysicsSystem.cpp` | `character-tie`'s rule for continuous collision |
| `contact-forget` | `BodyManager.cpp`, `ContactConstraintManager.cpp` | After `BodyInterface::InvalidateContactCache`, what held a body in the step before isn't used in the next. Upstream finds its contacts again but starts them with the old impulses, which may be another shape's or another body's of the same number. A listener is called as upstream calls it. The list of such bodies has its room from `Init`, so the call never allocates |
| `crush-load` | `ContactConstraintManager.h`, `PhysicsSystem.h` | Names `SapphireStateVisitor` a friend in three places, and changes no code. With it the bridge reads how hard each contact pushed in the last step, which upstream keeps but doesn't hand out. After a step with no room for a contact, it also has the next one look at every pair again |
| `late-tables` | `Vec3.{h,cpp}`, `CapsuleShape.cpp`, `ConvexShape.{h,cpp}`, `CylinderShape.cpp`, `SphereShape.cpp` | The tables of points for drawing shapes are filled at their first use. Upstream fills them before `main` with SSE4.1's instructions, which would end the process on an older x86-64 CPU before anything could check it |

The four patches for queries and ties change a result only at an exact tie, or where the tree's box and the body's own bounds disagree. They're there so that a state restored from a save, whose tree has another history, goes on as the original does.

`query-bounds` doesn't settle ties. A query's hits come in the tree's order, and a closest-hit ray skips a body whose bounds start behind the hit it has. So of two bodies whose hits are close together, which one it returns can depend on the tree. For a box, a cylinder or a hull, close is within `f32`'s rounding there (millimetres at 40 km). It can be centimetres or more where a long ray grazes a round shape, or on a shape with no ray test of its own, such as a tapered capsule: up to 0.6 m in our tests. A caller that needs the same one every time takes every hit and settles it, as the other three patches do for a character, a wheel and continuous collision.

`crates/sapphire_jolt_sys/tests/patches.rs` holds each of the four, and `contact-forget`, to its row above, and checks that upstream's own files fail.

No two patches touch one file, so their order doesn't matter.

## Checking it against upstream

Unpack the archive into an empty folder, check the archive's own SHA-256 against the table above, and then, in the unpacked `JoltPhysics-*` folder:

```sh
shasum -a 256 -c <repository>/third_party/jolt/SHA256SUMS
```

Every line must say `OK`.

## Moving to another version

Replace `Jolt/` and `LICENSE` from the new archive with the same files left out, write `SHA256SUMS` again, port each patch and write `patches.lock` again, and update this file, the notice's version in `platform/notices/notices.toml` and the constants in `crates/sapphire_jolt_sys/src/lib.rs`. A new version moves the library's digests: pin them again in the same change.
