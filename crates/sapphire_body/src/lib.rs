//! What a body is, as plain data: its 19 segments and how far each turns, its mass, the 18 capsules that give it its
//! thickness, and the places on its skin that a contact can name.
//!
//! # Owns
//!
//! - **The ids** ([`SegmentId`], [`ProxyId`]) and the standard anchors ([`ANCHORS`]).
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
mod id;
mod profile;

pub use anchor::{ANCHOR_LIMIT, ANCHORS, FIRST_CUSTOM_ANCHOR, anchor_named, standard_effector};
pub use id::{ProxyId, SegmentId};
pub use profile::{
    ArchivedPhysique, BodyAnchor, BodyMeasures, BodyProxy, FitSource, JointLimit, LEAST_RADIUS,
    MAX_SELF_PAIRS, MAX_SOFT_REGIONS, MOST_FACTOR, MOST_LENGTH, MOST_MASS, MOST_TORQUE, PHYSIQUE_SUB_ASSET,
    Physique, PhysiqueError, Segment, SegmentBinding, SegmentStrength, SelfPair, SoftRegion, Span,
};
