//! The collision world (spec §5.14): static colliders, kinematic bodies, a move-and-collide that
//! character controllers build on, ray, shape and overlap queries, and rigid bodies.
//!
//! Everything public here is an engine type. The statics lie in Jolt Physics ([ADR
//! 0005](https://github.com/nameless525/sapphire/blob/main/docs/adr/0005-jolt-physics-core.md)), which no public
//! signature names, so another version or another library touches only this crate.
//!
//! Queries with an invalid shape, pose or ray origin, or a negative or nonfinite range,
//! report no hits. A zero range includes a hit at the start. [`PhysicsWorld::cast_body`]
//! reports an invalid translated body pose as [`WorldError::InvalidBody`].
//!
//! # Jolt answers, this crate chooses
//!
//! Distances, normals, overlaps and depths are Jolt's, for statics and for bodies. Where one would
//! break a rule the game rests on, `sapphire_jolt_sys`' bridge puts it right from Jolt's answer on. The rules
//! themselves are this crate's (`narrow` and `query`): what stops a body, and which of two equal answers is first.
//!
//! - **A round shape's cast stops with the two within 0.1 mm of touching**, to either side. On a slope it closes on
//!   at under about three degrees, that can be millimetres along the way, or metres where it all but runs beside it.
//!   It's tested on capsules to 400 m long and balls to 100 m in radius. 2 km capsules stop within 0.35 mm, and balls of
//!   3 to 7 km within about 0.9 mm.
//! - **Two shapes that touch along a line or over a face touch at the middle of it**, so the point stays where it is when
//!   a rotation is off by a little, and is the same whichever of the two is swept, unless their cores meet.
//!   On a mesh or a height field it's the middle of one triangle's part.
//! - **Whether a round shape overlaps something** is settled by how far apart the two are, whichever of them asks. A box on
//!   a triangle or a box goes by Jolt's search, which misses one or two in ten thousand of the overlaps under a
//!   centimetre deep, on triangles tens of metres wide and more.
//! - **A core pushed through the ground leaves by the side it came from**, where Jolt's shortest way out can lead
//!   down through it. The way out always clears the shape, and needn't be the shortest.
//! - **A ray on a triangle, a ball or a capsule is this crate's own** (`ray`): one of Jolt's can slip between two
//!   triangles that share an edge, and meets a thin capsule millimetres off from across a room.
//! - **Bodies aren't in Jolt's tree.** They're a short list sorted by ID, rigid ones too, scanned by group and bounds,
//!   so nothing a query says of them depends on what came before. Each candidate is one call for the pair.
//!
//! The first world of a process starts Jolt. Where it can't run, on an x86-64 CPU without SSE4.2 and POPCNT, building
//! a world is [`WorldError::Unsupported`], which says what's missing.
//!
//! # Allocation (rule R6)
//!
//! Building a world allocates. After that, [`PhysicsWorld::move_and_collide`], every query, and
//! adding bodies within the capacity the world was built with allocate nothing, ever, and neither does anything to do with
//! rigid bodies once [`PhysicsWorld::with_rigid_bodies`] has made room for them: no warmup,
//! no pools to grow. `tests/allocations.rs` holds this for Rust's allocator, Jolt's and C++'s `new`.
//!
//! # Determinism
//!
//! Single-threaded by construction: nothing here spawns work, and queries take `&self`, so
//! threads may share a world between steps. A kinematic body's move or new pose takes effect at once, so
//! hit queries later in the same tick read this tick's positions. Only rigid bodies wait for
//! [`PhysicsWorld::step`], and [`rigid`] says what that depends on. Everything else's results are
//! functions of the world's contents, not its history:
//!
//! - Static colliders sort by [`ColliderId`] before Jolt's tree is built, and bodies stay sorted by
//!   [`BodyId`], so the order they were added in changes nothing. Statics never change once built: an edit builds
//!   others, and worlds share them.
//! - Of two equal answers the lower [`HitTarget`] is first, then the lower triangle, whatever order Jolt met them in.
//! - Lists of results are sorted by distance and [`HitTarget`], so a walk's order never shows.
//! - No `std` transcendental functions (`[simulation]` in `xtask/layers.toml` holds this crate to
//!   the simulation's `clippy.toml`). Jolt is built to give one result an architecture, with no fused multiply-add.
//!
//! Replays reproduce per architecture (spec §9, gate 2): glam's NEON and SSE2 backends round
//! differently, so arm64 and x86-64 have a checksum each, and x86-64's must agree between Linux and
//! Windows. `tests/checksum.rs` holds both, and a simulation holding a world includes it in its own
//! checksum through [`PhysicsWorld::write_canonical`].
//!
//! # Conventions
//!
//! World space is metres, right-handed and Y up (`sapphire_math`). Capsules stand along local +Y.
//! A hit's normal always points away from what was hit, toward what hit it, in world space.
//!
//! # Static shapes
//!
//! A static collider is a convex [`Shape`], a two-sided triangle mesh, or a [`HeightField`] (M6 W12b): a
//! grid of 16-bit heights that keeps no triangles, cutting a square into two only when a query reaches it,
//! by the one diagonal every terrain uses (the `field` module's docs). A zone's terrain is one a cell, which
//! `sapphire_gameplay::zone` builds from the cooked field: this crate names no zone type.
//!
//! # Budget (rule R9)
//!
//! [`STEP_BUDGET_DESKTOP_LOW_US`] and [`STEP_BUDGET_MOBILE_LOW_US`] are §3.2's physics budget.
//! [`PhysicsWorld::take_stats`] publishes the work done since it was last called. This crate never
//! reads a clock (rule R2): whoever runs the fixed step times it and compares. A ray cast between
//! steps that the step's tally mustn't see goes through [`PhysicsWorld::cast_ray_tallied`], which
//! counts into the caller's [`RayTally`] instead (M6 U6's occlusion rays).
//!
//! # Does not own
//!
//! - The character controller's behavior: grounded, slope and step-up handling (M2 G1), built on
//!   [`PhysicsWorld::move_and_collide`] and the queries.
//! - Hit queries and hurtboxes: `sapphire_gameplay`'s `hits` module (M2 D4), built on bodies,
//!   [`Group::Hurtbox`], [`QueryFilter::excluding_bodies`] and [`PhysicsWorld::cast_shape_all`].
//! - What a prop is, and what pushes it: [`rigid`] has bodies, and the simulation decides.
//! - Ragdolls: [`dynamics`] is apart from the world, for presentation, and `sapphire_ragdoll` builds on that.
//! - The document and cooked format: `sapphire_colliders`, which the cooker links without this
//!   crate. Terrain's are `sapphire_zone::terrain`'s, and its rule for a square's diagonal.

