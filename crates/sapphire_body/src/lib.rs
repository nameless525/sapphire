//! What a body is, as plain data: its 19 segments and how far each turns, its mass, the 18 capsules that give it its
//! thickness, and the places on its skin that a contact can name. And the way between a skeleton's joints and those
//! segments.
//!
//! # Owns
//!
//! - **The ids** ([`SegmentId`], [`ProxyId`], [`AnchorId`]) and the standard anchors' names ([`ANCHORS`]).
//! - **Which part of a body an anchor moves** ([`EffectorId`], [`EffectorMap`]): a hand's three anchors are one hand.
//! - **The profile** ([`Physique`]): the cooked record of one mesh's body, its bounds and its checks.
//! - **A body that can be used** ([`Body`]): a profile on its own skeleton, with every part there to look up. It turns
//!   a pose's joints into segments and back.
//! - **How far a joint may turn, and how a turn is read against that** ([`JointLimit`], [`Body::read_limits`]): the
//!   cook reads its clips by it and a solver its poses.
//! - **How far a point is from a body's skin** ([`BodyProxy::distance`]), the one the cook fits its capsules by, and how deep
//!   two bodies' capsules are in each other ([`Capsule::nearest`]).
//! - **How far somebody is drawn from their pose, and how that dies away** ([`Offset`]).
//!
//! # Does not own
//!
//! - **Finding and loading a profile,** its file names, the document that corrects one, and which segment a
//!   humanoid's bone is: `sapphire_assets::physique`.
//! - **Making one:** the pipeline's `physique` module.
//! - **What touches what** (`sapphire_contact`), and every solver.
//!
//! # Who asks what
//!
//! A reader makes a [`Body`] once, when it has a mesh's profile and skeleton, and keeps it. Making one gives an
//! `Option`, since a mesh can have no body. After that nothing is missing, nothing is worked out twice, and what is
//! asked every frame allocates nothing. Of these the cook is built, and the first part of the contacts.
//!
//! | Who | Asks | Gets |
//! |---|---|---|
//! | Contacts (M7 I4) | Each segment under its parent, and which segments are one rigid part | [`Body::segments_from_joints`], [`Body::ride`] |
//! | | What each weighs, how far it may turn and how thick it is | [`Body::segment`], [`Body::read_limits`], [`Body::proxy`] |
//! | | Where a contact's end is, and the hand it occupies | [`Body::anchor`], [`Body::effectors`] |
//! | Driven bodies (M7 D5) | Bodies and joints to build once, where the skeleton rests, at the size drawn | [`Body::rest`], [`Body::segment`], [`Body::proxy`], [`Body::ride`] |
//! | | A limit that doesn't yank a joint its clip holds past it | [`Body::limits_widened_to`] |
//! | The ragdoll | Where each of its joints sits, a clavicle or a neck between, and how far it goes | [`Body::link`], [`Body::segment`], [`Body::rest`] |
//! | | What each of its parts weighs, how hard its joint pulls it while it's held ([`Segment::strength`]), and where it comes to rest while it isn't ([`Segment::rest`]) | [`Body::segment`] |
//! | | A limit that yanks no joint while two poses are pulled between | [`Body::limits_widened_to`], [`JointLimit::either`] |
//! | | What a blow does to a body, and which segments it reaches | [`Blow`] |
//! | A group's settle (M7 I5) | The body of whoever is drawn larger or smaller than they were made, and where their root has them | [`Body::at_size`], [`Body::placed`] |
//! | | Two poses as segments, and one put back on the joints | [`Body::segments_from_joints`], [`Body::joints_from_segments`] |
//! | A group, and what a blow does in one (M7 D5) | What's left on whoever leaves, and what a push adds | [`Offset`] |
//! | | How deep a pose has two people in each other | [`Capsule::nearest`] |
//! | A wound or a cloth, later | The segment under a point that is given by its joint | [`Body::segment_of_joint`] |
//! | | How far a point is from the skin, and how far that gives | [`BodyProxy::distance`], [`Body::soft_under`], [`Body::soft`] |
//! | The cook | The same reading of a limit, a capsule and a joint's segment | [`Turn`], [`Capsule`], [`segments_by_joint`] |
//!
//! # What a lane keeps
//!
//! A joint's limit is read from that joint's own turn, and a hand's from one number more: how far its forearm is turned
//! about its own length ([`JointLimit::Wrist`]). So a solver with lanes of its own keeps two things:
//!
//! - **The order:** a forearm's row before its hand's, as [`SegmentId`]'s numbers have them. A row that a step has moved
//!   since is read again before its hand's is.
//! - **The number:** the forearm's turn ([`LimitReading::twist`]) goes on to the hand's row, one register for eight
//!   bodies. The hand's row adds it to its own twist, and brings the sum back within a half turn ([`Turn::of_wrist`]).
//!   Bringing back the two parts by themselves isn't enough: where one passes a half turn the sum would jump.
//!
//! The two kinds that swing are taken apart in opposite orders: a [`JointLimit::SwingTwist`] is a swing after a twist,
//! a [`JointLimit::Wrist`] a twist after a swing. How the room to a bound is reckoned stands with [`LimitReading`]. A
//! lane's own test holds it to [`Body::read_limits`] on the same poses.
//!
//! No other row needs anything of another's. What the hand's row then pushes back, of the whole turn, is the solver's
//! to share between the two joints: the forearm's row holds the part of it that an elbow gives.
//!
//! # Its dependencies
//!
//! The maths and the two crates every cooked format needs, and no more (ADR 0006): a solver that reads a body links
//! neither the asset server nor a skeleton's format. `[names]` in `xtask/layers.toml` holds it to that.
//!
//! # Determinism
//!
//! `[simulation]` holds it to the simulation's `clippy.toml`, since the contacts are held to it and link this. Its
//! arithmetic is scalar, in one order, with `sapphire_math::det`'s and `libm`'s functions.

#![forbid(unsafe_code)]

mod anchor;
mod blow;
mod body;
mod capsule;
mod effector;
mod frame;
mod id;
mod limit;
mod link;
mod offset;
mod profile;
mod segments;

/// The tests' plain body, which names this crate as every other's tests do.
#[cfg(test)]
#[path = "../tests/plain/mod.rs"]
mod plain;
#[cfg(test)]
extern crate self as sapphire_body;

pub use anchor::{ANCHORS, AnchorId};
pub use blow::Blow;
pub use body::{Body, Joints, Ride, segments_by_joint};
pub use capsule::{Capsule, Nearest, line_distance, line_share};
pub use effector::{EffectorId, EffectorMap, EffectorMapError};
pub use frame::Frame;
pub use id::{ProxyId, SegmentId};
pub use limit::{JointLimit, LimitReading, Turn, across, swing_excess, swing_sides};
pub use link::Link;
pub use offset::Offset;
pub use profile::{
    ArchivedPhysique, BodyAnchor, BodyMeasures, BodyProxy, FitSource, JointRest, LEAST_RADIUS,
    MAX_SELF_PAIRS, MAX_SOFT_REGIONS, MOST_FACTOR, MOST_LENGTH, MOST_MASS, MOST_STIFFNESS,
    PHYSIQUE_SUB_ASSET, Physique, PhysiqueError, Segment, SegmentBinding, SegmentStrength, SelfPair,
    SoftRegion, Span,
};
pub use segments::Segments;
