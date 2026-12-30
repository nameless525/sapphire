//! Ragdolls: rigid bodies on a character's bones, solved by XPBD beside the springs' cloth (spec §5.13,
//! M6 A10). Presentation only: nothing here reaches a hit volume, the simulation or a checksum.
//!
//! The stage's ragdolls are `sapphire_ragdoll`'s, on the physics crate's solver (ADR 0005). That crate uses this one's
//! profiles, ground, throws, reactions, [`RagdollRig`] and [`RagdollRest`]. The solver here, [`Ragdoll`], is what its
//! tests and comparisons are held against.
//!
//! - **[`RagdollProfile`]** says what a ragdoll is made of: capsules and boxes on bones, with masses,
//!   joined by cone-twist and hinge joints with limits. The cook builds one from a skinned source's
//!   humanoid map with [`RagdollProfile::humanoid`], changes it by the source's override document
//!   ([`RagdollProfile::apply`]) and writes it as a [`CookedRagdoll`] beside the skeleton (M6 A13), which
//!   the stage reads back with [`RagdollProfile::from_cooked`].
//! - **[`Ragdoll`]** is one character's, made once from a profile (which allocates); after that nothing
//!   allocates. [`Ragdoll::start`] takes it from a pose and the pose before it, so it falls at the
//!   pose's own velocity; [`Ragdoll::update`] steps it over a frame of the owner's clock against a
//!   [`RagdollGround`], and [`Ragdoll::write_pose`] turns the pose's bones as its bodies lie, until
//!   whoever owns the character hands the pose back to its clips.
//! - **Powered (M6 A12):** [`Ragdoll::start_powered`] starts one whose joints pull each body back toward a
//!   target pose, fed each frame by [`Ragdoll::drive_toward`] (a graph's pose), its root body held on the
//!   target's root, so a struck body ([`Ragdoll::strike`]) reels and comes back to what its clips play;
//!   [`Ragdoll::off_target`] says how far it still is, and [`Ragdoll::let_loose`] turns it into a fall. The
//!   drives' numbers are a [`RagdollReactions`] document's.
//! - **[`RagdollGround`]** is the ground as plain data, static shapes in the world's space (planes,
//!   boxes, capsules, spheres, triangles), which whoever knows the ground gathers near the ragdoll, as
//!   foot IK's ground is gathered: the stage, from the physics world's statics.
//!
//! # How it steps
//!
//! Extended position-based dynamics for rigid bodies (Müller et al., 2020): each frame is split into
//! [`RagdollQuality::substeps`] sub-steps, or more while a body moves or spins fast: as many as keep
//! every body's fastest probe's travel over the frame's last sub-step, at the velocities the frame
//! starts with, within its contact reach, up to [`MAX_RAGDOLL_SUBSTEPS`], so below the cap neither a
//! hard throw nor a hitch's long frame carries a probe further in one than a contact is found from, at
//! a phone's two sub-steps or a desktop's four; a ragdoll resting or slow keeps its tier's count. A
//! joint can throw a limb faster within the frame than it started; a box's entry face, a triangle's
//! hold widened by the probe's own travel and the contacts' last pass answer that, though a static
//! sphere or capsule thinner than a sub-step's travel can still be passed (Limits, below).
//! Each sub-step moves every body by its velocity and
//! gravity, solves every joint and contact [`RagdollQuality::iterations`] times, Gauss–Seidel in the
//! profile's order, and the contacts once more, catching any point a joint pulled into the ground from
//! out of reach, takes the velocities from how far the bodies went, and then solves the contacts' friction and bounce and the joints' damping on those velocities. A joint
//! holds its child within its limits (a cone and a twist, or a hinge's axis and angle) and then its
//! anchors together; a contact holds a
//! body's probe points (a capsule's ends and its point nearest the shape, a box's corners) out of the
//! ground, with static friction in the positions and dynamic friction in the velocities.
//!
//! Which shapes a body may meet is asked once a frame, of the box its motion over the frame sweeps
//! (from where it is to where its speed and gravity would carry it, widened by its size and the
//! contacts' reach); contacts are found each sub-step among those. A box is left through the face a
//! point entered by, a point within a millimetre of a face counting as having come through it (a
//! corner resting on a face stays on it) unless its body's middle lies beyond the face opposite; a
//! point deeper inside all along leaves by the nearest face, or by the one opposite when its body's
//! middle lies beyond that one; and one a joint dragged from deep inside out of the face opposite its
//! body's middle (out of that face alone, not past an edge) goes back through to the middle's side, so
//! a corner dragged through a thin slab leaves by the top its body is over.
//! A triangle holds a point out its front (its winding's side: a height field's
//! squares face up, and ground meshes face out) while it lies no deeper behind it than its radius, the
//! contacts' reach and its travel over the sub-step, so one a sub-step left a few centimetres under a
//! mesh floor or a terrain comes back up; deeper, it isn't touched, so a limb under a terrain's rim
//! beside a hole isn't pushed up through it, and ground meshes are open surfaces or thicker than that.
//! A plane can't be tunnelled at all.
//!
//! # Time and sleep
//!
//! The clock is the owner's, as the springs' is: a frame of 0 seconds (a frozen clock, hitstop) steps
//! nothing and the pose holds to the bit. Intervals below `f32::EPSILON` seconds also count as zero,
//! including at the start, so even the smallest sub-step has a usable reciprocal. A frame longer than
//! [`MAX_FRAME_SECONDS`] is stepped as that long, so a hitch slows the fall rather than blowing it up.
//! Once it has lain on the ground for [`SETTLE_AFTER`] seconds its bodies are damped harder and harder
//! over [`SETTLE_RAMP`] more, so that a pose two constraints fight over (a head the floor and the neck's
//! limit both hold) comes to rest rather than twitching. Lying on the ground means a contact pushed in
//! that frame, not a shape within reach; frames with none age nothing and settle nothing, and after
//! [`AIRBORNE_RESET`] of them the time on the ground starts again: a drop that leaves the ground that
//! long (off a ledge, off a ramp's end) falls at full speed. Only that restarts it: one still sliding or
//! rolling in contact (down a slope, or down stairs, whose gaps in the air are shorter) ages all the
//! while, is damped from [`SETTLE_AFTER`], and at [`SETTLE_LIMIT`] sleeps where it is, moving or not.
//! After continuous support while no body has gone further than [`SLEEP_DRIFT`] or turned further than [`SLEEP_TURN`]
//! from where it lay [`SLEEP_SECONDS`] before, the ragdoll sleeps: it steps nothing more until it starts
//! again, and its pose holds. Sleep is judged by how far each body went, not how fast, so a twitch that
//! goes nowhere doesn't keep it awake; once fully settled it sleeps as soon as every body is slower
//! than [`SETTLED_SPEED`] and [`SETTLED_SPIN`], so a creep two constraints keep up can't either; and
//! after [`SETTLE_LIMIT`] on the ground it sleeps whatever it does. All three sleep only on a frame a
//! contact pushed in.
//!
//! # Drives (M6 A12)
//!
//! While powered, every body but the root is pulled toward its target's turn in the world's space, an XPBD
//! angular constraint of its own (Müller et al., 2020, §3.3.2) solved before its joint's limits and anchors
//! in each iteration, its multiplier carried through the sub-step's iterations, its target eased along the
//! frame as the root's is. It acts on the body alone, not on its parent too as a joint's torque would: a
//! pull that turned the parent back set the chain swinging, one body against the next, and nothing in a
//! reaction needs the momentum kept. Its compliance is one over the drive's angular frequency squared times
//! all the body carries about its joint's anchor (every body below it, summed as the powered start finds
//! them), so a drive answers at its group's [`RagdollDrive::frequency`] however heavy the chain it holds;
//! its [`RagdollDrive::damping`] (a ratio, 1 critical) takes the body's speed and spin, less its target's,
//! in the velocity pass. The root body has no give while powered: each sub-step sets it on the target's
//! root, a straight line through the frame, so the drawn body never leaves where its owner stands it. Its
//! muscles carry its weight (no gravity while powered), contacts still hold, it solves at least
//! [`POWERED_ITERATIONS`] a sub-step, and it never settles or sleeps.
//!
//! # The same bytes everywhere
//!
//! Everything is scalar `f32` on [`Vec3`] and `sapphire_math::det`'s quaternion
//! steps, with no SIMD type's arithmetic and no `std` transcendental, in a fixed order, so a drop's
//! pose is the same bytes on every architecture (a test pins one).
//!
//! # Limits
//!
//! - Bodies don't meet each other, only the ground: a joint's limits are what keep an arm out of the
//!   chest.
//! - Contacts are against probe points, so a box body can sink across a static box's edge between its
//!   corners, and a capsule meets a box or a triangle at its ends and at one point found between.
//! - A box body's corner hooked on a thin box's far face (a railing the body straddles, its middle
//!   beyond the near face) is pushed back through to its body's side in one sub-step, a pop of the
//!   box's thickness: locally it is a corner a joint dragged through a thin slab. Leaving by the face
//!   that last held the probe, from the sub-step before's contacts, would tell the two apart; that is
//!   owed.
//! - Static spheres and capsules read no history: a probe that crosses one's middle in a sub-step is
//!   pushed out of its far side, so a pole or a rail gathered as a capsule under 5 cm in radius (a
//!   sub-step's travel below the cap) can be passed by a fast body or a limb a joint throws. Owed with
//!   the railing's pop.
//! - No gyroscopic term: a body spins about a fixed axis between contacts and joints.
//! - A powered ragdoll's drives are angular alone and in the world's space: its root is held on the
//!   target's, every other body reaches its target's place through its joint's anchors, and a moving
//!   target is followed a few centimetres behind (a test bounds it).
//! - The ground stands still: it is gathered as the ragdoll starts and when it falls out of what was
//!   gathered, and a sleeping ragdoll doesn't wake if the ground moves.