// `parry3d`'s and Rapier's `enhanced-determinism`, anywhere in a build, turns on glam's `scalar-math` for every
// crate in it. These are the layouts that changes, and the renderer's goldens change with them. This makes such a
// build fail to compile.
const _: () = {
    assert!(align_of::<glam::Vec4>() == 16);
    assert!(align_of::<glam::Quat>() == 16);
    assert!(align_of::<glam::Mat4>() == 16);
};

mod bounds;
mod closest;
pub mod dynamics;
mod field;
mod inspect;
mod mesh_axis;
mod mover;
mod narrow;
mod native;
mod query;
mod ray;
pub mod rigid;
mod shape;
mod stats;
mod tree;
mod world;

pub use field::HeightField;
pub use inspect::{StaticGeometryView, StaticView};
pub use mesh_axis::{MeshAxisBinding, MeshAxisError, MeshAxisProbe, MeshAxisWitness};
pub use mover::{MAX_MOVE_HITS, MoveHit, MoveOptions, MoveOutcome};
pub use query::{Overlaps, Penetration, QueryFilter, RayHit, RayTally, ShapeHit};
pub use rigid::{RigidBody, RigidDesc, RigidId, RigidLimits, RigidPart, RigidParts, RigidState};
pub use sapphire_colliders::{BEARS, ColliderSet, CollisionGroups, Group, GroupMask, UNDERFOOT};
pub use shape::{Pose, Shape};
pub use stats::{PhysicsStats, STEP_BUDGET_DESKTOP_LOW_US, STEP_BUDGET_MOBILE_LOW_US, SolverCounts};
pub use world::{
    BodyDesc, BodyId, ColliderId, HitTarget, PhysicsWorld, StaticCollider, StaticShape, WorldError,
};
