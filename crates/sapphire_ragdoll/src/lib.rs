//! Ragdolls (spec §5.13): a character's bodies fall, or are driven back to a pose, in the physics crate's solver
//! (ADR 0005). Presentation only: nothing here reaches a hit volume, the simulation or a checksum.
//!
//! [`Ragdoll`] is one character's, made once from a [`RagdollProfile`] and the character's [`Body`] (which allocates);
//! after that nothing allocates, new ground included. [`Ragdoll::start`] takes it from a pose and the pose before it, so it falls at the
//! pose's own velocity; [`Ragdoll::update`] steps it over a frame of the owner's clock against a [`RagdollGround`],
//! and [`Ragdoll::write_pose`] turns the pose's bones as its bodies lie, until whoever owns the character hands the
//! pose back to its clips. What it's made of comes from the cook ([`RagdollProfile`]).
//!
//! [`DeathFall`] and [`RagdollReactions`] are the documents a fight tunes falls and powered reactions by (M6 A11, A12),
//! and [`Ragdoll::is_back`] judges when a reaction is back on its pose.
//!
//! # How it steps
//!
//! Each ragdoll is a [`Figure`] in a world of its own, since each character has its own clock and is stepped by its
//! own job. A frame is cut into steps of a 120th of a second, or into [`MAX_STEPS`] if that's fewer, so that a long
//! frame's cost is bounded. Before each step every body's speed and spin are damped, and driven if it's powered. The
//! step then solves contacts, joints and their limits together, and sweeps each body along its way, so nothing thin is
//! passed by a fast limb.
//!
//! Limbs meet the ground and each other, but not a body they're jointed to, nor one they overlap in the pose the
//! character was made in. A clip can have a hand in a thigh or a foot in a shin as a fall begins. Such two don't meet
//! until they've come clear, and are moved apart slowly meanwhile. Limbs that begin in the ground or a wall are pushed out
//! of it at once.
//!
//! # Limits
//!
//! Its joints go as far as its character's body says, in the one file that clips are read against too.
//!
//! Clips go past a body's limits, and a limit that pulled against a pose would shake or throw the limb. So wherever a
//! ragdoll is told how to stand, that call opens its limits as far, and nothing else does:
//!
//! - **a start,** to the pose it's given. A fall keeps to that until the next start;
//! - **[`Ragdoll::drive_toward`],** to the target and to the one before it, which the frame's steps pull between. As the
//!   target comes back within the body's limits, so do they;
//! - **[`Ragdoll::let_loose`],** to how its bodies stand.
//!
//! An open limit still holds what a blow or a wall does to the limb: it reaches the pose and goes no further. The solver
//! makes a joint anew only when its limit has moved.
//!
//! While nobody holds it, a joint that its body gives a rest sinks there on the body's spring: a slack foot's toes hang
//! down. A powered one's muscles hold it, so it feels none.
//!
//! # Time and sleep
//!
//! The clock is the owner's: a frame of 0 seconds (a frozen clock, hitstop) steps nothing and the pose holds to the
//! bit. A frame longer than [`MAX_FRAME_SECONDS`] is stepped as that long. `RagdollRest` says when it settles and
//! when it sleeps, by the rules in its module's docs. A sleeping one steps nothing.
//!
//! # Drives
//!
//! While powered, every body but the root is pulled toward its target's turn in the world's space, on the body alone
//! and not on its parent too as a joint's torque would: a pull that turned the parent back set the chain swinging,
//! and nothing in a reaction needs the momentum kept. The root is held on the target's root. There is no gravity: its
//! muscles carry its weight. Contacts still hold, and it never settles or sleeps.
//!
//! # The same bits
//!
//! The same calls give the same bits on one architecture, in the same ragdoll after any other fall or in a new one.
//! The one drop that is pinned comes to rest the same on arm64 and x86-64 too. Not every fall has to, since only
//! presentation sees it.

use std::sync::Arc;

mod fall;
mod ground;
mod maths;
mod reactions;
mod rig;

use sapphire_body::{Body, Frame, JointLimit, SegmentBinding, SegmentId};
use sapphire_body_pose::{CharacterPose, Transform};
use sapphire_math::det::{
    held, max, min, quat_angle_between, quat_conjugate, quat_mul, quat_nlerp, quat_normalize, quat_rotate,
    spin,
};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::Shape;
pub use sapphire_physics::dynamics::FigureError;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureStep, GroundPiece, Joint, JointLimit as Limit, Led, MAX_GROUND_PIECES,
    MAX_PARTS, MOST_SLACK, Part, PartSet, PartState, Pull, REACH, damp_joint, ease, pull,
};
pub use sapphire_pose_formats::ragdoll::{BodyShape, RagdollError, RagdollProfile};
use sapphire_pose_formats::ragdoll::{MAX_BODIES, RagdollJoint, is_unit};

pub use fall::{DeathFall, DeathFallError, RagdollThrow};
pub use ground::{MAX_GROUND_SHAPES, RagdollGround, RagdollShape};
use maths::turned;
pub use reactions::{RagdollDrive, RagdollReactions, RagdollReactionsError, ReactionTiming};
use rig::{
    ANGULAR_DAMPING, DYNAMIC_FRICTION, GRAVITY, JOINT_DAMPING, LINEAR_DAMPING, MAX_SPEED, MAX_SPIN,
    MIN_FRAME_SECONDS, REST_SECONDS, RESTITUTION, ROLLING_DAMPING, RagdollMotion, RagdollRest, RagdollRig,
    swept_box,
};
pub use rig::{BodyGroup, MAX_FRAME_SECONDS};

const _: () = assert!(MAX_BODIES <= MAX_PARTS && MAX_GROUND_SHAPES <= MAX_GROUND_PIECES);

/// How far a limb may stay inside the ground or another limb, in metres: what keeps a resting one from flickering.
const OVERLAP: f32 = 0.005;
/// How fast limbs that a fall begins in each other are let apart, in m/s. They meet once they're clear.
const PARTING: f32 = 0.5;

/// How far from where it started a body may be held, in metres: the solver's own limit.
const FARTHEST: f32 = 10_000.0;
/// The solver's limit for ground: how far off it may be and how large, in metres.
const LARGEST: f32 = 100_000.0;

