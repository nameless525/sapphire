//! Contacts between posed characters, props and the world: a hand on a shoulder, a foot on a step, a held cup, a
//! hug, a carry. Plain data and rules, which posing, physics and the stage share.
//!
//! # Owns
//!
//! - **Which part of a body acts** ([`EffectorMap`]): a palm, the back of the hand and its fingertips are one
//!   hand.
//! - **A group's time** ([`GroupClock`]): how many whole ticks a frame owes the group, and the exact rest.
//!
//! # Does not own
//!
//! - Solving, posing and physics: this says that a palm holds a cup at half weight, not where the arm goes.
//! - What drives a group's clock, and the queue of a game's commands: the stage's.
//! - Body and prop profiles, their cooked files and their names for anchors.
//! - Automatic keep-outs between the many pairs of nearby bodies: the solver's own cache. A keep-out here is one
//!   somebody asked for.
//!
//! # Determinism
//!
//! Whole numbers only. `[simulation]` in `xtask/layers.toml` holds this crate to the simulation's
//! `clippy.toml`, since physics links it.

#![forbid(unsafe_code)]

mod clock;
mod effector;
mod keys;

pub use clock::{ClockError, Crossing, GroupClock, GroupInterval, GroupTick};
pub use effector::{Effector, EffectorMap, EffectorMapError, EffectorSlot};
pub use keys::{
    AnchorId, ContactId, ContactKey, GroupKey, LatchKey, MemberKey, PatchId, PropAnchorId, PropKey,
};
