//! Cooked body profiles (`.sphysique`, M7 I2): what a humanoid's body is made of, for what poses two of them
//! against each other. A profile says how the body splits into segments and which joints move them, how heavy
//! and how strong each is and how far it bends, how thick it is, and where on its skin a contact can land.
//!
//! - **One profile per mesh.** Five kinds can share a skeleton and be five different bodies, so its ID derives
//!   from the mesh's ([`Physique::id`]), and **a reader finds it from the mesh it draws**, never from the
//!   skeleton. A character variant that keeps its base's mesh uses its base's profile. The profile names the
//!   skeleton it was cooked on ([`Physique::rig`]), and [`Physique::body_on`] refuses it on any other.
//! - **Masses, joints and limits are the skeleton's ragdoll's** ([`crate::ragdoll`]), after its override
//!   document, for every mesh on that skeleton: the ragdoll's bodies are the physical ones, and the two agree.
//!   A broad kind that shares a slim one's skeleton weighs what the slim one does until it has a ragdoll of its
//!   own. Measures, proxies, anchors and soft regions are the mesh's.
//! - **[`SegmentId`]**: always 19 segments, whatever the skeleton maps. A missing chest, neck or clavicle rides
//!   its parent without moving ([`SegmentBinding::FixedParent`]).
//! - **[`ProxyId`]**: 18 tapered capsules, the body's thickness. The chest has two, one above the other, and
//!   the clavicles none.
//! - **Anchors** ([`ANCHORS`]): 67 named points on the skin, whose numbers are `sapphire_contact`'s. That crate
//!   and this one don't know each other, so a test in the pipeline holds the numbers together.
//!
//! **Frames.** Metres, radians and kilograms, at the scale the mesh was made. A segment's frame is its joint's as
//! the skeleton rests, or its fixed frame, and every point, axis and turn here is in its segment's unless it
//! says otherwise. Quaternions are `[x, y, z, w]`.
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
//!         limits: {Head: SwingTwist(swing: (-30.0, 40.0, -30.0, 30.0), twist: (-60.0, 60.0))},
//!     ),
//! )
//! ```
//!
//! A profile with no segments is the cook's "none", as an empty ragdoll is: the skeleton's map can't make one,
//! and a cook warning says why. Nothing at run time reads a profile yet.

use std::collections::BTreeMap;

use bevy_reflect::TypePath;
use sapphire_reflect::Versioned;
use sapphire_serialize::cooked::{self, AlignedVec, CookedError};
use sapphire_serialize::{AssetId, DocumentError};
use serde::{Deserialize, Serialize};

use crate::skeleton::{ArchivedSkeleton, NO_PARENT};

/// What a cooked body profile's file name ends with.
pub const PHYSIQUE_EXTENSION: &str = "sphysique";
/// The sub-asset of a mesh a body profile is, whose ID derives from this and the mesh's.
pub const PHYSIQUE_SUB_ASSET: &str = "physique";
/// What a mesh's body document's file name ends with, after the source's own up to its first dot.
pub const PHYSIQUE_DOCUMENT_EXTENSION: &str = "body.ron";
/// The most [`Physique::soft`] regions.
pub const MAX_SOFT_REGIONS: usize = 16;
/// The most [`Physique::self_pairs`]. The cook's list is this long already.
pub const MAX_SELF_PAIRS: usize = 32;
/// The thinnest a proxy may be, in metres: a rigid core this thick stays when the flesh is pressed in.
pub const LEAST_RADIUS: f32 = 0.012;
/// The longest any length in a profile may be, in metres. No body here is near it, and a finite but absurd number
/// from a damaged file would overflow the first sum a solver makes of it.
pub const MOST_LENGTH: f32 = 100.0;
/// The most a segment may weigh, in kilograms, for the same reason: more than a whole body [`MOST_LENGTH`] tall does.
pub const MOST_MASS: f32 = 1.0e8;
/// The most torque a segment may hold, in newton metres: three times the weight of [`MOST_MASS`], [`MOST_LENGTH`]
/// out from its joint.
pub const MOST_TORQUE: f32 = 3.0e11;
/// The most a segment's frequency in hertz, its damping ratio and its pose weight may be.
pub const MOST_FACTOR: f32 = 1000.0;
/// The first number of a body's own anchors. Those from [`ANCHORS`]' end to it are reserved.
pub const FIRST_CUSTOM_ANCHOR: u8 = 72;
/// One past the last number an anchor may have.
pub const ANCHOR_LIMIT: u8 = 104;

/// The standard anchors by number: head, neck, torso, pelvis, arms and legs, left before right, then the lips and
/// the tongue. A number never changes, since contacts are authored by it.
#[rustfmt::skip]
pub const ANCHORS: [&str; 67] = [
    "crown", "occiput", "forehead", "mouth_centre", "chin", "cheek_l", "cheek_r", "ear_l", "ear_r",
    "nape", "neck_side_l", "neck_side_r",
    "shoulder_top_l", "shoulder_top_r", "sternum", "chest_front_l", "chest_front_r", "chest_under", "upper_back",
    "scapula_l", "scapula_r", "mid_back", "belly", "waist_l", "waist_r", "lower_back",
    "pelvis_front", "sacrum", "hip_side_l", "hip_side_r", "seat_l", "seat_r",
    "upper_arm_l", "upper_arm_r", "elbow_l", "elbow_r", "forearm_l", "forearm_r", "palm_l", "palm_r",
    "hand_back_l", "hand_back_r", "fingertips_l", "fingertips_r",
    "thigh_front_l", "thigh_front_r", "thigh_inner_l", "thigh_inner_r", "thigh_outer_l", "thigh_outer_r",
    "thigh_back_l", "thigh_back_r", "knee_l", "knee_r", "shin_l", "shin_r", "calf_l", "calf_r",
    "heel_l", "heel_r", "ball_l", "ball_r", "instep_l", "instep_r",
    "lip_upper", "lip_lower", "tongue_tip",
];

/// The number of the standard anchor called `name`. `mouth` is another name for `mouth_centre`.
#[must_use]
pub fn anchor_named(name: &str) -> Option<u8> {
    let name = if name == "mouth" { "mouth_centre" } else { name };
    ANCHORS.iter().position(|known| *known == name).map(|index| index as u8)
}

/// The anchor standing for the part of the body that standard anchor `anchor` moves: a hand's palm for its back
/// and fingertips, a foot's heel for its ball and instep, and itself for the rest.
#[must_use]
pub const fn standard_effector(anchor: u8) -> u8 {
    match anchor {
        40..=43 => 38 + anchor % 2,
        60..=63 => 58 + anchor % 2,
        anchor => anchor,
    }
}