mod fall;
mod ground;
mod maths;
mod profile;
mod reactions;
mod rig;

pub use fall::{DeathFall, DeathFallError, RagdollThrow};
pub use ground::{MAX_GROUND_SHAPES, RagdollGround, RagdollShape};
pub use maths::{held, spin};
pub use profile::{
    BodyShape, JointLimit, MAX_RAGDOLL_BODIES, RagdollBody, RagdollError, RagdollJoint, RagdollProfile,
};
pub use reactions::{ComingBack, RagdollDrive, RagdollReactions, RagdollReactionsError, ReactionTiming};
pub use rig::{RagdollMotion, RagdollRest, RagdollRig, RagdollStart};
pub use sapphire_assets::ragdoll::{
    ArchivedCookedRagdoll, CookedRagdoll, RAGDOLL_DOCUMENT_EXTENSION, RAGDOLL_EXTENSION, RagdollOverride,
};

use std::f32::consts::FRAC_PI_2;

use sapphire_body_pose::{CharacterPose, Transform};
use sapphire_math::det::{max, min, quat_angle_between, quat_conjugate, quat_nlerp, quat_rotate, wrap_angle};
use sapphire_math::{Mat4, Quat, Vec3};

use self::ground::on_segment;
use self::maths::{angle_about, angle_between, rotate_about, turned, unit};

/// Gravity, in metres a second squared, down the world's −Y.
pub const GRAVITY: f32 = 9.81;

/// The fewest iterations a powered ragdoll solves a sub-step (M6 A12), whatever its tier's quality.
pub const POWERED_ITERATIONS: u32 = 2;
/// The longest frame a ragdoll steps: a longer one steps this long.
pub const MAX_FRAME_SECONDS: f32 = 1.0 / 15.0;
/// The shortest: less counts as no time.
pub const MIN_FRAME_SECONDS: f32 = f32::EPSILON;
/// How far every body may go, in metres, and turn, in radians, over how long in the owner clock's seconds,
/// for a ragdoll to sleep.
pub const SLEEP_DRIFT: f32 = 0.01;
pub const SLEEP_TURN: f32 = 0.03;
pub const SLEEP_SECONDS: f32 = 0.3;
/// How long a ragdoll lies on the ground, in the owner clock's seconds, before it settles, and over how
/// long its settling damping grows to [`SETTLE_DAMPING`] a second.
pub const SETTLE_AFTER: f32 = 1.0;
pub const SETTLE_RAMP: f32 = 1.0;
pub const SETTLE_DAMPING: f32 = 30.0;
/// Once fully settled, how slowly every body must move, in metres a second, and turn, in radians a
/// second, for a ragdoll to sleep however it creeps: two constraints that disagree (a limit and the
/// floor) can push a body a centimetre a second for ever.
pub const SETTLED_SPEED: f32 = 0.1;
pub const SETTLED_SPIN: f32 = 1.0;
/// The longest a ragdoll lies on the ground before it sleeps however it twitches, in the owner clock's
/// seconds: half a second after it is fully settled, when its damping has left nothing to see.
pub const SETTLE_LIMIT: f32 = SETTLE_AFTER + SETTLE_RAMP + 0.5;
/// How long a ragdoll goes with no contact pushing, in the owner clock's seconds, before its time on the
/// ground starts again: off a ledge, it falls as from a start.
pub const AIRBORNE_RESET: f32 = 0.2;
/// The most sub-steps a frame and iterations a sub-step, whatever is asked.
pub const MAX_RAGDOLL_SUBSTEPS: u32 = 8;
pub const MAX_RAGDOLL_ITERATIONS: u32 = 4;

/// The fastest a body moves and turns: a pose's velocity is held to it at the start, and so is every
/// sub-step's.
pub const MAX_SPEED: f32 = 12.0;
pub const MAX_SPIN: f32 = 30.0;
/// Friction against the ground, static and moving, and the bounce of a landing faster than a sub-step's
/// worth of gravity's pull.
const STATIC_FRICTION: f32 = 0.7;
pub const DYNAMIC_FRICTION: f32 = 0.5;
pub const RESTITUTION: f32 = 0.05;
/// How quickly a joint's two bodies come to turn alike, and a body to stop moving and turning, a second;
/// and how quickly a body touching the ground stops turning, since nothing else stops a capsule rolling.
pub const JOINT_DAMPING: f32 = 2.0;
pub const LINEAR_DAMPING: f32 = 0.05;
pub const ANGULAR_DAMPING: f32 = 0.5;
pub const ROLLING_DAMPING: f32 = 6.0;
/// The least of a body's moments of inertia, as a share of its greatest: a thin capsule turns about its
/// length no faster than this lets it.
const LEAST_INERTIA: f32 = 0.3;
/// How far beyond a body's swept box a frame's shapes are looked for, and how near a shape a probe is
/// held as a contact before it touches, in metres: a joint's pull later in the sub-step can't then press a
/// probe into a shape no contact holds it out of.
const REACH: f32 = 0.05;
/// The most contacts a sub-step holds; past it, contacts are counted (`contacts_dropped`) and left out.
const MAX_CONTACTS: usize = 192;

