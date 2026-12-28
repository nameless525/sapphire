//! What a ragdoll is made of: bodies on a skeleton's bones and the joints between them
//! ([`RagdollProfile`]), the one the cook generates from a humanoid map ([`RagdollProfile::humanoid`]), an
//! override document's changes to it ([`RagdollProfile::apply`]), and its cooked form
//! ([`sapphire_assets::ragdoll::CookedRagdoll`], M6 A13), which is what the stage drops.

use std::f32::consts::PI;

use sapphire_assets::ragdoll::{
    ArchivedCookedRagdoll, BodyOverride, CookedBody, CookedJoint, CookedLimit, CookedRagdoll, CookedShape,
    JointOverride, RagdollOverride,
};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::ArchivedSkeleton;
use sapphire_math::det::{
    quat_conjugate, quat_from_axis_angle, quat_mul, quat_normalize, quat_normalize_as_neon, quat_rotate,
};
use sapphire_math::{Quat, Transform, Vec3};

use super::maths::{Frame, unit};

/// The most bodies a ragdoll has.
pub const MAX_RAGDOLL_BODIES: usize = sapphire_assets::ragdoll::MAX_BODIES;

/// The arc used by the M6 A13 profile format. Its opposition threshold and f32 evaluation
/// order are part of the cooked body and joint frames, especially for nearly vertical legs.
/// Changing these to follow the run-time arc requires a profile cooker version bump and migration.
fn profile_arc(from: Vec3, to: Vec3) -> Quat {
    const NEAR_UNIT: f32 = 1.0 - 2.0 * f32::EPSILON;
    let dot = from.dot(to);
    if dot > NEAR_UNIT {
        Quat::IDENTITY
    } else if dot < -NEAR_UNIT {
        quat_from_axis_angle(from.any_orthonormal_vector(), PI)
    } else {
        let cross = from.cross(to);
        quat_normalize(Quat::from_xyzw(cross.x, cross.y, cross.z, 1.0 + dot))
    }
}

/// A body's shape, in the body's own frame, about its middle, which is its centre of mass, in the
/// skeleton's model units.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum BodyShape {
    /// Along the body's +Y: its segment's half length, then the radius round it.
    Capsule {
        half_height: f32,
        radius: f32,
    },
    Box {
        half_extents: Vec3,
    },
}

impl BodyShape {
    /// The shape, `scale` times the size.
    pub(crate) fn scaled(self, scale: f32) -> Self {
        match self {
            Self::Capsule { half_height, radius } => {
                Self::Capsule { half_height: half_height * scale, radius: radius * scale }
            }
            Self::Box { half_extents } => Self::Box { half_extents: half_extents * scale },
        }
    }
}

/// A rigid body on a bone.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollBody {
    /// The skeleton's joint it drives: the bone turns as the body does.
    pub joint: u16,
    pub shape: BodyShape,
    /// In kilograms.
    pub mass: f32,
    /// The body's middle, in its joint's frame (model units), and its turn from the joint's.
    pub offset: Vec3,
    pub turn: Quat,
}

/// How far a joint lets its child body turn from where it rests against its parent.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointLimit {
    /// A ball joint: the child's axis within `swing` radians of the parent's, and its turn about that
    /// axis from `twist_min` to `twist_max`. A hip, a shoulder, the spine, the neck, an ankle.
    ConeTwist { swing: f32, twist_min: f32, twist_max: f32 },
    /// A hinge about the axis, from `min` to `max` radians, 0 where it rests and more toward the way
    /// the reference turns about the axis by the right hand. A knee, an elbow.
    Hinge { min: f32, max: f32 },
}

/// A joint between two bodies, by their indices in [`RagdollProfile::bodies`]. Its anchor, axis and
/// reference (a direction at right angles to the axis) are in each body's own frame, as they lie when
/// the skeleton rests.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RagdollJoint {
    pub parent: u16,
    pub child: u16,
    pub anchor_in_parent: Vec3,
    pub anchor_in_child: Vec3,
    /// A cone-twist's twist axis (along the child's bone), or a hinge's axis.
    pub axis_in_parent: Vec3,
    pub axis_in_child: Vec3,
    pub reference_in_parent: Vec3,
    pub reference_in_child: Vec3,
    pub limit: JointLimit,
}