macro_rules! parts {
    ($(#[$meta:meta])* $name:ident { $($part:ident $mirror:ident,)+ }) => {
        $(#[$meta])*
        #[derive(
            Clone, Copy, Debug, PartialEq, Eq, Hash, PartialOrd, Ord, Serialize, Deserialize, rkyv::Archive,
            rkyv::Serialize, rkyv::Deserialize,
        )]
        #[rkyv(derive(Clone, Copy, Debug, PartialEq, Eq))]
        #[repr(u8)]
        pub enum $name {
            $($part,)+
        }

        impl $name {
            /// Every one, by number.
            pub const ALL: &'static [Self] = &[$(Self::$part,)+];

            /// Its number.
            #[must_use]
            pub const fn index(self) -> usize {
                self as usize
            }

            /// The same part of the body's other side, or itself on the middle line.
            #[must_use]
            pub const fn mirror(self) -> Self {
                match self {
                    $(Self::$part => Self::$mirror,)+
                }
            }
        }
    };
}

parts! {
    /// A segment of the solved body, parents before children. Its number is `sapphire_contact`'s.
    SegmentId {
        Pelvis Pelvis,
        Abdomen Abdomen,
        Chest Chest,
        Neck Neck,
        Head Head,
        LeftClavicle RightClavicle,
        RightClavicle LeftClavicle,
        LeftUpperArm RightUpperArm,
        RightUpperArm LeftUpperArm,
        LeftForearm RightForearm,
        RightForearm LeftForearm,
        LeftHand RightHand,
        RightHand LeftHand,
        LeftThigh RightThigh,
        RightThigh LeftThigh,
        LeftShin RightShin,
        RightShin LeftShin,
        LeftFoot RightFoot,
        RightFoot LeftFoot,
    }
}

impl SegmentId {
    /// The segment it hangs from: none for the pelvis.
    #[must_use]
    pub const fn parent(self) -> Option<Self> {
        Some(match self {
            Self::Pelvis => return None,
            Self::Abdomen | Self::LeftThigh | Self::RightThigh => Self::Pelvis,
            Self::Chest => Self::Abdomen,
            Self::Neck | Self::LeftClavicle | Self::RightClavicle => Self::Chest,
            Self::Head => Self::Neck,
            Self::LeftUpperArm => Self::LeftClavicle,
            Self::RightUpperArm => Self::RightClavicle,
            Self::LeftForearm => Self::LeftUpperArm,
            Self::RightForearm => Self::RightUpperArm,
            Self::LeftHand => Self::LeftForearm,
            Self::RightHand => Self::RightForearm,
            Self::LeftShin => Self::LeftThigh,
            Self::RightShin => Self::RightThigh,
            Self::LeftFoot => Self::LeftShin,
            Self::RightFoot => Self::RightShin,
        })
    }

    /// Whether it hangs by a hinge, an elbow or a knee: its limit is [`JointLimit::Hinge`]. The pelvis is
    /// [`JointLimit::Free`], and every other joint swings and twists.
    #[must_use]
    pub const fn is_hinged(self) -> bool {
        matches!(self, Self::LeftForearm | Self::RightForearm | Self::LeftShin | Self::RightShin)
    }

    /// Whether a skeleton may lack it, so that it rides its parent.
    #[must_use]
    pub const fn may_ride_parent(self) -> bool {
        matches!(self, Self::Chest | Self::Neck | Self::LeftClavicle | Self::RightClavicle)
    }
}

parts! {
    /// One of the capsules that give the body its thickness, by number.
    ProxyId {
        Pelvis Pelvis,
        Abdomen Abdomen,
        LowerChest LowerChest,
        UpperChest UpperChest,
        Neck Neck,
        Head Head,
        LeftUpperArm RightUpperArm,
        RightUpperArm LeftUpperArm,
        LeftForearm RightForearm,
        RightForearm LeftForearm,
        LeftHand RightHand,
        RightHand LeftHand,
        LeftThigh RightThigh,
        RightThigh LeftThigh,
        LeftShin RightShin,
        RightShin LeftShin,
        LeftFoot RightFoot,
        RightFoot LeftFoot,
    }
}

impl ProxyId {
    /// The segment it rides.
    #[must_use]
    pub const fn segment(self) -> SegmentId {
        match self {
            Self::Pelvis => SegmentId::Pelvis,
            Self::Abdomen => SegmentId::Abdomen,
            Self::LowerChest | Self::UpperChest => SegmentId::Chest,
            Self::Neck => SegmentId::Neck,
            Self::Head => SegmentId::Head,
            Self::LeftUpperArm => SegmentId::LeftUpperArm,
            Self::RightUpperArm => SegmentId::RightUpperArm,
            Self::LeftForearm => SegmentId::LeftForearm,
            Self::RightForearm => SegmentId::RightForearm,
            Self::LeftHand => SegmentId::LeftHand,
            Self::RightHand => SegmentId::RightHand,
            Self::LeftThigh => SegmentId::LeftThigh,
            Self::RightThigh => SegmentId::RightThigh,
            Self::LeftShin => SegmentId::LeftShin,
            Self::RightShin => SegmentId::RightShin,
            Self::LeftFoot => SegmentId::LeftFoot,
            Self::RightFoot => SegmentId::RightFoot,
        }
    }
}

/// What the measures, proxies and anchors come from.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum FitSource {
    /// The mesh's skin.
    Mesh,
    /// The skeleton's proportions alone, for a mesh with too little skin to fit.
    RigOnly,
}

/// A body's sizes, in metres and kilograms, as it stands at rest. A limb's is its left and right averaged.
#[derive(
    Clone, Copy, Debug, Default, PartialEq, Serialize, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize,
)]
#[rkyv(derive(Debug))]
pub struct BodyMeasures {
    /// From its soles to its crown.
    pub stature: f32,
    /// Of the hip sockets' middle, over its soles.
    pub hip_height: f32,
    /// Front to back.
    pub chest_depth: f32,
    /// Between the shoulder pivots.
    pub shoulder_width: f32,
    /// Between the hip sockets.
    pub hip_width: f32,
    pub upper_arm: f32,
    pub forearm: f32,
    /// From the wrist to the end of its skin.
    pub hand: f32,
    pub thigh: f32,
    pub shin: f32,
    /// From the heel to the end of its skin.
    pub foot: f32,
    /// The segments' masses together.
    pub mass: f32,
}

/// Consecutive entries of [`Physique::joint_paths`].
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct Span {
    pub first: u16,
    pub count: u16,
}

/// What moves a segment.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum SegmentBinding {
    /// The skeleton's joint. `helpers` are the joints between it and the nearest segment above that has a joint
    /// of its own, or the skeleton's root, from the top down: they keep their locals.
    Joint { joint: u16, helpers: Span },
    /// The skeleton has no such joint: it stays where it rests in its parent segment's frame.
    FixedParent { translation: [f32; 3], rotation: [f32; 4] },
}