/// The most steps of a frame, however long.
pub const MAX_STEPS: u32 = 6;

/// The least of a body's moments of inertia, as a share of its greatest. The ground pushes on a forearm, and that twists
/// the upper arm about its own length, where it has next to no inertia: the solver holds a joint between two such bodies
/// badly. The profile's own share is less.
const LEAST_INERTIA: f32 = 0.7;

/// How far a body's rest may lie from its character's, in metres and in radians: more than any rounding, and less than two
/// skeletons differ by.
const SAME_PLACE: f32 = 1e-3;
const SAME_TURN: f32 = 1e-2;

/// A tick of the simulation, in seconds: what a reaction's times are in.
const TICK: f32 = 1.0 / 60.0;

/// The least an elbow may stray, in radians: some, for the solver.
const LEAST_SLACK: f32 = 1e-3;

/// How closely each step is solved: a tier's. The passes over what's still apart are what hold the joints to their
/// limits, more than those over the velocities.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RagdollQuality {
    /// How many times a step goes over the velocities (2 to 32), and then over what's still apart.
    pub velocity_passes: u32,
    pub position_passes: u32,
}

impl RagdollQuality {
    pub const DESKTOP_HIGH: Self = Self { velocity_passes: 10, position_passes: 3 };
    pub const DESKTOP_LOW: Self = Self { velocity_passes: 8, position_passes: 2 };
    pub const MOBILE_HIGH: Self = Self { velocity_passes: 6, position_passes: 2 };
    pub const MOBILE_LOW: Self = Self::MOBILE_HIGH;
    /// Every tier's for a frame longer than a 30th of a second, which has more steps to pay for, and longer ones.
    const LONG_FRAME: Self = Self { velocity_passes: 8, position_passes: 2 };
}

/// What a ragdoll did in a frame ([`Ragdoll::update`]), for the counters (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RagdollWork {
    /// Whether it stepped at all: awake, and with time passing.
    pub stepped: bool,
    pub steps: u32,
    /// Its bodies.
    pub bodies: u32,
    /// Pairs of surfaces that met, its own limbs' among them, all steps together, and the most in one step.
    pub contacts: u32,
    pub most_contacts: u32,
    /// Its joints, once for every pass over the velocities and every one over what's still apart.
    pub joint_solves: u32,
    /// Steps in which more met than there was room for.
    pub overflowed: u32,
    /// Shapes its ground refused since it was gathered ([`RagdollGround::dropped`]).
    pub shapes_dropped: u32,
    /// Whether it fell asleep this frame.
    pub slept: bool,
    /// Joints whose limits had moved since the update before, a start's aside, and that the solver made anew.
    pub joints_moved: u32,
    /// Pairs of its limbs that began in each other and weren't clear yet in the frame's last step, so they didn't meet.
    pub waiting: u32,
}