/// A ragdoll's bodies and joints: plain data (spec §5.13, M6 A10). The first body is the root, which
/// drives its joint's place as well as its turn; every other body is the child of exactly one joint, and
/// joints come parent before child, so the joints are a tree from the root.
#[derive(Clone, Debug, Default, PartialEq)]
pub struct RagdollProfile {
    pub bodies: Vec<RagdollBody>,
    pub joints: Vec<RagdollJoint>,
}

/// Why a profile can't make a ragdoll.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum RagdollError {
    #[error("a ragdoll needs at least one body, and at most {MAX_RAGDOLL_BODIES}: this one has {0}")]
    BodyCount(usize),
    #[error("body {body} drives joint {joint}, which the skeleton of {joints} joints doesn't have")]
    NoSuchJoint { body: usize, joint: u16, joints: usize },
    #[error("bodies {0} and {1} drive the same joint")]
    SameJoint(usize, usize),
    #[error("body {0} has a mass, a shape or an offset that isn't finite and above zero")]
    BadBody(usize),
    #[error("joint {0} joins a body that isn't there, or a body to itself")]
    NoSuchBody(usize),
    #[error("joint {0}'s child is the root, already some joint's child, or comes before its parent")]
    NotATree(usize),
    #[error("{0} bodies are joined to nothing")]
    Unjoined(usize),
    #[error("joint {0}'s anchors, axes, references or limits aren't finite, unit or in order")]
    BadJoint(usize),
    #[error("the humanoid has no {} bone", .0.name())]
    MissingBone(HumanBone),
    #[error("the humanoid's {} bone is joint {joint}, which the skeleton doesn't have", .bone.name())]
    BoneOutOfRange { bone: HumanBone, joint: usize },
    #[error("the humanoid maps {} more than once", .0.name())]
    RepeatedBone(HumanBone),
    #[error("the humanoid maps {} and {} to joint {joint}", .first.name(), .second.name())]
    SharedJoint { first: HumanBone, second: HumanBone, joint: usize },
    /// An override document's change it can't take, by the document's field: `bodies.Chest.radius`.
    #[error("`{field}`: {problem}")]
    Override { field: String, problem: String },
}

impl RagdollProfile {
    /// Checks that a skeleton of `joints` joints can wear it: see the type's docs.
    pub fn check(&self, joints: usize) -> Result<(), RagdollError> {
        let count = self.bodies.len();
        if count == 0 || count > MAX_RAGDOLL_BODIES {
            return Err(RagdollError::BodyCount(count));
        }
        for (index, body) in self.bodies.iter().enumerate() {
            if usize::from(body.joint) >= joints {
                return Err(RagdollError::NoSuchJoint { body: index, joint: body.joint, joints });
            }
            if let Some(other) = self.bodies[..index].iter().position(|other| other.joint == body.joint) {
                return Err(RagdollError::SameJoint(other, index));
            }
            let shape_ok = match body.shape {
                BodyShape::Capsule { half_height, radius } => {
                    half_height.is_finite() && half_height >= 0.0 && radius.is_finite() && radius > 0.0
                }
                BodyShape::Box { half_extents } => {
                    half_extents.is_finite() && half_extents.min_element() > 0.0
                }
            };
            let turn_ok = body.turn.is_finite() && (body.turn.length_squared() - 1.0).abs() < 1e-3;
            if !(shape_ok && turn_ok && body.mass.is_finite() && body.mass > 0.0 && body.offset.is_finite()) {
                return Err(RagdollError::BadBody(index));
            }
        }
        let mut joined = vec![false; count];
        joined[0] = true;
        for (index, joint) in self.joints.iter().enumerate() {
            let (parent, child) = (usize::from(joint.parent), usize::from(joint.child));
            if parent >= count || child >= count || parent == child {
                return Err(RagdollError::NoSuchBody(index));
            }
            if child == 0 || joined[child] || !joined[parent] {
                return Err(RagdollError::NotATree(index));
            }
            joined[child] = true;
            let unit_ok = |v: Vec3| v.is_finite() && (v.length_squared() - 1.0).abs() < 1e-3;
            let at_right_angles = joint.axis_in_parent.dot(joint.reference_in_parent).abs() < 1e-3
                && joint.axis_in_child.dot(joint.reference_in_child).abs() < 1e-3;
            let limit_ok = match joint.limit {
                JointLimit::ConeTwist { swing, twist_min, twist_max } => {
                    swing > 0.0
                        && swing <= PI
                        && twist_min <= twist_max
                        && twist_min >= -PI
                        && twist_max <= PI
                }
                JointLimit::Hinge { min, max } => min <= max && min >= -PI && max <= PI,
            };
            let anchors_ok = joint.anchor_in_parent.is_finite() && joint.anchor_in_child.is_finite();
            if !(anchors_ok
                && [
                    joint.axis_in_parent,
                    joint.axis_in_child,
                    joint.reference_in_parent,
                    joint.reference_in_child,
                ]
                .into_iter()
                .all(unit_ok)
                && at_right_angles
                && limit_ok)
            {
                return Err(RagdollError::BadJoint(index));
            }
        }
        match joined.iter().filter(|joined| !**joined).count() {
            0 => Ok(()),
            unjoined => Err(RagdollError::Unjoined(unjoined)),
        }
    }

