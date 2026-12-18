//! Cooked ragdoll profiles (`.sragdoll`, M6 A13): the bodies on a skeleton's bones and the joints between
//! them that `sapphire_anim`'s solver drops, generated at cook from a skinned source's humanoid map and its
//! skeleton's rest, and the override document a source may have beside it for the rest.
//!
//! - **[`CookedRagdoll`]** is `sapphire_anim::ragdoll::RagdollProfile` as plain arrays: each body's joint,
//!   shape, mass and place on its bone, and each joint's bodies, anchors, axes, references and limits, as the
//!   skeleton rests. The pipeline cooks one beside every skinned source's skeleton whose humanoid map names
//!   every bone a ragdoll needs (a VRM's rig, a glTF's or an FBX's sidecar's `clips.humanoid`); its ID derives
//!   from that skeleton's ([`CookedRagdoll::id`]), so whatever wears the skeleton, its own mesh or one sharing
//!   it, finds its ragdoll by the skeleton its skin names, and no mesh, skeleton or enemy format changes.
//!   [`CookedRagdoll::read`] checks what the bytes say by themselves; `sapphire_anim`'s profile check holds
//!   them to the skeleton they're worn on. A profile with no bodies is the cook's "none": a skeleton whose map
//!   the generator can't make a ragdoll of, with no document to blame, cooks one, says why in a cook warning,
//!   and its kinds play their authored defeats.
//! - **[`RagdollOverride`]** is `<name>.ragdoll.ron` beside the source (`warrior.ragdoll.ron` beside
//!   `warrior.glb`), read by that cook and nothing else: per body, by the humanoid bone it rides, a mass, a
//!   capsule's radius or a box's half extents, and per joint, by the bone of the body it holds, its limits in
//!   degrees. A body or joint left out keeps the generator's. The chest's box rides `UpperChest` where the map
//!   has one and `Chest` where it doesn't (the look-dev character's rides `UpperChest`), and a document
//!   naming a bone no body rides is refused, naming the bone that does.
//!
//! ```ron
//! (
//!     type: "sapphire::assets::RagdollOverride",
//!     version: 1,
//!     data: (
//!         bodies: {
//!             // The chest's box, as wide and deep as its plates.
//!             Chest: (half_extents: (0.5, 0.3, 0.38), mass: 20.0),
//!             RightLowerArm: (mass: 2.5),
//!         },
//!         joints: {
//!             Head: ConeTwist(swing: 30.0, twist: 40.0),
//!             LeftLowerLeg: Hinge(min: -5.0, max: 120.0),
//!         },
//!     ),
//! )
//! ```
//!
//! Nothing here reaches a hit volume, the simulation or a checksum (spec §5.13).

use std::collections::BTreeMap;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{self, AlignedVec, CookedError};
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

use crate::rig::HumanBone;

/// What a cooked ragdoll profile's file name ends with.
pub const RAGDOLL_EXTENSION: &str = "sragdoll";
/// The sub-asset of a skeleton a ragdoll profile is, whose ID derives from this and the skeleton's.
pub const RAGDOLL_SUB_ASSET: &str = "ragdoll";
/// What an override document's file name ends with, beside its source's stem.
pub const RAGDOLL_DOCUMENT_EXTENSION: &str = "ragdoll.ron";
/// The most bodies a ragdoll has (`sapphire_anim::ragdoll::MAX_RAGDOLL_BODIES`).
pub const MAX_BODIES: usize = 24;

/// A body's shape, in its own frame about its middle, in the skeleton's model units.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum CookedShape {
    /// Along the body's +Y: the segment's half length, then the radius round it.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    Box {
        half_extents: [f32; 3],
    },
}

/// A rigid body on a bone, cooked.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedBody {
    /// The skeleton's joint it drives.
    pub joint: u16,
    pub shape: CookedShape,
    /// In kilograms.
    pub mass: f32,
    /// Its middle in its joint's frame, and its turn from the joint's (`[x, y, z, w]`).
    pub offset: [f32; 3],
    pub turn: [f32; 4],
}