/// Why a ragdoll can't be made.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
#[non_exhaustive]
pub enum RagdollMakeError {
    #[error(transparent)]
    Profile(#[from] RagdollError),
    /// A body too small or too light for the solver, or a processor it can't run on.
    #[error(transparent)]
    Figure(#[from] FigureError),
    /// A body whose segments don't rest where the character's skeleton does, or that has no segment for one of the
    /// ragdoll's.
    #[error("its body is on another skeleton")]
    OtherSkeleton,
}

/// One character's ragdoll: see the [module docs](self).
#[derive(Debug)]
pub struct Ragdoll {
    rig: RagdollRig,
    rest: RagdollRest,
    figure: Figure,
    limbs: Limbs,
    /// The bodies the last step left on the ground, a bit each.
    touching: PartSet,
    /// What the figure was last handed as its ground, and whether that still holds: it's kept about the rig's origin.
    ground: Vec<RagdollShape>,
    ground_holds: bool,
    started: bool,
    /// While powered, the drives by group.
    powered: Option<[RagdollDrive; 3]>,
    /// Each body's target relative to the origin, as the last [`Self::drive_toward`] set it, and as the frame before
    /// consumed it.
    targets: Vec<(Vec3, Quat)>,
    targets_from: Vec<(Vec3, Quat)>,
    /// How fast each body's target moves and turns, over the last frame that time passed on.
    targets_move: Vec<(Vec3, Vec3)>,
    /// What each joint's child turns about the joint's anchor: every body below it, kilogram square metres.
    carried: Vec<f32>,
    /// [`RagdollWork::joints_moved`], until the next update says it.
    joints_moved: u32,
}

impl Ragdoll {
    /// A ragdoll of `profile` for characters posed as `pose` is, not yet started, which weighs what `body` does and whose
    /// joints are held to its limits, theirs: see the [module docs](self). Allocates; nothing after it does.
    pub fn new(
        profile: &RagdollProfile,
        body: Arc<Body>,
        pose: &CharacterPose,
    ) -> Result<Self, RagdollMakeError> {
        let mut rig = RagdollRig::new(profile, &body, pose)?;
        let limbs = Limbs::new(&mut rig, body, pose.rest())?;
        let count = limbs.states.len();
        Ok(Self {
            rig,
            rest: RagdollRest::new(count),
            figure: Figure::new(&limbs.desc(&limbs.placed()), &limbs.states)?,
            touching: PartSet::default(),
            ground: Vec::with_capacity(MAX_GROUND_SHAPES),
            ground_holds: false,
            started: false,
            powered: None,
            targets: vec![(Vec3::ZERO, Quat::IDENTITY); count],
            targets_from: vec![(Vec3::ZERO, Quat::IDENTITY); count],
            targets_move: vec![(Vec3::ZERO, Vec3::ZERO); count],
            carried: vec![0.0; limbs.joints.len()],
            joints_moved: 0,
            limbs,
        })
    }

    /// The body that holds its joints.
    #[must_use]
    pub fn body(&self) -> &Body {
        &self.limbs.held.body
    }

    /// Starts it from a pose, `now`, the locals of a pose of the character it was made for, placed in the
    /// world by `world_from_model`, moving as it moved from `before` over the `seconds` between them (0
    /// for a ragdoll that starts still). Wakes it. Allocates nothing.
    ///
    /// One placed so small or so large that the solver refuses its bodies isn't started: its pose stays `now`.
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
        self.limbs.start(&mut self.rig, (now, before, seconds), world_from_model, before_world_from_model);
        self.started = self.figure.start(&self.limbs.desc(&self.limbs.placed()), &self.limbs.states).is_ok();
        self.ground_holds = false;
        self.touching = PartSet::default();
        self.powered = None;
        self.joints_moved = 0;
        self.rest.wake(self.limbs.places());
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
        self.targets.iter_mut().zip(self.limbs.places()).for_each(|(target, place)| *target = place);
        self.targets_from.copy_from_slice(&self.targets);
        self.targets_move.fill((Vec3::ZERO, Vec3::ZERO));
        let targets = &self.targets;
        self.rig.carried(|index| targets[index], &mut self.carried);
    }

    /// Whether it is powered: started by [`Self::start_powered`] and not let loose since.
    #[must_use]
    pub fn is_powered(&self) -> bool {
        self.started && self.powered.is_some()
    }

    /// The pose a powered ragdoll's drives pull toward from its next frame: `target`, the locals of a pose
    /// of the character it was made for, placed at `world_from_model`. Its limits open as far ([module docs](self)). The
    /// joints no body drives take the target's turns as they are, so a hand or a toe plays what the target does. A body
    /// whose target isn't a place it can be held at (not finite, or kilometres off) keeps the one it had. Nothing if it
    /// isn't powered. Allocates nothing.
    pub fn drive_toward(&mut self, target: &[Transform], world_from_model: &Mat4) {
        if !self.is_powered() {
            return;
        }
        let mut taken = 0_u32;
        self.rig.aim(target, world_from_model, |index, place| {
            if place.0.abs().max_element() <= FARTHEST && is_unit(place.1, 5e-4) {
                self.targets[index] = place;
                taken |= 1 << index;
            }
        });
        self.limbs.carry(target, &self.targets, Some(taken));
        // The drives' own targets, so that no limit is ever between a limb and where it's pulled.
        self.limbs.open_to([&self.targets_from, &self.targets]);
        self.hold_joints();
    }

    /// Hands the figure its joints as they now are.
    fn hold_joints(&mut self) {
        match self.figure.set_joints(&self.limbs.placed().joints[..self.limbs.joints.len()]) {
            Ok(moved) => self.joints_moved += moved,
            // A body's limits are within the solver's, and the bodies' places are finite, so nothing reaches this.
            Err(error) => debug_assert!(false, "{error}"),
        }
    }

    /// A blow on a powered ragdoll: every torso body but the root (the spine, the chest, the head) moves at
    /// `velocity` more and turns at `spin` more, about the root, so the upper body reels from it and the
    /// arms follow on their joints. Allocates nothing.
    pub fn strike(&mut self, velocity: Vec3, spin: Vec3) {
        let pivot = self.limbs.states[0].position;
        let bodies = self.limbs.states.iter_mut().zip(self.rig.groups()).skip(1);
        for (body, _) in bodies.filter(|(_, group)| **group == BodyGroup::Torso) {
            body.velocity = held(body.velocity + velocity + spin.cross(body.position - pivot), MAX_SPEED);
            body.spin = held(body.spin + spin, MAX_SPIN);
        }
    }

    /// Lets a powered ragdoll go loose where it is, as it moves (a defeat's fall from a powered reaction):
    /// its drives stop, its root has its mass again, and its limits open as far as its bodies stand. Wakes it. Allocates
    /// nothing.
    pub fn let_loose(&mut self) {
        if self.powered.take().is_none() {
            return;
        }
        if self.started {
            self.limbs.open_as_it_stands();
            self.hold_joints();
        }
        self.rest.wake(self.limbs.places());
    }

    /// How far a powered ragdoll's bodies are from the target the last [`Self::drive_toward`] gave: the
    /// farthest a body's middle lies from its target's, in metres, and the most a body is turned from its
    /// target's, in radians. Nothing before a start.
    #[must_use]
    pub fn off_target(&self) -> (f32, f32) {
        self.off_targets(0.0).fold((0.0, 0.0), |most, off| (max(most.0, off.0), max(most.1, off.1)))
    }

    /// How far each body will be from its own target `ahead` seconds from now, as [`Self::off_target`] has the farthest, if
    /// both go on as they move at the end of the last frame: in the profile's order. By 0 it's how far each is. None before a
    /// start.
    pub fn off_targets(&self, ahead: f32) -> impl Iterator<Item = (f32, f32)> + '_ {
        let targets = if self.started { &self.targets[..] } else { &[] };
        self.limbs.states.iter().zip(targets).zip(&self.targets_move).map(move |((body, target), moving)| {
            let position = body.position + body.velocity * ahead;
            let place = target.0 + moving.0 * ahead;
            let rotation = turned(body.rotation, body.spin * ahead);
            ((position - place).length(), quat_angle_between(rotation, turned(target.1, moving.1 * ahead)))
        })
    }

    /// Whether a powered one is back on the pose it's driven to, for whoever then hands the pose back: near it, as
    /// `reactions` has near, and staying so. Never once it's loose.
    ///
    /// Being near its pose isn't enough: a body struck away from it is near on its way out too, and may pass it. So each of
    /// its bodies has to be near, and as it moves against its target still near a tick on, by when the hand-back has begun
    /// to take off what's left. An arm on its way out doesn't hide behind a leg coming home. No further ahead than a tick,
    /// since the drives slow a body all the while: at 4 Hz one is carried on by what it covers in 0.9 of a tick, and at 6 Hz
    /// in 0.6.
    ///
    /// The speeds are the solver's own at the last frame's end, whatever its length. So ask after a frame that
    /// [stepped](RagdollWork::stepped), and not on one that no time passed on: a blow or a new target since then has moved
    /// nothing yet. Allocates nothing.
    #[must_use]
    pub fn is_back(&self, reactions: &RagdollReactions) -> bool {
        let turned = reactions.near_degrees.to_radians();
        let near = |ahead| self.off_targets(ahead).all(|off| off.0 <= reactions.near && off.1 <= turned);
        self.is_powered() && near(0.0) && near(TICK)
    }