    /// A ragdoll for a humanoid, from `skeleton`'s rest and `bones`, which says which joint is which
    /// humanoid bone (as [`IkRig::new`](sapphire_body_pose::IkRig::new) takes it): a box for the hips,
    /// a capsule for the spine, a box for the chest (when the humanoid has one), a capsule each for the
    /// head, the upper and lower arms and legs, and a box for each foot; ball joints at the spine, neck,
    /// shoulders, hips and ankles, hinges at the elbows and knees. Sizes follow the legs' length,
    /// masses add to about 63 kg, and limits rest at the rest pose, a T-pose facing +Z. Hands and
    /// fingers, eyes, toes and shoulders ride the bodies above them. Every bone of [`HumanBone::REQUIRED`] must be
    /// mapped. Each bone and joint can occur only once, even for optional markers like the toes.
    /// A vertical toe gives the foot box the same direction and length as a missing toe.
    ///
    /// The cook's generator (M6 A13): scalar maths alone, its rest rotations normalized as
    /// [`quat_normalize_as_neon`] says, so every architecture's cook writes the same profile. The chest's box rides
    /// `UpperChest` where the map has one, `Chest` where it doesn't. Allocates. A change to what it gives changes cooked profiles: bump
    /// `sapphire_pipeline::ragdoll::COOKER` with it, or caches keep the old ones.
    pub fn humanoid(skeleton: &ArchivedSkeleton, bones: &[(HumanBone, usize)]) -> Result<Self, RagdollError> {
        let joints = skeleton.len();
        // Validate the map itself. Markers like toes have no body, so the check for two
        // bodies driving one joint cannot catch a toe mapped to its own ankle.
        let mut mapped = [None; HumanBone::ALL.len()];
        for (index, &(bone, joint)) in bones.iter().enumerate() {
            if joint >= joints {
                return Err(RagdollError::BoneOutOfRange { bone, joint });
            }
            if mapped[bone as usize].replace(joint).is_some() {
                return Err(RagdollError::RepeatedBone(bone));
            }
            if let Some(&(first, _)) = bones[..index].iter().find(|(_, other)| *other == joint) {
                return Err(RagdollError::SharedJoint { first, second: bone, joint });
            }
        }
        let bone = |name: HumanBone| mapped[name as usize];
        let required = |name: HumanBone| bone(name).ok_or(RagdollError::MissingBone(name));
        let parents: Vec<Option<usize>> = skeleton
            .parents
            .iter()
            .map(|parent| parent.to_native())
            .map(|parent| (parent != sapphire_assets::skeleton::NO_PARENT).then_some(usize::from(parent)))
            .collect();
        let locals: Vec<Transform> = skeleton
            .rest
            .iter()
            .map(|joint| {
                let joint = joint.to_native();
                Transform {
                    translation: Vec3::from(joint.translation),
                    rotation: quat_normalize_as_neon(Quat::from_array(joint.rotation)),
                    scale: Vec3::from(joint.scale),
                }
            })
            .collect();
        // The rest pose's joints in the model's space.
        let mut rest = vec![Frame::IDENTITY; joints];
        for joint in 0..joints {
            let parent = parents[joint].map_or(Frame::IDENTITY, |parent| rest[parent]);
            rest[joint] = parent.then(&locals[joint]);
        }
        let at = |joint: usize| rest[joint].position;

        let hips = required(HumanBone::Hips)?;
        let spine = required(HumanBone::Spine)?;
        let head = required(HumanBone::Head)?;
        let chest = bone(HumanBone::UpperChest).or(bone(HumanBone::Chest));
        let neck = bone(HumanBone::Neck);
        let top = at(neck.unwrap_or(head));
        let side =
            |left: HumanBone, right: HumanBone| Ok::<_, RagdollError>([required(left)?, required(right)?]);
        let upper_legs = side(HumanBone::LeftUpperLeg, HumanBone::RightUpperLeg)?;
        let lower_legs = side(HumanBone::LeftLowerLeg, HumanBone::RightLowerLeg)?;
        let feet = side(HumanBone::LeftFoot, HumanBone::RightFoot)?;
        let toes = [bone(HumanBone::LeftToes), bone(HumanBone::RightToes)];
        let upper_arms = side(HumanBone::LeftUpperArm, HumanBone::RightUpperArm)?;
        let lower_arms = side(HumanBone::LeftLowerArm, HumanBone::RightLowerArm)?;
        let hands = side(HumanBone::LeftHand, HumanBone::RightHand)?;

        let leg = at(lower_legs[0]).distance(at(upper_legs[0])) + at(feet[0]).distance(at(lower_legs[0]));
        let size = if leg > 1e-4 { leg / 0.8 } else { 1.0 };

        let mut profile = Self::default();
        // A capsule on `joint` from `from` to `to` in the model's space.
        let capsule = |joint: usize, from: Vec3, to: Vec3, radius: f32, mass: f32| {
            let along = to - from;
            let direction = unit(along).unwrap_or(Vec3::Y);
            let radius = radius * size;
            let half_height = sapphire_math::det::max(along.length() * 0.5 - radius, 0.01 * size);
            body_at(
                &rest[joint],
                joint,
                (from + to) * 0.5,
                profile_arc(Vec3::Y, direction),
                mass,
                BodyShape::Capsule { half_height, radius },
            )
        };
        // A box on `joint`, its middle at `middle` and its axes the model's, or `turn` from them.
        let cuboid = |joint: usize, middle: Vec3, turn: Quat, half: Vec3, mass: f32| {
            body_at(&rest[joint], joint, middle, turn, mass, BodyShape::Box { half_extents: half * size })
        };

        let sockets = (at(upper_legs[0]) + at(upper_legs[1])) * 0.5;
        let hip_width = at(upper_legs[0]).distance(at(upper_legs[1])) * 0.5 / size;
        profile.bodies.push(cuboid(
            hips,
            (at(hips) + sockets) * 0.5,
            Quat::IDENTITY,
            Vec3::new(hip_width + 0.05, 0.08, 0.09),
            9.0,
        ));
        let torso_top = chest.map_or(top, at);
        let spine_mass = if chest.is_some() { 7.0 } else { 19.0 };
        profile.bodies.push(capsule(spine, at(spine), torso_top, 0.1, spine_mass));
        let mut torso = 1;
        if let Some(chest) = chest {
            let shoulders = at(upper_arms[0]).distance(at(upper_arms[1])) * 0.5 / size;
            let height = top.distance(at(chest)) * 0.5 / size;
            profile.bodies.push(cuboid(
                chest,
                (at(chest) + top) * 0.5,
                Quat::IDENTITY,
                Vec3::new(sapphire_math::det::max(shoulders * 0.8, 0.1), height + 0.02, 0.1),
                12.0,
            ));
            torso = 2;
        }
        let up = Vec3::Y * (0.24 * size);
        profile.bodies.push(capsule(head, at(head), at(head) + up, 0.1, 5.0));
        let head_body = profile.bodies.len() - 1;
        let mut arms = [[0; 2]; 2];
        for side in 0..2 {
            profile.bodies.push(capsule(
                upper_arms[side],
                at(upper_arms[side]),
                at(lower_arms[side]),
                0.045,
                2.0,
            ));
            let reach = at(lower_arms[side]) + (at(hands[side]) - at(lower_arms[side])) * 1.25;
            profile.bodies.push(capsule(lower_arms[side], at(lower_arms[side]), reach, 0.04, 1.6));
            arms[side] = [profile.bodies.len() - 2, profile.bodies.len() - 1];
        }
        let mut legs = [[0; 3]; 2];
        for side in 0..2 {
            profile.bodies.push(capsule(
                upper_legs[side],
                at(upper_legs[side]),
                at(lower_legs[side]),
                0.07,
                7.0,
            ));
            profile.bodies.push(capsule(lower_legs[side], at(lower_legs[side]), at(feet[side]), 0.055, 3.5));
            let ankle = at(feet[side]);
            let toward = toes[side].map_or(Vec3::Z * (0.15 * size), |toes| (at(toes) - ankle) * 1.3);
            // A toe directly below the ankle says as little about the sole as a missing toe.
            let horizontal = Vec3::new(toward.x, 0.0, toward.z);
            let (flat, length) =
                unit(horizontal).map_or((Vec3::Z, 0.15 * size), |flat| (flat, horizontal.length()));
            profile.bodies.push(cuboid(
                feet[side],
                ankle + flat * (length * 0.4) - Vec3::Y * (0.03 * size),
                profile_arc(Vec3::Z, flat),
                Vec3::new(0.045, 0.035, length * 0.6 / size),
                1.0,
            ));
            let count = profile.bodies.len();
            legs[side] = [count - 3, count - 2, count - 1];
        }

        let degrees = |degrees: f32| degrees * (PI / 180.0);
        let cone = |swing: f32, twist: f32| JointLimit::ConeTwist {
            swing: degrees(swing),
            twist_min: -degrees(twist),
            twist_max: degrees(twist),
        };
        let mut join = |parent: usize, child: usize, axis: Vec3, limit: JointLimit, bend: Vec3| {
            let (parent_body, child_body) = (&profile.bodies[parent], &profile.bodies[child]);
            let pivot = at(usize::from(child_body.joint));
            let (from_parent, from_child) =
                (body_frame(&rest, parent_body).inverse(), body_frame(&rest, child_body).inverse());
            // A hinge turns about the axis from the bone toward `bend`; a ball joint twists about the bone.
            let (axis, reference) = match limit {
                JointLimit::Hinge { .. } => (unit(axis.cross(bend)).unwrap_or(Vec3::X), axis),
                JointLimit::ConeTwist { .. } => {
                    let across = if axis.dot(Vec3::Z).abs() < 0.9 { Vec3::Z } else { Vec3::Y };
                    (axis, unit(across - axis * axis.dot(across)).unwrap_or(Vec3::X))
                }
            };
            let in_frame = |frame: &Frame, v: Vec3| quat_rotate(frame.rotation, v);
            profile.joints.push(RagdollJoint {
                parent: parent as u16,
                child: child as u16,
                anchor_in_parent: from_parent.point(pivot),
                anchor_in_child: from_child.point(pivot),
                axis_in_parent: in_frame(&from_parent, axis),
                axis_in_child: in_frame(&from_child, axis),
                reference_in_parent: in_frame(&from_parent, reference),
                reference_in_child: in_frame(&from_child, reference),
                limit,
            });
        };
        let bone_of = |from: usize, to: Vec3| unit(to - at(from)).unwrap_or(Vec3::Y);
        join(0, 1, bone_of(spine, torso_top), cone(30.0, 25.0), Vec3::ZERO);
        if torso == 2 {
            join(1, 2, bone_of(chest.unwrap_or(spine), top), cone(30.0, 25.0), Vec3::ZERO);
        }
        join(torso, head_body, Vec3::Y, cone(45.0, 60.0), Vec3::ZERO);
        for side in 0..2 {
            let [upper, lower] = arms[side];
            join(
                torso,
                upper,
                bone_of(upper_arms[side], at(lower_arms[side])),
                cone(100.0, 80.0),
                Vec3::ZERO,
            );
            let forearm = bone_of(lower_arms[side], at(hands[side]));
            join(
                upper,
                lower,
                forearm,
                JointLimit::Hinge { min: degrees(-5.0), max: degrees(145.0) },
                Vec3::Z,
            );
        }
        for side in 0..2 {
            let [upper, lower, foot] = legs[side];
            join(0, upper, bone_of(upper_legs[side], at(lower_legs[side])), cone(80.0, 35.0), Vec3::ZERO);
            let shin = bone_of(lower_legs[side], at(feet[side]));
            join(
                upper,
                lower,
                shin,
                JointLimit::Hinge { min: degrees(-5.0), max: degrees(150.0) },
                Vec3::NEG_Z,
            );
            let toward = toes[side].map_or(Vec3::Z, |toes| bone_of(feet[side], at(toes)));
            join(lower, foot, toward, cone(35.0, 15.0), Vec3::ZERO);
        }
        profile.check(joints)?;
        Ok(profile)
    }
}

