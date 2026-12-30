//! The body's 19 segments, from its skeleton and that skeleton's ragdoll: which joints move each, where each
//! stands at rest, and how the ragdoll's 13 or 14 masses divide over them.
//!
//! The ragdoll is read as it cooked, after its override document, and never changed. A forearm's mass splits 4:1
//! between forearm and hand, and the chest's 9:1:1:1 between chest, neck and clavicles, or 7:9:1:1:1 with the
//! abdomen first on a skeleton with no chest. Each split keeps the mass and the first moment of the body it
//! splits: a flexed wrist moves the hand's share, and at rest nothing has moved.
//!
//! Everything here is `f64` arithmetic and square roots, which every architecture rounds alike.

use glam::{DQuat, DVec3};
use sapphire_assets::physique::{SegmentId, Span};
use sapphire_assets::ragdoll::{CookedBody, CookedRagdoll};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::{ArchivedSkeleton, NO_PARENT};

/// How many segments a body has.
pub const SEGMENTS: usize = SegmentId::ALL.len();
/// How far a segment's joint may be from the one it hangs from, against the body's size, before the two are one.
const LEAST_SPAN: f64 = 1e-3;
/// How many times heavier than the segment it hangs from one may be, or the other way round: past it a solver's
/// joint between them goes soft.
const MOST_RATIO: f64 = 25.0;
/// How far a joint's scale may be from 1.
const SCALE_SLACK: f64 = 1e-4;

/// Why a skeleton and its ragdoll make no body.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum RigError {
    #[error("the skeleton has no ragdoll")]
    NoRagdoll,
    #[error("the humanoid has no {} bone", .0.name())]
    MissingBone(HumanBone),
    #[error("no body of the ragdoll rides the {} bone", .0.name())]
    MissingBody(HumanBone),
    #[error("{segment:?}'s joint {joint} isn't under the joint that moves {above:?}")]
    NotUnder { segment: SegmentId, joint: u16, above: SegmentId },
    #[error("joint {joint} is scaled by {scale}, and a body's joints are rigid")]
    Scaled { joint: u16, scale: f64 },
    #[error("{0:?} is where the segment it hangs from is")]
    Collapsed(SegmentId),
    #[error("{segment:?} would weigh {mass} kg, more than 25 times off the segment it hangs from")]
    Ratio { segment: SegmentId, mass: f64 },
    #[error("the chest's middle of mass would be {0:.3} m off its axis, outside the body")]
    ChestOutside(f64),
}

/// A rigid place and turn in the model's space, metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub position: DVec3,
    pub rotation: DQuat,
}

impl Frame {
    pub const IDENTITY: Self = Self { position: DVec3::ZERO, rotation: DQuat::IDENTITY };

    /// `local` in this frame.
    #[must_use]
    pub fn then(self, local: Self) -> Self {
        Self {
            position: self.position + self.rotation * local.position,
            rotation: (self.rotation * local.rotation).normalize(),
        }
    }

    /// The frame that undoes this one.
    #[must_use]
    pub fn inverse(self) -> Self {
        let rotation = self.rotation.conjugate();
        Self { position: rotation * -self.position, rotation }
    }

    /// `point`, in the model's space, in this frame.
    #[must_use]
    pub fn local(self, point: DVec3) -> DVec3 {
        self.rotation.conjugate() * (point - self.position)
    }

    /// `direction`, in the model's space, in this frame.
    #[must_use]
    pub fn local_direction(self, direction: DVec3) -> DVec3 {
        self.rotation.conjugate() * direction
    }
}

/// How a segment moves, before it is written.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Moves {
    /// With the skeleton's joint, whose helpers are this span of [`Body::joint_paths`].
    Joint { joint: u16, helpers: Span },
    /// With its parent.
    Parent,
}

/// One segment, in the model's space at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct BodySegment {
    pub moves: Moves,
    pub frame: Frame,
    /// In kilograms.
    pub mass: f64,
    /// Its middle of mass.
    pub center: DVec3,
}

/// The joints a body is measured by, in the model's space at rest.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Landmarks {
    /// Left, then right, as every pair here.
    pub toes: [Option<DVec3>; 2],
    /// The hip sockets' middle.
    pub sockets: DVec3,
    /// The leg's length against the 0.8 m one the ratios are for.
    pub size: f64,
}

/// A body: its segments by [`SegmentId`], and what's measured from its joints.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    pub segments: Vec<BodySegment>,
    pub joint_paths: Vec<u16>,
    pub landmarks: Landmarks,
}