/// How finely a ragdoll is stepped: a tier's (spec §5.13; the stage sets it through `set_motion_tier`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RagdollQuality {
    /// The least sub-steps a frame: more while a body moves fast ([`Ragdoll::update`]), and at most
    /// [`MAX_RAGDOLL_SUBSTEPS`].
    pub substeps: u32,
    /// Times every joint and contact is solved a sub-step, at most [`MAX_RAGDOLL_ITERATIONS`].
    pub iterations: u32,
}

impl RagdollQuality {
    pub const DESKTOP_HIGH: Self = Self { substeps: 4, iterations: 2 };
    pub const DESKTOP_LOW: Self = Self { substeps: 2, iterations: 2 };
    pub const MOBILE_HIGH: Self = Self { substeps: 2, iterations: 1 };
    pub const MOBILE_LOW: Self = Self { substeps: 2, iterations: 1 };

    fn held(self) -> Self {
        Self {
            substeps: self.substeps.clamp(1, MAX_RAGDOLL_SUBSTEPS),
            iterations: self.iterations.clamp(1, MAX_RAGDOLL_ITERATIONS),
        }
    }
}

/// Which of a powered ragdoll's drives a body takes (M6 A12), read from where it lies against the root body
/// as the skeleton rests (a humanoid facing +Z, up +Y): further out to the side than the root's half width,
/// an arm; else below the root's middle, a leg; else the torso, the root, the spine, the chest and the head.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum BodyGroup {
    Torso,
    Arms,
    Legs,
}

impl BodyGroup {
    pub const ALL: [Self; 3] = [Self::Torso, Self::Arms, Self::Legs];

    /// Its place in a list of drives by group.
    #[must_use]
    pub fn index(self) -> usize {
        self as usize
    }
}

/// What a ragdoll did in a frame ([`Ragdoll::update`]), for the counters (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RagdollWork {
    /// Whether it stepped at all: awake, and with time passing.
    pub stepped: bool,
    pub substeps: u32,
    /// Its bodies.
    pub bodies: u32,
    /// Body and shape pairs looked at this frame, and those past the room.
    pub pairs: u32,
    pub pairs_dropped: u32,
    /// Contacts found, all sub-steps together, and the most in one sub-step.
    pub contacts: u32,
    pub most_contacts: u32,
    /// Contacts found past the room.
    pub contacts_dropped: u32,
    /// Shapes its ground refused since it was gathered ([`RagdollGround::dropped`]).
    pub shapes_dropped: u32,
    /// Joint and contact solves, all sub-steps and iterations together: a joint's anchors and its limits
    /// count one each.
    pub joint_solves: u32,
    pub contact_solves: u32,
    /// Whether it fell asleep this frame.
    pub slept: bool,
}

/// A rigid body as it stands, in the world's space and metres.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Body {
    position: Vec3,
    rotation: Quat,
    /// Where it stood when the sub-step began.
    before_position: Vec3,
    before_rotation: Quat,
    velocity: Vec3,
    spin: Vec3,
    inverse_mass: f32,
    /// In the body's own frame, about its axes.
    inverse_inertia: Vec3,
    /// Its shape in metres.
    shape: BodyShape,
}

impl Body {
    /// `v` through the inverse of the body's inertia, both in the world's space.
    fn through_inertia(&self, v: Vec3) -> Vec3 {
        quat_rotate(self.rotation, self.inverse_inertia * quat_rotate(quat_conjugate(self.rotation), v))
    }

    /// How much a push along unit `n` at `arm` from the middle moves that point along `n`, a unit push.
    fn give(&self, arm: Vec3, n: Vec3) -> f32 {
        let turn = arm.cross(n);
        self.inverse_mass + turn.dot(self.through_inertia(turn))
    }

    /// How much a unit turn about unit `n` turns the body about `n`.
    fn turn_give(&self, n: Vec3) -> f32 {
        n.dot(self.through_inertia(n))
    }

    /// Moves and turns it by `impulse` pushed at `arm` from its middle: positions, for XPBD's solves.
    fn push(&mut self, arm: Vec3, impulse: Vec3) {
        self.position += impulse * self.inverse_mass;
        self.rotation = turned(self.rotation, self.through_inertia(arm.cross(impulse)));
    }

    /// Turns it by the angular impulse `impulse`.
    fn twist(&mut self, impulse: Vec3) {
        self.rotation = turned(self.rotation, self.through_inertia(impulse));
    }

    /// The same as [`Self::push`] for its velocities.
    fn kick(&mut self, arm: Vec3, impulse: Vec3) {
        self.velocity += impulse * self.inverse_mass;
        self.spin += self.through_inertia(arm.cross(impulse));
    }

    /// `point`, in its own frame, in the world's.
    fn point(&self, point: Vec3) -> Vec3 {
        self.position + quat_rotate(self.rotation, point)
    }

    /// The same, where it stood as the sub-step began.
    fn point_before(&self, point: Vec3) -> Vec3 {
        self.before_position + quat_rotate(self.before_rotation, point)
    }
}

/// A joint as the solver holds it: the profile's, with its anchors in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Joint {
    parent: usize,
    child: usize,
    anchor_in_parent: Vec3,
    anchor_in_child: Vec3,
    axis_in_parent: Vec3,
    axis_in_child: Vec3,
    reference_in_parent: Vec3,
    reference_in_child: Vec3,
    limit: JointLimit,
}

/// A probe point of a body held out of a shape through a sub-step.
#[derive(Clone, Copy, Debug, PartialEq)]
struct Contact {
    body: u8,
    shape: u16,
    /// The probe's middle, in the body's frame, and its radius.
    point: Vec3,
    radius: f32,
    /// Where the probe's middle stood as the sub-step began, in the world's space.
    came_from: Vec3,
    /// The way out, and how far it was pushed that way, as of the last solve.
    normal: Vec3,
    pushed: f32,
    /// How fast the probe's point was coming in along the normal before the solve.
    closing: f32,
}