impl RagdollProfile {
    /// Changes the bodies and joints `document` names (M6 A13): each body, by the humanoid bone it rides in
    /// `bones`, takes the document's mass, its capsule's radius (its ends where they were, unless the radius is
    /// past half its length: then a sphere, its middle kept) or its box's half extents; each joint, by the
    /// bone of the body it holds, the document's limits in degrees, of the kind it has. What it leaves out stays as it was, and the result is checked against a skeleton of `joints`.
    /// Refuses a bone with no body or joint, a radius for a box or extents for a capsule, and limits of the
    /// other kind, by the document's field; a bone no body rides is refused naming the one that does, where
    /// that is the chest's other bone. On error the profile stays as it was. Allocates. A change to what
    /// it gives changes cooked profiles: bump
    /// `sapphire_pipeline::ragdoll::COOKER` with it, or caches keep the old ones.
    pub fn apply(
        &mut self,
        document: &RagdollOverride,
        bones: &[(HumanBone, usize)],
        joints: usize,
    ) -> Result<(), RagdollError> {
        let refuse =
            |field: String, problem: &str| RagdollError::Override { field, problem: problem.to_owned() };
        let body_of = |bone: HumanBone| {
            let (_, joint) = bones.iter().find(|(named, _)| *named == bone)?;
            self.bodies.iter().position(|body| usize::from(body.joint) == *joint)
        };
        // The chest's box rides `UpperChest` where the map has one, `Chest` where it doesn't.
        let rides = |bone: HumanBone| -> String {
            let other = match bone {
                HumanBone::Chest => Some(HumanBone::UpperChest),
                HumanBone::UpperChest => Some(HumanBone::Chest),
                _ => None,
            };
            match other.filter(|&other| body_of(other).is_some()) {
                Some(other) => {
                    format!("no body of this ragdoll rides that bone: the chest's box rides `{other:?}`")
                }
                None => "no body of this ragdoll rides that bone".to_owned(),
            }
        };
        let mut candidate = self.clone();
        for (&bone, &BodyOverride { mass, radius, half_extents }) in &document.bodies {
            let field = format!("bodies.{bone:?}");
            let body = body_of(bone).ok_or_else(|| refuse(field.clone(), &rides(bone)))?;
            let body = &mut candidate.bodies[body];
            if let Some(mass) = mass {
                body.mass = mass;
            }
            match (&mut body.shape, radius, half_extents) {
                (BodyShape::Capsule { half_height, radius: was }, Some(radius), None) => {
                    *half_height = sapphire_math::det::max(*half_height + *was - radius, 0.0);
                    *was = radius;
                }
                (BodyShape::Box { half_extents: was }, None, Some(half)) => *was = Vec3::from(half),
                (_, None, None) => {}
                (BodyShape::Box { .. }, Some(_), _) => {
                    return Err(refuse(
                        format!("{field}.radius"),
                        "the body is a box: give its half extents",
                    ));
                }
                (BodyShape::Capsule { .. }, _, Some(_)) => {
                    return Err(refuse(
                        format!("{field}.half_extents"),
                        "the body is a capsule: give its radius",
                    ));
                }
            }
        }
        let degrees = |degrees: f32| degrees * (PI / 180.0);
        for (&bone, &limit) in &document.joints {
            let field = format!("joints.{bone:?}");
            let joint = body_of(bone)
                .and_then(|body| self.joints.iter().position(|joint| usize::from(joint.child) == body))
                .ok_or_else(|| refuse(field.clone(), "no joint of this ragdoll holds that bone's body"))?;
            let joint = &mut candidate.joints[joint];
            joint.limit = match (joint.limit, limit) {
                (JointLimit::ConeTwist { .. }, JointOverride::ConeTwist { swing, twist }) => {
                    JointLimit::ConeTwist {
                        swing: degrees(swing),
                        twist_min: -degrees(twist),
                        twist_max: degrees(twist),
                    }
                }
                (JointLimit::Hinge { .. }, JointOverride::Hinge { min, max }) => {
                    JointLimit::Hinge { min: degrees(min), max: degrees(max) }
                }
                (JointLimit::ConeTwist { .. }, JointOverride::Hinge { .. }) => {
                    return Err(refuse(field, "the joint is a ball joint: give its `ConeTwist`"));
                }
                (JointLimit::Hinge { .. }, JointOverride::ConeTwist { .. }) => {
                    return Err(refuse(field, "the joint is a hinge: give its `Hinge`"));
                }
            };
        }
        candidate.check(joints)?;
        *self = candidate;
        Ok(())
    }

