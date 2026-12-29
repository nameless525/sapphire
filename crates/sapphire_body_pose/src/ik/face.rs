//! Hands and feet on a face it climbs (M6 A16b): each limb where the clip puts it, pulled along the face's
//! normal by how far the face a ray from it meets is from the face the clip was keyed against.
//!
//! - **One ray a limb** (four a frame while climbing, none otherwise): from a little behind where the clip
//!   puts the wrist or the ball of the foot, back along `-normal`, past the face. The caller casts it
//!   ([`LimbProbe`]), as feet's probes are cast, so the ground stays data here.
//! - **By the face's depth error, only along the normal.** The climb's clips are keyed against a flat face
//!   [`AUTHORED_WALL`] ahead of the root, each held hand and shoe its own gap off it and each reaching one
//!   swung out. A hit moves the limb by what the face it met is nearer or further than that, so a flat face
//!   where the clip put it changes nothing, a corner or a bump corrects only the difference, and a reaching
//!   hand keeps its swing and a shoe its pitch out. Where in the face's plane the clip put the limb stays, so
//!   the climb's reach and stride are the clip's and only the face's depth is the world's. A hit that faces
//!   more than 45° away from the held face (the other wall at an inside corner) or that the ray starts inside
//!   is no hit.
//! - **Round a corner, either face** (M6 A18, A16c's owed half): while a corner's turn carries the climber
//!   ([`HeldFace::turn`]), the held normal is the carry's, between the two faces', so a limb still on the face
//!   it left or already on the one it turns onto meets a face up to 90° off it. A hit within 45° of either
//!   face holds its limb on that face, by the gap the clip keyed off the held one, along the face's own normal:
//!   the limb is where the clip put it, moved onto that face's plane at the same gap.
//! - **On at once, off by easing.** A limb whose ray meets nothing (past an outside corner, over the lip) eases
//!   off over [`FADE`] from the pull it last had, as does every limb once the climb ends; one whose ray meets the
//!   face is on it that frame, as a hand put down is, so no frame of a climb has a hand off the face it can
//!   reach (a hand coming round a corner moves at most the clip's swing, a few centimetres, onto it). The fade
//!   runs on the owner's clock, so a frozen climber moves nothing.
//! - Each pull is a two-bone solve, its end keeping the clip's turn, the elbow's hint back and the knee's
//!   forward, as held hands and planted feet solve. Allocates nothing.
//!
//! # Hands on what a move holds (M6 A18)
//!
//! [`HandsOn`] puts the wrists on world points a traversal move holds while it runs, a mantle's ledge's edge or
//! a grapple's anchor, which the caller works out from the running move's aim: the mantles' and the grapple's
//! clips are keyed for one ledge's height and one anchor's place, and the move's warp brings the root to any
//! other, so without it the hands miss what she climbs or swings from. Each wrist is pulled from where the clip
//! put it all the way to its point, by the same two-bone solve, easing on over [`ONTO`] and off over [`FADE`]
//! once the move lets go, toward the last point it had. A point out of the arm's reach (a grapple's anchor at the
//! pull's start) straightens the arm toward it, as a reach does.

use sapphire_math::{Affine3A, Quat, Vec3};

use crate::ik::feet::{GroundHit, LegBones};
use crate::ik::hands::ArmBones;
use crate::ik::solve::{SolvePose, TwoBone, TwoBoneGoal, two_bone};
use crate::pose_math::PoseMath;

/// How long the hands take to come onto what a traversal move holds, in seconds (M6 A18).
const ONTO: f32 = 0.08;

/// The limbs a face holds, in the order probes and hits go: left hand, right hand, left foot, right foot.
const LIMBS: usize = 4;

/// How far behind a limb, out from the face, its ray starts, and how far past the limb it reaches into it.
const BEHIND: f32 = 0.3;
const PAST: f32 = 0.3;
/// How far past the limb its ray reaches while a corner's turn carries the climber: along the carry's normal, a
/// face up to 60° off it is twice as far away as along its own, and an outside corner's far face is about that.
const TURN_PAST: f32 = 2.0 * PAST;
/// How far ahead of the root, along the model's forward, the face is that the climb's clips were keyed against:
/// the capsule's radius and two skins, as `tools/motion/traversal.py` keys its `WALL` from the heroine's
/// profile (`test_traversal.py` holds the two together).
const AUTHORED_WALL: f32 = 0.32;
/// Seconds a limb takes to ease off the face.
const FADE: f32 = 0.12;
/// The least cosine between a hit's normal and the held face's: 45°.
const SAME_FACE: f32 = std::f32::consts::FRAC_1_SQRT_2;
/// How far a hand reaches before it eases off: see [`TwoBoneGoal::soften`].
const SOFTEN: f32 = 0.99;