impl Body {
    /// The body of `ragdoll` on `skeleton`, whose humanoid map is `bones`.
    pub fn new(
        skeleton: &ArchivedSkeleton,
        bones: &[(HumanBone, usize)],
        ragdoll: &CookedRagdoll,
    ) -> Result<Self, RigError> {
        if ragdoll.bodies.is_empty() {
            return Err(RigError::NoRagdoll);
        }
        let rest = rest_frames(skeleton)?;
        let bone = |bone: HumanBone| bones.iter().find(|(named, _)| *named == bone).map(|&(_, joint)| joint);
        let at = |bone_of: HumanBone| {
            bone(bone_of).map(|joint| rest[joint].position).ok_or(RigError::MissingBone(bone_of))
        };
        let donor = |of: HumanBone| {
            let joint = bone(of).ok_or(RigError::MissingBone(of))?;
            let body = ragdoll.bodies.iter().find(|body| usize::from(body.joint) == joint);
            body.map(|body| Mass::of(body, &rest)).ok_or(RigError::MissingBody(of))
        };

        let sides = [Side::LEFT, Side::RIGHT];
        let across = (at(HumanBone::LeftUpperArm)? + at(HumanBone::RightUpperArm)?) * 0.5;
        let sockets = (at(HumanBone::LeftUpperLeg)? + at(HumanBone::RightUpperLeg)?) * 0.5;
        let head = at(HumanBone::Head)?;
        let spine = at(HumanBone::Spine)?;
        let chest_bone = [HumanBone::UpperChest, HumanBone::Chest].into_iter().find(|&of| bone(of).is_some());
        let chest = match chest_bone {
            Some(of) => at(of)?,
            None => (spine + bone(HumanBone::Neck).map_or(head, |neck| rest[neck].position)) * 0.5,
        };
        let neck =
            bone(HumanBone::Neck).map_or_else(|| chest + (head - chest) * 0.75, |neck| rest[neck].position);

        // Each segment's bone, pivot and mass.
        let mut parts: Vec<Option<Part>> = vec![None; SEGMENTS];
        let mut set = |id: SegmentId, bone: Option<HumanBone>, pivot: DVec3, mass: Mass| {
            parts[id.index()] = Some(Part { bone, pivot, mass });
        };
        set(SegmentId::Pelvis, Some(HumanBone::Hips), at(HumanBone::Hips)?, donor(HumanBone::Hips)?);
        set(SegmentId::Head, Some(HumanBone::Head), head, donor(HumanBone::Head)?);

        let torso = donor(chest_bone.unwrap_or(HumanBone::Spine))?;
        let share = torso.mass / if chest_bone.is_some() { 12.0 } else { 19.0 };
        let mut rest_of_torso = torso.moment();
        let mut give = |mass: f64, center: DVec3| {
            rest_of_torso -= center * mass;
            Mass { mass, center }
        };
        if chest_bone.is_some() {
            set(SegmentId::Abdomen, Some(HumanBone::Spine), spine, donor(HumanBone::Spine)?);
        } else {
            let abdomen = give(share * 7.0, (spine + chest) * 0.5);
            set(SegmentId::Abdomen, Some(HumanBone::Spine), spine, abdomen);
        }
        set(SegmentId::Neck, Some(HumanBone::Neck), neck, give(share, (neck + head) * 0.5));
        for side in &sides {
            let pivot = bone(side.shoulder).map_or(across, |joint| rest[joint].position);
            let clavicle = give(share, (pivot + at(side.upper_arm)?) * 0.5);
            set(side.of(SegmentId::LeftClavicle), Some(side.shoulder), pivot, clavicle);
        }
        let middle = rest_of_torso / (share * 9.0);
        // The rest of the chest's mass has to lie inside a body whose joints are where these are.
        let axis = segment_distance(middle, chest, neck);
        if axis > (at(HumanBone::LeftUpperArm)? - at(HumanBone::RightUpperArm)?).length() * 0.5 {
            return Err(RigError::ChestOutside(axis));
        }
        set(SegmentId::Chest, chest_bone, chest, Mass { mass: share * 9.0, center: middle });

        for side in &sides {
            let (elbow, wrist) = (at(side.lower_arm)?, at(side.hand)?);
            let arm = donor(side.lower_arm)?;
            let forearm = Mass { mass: arm.mass * 0.8, center: (elbow + wrist) * 0.5 };
            // What the forearm leaves: an eighth of the forearm past the wrist, wherever the donor's middle is.
            let hand =
                Mass { mass: arm.mass * 0.2, center: (arm.moment() - forearm.moment()) / (arm.mass * 0.2) };
            let segment = |left| side.of(left);
            set(
                segment(SegmentId::LeftUpperArm),
                Some(side.upper_arm),
                at(side.upper_arm)?,
                donor(side.upper_arm)?,
            );
            set(segment(SegmentId::LeftForearm), Some(side.lower_arm), elbow, forearm);
            set(segment(SegmentId::LeftHand), Some(side.hand), wrist, hand);
            set(
                segment(SegmentId::LeftThigh),
                Some(side.upper_leg),
                at(side.upper_leg)?,
                donor(side.upper_leg)?,
            );
            set(
                segment(SegmentId::LeftShin),
                Some(side.lower_leg),
                at(side.lower_leg)?,
                donor(side.lower_leg)?,
            );
            set(segment(SegmentId::LeftFoot), Some(side.foot), at(side.foot)?, donor(side.foot)?);
        }

        let leg = |side: &Side| {
            let (hip, knee, ankle) = (at(side.upper_leg)?, at(side.lower_leg)?, at(side.foot)?);
            Ok::<_, RigError>((knee - hip).length() + (ankle - knee).length())
        };
        // The left's alone, as the ragdoll's ratios are.
        let size = leg(&Side::LEFT)? / 0.8;
        let mut body = Self {
            segments: Vec::with_capacity(SEGMENTS),
            joint_paths: Vec::new(),
            landmarks: Landmarks {
                toes: [HumanBone::LeftToes, HumanBone::RightToes]
                    .map(|toes| bone(toes).map(|joint| rest[joint].position)),
                sockets,
                size,
            },
        };
        for (&id, part) in SegmentId::ALL.iter().zip(parts) {
            let Part { bone: moved_by, pivot, mass } = part.expect("every segment is set above");
            let above = id.parent().map(|parent| body.segments[parent.index()]);
            let (moves, frame) = match moved_by.and_then(bone) {
                Some(joint) => {
                    let helpers = body.path(skeleton, id, joint as u16)?;
                    (Moves::Joint { joint: joint as u16, helpers }, rest[joint])
                }
                // It takes its parent's axes, so that nothing but its place is stored.
                None => {
                    let above = above.expect("only segments with a parent can lack a joint");
                    (Moves::Parent, Frame { position: pivot, rotation: above.frame.rotation })
                }
            };
            if let Some(above) = above {
                if (pivot - above.frame.position).length() < LEAST_SPAN * size {
                    return Err(RigError::Collapsed(id));
                }
                let ratio = mass.mass / above.mass;
                if !(1.0 / MOST_RATIO..=MOST_RATIO).contains(&ratio) {
                    return Err(RigError::Ratio { segment: id, mass: mass.mass });
                }
            }
            body.segments.push(BodySegment { moves, frame, mass: mass.mass, center: mass.center });
        }
        Ok(body)
    }