    /// Its cooked form, number for number. A change to what it gives changes cooked profiles: bump
    /// `sapphire_pipeline::ragdoll::COOKER` with it, or caches keep the old ones.
    #[must_use]
    pub fn to_cooked(&self) -> CookedRagdoll {
        let bodies = self
            .bodies
            .iter()
            .map(|body| CookedBody {
                joint: body.joint,
                shape: match body.shape {
                    BodyShape::Capsule { half_height, radius } => {
                        CookedShape::Capsule { half_height, radius }
                    }
                    BodyShape::Box { half_extents } => {
                        CookedShape::Box { half_extents: half_extents.to_array() }
                    }
                },
                mass: body.mass,
                offset: body.offset.to_array(),
                turn: body.turn.to_array(),
            })
            .collect();
        let joints = self
            .joints
            .iter()
            .map(|joint| CookedJoint {
                parent: joint.parent,
                child: joint.child,
                anchor_in_parent: joint.anchor_in_parent.to_array(),
                anchor_in_child: joint.anchor_in_child.to_array(),
                axis_in_parent: joint.axis_in_parent.to_array(),
                axis_in_child: joint.axis_in_child.to_array(),
                reference_in_parent: joint.reference_in_parent.to_array(),
                reference_in_child: joint.reference_in_child.to_array(),
                limit: match joint.limit {
                    JointLimit::ConeTwist { swing, twist_min, twist_max } => {
                        CookedLimit::ConeTwist { swing, twist_min, twist_max }
                    }
                    JointLimit::Hinge { min, max } => CookedLimit::Hinge { min, max },
                },
            })
            .collect();
        CookedRagdoll { bodies, joints }
    }

