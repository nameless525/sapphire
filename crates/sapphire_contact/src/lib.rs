//! Contacts between posed characters, props and the world: a hand on a shoulder, a foot on a step, a held cup, a
//! hug, a carry. Plain data and rules, which posing, physics and the stage share.
//!
//! # Owns
//!
//! - **A contact** ([`Contact`]): its two ends, what it does, how firmly, and which hand or foot acts, checked
//!   and written one way whichever end came first. [`EffectorMap`] says which anchors are one hand.
//! - **A group's contacts in force** ([`ContactSet`]): of all that the game, the scene and the engine ask for in a
//!   tick, which stand, which wait and which let go, and the weight of each. Its module documentation has the
//!   rules.
//! - **Weights** ([`ContactLoad`]): whole units, moved by at most a sixth a tick in either direction.
//! - **A group's time** ([`GroupClock`]): how many whole ticks a frame owes the group, and the exact rest.
//! - **The pose buffer's layout** ([`MemberSoA8`]), which sampling and solving agree on.
//!
//! # Does not own
//!
//! - Solving, posing and physics: this says that a palm holds a cup at half weight, not where the arm goes.
//! - What drives a group's clock, and when a tick's contacts are committed: `sapphire_interaction`'s, to come (M7
//!   I5). The queue of a game's commands is the stage's.
//! - Body and prop profiles, their cooked files and their names for anchors.
//! - Automatic keep-outs between the many pairs of nearby bodies: the solver's own cache. A keep-out here is one
//!   somebody asked for.
//!
//! # Determinism
//!
//! What a set answers depends on what it was asked and what it holds, never on the order of the requests. Which
//! contacts stand and how firm they are is decided in whole numbers; the lengths a contact carries are compared
//! and never computed with. `[simulation]` in `xtask/layers.toml` holds this crate to the simulation's
//! `clippy.toml`, since physics links it.

#![forbid(unsafe_code)]

mod clock;
mod contact;
mod effector;
mod keys;
mod load;
mod set;
mod soa;

pub use clock::{ClockError, Crossing, GroupClock, GroupInterval, GroupTick};
pub use contact::{
    BreakRule, Contact, ContactEnd, ContactError, ContactFlags, ContactKind, ContactSpec, Endpoint,
    PostureClass, ProbeDir, SupportMode, UnknownTag,
};
pub use effector::{Effector, EffectorMap, EffectorMapError, EffectorSlot};
pub use keys::{
    AnchorId, ContactId, ContactKey, GroupKey, LatchKey, MemberKey, PatchId, PropAnchorId, PropKey,
};
pub use load::{ContactLoad, LoadError};
pub use set::{
    Batch, BatchError, BindError, Cap, ContactSet, DEFAULT_RAMP_TICKS, KeyError, LeftOut, Motion, Proposal,
    Request, Row, Source, loaded_supports,
};
pub use soa::{Lanes, MemberSoA8, SegmentId, SegmentLanes};
