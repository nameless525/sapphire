//! What a ragdoll is made of: bodies on a skeleton's bones and the joints between them
//! ([`RagdollProfile`]), and the one built from the humanoid map ([`RagdollProfile::humanoid`]).
//! Cooking profiles from a rig and an override document for the rest are M6 A13's.

use std::f32::consts::PI;

use sapphire_assets::rig::HumanBone;
use sapphire_body_pose::CharacterPose;
use sapphire_math::det::{quat_conjugate, quat_from_rotation_arc, quat_mul, quat_rotate};
use sapphire_math::{Quat, Vec3};

use super::maths::{Frame, unit};

/// The most bodies a ragdoll has.
pub const MAX_RAGDOLL_BODIES: usize = 24;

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
    #[error("the humanoid's {} bone is joint {joint}, which the pose doesn't have", .bone.name())]
    BoneOutOfRange { bone: HumanBone, joint: usize },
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

    /// A ragdoll for a humanoid, from `pose`'s rest and `bones`, which says which joint is which
    /// humanoid bone (as [`IkRig::new`](sapphire_body_pose::IkRig::new) takes it): a box for the hips,
    /// a capsule for the spine, a box for the chest (when the humanoid has one), a capsule each for the
    /// head, the upper and lower arms and legs, and a box for each foot; ball joints at the spine, neck,
    /// shoulders, hips and ankles, hinges at the elbows and knees. Sizes follow the legs' length,
    /// masses add to about 63 kg, and limits rest at the rest pose, a T-pose facing +Z. Hands and
    /// fingers, eyes, toes and shoulders ride the bodies above them. Allocates.
    pub fn humanoid(pose: &CharacterPose, bones: &[(HumanBone, usize)]) -> Result<Self, RagdollError> {
        let joints = pose.joint_count();
        let bone = |bone: HumanBone| -> Result<Option<usize>, RagdollError> {
            match bones.iter().find(|(named, _)| *named == bone) {
                Some(&(_, joint)) if joint >= joints => Err(RagdollError::BoneOutOfRange { bone, joint }),
                Some(&(_, joint)) => Ok(Some(joint)),
                None => Ok(None),
            }
        };
        let required = |name: HumanBone| bone(name)?.ok_or(RagdollError::MissingBone(name));
        // The rest pose's joints in the model's space.
        let mut rest = vec![Frame::IDENTITY; joints];
        for joint in 0..joints {
            let parent = pose.parent(joint).map_or(Frame::IDENTITY, |parent| rest[parent]);
            rest[joint] = parent.then(&pose.rest()[joint]);
        }
        let at = |joint: usize| rest[joint].position;

        let hips = required(HumanBone::Hips)?;
        let spine = required(HumanBone::Spine)?;
        let head = required(HumanBone::Head)?;
        let chest = match bone(HumanBone::UpperChest)? {
            Some(upper) => Some(upper),
            None => bone(HumanBone::Chest)?,
        };
        let neck = bone(HumanBone::Neck)?;
        let top = at(neck.unwrap_or(head));
        let side =
            |left: HumanBone, right: HumanBone| Ok::<_, RagdollError>([required(left)?, required(right)?]);
        let upper_legs = side(HumanBone::LeftUpperLeg, HumanBone::RightUpperLeg)?;
        let lower_legs = side(HumanBone::LeftLowerLeg, HumanBone::RightLowerLeg)?;
        let feet = side(HumanBone::LeftFoot, HumanBone::RightFoot)?;
        let toes = [bone(HumanBone::LeftToes)?, bone(HumanBone::RightToes)?];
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
                quat_from_rotation_arc(Vec3::Y, direction),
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
            let flat = unit(Vec3::new(toward.x, 0.0, toward.z)).unwrap_or(Vec3::Z);
            let length = Vec3::new(toward.x, 0.0, toward.z).length();
            profile.bodies.push(cuboid(
                feet[side],
                ankle + flat * (length * 0.4) - Vec3::Y * (0.03 * size),
                quat_from_rotation_arc(Vec3::Z, flat),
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