/// How hard a segment holds its pose: a damped spring about its pivot.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct SegmentStrength {
    pub frequency_hz: f32,
    pub damping_ratio: f32,
    /// In newton metres.
    pub max_torque: f32,
}

/// How far a segment turns against its parent, in radians.
///
/// The turn is `r = reference⁻¹ · q`, where `q` is the segment's rotation in its parent's frame. `reference` is how
/// the segment rests, but for a shoulder and a hip: theirs is the middle of where they go, the arm out to its side
/// and 15° forward and the thigh 20° forward, so that no swing they are allowed comes near a half turn, where a
/// twist means nothing.
///
/// A joint's own clip can hold it past its limit: the cook widens a limit only as far as a body goes. So whoever
/// keeps a limit never pulls a joint back that its clip holds past it, and only stops it going further.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum JointLimit {
    /// `r` is a swing after a twist about `twist_axis`. The swing's rotation vector has one part about
    /// `swing_axis` and one about `twist_axis × swing_axis`. Each has its own bounds, which `swing` holds as
    /// least and most of the first, then of the second. Between two axes the bound is the ellipse through theirs,
    /// so four equal bounds are a cone.
    SwingTwist {
        twist_axis: [f32; 3],
        swing_axis: [f32; 3],
        reference: [f32; 4],
        swing: [f32; 4],
        twist: [f32; 2],
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// `r` turns about `axis` alone, from `range`'s first to its last, and strays off it by `slack` at most.
    ///
    /// **A positive turn bends the joint,** from how it rests, and a negative one straightens it and then goes past.
    /// The far end sets off along `axis` × (the way from the joint to it): a hand forward, a foot back. Read each
    /// joint's own axis: how the two sides' compare depends on how the arms rest (opposite in a T-pose, the same
    /// where they hang).
    Hinge {
        axis: [f32; 3],
        reference: [f32; 4],
        range: [f32; 2],
        slack: f32,
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// It turns freely: the pelvis.
    Free,
}

/// One segment of the body.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct Segment {
    pub id: SegmentId,
    pub parent: Option<SegmentId>,
    pub binding: SegmentBinding,
    /// Whether a solver moves it as well as turning it: the pelvis alone.
    pub has_solved_translation: bool,
    pub strength: SegmentStrength,
    pub mass: f32,
    /// About its middle of mass, along the axes `inertia_turn` gives, in kg·m².
    pub inertia: [f32; 3],
    /// The turn from the axes of `inertia` to the segment's frame.
    pub inertia_turn: [f32; 4],
    /// Its middle of mass.
    pub com_offset: [f32; 3],
    pub limit: JointLimit,
    /// How much a solver resists moving it away from its pose, against the others.
    pub pose_weight: f32,
}

/// A capsule with a radius at each end.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct BodyProxy {
    pub id: ProxyId,
    pub segment: SegmentId,
    pub a: [f32; 3],
    pub b: [f32; 3],
    pub radius_a: f32,
    pub radius_b: f32,
}

/// A place on the skin that a contact can name.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct BodyAnchor {
    /// Its number: a place in [`ANCHORS`], or from [`FIRST_CUSTOM_ANCHOR`] on for the body's own.
    pub id: u8,
    /// The anchor standing for the part of the body it moves ([`standard_effector`]).
    pub effector: u8,
    pub segment: SegmentId,
    pub proxy: ProxyId,
    /// On the skin.
    pub point: [f32; 3],
    /// Out of the skin.
    pub normal: [f32; 3],
    /// Along the skin, the way the anchor points: a palm's toward its fingers.
    pub tangent: [f32; 3],
    /// How far the point is outside its proxy, below zero inside it.
    pub offset: f32,
    /// How far around the point the anchor stands for the skin.
    pub radius: f32,
    /// Its place in [`Physique::soft`].
    pub region: Option<u8>,
}

/// Where a proxy's flesh gives. Its number is its place in [`Physique::soft`]. A proxy with no region there gives
/// nothing at all.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct SoftRegion {
    pub proxy: ProxyId,
    pub center: [f32; 3],
    /// Half its size along the segment's axes.
    pub extent: [f32; 3],
    /// How far it can be pressed in, which leaves the proxy at least [`LEAST_RADIUS`] thick.
    pub compression_m: f32,
    /// How far it is pressed in by a contact at rest.
    pub rest_depth_m: f32,
    /// How far past its edge it fades out.
    pub falloff_m: f32,
    /// The share of the pressed volume that swells up around the contact.
    pub bulge: f32,
    pub bulge_width_m: f32,
}

/// Two of the body's own proxies that can meet.
#[derive(Clone, Copy, Debug, PartialEq, Eq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct SelfPair {
    pub a: ProxyId,
    pub b: ProxyId,
    /// A solver keeps the two apart.
    pub keep_out: bool,
    /// Their skins press each other in.
    pub deform: bool,
}

/// A cooked body profile. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
#[type_path = "sapphire::assets"]
pub struct Physique {
    /// The skeleton its joints are in.
    pub rig: AssetId,
    pub joint_count: u16,
    pub fit: FitSource,
    pub measures: BodyMeasures,
    /// Every [`SegmentId`], by number; none for the cook's "none".
    pub segments: Vec<Segment>,
    /// The segments' helper joints, each segment's after the last one's.
    pub joint_paths: Vec<u16>,
    /// Every [`ProxyId`], by number.
    pub proxies: Vec<BodyProxy>,
    /// Every standard anchor by number, then the body's own.
    pub anchors: Vec<BodyAnchor>,
    /// Everywhere the body gives. A proxy that none of them is on is hard.
    pub soft: Vec<SoftRegion>,
    /// The body's own parts that a pose most often brings together, chosen by hand: the two hands, thighs, shins and
    /// feet, each arm with the torso, each forearm and hand with its own side's thigh, and each limb's two halves.
    /// **It isn't all that can meet,** and the cook's list has no room for more ([`MAX_SELF_PAIRS`]). It leaves out a
    /// hand on the head or the neck, crossed arms, a hand on the other arm or thigh, and crossed legs but for their
    /// like parts. A reader that needs one of those tests the two proxies itself.
    pub self_pairs: Vec<SelfPair>,
}

impl Versioned for Physique {
    /// 1: M7 I2.
    const VERSION: u32 = 1;
}

/// A body profile that can't be read.
#[derive(Debug, thiserror::Error)]
pub enum PhysiqueAssetError {
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// Cooked data that isn't what any cook writes.
    #[error("cooked body profile is damaged: {0}")]
    Damaged(String),
    /// A good profile, worn by a skeleton it wasn't cooked on.
    #[error("the body profile isn't this skeleton's: {0}")]
    OtherRig(String),
    /// Boxed: RON's errors are large.
    #[error(transparent)]
    Document(Box<DocumentError>),
    /// What's wrong with a body document, and where in it: `skin.within.LeftThigh`.
    #[error("`{field}`: {problem}")]
    Invalid { field: String, problem: String },
}