/// One character's ragdoll: see the [module docs](self). A clone (the tests take one, to compare) holds
/// only the room its pools had, so its first frame may grow them: make each character's with `new`.
#[derive(Clone, Debug, PartialEq)]
pub struct Ragdoll {
    rig: RagdollRig,
    rest: RagdollRest,
    /// These, their targets and their histories use world axes about the rig's origin.
    bodies: Vec<Body>,
    joints: Vec<Joint>,
    contacts: Vec<Contact>,
    /// The frame's body and shape pairs, sized at [`Ragdoll::new`] for every body against every shape a
    /// ground holds ([`MAX_GROUND_SHAPES`]), so none is ever left out: 1,792 for the humanoid's 14
    /// bodies. A body's own box typically meets 8 to 12 of a terrain's triangles, some 170 pairs for the
    /// humanoid; moving diagonally at top speed over a 1/15 s frame one can straddle 3 by 3 squares, 18
    /// triangles, about 250 pairs, and a prop beside it adds more.
    pairs: Vec<(u8, u16)>,
    /// How many pairs `pairs` holds at most: past it (never, while a ground holds no more than
    /// [`MAX_GROUND_SHAPES`]) pairs are counted (`pairs_dropped`) and left out.
    pair_limit: usize,
    started: bool,
    /// While powered, the drives by group: see the module docs.
    powered: Option<[RagdollDrive; 3]>,
    /// Each body's target relative to the origin, as the last [`Self::drive_toward`] set it, and as the frame
    /// before consumed it: the root is set along the line between them, and the drives' damping reads the
    /// target's motion from them: each body's speed and spin over the frame.
    targets: Vec<(Vec3, Quat)>,
    targets_from: Vec<(Vec3, Quat)>,
    target_motion: Vec<(Vec3, Vec3)>,
    /// Each joint's drive multiplier through a sub-step's iterations, and what its child turns about the
    /// joint's anchor as the powered start found it: every body below the joint, kilogram square metres.
    lambdas: Vec<f32>,
    drive_inertia: Vec<f32>,
}

impl Ragdoll {
    /// A ragdoll of `profile` for characters posed as `pose` is, not yet started. Allocates; nothing
    /// after it does.
    pub fn new(profile: &RagdollProfile, pose: &CharacterPose) -> Result<Self, RagdollError> {
        let rig = RagdollRig::new(profile, pose)?;
        let bodies = profile.bodies.len();
        let pair_limit = bodies * MAX_GROUND_SHAPES;
        let rest_body = Body {
            position: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            before_position: Vec3::ZERO,
            before_rotation: Quat::IDENTITY,
            velocity: Vec3::ZERO,
            spin: Vec3::ZERO,
            inverse_mass: 0.0,
            inverse_inertia: Vec3::ZERO,
            shape: BodyShape::Box { half_extents: Vec3::ONE },
        };
        Ok(Self {
            rig,
            rest: RagdollRest::new(bodies),
            bodies: vec![rest_body; bodies],
            joints: profile
                .joints
                .iter()
                .map(|joint| Joint {
                    parent: usize::from(joint.parent),
                    child: usize::from(joint.child),
                    anchor_in_parent: joint.anchor_in_parent,
                    anchor_in_child: joint.anchor_in_child,
                    axis_in_parent: joint.axis_in_parent,
                    axis_in_child: joint.axis_in_child,
                    reference_in_parent: joint.reference_in_parent,
                    reference_in_child: joint.reference_in_child,
                    limit: joint.limit,
                })
                .collect(),
            contacts: Vec::with_capacity(MAX_CONTACTS),
            pairs: Vec::with_capacity(pair_limit),
            pair_limit,
            started: false,
            powered: None,
            targets: vec![(Vec3::ZERO, Quat::IDENTITY); bodies],
            targets_from: vec![(Vec3::ZERO, Quat::IDENTITY); bodies],
            target_motion: vec![(Vec3::ZERO, Vec3::ZERO); bodies],
            lambdas: vec![0.0; profile.joints.len()],
            drive_inertia: vec![0.0; profile.joints.len()],
        })
    }

    /// Starts it from a pose, `now`, the locals of a pose of the character it was made for, placed in the
    /// world by `world_from_model`, moving as it moved from `before` over the `seconds` between them (0
    /// for a ragdoll that starts still). Wakes it. Allocates nothing.
    pub fn start(&mut self, now: &[Transform], before: &[Transform], seconds: f32, world_from_model: &Mat4) {
        self.start_moving(now, before, seconds, world_from_model, world_from_model);
    }

    /// [`Self::start`] for a character that was placed by `before_world_from_model` as it stood in
    /// `before`: root motion or its actor's own motion carried into the fall.
    pub fn start_moving(
        &mut self,
        now: &[Transform],
        before: &[Transform],
        seconds: f32,
        world_from_model: &Mat4,
        before_world_from_model: &Mat4,
    ) {
        self.rig.start((now, before, seconds), world_from_model, before_world_from_model, |index, start| {
            self.bodies[index] = Body {
                position: start.position,
                rotation: start.rotation,
                before_position: start.position,
                before_rotation: start.rotation,
                velocity: start.velocity,
                spin: start.spin,
                inverse_mass: start.inverse_mass,
                inverse_inertia: start.inverse_inertia,
                shape: start.shape,
            };
        });
        // The joints' anchors in metres, by their bodies' scales.
        for (index, joint) in self.joints.iter_mut().enumerate() {
            [joint.anchor_in_parent, joint.anchor_in_child] = self.rig.anchors(index);
        }
        self.started = true;
        self.powered = None;
        self.wake();
    }

    /// [`Self::start_moving`], powered (M6 A12): from now on each joint pulls toward the pose the last
    /// [`Self::drive_toward`] gave by `drives` (by [`BodyGroup`]), and the root body is held on that pose's
    /// root; until a target is given, the pose it starts from is the target. Allocates nothing.
    pub fn start_powered(
        &mut self,
        (now, before, seconds): (&[Transform], &[Transform], f32),
        world_from_model: &Mat4,
        before_world_from_model: &Mat4,
        drives: [RagdollDrive; 3],
    ) {
        self.start_moving(now, before, seconds, world_from_model, before_world_from_model);
        self.powered = Some(drives);
        let root = &mut self.bodies[0];
        root.inverse_mass = 0.0;
        root.inverse_inertia = Vec3::ZERO;
        for ((target, from), body) in self.targets.iter_mut().zip(&mut self.targets_from).zip(&self.bodies) {
            *target = (body.position, body.rotation);
            *from = *target;
        }
        self.target_motion.fill((Vec3::ZERO, Vec3::ZERO));
        let bodies = &self.bodies;
        self.rig.carried(|index| (bodies[index].position, bodies[index].rotation), &mut self.drive_inertia);
    }

    /// Whether it is powered: started by [`Self::start_powered`] and not let loose since.
    #[must_use]
    pub fn is_powered(&self) -> bool {
        self.started && self.powered.is_some()
    }

    /// The pose a powered ragdoll's drives pull toward from its next frame: `target`, the locals of a pose
    /// of the character it was made for, placed at `world_from_model`. The joints no body drives take the
    /// target's turns as they are, so a hand or a toe plays what the target does. Allocates nothing.
    pub fn drive_toward(&mut self, target: &[Transform], world_from_model: &Mat4) {
        self.rig.aim(target, world_from_model, |index, place| self.targets[index] = place);
    }

    /// A blow on a powered ragdoll: every torso body but the root (the spine, the chest, the head) moves at
    /// `velocity` more and turns at `spin` more, about the root, so the upper body reels from it and the
    /// arms follow on their joints. Allocates nothing.
    pub fn strike(&mut self, velocity: Vec3, spin: Vec3) {
        let pivot = self.bodies[0].position;
        for (index, body) in self.bodies.iter_mut().enumerate().skip(1) {
            if self.rig.groups()[index] != BodyGroup::Torso {
                continue;
            }
            body.velocity = held(body.velocity + velocity + spin.cross(body.position - pivot), MAX_SPEED);
            body.spin = held(body.spin + spin, MAX_SPIN);
        }
    }