    /// Each body's drive group, in the profile's order.
    #[must_use]
    pub fn groups(&self) -> &[BodyGroup] {
        self.rig.groups()
    }

    /// Adds a blow's `velocity` and `spin` to the whole ragdoll as one rigid thing: each body moves at
    /// `velocity` and as `spin` about their middle of mass carries it, and turns at `spin`. Wakes it, and
    /// lets a powered one loose first ([`Self::let_loose`]): a throw is a fall.
    pub fn throw(&mut self, velocity: Vec3, spin: Vec3) {
        self.let_loose();
        let Limbs { parts, states, .. } = &mut self.limbs;
        let (weighted, mass) =
            parts.iter().zip(&*states).fold((Vec3::ZERO, 0.0), |(weighted, mass), (part, body)| {
                (weighted + body.position * part.mass, mass + part.mass)
            });
        let middle = weighted / mass;
        for body in states {
            body.velocity = held(body.velocity + velocity + spin.cross(body.position - middle), MAX_SPEED);
            body.spin = held(body.spin + spin, MAX_SPIN);
        }
        self.rest.wake(self.limbs.places());
    }

    /// Wakes it if it sleeps and `ground` isn't what it last stepped on in the box from `low` to `high`: what it lies
    /// on may have moved, or something may have come against it. Allocates nothing.
    pub fn wake_on(&mut self, ground: &RagdollGround, (low, high): (Vec3, Vec3)) {
        let near = |shape: &&RagdollShape| shape.may_touch(low, high);
        if self.is_asleep() && self.ground.iter().filter(near).ne(ground.shapes().iter().filter(near)) {
            self.rest.wake(self.limbs.places());
        }
    }

    /// Steps it `seconds` of the owner's clock against `ground`, at `quality`: see the module docs.
    /// Nothing moves before a start, while it sleeps or when no time passes. Allocates nothing.
    pub fn update(&mut self, seconds: f32, ground: &RagdollGround, quality: RagdollQuality) -> RagdollWork {
        let mut work = RagdollWork { bodies: self.limbs.states.len() as u32, ..RagdollWork::default() };
        if !self.started || self.rest.is_asleep() || seconds.is_nan() || seconds < MIN_FRAME_SECONDS {
            return work;
        }
        work.stepped = true;
        work.joints_moved = std::mem::take(&mut self.joints_moved);
        work.shapes_dropped = ground.dropped();
        work.shapes_dropped += self.stand_on(ground);
        let seconds = min(seconds, MAX_FRAME_SECONDS);
        let settling = if self.powered.is_none() { self.rest.settling() } else { 0.0 };
        // Just under, so that a sixtieth's rounding doesn't add one.
        let wanted = max((seconds * 120.0 - 1e-3).ceil(), 1.0) as u32;
        let quality = if wanted > 4 { RagdollQuality::LONG_FRAME } else { quality };
        let steps = wanted.min(MAX_STEPS);
        let step = seconds / steps as f32;
        if self.powered.is_some() {
            for ((from, to), moving) in
                self.targets_from.iter().zip(&self.targets).zip(&mut self.targets_move)
            {
                *moving =
                    (held((to.0 - from.0) / seconds, MAX_SPEED), held(spin(from.1, to.1, seconds), MAX_SPIN));
            }
        }
        let mut pushing = false;
        for count in 1..=steps {
            self.limbs.damp(step, settling, self.touching, self.powered.is_some());
            // A powered one's muscles hold it.
            if self.powered.is_none() {
                self.limbs.ease(step);
            }
            let hold = self.powered.map(|drives| {
                let (position, rotation) = self.drive(&drives, step, count as f32 / steps as f32);
                Led { part: 0, position, rotation }
            });
            for body in &mut self.limbs.states {
                (body.velocity, body.spin) = (held(body.velocity, MAX_SPEED), held(body.spin, MAX_SPIN));
            }
            let request = FigureStep {
                seconds: step,
                gravity: if hold.is_some() { Vec3::ZERO } else { Vec3::NEG_Y * GRAVITY },
                velocity_passes: quality.velocity_passes,
                position_passes: quality.position_passes,
                reach: REACH,
                led: hold.as_slice(),
            };
            let done = match self.figure.step(&request, &mut self.limbs.states, None) {
                Ok(done) => done,
                // Its numbers are all held to what a step takes, so nothing reaches this.
                Err(error) => {
                    debug_assert!(false, "{error}");
                    break;
                }
            };
            work.steps += 1;
            work.contacts += done.contacts;
            work.most_contacts = work.most_contacts.max(done.contacts);
            work.joint_solves += self.limbs.joints.len() as u32 * quality.velocity_passes + done.joint_passes;
            work.overflowed += u32::from(done.overflowed);
            work.waiting = done.waiting;
            self.touching = done.touching;
            pushing |= !done.touching.is_empty();
        }
        if self.powered.is_some() {
            // It follows its target, frame by frame, and never settles or sleeps.
            self.targets_from.copy_from_slice(&self.targets);
            return work;
        }
        let bodies = self.limbs.states.iter().map(|body| RagdollMotion {
            position: body.position,
            rotation: body.rotation,
            velocity: body.velocity,
            spin: body.spin,
        });
        work.slept = self.rest.frame(seconds, pushing, bodies);
        work
    }

    /// Hands `ground` to the figure, if it isn't what it was last handed, and returns how many of its shapes that leaves
    /// out: those too large or too far off for the solver, or all of them, if it refuses what's left.
    fn stand_on(&mut self, ground: &RagdollGround) -> u32 {
        if self.ground_holds && self.ground == ground.shapes() {
            return 0;
        }
        self.ground.clear();
        self.ground.extend_from_slice(ground.shapes());
        let origin = self.rig.origin();
        // A sliver of a triangle can lose its area on the way.
        let near = self.ground.iter().map(|shape| shape.relative_to(origin)).filter(RagdollShape::is_valid);
        let mut left_out = 0;
        let fit = near.filter(|shape| {
            let fits = largest(shape) <= LARGEST;
            left_out += u32::from(!fits);
            fits
        });
        let taken = lay(&mut self.figure, fit.map(piece));
        // Refused ground would be refused again, so it isn't handed over, or counted, at every update.
        self.ground_holds = true;
        if taken { left_out } else { self.ground.len() as u32 }
    }

