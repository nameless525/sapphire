//! A body profile's side of the asset server (`.sphysique`, M7 I2): what its files are called, and the document an
//! author corrects one with. The profile itself is [`sapphire_body::Physique`], in a crate of its own, so that what
//! reads a body links no asset server.
//!
//! **A body document** ([`PhysiqueOverride`], `<name>.body.ron` beside the mesh's source) says what the cook can't
//! see: which of the mesh is a skirt or a pack, and what of the result to set by hand.
//!
//! ```ron
//! (
//!     type: "sapphire::assets::PhysiqueOverride",
//!     version: 1,
//!     data: (
//!         // Her skirt hangs off her hips and thighs, and region 3 is its frill.
//!         skin: (within: {Pelvis: 0.15, LeftThigh: 0.09}, regions: [3]),
//!         soft: {Abdomen: 0.02},
//!         // A light person, with heavy boots.
//!         weight: 52.0,
//!         masses: {LeftFoot: 1.6},
//!         resting: {LeftFoot: (down: 30.0)},
//!         limits: {Head: SwingTwist(swing: (-30.0, 40.0, -30.0, 30.0), twist: (-60.0, 60.0))},
//!     ),
//! )
//! ```

use std::collections::BTreeMap;

use bevy_reflect::TypePath;
use sapphire_body::{
    AnchorId, Body, Joints, LEAST_RADIUS, MOST_STIFFNESS, Physique, PhysiqueError, ProxyId, SegmentId,
};
use sapphire_math::{Quat, Transform};
use sapphire_reflect::Versioned;
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

use crate::rig::HumanBone;
use crate::skeleton::{ArchivedJointTransform, ArchivedSkeleton, JointTransform};

/// What a cooked body profile's file name ends with.
pub const PHYSIQUE_EXTENSION: &str = "sphysique";
/// What a mesh's body document's file name ends with, after the source's own up to its first dot.
pub const PHYSIQUE_DOCUMENT_EXTENSION: &str = "body.ron";

/// The segment of a body that a humanoid's bone is: none for an eye, the jaw, a toe or a finger, which go with the
/// segment they are on.
///
/// The one map between the two. A chest is two bones and one segment: [`bones_of`] says which of them moves it.
#[must_use]
pub const fn segment_of(bone: HumanBone) -> Option<SegmentId> {
    Some(match bone {
        HumanBone::Hips => SegmentId::Pelvis,
        HumanBone::Spine => SegmentId::Abdomen,
        HumanBone::Chest | HumanBone::UpperChest => SegmentId::Chest,
        HumanBone::Neck => SegmentId::Neck,
        HumanBone::Head => SegmentId::Head,
        HumanBone::LeftShoulder => SegmentId::LeftClavicle,
        HumanBone::RightShoulder => SegmentId::RightClavicle,
        HumanBone::LeftUpperArm => SegmentId::LeftUpperArm,
        HumanBone::RightUpperArm => SegmentId::RightUpperArm,
        HumanBone::LeftLowerArm => SegmentId::LeftForearm,
        HumanBone::RightLowerArm => SegmentId::RightForearm,
        HumanBone::LeftHand => SegmentId::LeftHand,
        HumanBone::RightHand => SegmentId::RightHand,
        HumanBone::LeftUpperLeg => SegmentId::LeftThigh,
        HumanBone::RightUpperLeg => SegmentId::RightThigh,
        HumanBone::LeftLowerLeg => SegmentId::LeftShin,
        HumanBone::RightLowerLeg => SegmentId::RightShin,
        HumanBone::LeftFoot => SegmentId::LeftFoot,
        HumanBone::RightFoot => SegmentId::RightFoot,
        _ => return None,
    })
}

/// The bones that `segment` is, the nearest to its children first. The first that a skeleton has moves the segment,
/// and those after it are helpers on the way there.
pub fn bones_of(segment: SegmentId) -> impl Iterator<Item = HumanBone> {
    // A humanoid's bones are in order from the hips out.
    HumanBone::ALL.iter().rev().copied().filter(move |&bone| segment_of(bone) == Some(segment))
}

