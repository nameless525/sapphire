//! Clips, the step between what a source authored and `sapphire_assets::clip`'s format: every
//! animated channel sampled once a tick ([`SampledClip`]), root motion lifted out, then key
//! reduction and packing into a [`Clip`].
//!
//! Five sources feed this: [`gltf::clips`](crate::import::gltf::clips), [`fbx::clips`](crate::import::fbx::clips),
//! [`vrma`](crate::import::vrma), [`bvh`](crate::import::bvh) and [`keypose`]. Each samples its own
//! curves (glTF's step, linear and cubic segments, FBX's curves, a capture's frames, a document's eases)
//! at every tick, so what follows, and the runtime's one interpolation between keys, needn't know any of
//! them. [`retarget`] carries what a
//! source sampled onto another rig before it reduces.
//!
//! # Byte identity
//!
//! One source cooks to one set of bytes on every architecture: a replay's `tables_hash` holds across
//! them, and a move's tables ([`moves`](crate::moves)) start from the same
//! [`SampledClip`]s as a clip does. So everything from a source to a [`SampledClip`], and on through
//! [`cook`], goes through scalars and [`sapphire_math::det`]: never `Quat` arithmetic, `Vec4`,
//! `Vec3A` or `Affine3A`, whose last bit differs between NEON and SSE2 (`Quat::normalize` multiplies by
//! a reciprocal on one and divides on the other). `Quat` only carries values here; `Vec3`, `Mat3` and
//! `Affine3` are plain scalars. Nor `f32::min` or `max` where a zero's sign could count, since NEON
//! and SSE2 pick differently between 0 and −0.
//!
//! **FBX:** `ufbx` evaluates its curves in C through its platform's libm, so an FBX's clips and rests
//! are evaluated in Rust from ufbx's raw keys instead ([`fbx::curves`](crate::import::fbx::curves)),
//! step for step as ufbx does (M6 A2), and a move may bake from one as from any other source. The
//! mesh importer takes its world rests and geometric transforms from there too.
//!
//! `moves::tests::baked_tables_and_clips_hash_the_same_on_every_architecture` pins real clips' bytes
//! and tables, so CI's three operating systems hold all of this. Nothing can ban `quat * vec` in this
//! crate, whose importers use it where bytes stay on one machine, so that test is the guard. It reaches
//! only what its clips use, which today is every retarget option: a new one needs a clip there too.
//!
//! # Key reduction ([`cook`])
//!
//! Each track keeps the fewest keys this finds that stay within its tolerance at every tick, with
//! the keys as they will decode: Ramer–Douglas–Peucker, which keeps the two ends, then the sample
//! furthest from the line between its neighbors, until none strays. Keeping extremes first suits
//! authored action, whose key poses are exactly those. It is deterministic: it reads only the
//! samples, in order, and on a tie keeps the earliest.
//!
//! **Its work is bounded.** A track that swings every tick keeps every key, and its furthest sample is
//! always beside the end of its span, so each scan leaves all but one of what it read: about two
//! billion evaluations at the longest clip, around 20 s for one track. A track gets a budget by its
//! length (`reduction_work`), counted in samples read, never in time, so the answer stays one answer,
//! and a span it can't pay for keeps all its samples. That can't break the bound below, and costs only
//! bytes, on tracks that were keeping most of their keys anyway.
//!
//! **The stated bound.** [`ReductionError::distance`] (0.25 mm by default) is how far one track may
//! move what it drives, at any tick:
//!
//! - a translation is within it in meters, as its parent's scale at rest takes it to model space
//!   (a track under an armature scaled a hundredth holds a hundred times as much in its own
//!   centimeters);
//! - a rotation is within `distance / reach` radians, and a scale within `distance / reach` as a
//!   ratio, where a joint's reach is its longest chain of bones down the skeleton at rest, plus
//!   [`SKIN_REACH`] for the skin past the last joint. So a track on the hips, a meter from the
//!   fingertips, holds 0.014°, and one on a finger up to 0.14°.
//!
//! **A clip can ask for more than its rig's rest gives** (`Carries`): a scale above a track stretches
//! its error, and a scale or a translation below it lengthens what a rotation swings. So each of those
//! is taken at the tick where the clip's own samples carry an error furthest, with a stretch of each
//! joint's largest scale component multiplied down the chain, which no rotation or shear can pass. A
//! clip that keeps to its rig's rest has the rest's numbers to the bit, and a smaller pose never
//! loosens them.
//!
//! Errors add along a chain, so a joint at depth `n` is within `3 × n × distance` of the source in
//! model space, and in practice well under, since they'd have to peak together at one tick and in
//! one direction. Morph weights are within [`ReductionError::weight`] (0.002). A key's own
//! quantization counts toward each of these, except where it alone exceeds a tolerance: the
//! tolerance then is the quantization's (a rotation key's 0.009°; half a step across a vector
//! track's range; a scale goes no tighter than 1e-5). Between ticks a clip blends linearly, so the
//! bound there is the source's own curvature over a tick.
//! `clip::tests::the_reconstruction_stays_within_the_stated_bound` holds all of this, and
//! `clip::tests::the_bound_holds_under_a_clips_own_scales_and_bone_lengths` what a clip asks for.
//!
//! A track within tolerance of the skeleton's rest (or a morph target's default) at every tick
//! needs no track at all; within tolerance of one value, one key.
//!
//! # Contacts, events, mirroring and the report (M6 A1)
//!
//! A clip on a rig whose humanoid map names its feet carries where each foot is planted
//! ([`contacts`]), found from its samples by height and speed; a sidecar may place events on its ticks
//! ([`EventSettings`]) and cook one clip as another's mirror image ([`mirror`]); and every clip with a
//! skeleton carries its [`report`]. None of these changes a track, so a clip's poses, and every table
//! a move bakes from its samples, stay as they were. Contacts still reach the simulation, two ways: a
//! graph's sync group reads their markers in the fixed step, and the foot lock below plants every
//! retarget by them ([`contacts`]' docs).
//!
//! A retarget's planted feet are then held still ([`foot_lock`], M6 A4), which turns its legs and
//! nothing else, so root motion and every table read from the root, the arms or the hands stay too.
//!
//! # Root motion ([`lift_root`])
//!
//! See `sapphire_assets::clip` for what the track means. The named bone's motion in model space
//! becomes `root(t)`, a turn about +Y and a translation from the first tick, and the bone's own
//! tracks keep the rest, so `root(t) × pose(t)` is the motion as authored, for everything under the
//! bone. (Joints outside its subtree move with `root(t)` too: name a bone above whatever should
//! travel.) That holds exactly under uniform scale along the bone's chain, which is what armatures
//! have; a shear the bone's own transform can't hold is lost from it.

