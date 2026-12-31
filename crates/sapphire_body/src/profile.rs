//! The cooked body profile (`.sphysique`, M7 I2): the record a file holds, its bounds and its checks.
//!
//! - **One profile per mesh.** Five kinds can share a skeleton and be five different bodies, so its ID derives
//!   from the mesh's ([`Physique::id`]), and **a reader finds it from the mesh it draws**, never from the
//!   skeleton. A character variant that keeps its base's mesh uses its base's profile. The profile names the
//!   skeleton it was cooked on ([`Physique::rig`]), and [`Body::new`](crate::Body::new) refuses it on any other.
//! - **Masses and joints are the skeleton's ragdoll's,** after its override document, for every mesh on
//!   that skeleton: the ragdoll's bodies are the physical ones, and the two agree. A broad kind that shares a slim
//!   one's skeleton weighs what the slim one does until it has a ragdoll of its own.
//! - **Limits are the cook's,** widened to what that skeleton's clips do, so they're the same for every mesh on it
//!   but where a mesh's own document sets one. A ragdoll has no others.
//! - **Measures, proxies, anchors and soft regions** are the mesh's.
//! - **[`SegmentId`]**: always 19 segments, whatever the skeleton maps. A missing chest, neck or clavicle rides
//!   its parent without moving ([`SegmentBinding::FixedParent`]).
//! - **[`ProxyId`]**: 18 tapered capsules, the body's thickness. The chest has two, one above the other, and
//!   the clavicles none.
//! - **Anchors** ([`ANCHORS`]): 67 named points on the skin.
//!
//! **Frames.** Metres, radians and kilograms, at the scale the mesh was made. A segment's frame is its joint's as
//! the skeleton rests, or its fixed frame, and every point, axis and turn here is in its segment's unless it
//! says otherwise. Quaternions are `[x, y, z, w]`.
//!
//! A profile with no segments is the cook's "none", as an empty ragdoll is: the skeleton's map can't make one,
//! and a cook warning says why.

use bevy_reflect::TypePath;
use sapphire_math::det::quat_rotate;
use sapphire_math::{Quat, Vec3};
use sapphire_reflect::Versioned;
use sapphire_serialize::AssetId;
use sapphire_serialize::cooked::{self, AlignedVec, CookedError};
use serde::Serialize;

use crate::anchor::{ANCHORS, AnchorId};
use crate::effector::{EffectorId, EffectorMap};
use crate::id::{ProxyId, SegmentId};
use crate::limit::JointLimit;

/// The sub-asset of a mesh a body profile is, whose ID derives from this and the mesh's.
pub const PHYSIQUE_SUB_ASSET: &str = "physique";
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
/// The stiffest a [`JointRest`]'s spring may be, in newton metres a radian: three times what [`MOST_MASS`] weighs,
/// [`MOST_LENGTH`] out from its joint.
pub const MOST_STIFFNESS: f32 = 3.0e11;
/// The most a segment's frequency in hertz, its damping ratio and its pose weight may be.
pub const MOST_FACTOR: f32 = 1000.0;
/// How far off its forearm's length a hand's limit may have its own: what rounding leaves, and no angle that the sum
/// of the two's turns ([`JointLimit::Wrist`]) would show.
const IN_LINE: f32 = 1e-3;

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

/// How hard a segment holds its pose: a damped spring about its pivot. It's the one place that says so, for every solver
/// that pulls a body to a pose.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct SegmentStrength {
    pub frequency_hz: f32,
    pub damping_ratio: f32,
}

/// Where a joint comes to rest that nobody holds, and the spring that takes it there.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub struct JointRest {
    /// The segment's rotation in its parent's frame.
    pub turn: [f32; 4],
    /// In newton metres a radian.
    pub stiffness: f32,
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
    /// Within `limit`. None for a joint that stays as it falls, as all but an ankle do.
    pub rest: Option<JointRest>,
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
    /// Its number: a place in [`ANCHORS`], or from [`AnchorId::FIRST_CUSTOM`] on for the body's own.
    pub id: u8,
    /// The anchor standing for the part of the body it moves ([`EffectorId`]).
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

/// A cooked body profile: one mesh's body, as its file holds it.
#[derive(Clone, Debug, PartialEq, TypePath, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
// Not this crate's own path: every cooked body holds a hash of it.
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
    /// 1: M7 I2. 2: an elbow and a knee turn about their length, and a hand has a limit of its own. 3: a segment's strength is
    /// what a ragdoll pulls it by, with no torque that it stops at. Those cooked before were never tried on one. 4: a joint
    /// may come to rest somewhere.
    const VERSION: u32 = 4;
}