    /// The helper joints from the nearest moved segment above `id`, or the skeleton's root, down to `joint`,
    /// put at the end of the paths.
    fn path(&mut self, skeleton: &ArchivedSkeleton, id: SegmentId, joint: u16) -> Result<Span, RigError> {
        let mut above = id.parent();
        let stop = loop {
            let Some(parent) = above else { break None };
            if let Moves::Joint { joint, .. } = self.segments[parent.index()].moves {
                break Some((parent, joint));
            }
            above = parent.parent();
        };
        let first = self.joint_paths.len();
        let mut at = joint;
        loop {
            let parent = skeleton.parents[usize::from(at)].to_native();
            match stop {
                Some((_, stop)) if parent == stop => break,
                None if parent == NO_PARENT => break,
                Some((above, _)) if parent == NO_PARENT => {
                    return Err(RigError::NotUnder { segment: id, joint, above });
                }
                _ => self.joint_paths.push(parent),
            }
            at = parent;
        }
        self.joint_paths[first..].reverse();
        Ok(Span { first: first as u16, count: (self.joint_paths.len() - first) as u16 })
    }

    pub fn segment(&self, id: SegmentId) -> &BodySegment {
        &self.segments[id.index()]
    }

    /// Where segment `id` starts: its joint.
    pub fn pivot(&self, id: SegmentId) -> DVec3 {
        self.segment(id).frame.position
    }