impl Physique {
    /// The ID of the body profile of the mesh `mesh`: what a reader loads for the mesh it draws.
    #[must_use]
    pub fn id(mesh: AssetId) -> AssetId {
        mesh.sub_asset(PHYSIQUE_SUB_ASSET)
    }

    /// The cook's "none", for a mesh on `rig` it can't make a body profile of.
    #[must_use]
    pub fn none(rig: AssetId) -> Self {
        Self {
            rig,
            joint_count: 0,
            fit: FitSource::RigOnly,
            measures: BodyMeasures::default(),
            segments: Vec::new(),
            joint_paths: Vec::new(),
            proxies: Vec::new(),
            anchors: Vec::new(),
            soft: Vec::new(),
            self_pairs: Vec::new(),
        }
    }

    /// Whether it is the cook's "none".
    #[must_use]
    pub fn is_none(&self) -> bool {
        self.segments.is_empty()
    }

    /// Writes it, checked as a reader checks it: the same bytes for the same profile, every time.
    pub fn to_cooked(&self) -> Result<AlignedVec, PhysiqueAssetError> {
        self.check().map_err(PhysiqueAssetError::Damaged)?;
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, whose start must be 16-byte aligned, checking the envelope, the archive and
    /// everything it says by itself. That it fits a skeleton is [`Self::body_on`].
    pub fn read(bytes: &[u8]) -> Result<&ArchivedPhysique, PhysiqueAssetError> {
        let archived = cooked::access::<Self>(bytes)?;
        archived.to_native().check().map_err(PhysiqueAssetError::Damaged)?;
        Ok(archived)
    }

    /// [`Self::read`], then a copy out of the archive.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, PhysiqueAssetError> {
        Ok(Self::read(bytes)?.to_native())
    }

    /// The joint that moves segment `id`, or the one that moves the nearest segment above it that has one.
    #[must_use]
    pub fn moving_joint(&self, id: SegmentId) -> Option<u16> {
        let mut at = Some(id);
        while let Some(id) = at {
            if let SegmentBinding::Joint { joint, .. } = self.segments.get(id.index())?.binding {
                return Some(joint);
            }
            at = id.parent();
        }
        None
    }

    /// It as a body on `skeleton`, whose ID is `id`: what a reader asks for before it uses any of it. None where it
    /// is the cook's "none", which has no segments, proxies or anchors to look up. Refused unless it was cooked on
    /// that skeleton and every segment's path is one the skeleton has.
    pub fn body_on(
        &self,
        id: AssetId,
        skeleton: &ArchivedSkeleton,
    ) -> Result<Option<&Self>, PhysiqueAssetError> {
        let other = |problem: String| Err(PhysiqueAssetError::OtherRig(problem));
        if self.rig != id {
            return other(format!("it was cooked on {}, not {id}", self.rig));
        }
        if self.is_none() {
            return Ok(None);
        }
        if skeleton.len() != usize::from(self.joint_count) {
            return other(format!("it has {} joints, not {}", skeleton.len(), self.joint_count));
        }
        for segment in &self.segments {
            let SegmentBinding::Joint { joint, helpers } = segment.binding else { continue };
            let mut above = segment.id.parent().and_then(|parent| self.moving_joint(parent));
            let path = &self.joint_paths[usize::from(helpers.first)..][..usize::from(helpers.count)];
            for &step in path.iter().chain([&joint]) {
                let parent = skeleton.parents[usize::from(step)].to_native();
                if (parent != NO_PARENT).then_some(parent) != above {
                    return other(format!("joint {step} isn't where {:?}'s path has it", segment.id));
                }
                above = Some(step);
            }
        }
        Ok(Some(self))
    }

    /// Everything a profile says that needs nothing else to check.
    fn check(&self) -> Result<(), String> {
        if self.is_none() {
            let empty = self.joint_paths.is_empty()
                && self.proxies.is_empty()
                && self.anchors.is_empty()
                && self.soft.is_empty()
                && self.self_pairs.is_empty();
            return if empty { Ok(()) } else { Err("it has parts and no segments".into()) };
        }
        self.check_segments()?;
        self.check_measures()?;
        self.check_proxies()?;
        self.check_soft()?;
        self.check_anchors()?;
        self.check_self_pairs()
    }

    fn check_measures(&self) -> Result<(), String> {
        let BodyMeasures {
            stature,
            hip_height,
            chest_depth,
            shoulder_width,
            hip_width,
            upper_arm,
            forearm,
            hand,
            thigh,
            shin,
            foot,
            mass,
        } = self.measures;
        let lengths = [
            stature,
            hip_height,
            chest_depth,
            shoulder_width,
            hip_width,
            upper_arm,
            forearm,
            hand,
            thigh,
            shin,
            foot,
        ];
        if !(lengths.into_iter().all(length) && positive(mass)) {
            return Err(format!("a measure isn't above zero, or is over {MOST_LENGTH} m"));
        }
        let total: f64 = self.segments.iter().map(|segment| f64::from(segment.mass)).sum();
        if (total - f64::from(mass)).abs() > total * 1e-5 {
            return Err(format!("it weighs {mass} kg and its segments {total} kg"));
        }
        Ok(())
    }