/// `profile` as a body on `skeleton`, whose ID is `id`: [`Body::new`] on a cooked skeleton.
pub fn body_on(
    profile: Physique,
    id: AssetId,
    skeleton: &ArchivedSkeleton,
) -> Result<Option<Body>, PhysiqueError> {
    let parent = |joint| skeleton.parent(joint).map(|parent| parent as u16);
    let parents: Vec<_> = (0..skeleton.len()).map(parent).collect();
    let rest = |joint: &ArchivedJointTransform| {
        let JointTransform { translation, rotation, scale } = joint.to_native();
        Transform {
            translation: translation.into(),
            rotation: Quat::from_array(rotation),
            scale: scale.into(),
        }
    };
    let rest: Vec<_> = skeleton.rest.iter().map(rest).collect();
    Body::new(profile, id, Joints { parents: &parents, rest: &rest })
}

/// A body document that can't be used.
#[derive(Debug, thiserror::Error)]
pub enum PhysiqueDocumentError {
    /// Boxed: RON's errors are large.
    #[error(transparent)]
    Document(Box<DocumentError>),
    /// What's wrong with it, and where in it: `skin.within.LeftThigh`.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
}

/// A mesh's body document, `<name>.body.ron` beside its source: what its author says of its body that the cook
/// can't see. It changes that mesh's profile alone. Lengths are in metres, and points and directions in the model's
/// space as its skeleton rests.
///
/// What it says of one side stands for both, unless it says something of the other side too or the body is
/// [`asymmetric`](Self::asymmetric). Limits aren't mirrored: a joint's are its own.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::assets"]
#[serde(deny_unknown_fields, default)]
pub struct PhysiqueOverride {
    /// Its left and right differ: each is fitted to its own skin, where otherwise the two mirror each other.
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    pub asymmetric: bool,
    /// What of the mesh isn't the body.
    #[serde(skip_serializing_if = "is_default")]
    pub skin: SkinOverride,
    /// Capsules to take as they stand here, not fitted.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub proxies: BTreeMap<ProxyId, ProxyOverride>,
    /// Standard anchors, by the names in [`ANCHORS`](sapphire_body::ANCHORS).
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub anchors: BTreeMap<String, AnchorOverride>,
    /// How far a proxy's flesh can be pressed in: 0 for not at all.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub soft: BTreeMap<ProxyId, f32>,
    /// What the whole body weighs, in kilograms, by a person's shares. The cook's own where it's left out.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub weight: Option<f32>,
    /// What a segment weighs, in kilograms, whatever `weight` is: the whole weighs so much more or less.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub masses: BTreeMap<SegmentId, f32>,
    /// Where a foot comes to rest that nobody holds.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub resting: BTreeMap<SegmentId, RestOverride>,
    /// Joint limits, which no clip then widens.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<SegmentId, LimitOverride>,
}

impl Versioned for PhysiqueOverride {
    /// 1: M7 I2, with `weight` and `masses` since the ragdoll's document lost its own, and `resting`.
    const VERSION: u32 = 1;
}

/// What a fit leaves out besides hair, eyes and the inside of a mouth: a skirt, a cape, a pack.
#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct SkinOverride {
    /// Material slots, by name.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub slots: Vec<String>,
    /// Material regions, by number.
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub regions: Vec<u8>,
    /// How far from the bone a segment's own skin reaches. What it moves past that hangs on it.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub within: BTreeMap<SegmentId, f32>,
}

/// A capsule by hand.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ProxyOverride {
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius_a: f32,
    pub radius_b: f32,
}

/// What a document sets of an anchor. What it leaves out stays where the cook found it.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct AnchorOverride {
    #[serde(skip_serializing_if = "Option::is_none")]
    pub point: Option<[f32; 3]>,
    /// Of any length.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub normal: Option<[f32; 3]>,
    /// Of any length. The part of it along the normal is dropped.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub tangent: Option<[f32; 3]>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub radius: Option<f32>,
}

/// What a document sets of how a loose foot rests. What it leaves out stays the cook's.
#[derive(Clone, Copy, Debug, Default, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields, default)]
pub struct RestOverride {
    /// How far its toes hang from how the skeleton rests, in degrees, or below 0 how far they're up. Within the foot's limit.
    /// The cook's own is 22.5: on a skeleton that has its feet pitched it comes on top of that, so set this there.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub down: Option<f32>,
    /// Its spring's, in newton metres a radian, no weaker than the foot's weight pulls at the ankle. 0 for a foot that stays as
    /// it falls.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub stiffness: Option<f32>,
}