/// How far a joint lets its child turn, in radians.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum CookedLimit {
    ConeTwist { swing: f32, twist_min: f32, twist_max: f32 },
    Hinge { min: f32, max: f32 },
}

/// A joint between two bodies by their indices, its anchors, axes and references in each body's frame.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct CookedJoint {
    pub parent: u16,
    pub child: u16,
    pub anchor_in_parent: [f32; 3],
    pub anchor_in_child: [f32; 3],
    pub axis_in_parent: [f32; 3],
    pub axis_in_child: [f32; 3],
    pub reference_in_parent: [f32; 3],
    pub reference_in_child: [f32; 3],
    pub limit: CookedLimit,
}

/// A cooked ragdoll profile. See the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::assets"]
pub struct CookedRagdoll {
    /// The root first; every other body is the child of one joint.
    pub bodies: Vec<CookedBody>,
    /// Parent before child.
    pub joints: Vec<CookedJoint>,
}

impl Versioned for CookedRagdoll {
    /// 1: M6 A13.
    const VERSION: u32 = 1;
}

/// A ragdoll profile or its override document that can't be read.
#[derive(Debug, thiserror::Error)]
pub enum RagdollAssetError {
    /// Boxed: RON's errors are large.
    #[error(transparent)]
    Document(Box<DocumentError>),
    /// What's wrong, and where in the document: `bodies.Chest.mass`.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// Cooked data that isn't what any cook writes.
    #[error("cooked ragdoll profile is damaged: {0}")]
    Damaged(String),
}

impl CookedRagdoll {
    /// The ID of the ragdoll profile of the skeleton `skeleton`: what the stage loads beside it.
    #[must_use]
    pub fn id(skeleton: AssetId) -> AssetId {
        skeleton.sub_asset(RAGDOLL_SUB_ASSET)
    }

    /// Writes it: the same bytes for the same profile, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, RagdollAssetError> {
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, whose start must be 16-byte aligned, checking the envelope, the archive
    /// and what it says by itself: between 1 and [`MAX_BODIES`] bodies, every joint joining two of them, and
    /// every number finite. That it fits a skeleton is `sapphire_anim`'s profile check, against that skeleton.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedCookedRagdoll, RagdollAssetError> {
        let archived = cooked::access::<Self>(bytes)?;
        archived.validate().map_err(RagdollAssetError::Damaged)?;
        Ok(archived)
    }

    /// [`Self::read`], then a copy out of the archive.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, RagdollAssetError> {
        Ok(Self::read(bytes)?.to_native())
    }
}

impl ArchivedCookedRagdoll {
    /// It, out of the archive, which was checked when it was read ([`CookedRagdoll::read`]).
    #[must_use]
    pub fn to_native(&self) -> CookedRagdoll {
        rkyv::deserialize::<CookedRagdoll, rkyv::rancor::Error>(self)
            .expect("a checked ragdoll profile deserializes: nothing in it can fail")
    }