    /// Pulls every body but the root toward where its target is `along` the frame, by its group's drive, and returns
    /// where the root is held.
    fn drive(&mut self, drives: &[RagdollDrive; 3], step: f32, along: f32) -> (Vec3, Quat) {
        for (joint, &carried) in self.limbs.joints.iter().zip(&self.carried) {
            let child = joint.child;
            let drive = drives[self.rig.groups()[child].index()];
            let (from, to) = (self.targets_from[child], self.targets[child]);
            let (velocity, spin) = self.targets_move[child];
            let target =
                PartState { position: to.0, rotation: quat_nlerp(from.1, to.1, along), velocity, spin };
            let by = Pull {
                frequency: drive.frequency,
                share: drive.damping_share(step),
                carried,
                most: f32::INFINITY,
            };
            pull(&self.limbs.parts[child], &mut self.limbs.states[child], &target, &by, step);
        }
        let (from, to) = (self.targets_from[0], self.targets[0]);
        (from.0 + (to.0 - from.0) * along, quat_nlerp(from.1, to.1, along))
    }

    /// Turns `locals`, a pose of the character it was made for, as its bodies lie: each bone a body
    /// drives turns as the body does, the root's moves with it too, and every other joint keeps the pose it
    /// started from. Before a start it writes that pose. Allocates nothing.
    pub fn write_pose(&mut self, locals: &mut [Transform]) {
        let states = &self.limbs.states;
        let body = |index: usize| (states[index].position, states[index].rotation);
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
        self.limbs.places().map(|(position, rotation)| (self.rig.origin() + position, rotation))
    }

    /// The box round its bodies, in the world's space: what a stage gathers ground under.
    #[must_use]
    pub fn bounds(&self) -> (Vec3, Vec3) {
        self.box_round(|shape, body| {
            let reach = Vec3::splat(shape.reach());
            (body.position - reach, body.position + reach)
        })
    }

    /// The box every shape its next frame of `seconds` might meet lies in: each body's box from where
    /// it is to where its speed and gravity would carry it over the frame (at most
    /// [`MAX_FRAME_SECONDS`]), widened by its size and the contacts' reach. Ground gathered over this box is all the
    /// frame can reach.
    #[must_use]
    pub fn swept_bounds(&self, seconds: f32) -> (Vec3, Vec3) {
        self.box_round(|shape, body| swept_box(*shape, body.position, body.velocity, seconds))
    }

    fn box_round(&self, each: impl Fn(&BodyShape, &PartState) -> (Vec3, Vec3)) -> (Vec3, Vec3) {
        let empty = (Vec3::splat(f32::INFINITY), Vec3::splat(f32::NEG_INFINITY));
        let (low, high) =
            self.limbs.shapes.iter().zip(&self.limbs.states).fold(empty, |(low, high), (shape, body)| {
                let (a, b) = each(shape, body);
                (low.min(a), high.max(b))
            });
        (low + self.rig.origin(), high + self.rig.origin())
    }

    /// How long it has gone without a contact pushing, in seconds of the owner's clock: in the air, or
    /// falling past everything.
    #[must_use]
    pub fn seconds_aloft(&self) -> f32 {
        self.rest.seconds_aloft()
    }

    /// How far its bodies lie outside `shape` at the least ([`RagdollShape::clearance`]). For tests and soaks.
    #[must_use]
    pub fn clearance(&self, shape: &RagdollShape) -> f32 {
        let shape = shape.relative_to(self.rig.origin());
        self.limbs
            .shapes
            .iter()
            .zip(self.limbs.places())
            .fold(f32::INFINITY, |least, (body, (position, rotation))| {
                min(least, shape.clearance(*body, position, rotation))
            })
    }
}

/// The bodies and joints as the figure takes them, in metres about the rig's origin and along the world's axes.
#[derive(Debug)]
struct Limbs {
    /// As the last start left them, but for how they stand and move.
    parts: Vec<Part>,
    joints: Vec<Joint>,
    shapes: Vec<BodyShape>,
    states: Vec<PartState>,
    held: Held,
}

/// The parts and joints of [`Limbs`], each in its place, and nothing in the places after them.
struct Placed {
    parts: [Option<Part>; MAX_BODIES],
    joints: [Option<Joint>; MAX_BODIES],
}

/// A character's body, whose limits hold the joints.
#[derive(Debug)]
struct Held {
    body: Arc<Body>,
    /// One for each of [`Limbs::joints`].
    joints: Vec<HeldJoint>,
}

/// A joint as the body has it: a segment's, in the frame of the nearest segment above it that the ragdoll has a body for.
#[derive(Debug)]
struct HeldJoint {
    id: SegmentId,
    /// The segments between the two, the uppermost first: a clavicle, a neck. No ragdoll has a body for one.
    between: Vec<SegmentId>,
    /// Whether a pose can move the child's socket in the parent: a joint lies between the two bodies' own, a segment's or
    /// a helper. A clip that slides the child's own joint, for squash or stretch, with nothing between isn't seen: no
    /// shipped clip does.
    moves: bool,
    /// Where what's between puts the child's segment in the parent's, unturned itself, as the pose last given has it.
    seat: Frame,
    /// The parent body's turn in its segment, and the child's.
    turns: [Quat; 2],
    /// Where the child's segment comes to rest in its parent's, and its spring's stiffness, if it does.
    rest: Option<(Quat, f32)>,
}