use std::collections::BTreeMap;

use glam::{Affine3, Quat, Vec3};
use sapphire_assets::AssetId;
use sapphire_assets::clip::{
    Clip, ClipEvent, DEFAULT_RATE, MAX_RATE, PackedRotation, RootMotion, RotationTrack, VectorRange,
    VectorTrack, WeightRange, WeightTrack, is_event_name, lerp3, nlerp,
};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::{NO_PARENT, Skeleton};
use sapphire_math::det;
use serde::{Deserialize, Serialize};

use self::contacts::ContactSettings;
use self::mirror::MirrorError;
use self::report::Positions;
use self::retarget::{HumanMap, HumanMapError, RetargetError, RetargetSettings};
use self::source::RigMismatch;
use crate::cache::Stage;
use crate::import::gltf::clips as gltf_clips;
use crate::keypose;

/// Key reduction and the `.sclip` writer. Bump its version whenever they change output for the
/// same samples. A change to the contacts they find is a simulation change too: it moves every
/// retarget's legs through the foot lock, and any fixed body's whose graph syncs by them ([`contacts`]'
/// docs).
///
/// 2: normalizes and walks a skeleton in scalars, for one set of bytes on every architecture (M2 N1).
/// 3: a shared rig's repeated joint name is an error, where its tracks landed on one joint (the review's
/// IMP-001).
/// 4: tolerances follow what a clip's own scales and translations ask of them (the review's IMP-002).
/// 5: reduction's work is bounded, which keeps more keys on a long track that spends it all (the
/// review's IMP-003).
/// 6: root motion's turn holds its bound on a rig off the origin, and a joint named by a name two joints
/// share is an error, where it took the first.
/// 7: contacts, events and the report, in a version 2 clip (M6 A1).
/// 8: preserve signed scales on root extraction and place the hips under their animated parent.
/// 9: foot locking on splayed, folded and root legs.
/// 10: check dropped joint names before discarding a shared clip's tracks.
/// 11: mirror stretch along the reflected rest axes.
/// 12: compare normalized rest rotations and use full-range angular error for large turns.
/// 13: refuse singular parent transforms before converting authored translations.
/// 14: root yaw accounts for animated offsets from the rotation axis.
/// 15: contact and ground travel ignore soles far below the rest plane.
pub const COOKER: Stage = Stage { name: "sclip", version: 15 };

/// The `.sskel` writer. Bump its version whenever it changes output for the same import.
pub const SKELETON_COOKER: Stage = Stage { name: "sskel", version: 1 };

/// How far skin reaches past a joint with no joints below it, in meters: a fingertip's pad, a hair
/// strand's end. Without it a leaf joint's rotation would have no limit.
pub const SKIN_REACH: f32 = 0.1;

/// The most a rotation key's quantization is off by, in radians: a tighter tolerance only keeps
/// every key to no gain.
const ROTATION_KEY_ERROR: f32 = 1.5e-4;

/// The tightest a scale's tolerance goes, as a ratio.
const MIN_SCALE_TOLERANCE: f32 = 1e-5;

/// How close a clip must stay to its source: see the [module docs](self). Zero keeps what
/// quantization allows.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ReductionError {
    /// How far one track may move what it drives, in meters.
    pub distance: f32,
    /// How far a morph weight may stray.
    pub weight: f32,
}

impl Default for ReductionError {
    fn default() -> Self {
        Self { distance: 0.000_25, weight: 0.002 }
    }
}

impl ReductionError {
    /// Whether both are finite and not negative.
    pub fn is_valid(&self) -> bool {
        self.distance.is_finite() && self.distance >= 0.0 && self.weight.is_finite() && self.weight >= 0.0
    }
}

