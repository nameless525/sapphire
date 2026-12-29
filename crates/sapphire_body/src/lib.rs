//! What a body is, as plain data: its 19 segments and how far each turns, its mass, the 18 capsules that give it its
//! thickness, and the places on its skin that a contact can name.
//!
//! # Owns
//!
//! - **The ids** ([`SegmentId`], [`ProxyId`], [`AnchorId`]) and the standard anchors' names ([`ANCHORS`]).
//! - **Which part of a body an anchor moves** ([`EffectorId`], [`EffectorMap`]): a hand's three anchors are one hand.
//! - **How far a point is from a body's skin** ([`BodyProxy::distance`]), the one the cook fits its capsules by.
//! - **How far a joint may turn, and how a turn is read against that** ([`JointLimit`]): the cook reads its clips by
//!   it and a solver its poses.
//! - **The profile** ([`Physique`]): the cooked record of one mesh's body, its bounds and its checks.
//!
//! # Does not own
//!
//! - **Finding and loading a profile,** its file names and the document that corrects one: `sapphire_assets::physique`.
//! - **Making one:** the pipeline's `physique` module.
//! - **What touches what** (`sapphire_contact`), and every solver.
//!
//! # Its dependencies
//!
//! The maths and the two crates every cooked format needs, and no more (ADR 0006): a solver that reads a body links
//! neither the asset server nor a skeleton's format. `[names]` in `xtask/layers.toml` holds it to that.

#![forbid(unsafe_code)]

mod anchor;
mod capsule;
mod effector;
mod id;
mod limit;
mod profile;

pub use anchor::{ANCHORS, AnchorId};
pub use capsule::{Capsule, line_distance, line_share};
pub use effector::{EffectorId, EffectorMap, EffectorMapError};
pub use id::{ProxyId, SegmentId};
pub use limit::{JointLimit, LimitReading, Turn, across, swing_excess, swing_sides};
pub use profile::{
    ArchivedPhysique, BodyAnchor, BodyMeasures, BodyProxy, FitSource, LEAST_RADIUS, MAX_SELF_PAIRS,
    MAX_SOFT_REGIONS, MOST_FACTOR, MOST_LENGTH, MOST_MASS, MOST_TORQUE, PHYSIQUE_SUB_ASSET, Physique,
    PhysiqueError, Segment, SegmentBinding, SegmentStrength, SelfPair, SoftRegion, Span,
};