impl Held {
    /// `body`'s hold on the joints of `rig`.
    fn new(rig: &RagdollRig, body: Arc<Body>) -> Result<Self, RagdollMakeError> {
        let rest = rig.pose();
        let joints = rest.len() as u16;
        if body.segment_of_joint(joints).is_some() || body.segment_of_joint(joints - 1).is_none() {
            return Err(RagdollMakeError::OtherSkeleton);
        }
        let segments = body.segments_from_joints(rest);
        let same = Body::in_model(&segments).iter().zip(body.rest()).all(|(a, b)| {
            a.translation.distance(b.translation) < SAME_PLACE
                && quat_angle_between(a.rotation, b.rotation) < SAME_TURN
        });
        // A segment the ragdoll has a body for: its joint moves both.
        let own = |id: SegmentId| Some(body.ride(id)).filter(|ride| ride.on == id).map(|ride| ride.joint);
        let held = |joint: &RagdollJoint| {
            let [parent, child] = [joint.parent, joint.child].map(|body| &rig.bodies()[usize::from(body)]);
            let id = SegmentId::ALL.iter().copied().find(|&id| own(id) == Some(child.joint))?;
            let mut between = Vec::new();
            let mut above = id.parent()?;
            while own(above) != Some(parent.joint) {
                between.insert(0, above);
                above = above.parent()?;
            }
            limit_of(&body.segment(id).limit)?;
            let of_a_joint = |id: SegmentId| match body.segment(id).binding {
                SegmentBinding::Joint { helpers, .. } => Some(helpers.count),
                SegmentBinding::FixedParent { .. } => None,
            };
            let moves =
                of_a_joint(id) > Some(0) || between.iter().any(|&between| of_a_joint(between).is_some());
            let seat = seat(&segments, &between, id);
            let rest = body.segment(id).rest.map(|rest| (Quat::from_array(rest.turn), rest.stiffness));
            Some(HeldJoint { id, between, moves, seat, turns: [parent.turn, child.turn], rest })
        };
        let same = same && rig.weighed();
        let joints = same.then(|| rig.joints().iter().map(held).collect::<Option<Vec<_>>>()).flatten();
        Ok(Self { joints: joints.ok_or(RagdollMakeError::OtherSkeleton)?, body })
    }
}

/// Where the pose `segments` puts `id` in the segment over `between`, but for its own turn. A helper over any of them
/// counts, since it's in the frame of the segment it leads to.
fn seat(segments: &[Frame; SegmentId::COUNT], between: &[SegmentId], id: SegmentId) -> Frame {
    let hangs = Frame { rotation: Quat::IDENTITY, ..segments[id.index()] };
    between.iter().map(|id| segments[id.index()]).chain([hangs]).fold(Frame::IDENTITY, Frame::then)
}

/// `limit` as a figure takes it, or `None` for a kind no joint of a ragdoll has.
fn limit_of(limit: &JointLimit) -> Option<Limit> {
    match *limit {
        JointLimit::SwingTwist { swing, twist, .. } => Some(Limit::Ball { swing, twist }),
        JointLimit::Hinge { range: [min, max], slack, turn, .. } => {
            Some(Limit::LooseHinge { min, max, slack: slack.clamp(LEAST_SLACK, MOST_SLACK), turn })
        }
        JointLimit::Wrist { .. } | JointLimit::Free => None,
    }
}

/// A limit that lets a joint go wherever either of the two does. They're one joint's, so of one kind.
fn either(a: Limit, b: Limit) -> Limit {
    let wider = |a: [f32; 2], b: [f32; 2]| [min(a[0], b[0]), max(a[1], b[1])];
    match (a, b) {
        (Limit::Ball { swing: [a, b, c, d], twist }, Limit::Ball { swing: [e, f, g, h], twist: other }) => {
            let ([a, b], [c, d]) = (wider([a, b], [e, f]), wider([c, d], [g, h]));
            Limit::Ball { swing: [a, b, c, d], twist: wider(twist, other) }
        }
        (
            Limit::LooseHinge { min: least, max: most, slack, turn },
            Limit::LooseHinge { min: low, max: high, slack: other, turn: about },
        ) => {
            let [least, most] = wider([least, most], [low, high]);
            Limit::LooseHinge { min: least, max: most, slack: max(slack, other), turn: wider(turn, about) }
        }
        _ => a,
    }
}