/// How a source's animations cook: `clips: (root_motion: (bone: "Hips"))` on a mesh's sidecar, or
/// the whole settings of an animation source (`importer: GltfClips((…))`). Each animation chosen
/// becomes a [`Clip`], a sub-asset with an ID derived from its name.
///
/// ```ron
/// importer: GltfClips((
///     root_motion: (bone: "root"),
///     humanoid: { Hips: "hips", Spine: "spine", /* … */ RightHand: "wrist.r" },
///     names: ["Hit_A", "Hit_B"],
///     retarget: [(target: "<a character's source ID>", names: ["Idle_A", "Hit_A"])],
/// )),
/// ```
///
/// Those clips cook twice: `Hit_A` for the file's own skeleton and retargeted for the character,
/// each with the ID `sapphire_assets::graph::imported_clip_id` derives from the source, the name and
/// the target.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(default, deny_unknown_fields)]
pub struct ClipSettings {
    /// Ticks per second to sample at. 60, the simulation's tick, unless a source's motion needs
    /// more.
    pub rate: u16,
    pub error: ReductionError,
    /// Lifts this bone's motion into a track of its own, for every animation of the source.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub root_motion: Option<RootMotionSettings>,
    /// Which animations cook for the source's own rig, by name: every one if unset, and none for an
    /// empty list. A name the file doesn't have is an error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub names: Option<Vec<String>>,
    /// Which joint is which humanoid bone, by joint name: what retargets and key-pose documents
    /// read this rig through ([`retarget::HumanMap`]). Needs every required bone. A VRM's and a
    /// VRMA's come from the file, and a source sharing a rig reads its owner's.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub humanoid: BTreeMap<HumanBone, String>,
    /// An animation source with the same rig as this file: its clips name that source's skeleton
    /// rather than cooking one more, matching joints by name, parent and rest, in any order. A name
    /// two joints share can't be matched, and is an error.
    #[serde(skip_serializing_if = "Option::is_none")]
    pub rig: Option<AssetId>,
    /// Clips to carry onto other rigs, each entry one target: see [`retarget`].
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub retarget: Vec<RetargetSettings>,
    /// Clips made as the mirror image of another of the file's animations, by name: `{ "Dodge_Right":
    /// "Dodge_Left" }` cooks `Dodge_Right` from `Dodge_Left`, in place of any animation of that name,
    /// for the source's rig and every retarget. Needs a humanoid map: see [`mirror`].
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub mirror: BTreeMap<String, String>,
    /// How its clips' foot contacts are found: see [`contacts`].
    #[serde(skip_serializing_if = "ContactSettings::is_default")]
    pub contacts: ContactSettings,
    /// Events placed on its clips' ticks, by clip name, for every rig the clip cooks for.
    #[serde(skip_serializing_if = "BTreeMap::is_empty")]
    pub events: BTreeMap<String, Vec<EventSettings>>,
}

impl Default for ClipSettings {
    fn default() -> Self {
        Self {
            rate: DEFAULT_RATE,
            error: ReductionError::default(),
            root_motion: None,
            names: None,
            humanoid: BTreeMap::new(),
            rig: None,
            retarget: Vec::new(),
            mirror: BTreeMap::new(),
            contacts: ContactSettings::default(),
            events: BTreeMap::new(),
        }
    }
}

impl ClipSettings {
    /// Whether the rate, the error bounds, the retargets' scales, the contact thresholds and the
    /// events' names are ones a cook can honor.
    pub fn is_valid(&self) -> bool {
        (1..=MAX_RATE).contains(&self.rate)
            && self.error.is_valid()
            && self.retarget.iter().all(RetargetSettings::is_valid)
            && self.contacts.is_valid()
            && self.events.values().flatten().all(EventSettings::is_valid)
    }

    /// The events placed on the clip called `name`.
    pub fn events_of(&self, name: &str) -> &[EventSettings] {
        self.events.get(name).map_or(&[], Vec::as_slice)
    }
}

/// An event a sidecar or a key-pose document places on a clip's tick: `(tick: 12, name: "swish")`.
#[derive(Clone, Debug, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct EventSettings {
    /// From 0 to the clip's end.
    pub tick: u16,
    /// 1 to 32 bytes of printable ASCII with no spaces.
    pub name: String,
}

impl EventSettings {
    /// Whether its name can name an event.
    pub fn is_valid(&self) -> bool {
        is_event_name(&self.name)
    }
}

/// Which bone root motion comes from, and how much of its motion. See the [module docs](self).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RootMotionSettings {
    /// The joint's name in the skeleton: the node's, in glTF.
    pub bone: String,
    #[serde(default)]
    pub translation: RootTranslation,
    #[serde(default)]
    pub rotation: RootRotation,
}

/// Which of the root bone's translation becomes root motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RootTranslation {
    /// Across the ground (X and Z): height stays in the bone's track, where a run's bob belongs.
    #[default]
    Ground,
    /// All of it, for a jump whose height is the character's own.
    All,
}

/// Which of the root bone's rotation becomes root motion.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
pub enum RootRotation {
    /// Its turn about +Y.
    #[default]
    Yaw,
    /// None: facing doesn't change with the clip.
    None,
}

/// A clip with every animated channel sampled at each of its ticks, before reduction. Each list is
/// by increasing joint or target, and each track holds `ticks + 1` samples.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SampledClip {
    pub name: String,
    pub rate: u16,
    pub ticks: u16,
    pub rotations: Vec<(u16, Vec<Quat>)>,
    pub translations: Vec<(u16, Vec<Vec3>)>,
    pub scales: Vec<(u16, Vec<Vec3>)>,
    pub weights: Vec<(u16, Vec<f32>)>,
    pub root: Option<SampledRoot>,
}

/// Root motion, sampled like the tracks.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct SampledRoot {
    pub joint: u16,
    pub translation: Vec<Vec3>,
    pub rotation: Vec<Quat>,
}