    /// The mass of `id` and everything that hangs from it, and its middle.
    pub fn subtree(&self, id: SegmentId) -> (f64, DVec3) {
        let (mut mass, mut moment) = (0.0, DVec3::ZERO);
        for (&segment, part) in SegmentId::ALL.iter().zip(&self.segments) {
            let mut at = Some(segment);
            while at.is_some_and(|at| at != id) {
                at = at.and_then(SegmentId::parent);
            }
            if at.is_some() {
                mass += part.mass;
                moment += part.center * part.mass;
            }
        }
        (mass, moment / mass)
    }
}

/// A segment before its frame is known.
#[derive(Clone, Copy, Debug)]
struct Part {
    bone: Option<HumanBone>,
    pivot: DVec3,
    mass: Mass,
}

/// A mass at a point of the model's space.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Mass {
    mass: f64,
    center: DVec3,
}

impl Mass {
    fn of(body: &CookedBody, rest: &[Frame]) -> Self {
        let joint = rest[usize::from(body.joint)];
        let offset = glam::Vec3::from(body.offset).as_dvec3();
        Self { mass: f64::from(body.mass), center: joint.position + joint.rotation * offset }
    }

    fn moment(self) -> DVec3 {
        self.center * self.mass
    }
}

/// One side's bones.
struct Side {
    right: bool,
    shoulder: HumanBone,
    upper_arm: HumanBone,
    lower_arm: HumanBone,
    hand: HumanBone,
    upper_leg: HumanBone,
    lower_leg: HumanBone,
    foot: HumanBone,
}

impl Side {
    const LEFT: Self = Self {
        right: false,
        shoulder: HumanBone::LeftShoulder,
        upper_arm: HumanBone::LeftUpperArm,
        lower_arm: HumanBone::LeftLowerArm,
        hand: HumanBone::LeftHand,
        upper_leg: HumanBone::LeftUpperLeg,
        lower_leg: HumanBone::LeftLowerLeg,
        foot: HumanBone::LeftFoot,
    };
    const RIGHT: Self = Self {
        right: true,
        shoulder: HumanBone::RightShoulder,
        upper_arm: HumanBone::RightUpperArm,
        lower_arm: HumanBone::RightLowerArm,
        hand: HumanBone::RightHand,
        upper_leg: HumanBone::RightUpperLeg,
        lower_leg: HumanBone::RightLowerLeg,
        foot: HumanBone::RightFoot,
    };

    /// This side's segment, given the left's.
    const fn of(&self, left: SegmentId) -> SegmentId {
        if self.right { left.mirror() } else { left }
    }
}

/// Every joint's frame in the model's space as `skeleton` rests, in metres. A joint whose parents or whose own
/// scale isn't 1 is refused: a segment's frame is rigid, and a point stored in it would land elsewhere.
pub fn rest_frames(skeleton: &ArchivedSkeleton) -> Result<Vec<Frame>, RigError> {
    let mut frames: Vec<Frame> = Vec::with_capacity(skeleton.len());
    for (joint, (rest, parent)) in skeleton.rest.iter().zip(skeleton.parents.iter()).enumerate() {
        let rest = rest.to_native();
        for scale in rest.scale.map(f64::from) {
            if (scale - 1.0).abs() > SCALE_SLACK {
                return Err(RigError::Scaled { joint: joint as u16, scale });
            }
        }
        let local = Frame {
            position: glam::Vec3::from(rest.translation).as_dvec3(),
            rotation: DQuat::from_array(rest.rotation.map(f64::from)).normalize(),
        };
        let parent = parent.to_native();
        let above = if parent == NO_PARENT { Frame::IDENTITY } else { frames[usize::from(parent)] };
        frames.push(above.then(local));
    }
    Ok(frames)
}

/// How far `point` is from the segment `a`–`b`.
pub fn segment_distance(point: DVec3, a: DVec3, b: DVec3) -> f64 {
    (point - (a + (b - a) * along(point, a, b))).length()
}

/// Where on the segment `a`–`b` the point nearest `point` is: 0 at `a`, 1 at `b`.
pub fn along(point: DVec3, a: DVec3, b: DVec3) -> f64 {
    let axis = b - a;
    let length = axis.length_squared();
    if length > 0.0 { ((point - a).dot(axis) / length).clamp(0.0, 1.0) } else { 0.0 }
}

#[cfg(test)]
pub(crate) mod tests {
    use sapphire_anim::ragdoll::RagdollProfile;
    use sapphire_assets::ragdoll::RagdollOverride;
    use sapphire_assets::skeleton::{Joint, JointTransform, Skeleton};
    use sapphire_serialize::cooked::AlignedVec;

    use super::*;