impl Limbs {
    /// `rig`'s, still, as `rest` has them, its joints held to `body`.
    fn new(rig: &mut RagdollRig, body: Arc<Body>, rest: &[Transform]) -> Result<Self, RagdollMakeError> {
        let held = Held::new(rig, body)?;
        // The start below says how all of it stands, and how far each joint goes.
        let still = Part { shape: Shape::Sphere { radius: 1.0 }, mass: 1.0, inertia: Vec3::ONE };
        let joint = |joint: &RagdollJoint| Joint {
            parent: usize::from(joint.parent),
            child: usize::from(joint.child),
            anchor: [Vec3::ZERO; 2],
            axis: [Vec3::Y; 2],
            reference: [Vec3::X; 2],
            limit: Limit::Ball { swing: [0.0; 4], twist: [0.0; 2] },
        };
        let count = rig.bodies().len();
        let mut limbs = Self {
            parts: vec![still; count],
            joints: rig.joints().iter().map(joint).collect(),
            shapes: vec![BodyShape::Box { half_extents: Vec3::ONE }; count],
            states: vec![PartState::default(); count],
            held,
        };
        limbs.start(rig, (rest, rest, 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY);
        Ok(limbs)
    }

    /// Takes what the pose `locals` does with the joints no body moves: how a clavicle turns the arm's limits, and where it,
    /// or a helper in a spine, puts the socket. `places` are where the pose has the bodies, and `taken` those it's of, a
    /// bit each: a joint between any others keeps what it had. So does one whose seat is as it was, to the bit, but at a
    /// start, which takes them all.
    fn carry(&mut self, locals: &[Transform], places: &[(Vec3, Quat)], taken: Option<u32>) {
        let Held { body, joints } = &mut self.held;
        if !joints.iter().any(|held| held.moves) {
            return;
        }
        let segments = body.segments_from_joints(locals);
        for (held, joint) in joints.iter_mut().zip(&mut self.joints).filter(|(held, _)| held.moves) {
            let both = (1 << joint.parent) | (1 << joint.child);
            if taken.is_some_and(|taken| taken & both != both) {
                continue;
            }
            let seat = seat(&segments, &held.between, held.id);
            if taken.is_some() && seat == held.seat {
                continue;
            }
            held.seat = seat;
            let [parent, child] = [joint.parent, joint.child].map(|body| places[body]);
            let socket = child.0 + quat_rotate(child.1, joint.anchor[1]) - parent.0;
            joint.anchor[0] = quat_rotate(quat_conjugate(parent.1), socket);
        }
    }

    /// Opens the limits as far as the bodies at each of `ways`.
    fn open_to<const N: usize>(&mut self, ways: [&[(Vec3, Quat)]; N]) {
        let Held { body, joints } = &self.held;
        let widened = ways.map(|places| {
            // What no joint of the ragdoll moves stays at rest, where nothing reads it.
            let mut segments = *body.rest();
            for (held, joint) in joints.iter().zip(&self.joints) {
                let [parent, child] = [(joint.parent, held.turns[0]), (joint.child, held.turns[1])]
                    .map(|(body, turn)| quat_mul(places[body].1, quat_conjugate(turn)));
                let above = quat_mul(parent, held.seat.rotation);
                segments[held.id.index()].rotation = quat_normalize(quat_mul(quat_conjugate(above), child));
            }
            body.limits_widened_to(&segments)
        });
        for (held, joint) in joints.iter().zip(&mut self.joints) {
            let own = &body.segment(held.id).limit;
            let (JointLimit::SwingTwist { twist_axis: axis, swing_axis: reference, reference: rest, .. }
            | JointLimit::Hinge { axis, along: reference, reference: rest, .. }) = *own
            else {
                continue;
            };
            // As the parent has it and as the child does, which lie together where the joint reads 0.
            let above = quat_normalize(quat_mul(held.seat.rotation, Quat::from_array(rest)));
            let of_both = |v: [f32; 3]| {
                let v = Vec3::from(v);
                let [parent, child] = held.turns.map(quat_conjugate);
                [quat_rotate(parent, quat_rotate(above, v)).normalize(), quat_rotate(child, v).normalize()]
            };
            (joint.axis, joint.reference) = (of_both(axis), of_both(reference));
            let limits = widened.iter().filter_map(|widened| limit_of(&widened[held.id.index()]));
            joint.limit = limits.reduce(either).unwrap_or(joint.limit);
        }
    }

    fn open_as_it_stands(&mut self) {
        let mut places = [(Vec3::ZERO, Quat::IDENTITY); MAX_BODIES];
        places.iter_mut().zip(self.places()).for_each(|(to, place)| *to = place);
        self.open_to([&places]);
    }

    fn start(
        &mut self,
        rig: &mut RagdollRig,
        moving: (&[Transform], &[Transform], f32),
        world_from_model: &Mat4,
        before_world_from_model: &Mat4,
    ) {
        rig.start(moving, world_from_model, before_world_from_model, |index, start| {
            let inertia = 1.0 / start.inverse_inertia;
            let inertia = inertia.max(Vec3::splat(LEAST_INERTIA * inertia.max_element()));
            self.parts[index] = Part {
                shape: match start.shape {
                    BodyShape::Capsule { half_height, radius } => Shape::Capsule { half_height, radius },
                    BodyShape::Box { half_extents } => Shape::Box { half_extents },
                },
                mass: 1.0 / start.inverse_mass,
                inertia,
            };
            self.shapes[index] = start.shape;
            self.states[index] = PartState {
                position: start.position,
                rotation: start.rotation,
                velocity: start.velocity,
                spin: start.spin,
            };
        });
        for (index, joint) in self.joints.iter_mut().enumerate() {
            joint.anchor = rig.anchors(index);
        }
        let mut places = [(Vec3::ZERO, Quat::IDENTITY); MAX_BODIES];
        places.iter_mut().zip(self.places()).for_each(|(to, place)| *to = place);
        self.carry(moving.0, &places, None);
        self.open_as_it_stands();
    }

    /// Its parts and joints by place, as a figure takes them.
    fn placed(&self) -> Placed {
        let mut placed = Placed { parts: [None; MAX_BODIES], joints: [None; MAX_BODIES] };
        placed.parts.iter_mut().zip(&self.parts).for_each(|(to, part)| *to = Some(*part));
        placed.joints.iter_mut().zip(&self.joints).for_each(|(to, joint)| *to = Some(*joint));
        placed
    }

    /// What it's made of: `placed` is [`Self::placed`].
    fn desc<'a>(&self, placed: &'a Placed) -> FigureDesc<'a> {
        FigureDesc {
            parts: &placed.parts[..self.parts.len()],
            joints: &placed.joints[..self.joints.len()],
            friction: DYNAMIC_FRICTION,
            restitution: RESTITUTION,
            overlap: OVERLAP,
            parting: PARTING,
            max_speed: MAX_SPEED,
            max_spin: MAX_SPIN,
        }
    }

    /// A body as its joints feel it. Nothing moves a root that's led but its target.
    fn felt(&self, index: usize, is_root_led: bool) -> Part {
        let part = self.parts[index];
        if index == 0 && is_root_led {
            Part { mass: f32::INFINITY, inertia: Vec3::INFINITY, ..part }
        } else {
            part
        }
    }

    fn places(&self) -> impl ExactSizeIterator<Item = (Vec3, Quat)> + '_ {
        self.states.iter().map(|body| (body.position, body.rotation))
    }

    /// Turns each joint that comes to rest somewhere toward it, by the body's spring.
    fn ease(&mut self, step: f32) {
        for (held, joint) in self.held.joints.iter().zip(&self.joints) {
            let Some((rest, stiffness)) = held.rest else { continue };
            // From the segments, as the body has it, to the two bodies.
            let above = quat_mul(quat_conjugate(held.turns[0]), held.seat.rotation);
            let rest = quat_normalize(quat_mul(quat_mul(above, rest), held.turns[1]));
            let states = self.states.get_disjoint_mut([joint.parent, joint.child]);
            let parts = [&self.parts[joint.parent], &self.parts[joint.child]];
            ease(parts, states.expect("a joint is between two bodies"), rest, stiffness, REST_SECONDS, step);
        }
    }

    /// Slows how each joint's two bodies turn against each other, and every body. A powered one's root is led.
    fn damp(&mut self, step: f32, settling: f32, touching: PartSet, is_root_led: bool) {
        let share = min(JOINT_DAMPING * step, 1.0);
        for index in 0..self.joints.len() {
            let Joint { parent, child, .. } = self.joints[index];
            let parts = [parent, child].map(|index| self.felt(index, is_root_led));
            let states = self.states.get_disjoint_mut([parent, child]);
            damp_joint([&parts[0], &parts[1]], states.expect("a joint is between two bodies"), share);
        }
        let damped = |rate: f32| 1.0 / (1.0 + (rate + settling) * step);
        let (linear, angular, rolling) =
            (damped(LINEAR_DAMPING), damped(ANGULAR_DAMPING), damped(ROLLING_DAMPING));
        for (index, body) in self.states.iter_mut().enumerate() {
            body.velocity *= linear;
            body.spin *= if touching.contains(index) { rolling } else { angular };
        }
    }
}