/// A body profile that can't be read.
#[derive(Debug, thiserror::Error)]
pub enum PhysiqueError {
    #[error(transparent)]
    Cooked(#[from] CookedError),
    /// Cooked data that isn't what any cook writes.
    #[error("cooked body profile is damaged: {0}")]
    Damaged(String),
    /// A good profile, worn by a skeleton it wasn't cooked on.
    #[error("the body profile isn't this skeleton's: {0}")]
    OtherRig(String),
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
    pub fn to_cooked(&self) -> Result<AlignedVec, PhysiqueError> {
        self.check().map_err(PhysiqueError::Damaged)?;
        Ok(cooked::to_cooked(self)?)
    }

    /// Reads cooked bytes in place, whose start must be 16-byte aligned, checking the envelope, the archive and
    /// everything it says by itself. A reader makes a [`Body`](crate::Body) of it, which says that it fits a skeleton.
    pub fn read(bytes: &[u8]) -> Result<&ArchivedPhysique, PhysiqueError> {
        let archived = cooked::access::<Self>(bytes)?;
        archived.to_native().check().map_err(PhysiqueError::Damaged)?;
        Ok(archived)
    }

    /// [`Self::read`], then a copy out of the archive.
    pub fn from_cooked(bytes: &[u8]) -> Result<Self, PhysiqueError> {
        Ok(Self::read(bytes)?.to_native())
    }

    /// The same body `size` times as large. **It weighs what it did,** as its skeleton's ragdoll does at any size: its
    /// mass sits closer in or farther out, and what holds a limb up has a shorter or a longer one to hold. Every
    /// length here has its place below, so that one more is asked about.
    pub(crate) fn at_size(&self, size: f32) -> Self {
        let long = |length: f32| length * size;
        let at = |point: [f32; 3]| point.map(long);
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
        let measures = BodyMeasures {
            stature: long(stature),
            hip_height: long(hip_height),
            chest_depth: long(chest_depth),
            shoulder_width: long(shoulder_width),
            hip_width: long(hip_width),
            upper_arm: long(upper_arm),
            forearm: long(forearm),
            hand: long(hand),
            thigh: long(thigh),
            shin: long(shin),
            foot: long(foot),
            mass,
        };
        let segment = |&Segment {
                           id,
                           parent,
                           binding,
                           has_solved_translation,
                           strength,
                           mass,
                           inertia,
                           inertia_turn,
                           com_offset,
                           limit,
                           rest,
                           pose_weight,
                       }: &Segment| Segment {
            id,
            parent,
            binding: match binding {
                SegmentBinding::FixedParent { translation, rotation } => {
                    SegmentBinding::FixedParent { translation: at(translation), rotation }
                }
                SegmentBinding::Joint { .. } => binding,
            },
            has_solved_translation,
            strength,
            mass,
            inertia: inertia.map(|about| about * size * size),
            inertia_turn,
            com_offset: at(com_offset),
            limit,
            // It holds up a weight that's as much farther out.
            rest: rest.map(|JointRest { turn, stiffness }| JointRest { turn, stiffness: stiffness * size }),
            pose_weight,
        };
        let proxy = |&BodyProxy { id, segment, a, b, radius_a, radius_b }: &BodyProxy| BodyProxy {
            id,
            segment,
            a: at(a),
            b: at(b),
            radius_a: long(radius_a),
            radius_b: long(radius_b),
        };
        let anchor = |&BodyAnchor {
                          id,
                          effector,
                          segment,
                          proxy,
                          point,
                          normal,
                          tangent,
                          offset,
                          radius,
                          region,
                      }: &BodyAnchor| BodyAnchor {
            id,
            effector,
            segment,
            proxy,
            point: at(point),
            normal,
            tangent,
            offset: long(offset),
            radius: long(radius),
            region,
        };
        let soft = |&SoftRegion {
                        proxy,
                        center,
                        extent,
                        compression_m,
                        rest_depth_m,
                        falloff_m,
                        bulge,
                        bulge_width_m,
                    }: &SoftRegion| SoftRegion {
            proxy,
            center: at(center),
            extent: at(extent),
            compression_m: long(compression_m),
            rest_depth_m: long(rest_depth_m),
            falloff_m: long(falloff_m),
            bulge,
            bulge_width_m: long(bulge_width_m),
        };
        Self {
            rig: self.rig,
            joint_count: self.joint_count,
            fit: self.fit,
            measures,
            segments: self.segments.iter().map(segment).collect(),
            joint_paths: self.joint_paths.clone(),
            proxies: self.proxies.iter().map(proxy).collect(),
            anchors: self.anchors.iter().map(anchor).collect(),
            soft: self.soft.iter().map(soft).collect(),
            self_pairs: self.self_pairs.clone(),
        }
    }

    /// Everything a profile says that needs nothing else to check.
    pub(crate) fn check(&self) -> Result<(), String> {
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
            let SegmentStrength { frequency_hz, damping_ratio } = segment.strength;
            let factors = [frequency_hz, damping_ratio, segment.pose_weight];
            if !factors.into_iter().all(|factor| within(factor, MOST_FACTOR)) {
                return Err(format!("{name:?}'s strength or weight isn't above zero, or is absurd"));
            }
            let [x, y, z] = segment.inertia;
            // No real body turns more easily about one axis than the other two together allow.
            let real = x <= (y + z) * 1.000_01 && y <= (z + x) * 1.000_01 && z <= (x + y) * 1.000_01;
            // All of it as far from its middle as anything may be.
            let most = f64::from(segment.mass) * f64::from(MOST_LENGTH * MOST_LENGTH);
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
                JointLimit::Wrist { .. } => name.is_hand(),
                JointLimit::SwingTwist { .. } => {
                    name != SegmentId::Pelvis && !name.is_hinged() && !name.is_hand()
                }
            };
            if !kind {
                return Err(format!("{name:?}'s joint isn't of its limit's kind"));
            }
            if !limit_holds(&segment.limit) {
                return Err(format!("{name:?}'s limit isn't unit axes and angles in order"));
            }
            if segment.rest.is_some_and(|rest| !rests(&rest, name, &segment.limit)) {
                return Err(format!("{name:?}'s rest isn't a turn within its limit, held by a spring"));
            }
        }
        if paths != self.joint_paths.len() {
            return Err("a joint path belongs to no segment".into());
        }
        for arm in
            [[SegmentId::LeftForearm, SegmentId::LeftHand], [SegmentId::RightForearm, SegmentId::RightHand]]
        {
            let limits = arm.map(|id| &self.segments[id.index()].limit);
            if let [JointLimit::Hinge { along, .. }, JointLimit::Wrist { twist_axis, reference, .. }] = limits
            {
                let twists = quat_rotate(Quat::from_array(*reference), Vec3::from(*twist_axis));
                if (twists - Vec3::from(*along)).length() > IN_LINE {
                    return Err(format!(
                        "{:?}'s limit isn't laid along its forearm, so their turns don't add",
                        arm[1]
                    ));
                }
            }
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
        let mut last = AnchorId::FIRST_CUSTOM - 1;
        for anchor in &self.anchors[ANCHORS.len()..] {
            if anchor.id <= last || AnchorId::new(anchor.id).is_none() {
                return Err(format!("anchor {} is out of order, reserved or past the last", anchor.id));
            }
            last = anchor.id;
        }
        self.effectors()?;
        for anchor in &self.anchors {
            let id = anchor.id;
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

    /// Which part of the body each anchor moves.
    pub(crate) fn effectors(&self) -> Result<EffectorMap, String> {
        let mut own = Vec::new();
        for anchor in &self.anchors {
            match [anchor.id, anchor.effector].map(AnchorId::new) {
                [Some(id), Some(part)] if !id.is_standard() => own.push((id, part)),
                [Some(id), Some(part)] if EffectorId::standard(id).map(EffectorId::anchor) == Some(part) => {}
                _ => return Err(format!("anchor {} moves no part of the body", anchor.id)),
            }
        }
        EffectorMap::new(&own).map_err(|error| error.to_string())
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

impl ArchivedPhysique {
    /// It, out of the archive, which bytecheck passed when it was read ([`Physique::read`]).
    #[must_use]
    pub fn to_native(&self) -> Physique {
        rkyv::deserialize::<Physique, rkyv::rancor::Error>(self)
            .expect("a checked body profile deserializes: nothing in it can fail")
    }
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

/// Whether segment `id` can come to `rest` within `limit`. A hand's counts its forearm's turn, so none of its own can be told
/// to be within it.
fn rests(rest: &JointRest, id: SegmentId, limit: &JointLimit) -> bool {
    let read = || limit.read(&limit.turn(Quat::from_array(rest.turn), 0.0)?);
    // What rounding leaves of a rest at the limit itself.
    let is_within = || read().is_some_and(|read| read.past() < 1e-3);
    !id.is_hand() && unit(&rest.turn) && within(rest.stiffness, MOST_STIFFNESS) && is_within()
}

pub(crate) fn limit_holds(limit: &JointLimit) -> bool {
    // Bounds each side of the rest pose, which is 0.
    let around = |least: f32, most: f32| {
        (-std::f32::consts::PI..=0.0).contains(&least) && (0.0..=std::f32::consts::PI).contains(&most)
    };
    let width = |value: f32| (0.0..=std::f32::consts::PI).contains(&value);
    // Unit axes at right angles.
    let square = |one: &[f32; 3], other: &[f32; 3]| {
        let across: f32 = one.iter().zip(other).map(|(a, b)| a * b).sum();
        unit(one) && unit(other) && across.abs() < 1e-3
    };
    match *limit {
        JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin }
        | JointLimit::Wrist { twist_axis, swing_axis, reference, swing, twist, margin } => {
            square(&twist_axis, &swing_axis)
                && unit(&reference)
                && around(swing[0], swing[1])
                && around(swing[2], swing[3])
                && around(twist[0], twist[1])
                && width(margin)
        }
        JointLimit::Hinge { axis, along, reference, range: [least, most], slack, turn, margin } => {
            let half_turn = -std::f32::consts::PI..=std::f32::consts::PI;
            square(&axis, &along)
                && unit(&reference)
                && half_turn.contains(&least)
                && half_turn.contains(&most)
                && least <= most
                && (0.0..=std::f32::consts::FRAC_PI_2).contains(&slack)
                && around(turn[0], turn[1])
                && width(margin)
        }
        JointLimit::Free => true,
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use super::*;
    use crate::plain;

    pub(crate) const RIG: AssetId = mesh(7);

    pub(crate) const fn mesh(number: u8) -> AssetId {
        AssetId::from_bytes([number; 16])
    }

    pub(crate) fn body() -> (Physique, Vec<Option<u16>>) {
        plain::body(RIG)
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

    #[expect(clippy::unnecessary_wraps, reason = "as a segment has it")]
    const fn resting(turn: [f32; 4], stiffness: f32) -> Option<JointRest> {
        Some(JointRest { turn, stiffness })
    }

    /// One within its limit cooks and reads back.
    #[test]
    fn a_joint_rests_within_its_limit() {
        let (mut profile, _) = body();
        for foot in [SegmentId::LeftFoot, SegmentId::RightFoot] {
            profile.segments[foot.index()].rest = resting([0.195, 0.0, 0.0, 0.981], 3.0);
        }
        let bytes = profile.to_cooked().expect("cooks");
        assert_eq!(Physique::from_cooked(&bytes).expect("reads"), profile);
    }

    /// A change that breaks a profile, and a word of what the check says of it.
    type Damage = (&'static str, fn(&mut Physique));

    #[test]
    fn damage_is_refused() {
        let damages: [Damage; 59] = [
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
                    along: [0.0, 1.0, 0.0],
                    reference: [0.0, 0.0, 0.0, 1.0],
                    range: [1.0, -1.0],
                    slack: 0.0,
                    turn: [0.0; 2],
                    margin: 0.0,
                };
            }),
            ("LeftShin's limit", |p| {
                let limit = &mut p.segments[SegmentId::LeftShin.index()].limit;
                if let JointLimit::Hinge { slack, .. } = limit {
                    *slack = 1.6;
                }
            }),
            ("LeftForearm's limit", |p| {
                let limit = &mut p.segments[SegmentId::LeftForearm.index()].limit;
                if let JointLimit::Hinge { turn, .. } = limit {
                    *turn = [0.1, 1.0];
                }
            }),
            ("LeftForearm's limit", |p| {
                let limit = &mut p.segments[SegmentId::LeftForearm.index()].limit;
                if let JointLimit::Hinge { along, .. } = limit {
                    *along = [1.0, 0.0, 0.0];
                }
            }),
            ("LeftHand's joint", |p| p.segments[SegmentId::LeftHand.index()].limit = p.segments[1].limit),
            ("Chest's joint", |p| p.segments[2].limit = p.segments[SegmentId::LeftHand.index()].limit),
            ("RightHand's limit isn't laid along its forearm", |p| {
                let limit = &mut p.segments[SegmentId::RightHand.index()].limit;
                if let JointLimit::Wrist { reference, .. } = limit {
                    // A sixth of a degree.
                    *reference = [0.001_454, 0.0, 0.0, 0.999_999];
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
            // An eighth of a turn, where it swings by 0.5 either way.
            ("LeftFoot's rest", |p| {
                p.segments[SegmentId::LeftFoot.index()].rest = resting([0.0, 0.0, 0.383, 0.924], 3.0)
            }),
            ("LeftFoot's rest", |p| p.segments[SegmentId::LeftFoot.index()].rest = resting([0.0; 4], 3.0)),
            ("LeftFoot's rest", |p| {
                p.segments[SegmentId::LeftFoot.index()].rest = resting([0.0, 0.0, 0.0, 1.0], 0.0)
            }),
            ("LeftHand's rest", |p| {
                p.segments[SegmentId::LeftHand.index()].rest = resting([0.0, 0.0, 0.0, 1.0], 3.0)
            }),
            ("Pelvis's rest", |p| p.segments[0].rest = resting([0.0, 0.0, 0.0, 1.0], 3.0)),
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
            ("part", |p| p.anchors.push(BodyAnchor { id: 80, effector: 90, ..p.anchors[0] })),
            ("part", |p| p.anchors.push(BodyAnchor { id: 80, effector: 104, ..p.anchors[0] })),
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
}