    fn check_segments(&self) -> Result<(), String> {
        if !self.segments.iter().map(|segment| segment.id).eq(SegmentId::ALL.iter().copied()) {
            return Err("its segments aren't the 19 in order".into());
        }
        let mut owned = vec![false; usize::from(self.joint_count)];
        let mut own = |joint: u16| {
            let owned = owned.get_mut(usize::from(joint));
            let free = owned.is_some_and(|owned| !std::mem::replace(owned, true));
            if free {
                Ok(())
            } else {
                Err(format!("joint {joint} isn't there, or two segments' paths have it"))
            }
        };
        let mut paths = 0;
        for segment in &self.segments {
            let name = segment.id;
            if segment.parent != name.parent() {
                return Err(format!("{name:?} hangs from the wrong segment"));
            }
            match segment.binding {
                SegmentBinding::Joint { joint, helpers } => {
                    let end = paths + usize::from(helpers.count);
                    if usize::from(helpers.first) != paths || end > self.joint_paths.len() {
                        return Err(format!("{name:?}'s path isn't after the one before"));
                    }
                    self.joint_paths[paths..end].iter().try_for_each(|&joint| own(joint))?;
                    own(joint)?;
                    paths = end;
                }
                SegmentBinding::FixedParent { translation, rotation } => {
                    if !name.may_ride_parent() {
                        return Err(format!("{name:?} needs a joint of its own"));
                    }
                    if !(place(&translation) && unit(&rotation)) {
                        return Err(format!("{name:?}'s fixed frame isn't rigid"));
                    }
                }
            }
            if segment.has_solved_translation != (name == SegmentId::Pelvis) {
                return Err(format!("the pelvis moves and nothing else does, not {name:?}"));
            }
            let SegmentStrength { frequency_hz, damping_ratio, max_torque } = segment.strength;
            let factors = [frequency_hz, damping_ratio, segment.pose_weight];
            if !(factors.into_iter().all(|factor| within(factor, MOST_FACTOR))
                && within(max_torque, MOST_TORQUE))
            {
                return Err(format!("{name:?}'s strength or weight isn't above zero, or is absurd"));
            }
            let [x, y, z] = segment.inertia;
            // No real body turns more easily about one axis than the other two together allow.
            let real = x <= (y + z) * 1.000_01 && y <= (z + x) * 1.000_01 && z <= (x + y) * 1.000_01;
            // All of it as far from its middle as anything may be.
            let most = f64::from(segment.mass) * f64::from(MOST_LENGTH).powi(2);
            if !(within(segment.mass, MOST_MASS)
                && segment.inertia.into_iter().all(|about| positive(about) && f64::from(about) <= most)
                && real
                && unit(&segment.inertia_turn)
                && place(&segment.com_offset))
            {
                return Err(format!("{name:?}'s mass isn't a real body's"));
            }
            let kind = match segment.limit {
                JointLimit::Free => name == SegmentId::Pelvis,
                JointLimit::Hinge { .. } => name.is_hinged(),
                JointLimit::SwingTwist { .. } => name != SegmentId::Pelvis && !name.is_hinged(),
            };
            if !kind {
                return Err(format!("{name:?}'s joint isn't of its limit's kind"));
            }
            if !limit_holds(&segment.limit) {
                return Err(format!("{name:?}'s limit isn't unit axes and angles in order"));
            }
        }
        if paths != self.joint_paths.len() {
            return Err("a joint path belongs to no segment".into());
        }
        Ok(())
    }

    fn check_proxies(&self) -> Result<(), String> {
        if !self.proxies.iter().map(|proxy| proxy.id).eq(ProxyId::ALL.iter().copied()) {
            return Err("its proxies aren't the 18 in order".into());
        }
        for proxy in &self.proxies {
            let thick = |radius: f32| (LEAST_RADIUS..=MOST_LENGTH).contains(&radius);
            if proxy.segment != proxy.id.segment()
                || !(place(&proxy.a) && place(&proxy.b) && thick(proxy.radius_a) && thick(proxy.radius_b))
            {
                return Err(format!("the {:?} proxy isn't a capsule on its segment", proxy.id));
            }
        }
        Ok(())
    }

    fn check_soft(&self) -> Result<(), String> {
        if self.soft.len() > MAX_SOFT_REGIONS {
            return Err(format!("{} soft regions, over {MAX_SOFT_REGIONS}", self.soft.len()));
        }
        for (index, region) in self.soft.iter().enumerate() {
            let proxy = &self.proxies[region.proxy.index()];
            let core = proxy.radius_a.min(proxy.radius_b) - region.compression_m;
            let sizes = [region.compression_m, region.falloff_m, region.bulge_width_m];
            if !(place(&region.center)
                && region.extent.into_iter().chain(sizes).all(length)
                && core >= LEAST_RADIUS - 1e-6
                && (0.0..=region.compression_m).contains(&region.rest_depth_m)
                && (0.0..=1.0).contains(&region.bulge))
            {
                return Err(format!("soft region {index} doesn't fit its proxy"));
            }
        }
        Ok(())
    }

    fn check_anchors(&self) -> Result<(), String> {
        let standard = self.anchors.get(..ANCHORS.len()).ok_or("it lacks a standard anchor")?;
        if !standard.iter().map(|anchor| usize::from(anchor.id)).eq(0..ANCHORS.len()) {
            return Err("its standard anchors aren't the 67 in order".into());
        }
        let mut last = FIRST_CUSTOM_ANCHOR - 1;
        for anchor in &self.anchors[ANCHORS.len()..] {
            if anchor.id <= last || anchor.id >= ANCHOR_LIMIT {
                return Err(format!("anchor {} is out of order, reserved or past the last", anchor.id));
            }
            last = anchor.id;
        }
        for anchor in &self.anchors {
            let id = anchor.id;
            // One that stands for others stands for itself.
            let part = self.anchors.iter().find(|other| other.id == anchor.effector);
            let fixed = usize::from(id) >= ANCHORS.len() || anchor.effector == standard_effector(id);
            if !(fixed && part.is_some_and(|part| part.effector == part.id)) {
                return Err(format!("anchor {id} moves no part of the body"));
            }
            let region = anchor.region.map(|region| self.soft.get(usize::from(region)));
            if anchor.segment != anchor.proxy.segment()
                || !region.is_none_or(|region| region.is_some_and(|region| region.proxy == anchor.proxy))
            {
                return Err(format!("anchor {id}'s segment, proxy and soft region don't agree"));
            }
            let across: f32 = anchor.normal.iter().zip(&anchor.tangent).map(|(n, t)| n * t).sum();
            if !(place(&anchor.point)
                && unit(&anchor.normal)
                && unit(&anchor.tangent)
                && across.abs() < 1e-3
                && place(&[anchor.offset])
                && length(anchor.radius))
            {
                return Err(format!("anchor {id} isn't a point with a normal and a tangent"));
            }
        }
        Ok(())
    }

    fn check_self_pairs(&self) -> Result<(), String> {
        if self.self_pairs.len() > MAX_SELF_PAIRS {
            return Err(format!("{} self pairs, over {MAX_SELF_PAIRS}", self.self_pairs.len()));
        }
        let mut last = None;
        for pair in &self.self_pairs {
            let key = Some((pair.a, pair.b));
            if key <= last || pair.a >= pair.b || pair.a.segment() == pair.b.segment() {
                return Err(format!("{:?} and {:?} are out of order or one segment", pair.a, pair.b));
            }
            if !(pair.keep_out || pair.deform) {
                return Err(format!("{:?} and {:?} are a pair for nothing", pair.a, pair.b));
            }
            last = key;
        }
        Ok(())
    }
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
    /// Standard anchors, by the names in [`ANCHORS`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub anchors: BTreeMap<String, AnchorOverride>,
    /// How far a proxy's flesh can be pressed in: 0 for not at all.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub soft: BTreeMap<ProxyId, f32>,
    /// Joint limits, which no clip then widens.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub limits: BTreeMap<SegmentId, LimitOverride>,
}

impl Versioned for PhysiqueOverride {
    /// 1: M7 I2.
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

/// A joint's bounds in degrees from its [`JointLimit`]'s `reference`, as that has them.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub enum LimitOverride {
    SwingTwist { swing: [f32; 4], twist: [f32; 2] },
    Hinge { range: [f32; 2] },
}