    /// The profile `cooked` holds, checked against a skeleton of `joints` joints: what the stage drops, from
    /// the profile cooked beside that skeleton. Allocates.
    pub fn from_cooked(cooked: &ArchivedCookedRagdoll, joints: usize) -> Result<Self, RagdollError> {
        let CookedRagdoll { bodies, joints: links } = cooked.to_native();
        let profile = Self {
            bodies: bodies
                .into_iter()
                .map(|body| RagdollBody {
                    joint: body.joint,
                    shape: match body.shape {
                        CookedShape::Capsule { half_height, radius } => {
                            BodyShape::Capsule { half_height, radius }
                        }
                        CookedShape::Box { half_extents } => {
                            BodyShape::Box { half_extents: Vec3::from(half_extents) }
                        }
                    },
                    mass: body.mass,
                    offset: Vec3::from(body.offset),
                    turn: Quat::from_array(body.turn),
                })
                .collect(),
            joints: links
                .into_iter()
                .map(|joint| RagdollJoint {
                    parent: joint.parent,
                    child: joint.child,
                    anchor_in_parent: Vec3::from(joint.anchor_in_parent),
                    anchor_in_child: Vec3::from(joint.anchor_in_child),
                    axis_in_parent: Vec3::from(joint.axis_in_parent),
                    axis_in_child: Vec3::from(joint.axis_in_child),
                    reference_in_parent: Vec3::from(joint.reference_in_parent),
                    reference_in_child: Vec3::from(joint.reference_in_child),
                    limit: match joint.limit {
                        CookedLimit::ConeTwist { swing, twist_min, twist_max } => {
                            JointLimit::ConeTwist { swing, twist_min, twist_max }
                        }
                        CookedLimit::Hinge { min, max } => JointLimit::Hinge { min, max },
                    },
                })
                .collect(),
        };
        profile.check(joints)?;
        Ok(profile)
    }
}

/// A body on `joint`, whose rest frame in the model is `joint_rest`, with its middle and turn in the
/// model's space at rest.
fn body_at(
    joint_rest: &Frame,
    joint: usize,
    middle: Vec3,
    turn: Quat,
    mass: f32,
    shape: BodyShape,
) -> RagdollBody {
    let undo = joint_rest.inverse();
    RagdollBody {
        joint: joint as u16,
        shape,
        mass,
        offset: undo.point(middle),
        turn: quat_mul(quat_conjugate(joint_rest.rotation), turn),
    }
}

/// A body's frame in the model's space when its skeleton rests at `rest`.
pub(crate) fn body_frame(rest: &[Frame], body: &RagdollBody) -> Frame {
    rest[usize::from(body.joint)].compose(&Frame { position: body.offset, rotation: body.turn, scale: 1.0 })
}