    /// Lets a powered ragdoll go loose where it is, as it moves (a defeat's fall from a powered reaction):
    /// its drives stop and its root has its mass again. Wakes it. Allocates nothing.
    pub fn let_loose(&mut self) {
        if self.powered.take().is_none() {
            return;
        }
        let root = &mut self.bodies[0];
        let mass = self.rig.bodies()[0].mass;
        root.inverse_mass = 1.0 / mass;
        root.inverse_inertia = root.shape.inverse_inertia(mass);
        self.wake();
    }

    /// How far a powered ragdoll's bodies are from the target the last [`Self::drive_toward`] gave: the
    /// farthest a body's middle lies from its target's, in metres, and the most a body is turned from its
    /// target's, in radians. Nothing before a start.
    #[must_use]
    pub fn off_target(&self) -> (f32, f32) {
        if !self.started {
            return (0.0, 0.0);
        }
        self.bodies.iter().zip(&self.targets).fold((0.0, 0.0), |(far, turned), (body, target)| {
            (
                max(far, (body.position - target.0).length()),
                max(turned, quat_angle_between(body.rotation, target.1)),
            )
        })
    }

    /// Each body's drive group, in the profile's order.
    #[must_use]
    pub fn groups(&self) -> &[BodyGroup] {
        self.rig.groups()
    }

    /// Awake, and on the ground for no time yet: what a start and a throw leave it.
    fn wake(&mut self) {
        self.rest.wake(self.bodies.iter().map(|body| (body.position, body.rotation)));
    }

    /// Adds a blow's `velocity` and `spin` to the whole ragdoll as one rigid thing: each body moves at
    /// `velocity` and as `spin` about their middle of mass carries it, and turns at `spin`. Wakes it, and
    /// lets a powered one loose first ([`Self::let_loose`]): a throw is a fall.
    pub fn throw(&mut self, velocity: Vec3, spin: Vec3) {
        self.let_loose();
        let (mut weighted, mut mass) = (Vec3::ZERO, 0.0);
        for body in &self.bodies {
            let body_mass = 1.0 / body.inverse_mass;
            weighted += body.position * body_mass;
            mass += body_mass;
        }
        let middle = weighted / mass;
        for body in &mut self.bodies {
            body.velocity = held(body.velocity + velocity + spin.cross(body.position - middle), MAX_SPEED);
            body.spin = held(body.spin + spin, MAX_SPIN);
        }
        self.wake();
    }

    /// Steps it `seconds` of the owner's clock against `ground`, at `quality`: see the module docs.
    /// Nothing moves before a start, while it sleeps or when no time passes. Allocates nothing.
    pub fn update(&mut self, seconds: f32, ground: &RagdollGround, quality: RagdollQuality) -> RagdollWork {
        let mut work = RagdollWork { bodies: self.bodies.len() as u32, ..RagdollWork::default() };
        if !self.started || self.rest.is_asleep() || seconds.is_nan() || seconds < MIN_FRAME_SECONDS {
            return work;
        }
        let mut quality = quality.held();
        if self.powered.is_some() {
            // One iteration leaves the anchors soft under the drives, and a struck body swings on past its
            // count at 30 frames a second: a powered reaction solves at least this many.
            quality.iterations = quality.iterations.max(POWERED_ITERATIONS);
        }
        let seconds = min(seconds, MAX_FRAME_SECONDS);
        let substeps = self.substeps_for(seconds, quality.substeps);
        let step = seconds / substeps as f32;
        work.stepped = true;
        work.substeps = substeps;
        work.shapes_dropped = ground.dropped();
        self.find_pairs(ground, seconds, &mut work);
        // How hard it settles this frame: nothing until it has lain on the ground a while, nor off it.
        let settling = if self.powered.is_none() { self.rest.settling() } else { 0.0 };
        // The target's own motion over the frame, which the drives' damping leaves be.
        if self.powered.is_some() {
            for ((motion, from), to) in
                self.target_motion.iter_mut().zip(&self.targets_from).zip(&self.targets)
            {
                *motion =
                    (held((to.0 - from.0) / seconds, MAX_SPEED), held(spin(from.1, to.1, seconds), MAX_SPIN));
            }
        }
        let mut pushing = false;
        // A powered body's muscles carry its weight (gravity compensation): its drives pull it back from the
        // blow, never hold it up, so soft drives don't sag it off the pose.
        let fall = if self.powered.is_some() { 0.0 } else { -GRAVITY * step };
        for substep in 0..substeps {
            let along = (substep + 1) as f32 / substeps as f32;
            for (index, body) in self.bodies.iter_mut().enumerate() {
                body.before_position = body.position;
                body.before_rotation = body.rotation;
                if index == 0 && self.powered.is_some() {
                    // Held on the target's root, along the frame's line from where it was.
                    let (from, to) = (self.targets_from[0], self.targets[0]);
                    body.position = from.0 + (to.0 - from.0) * along;
                    body.rotation = quat_nlerp(from.1, to.1, along);
                    continue;
                }
                body.velocity = held(body.velocity + Vec3::new(0.0, fall, 0.0), MAX_SPEED);
                body.position += body.velocity * step;
                body.rotation = turned(body.rotation, body.spin * step);
            }
            self.contacts.clear();
            self.find_contacts(ground, REACH, &mut work);
            self.lambdas.fill(0.0);
            for _ in 0..quality.iterations {
                if let Some(drives) = self.powered {
                    for index in 0..self.joints.len() {
                        self.solve_drive(index, &drives, step, along);
                    }
                    work.joint_solves += self.joints.len() as u32;
                }
                for index in 0..self.joints.len() {
                    self.solve_joint(index);
                }
                work.joint_solves += 2 * self.joints.len() as u32;
                for index in 0..self.contacts.len() {
                    self.solve_contact(index, ground);
                }
                work.contact_solves += self.contacts.len() as u32;
            }
            // And the contacts once more, so that a sub-step never ends with a body pulled into the
            // ground by a joint, or one box corner pushed in by the push out of another.
            for index in 0..self.contacts.len() {
                self.solve_contact(index, ground);
            }
            // A point a joint pulled into the ground from out of reach (a light foot swung down by its
            // leg, heel first) was no contact: caught here and pushed out.
            let caught = self.contacts.len();
            self.find_contacts(ground, 0.0, &mut work);
            for index in caught..self.contacts.len() {
                self.solve_contact(index, ground);
            }
            work.contact_solves += self.contacts.len() as u32;
            for body in &mut self.bodies {
                body.velocity = held((body.position - body.before_position) / step, MAX_SPEED);
                body.spin = held(spin(body.before_rotation, body.rotation, step), MAX_SPIN);
            }
            // Only a free approach has velocities independent of recent
            // projection. Keep the established settling response once supported.
            self.solve_velocities(step, settling, !self.rest.touching && !pushing);
            pushing |= self.contacts.iter().any(|contact| contact.pushed > 0.0);
        }
        if self.powered.is_some() {
            self.rest.touching = pushing;
            // A powered ragdoll follows its target, frame by frame, and never settles or sleeps.
            self.targets_from.copy_from_slice(&self.targets);
            return work;
        }
        work.slept = self.rest.frame(
            seconds,
            pushing,
            self.bodies.iter().map(|body| RagdollMotion {
                position: body.position,
                rotation: body.rotation,
                velocity: body.velocity,
                spin: body.spin,
            }),
        );
        work
    }

