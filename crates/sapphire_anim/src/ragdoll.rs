//! What a ragdoll is made of, falls on and comes to rest by (spec §5.13, M6 A10): everything `sapphire_ragdoll` needs
//! besides a solver. Presentation only: nothing here reaches a hit volume, the simulation or a checksum.
//!
//! - **[`RagdollProfile`]** says what a ragdoll is made of: capsules and boxes on bones, with masses, joined by
//!   cone-twist and hinge joints. The cook builds one from a skinned source's humanoid map with
//!   [`RagdollProfile::humanoid`], changes it by the source's override document ([`RagdollProfile::apply`]) and writes it
//!   as a [`CookedRagdoll`] beside the skeleton (M6 A13), which the stage reads back with
//!   [`RagdollProfile::from_cooked`].
//! - **[`RagdollGround`]** is the ground as plain data, static shapes in the world's space (planes, boxes, capsules,
//!   spheres, triangles), which whoever knows the ground gathers near the ragdoll, as foot IK's ground is gathered: the
//!   stage, from the physics world's statics.
//! - **[`RagdollRig`]** reads a pose into bodies that move as it moved, and writes bodies back into a pose.
//! - **[`RagdollRest`]** says when a fall settles and when it sleeps (below).
//! - **[`DeathFall`]** and **[`RagdollReactions`]** are the documents a fight tunes falls and powered reactions by (M6
//!   A11, A12), and [`ComingBack`] judges when a reaction is back on its pose.
//!
//! # Time and sleep
//!
//! The clock is the owner's, as the springs' is. A frame longer than [`MAX_FRAME_SECONDS`] is stepped as that long, so a
//! hitch slows the fall rather than blowing it up, and one shorter than [`MIN_FRAME_SECONDS`] counts as no time.
//!
//! Once a ragdoll has lain on the ground for [`SETTLE_AFTER`] seconds its bodies are damped harder and harder over
//! [`SETTLE_RAMP`] more, so that a pose two constraints fight over (a head the floor and the neck's limit both hold) comes
//! to rest rather than twitching. Lying on the ground means a contact pushed in that frame, not a shape within reach.
//! Frames with none age nothing and settle nothing, and after [`AIRBORNE_RESET`] of them the time on the ground starts
//! again: a drop that leaves the ground that long (off a ledge, off a ramp's end) falls at full speed. Only that restarts
//! it: one still sliding or rolling in contact (down a slope, or down stairs, whose gaps in the air are shorter) ages all
//! the while, is damped from [`SETTLE_AFTER`], and at [`SETTLE_LIMIT`] sleeps where it is, moving or not.
//!
//! After continuous support while no body has gone further than [`SLEEP_DRIFT`] or turned further than [`SLEEP_TURN`]
//! from where it lay [`SLEEP_SECONDS`] before, it sleeps: it steps nothing more until it starts again, and its pose holds.
//! Sleep is judged by how far each body went, not how fast, so a twitch that goes nowhere doesn't keep it awake. Once
//! fully settled it sleeps as soon as every body is slower than [`SETTLED_SPEED`] and [`SETTLED_SPIN`], so a creep two
//! constraints keep up can't either, and after [`SETTLE_LIMIT`] on the ground it sleeps whatever it does. All three sleep
//! only on a frame a contact pushed in.
//!
//! # The same bytes everywhere
//!
//! Everything is scalar `f32` on [`Vec3`](sapphire_math::Vec3) and `sapphire_math::det`'s quaternion steps, with no SIMD
//! type's arithmetic and no `std` transcendental, in a fixed order, so a profile and a pose are the same bytes on every
//! architecture.

mod fall;
mod ground;
mod maths;
mod profile;
mod reactions;
mod rig;