    /// The plan's exact points (`docs/m7/designs/tools/test_m7_rig_masses.py`), in millimetres: the arms aren't
    /// alike, so a swapped side shows. Each bone's parent is the nearest bone above it that the map has.
    const REQUIRED: [(HumanBone, [f64; 3]); 15] = [
        (HumanBone::Hips, [0.0, 870.0, 0.0]),
        (HumanBone::Spine, [0.0, 960.0, 0.0]),
        (HumanBone::Head, [5.0, 1480.0, 30.0]),
        (HumanBone::LeftUpperLeg, [-90.0, 850.0, 0.0]),
        (HumanBone::LeftLowerLeg, [-90.0, 450.0, 0.0]),
        (HumanBone::LeftFoot, [-90.0, 50.0, 0.0]),
        (HumanBone::RightUpperLeg, [90.0, 850.0, 0.0]),
        (HumanBone::RightLowerLeg, [90.0, 450.0, 0.0]),
        (HumanBone::RightFoot, [90.0, 50.0, 0.0]),
        (HumanBone::LeftUpperArm, [-180.0, 1300.0, 0.0]),
        (HumanBone::LeftLowerArm, [-480.0, 1290.0, 10.0]),
        (HumanBone::LeftHand, [-880.0, 1290.0, 10.0]),
        (HumanBone::RightUpperArm, [190.0, 1310.0, 20.0]),
        (HumanBone::RightLowerArm, [470.0, 1300.0, 0.0]),
        (HumanBone::RightHand, [746.0, 1260.0, 44.0]),
    ];
    const OPTIONAL: [(HumanBone, [f64; 3]); 7] = [
        (HumanBone::Chest, [0.0, 1150.0, 10.0]),
        (HumanBone::UpperChest, [0.0, 1240.0, 12.0]),
        (HumanBone::Neck, [2.0, 1390.0, 25.0]),
        (HumanBone::LeftShoulder, [-42.0, 1280.0, 10.0]),
        (HumanBone::RightShoulder, [47.0, 1280.0, 10.0]),
        (HumanBone::LeftToes, [-102.0, 40.0, 130.0]),
        (HumanBone::RightToes, [95.0, 35.0, 135.0]),
    ];