/// Lays `pieces` under `figure`, or nothing if it refuses them, so that it doesn't go on standing on what was there.
/// Returns whether it took them.
fn lay(figure: &mut Figure, pieces: impl Iterator<Item = GroundPiece>) -> bool {
    let taken = figure.set_ground(pieces).is_ok();
    if !taken {
        let cleared = figure.set_ground(std::iter::empty());
        debug_assert!(cleared.is_ok(), "{cleared:?}");
    }
    taken
}

/// The largest number that says where a shape is or how big.
fn largest(shape: &RagdollShape) -> f32 {
    let of = |v: Vec3| v.abs().max_element();
    match *shape {
        RagdollShape::Plane { offset, .. } => offset.abs(),
        RagdollShape::Sphere { center, radius } => max(of(center), radius),
        RagdollShape::Capsule { a, b, radius } => max(max(of(a), of(b)), radius),
        RagdollShape::Box { center, half_extents, .. } => max(of(center), of(half_extents)),
        RagdollShape::Triangle { a, b, c } => max(max(of(a), of(b)), of(c)),
    }
}

/// `shape` as a piece of a figure's ground.
fn piece(shape: RagdollShape) -> GroundPiece {
    match shape {
        RagdollShape::Plane { normal, offset } => GroundPiece::Plane { normal, offset },
        RagdollShape::Sphere { center, radius } => GroundPiece::Sphere { center, radius },
        RagdollShape::Capsule { a, b, radius } => GroundPiece::Capsule { a, b, radius },
        RagdollShape::Box { center, rotation, half_extents } => {
            GroundPiece::Box { center, rotation, half_extents }
        }
        RagdollShape::Triangle { a, b, c } => GroundPiece::Triangle { a, b, c },
    }
}

#[cfg(test)]
mod tests {
    use sapphire_physics::dynamics::FigureRoom;

    use super::*;

    /// A figure whose new ground is refused falls: it doesn't stand on the ground it had.
    #[test]
    fn refused_ground_leaves_nothing_to_stand_on() {
        let ball = Part { shape: Shape::Sphere { radius: 0.1 }, mass: 1.0, inertia: Vec3::splat(0.01) };
        let mut states = [PartState { position: Vec3::Y * 0.1, ..PartState::default() }];
        let desc = FigureDesc {
            parts: &[Some(ball)],
            joints: &[],
            friction: DYNAMIC_FRICTION,
            restitution: RESTITUTION,
            overlap: OVERLAP,
            parting: PARTING,
            max_speed: MAX_SPEED,
            max_spin: MAX_SPIN,
        };
        let mut figure = Figure::new(&desc, &states).expect("a ball");
        let step = FigureStep {
            seconds: 1.0 / 120.0,
            gravity: Vec3::NEG_Y * GRAVITY,
            velocity_passes: 4,
            position_passes: 2,
            reach: REACH,
            led: &[],
        };
        let mut height = |figure: &mut Figure| {
            for _ in 0..60 {
                figure.step(&step, &mut states, None).expect("a step");
            }
            states[0].position.y
        };
        let floor = |normal| GroundPiece::Plane { normal, offset: 0.0 };
        assert!(lay(&mut figure, [floor(Vec3::Y)].into_iter()));
        assert!((height(&mut figure) - 0.1).abs() < 0.01);
        assert!(!lay(&mut figure, [floor(Vec3::Y), floor(Vec3::Y * 2.0)].into_iter()));
        assert!(height(&mut figure) < -0.5);
    }

    /// A figure may hold several people, and a ragdoll doesn't pay for them: what it's given is what 18 bodies took before.
    #[test]
    fn a_ragdolls_room_is_what_it_was() {
        const BODIES: usize = 18;
        let ball = Part { shape: Shape::Sphere { radius: 0.1 }, mass: 1.0, inertia: Vec3::splat(0.01) };
        let hinge = |child: usize| Joint {
            parent: child - 1,
            child,
            anchor: [Vec3::Y * 0.2, Vec3::NEG_Y * 0.2],
            axis: [Vec3::X; 2],
            reference: [Vec3::Y; 2],
            limit: Limit::Hinge { min: -1.0, max: 1.0 },
        };
        let joints: Vec<_> = (1..BODIES).map(|child| Some(hinge(child))).collect();
        let at = |body: usize| PartState { position: Vec3::Y * (0.4 * body as f32), ..PartState::default() };
        let mut states: Vec<_> = (0..BODIES).map(at).collect();
        let desc = FigureDesc {
            parts: &[Some(ball); BODIES],
            joints: &joints,
            friction: DYNAMIC_FRICTION,
            restitution: RESTITUTION,
            overlap: OVERLAP,
            parting: PARTING,
            max_speed: MAX_SPEED,
            max_spin: MAX_SPIN,
        };
        let room = FigureRoom { parts: BODIES, joints: BODIES - 1, pairs: 171, contacts: 144 };
        assert_eq!(FigureRoom::of(&desc), room);
        let step = FigureStep {
            seconds: 1.0 / 120.0,
            gravity: Vec3::ZERO,
            velocity_passes: 4,
            position_passes: 2,
            reach: REACH,
            led: &[],
        };
        let mut figure = Figure::new(&desc, &states).expect("a chain");
        let bytes = figure.step(&step, &mut states, None).expect("a step").memory;
        // 95,072 on a Mac. The solver's own types may be of other sizes elsewhere.
        assert!((90_000..100_000).contains(&bytes), "{bytes} bytes for a step");
    }
}