/// Why a source can't become a clip, whichever kind of source it is.
#[derive(Debug, thiserror::Error)]
pub enum ClipCookError {
    #[error(transparent)]
    Import(#[from] gltf_clips::ClipImportError),
    #[error(transparent)]
    KeyPose(#[from] keypose::KeyPoseError),
    #[error(transparent)]
    Retarget(#[from] RetargetError),
    #[error(transparent)]
    Humanoid(#[from] HumanMapError),
    #[error(transparent)]
    RigMismatch(#[from] RigMismatch),
    #[error("the cooked clip is invalid")]
    Invalid(#[from] sapphire_assets::clip::ClipError),
    #[error("the cooked skeleton is invalid")]
    InvalidSkeleton(#[from] sapphire_assets::skeleton::SkeletonError),
    #[error("writing the clip")]
    Cooked(#[from] sapphire_serialize::cooked::CookedError),
    #[error("the source has no skeleton to cook")]
    NoSkeleton,
    #[error("the sidecar's `clips` settings are for glTF and FBX; {importer} sources don't cook clips")]
    ClipsUnsupported { importer: &'static str },
    #[error(
        "the sidecar's clip settings are out of range: a rate from 1 to {MAX_RATE}, finite errors at least 0, \
         a retarget's scale above 0, contact thresholds above 0, event names of 1 to 32 printable bytes"
    )]
    Settings,
    #[error("the sidecar says `rig` on a mesh source: a mesh names a shared rig with `skeleton`")]
    RigOnMesh,
    #[error("the sidecar has both `rig` and `humanoid`: a source sharing a rig reads its map")]
    RigAndHumanoid,
    #[error("the sidecar names a `humanoid` map, but a VRMA's is the file's")]
    VrmaHumanoid,
    #[error("the sidecar names clip {name:?}, which the file doesn't have")]
    UnknownClip { name: String },
    #[error("the sidecar names clip {name:?} twice for one rig")]
    DuplicateClip { name: String },
    #[error(
        "the sidecar's `rig` or `skeleton` {id} isn't a source of this content tree with a skeleton of its own"
    )]
    UnknownRig { id: AssetId },
    #[error(
        "the sidecar's `retarget` target {id} isn't a source of this content tree with a skeleton and a humanoid map"
    )]
    UnknownTarget { id: AssetId },
    #[error("the source has no humanoid map to retarget from: add `humanoid` to its sidecar")]
    NoHumanoid,
    #[error("the source has no humanoid map to mirror {name:?} by: add `humanoid` to its sidecar")]
    NoMirrorHumanoid { name: String },
    #[error("mirroring {name:?}")]
    Mirror {
        name: String,
        #[source]
        source: MirrorError,
    },
    #[error("the sidecar mirrors {name:?} from {from:?}, which is a mirror itself or not in the file")]
    MirrorSource { name: String, from: String },
    #[error(
        "the sidecar's `mirror` makes {name:?}, which it doesn't cook: name it in `names` or a `retarget`"
    )]
    UncookedMirror { name: String },
    #[error("`events` places events on {name:?}, which the source doesn't cook")]
    UnknownEventClip { name: String },
    #[error("`events` places {event:?} at tick {tick}, past {name:?}'s end at {ticks}")]
    EventPastEnd { name: String, event: String, tick: u16, ticks: u16 },
    #[error("`events` places {event:?} on {name:?} at tick {tick} twice")]
    RepeatedEvent { name: String, event: String, tick: u16 },
}

/// What a clip's tracks index: the skeleton (and its ID), for a clip that animates joints, and the
/// default weight of each of the mesh's morph targets, for one that animates those; and the
/// skeleton's humanoid map, if it has one, which says where its feet are.
#[derive(Clone, Copy, Debug)]
pub struct ClipTarget<'a> {
    pub skeleton: Option<(AssetId, &'a Skeleton)>,
    pub morph_defaults: &'a [f32],
    pub map: Option<&'a HumanMap>,
}

/// How [`cook`] makes a clip of its samples: key reduction's bound, how contacts are found, and the
/// events it carries.
#[derive(Clone, Copy, Debug, Default)]
pub struct ClipOptions<'a> {
    pub error: ReductionError,
    pub contacts: ContactSettings,
    /// In any order; [`cook`] sorts them.
    pub events: &'a [EventSettings],
}

/// The reach of each joint: the longest chain of bones below it at rest, in model space, plus
/// [`SKIN_REACH`]. See the [module docs](self).
pub fn reaches(skeleton: &Skeleton) -> Vec<f32> {
    let model = rest_model(skeleton);
    let mut chain = vec![0.0f32; skeleton.parents.len()];
    // Children come after their parents, so walking backward finishes each joint's chain first.
    for joint in (0..chain.len()).rev() {
        let parent = skeleton.parents[joint];
        if parent != NO_PARENT {
            let parent = usize::from(parent);
            let bone = model[joint].translation.distance(model[parent].translation);
            chain[parent] = chain[parent].max(chain[joint] + bone);
        }
    }
    chain.iter().map(|chain| chain + SKIN_REACH).collect()
}

/// How far anything of `skeleton` rests from +Y at the model's origin, plus [`SKIN_REACH`].
fn off_axis_reach(skeleton: &Skeleton) -> f32 {
    let off_axis = |model: &Affine3| Vec3::new(model.translation.x, 0.0, model.translation.z).length();
    rest_model(skeleton).iter().map(off_axis).fold(0.0, f32::max) + SKIN_REACH
}

/// Why a name a sidecar or a document gives doesn't say which joint it means.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum JointName {
    Unknown,
    Repeated,
}

/// The joint of `skeleton` called `name`. glTF lets names repeat, and a skeleton of its own has no
/// trouble with that, but a name two joints share says neither of them, and taking the first would drive
/// the wrong one without a word.
pub(crate) fn joint_named(skeleton: &Skeleton, name: &str) -> Result<usize, JointName> {
    let mut found = skeleton.names.iter().enumerate().filter(|(_, candidate)| *candidate == name);
    let (joint, _) = found.next().ok_or(JointName::Unknown)?;
    if found.next().is_some() { Err(JointName::Repeated) } else { Ok(joint) }
}

/// A joint's rest rotation, normalized: a source writes it as it likes.
pub(crate) fn rest_rotation(skeleton: &Skeleton, joint: usize) -> Quat {
    det::quat_normalize(Quat::from_array(skeleton.rest[joint].rotation))
}