/// The face a climber holds, as its hands and feet hold it: see the `face` module's docs.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HeldFace {
    /// Out of the face toward the climber, which faces into it: each limb's ray goes back along it.
    pub normal: Vec3,
    /// While a corner's turn carries the climber, the face it turns from and the one it turns onto, each out of
    /// its face (M6 A18): a hit within 45° of either holds its limb on that face.
    pub turn: Option<[Vec3; 2]>,
}

impl HeldFace {
    /// A face held off any corner.
    #[must_use]
    pub const fn on(normal: Vec3) -> Self {
        Self { normal, turn: None }
    }

    /// Whether a hit whose normal is `hit` is on a face this holds: within 45° of the held normal, or of either
    /// of a turn's faces.
    fn holds(&self, hit: Vec3) -> bool {
        let faces = self.turn.unwrap_or([self.normal; 2]);
        [self.normal, faces[0], faces[1]].iter().any(|&face| hit.dot(face) >= SAME_FACE)
    }
}

/// One limb's ray, in the world: from `from` along unit `direction`, `reach` long.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimbProbe {
    pub from: Vec3,
    pub direction: Vec3,
    pub reach: f32,
}

/// Where the limbs are on a face. See the `face` module's docs.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct FaceHold {
    sampled: bool,
    /// How much of each limb's pull shows, 0 to 1.
    weights: [f32; LIMBS],
    /// Each limb's last pull, in the model's space: where the face last had it, from where the clip put it.
    pulls: [Vec3; LIMBS],
}

/// A limb's joints as the face moves it.
struct Limb<'a> {
    chain: TwoBone,
    /// The joint whose ray finds the face: the wrist, or the ball of the foot (the ankle without one).
    tip: usize,
    path: &'a [u16],
    hint: Hint,
}

#[derive(Clone, Copy)]
enum Hint {
    /// An elbow, back from the frame the arm hangs from.
    Elbow { frame: usize, rest_frame: Quat },
    /// A knee, forward from its thigh.
    Knee { forward: Vec3 },
}

impl FaceHold {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    /// Whether every limb is fully on or fully off.
    pub(crate) fn is_settled(&self) -> bool {
        self.weights.iter().all(|&weight| weight == 0.0 || weight == 1.0)
    }

    /// Each limb's weight: the left and right arms', then the left and right legs'.
    #[cfg(test)]
    pub(crate) fn weights(&self) -> [f32; LIMBS] {
        self.weights
    }

    /// Each limb's last pull, in the model's space, in [`Self::weights`]' order.
    #[cfg(test)]
    pub(crate) fn pulls(&self) -> [Vec3; LIMBS] {
        self.pulls
    }

    /// How long a limb that meets nothing takes to let go, in seconds.
    #[cfg(test)]
    pub(crate) const FADE: f32 = FADE;

    /// Whether no limb shows anything.
    pub(crate) fn is_idle(&self) -> bool {
        self.weights.iter().all(|&weight| weight == 0.0)
    }

    /// Pulls `arms` and `legs` onto the face with world normal `face`, or eases them off with none, `dt` seconds
    /// on. `cast` answers each limb's ray. `pose` must be up to date for every limb's tip. Allocates nothing.
    #[expect(clippy::too_many_arguments, reason = "the limbs, the face and the world it's cast in")]
    pub(crate) fn solve(
        &mut self,
        pose: &mut SolvePose<'_>,
        arms: Option<&[ArmBones; 2]>,
        legs: Option<&[LegBones; 2]>,
        world_from_model: &Affine3A,
        face: Option<HeldFace>,
        dt: f32,
        mut cast: impl FnMut(LimbProbe) -> Option<GroundHit>,
    ) {
        if face.is_none() && self.is_idle() {
            return;
        }
        let math = pose.math();
        #[allow(clippy::disallowed_methods, reason = "until sapphire_math::det has an inverse (M7 ED12)")]
        let model_from_world = world_from_model.inverse();
        let origin = Vec3::from(world_from_model.translation);
        let scale = math.length_3a(world_from_model.matrix3.z_axis);
        let wall = AUTHORED_WALL * scale;
        // A first sample can arrive on a cut. Once drawn, hold those pulls until time moves.
        let face = face.filter(|_| !self.sampled || dt > 0.0);
        self.sampled = true;
        let step = dt.max(0.0) / FADE;
        for index in 0..LIMBS {
            let Some(limb) = limb(arms, legs, index) else { continue };
            let tip = pose.position(limb.tip);
            if let Some(held) = face {
                let normal = held.normal;
                let at = world_from_model.transform_point3(tip);
                let past = if held.turn.is_some() { TURN_PAST } else { PAST };
                let probe = LimbProbe {
                    from: at + normal * (BEHIND * scale),
                    direction: -normal,
                    reach: (BEHIND + past) * scale,
                };
                let hit = cast(probe).filter(|hit| held.holds(hit.normal));
                if let Some(hit) = hit {
                    let pull = if held.turn.is_none() {
                        // Along the held face's normal, by how far the plane the ray met is from the keyed one.
                        let depth = (origin - hit.point).dot(normal);
                        normal * (wall - depth)
                    } else {
                        // Mid-turn, onto the plane it met along that plane's own normal, at the gap the clip
                        // keyed the limb off the held face: on a face square to the held one this is the line
                        // above, written for a face at any angle.
                        let gap = (at - origin).dot(normal) + wall;
                        hit.normal * (gap - (at - hit.point).dot(hit.normal))
                    };
                    self.pulls[index] = model_from_world.transform_vector3(pull);
                }
                self.weights[index] = if hit.is_some() { 1.0 } else { eased_off(self.weights[index], step) };
            } else {
                self.weights[index] = eased_off(self.weights[index], step);
            }
            let weight = self.weights[index];
            if weight <= 0.0 {
                continue;
            }
            reach(pose, &limb, self.pulls[index] * weight, math);
        }
    }
}