    /// Check fixed-size rows individually without copying the two tables into vectors.
    /// See [`CookedRagdoll::read`].
    fn validate(&self) -> Result<(), String> {
        let count = self.bodies.len();
        // None: the cook made no ragdoll for this skeleton.
        if count == 0 && self.joints.is_empty() {
            return Ok(());
        }
        if count == 0 || count > MAX_BODIES {
            return Err(format!("{count} bodies, where a ragdoll has 1 to {MAX_BODIES}"));
        }
        let finite =
            |values: &[&[f32]]| values.iter().all(|values| values.iter().all(|value| value.is_finite()));
        for (index, body) in self.bodies.iter().enumerate() {
            let body = rkyv::deserialize::<CookedBody, rkyv::rancor::Error>(body)
                .expect("a checked body deserializes");
            let shape = match body.shape {
                CookedShape::Capsule { half_height, radius } => [half_height, radius, 0.0],
                CookedShape::Box { half_extents } => half_extents,
            };
            if !finite(&[&shape, &body.offset, &body.turn, &[body.mass]]) {
                return Err(format!("body {index} has a number that isn't finite"));
            }
        }
        for (index, joint) in self.joints.iter().enumerate() {
            let joint = rkyv::deserialize::<CookedJoint, rkyv::rancor::Error>(joint)
                .expect("a checked joint deserializes");
            if usize::from(joint.parent) >= count || usize::from(joint.child) >= count {
                return Err(format!("joint {index} joins a body that isn't there"));
            }
            let limit = match joint.limit {
                CookedLimit::ConeTwist { swing, twist_min, twist_max } => [swing, twist_min, twist_max],
                CookedLimit::Hinge { min, max } => [min, max, 0.0],
            };
            let numbers: [&[f32]; 7] = [
                &joint.anchor_in_parent,
                &joint.anchor_in_child,
                &joint.axis_in_parent,
                &joint.axis_in_child,
                &joint.reference_in_parent,
                &joint.reference_in_child,
                &limit,
            ];
            if !finite(&numbers) {
                return Err(format!("joint {index} has a number that isn't finite"));
            }
        }
        Ok(())
    }
}

/// A source's ragdoll override, `<name>.ragdoll.ron`. See the [module docs](self).
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::assets"]
#[serde(deny_unknown_fields)]
pub struct RagdollOverride {
    /// Bodies by the humanoid bone each rides.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub bodies: BTreeMap<HumanBone, BodyOverride>,
    /// Joints by the humanoid bone of the body each holds to its parent.
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub joints: BTreeMap<HumanBone, JointOverride>,
}

impl Versioned for RagdollOverride {
    /// 1: M6 A13.
    const VERSION: u32 = 1;
}

/// What a body's override sets, in kilograms and the skeleton's model units; what it leaves out stays the
/// generator's. A radius is a capsule's and half extents a box's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct BodyOverride {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub mass: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub half_extents: Option<[f32; 3]>,
}

/// A joint's limits, in degrees: the kind the generator gives that joint (a ball joint's cone and twist each
/// way, or a hinge's range from where it rests).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum JointOverride {
    ConeTwist { swing: f32, twist: f32 },
    Hinge { min: f32, max: f32 },
}