/// Each joint's model-space rest transform.
pub(crate) fn rest_model(skeleton: &Skeleton) -> Vec<Affine3> {
    let mut model: Vec<Affine3> = Vec::with_capacity(skeleton.parents.len());
    for (joint, rest) in skeleton.rest.iter().enumerate() {
        let local = Affine3::from_scale_rotation_translation(
            Vec3::from(rest.scale),
            rest_rotation(skeleton, joint),
            Vec3::from(rest.translation),
        );
        let parent = skeleton.parents[joint];
        model.push(if parent == NO_PARENT { local } else { model[usize::from(parent)] * local });
    }
    model
}

/// A singular parent has no local space to place a model point in.
pub(crate) fn checked_inverse(transform: Affine3) -> Option<Affine3> {
    let determinant = transform.matrix3.determinant();
    if !determinant.is_finite() || determinant == 0.0 {
        return None;
    }
    let inverse = transform.inverse();
    inverse.is_finite().then_some(inverse)
}

/// Why a root bone's motion can't be lifted.
#[derive(Clone, Copy, Debug, thiserror::Error)]
#[error(
    "the bone or a joint above it has a scale of zero in the clip, so the rest of its motion has no value"
)]
pub struct RootLiftError;

/// Lifts the motion of `joint` out of `sampled`, as the settings say: see the [module docs](self).
/// Leaves `sampled` as it was if it can't.
pub fn lift_root(
    sampled: &mut SampledClip,
    skeleton: &Skeleton,
    joint: u16,
    translation: RootTranslation,
    rotation: RootRotation,
) -> Result<(), RootLiftError> {
    let count = usize::from(sampled.ticks) + 1;
    let index = usize::from(joint);
    // The joint and its ancestors, root first.
    let mut chain = vec![index];
    while let Some(parent) = parent_of(skeleton, chain[chain.len() - 1]) {
        chain.push(parent);
    }
    chain.reverse();
    let local = |sampled: &SampledClip, joint: usize, tick: usize| -> Affine3 {
        let rest = &skeleton.rest[joint];
        let id = joint as u16;
        let track = |list: &'_ [(u16, Vec<Vec3>)]| {
            list.iter().find(|(j, _)| *j == id).map(|(_, samples)| samples[tick])
        };
        let turned = sampled.rotations.iter().find(|(j, _)| *j == id).map(|(_, samples)| samples[tick]);
        Affine3::from_scale_rotation_translation(
            track(&sampled.scales).unwrap_or(Vec3::from(rest.scale)),
            turned.unwrap_or_else(|| rest_rotation(skeleton, joint)),
            track(&sampled.translations).unwrap_or(Vec3::from(rest.translation)),
        )
    };
    let mut parents = Vec::with_capacity(count);
    let mut models = Vec::with_capacity(count);
    for tick in 0..count {
        let mut parent = Affine3::IDENTITY;
        for &ancestor in &chain[..chain.len() - 1] {
            parent *= local(sampled, ancestor, tick);
        }
        parents.push(parent);
        models.push(parent * local(sampled, index, tick));
    }

    let scales = sampled.scales.iter().find(|(id, _)| *id == joint);
    let (_, first_rotation, first_position) = models[0].to_scale_rotation_translation();
    let mut root_translation = Vec::with_capacity(count);
    let mut root_rotation = Vec::with_capacity(count);
    let mut bone_rotation = Vec::with_capacity(count);
    let mut bone_translation = Vec::with_capacity(count);
    for tick in 0..count {
        let (_, model_rotation, position) = models[tick].to_scale_rotation_translation();
        let turn = match rotation {
            RootRotation::Yaw => yaw_of(det::quat_mul(model_rotation, det::quat_conjugate(first_rotation))),
            RootRotation::None => Quat::IDENTITY,
        };
        // What would stay where it was, turning with the root: the rest of the way is the
        // translation, so the bone keeps its first position across whatever is lifted.
        let moved = position - det::quat_rotate(turn, first_position);
        let lifted = match translation {
            RootTranslation::Ground => Vec3::new(moved.x, 0.0, moved.z),
            RootTranslation::All => moved,
        };
        let root = Affine3::from_rotation_translation(turn, lifted);
        let mut residual =
            checked_inverse(parents[tick]).ok_or(RootLiftError)? * root.inverse() * models[tick];
        // Decomposition puts a reflection on X. The clip keeps the original signed scales,
        // so remove their signs first or the compensating half turn would play on top.
        let scale = scales.map_or_else(|| Vec3::from(skeleton.rest[index].scale), |(_, track)| track[tick]);
        let signs = scale.signum();
        residual.matrix3.x_axis *= signs.x;
        residual.matrix3.y_axis *= signs.y;
        residual.matrix3.z_axis *= signs.z;
        let (_, kept_rotation, kept_translation) = residual.to_scale_rotation_translation();
        root_translation.push(lifted);
        root_rotation.push(turn);
        bone_rotation.push(kept_rotation);
        bone_translation.push(kept_translation);
    }
    let finite = root_translation.iter().chain(&bone_translation).all(|value| value.is_finite())
        && root_rotation.iter().chain(&bone_rotation).all(|value| value.is_finite());
    if !finite {
        return Err(RootLiftError);
    }
    set_track(&mut sampled.rotations, joint, bone_rotation);
    set_track(&mut sampled.translations, joint, bone_translation);
    sampled.root = Some(SampledRoot { joint, translation: root_translation, rotation: root_rotation });
    Ok(())
}

fn parent_of(skeleton: &Skeleton, joint: usize) -> Option<usize> {
    let parent = skeleton.parents[joint];
    (parent != NO_PARENT).then_some(usize::from(parent))
}

/// `rotation`'s turn about +Y: its swing-twist decomposition's twist.
fn yaw_of(rotation: Quat) -> Quat {
    let [_, y, _, w] = rotation.to_array();
    if y * y + w * w < 1e-12 { Quat::IDENTITY } else { det::quat_normalize(Quat::from_xyzw(0.0, y, 0.0, w)) }
}