    fn above(bone: HumanBone) -> &'static [HumanBone] {
        use HumanBone as B;
        match bone {
            B::Hips => &[],
            B::Spine | B::LeftUpperLeg | B::RightUpperLeg => &[B::Hips],
            B::Chest => &[B::Spine],
            B::UpperChest => &[B::Chest, B::Spine],
            B::Neck | B::LeftShoulder | B::RightShoulder => &[B::UpperChest, B::Chest, B::Spine],
            B::Head => &[B::Neck, B::UpperChest, B::Chest, B::Spine],
            B::LeftUpperArm => &[B::LeftShoulder, B::UpperChest, B::Chest, B::Spine],
            B::RightUpperArm => &[B::RightShoulder, B::UpperChest, B::Chest, B::Spine],
            B::LeftLowerArm => &[B::LeftUpperArm],
            B::RightLowerArm => &[B::RightUpperArm],
            B::LeftHand => &[B::LeftLowerArm],
            B::RightHand => &[B::RightLowerArm],
            B::LeftLowerLeg => &[B::LeftUpperLeg],
            B::RightLowerLeg => &[B::RightUpperLeg],
            B::LeftFoot => &[B::LeftLowerLeg],
            B::RightFoot => &[B::RightLowerLeg],
            B::LeftToes => &[B::LeftFoot],
            B::RightToes => &[B::RightFoot],
            other => panic!("{other:?} isn't in the vectors"),
        }
    }

    /// A skeleton of `points` (metres) under a root, each joint turned some way of its own, and its map.
    pub(crate) fn skeleton(points: &[(HumanBone, DVec3)]) -> (AlignedVec, Vec<(HumanBone, usize)>) {
        let (joints, bones) = joints(points);
        (Skeleton::new(&joints).to_cooked().expect("cooks"), bones)
    }

    /// [`skeleton`]'s joints before their cook.
    pub(crate) fn joints(points: &[(HumanBone, DVec3)]) -> (Vec<Joint>, Vec<(HumanBone, usize)>) {
        // Parents before children.
        let mut points = points.to_vec();
        points.sort_by_key(|&(bone, _)| {
            std::iter::successors(Some(bone), |&bone| above(bone).first().copied()).count()
        });
        let mut joints = vec![Joint { name: "root".into(), parent: None, rest: JointTransform::IDENTITY }];
        let (mut frames, mut bones) = (vec![Frame::IDENTITY], Vec::new());
        for (index, &(bone, at)) in points.iter().enumerate() {
            let parent = above(bone)
                .iter()
                .find_map(|above| bones.iter().find(|(named, _)| named == above).map(|&(_, joint)| joint))
                .unwrap_or(0);
            // Halves and quarters, whose products are exact.
            let turn = DQuat::from_array(
                [[0.5, 0.5, 0.5, 0.5], [0.0, 0.0, 0.0, 1.0], [1.0, 0.0, 0.0, 0.0]][index % 3],
            );
            let local = frames[parent].inverse().then(Frame { position: at, rotation: turn });
            joints.push(Joint {
                name: bone.name().into(),
                parent: Some(parent as u16),
                rest: JointTransform {
                    translation: local.position.as_vec3().to_array(),
                    rotation: local.rotation.to_array().map(|part| part as f32),
                    ..JointTransform::IDENTITY
                },
            });
            frames.push(Frame { position: at, rotation: turn });
            bones.push((bone, joints.len() - 1));
        }
        (joints, bones)
    }

    /// The plan's points with the optional bones `flags` names, in metres.
    pub(crate) fn points(flags: usize) -> Vec<(HumanBone, DVec3)> {
        let optional =
            OPTIONAL.iter().enumerate().filter(|(bit, _)| flags >> bit & 1 == 1).map(|(_, point)| point);
        REQUIRED.iter().chain(optional).map(|&(bone, at)| (bone, DVec3::from_array(at) * 1e-3)).collect()
    }

    /// The ragdoll the M6 cook gives, `masses` changed as its document would.
    pub(crate) fn ragdoll(
        skeleton: &[u8],
        bones: &[(HumanBone, usize)],
        masses: &[(HumanBone, f32)],
    ) -> CookedRagdoll {
        let skeleton = Skeleton::read(skeleton).expect("reads");
        let mut profile = RagdollProfile::humanoid(skeleton, bones).expect("a ragdoll");
        let mut document = RagdollOverride::default();
        for &(bone, mass) in masses {
            document.bodies.entry(bone).or_default().mass = Some(mass);
        }
        profile.apply(&document, bones, skeleton.len()).expect("the document applies");
        profile.to_cooked()
    }

    /// The mass and first moment, in kg and kg·mm, of `parts`.
    fn moments(parts: impl IntoIterator<Item = (f64, DVec3)>) -> (f64, DVec3) {
        parts.into_iter().fold((0.0, DVec3::ZERO), |(mass, moment), (part, center)| {
            (mass + part, moment + center * part * 1e3)
        })
    }

    /// How far a sum over points kept as `f32` may be from the exact one: every number is rounded once, to one
    /// part in 2²⁴, on its way through the skeleton, the ragdoll's offset and back, over a body under 100 kg and
    /// 2 m (2,000 mm).
    const ROUNDING: f64 = 100.0 * 2_000.0 * 16.0 / (1 << 24) as f64;

    fn close(a: DVec3, b: DVec3, bound: f64) -> bool {
        (a - b).abs().max_element() <= bound
    }

    /// The plan's 256: every set of optional bones, with and without its overrides.
    #[test]
    fn every_split_keeps_its_donors_mass_and_moment() {
        for flags in 0..1 << OPTIONAL.len() {
            let points = points(flags);
            let at = |bone| points.iter().find(|(named, _)| *named == bone).map(|&(_, at)| at);
            let has = |bone| at(bone).is_some();
            let (bytes, bones) = skeleton(&points);
            let donor = [HumanBone::UpperChest, HumanBone::Chest]
                .into_iter()
                .find(|&bone| has(bone))
                .unwrap_or(HumanBone::Spine);
            for masses in
                [&[][..], &[(donor, 20.0), (HumanBone::LeftLowerArm, 2.25), (HumanBone::RightLowerArm, 1.35)]]
            {
                let case = format!("{flags:07b} {masses:?}");
                let ragdoll = ragdoll(&bytes, &bones, masses);
                let before = ragdoll.clone();
                let read = Skeleton::read(&bytes).expect("reads");
                let body =
                    Body::new(read, &bones, &ragdoll).unwrap_or_else(|error| panic!("{case}: {error}"));
                assert_eq!(ragdoll, before, "the ragdoll stays as it was");
                assert_eq!(ragdoll.bodies.len(), if donor == HumanBone::Spine { 13 } else { 14 });

                let rest = rest_frames(read).expect("rigid");
                let source = |bone: HumanBone| {
                    let joint = bones.iter().find(|(named, _)| *named == bone).expect("mapped").1;
                    let body =
                        ragdoll.bodies.iter().find(|body| usize::from(body.joint) == joint).expect("a body");
                    let mass = Mass::of(body, &rest);
                    (mass.mass, mass.center)
                };
                let part = |id: SegmentId| (body.segment(id).mass, body.segment(id).center);
                let same = |parts: &[SegmentId], donor: (f64, DVec3)| {
                    let (mass, moment) = moments(parts.iter().map(|&id| part(id)));
                    let (whole, whole_moment) = moments([donor]);
                    assert!((mass - whole).abs() < 1e-12, "{case}: {parts:?} weigh {mass}, not {whole}");
                    assert!(close(moment, whole_moment, 1e-9), "{case}: {parts:?} {moment} {whole_moment}");
                };
                let mut torso = vec![
                    SegmentId::Chest,
                    SegmentId::Neck,
                    SegmentId::LeftClavicle,
                    SegmentId::RightClavicle,
                ];
                let mut shares = vec![9.0, 1.0, 1.0, 1.0];
                if donor == HumanBone::Spine {
                    torso.push(SegmentId::Abdomen);
                    shares.push(7.0);
                } else {
                    same(&[SegmentId::Abdomen], source(HumanBone::Spine));
                }
                same(&torso, source(donor));
                let total: f64 = shares.iter().sum();
                for (&id, share) in torso.iter().zip(shares) {
                    let expected = source(donor).0 * share / total;
                    assert!((part(id).0 - expected).abs() < 1e-12, "{case}: {id:?}");
                }
                for (forearm, bone) in [
                    (SegmentId::LeftForearm, HumanBone::LeftLowerArm),
                    (SegmentId::RightForearm, HumanBone::RightLowerArm),
                ] {
                    let hand = if forearm == SegmentId::LeftForearm {
                        SegmentId::LeftHand
                    } else {
                        SegmentId::RightHand
                    };
                    same(&[forearm, hand], source(bone));
                    assert!((part(forearm).0 - 4.0 * part(hand).0).abs() < 1e-12);
                    let (elbow, wrist) = (body.pivot(forearm), body.pivot(hand));
                    assert!(close(part(forearm).1, (elbow + wrist) * 0.5, 1e-9));
                    assert!(close(part(hand).1, wrist + (wrist - elbow) * 0.125, 1e-6), "{case}: {hand:?}");
                }
                for (id, bone) in [
                    (SegmentId::Pelvis, HumanBone::Hips),
                    (SegmentId::Head, HumanBone::Head),
                    (SegmentId::LeftUpperArm, HumanBone::LeftUpperArm),
                    (SegmentId::RightUpperArm, HumanBone::RightUpperArm),
                    (SegmentId::LeftThigh, HumanBone::LeftUpperLeg),
                    (SegmentId::RightThigh, HumanBone::RightUpperLeg),
                    (SegmentId::LeftShin, HumanBone::LeftLowerLeg),
                    (SegmentId::RightShin, HumanBone::RightLowerLeg),
                    (SegmentId::LeftFoot, HumanBone::LeftFoot),
                    (SegmentId::RightFoot, HumanBone::RightFoot),
                ] {
                    assert_eq!(part(id), source(bone), "{case}: {id:?} is its body, unsplit");
                }

                // Where the missing joints would be.
                let head = at(HumanBone::Head).unwrap();
                let top = at(HumanBone::Neck).unwrap_or(head);
                let chest = at(HumanBone::UpperChest)
                    .or(at(HumanBone::Chest))
                    .unwrap_or((at(HumanBone::Spine).unwrap() + top) * 0.5);
                let across =
                    (at(HumanBone::LeftUpperArm).unwrap() + at(HumanBone::RightUpperArm).unwrap()) * 0.5;
                let rides = |id: SegmentId| body.segment(id).moves == Moves::Parent;
                for (id, bone, expected) in [
                    (SegmentId::Chest, donor, chest),
                    (SegmentId::Neck, HumanBone::Neck, chest + (head - chest) * 0.75),
                    (SegmentId::LeftClavicle, HumanBone::LeftShoulder, across),
                    (SegmentId::RightClavicle, HumanBone::RightShoulder, across),
                ] {
                    let expected =
                        if id == SegmentId::Chest { expected } else { at(bone).unwrap_or(expected) };
                    assert!(close(body.pivot(id), expected, 1e-6), "{case}: {id:?}");
                    let missing = !has(bone) || (id == SegmentId::Chest && donor == HumanBone::Spine);
                    assert_eq!(rides(id), missing, "{case}: {id:?}");
                }
                assert_eq!(
                    SegmentId::ALL.iter().filter(|id| rides(**id) && !id.may_ride_parent()).count(),
                    0
                );
            }
        }
    }

    /// The plan's exact totals, in kg and kg·mm.
    #[test]
    fn the_plans_reference_moments_hold() {
        let chest = 1;
        for (flags, masses, total, moment) in [
            (0, &[][..], 63.2, DVec3::new(-67.5, 59_114.0, 645.0)),
            (chest, &[], 63.2, DVec3::new(-85.0, 59_099.0, 635.0)),
            (chest, &[(HumanBone::Chest, 20.0)], 71.2, DVec3::new(-65.0, 69_619.0, 795.0)),
            ((1 << OPTIONAL.len()) - 1, &[], 63.2, DVec3::new(-106.64, 59_414.0, 641.8)),
        ] {
            let (bytes, bones) = skeleton(&points(flags));
            let ragdoll = ragdoll(&bytes, &bones, masses);
            let body = Body::new(Skeleton::read(&bytes).unwrap(), &bones, &ragdoll).expect("a body");
            let (mass, sum) = moments(body.segments.iter().map(|part| (part.mass, part.center)));
            assert!((mass - total).abs() < 1e-5, "{mass} {total}");
            assert!(close(sum, moment, ROUNDING), "{flags:07b}: {sum} {moment}");
            assert!((body.subtree(SegmentId::Pelvis).0 - mass).abs() < 1e-12);
        }
    }

    #[test]
    fn both_chest_joints_are_one_segment_and_its_path() {
        let (bytes, bones) = skeleton(&points(0b11));
        let ragdoll = ragdoll(&bytes, &bones, &[]);
        let body = Body::new(Skeleton::read(&bytes).unwrap(), &bones, &ragdoll).expect("a body");
        let joint = |bone| bones.iter().find(|(named, _)| *named == bone).unwrap().1 as u16;
        let Moves::Joint { joint: moved, helpers } = body.segment(SegmentId::Chest).moves else {
            panic!("the chest has a joint");
        };
        assert_eq!(moved, joint(HumanBone::UpperChest));
        let path = &body.joint_paths[usize::from(helpers.first)..][..usize::from(helpers.count)];
        assert_eq!(path, [joint(HumanBone::Chest)]);
        let Moves::Joint { helpers, .. } = body.segment(SegmentId::Pelvis).moves else { panic!("hips") };
        assert_eq!(body.joint_paths[usize::from(helpers.first)], 0, "the root is the pelvis's");
    }

    #[test]
    fn what_makes_no_body_is_refused() {
        let refused = |points: &[(HumanBone, DVec3)], change: &dyn Fn(&mut CookedRagdoll)| {
            let (bytes, bones) = skeleton(points);
            let mut ragdoll = ragdoll(&bytes, &bones, &[]);
            change(&mut ragdoll);
            Body::new(Skeleton::read(&bytes).unwrap(), &bones, &ragdoll).expect_err("refused")
        };
        let whole = points(0);
        assert_eq!(refused(&whole, &|ragdoll| ragdoll.bodies.clear()), RigError::NoRagdoll);
        assert_eq!(
            refused(&whole, &|ragdoll| ragdoll.bodies.truncate(12)),
            RigError::MissingBody(HumanBone::RightFoot)
        );
        // A hand heavier than its share could be, and a chest whose middle is outside the body.
        assert!(matches!(
            refused(&whole, &|ragdoll| ragdoll.bodies[2].mass = 60.0),
            RigError::Ratio { segment: SegmentId::Head, .. }
        ));
        assert!(matches!(
            refused(&whole, &|ragdoll| ragdoll.bodies[1].offset = [2.0, 0.0, 0.0]),
            RigError::ChestOutside(_)
        ));
        let mut folded = points(0b100);
        let head = folded[2].1;
        folded.iter_mut().find(|(bone, _)| *bone == HumanBone::Neck).unwrap().1 = head;
        assert_eq!(refused(&folded, &|_| ()), RigError::Collapsed(SegmentId::Head));

        let scaled = Skeleton::new(&[Joint {
            name: "root".into(),
            parent: None,
            rest: JointTransform { scale: [0.01; 3], ..JointTransform::IDENTITY },
        }]);
        let bytes = scaled.to_cooked().unwrap();
        assert!(matches!(
            rest_frames(Skeleton::read(&bytes).unwrap()),
            Err(RigError::Scaled { joint: 0, .. })
        ));
    }
}