impl RagdollOverride {
    /// Reads a document and checks what it can say by itself.
    pub fn parse(text: &str) -> Result<Self, RagdollAssetError> {
        let document: Self = sapphire_serialize::from_ron(text)
            .map_err(|error| RagdollAssetError::Document(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field: every mass, radius and
    /// extent finite and above zero, a body setting at least one, a cone's swing over 0° to 180° and its twist
    /// 0° to 180°, and a hinge's range in order within ±180°.
    pub fn check(&self) -> Result<(), RagdollAssetError> {
        let positive = |field: String, value: f32| {
            if value.is_finite() && value > 0.0 {
                Ok(())
            } else {
                Err(invalid(field, format!("{value} isn't a finite number above zero")))
            }
        };
        for (bone, body) in &self.bodies {
            let field = format!("bodies.{bone:?}");
            if *body == BodyOverride::default() {
                return Err(invalid(field, "it sets nothing: leave the body out to keep the generator's"));
            }
            if body.radius.is_some() && body.half_extents.is_some() {
                return Err(invalid(
                    field,
                    "a body is a capsule, with a radius, or a box, with half extents",
                ));
            }
            if let Some(mass) = body.mass {
                positive(format!("{field}.mass"), mass)?;
            }
            if let Some(radius) = body.radius {
                positive(format!("{field}.radius"), radius)?;
            }
            for (axis, value) in body.half_extents.iter().flatten().enumerate() {
                positive(format!("{field}.half_extents[{axis}]"), *value)?;
            }
        }
        for (bone, joint) in &self.joints {
            let field = format!("joints.{bone:?}");
            let in_range =
                |value: f32, low: f32, high: f32| value.is_finite() && value >= low && value <= high;
            match *joint {
                JointOverride::ConeTwist { swing, twist } => {
                    if !(in_range(swing, 0.0, 180.0) && swing > 0.0) {
                        return Err(invalid(format!("{field}.swing"), "a cone's swing is over 0° to 180°"));
                    }
                    if !in_range(twist, 0.0, 180.0) {
                        return Err(invalid(format!("{field}.twist"), "a twist each way is 0° to 180°"));
                    }
                }
                JointOverride::Hinge { min, max } => {
                    if !(in_range(min, -180.0, 180.0) && in_range(max, -180.0, 180.0) && min <= max) {
                        return Err(invalid(
                            field,
                            "a hinge turns from `min` to `max`, in order, within ±180°",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> RagdollAssetError {
    RagdollAssetError::Invalid { field: field.into(), problem: problem.into() }
}

#[cfg(test)]
mod tests {
    use super::*;

    const DOCUMENT: &str = r#"(
        type: "sapphire::assets::RagdollOverride",
        version: 1,
        data: (
            bodies: {
                Chest: (half_extents: (0.5, 0.3, 0.38), mass: 20.0),
                RightLowerArm: (mass: 2.5),
            },
            joints: {
                Head: ConeTwist(swing: 30.0, twist: 40.0),
                LeftLowerLeg: Hinge(min: -5.0, max: 120.0),
            },
        ),
    )"#;

    fn profile() -> CookedRagdoll {
        CookedRagdoll {
            bodies: vec![
                CookedBody {
                    joint: 0,
                    shape: CookedShape::Box { half_extents: [0.2, 0.1, 0.1] },
                    mass: 9.0,
                    offset: [0.0, 0.05, 0.0],
                    turn: [0.0, 0.0, 0.0, 1.0],
                },
                CookedBody {
                    joint: 1,
                    shape: CookedShape::Capsule { half_height: 0.2, radius: 0.1 },
                    mass: 7.0,
                    offset: [0.0, 0.2, 0.0],
                    turn: [0.0, 0.0, 0.0, 1.0],
                },
            ],
            joints: vec![CookedJoint {
                parent: 0,
                child: 1,
                anchor_in_parent: [0.0, 0.1, 0.0],
                anchor_in_child: [0.0, -0.2, 0.0],
                axis_in_parent: [0.0, 1.0, 0.0],
                axis_in_child: [0.0, 1.0, 0.0],
                reference_in_parent: [0.0, 0.0, 1.0],
                reference_in_child: [0.0, 0.0, 1.0],
                limit: CookedLimit::ConeTwist { swing: 0.5, twist_min: -0.4, twist_max: 0.4 },
            }],
        }
    }

    #[test]
    fn a_profile_cooks_the_same_bytes_and_reads_back() {
        let bytes = profile().to_cooked().expect("cooks");
        assert_eq!(CookedRagdoll::from_cooked(&bytes).expect("reads"), profile());
        assert_eq!(bytes.as_slice(), profile().to_cooked().unwrap().as_slice(), "the same bytes every time");
    }

    #[test]
    fn its_id_derives_from_its_skeletons() {
        let skeleton = AssetId::from_bytes([7; 16]);
        assert_eq!(CookedRagdoll::id(skeleton), skeleton.sub_asset("ragdoll"));
        assert_ne!(CookedRagdoll::id(skeleton), CookedRagdoll::id(skeleton.sub_asset("other")));
    }

    /// Bytes from anywhere: what no cook writes is refused.
    #[test]
    fn no_profile_reads_as_none() {
        let bytes = CookedRagdoll::default().to_cooked().expect("it writes");
        let read = CookedRagdoll::read(&bytes).expect("the cook's none reads");
        assert!(read.bodies.is_empty() && read.joints.is_empty());
    }

    #[test]
    fn a_damaged_profile_is_refused() {
        type Spoil = fn(&mut CookedRagdoll);
        let cases: &[Spoil] = &[
            |p| p.bodies.clear(),
            |p| p.bodies = vec![p.bodies[0]; MAX_BODIES + 1],
            |p| p.bodies[1].mass = f32::NAN,
            |p| p.bodies[0].shape = CookedShape::Box { half_extents: [0.1, f32::INFINITY, 0.1] },
            |p| p.joints[0].child = 2,
            |p| p.joints[0].axis_in_child[1] = f32::NAN,
            |p| p.joints[0].limit = CookedLimit::Hinge { min: 0.0, max: f32::NAN },
        ];
        for spoil in cases {
            let mut profile = profile();
            spoil(&mut profile);
            let bytes = profile.to_cooked().expect("cooks");
            assert!(matches!(CookedRagdoll::read(&bytes), Err(RagdollAssetError::Damaged(_))), "{profile:?}");
        }
    }

    #[test]
    fn an_override_reads_and_writes() {
        let document = RagdollOverride::parse(DOCUMENT).expect("parses");
        assert_eq!(document.bodies[&HumanBone::Chest].mass, Some(20.0));
        assert_eq!(document.joints[&HumanBone::LeftLowerLeg], JointOverride::Hinge { min: -5.0, max: 120.0 });
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(RagdollOverride::parse(&text).expect("reads what it wrote"), document);
    }

    #[test]
    fn a_field_nobody_knows_is_refused() {
        let text = DOCUMENT.replacen("(mass: 2.5)", "(mass: 2.5, friction: 0.5)", 1);
        let error = RagdollOverride::parse(&text).expect_err("no such field").to_string();
        assert!(error.contains("friction"), "{error}");
        let text = DOCUMENT.replacen("Chest:", "Tail:", 1);
        assert!(RagdollOverride::parse(&text).is_err(), "nor a bone no humanoid has");
    }

    /// One bad document per check: the message names the field.
    #[test]
    fn a_bad_override_names_the_field() {
        type Spoil = fn(&mut RagdollOverride);
        let cases: &[(&str, Spoil)] = &[
            ("`bodies.RightLowerArm.mass`", |d| {
                d.bodies.get_mut(&HumanBone::RightLowerArm).unwrap().mass = Some(0.0)
            }),
            ("`bodies.Chest.half_extents[2]`", |d| {
                d.bodies.get_mut(&HumanBone::Chest).unwrap().half_extents = Some([0.5, 0.3, -1.0]);
            }),
            ("`bodies.Chest`", |d| d.bodies.get_mut(&HumanBone::Chest).unwrap().radius = Some(0.2)),
            ("`bodies.Head`", |d| {
                d.bodies.insert(HumanBone::Head, BodyOverride::default());
            }),
            ("`bodies.Head.radius`", |d| {
                d.bodies.insert(
                    HumanBone::Head,
                    BodyOverride { radius: Some(f32::NAN), ..BodyOverride::default() },
                );
            }),
            ("`joints.Head.swing`", |d| {
                d.joints.insert(HumanBone::Head, JointOverride::ConeTwist { swing: 0.0, twist: 10.0 });
            }),
            ("`joints.Head.twist`", |d| {
                d.joints.insert(HumanBone::Head, JointOverride::ConeTwist { swing: 10.0, twist: 200.0 });
            }),
            ("`joints.LeftLowerLeg`", |d| {
                d.joints.insert(HumanBone::LeftLowerLeg, JointOverride::Hinge { min: 90.0, max: 10.0 });
            }),
        ];
        for (field, spoil) in cases {
            let mut document = RagdollOverride::parse(DOCUMENT).expect("parses");
            spoil(&mut document);
            let error = document.check().expect_err(field).to_string();
            assert!(error.contains(field), "{field}: {error}");
        }
    }
}