/// A joint's bounds in degrees from its [`JointLimit`](sapphire_body::JointLimit)'s `reference`, as that has them. A
/// joint takes the kind that it is.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LimitOverride {
    SwingTwist {
        swing: [f32; 4],
        twist: [f32; 2],
    },
    /// An elbow or a knee. Where `turn` is left out, that stays the cook's, and the clips still widen it.
    Hinge {
        range: [f32; 2],
        #[serde(default, skip_serializing_if = "Option::is_none")]
        turn: Option<[f32; 2]>,
    },
    /// A hand. `twist` is of the whole turn from the upper arm to the hand, the forearm's in it.
    Wrist {
        swing: [f32; 4],
        twist: [f32; 2],
    },
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl PhysiqueOverride {
    /// Reads a document and checks what it can say by itself.
    pub fn parse(text: &str) -> Result<Self, PhysiqueDocumentError> {
        let document: Self = sapphire_serialize::from_ron(text)
            .map_err(|error| PhysiqueDocumentError::Document(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field.
    pub fn check(&self) -> Result<(), PhysiqueDocumentError> {
        let above_zero = |field: String, value: f32| {
            if positive(value) {
                Ok(())
            } else {
                Err(invalid(field, format!("{value} isn't a length above zero")))
            }
        };
        for (segment, within) in &self.skin.within {
            above_zero(format!("skin.within.{segment:?}"), *within)?;
        }
        for (id, proxy) in &self.proxies {
            let field = format!("proxies.{id:?}");
            if !(finite(&proxy.a) && finite(&proxy.b)) {
                return Err(invalid(field, "an end isn't a point"));
            }
            for (name, radius) in [("radius_a", proxy.radius_a), ("radius_b", proxy.radius_b)] {
                if !(radius.is_finite() && radius >= LEAST_RADIUS) {
                    let problem = format!("{radius} is under the {LEAST_RADIUS} m a body is thick at least");
                    return Err(invalid(format!("{field}.{name}"), problem));
                }
            }
        }
        let mut named: BTreeMap<AnchorId, &str> = BTreeMap::new();
        for (name, anchor) in &self.anchors {
            let field = format!("anchors.{name}");
            let Some(number) = AnchorId::named(name) else {
                return Err(invalid(field, "a body has no anchor of that name"));
            };
            if let Some(other) = named.insert(number, name) {
                return Err(invalid(field, format!("it is the anchor that {other:?} already sets")));
            }
            if *anchor == AnchorOverride::default() {
                return Err(invalid(field, "it sets nothing: leave the anchor out to keep the cook's"));
            }
            if !anchor.point.is_none_or(|point| finite(&point)) {
                return Err(invalid(format!("{field}.point"), "it isn't a point"));
            }
            for (part, way) in [("normal", anchor.normal), ("tangent", anchor.tangent)] {
                let length = way.map(|way| way.iter().map(|part| part * part).sum::<f32>());
                if !length.is_none_or(|length| length.is_finite() && length > 1e-6) {
                    return Err(invalid(format!("{field}.{part}"), "it isn't a direction"));
                }
            }
            if let Some(radius) = anchor.radius {
                above_zero(format!("{field}.radius"), radius)?;
            }
        }
        for (id, compression) in &self.soft {
            if !(compression.is_finite() && *compression >= 0.0) {
                let problem = format!("{compression} isn't a depth, or 0 for none");
                return Err(invalid(format!("soft.{id:?}"), problem));
            }
        }
        let masses = self.masses.iter().map(|(id, mass)| (format!("masses.{id:?}"), *mass));
        for (field, mass) in self.weight.map(|weight| ("weight".to_owned(), weight)).into_iter().chain(masses)
        {
            if !positive(mass) {
                return Err(invalid(field, format!("{mass} isn't a weight above zero")));
            }
        }
        for (id, rest) in &self.resting {
            let field = format!("resting.{id:?}");
            if !id.is_foot() {
                return Err(invalid(field, "only a foot comes to rest somewhere"));
            }
            if *rest == RestOverride::default() {
                return Err(invalid(field, "it sets nothing: leave the foot out to keep the cook's"));
            }
            if let Some(down) = rest.down.filter(|down| !(-180.0..=180.0).contains(down)) {
                return Err(invalid(format!("{field}.down"), format!("{down} isn't an angle in degrees")));
            }
            if let Some(stiffness) =
                rest.stiffness.filter(|stiffness| !(0.0..=MOST_STIFFNESS).contains(stiffness))
            {
                let problem = format!("{stiffness} isn't a spring's stiffness, or 0 for none");
                return Err(invalid(format!("{field}.stiffness"), problem));
            }
        }
        for (id, limit) in &self.limits {
            let field = format!("limits.{id:?}");
            if *id == SegmentId::Pelvis {
                return Err(invalid(field, "the pelvis hangs from nothing"));
            }
            let around =
                |[least, most]: [f32; 2]| (-180.0..=0.0).contains(&least) && (0.0..=180.0).contains(&most);
            match *limit {
                LimitOverride::SwingTwist { swing: [a, b, c, d], twist }
                | LimitOverride::Wrist { swing: [a, b, c, d], twist } => {
                    if !(around([a, b]) && around([c, d])) {
                        return Err(invalid(
                            format!("{field}.swing"),
                            "a swing's two bounds about each axis are -180° to 0° and 0° to 180°",
                        ));
                    }
                    if !around(twist) {
                        return Err(invalid(
                            format!("{field}.twist"),
                            "a twist's bounds are -180° to 0° and 0° to 180°",
                        ));
                    }
                }
                LimitOverride::Hinge { range: [least, most], turn: rolls } => {
                    let turn = -180.0..=180.0;
                    if !(turn.contains(&least) && turn.contains(&most) && least <= most) {
                        return Err(invalid(
                            format!("{field}.range"),
                            "a hinge bends from its first bound to its second, in order, within ±180°",
                        ));
                    }
                    if !rolls.is_none_or(around) {
                        return Err(invalid(
                            format!("{field}.turn"),
                            "a hinge's turn about its length has bounds of -180° to 0° and 0° to 180°",
                        ));
                    }
                }
            }
        }
        Ok(())
    }
}

/// `document`'s entry for `part`, or the one its other side stands for, and whether it is mirrored.
pub fn on_either_side<K: Copy + Ord, V>(
    entries: &BTreeMap<K, V>,
    part: K,
    mirror: K,
    asymmetric: bool,
) -> Option<(&V, bool)> {
    let own = entries.get(&part).map(|entry| (entry, false));
    own.or_else(|| if asymmetric { None } else { entries.get(&mirror).map(|entry| (entry, true)) })
}

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> PhysiqueDocumentError {
    PhysiqueDocumentError::Invalid { field: field.into(), problem: problem.into() }
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_segment_is_a_bone_every_humanoid_has_or_may_ride_its_parent() {
        for &id in SegmentId::ALL {
            let bones: Vec<_> = bones_of(id).collect();
            let chest = [HumanBone::UpperChest, HumanBone::Chest];
            assert!(
                if id == SegmentId::Chest { bones == chest } else { bones.len() == 1 },
                "{id:?}: {bones:?}"
            );
            let required = bones.iter().all(|bone| HumanBone::REQUIRED.contains(bone));
            assert_eq!(required, !id.may_ride_parent(), "{id:?}");
        }
        let segments = HumanBone::REQUIRED.iter().filter(|&&bone| segment_of(bone).is_none());
        assert_eq!(segments.count(), 0);
    }

    const DOCUMENT: &str = r#"(
        type: "sapphire::assets::PhysiqueOverride",
        version: 1,
        data: (
            asymmetric: true,
            skin: (slots: ["Cape"], regions: [3], within: {LeftThigh: 0.09}),
            proxies: {Head: (a: (0.0, 1.5, 0.0), b: (0.0, 1.6, 0.0), radius_a: 0.1, radius_b: 0.09)},
            anchors: {"palm_l": (normal: (0.0, -2.0, 0.0), radius: 0.03)},
            soft: {Abdomen: 0.02, UpperChest: 0.0},
            weight: 52.0,
            masses: {LeftFoot: 1.6},
            resting: {LeftFoot: (down: 30.0, stiffness: 4.0)},
            limits: {
                Head: SwingTwist(swing: (-30.0, 40.0, -30.0, 30.0), twist: (-60.0, 60.0)),
                LeftShin: Hinge(range: (0.0, 140.0)),
                LeftForearm: Hinge(range: (0.0, 150.0), turn: (-80.0, 70.0)),
                LeftHand: Wrist(swing: (-75.0, 60.0, -20.0, 30.0), twist: (-90.0, 85.0)),
            },
        ),
    )"#;

    #[test]
    fn a_document_reads_and_writes() {
        let document = PhysiqueOverride::parse(DOCUMENT).expect("parses");
        assert_eq!(document.skin.within[&SegmentId::LeftThigh], 0.09);
        let shin = LimitOverride::Hinge { range: [0.0, 140.0], turn: None };
        assert_eq!(document.limits[&SegmentId::LeftShin], shin);
        let forearm = LimitOverride::Hinge { range: [0.0, 150.0], turn: Some([-80.0, 70.0]) };
        assert_eq!(document.limits[&SegmentId::LeftForearm], forearm);
        assert_eq!(document.anchors["palm_l"].point, None);
        assert_eq!((document.weight, document.masses[&SegmentId::LeftFoot]), (Some(52.0), 1.6));
        let foot = RestOverride { down: Some(30.0), stiffness: Some(4.0) };
        assert_eq!(document.resting[&SegmentId::LeftFoot], foot);
        let text = sapphire_serialize::to_ron(&document).expect("writes");
        assert_eq!(PhysiqueOverride::parse(&text).expect("reads what it wrote"), document);
        let empty = sapphire_serialize::to_ron(&PhysiqueOverride::default()).expect("writes");
        assert_eq!(PhysiqueOverride::parse(&empty).expect("reads"), PhysiqueOverride::default());
    }

    #[test]
    fn a_field_nobody_knows_is_refused() {
        for (known, unknown) in [
            ("asymmetric:", "symmetric:"),
            ("slots:", "materials:"),
            ("radius_a:", "radius:"),
            ("normal:", "facing:"),
            ("LeftThigh:", "LeftTail:"),
            ("down:", "up:"),
            ("range:", "bounds:"),
            ("turn:", "roll:"),
        ] {
            let text = DOCUMENT.replacen(known, unknown, 1);
            assert!(PhysiqueOverride::parse(&text).is_err(), "{unknown}");
        }
    }

    /// One bad document per check: the message names the field.
    #[test]
    fn a_bad_document_names_the_field() {
        for (good, bad, field) in [
            ("LeftThigh: 0.09", "LeftThigh: 0.0", "skin.within.LeftThigh"),
            ("radius_b: 0.09", "radius_b: 0.01", "proxies.Head.radius_b"),
            ("palm_l", "palm_m", "anchors.palm_m"),
            ("{\"palm_l", "{\"mouth\": (radius: 0.02), \"mouth_centre", "anchors.mouth_centre"),
            ("normal: (0.0, -2.0, 0.0), radius: 0.03", "", "anchors.palm_l"),
            ("-2.0", "0.0", "anchors.palm_l.normal"),
            ("radius: 0.03", "radius: -0.03", "anchors.palm_l.radius"),
            ("Abdomen: 0.02", "Abdomen: -0.02", "soft.Abdomen"),
            ("resting: {LeftFoot", "resting: {LeftShin", "resting.LeftShin"),
            ("(down: 30.0, stiffness: 4.0)", "()", "resting.LeftFoot"),
            ("down: 30.0", "down: 190.0", "resting.LeftFoot.down"),
            ("stiffness: 4.0", "stiffness: -4.0", "resting.LeftFoot.stiffness"),
            ("(-30.0, 40.0", "(30.0, 40.0", "limits.Head.swing"),
            ("(-60.0, 60.0)", "(-60.0, 190.0)", "limits.Head.twist"),
            ("(0.0, 140.0)", "(150.0, 140.0)", "limits.LeftShin.range"),
            ("(-80.0, 70.0)", "(10.0, 70.0)", "limits.LeftForearm.turn"),
            ("(-75.0, 60.0", "(-75.0, 190.0", "limits.LeftHand.swing"),
            ("(-90.0, 85.0)", "(-190.0, 85.0)", "limits.LeftHand.twist"),
            ("Head: SwingTwist", "Pelvis: SwingTwist", "limits.Pelvis"),
        ] {
            let text = DOCUMENT.replacen(good, bad, 1);
            match PhysiqueOverride::parse(&text) {
                Err(PhysiqueDocumentError::Invalid { field: named, .. }) => assert_eq!(named, field),
                other => panic!("{field}: {other:?}"),
            }
        }
    }

    #[test]
    fn one_side_stands_for_both_until_the_other_has_its_own() {
        let (left, right) = (SegmentId::LeftThigh, SegmentId::RightThigh);
        let one = BTreeMap::from([(left, 1)]);
        assert_eq!(on_either_side(&one, left, right, false), Some((&1, false)));
        assert_eq!(on_either_side(&one, right, left, false), Some((&1, true)));
        assert_eq!(on_either_side(&one, right, left, true), None);
        let both = BTreeMap::from([(left, 1), (right, 2)]);
        assert_eq!(on_either_side(&both, right, left, false), Some((&2, false)));
    }
}