    /// The frame's sub-steps: the tier's, or as many more as keep every body's fastest probe's travel
    /// over the frame's last sub-step within its contact reach, up to [`MAX_RAGDOLL_SUBSTEPS`]. The
    /// fastest probe moves at the body's speed, its spin times its farthest probe from its middle and
    /// gravity's gain over the frame, `(|v| + |ω|·reach + g·T)·T / n`; its contact reach is how near a
    /// shape it is found as a contact, a capsule's radius and [`REACH`], a box's corners `REACH` alone.
    /// Within it, a probe out of the ground as a sub-step begins ends its move no deeper into anything
    /// than a contact found a sub-step before already held it from; at the cap a faster body's probes
    /// go further (in a 1/15 s frame at the solver's top speed, a box's corner about 10.5 cm a sub-step,
    /// and with its top spin the chest's corners, 23 cm out, about 16 cm). It reads the velocities the
    /// frame starts with, not those a joint gives a limb within it. A body resting or slow keeps the
    /// tier's count; a hard throw, a fast spin or a hitch's long frame takes more.
    fn substeps_for(&self, seconds: f32, tier: u32) -> u32 {
        let needed = self.bodies.iter().fold(0.0, |most, body| {
            // Its probes' farthest from its middle (a capsule's ends, a box's corners), and their radius.
            let (reach, radius) = match body.shape {
                BodyShape::Capsule { half_height, radius } => (half_height, radius),
                BodyShape::Box { half_extents } => (half_extents.length(), 0.0),
            };
            let fastest = body.velocity.length() + body.spin.length() * reach + GRAVITY * seconds;
            max(most, fastest * seconds / (radius + REACH))
        });
        // A NaN body is skipped (`max` keeps the most so far), so a ragdoll all NaN keeps the tier's.
        (needed.ceil() as u32).clamp(tier, MAX_RAGDOLL_SUBSTEPS)
    }

    /// The shapes each body might meet this frame: those near the box its motion over the frame sweeps.
    fn find_pairs(&mut self, ground: &RagdollGround, seconds: f32, work: &mut RagdollWork) {
        self.pairs.clear();
        for (index, body) in self.bodies.iter().enumerate() {
            let (low, high) = body.shape.swept_box(body.position, body.velocity, seconds);
            for shape in 0..ground.shapes().len() {
                if ground.may_touch(shape, low + self.rig.origin(), high + self.rig.origin()) {
                    if self.pairs.len() < self.pair_limit {
                        self.pairs.push((index as u8, shape as u16));
                    } else {
                        work.pairs_dropped += 1;
                    }
                }
            }
        }
        work.pairs = self.pairs.len() as u32;
    }

    /// Adds the sub-step's contacts, among the frame's pairs: every probe point of a body inside a shape
    /// or within `margin` of it, and not listed already.
    fn find_contacts(&mut self, ground: &RagdollGround, margin: f32, work: &mut RagdollWork) {
        let from = self.contacts.len();
        for &(index, shape_index) in &self.pairs {
            let body = &self.bodies[usize::from(index)];
            let shape = ground.shapes()[usize::from(shape_index)].relative_to(self.rig.origin());
            let mut probe = |point: Vec3, radius: f32| {
                let at = body.point(point);
                let came_from = body.point_before(point);
                let (distance, normal) = shape.distance(at, came_from, body.before_position, radius + REACH);
                let listed = |contacts: &[Contact]| {
                    contacts.iter().any(|c| c.body == index && c.shape == shape_index && c.point == point)
                };
                if distance < radius + margin && !listed(&self.contacts[..from]) {
                    if self.contacts.len() < MAX_CONTACTS {
                        let arm = at - normal * radius - body.position;
                        let closing = (body.velocity + body.spin.cross(arm)).dot(normal);
                        // An outward velocity is independent of projection only if
                        // the free step already ended inside the shape. A nearby
                        // point pushed in later by a joint is a new contact.
                        let embedded = margin > 0.0 && distance < radius;
                        self.contacts.push(Contact {
                            body: index,
                            shape: shape_index,
                            point,
                            radius,
                            came_from,
                            normal,
                            pushed: 0.0,
                            closing: if embedded { closing } else { closing.min(0.0) },
                        });
                    } else {
                        work.contacts_dropped += 1;
                    }
                }
            };
            match body.shape {
                BodyShape::Capsule { half_height, radius } => {
                    let (top, bottom) = (Vec3::Y * half_height, Vec3::Y * -half_height);
                    probe(top, radius);
                    if half_height == 0.0 {
                        continue; // Both ends and the shaft are the same contact.
                    }
                    probe(bottom, radius);
                    if !matches!(shape, RagdollShape::Plane { .. }) {
                        // The point of the segment nearest the shape, by projecting back and forth.
                        let (a, b) = (body.point(top), body.point(bottom));
                        let mut nearest = body.position;
                        for _ in 0..3 {
                            let (distance, normal) =
                                shape.distance(nearest, nearest, body.before_position, radius + REACH);
                            if !distance.is_finite() {
                                break;
                            }
                            nearest = on_segment(a, b, nearest - normal * distance);
                        }
                        let along = quat_rotate(quat_conjugate(body.rotation), nearest - body.position).y;
                        if (half_height - along.abs()) > 0.25 * radius {
                            probe(Vec3::Y * along, radius);
                        }
                    }
                }
                BodyShape::Box { half_extents: half } => {
                    for corner in 0..8 {
                        let sign = |bit: u32| if corner & bit == 0 { -1.0 } else { 1.0 };
                        probe(Vec3::new(half.x * sign(1), half.y * sign(2), half.z * sign(4)), 0.0);
                    }
                }
            }
        }
        let found = self.contacts.len();
        work.contacts += (found - from) as u32;
        work.most_contacts = work.most_contacts.max(found as u32);
    }