/// Replaces `joint`'s track in `tracks`, keeping them in joint order.
fn set_track<T>(tracks: &mut Vec<(u16, Vec<T>)>, joint: u16, samples: Vec<T>) {
    match tracks.binary_search_by_key(&joint, |(track, _)| *track) {
        Ok(found) => tracks[found].1 = samples,
        Err(place) => tracks.insert(place, (joint, samples)),
    }
}

/// How many samples one track's reduction may read across its spans: its own, 1,024 times over (see the
/// [module docs](self)). No track of up to 2,050 samples, 34 s at 60 Hz, can reach that whatever its
/// shape, and a long one can still chip off a thousand-odd holds a scan at a time, as an 11-minute track
/// of steps a second apart does.
fn reduction_work(count: usize) -> usize {
    1024 * count
}

/// The keys of `count` samples to keep, and the most any strays by. `error(a, b, i)` is how far
/// sample `i` lies from the blend between kept keys `a` and `b` (see the [module docs](self)).
fn simplify(count: usize, tolerance: f32, error: impl Fn(usize, usize, usize) -> f32) -> Vec<usize> {
    if (0..count).all(|sample| error(0, 0, sample) <= tolerance) {
        return vec![0];
    }
    let mut keep = vec![false; count];
    keep[0] = true;
    keep[count - 1] = true;
    let mut spans = vec![(0, count - 1)];
    let mut work = reduction_work(count);
    while let Some((first, last)) = spans.pop() {
        let between = first + 1..last;
        if between.len() > work {
            keep[between].fill(true);
            continue;
        }
        work -= between.len();
        let mut worst = (tolerance, None);
        for sample in between {
            let strays = error(first, last, sample);
            if strays > worst.0 {
                worst = (strays, Some(sample));
            }
        }
        if let (_, Some(sample)) = worst {
            keep[sample] = true;
            spans.push((first, sample));
            spans.push((sample, last));
        }
    }
    (0..count).filter(|&sample| keep[sample]).collect()
}

/// How far from `first` to `last` key the sample at index `sample` lies.
fn blend(first: usize, last: usize, sample: usize) -> f32 {
    if last == first { 0.0 } else { (sample - first) as f32 / (last - first) as f32 }
}

/// The angle between unit quaternions in radians: from the chord between them, which keeps its
/// precision at the tiny angles tolerances are, where a dot product of `f32`s has none.
fn angle(a: [f32; 4], b: [f32; 4]) -> f32 {
    let dot: f32 = a.iter().zip(&b).map(|(a, b)| a * b).sum();
    let sign = if dot < 0.0 { -1.0 } else { 1.0 };
    let chord = a.iter().zip(&b).map(|(a, b)| (a - b * sign) * (a - b * sign)).sum::<f32>().sqrt();
    // The short expansion of 4·asin(c/2) is sufficient only below a few degrees.
    if chord < 0.03 { 2.0 * chord * (1.0 + chord * chord / 24.0) } else { 4.0 * det::asin(0.5 * chord) }
}

fn distance3(a: [f32; 3], b: [f32; 3]) -> f32 {
    Vec3::from(a).distance(Vec3::from(b))
}

/// What the tracks of a clip write to, as it is built.
#[derive(Default)]
struct KeyArrays {
    rotation_ticks: Vec<u16>,
    rotation_keys: Vec<PackedRotation>,
    vector_ticks: Vec<u16>,
    vector_keys: Vec<sapphire_assets::clip::PackedVector>,
    weight_ticks: Vec<u16>,
    weight_keys: Vec<u16>,
}

impl KeyArrays {
    /// Reduces rotation samples to a track, or to nothing if they stay within `tolerance` of `rest`.
    fn rotation(
        &mut self,
        joint: u16,
        samples: &[Quat],
        rest: Option<[f32; 4]>,
        tolerance: f32,
    ) -> Option<RotationTrack> {
        let source: Vec<[f32; 4]> = samples.iter().map(|q| det::quat_normalize(*q).to_array()).collect();
        let tolerance = tolerance.max(ROTATION_KEY_ERROR);
        if let Some(rest) = rest
            && source.iter().all(|&sample| angle(sample, rest) <= tolerance)
        {
            return None;
        }
        let keys: Vec<PackedRotation> = source.iter().map(|&q| PackedRotation::encode(q)).collect();
        let decoded: Vec<[f32; 4]> = keys.iter().map(|key| key.decode()).collect();
        let kept = simplify(source.len(), tolerance, |first, last, sample| {
            angle(nlerp(decoded[first], decoded[last], blend(first, last, sample)), source[sample])
        });
        let first = self.rotation_keys.len() as u32;
        for &sample in &kept {
            self.rotation_ticks.push(sample as u16);
            self.rotation_keys.push(keys[sample]);
        }
        Some(RotationTrack { joint, count: kept.len() as u16, first })
    }

    /// Reduces translation or scale samples to a track, or to nothing if they stay within
    /// `tolerance` of `rest`.
    fn vector(
        &mut self,
        joint: u16,
        samples: &[Vec3],
        rest: Option<[f32; 3]>,
        tolerance: f32,
    ) -> Option<VectorTrack> {
        let source: Vec<[f32; 3]> = samples.iter().map(|v| v.to_array()).collect();
        if let Some(rest) = rest
            && source.iter().all(|&sample| distance3(sample, rest) <= tolerance)
        {
            return None;
        }
        let range = VectorRange::enclosing(source.iter().copied());
        // Half a step along every axis is the least a key can promise.
        let step = Vec3::from(range.step).length();
        let tolerance = tolerance.max(step * 0.5);
        let keys: Vec<_> = source.iter().map(|&value| range.encode(value)).collect();
        let decoded: Vec<[f32; 3]> = keys.iter().map(|&key| range.decode(key)).collect();
        let kept = simplify(source.len(), tolerance, |first, last, sample| {
            distance3(lerp3(decoded[first], decoded[last], blend(first, last, sample)), source[sample])
        });
        let first = self.vector_keys.len() as u32;
        for &sample in &kept {
            self.vector_ticks.push(sample as u16);
            self.vector_keys.push(keys[sample]);
        }
        Some(VectorTrack { joint, count: kept.len() as u16, first, range })
    }