/// Where the hands are on what a traversal move holds (M6 A18). See the [module docs](self).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub(crate) struct HandsOn {
    /// How much of each wrist's pull shows, 0 to 1: the left's, then the right's.
    weights: [f32; 2],
    /// Each wrist's last point, in the world.
    points: [Vec3; 2],
}

impl HandsOn {
    pub(crate) fn reset(&mut self) {
        *self = Self::default();
    }

    pub(crate) fn is_settled(&self) -> bool {
        self.weights.iter().all(|&weight| weight == 0.0 || weight == 1.0)
    }

    pub(crate) fn is_idle(&self) -> bool {
        self.weights.iter().all(|&weight| weight == 0.0)
    }

    /// Each wrist's weight, the left's then the right's.
    #[cfg(test)]
    pub(crate) fn weights(&self) -> [f32; 2] {
        self.weights
    }

    /// Pulls `arms`' wrists onto `points`, the left's and the right's in the world, or eases them off with none,
    /// `dt` seconds on. Allocates nothing.
    pub(crate) fn solve(
        &mut self,
        pose: &mut SolvePose<'_>,
        arms: Option<&[ArmBones; 2]>,
        world_from_model: &Affine3A,
        points: Option<[Vec3; 2]>,
        dt: f32,
    ) {
        if points.is_none() && self.is_idle() {
            return;
        }
        let math = pose.math();
        #[allow(clippy::disallowed_methods, reason = "until sapphire_math::det has an inverse (M7 ED12)")]
        let model_from_world = world_from_model.inverse();
        let dt = dt.max(0.0);
        for index in 0..2 {
            let Some(limb) = limb(arms, None, index) else { continue };
            self.weights[index] = match points.filter(|_| dt > 0.0) {
                Some(points) => {
                    self.points[index] = points[index];
                    (self.weights[index] + dt / ONTO).min(1.0)
                }
                None => eased_off(self.weights[index], dt / FADE),
            };
            let weight = self.weights[index];
            if weight <= 0.0 {
                continue;
            }
            let goal = model_from_world.transform_point3(self.points[index]);
            reach(pose, &limb, (goal - pose.position(limb.tip)) * weight, math);
        }
    }
}

/// `weight` eased `step` toward nothing.
fn eased_off(weight: f32, step: f32) -> f32 {
    (weight - step).max(0.0)
}

/// Limb `index`'s joints, for a rig that has it.
fn limb<'a>(
    arms: Option<&'a [ArmBones; 2]>,
    legs: Option<&'a [LegBones; 2]>,
    index: usize,
) -> Option<Limb<'a>> {
    if index < 2 {
        let arm = &arms?[index];
        Some(Limb {
            chain: arm.chain,
            tip: arm.chain.end,
            path: arm.path.as_slice(),
            hint: Hint::Elbow { frame: usize::from(arm.frame), rest_frame: arm.rest_frame },
        })
    } else {
        let leg = &legs?[index - 2];
        Some(Limb {
            chain: leg.chain,
            tip: leg.toes.map_or(leg.chain.end, usize::from),
            path: leg.path.as_slice(),
            hint: Hint::Knee { forward: leg.knee_forward },
        })
    }
}

/// Moves `limb`'s end by `by`, in the model's space, keeping its turn.
fn reach(pose: &mut SolvePose<'_>, limb: &Limb<'_>, by: Vec3, math: PoseMath) {
    if by.length_squared() < 1e-10 {
        return;
    }
    let end = limb.chain.end;
    let rotation = pose.rotation(end);
    let hint = match limb.hint {
        Hint::Elbow { frame, rest_frame } => {
            math.rotate(math.multiply(pose.rotation(frame), rest_frame.inverse()), Vec3::NEG_Z)
        }
        Hint::Knee { forward } => math.rotate(pose.rotation(limb.chain.root), forward),
    };
    let goal = TwoBoneGoal { target: pose.position(end) + by, pole: None, hint, soften: SOFTEN, weight: 1.0 };
    two_bone(pose, limb.chain, &goal);
    pose.refresh(limb.path);
    pose.set_rotation(end, rotation);
}