pub use fall::{DeathFall, DeathFallError, RagdollThrow};
pub use ground::{MAX_GROUND_SHAPES, RagdollGround, RagdollShape};
pub use maths::{Frame, held, spin, unit};
pub use profile::{
    BodyShape, JointLimit, MAX_RAGDOLL_BODIES, RagdollBody, RagdollError, RagdollJoint, RagdollProfile,
    rest_frames,
};
pub use reactions::{ComingBack, RagdollDrive, RagdollReactions, RagdollReactionsError, ReactionTiming};
pub use rig::{RagdollMotion, RagdollRest, RagdollRig, RagdollStart};
pub use sapphire_assets::ragdoll::{
    ArchivedCookedRagdoll, CookedRagdoll, RAGDOLL_DOCUMENT_EXTENSION, RAGDOLL_EXTENSION, RagdollOverride,
};

/// Gravity, in metres a second squared, down the world's −Y.
pub const GRAVITY: f32 = 9.81;

/// The longest frame a ragdoll steps: a longer one steps this long.
pub const MAX_FRAME_SECONDS: f32 = 1.0 / 15.0;
/// The shortest: less counts as no time.
pub const MIN_FRAME_SECONDS: f32 = f32::EPSILON;
/// How far every body may go, in metres, and turn, in radians, over how long in the owner clock's seconds,
/// for a ragdoll to sleep.
pub const SLEEP_DRIFT: f32 = 0.01;
pub const SLEEP_TURN: f32 = 0.03;
pub const SLEEP_SECONDS: f32 = 0.3;
/// How long a ragdoll lies on the ground, in the owner clock's seconds, before it settles, and over how
/// long its settling damping grows to [`SETTLE_DAMPING`] a second.
pub const SETTLE_AFTER: f32 = 1.0;
pub const SETTLE_RAMP: f32 = 1.0;
pub const SETTLE_DAMPING: f32 = 30.0;
/// Once fully settled, how slowly every body must move, in metres a second, and turn, in radians a
/// second, for a ragdoll to sleep however it creeps: two constraints that disagree (a limit and the
/// floor) can push a body a centimetre a second for ever.
pub const SETTLED_SPEED: f32 = 0.1;
pub const SETTLED_SPIN: f32 = 1.0;
/// The longest a ragdoll lies on the ground before it sleeps however it twitches, in the owner clock's
/// seconds: half a second after it is fully settled, when its damping has left nothing to see.
pub const SETTLE_LIMIT: f32 = SETTLE_AFTER + SETTLE_RAMP + 0.5;
/// How long a ragdoll goes with no contact pushing, in the owner clock's seconds, before its time on the
/// ground starts again: off a ledge, it falls as from a start.
pub const AIRBORNE_RESET: f32 = 0.2;

/// The fastest a body moves and turns: a pose's velocity is held to it at the start, and so is every
/// sub-step's.
pub const MAX_SPEED: f32 = 12.0;
pub const MAX_SPIN: f32 = 30.0;
/// Friction against the ground, and the bounce of a landing.
pub const DYNAMIC_FRICTION: f32 = 0.5;
pub const RESTITUTION: f32 = 0.05;
/// How quickly a joint's two bodies come to turn alike, and a body to stop moving and turning, a second;
/// and how quickly a body touching the ground stops turning, since nothing else stops a capsule rolling.
pub const JOINT_DAMPING: f32 = 2.0;
pub const LINEAR_DAMPING: f32 = 0.05;
pub const ANGULAR_DAMPING: f32 = 0.5;
pub const ROLLING_DAMPING: f32 = 6.0;
/// The least of a body's moments of inertia, as a share of its greatest: a thin capsule turns about its
/// length no faster than this lets it.
const LEAST_INERTIA: f32 = 0.3;
/// How far beyond a body's swept box a frame's shapes are looked for, in metres.
const REACH: f32 = 0.05;

/// Which of a powered ragdoll's drives a body takes (M6 A12), read from where it lies against the root body
/// as the skeleton rests (a humanoid facing +Z, up +Y): further out to the side than the root's half width,
/// an arm; else below the root's middle, a leg; else the torso, the root, the spine, the chest and the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyGroup {
    Torso,
    Arms,
    Legs,
}

impl BodyGroup {
    pub const ALL: [Self; 3] = [Self::Torso, Self::Arms, Self::Legs];

    /// Its place in a list of drives by group.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}