    /// Reduces weight samples to a track, or to nothing if they stay within `tolerance` of the
    /// target's default.
    fn weight(&mut self, target: u16, samples: &[f32], default: f32, tolerance: f32) -> Option<WeightTrack> {
        if samples.iter().all(|sample| (sample - default).abs() <= tolerance) {
            return None;
        }
        let range = WeightRange::enclosing(samples.iter().copied());
        let tolerance = tolerance.max(range.step * 0.5);
        let keys: Vec<u16> = samples.iter().map(|&value| range.encode(value)).collect();
        let decoded: Vec<f32> = keys.iter().map(|&key| range.decode(key)).collect();
        let kept = simplify(samples.len(), tolerance, |first, last, sample| {
            let (from, to) = (decoded[first], decoded[last]);
            (from + (to - from) * blend(first, last, sample) - samples[sample]).abs()
        });
        let first = self.weight_keys.len() as u32;
        for &sample in &kept {
            self.weight_ticks.push(sample as u16);
            self.weight_keys.push(keys[sample]);
        }
        Some(WeightTrack { target, count: kept.len() as u16, first, range })
    }
}

/// How far past its rig's rest a clip must ask before it counts: above the rounding between the two ways
/// they're worked out, well under anything a pose would show.
const CARRY_SLACK: f32 = 1e-4;

/// How far an error in each of a joint's tracks carries into model space: what its tolerances divide
/// [`ReductionError::distance`] by. See the [module docs](self). The rig's rest values, unless a tick of
/// the clip needs more. Walks scalars alone, as everything on a clip's path does.
#[derive(Default)]
struct Carries {
    /// Meters per unit of a translation's error: the stretch of the joint's parent.
    translation: Vec<f32>,
    /// Meters per radian of a rotation's error: the joint's reach.
    rotation: Vec<f32>,
    /// Meters per unit of a scale's error.
    scale: Vec<f32>,
}

impl Carries {
    fn of(sampled: &SampledClip, skeleton: &Skeleton) -> Self {
        fn by_joint(tracks: &[(u16, Vec<Vec3>)], count: usize) -> Vec<Option<&[Vec3]>> {
            let mut joints = vec![None; count];
            for (joint, samples) in tracks {
                if let Some(place) = joints.get_mut(usize::from(*joint)) {
                    *place = Some(samples.as_slice());
                }
            }
            joints
        }
        // A rotation and a shear can't pass the product of each joint's largest scale.
        let largest = |scale: Vec3| scale.abs().max_element();
        let count = skeleton.parents.len();
        let (translations, scales) =
            (by_joint(&sampled.translations, count), by_joint(&sampled.scales, count));

        let model = rest_model(skeleton);
        // The skin past a joint, which `SKIN_REACH` gives in meters at rest, in the joint's own units.
        let mut rest_stretch = vec![1.0f32; count];
        let mut skin = vec![SKIN_REACH; count];
        let mut carried =
            Self { translation: vec![0.0; count], rotation: vec![0.0; count], scale: vec![0.0; count] };
        for joint in 0..count {
            let above = parent_of(skeleton, joint).map_or(1.0, |parent| rest_stretch[parent]);
            rest_stretch[joint] = above * largest(Vec3::from(skeleton.rest[joint].scale));
            if rest_stretch[joint] > 0.0 {
                skin[joint] = SKIN_REACH / rest_stretch[joint];
            }
        }

        // For each tick, down the skeleton each joint's scale and the stretch of its frame, then back up
        // it the furthest anything below a joint gets from it, in that frame.
        let mut scale = vec![1.0f32; count];
        let mut stretch = vec![1.0f32; count];
        let mut length = vec![0.0f32; count];
        for tick in 0..=usize::from(sampled.ticks) {
            for joint in 0..count {
                let rest = Vec3::from(skeleton.rest[joint].scale);
                scale[joint] = largest(scales[joint].map_or(rest, |samples| samples[tick]));
                let above = parent_of(skeleton, joint).map_or(1.0, |parent| stretch[parent]);
                stretch[joint] = above * scale[joint];
                length[joint] = skin[joint];
            }
            for joint in (0..count).rev() {
                let parent = parent_of(skeleton, joint);
                let above = parent.map_or(1.0, |parent| stretch[parent]);
                carried.translation[joint] = carried.translation[joint].max(above);
                carried.rotation[joint] = carried.rotation[joint].max(stretch[joint] * length[joint]);
                carried.scale[joint] = carried.scale[joint].max(above * length[joint]);
                if let Some(parent) = parent {
                    let rest = Vec3::from(skeleton.rest[joint].translation);
                    let offset = translations[joint].map_or(rest, |samples| samples[tick]).length();
                    length[parent] = length[parent].max(offset + scale[joint] * length[joint]);
                }
            }
        }

        // A rig at its rest takes its rest's own numbers to the bit, so its clips keep their bytes.
        let or_rest = |worst: f32, rest: f32| if worst > rest * (1.0 + CARRY_SLACK) { worst } else { rest };
        for (joint, &reach) in reaches(skeleton).iter().enumerate() {
            let parent = parent_of(skeleton, joint);
            let rest = parent.map_or(1.0, |parent| {
                let columns = model[parent].matrix3;
                let scale = columns.x_axis.length().max(columns.y_axis.length()).max(columns.z_axis.length());
                if scale > 0.0 { scale } else { 1.0 }
            });
            carried.translation[joint] = or_rest(carried.translation[joint], rest);
            carried.rotation[joint] = or_rest(carried.rotation[joint], reach);
            carried.scale[joint] = or_rest(carried.scale[joint], reach);
        }
        carried
    }
}