    /// Holds joint `index`'s child inside its limits, then its anchors together: a limit only turns the
    /// bodies, so the anchors are held last, as the joint ends every pass.
    fn solve_joint(&mut self, index: usize) {
        let joint = self.joints[index];
        let (parent, child) = self.pair(joint.parent, joint.child);
        // The limits.
        let axis_parent = quat_rotate(parent.rotation, joint.axis_in_parent);
        let axis_child = quat_rotate(child.rotation, joint.axis_in_child);
        match joint.limit {
            JointLimit::Hinge { min: least, max: most } => {
                let cross = axis_parent.cross(axis_child);
                let turn = if axis_parent.dot(axis_child) < 0.0 {
                    // A folded hinge still needs its axes aligned. Exactly opposite,
                    // the parent's perpendicular reference fixes the turn direction.
                    unit(cross).unwrap_or_else(|| quat_rotate(parent.rotation, joint.reference_in_parent))
                } else {
                    cross
                };
                turn_together(parent, child, turn);
                let axis = quat_rotate(parent.rotation, joint.axis_in_parent);
                let reference_parent = quat_rotate(parent.rotation, joint.reference_in_parent);
                let reference_child = quat_rotate(child.rotation, joint.reference_in_child);
                hold_angle(parent, child, axis, reference_parent, reference_child, least, most);
            }
            JointLimit::ConeTwist { swing, twist_min, twist_max } => {
                let swung = angle_between(axis_parent, axis_child);
                if swung > swing {
                    let n = unit(axis_parent.cross(axis_child))
                        .unwrap_or_else(|| quat_rotate(parent.rotation, joint.reference_in_parent));
                    let edge = rotate_about(axis_parent, n, swing);
                    let turn = if swung - swing > FRAC_PI_2 { n } else { edge.cross(axis_child) };
                    turn_together(parent, child, turn);
                }
                let axis_parent = quat_rotate(parent.rotation, joint.axis_in_parent);
                let axis_child = quat_rotate(child.rotation, joint.axis_in_child);
                if let Some(n) = unit(axis_parent + axis_child) {
                    let across = |v: Vec3| unit(v - n * n.dot(v));
                    if let (Some(reference_parent), Some(reference_child)) = (
                        across(quat_rotate(parent.rotation, joint.reference_in_parent)),
                        across(quat_rotate(child.rotation, joint.reference_in_child)),
                    ) {
                        hold_angle(parent, child, n, reference_parent, reference_child, twist_min, twist_max);
                    }
                }
            }
        }
        // The anchors together.
        let (from, to) = (parent.point(joint.anchor_in_parent), child.point(joint.anchor_in_child));
        let gap = to - from;
        if let Some(n) = unit(gap) {
            let (parent_arm, child_arm) = (from - parent.position, to - child.position);
            let give = parent.give(parent_arm, n) + child.give(child_arm, n);
            if give > 0.0 {
                let impulse = n * (gap.length() / give);
                parent.push(parent_arm, impulse);
                child.push(child_arm, -impulse);
            }
        }
    }

    /// Pulls joint `index`'s child body toward its target's turn `along` the sub-steps of the frame, by its
    /// group's drive (see the module docs): an angular XPBD constraint on the body alone, as stiff as the
    /// drive's angular frequency squared times what the body carries about its joint's anchor.
    fn solve_drive(&mut self, index: usize, drives: &[RagdollDrive; 3], step: f32, along: f32) {
        let joint = self.joints[index];
        let drive = drives[self.rig.groups()[joint.child].index()];
        let wanted = quat_nlerp(self.targets_from[joint.child].1, self.targets[joint.child].1, along);
        let lambda = self.lambdas[index];
        let child = &mut self.bodies[joint.child];
        // The turn from where the child is to where the target has it.
        let error = spin(child.rotation, wanted, 1.0);
        let angle = error.length();
        if angle < 1e-7 {
            return;
        }
        let n = error / angle;
        let give = child.turn_give(n);
        let omega = std::f32::consts::TAU * drive.frequency;
        if give <= 0.0 || omega <= 0.0 {
            return;
        }
        let compliance = 1.0 / (self.drive_inertia[index] * omega * omega * step * step);
        let delta = (angle - compliance * lambda) / (give + compliance);
        self.lambdas[index] = lambda + delta;
        child.twist(n * delta);
    }

    /// Pushes contact `index`'s probe out of its shape, with static friction against sliding.
    fn solve_contact(&mut self, index: usize, ground: &RagdollGround) {
        let contact = self.contacts[index];
        let shape = ground.shapes()[usize::from(contact.shape)].relative_to(self.rig.origin());
        let body = &mut self.bodies[usize::from(contact.body)];
        let at = body.point(contact.point);
        let side = body.before_position;
        let (distance, normal) = shape.distance(at, contact.came_from, side, contact.radius + REACH);
        let depth = contact.radius - distance;
        if depth <= 0.0 {
            return;
        }
        let arm = at - normal * contact.radius - body.position;
        let give = body.give(arm, normal);
        if give <= 0.0 {
            return;
        }
        let pushed = depth / give;
        body.push(arm, normal * pushed);
        // Static friction: the point's slide over the sub-step undone, while the push could hold it.
        let surface = body.point(contact.point) - normal * contact.radius;
        let surface_before = body.point_before(contact.point) - normal * contact.radius;
        let slid = surface - surface_before;
        let slid = slid - normal * normal.dot(slid);
        let total = self.contacts[index].pushed + pushed;
        if let Some(along) = unit(slid) {
            let arm = surface - body.position;
            let give = body.give(arm, along);
            let held = slid.length() / give;
            if give > 0.0 && held < STATIC_FRICTION * total {
                body.push(arm, -along * held);
            }
        }
        let contact = &mut self.contacts[index];
        contact.normal = normal;
        contact.pushed = total;
    }

    /// A sub-step's velocities: the contacts' dynamic friction and bounce, the joints' damping and each
    /// body's own, with `settling` a second more once it has lain a while.
    fn solve_velocities(&mut self, step: f32, settling: f32, free: bool) {
        // A bit a body (`MAX_RAGDOLL_BODIES` fits): those touching the ground this sub-step.
        let mut touching = 0_u32;
        for contact in &self.contacts {
            if contact.pushed <= 0.0 {
                continue;
            }
            touching |= 1 << contact.body;
            let body = &mut self.bodies[usize::from(contact.body)];
            let n = contact.normal;
            let arm = body.point(contact.point) - n * contact.radius - body.position;
            let velocity = body.velocity + body.spin.cross(arm);
            let along = velocity.dot(n);
            let sliding = velocity - n * along;
            let mut change = Vec3::ZERO;
            if let Some(direction) = unit(sliding) {
                // Coulomb's: the slide slowed by at most the friction times the speed the push put
                // along the normal, which is the push (an impulse) through the point's give.
                let along_normal = contact.pushed * body.give(arm, n) / step;
                change -= direction * min(DYNAMIC_FRICTION * along_normal, sliding.length());
            }
            let separating = free && contact.closing > 0.0;
            if !separating {
                let bounce = if -contact.closing > 2.0 * GRAVITY * step { RESTITUTION } else { 0.0 };
                change += n * (max(-bounce * contact.closing, 0.0) - along);
            }
            if let Some(direction) = unit(change) {
                let give = body.give(arm, direction);
                if give > 0.0 {
                    body.kick(arm, change / give);
                }
            }
            if separating {
                // Friction at an offset can change normal speed. Restore the
                // free outward speed at the contact after removing that slide.
                let after = (body.velocity + body.spin.cross(arm)).dot(n);
                let give = body.give(arm, n);
                if give > 0.0 {
                    body.kick(arm, n * ((contact.closing - after) / give));
                }
            }
        }
        let share = min(JOINT_DAMPING * step, 1.0);
        for joint in &self.joints {
            let (parent, child) = pair_of(&mut self.bodies, joint.parent, joint.child);
            let apart = (child.spin - parent.spin) * share;
            if let Some(n) = unit(apart) {
                let give = parent.turn_give(n) + child.turn_give(n);
                if give > 0.0 {
                    let impulse = apart / give;
                    parent.spin += parent.through_inertia(impulse);
                    child.spin -= child.through_inertia(impulse);
                }
            }
        }
        if let Some(drives) = self.powered {
            // The drives' damping: each driven body's speed and spin, less its target's, taken away by its
            // share, the exact decay of 2ζω over the sub-step, so a second damps the same however many
            // sub-steps cut it (an explicit 2ζωh damped a phone's 30 Hz frame twice as hard as 60 Hz's).
            for joint in &self.joints {
                let drive = drives[self.rig.groups()[joint.child].index()];
                let share = drive.damping_share(step);
                let (velocity, spin_of) = self.target_motion[joint.child];
                let child = &mut self.bodies[joint.child];
                child.velocity -= (child.velocity - velocity) * share;
                child.spin -= (child.spin - spin_of) * share;
            }
        }
        let damped = |rate: f32| 1.0 / (1.0 + (rate + settling) * step);
        let (linear, angular, rolling) =
            (damped(LINEAR_DAMPING), damped(ANGULAR_DAMPING), damped(ROLLING_DAMPING));
        for (index, body) in self.bodies.iter_mut().enumerate() {
            body.velocity *= linear;
            body.spin *= if touching & (1 << index) != 0 { rolling } else { angular };
        }
    }