fn is_default<T: Default + PartialEq>(value: &T) -> bool {
    *value == T::default()
}

impl PhysiqueOverride {
    /// Reads a document and checks what it can say by itself.
    pub fn parse(text: &str) -> Result<Self, PhysiqueAssetError> {
        let document: Self = sapphire_serialize::from_ron(text)
            .map_err(|error| PhysiqueAssetError::Document(Box::new(error)))?;
        document.check()?;
        Ok(document)
    }

    /// Checks everything that needs nothing outside the document, naming the field.
    pub fn check(&self) -> Result<(), PhysiqueAssetError> {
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
        let mut named: BTreeMap<u8, &str> = BTreeMap::new();
        for (name, anchor) in &self.anchors {
            let field = format!("anchors.{name}");
            let Some(number) = anchor_named(name) else {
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
        for (id, limit) in &self.limits {
            let field = format!("limits.{id:?}");
            if *id == SegmentId::Pelvis {
                return Err(invalid(field, "the pelvis hangs from nothing"));
            }
            let around =
                |[least, most]: [f32; 2]| (-180.0..=0.0).contains(&least) && (0.0..=180.0).contains(&most);
            match *limit {
                LimitOverride::SwingTwist { swing: [a, b, c, d], twist } => {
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
                LimitOverride::Hinge { range: [least, most] } => {
                    let turn = -180.0..=180.0;
                    if !(turn.contains(&least) && turn.contains(&most) && least <= most) {
                        return Err(invalid(
                            format!("{field}.range"),
                            "a hinge turns from its first bound to its second, in order, within ±180°",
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

fn invalid(field: impl Into<String>, problem: impl Into<String>) -> PhysiqueAssetError {
    PhysiqueAssetError::Invalid { field: field.into(), problem: problem.into() }
}

impl ArchivedPhysique {
    /// It, out of the archive, which bytecheck passed when it was read ([`Physique::read`]).
    #[must_use]
    pub fn to_native(&self) -> Physique {
        rkyv::deserialize::<Physique, rkyv::rancor::Error>(self)
            .expect("a checked body profile deserializes: nothing in it can fail")
    }
}

fn finite(values: &[f32]) -> bool {
    values.iter().all(|value| value.is_finite())
}

fn positive(value: f32) -> bool {
    value.is_finite() && value > 0.0
}

/// Whether `value` is above zero and `most` at most, which a number that isn't finite never is.
fn within(value: f32, most: f32) -> bool {
    value > 0.0 && value <= most
}

/// Whether `value` is a length that a body can have.
fn length(value: f32) -> bool {
    within(value, MOST_LENGTH)
}

/// Whether `values` is a point, or a way to one, that lies on a body.
fn place(values: &[f32]) -> bool {
    // A number that isn't finite fails the comparison.
    values.iter().all(|value| value.abs() <= MOST_LENGTH)
}

/// Whether `values` is a direction or a rotation.
fn unit(values: &[f32]) -> bool {
    // A number that isn't finite fails the comparison.
    (values.iter().map(|value| value * value).sum::<f32>() - 1.0).abs() < 1e-3
}

fn limit_holds(limit: &JointLimit) -> bool {
    // Bounds each side of the rest pose, which is 0.
    let around = |least: f32, most: f32| {
        (-std::f32::consts::PI..=0.0).contains(&least) && (0.0..=std::f32::consts::PI).contains(&most)
    };
    let width = |value: f32| (0.0..=std::f32::consts::PI).contains(&value);
    match *limit {
        JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin } => {
            let across: f32 = twist_axis.iter().zip(&swing_axis).map(|(a, b)| a * b).sum();
            unit(&twist_axis)
                && unit(&swing_axis)
                && across.abs() < 1e-3
                && unit(&reference)
                && around(swing[0], swing[1])
                && around(swing[2], swing[3])
                && around(twist[0], twist[1])
                && width(margin)
        }
        JointLimit::Hinge { axis, reference, range: [least, most], slack, margin } => {
            let half_turn = -std::f32::consts::PI..=std::f32::consts::PI;
            unit(&axis)
                && unit(&reference)
                && half_turn.contains(&least)
                && half_turn.contains(&most)
                && least <= most
                && width(slack)
                && width(margin)
        }
        JointLimit::Free => true,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::skeleton::{Joint, JointTransform, Skeleton};

    const RIG: AssetId = mesh(7);

    const DOCUMENT: &str = r#"(
        type: "sapphire::assets::PhysiqueOverride",
        version: 1,
        data: (
            asymmetric: true,
            skin: (slots: ["Cape"], regions: [3], within: {LeftThigh: 0.09}),
            proxies: {Head: (a: (0.0, 1.5, 0.0), b: (0.0, 1.6, 0.0), radius_a: 0.1, radius_b: 0.09)},
            anchors: {"palm_l": (normal: (0.0, -2.0, 0.0), radius: 0.03)},
            soft: {Abdomen: 0.02, UpperChest: 0.0},
            limits: {
                Head: SwingTwist(swing: (-30.0, 40.0, -30.0, 30.0), twist: (-60.0, 60.0)),
                LeftShin: Hinge(range: (0.0, 140.0)),
            },
        ),
    )"#;

    #[test]
    fn a_document_reads_and_writes() {
        let document = PhysiqueOverride::parse(DOCUMENT).expect("parses");
        assert_eq!(document.skin.within[&SegmentId::LeftThigh], 0.09);
        assert_eq!(document.limits[&SegmentId::LeftShin], LimitOverride::Hinge { range: [0.0, 140.0] });
        assert_eq!(document.anchors["palm_l"].point, None);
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
            ("range:", "bounds:"),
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
            ("(-30.0, 40.0", "(30.0, 40.0", "limits.Head.swing"),
            ("(-60.0, 60.0)", "(-60.0, 190.0)", "limits.Head.twist"),
            ("(0.0, 140.0)", "(150.0, 140.0)", "limits.LeftShin.range"),
            ("Head: SwingTwist", "Pelvis: SwingTwist", "limits.Pelvis"),
        ] {
            let text = DOCUMENT.replacen(good, bad, 1);
            match PhysiqueOverride::parse(&text) {
                Err(PhysiqueAssetError::Invalid { field: named, .. }) => assert_eq!(named, field),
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

    const fn mesh(number: u8) -> AssetId {
        AssetId::from_bytes([number; 16])
    }

    /// A body on a skeleton of a root, a joint a segment but the neck's and the clavicles', and a twist helper
    /// above each hand.
    fn body() -> (Physique, Skeleton) {
        let mut joints = vec![Joint { name: "root".into(), parent: None, rest: JointTransform::IDENTITY }];
        let mut profile = Physique { joint_count: 0, ..Physique::none(RIG) };
        let mut at = vec![None; SegmentId::ALL.len()];
        for &id in SegmentId::ALL {
            let mut above = id.parent();
            while let Some(parent) = above.filter(|parent| at[parent.index()].is_none()) {
                above = parent.parent();
            }
            let mut parent = above.map_or(0, |above| at[above.index()].expect("a joint above"));
            let first = profile.joint_paths.len() as u16;
            let fixed = id.may_ride_parent() && id != SegmentId::Chest;
            let binding = if fixed {
                SegmentBinding::FixedParent { translation: [0.0, 0.1, 0.0], rotation: [0.0, 0.0, 0.0, 1.0] }
            } else {
                match id {
                    SegmentId::Pelvis => profile.joint_paths.push(0),
                    SegmentId::LeftHand | SegmentId::RightHand => {
                        joints.push(Joint {
                            name: format!("{id:?} twist"),
                            parent: Some(parent),
                            rest: JointTransform::IDENTITY,
                        });
                        parent = joints.len() as u16 - 1;
                        profile.joint_paths.push(parent);
                    }
                    _ => {}
                }
                joints.push(Joint {
                    name: format!("{id:?}"),
                    parent: Some(parent),
                    rest: JointTransform::IDENTITY,
                });
                let joint = joints.len() as u16 - 1;
                at[id.index()] = Some(joint);
                let count = profile.joint_paths.len() as u16 - first;
                SegmentBinding::Joint { joint, helpers: Span { first, count } }
            };
            profile.segments.push(Segment {
                id,
                parent: id.parent(),
                binding,
                has_solved_translation: id == SegmentId::Pelvis,
                strength: SegmentStrength { frequency_hz: 8.0, damping_ratio: 1.0, max_torque: 90.0 },
                mass: 2.0,
                inertia: [0.02, 0.01, 0.02],
                inertia_turn: [0.0, 0.0, 0.0, 1.0],
                com_offset: [0.0, 0.1, 0.0],
                limit: match id {
                    SegmentId::Pelvis => JointLimit::Free,
                    id if id.is_hinged() => JointLimit::Hinge {
                        axis: [1.0, 0.0, 0.0],
                        reference: [0.0, 0.0, 0.0, 1.0],
                        range: [-0.1, 2.6],
                        slack: 0.1,
                        margin: 0.1,
                    },
                    _ => JointLimit::SwingTwist {
                        twist_axis: [0.0, 1.0, 0.0],
                        swing_axis: [1.0, 0.0, 0.0],
                        reference: [0.0, 0.0, 0.0, 1.0],
                        swing: [-0.5, 1.0, -0.5, 0.5],
                        twist: [-0.3, 0.3],
                        margin: 0.1,
                    },
                },
                pose_weight: 1.0,
            });
        }
        profile.joint_count = joints.len() as u16;
        profile.proxies = ProxyId::ALL
            .iter()
            .map(|&id| BodyProxy {
                id,
                segment: id.segment(),
                a: [0.0; 3],
                b: [0.0, 0.2, 0.0],
                radius_a: 0.05,
                radius_b: 0.04,
            })
            .collect();
        profile.soft = vec![SoftRegion {
            proxy: ProxyId::Pelvis,
            center: [0.0; 3],
            extent: [0.1; 3],
            compression_m: 0.012,
            rest_depth_m: 0.004,
            falloff_m: 0.006,
            bulge: 0.5,
            bulge_width_m: 0.02,
        }];
        profile.anchors = (0..ANCHORS.len() as u8)
            .map(|id| BodyAnchor {
                id,
                effector: standard_effector(id),
                segment: SegmentId::Pelvis,
                proxy: ProxyId::Pelvis,
                point: [0.0, 0.0, 0.05],
                normal: [0.0, 0.0, 1.0],
                tangent: [0.0, 1.0, 0.0],
                offset: 0.0,
                radius: 0.02,
                region: Some(0),
            })
            .collect();
        profile.self_pairs =
            vec![SelfPair { a: ProxyId::LeftThigh, b: ProxyId::RightThigh, keep_out: true, deform: true }];
        profile.measures = BodyMeasures {
            stature: 1.6,
            hip_height: 0.8,
            chest_depth: 0.2,
            shoulder_width: 0.3,
            hip_width: 0.2,
            upper_arm: 0.3,
            forearm: 0.3,
            hand: 0.15,
            thigh: 0.4,
            shin: 0.4,
            foot: 0.2,
            mass: 38.0,
        };
        (profile, Skeleton::new(&joints))
    }

    #[test]
    fn a_profile_cooks_the_same_bytes_and_reads_back() {
        let (profile, _) = body();
        let bytes = profile.to_cooked().expect("cooks");
        assert_eq!(Physique::from_cooked(&bytes).expect("reads"), profile);
        assert_eq!(bytes.as_slice(), profile.to_cooked().unwrap().as_slice(), "the same bytes every time");
        let none = Physique::none(RIG);
        assert!(Physique::from_cooked(&none.to_cooked().unwrap()).expect("reads").is_none());
    }

    #[test]
    fn a_profile_is_its_meshs_and_never_its_skeletons() {
        assert_eq!(Physique::id(mesh(1)), mesh(1).sub_asset("physique"));
        assert_ne!(Physique::id(mesh(1)), Physique::id(mesh(2)));
    }

    #[test]
    fn a_profile_fits_the_skeleton_it_was_cooked_on_and_no_other() {
        let (profile, skeleton) = body();
        let bytes = skeleton.to_cooked().expect("cooks");
        let archived = Skeleton::read(&bytes).expect("reads");
        let body = profile.body_on(RIG, archived).expect("its own skeleton").expect("a body");
        assert_eq!(body.segments.len(), SegmentId::ALL.len());
        // The cook's "none" is its skeleton's too, and no body.
        let none = Physique::none(RIG);
        assert!(none.body_on(RIG, archived).expect("its own skeleton").is_none());
        assert!(none.body_on(mesh(8), archived).is_err());
        assert_eq!(profile.moving_joint(SegmentId::Head), Some(4), "the head has a joint of its own");
        assert_eq!(
            profile.moving_joint(SegmentId::Neck),
            profile.moving_joint(SegmentId::Chest),
            "the neck rides the chest"
        );
        let error = profile.body_on(mesh(8), archived).expect_err("another skeleton");
        assert!(error.to_string().contains("cooked on"), "{error}");
        // The same joints in another order.
        let mut moved = profile.clone();
        let (thigh, shin) = (SegmentId::LeftThigh.index(), SegmentId::LeftShin.index());
        moved.segments[thigh].binding = profile.segments[shin].binding;
        moved.segments[shin].binding = profile.segments[thigh].binding;
        let error = moved.body_on(RIG, archived).expect_err("a path it doesn't have");
        assert!(error.to_string().contains("path"), "{error}");
    }

    /// A change that breaks a profile, and a word of what the check says of it.
    type Damage = (&'static str, fn(&mut Physique));

    #[test]
    fn damage_is_refused() {
        let damages: [Damage; 48] = [
            ("19", |p| p.segments.truncate(18)),
            ("19", |p| p.segments.swap(3, 4)),
            ("wrong segment", |p| p.segments[4].parent = None),
            ("joint", |p| p.joint_count = 3),
            ("own", |p| {
                p.segments[SegmentId::Head.index()].binding =
                    SegmentBinding::FixedParent { translation: [0.0; 3], rotation: [0.0, 0.0, 0.0, 1.0] };
            }),
            ("rigid", |p| {
                p.segments[SegmentId::Neck.index()].binding =
                    SegmentBinding::FixedParent { translation: [0.0; 3], rotation: [0.0; 4] };
            }),
            ("path", |p| p.joint_paths.push(1)),
            ("pelvis moves", |p| p.segments[2].has_solved_translation = true),
            ("mass", |p| p.segments[2].mass = f32::NAN),
            ("mass", |p| p.segments[2].mass = 1.1e8),
            ("Chest's strength", |p| p.segments[2].strength.max_torque = 3.1e11),
            ("Chest's strength", |p| p.segments[2].strength.frequency_hz = 1000.1),
            ("Chest's strength", |p| p.segments[2].strength.damping_ratio = 1000.1),
            ("Chest's strength", |p| p.segments[2].pose_weight = 1000.1),
            ("mass", |p| p.segments[2].inertia = [1.0, 0.1, 0.1]),
            ("mass", |p| p.segments[2].inertia = [2.1e4; 3]),
            ("mass", |p| p.segments[2].com_offset[1] = -100.1),
            ("rigid", |p| {
                p.segments[SegmentId::Neck.index()].binding = SegmentBinding::FixedParent {
                    translation: [0.0, 100.1, 0.0],
                    rotation: [0.0, 0.0, 0.0, 1.0],
                };
            }),
            ("LeftForearm's joint", |p| {
                p.segments[SegmentId::LeftForearm.index()].limit = JointLimit::Free;
            }),
            ("RightForearm's joint", |p| {
                p.segments[SegmentId::RightForearm.index()].limit = p.segments[1].limit;
            }),
            ("LeftShin's joint", |p| p.segments[SegmentId::LeftShin.index()].limit = p.segments[1].limit),
            ("Head's joint", |p| {
                p.segments[SegmentId::Head.index()].limit = p.segments[SegmentId::LeftShin.index()].limit;
            }),
            ("Pelvis's joint", |p| p.segments[0].limit = p.segments[1].limit),
            ("weighs", |p| p.measures.mass = 60.0),
            ("measure", |p| p.measures.foot = 100.1),
            ("measure", |p| p.measures.stature = 0.0),
            ("limit", |p| {
                p.segments[SegmentId::LeftShin.index()].limit = JointLimit::Hinge {
                    axis: [1.0, 0.0, 0.0],
                    reference: [0.0, 0.0, 0.0, 1.0],
                    range: [1.0, -1.0],
                    slack: 0.0,
                    margin: 0.0,
                };
            }),
            ("LeftShin's limit", |p| {
                let limit = &mut p.segments[SegmentId::LeftShin.index()].limit;
                if let JointLimit::Hinge { slack, .. } = limit {
                    *slack = 3.2;
                }
            }),
            ("LeftShin's limit", |p| {
                let limit = &mut p.segments[SegmentId::LeftShin.index()].limit;
                if let JointLimit::Hinge { margin, .. } = limit {
                    *margin = 3.2;
                }
            }),
            ("Chest's limit", |p| {
                if let JointLimit::SwingTwist { margin, .. } = &mut p.segments[2].limit {
                    *margin = 3.2;
                }
            }),
            ("18", |p| p.proxies.swap(0, 1)),
            ("capsule", |p| p.proxies[0].radius_a = 0.011),
            ("capsule", |p| p.proxies[0].segment = SegmentId::Head),
            ("capsule", |p| p.proxies[0].radius_b = 100.1),
            ("capsule", |p| p.proxies[0].a[2] = 7.6e6),
            ("soft region 0", |p| p.soft[0].compression_m = 0.03),
            ("soft region 0", |p| p.soft[0].extent[1] = 100.1),
            ("soft region 0", |p| p.soft[0].center[2] = -100.1),
            ("standard", |p| p.anchors.truncate(66)),
            ("no part", |p| p.anchors[40].effector = 40),
            ("agree", |p| p.anchors[0].region = Some(1)),
            ("normal", |p| p.anchors[0].tangent = [0.0, 0.0, 1.0]),
            ("normal", |p| p.anchors[0].offset = -100.1),
            ("normal", |p| p.anchors[0].point[2] = 100.1),
            ("normal", |p| p.anchors[0].radius = 100.1),
            ("reserved", |p| p.anchors.push(BodyAnchor { id: 67, effector: 67, ..p.anchors[0] })),
            ("order", |p| p.self_pairs.push(p.self_pairs[0])),
            ("nothing", |p| (p.self_pairs[0].keep_out, p.self_pairs[0].deform) = (false, false)),
        ];
        for (expected, damage) in damages {
            let (mut profile, _) = body();
            damage(&mut profile);
            let error = profile.to_cooked().expect_err(expected).to_string();
            assert!(error.contains(expected), "{expected}: {error}");
            // A reader says the same of bytes no cook would write.
            let bytes = cooked::to_cooked(&profile).expect("archives");
            assert_eq!(Physique::read(&bytes).expect_err(expected).to_string(), error);
        }
        let (mut profile, _) = body();
        profile.anchors.push(BodyAnchor { id: 80, effector: 38, ..profile.anchors[0] });
        profile.to_cooked().expect("an anchor of the body's own");
    }

    #[test]
    fn names_numbers_and_sides_agree() {
        assert_eq!((SegmentId::ALL.len(), ProxyId::ALL.len(), ANCHORS.len()), (19, 18, 67));
        assert_eq!(anchor_named("mouth"), Some(3));
        assert_eq!(anchor_named("palm_l"), Some(38));
        assert_eq!(anchor_named("heel_r"), Some(59));
        assert_eq!(anchor_named("elbow"), None);
        for (number, name) in ANCHORS.iter().enumerate() {
            let other = name.strip_suffix("_l").map(|stem| format!("{stem}_r"));
            if let Some(other) = other {
                assert_eq!(anchor_named(&other), Some(number as u8 + 1), "{name}");
            }
        }
        for &segment in SegmentId::ALL {
            assert!(segment.parent().is_none_or(|parent| parent < segment), "{segment:?}");
            assert_eq!(segment.mirror().mirror(), segment);
            assert_eq!(segment.parent().map(SegmentId::mirror), segment.mirror().parent());
        }
        for &proxy in ProxyId::ALL {
            assert_eq!(proxy.mirror().segment(), proxy.segment().mirror());
        }
    }
}