/// Every event of `events` at or before `sampled`'s end and none twice, or the first that isn't.
pub fn check_events(sampled: &SampledClip, events: &[EventSettings]) -> Result<(), ClipCookError> {
    if let Some(event) = events.iter().find(|event| event.tick > sampled.ticks) {
        return Err(ClipCookError::EventPastEnd {
            name: sampled.name.clone(),
            event: event.name.clone(),
            tick: event.tick,
            ticks: sampled.ticks,
        });
    }
    let mut sorted: Vec<&EventSettings> = events.iter().collect();
    sorted.sort();
    match sorted.windows(2).find(|pair| pair[0] == pair[1]) {
        None => Ok(()),
        Some(pair) => Err(ClipCookError::RepeatedEvent {
            name: sampled.name.clone(),
            event: pair[0].name.clone(),
            tick: pair[0].tick,
        }),
    }
}

/// Reduces and packs `sampled` for `target`, with its contacts, events and report: see the
/// [module docs](self).
pub fn cook(sampled: &SampledClip, target: &ClipTarget<'_>, options: &ClipOptions<'_>) -> Clip {
    let error = &options.error;
    let skeleton = target.skeleton.map(|(_, skeleton)| skeleton);
    let carries = skeleton.map_or_else(Carries::default, |skeleton| Carries::of(sampled, skeleton));
    let rest = |joint: u16| skeleton.map(|skeleton| skeleton.rest[usize::from(joint)]);
    let tolerance = |carried: &[f32], joint: u16, otherwise: f32| {
        error.distance / carried.get(usize::from(joint)).copied().unwrap_or(otherwise)
    };
    let mut keys = KeyArrays::default();
    let rotations = sampled
        .rotations
        .iter()
        .filter_map(|(joint, samples)| {
            let at_rest =
                rest(*joint).map(|rest| det::quat_normalize(Quat::from_array(rest.rotation)).to_array());
            keys.rotation(*joint, samples, at_rest, tolerance(&carries.rotation, *joint, SKIN_REACH))
        })
        .collect();
    let translations = sampled
        .translations
        .iter()
        .filter_map(|(joint, samples)| {
            let travel = tolerance(&carries.translation, *joint, 1.0);
            keys.vector(*joint, samples, rest(*joint).map(|rest| rest.translation), travel)
        })
        .collect();
    let scales = sampled
        .scales
        .iter()
        .filter_map(|(joint, samples)| {
            let within = tolerance(&carries.scale, *joint, SKIN_REACH).max(MIN_SCALE_TOLERANCE);
            keys.vector(*joint, samples, rest(*joint).map(|rest| rest.scale), within)
        })
        .collect();
    let weights: Vec<WeightTrack> = sampled
        .weights
        .iter()
        .filter_map(|(morph, samples)| {
            let default = target.morph_defaults.get(usize::from(*morph)).copied().unwrap_or(0.0);
            keys.weight(*morph, samples, default, error.weight)
        })
        .collect();
    let positions = skeleton.map(|skeleton| Positions::of(sampled, skeleton));
    let root = sampled.root.as_ref().map(|root| {
        // The whole body turns with root motion, about +Y at the model's origin: the longest reach there
        // is, or how far anything rests or travels from that axis.
        let animated = positions.as_ref().map_or(0.0, Positions::off_axis) + SKIN_REACH;
        let off_axis = skeleton.map_or(0.0, off_axis_reach).max(animated);
        let reach = carries.rotation.iter().copied().fold(off_axis, f32::max).max(SKIN_REACH);
        let translation = keys.vector(root.joint, &root.translation, None, error.distance);
        let rotation = keys.rotation(root.joint, &root.rotation, None, error.distance / reach);
        RootMotion {
            joint: root.joint,
            translation: translation.expect("a track with no rest is always kept"),
            rotation: rotation.expect("a track with no rest is always kept"),
        }
    });
    let contacts = match (skeleton, target.map, positions.as_ref()) {
        (Some(skeleton), Some(map), Some(positions)) => {
            contacts::contacts(sampled, skeleton, map, positions, &options.contacts)
        }
        _ => Vec::new(),
    };
    let mut events: Vec<ClipEvent> =
        options.events.iter().map(|event| ClipEvent { tick: event.tick, name: event.name.clone() }).collect();
    events.sort_by(|a, b| (a.tick, &a.name).cmp(&(b.tick, &b.name)));
    Clip {
        name: sampled.name.clone(),
        skeleton: target.skeleton.map(|(id, _)| id),
        joint_count: skeleton.map_or(0, |skeleton| skeleton.parents.len() as u32),
        morph_target_count: if weights.is_empty() { 0 } else { target.morph_defaults.len() as u32 },
        rate: sampled.rate,
        ticks: sampled.ticks,
        rotations,
        translations,
        scales,
        weights,
        root,
        rotation_ticks: keys.rotation_ticks,
        rotation_keys: keys.rotation_keys,
        vector_ticks: keys.vector_ticks,
        vector_keys: keys.vector_keys,
        weight_ticks: keys.weight_ticks,
        weight_keys: keys.weight_keys,
        contacts,
        events,
        report: positions.as_ref().map(report::report),
    }
}

pub mod contacts;
pub mod foot_lock;
pub mod hinge;
pub mod mirror;
pub mod report;
pub mod retarget;
pub mod source;

#[cfg(test)]
pub(crate) mod tests;