    /// Two bodies at once, by index: a joint's parent and child.
    fn pair(&mut self, parent: usize, child: usize) -> (&mut Body, &mut Body) {
        pair_of(&mut self.bodies, parent, child)
    }

    /// Turns `locals`, a pose of the character it was made for, as its bodies lie: each bone a body
    /// drives turns as the body does, the root's moves with it too, and every other joint keeps the pose it
    /// started from. Before a start it writes that pose. Allocates nothing.
    pub fn write_pose(&mut self, locals: &mut [Transform]) {
        let bodies = &self.bodies;
        let body = |index: usize| (bodies[index].position, bodies[index].rotation);
        self.rig.write_pose(self.started.then_some(body), locals);
    }

    /// Places the character it poses at `world_from_model` from now on, as it is drawn: [`Self::write_pose`]
    /// writes the bones against it, so the pose stays where the bodies lie however the character moves.
    pub fn place_at(&mut self, world_from_model: &Mat4) {
        self.rig.place_at(world_from_model);
    }

    /// Whether it has stopped: it steps nothing until it starts again.
    #[must_use]
    pub fn is_asleep(&self) -> bool {
        self.rest.is_asleep()
    }

    /// Whether it has started since it was made.
    #[must_use]
    pub fn is_started(&self) -> bool {
        self.started
    }

    /// How many joints the skeleton it was made for has: the pose it reads and writes.
    #[must_use]
    pub fn joint_count(&self) -> usize {
        self.rig.joint_count()
    }

    /// Its bodies' middles and turns, in the world's space, in the profile's order.
    pub fn bodies(&self) -> impl ExactSizeIterator<Item = (Vec3, Quat)> + '_ {
        self.bodies.iter().map(|body| (self.rig.origin() + body.position, body.rotation))
    }

    /// The box round its bodies, in the world's space: what a stage gathers ground under.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, Vec3) {
        let (low, high) = self.bounds_by(|body| body.shape.reach());
        (low + self.rig.origin(), high + self.rig.origin())
    }

    /// The box every shape its next frame of `seconds` might meet lies in: each body's box from where
    /// it is to where its speed and gravity would carry it over the frame (at most
    /// [`MAX_FRAME_SECONDS`]), widened by its size and the contacts' reach, as the step itself looks for
    /// shapes. Ground gathered over this box is all the frame can reach.
    #[must_use]
    pub fn swept_bounds(&self, seconds: f32) -> (Vec3, Vec3) {
        let (low, high) = self.bodies.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(low, high), body| {
                let (a, b) = body.shape.swept_box(body.position, body.velocity, seconds);
                (low.min(a), high.max(b))
            },
        );
        (low + self.rig.origin(), high + self.rig.origin())
    }

    /// How long it has gone without a contact pushing, in seconds of the owner's clock: in the air, or
    /// falling past everything.
    #[must_use]
    pub fn seconds_aloft(&self) -> f32 {
        self.rest.seconds_aloft()
    }

    fn bounds_by(&self, reach: impl Fn(&Body) -> f32) -> (Vec3, Vec3) {
        self.bodies.iter().fold(
            (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY)),
            |(low, high), body| {
                let reach = Vec3::splat(reach(body));
                let (a, b) = (body.position - reach, body.position + reach);
                (
                    Vec3::new(min(low.x, a.x), min(low.y, a.y), min(low.z, a.z)),
                    Vec3::new(max(high.x, b.x), max(high.y, b.y), max(high.z, b.z)),
                )
            },
        )
    }

    /// How far its bodies lie outside `shape` at the least ([`RagdollShape::clearance`]). For tests and soaks.
    #[must_use]
    pub fn clearance(&self, shape: &RagdollShape) -> f32 {
        let shape = shape.relative_to(self.rig.origin());
        self.bodies.iter().fold(f32::INFINITY, |least, body| {
            min(least, shape.clearance(body.shape, body.position, body.rotation))
        })
    }
}

/// Two distinct bodies of `bodies` at once.
fn pair_of(bodies: &mut [Body], parent: usize, child: usize) -> (&mut Body, &mut Body) {
    debug_assert_ne!(parent, child);
    if parent < child {
        let (low, high) = bodies.split_at_mut(child);
        (&mut low[parent], &mut high[0])
    } else {
        let (low, high) = bodies.split_at_mut(parent);
        (&mut high[0], &mut low[child])
    }
}

/// Turns `parent` and `child` toward each other by the rotation vector `turn`: `parent` by its share of
/// it, `child` by its share back, each by how easily it turns.
fn turn_together(parent: &mut Body, child: &mut Body, turn: Vec3) {
    let angle = turn.length();
    if angle < 1e-7 {
        return;
    }
    let n = turn / angle;
    let give = parent.turn_give(n) + child.turn_give(n);
    if give <= 0.0 {
        return;
    }
    let impulse = n * (angle / give);
    parent.twist(impulse);
    child.twist(-impulse);
}

/// Holds the angle about `axis` from `from` (the parent's) to `to` (the child's) between `least` and
/// `most`, turning the two bodies toward each other by what is over.
fn hold_angle(parent: &mut Body, child: &mut Body, axis: Vec3, from: Vec3, to: Vec3, least: f32, most: f32) {
    let angle = angle_about(from, to, axis);
    if angle >= least && angle <= most {
        return;
    }
    // Crossing ±π mustn't switch to the far end of an asymmetric limit. Keep
    // the small-angle sine correction, capped at its peak past a quarter turn.
    let low = wrap_angle(angle - least);
    let high = wrap_angle(angle - most);
    let (limit, error) = if low.abs() <= high.abs() { (least, low) } else { (most, high) };
    let turn = if error.abs() > FRAC_PI_2 {
        axis * error.signum()
    } else {
        rotate_about(from, axis, limit).cross(to)
    };
    turn_together(parent, child, turn);
}

#[cfg(test)]
mod tests;
