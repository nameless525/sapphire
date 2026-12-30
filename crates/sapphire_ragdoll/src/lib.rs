//! Ragdolls (spec §5.13): a character's bodies fall, or are driven back to a pose, in the physics crate's solver
//! (ADR 0005). Presentation only: nothing here reaches a hit volume, the simulation or a checksum.
//!
//! [`Ragdoll`] is one character's, made once from a [`RagdollProfile`] (which allocates); after that nothing
//! allocates, new ground included. [`Ragdoll::start`] takes it from a pose and the pose before it, so it falls at the
//! pose's own velocity; [`Ragdoll::update`] steps it over a frame of the owner's clock against a [`RagdollGround`],
//! and [`Ragdoll::write_pose`] turns the pose's bones as its bodies lie, until whoever owns the character hands the
//! pose back to its clips. Profiles, the ground's shapes, throws, reactions and the rules for coming to rest are
//! `sapphire_anim`'s.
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
//! character was made in.
//!
//! # Elbows and knees
//!
//! A profile's joints are its own, but for the elbows and knees of a character whose [`Body`] is known: those are held
//! as the body's file says ([`Ragdoll::held_to`]), which clips are read against too. They bend, stray a little off the
//! plane they bend in, and turn about the forearm's or the shin's own length, where the profile's bend and no more. A
//! limit opens as far as the pose a start is given, so nothing snaps back as it starts, and keeps to that until the next
//! start.
//!
//! # Time and sleep
//!
//! The clock is the owner's: a frame of 0 seconds (a frozen clock, hitstop) steps nothing and the pose holds to the
//! bit. A frame longer than [`MAX_FRAME_SECONDS`] is stepped as that long. [`RagdollRest`] says when it settles and
//! when it sleeps; its docs and `sapphire_anim::ragdoll`'s have the rules. A sleeping one steps nothing.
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
use std::time::Duration;

use sapphire_anim::ragdoll::{
    ANGULAR_DAMPING, DYNAMIC_FRICTION, GRAVITY, JOINT_DAMPING, JointLimit, LINEAR_DAMPING, MAX_FRAME_SECONDS,
    MAX_RAGDOLL_BODIES, MAX_SPEED, MAX_SPIN, MIN_FRAME_SECONDS, RESTITUTION, ROLLING_DAMPING, RagdollMotion,
    RagdollRest, RagdollRig, held, spin,
};
pub use sapphire_anim::ragdoll::{
    BodyGroup, BodyShape, MAX_GROUND_SHAPES, RagdollDrive, RagdollError, RagdollGround, RagdollProfile,
    RagdollShape,
};
use sapphire_anim::{AnimStats, CharacterPose, Transform};
use sapphire_body::{Body, JointLimit as BodyLimit, SegmentId};
use sapphire_math::det::{max, min, quat_angle_between, quat_conjugate, quat_nlerp, quat_rotate};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::Shape;
pub use sapphire_physics::dynamics::FigureError;
use sapphire_physics::dynamics::{
    Figure, FigureDesc, FigureStep, GroundPiece, Joint, JointLimit as Limit, MAX_GROUND_PIECES, MAX_PARTS,
    Part, PartState,
};

const _: () = assert!(MAX_RAGDOLL_BODIES <= MAX_PARTS && MAX_GROUND_SHAPES <= MAX_GROUND_PIECES);

/// How far a limb may stay inside the ground or another limb, in metres: what keeps a resting one from flickering.
const OVERLAP: f32 = 0.005;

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

/// The solver's bounds for how far an elbow strays, in radians: some, and under a quarter turn.
const LEAST_SLACK: f32 = 1e-3;
const MOST_SLACK: f32 = 1.5;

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
    /// Its joints, once for every pass over the velocities.
    pub joint_solves: u32,
    /// Steps in which more met than there was room for.
    pub overflowed: u32,
    /// Shapes its ground refused since it was gathered ([`RagdollGround::dropped`]).
    pub shapes_dropped: u32,
    /// Whether it fell asleep this frame.
    pub slept: bool,
}

impl RagdollWork {
    /// Adds it, done in `time`, to a frame's counts. The ragdolls held and refused are the stage's to count.
    pub fn count_in(&self, stats: &mut AnimStats, time: Duration) {
        if self.stepped {
            stats.ragdolls_stepped += 1;
            stats.ragdoll_bodies += self.bodies;
            stats.ragdoll_dropped += self.overflowed + self.shapes_dropped;
        }
        stats.ragdoll_substeps += self.steps;
        stats.ragdoll_contacts += self.contacts;
        stats.ragdoll_joint_solves += self.joint_solves;
        stats.ragdoll_most_contacts = stats.ragdoll_most_contacts.max(self.most_contacts);
        stats.ragdoll_time += time;
    }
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
    /// A body on another skeleton than the character's.
    #[error("its body is on a skeleton of other joints")]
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
    touching: u32,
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
    /// What each joint's child turns about the joint's anchor: every body below it, kilogram square metres.
    carried: Vec<f32>,
}

impl Ragdoll {
    /// A ragdoll of `profile` for characters posed as `pose` is, not yet started. Allocates; nothing
    /// after it does.
    pub fn new(profile: &RagdollProfile, pose: &CharacterPose) -> Result<Self, RagdollMakeError> {
        let mut rig = RagdollRig::new(profile, pose)?;
        let limbs = Limbs::new(&mut rig, pose.rest());
        let count = limbs.states.len();
        Ok(Self {
            rig,
            rest: RagdollRest::new(count),
            figure: Figure::new(&limbs.desc(), &limbs.states)?,
            touching: 0,
            ground: Vec::with_capacity(MAX_GROUND_SHAPES),
            ground_holds: false,
            started: false,
            powered: None,
            targets: vec![(Vec3::ZERO, Quat::IDENTITY); count],
            targets_from: vec![(Vec3::ZERO, Quat::IDENTITY); count],
            carried: vec![0.0; limbs.joints.len()],
            limbs,
        })
    }

    /// Holds its elbows and knees to `body`'s limits, the character's own, from its next start on, in place of its
    /// profile's: see the [module docs](self). A joint whose two bodies aren't on that body's own two joints keeps the
    /// profile's.
    pub fn held_to(mut self, body: Arc<Body>) -> Result<Self, RagdollMakeError> {
        let joints = self.rig.joint_count() as u16;
        if body.segment_of_joint(joints).is_some() || body.segment_of_joint(joints - 1).is_none() {
            return Err(RagdollMakeError::OtherSkeleton);
        }
        self.limbs.hold_to(body, &self.rig);
        Ok(self)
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
        self.started = self.figure.start(&self.limbs.desc(), &self.limbs.states).is_ok();
        self.ground_holds = false;
        self.touching = 0;
        self.powered = None;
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
        self.limbs.gives[0] = (0.0, Vec3::ZERO);
        self.targets.iter_mut().zip(self.limbs.places()).for_each(|(target, place)| *target = place);
        self.targets_from.copy_from_slice(&self.targets);
        let targets = &self.targets;
        self.rig.carried(|index| targets[index], &mut self.carried);
    }

    /// Whether it is powered: started by [`Self::start_powered`] and not let loose since.
    #[must_use]
    pub fn is_powered(&self) -> bool {
        self.started && self.powered.is_some()
    }

    /// The pose a powered ragdoll's drives pull toward from its next frame: `target`, the locals of a pose
    /// of the character it was made for, placed at `world_from_model`. The joints no body drives take the
    /// target's turns as they are, so a hand or a toe plays what the target does. A body whose target isn't a place it
    /// can be held at (not finite, or kilometres off) keeps the one it had. Allocates nothing.
    pub fn drive_toward(&mut self, target: &[Transform], world_from_model: &Mat4) {
        self.rig.aim(target, world_from_model, |index, place| {
            if place.0.abs().max_element() <= FARTHEST && (place.1.length_squared() - 1.0).abs() <= 5e-4 {
                self.targets[index] = place;
            }
        });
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
    /// its drives stop and its root has its mass again. Wakes it. Allocates nothing.
    pub fn let_loose(&mut self) {
        if self.powered.take().is_none() {
            return;
        }
        let Part { mass, inertia, .. } = self.limbs.parts[0];
        self.limbs.gives[0] = (1.0 / mass, 1.0 / inertia);
        self.rest.wake(self.limbs.places());
    }

    /// How far a powered ragdoll's bodies are from the target the last [`Self::drive_toward`] gave: the
    /// farthest a body's middle lies from its target's, in metres, and the most a body is turned from its
    /// target's, in radians. Nothing before a start.
    #[must_use]
    pub fn off_target(&self) -> (f32, f32) {
        if !self.started {
            return (0.0, 0.0);
        }
        self.limbs.places().zip(&self.targets).fold((0.0, 0.0), |(far, turned), (body, target)| {
            (max(far, (body.0 - target.0).length()), max(turned, quat_angle_between(body.1, target.1)))
        })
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

    /// Steps it `seconds` of the owner's clock against `ground`, at `quality`: see the module docs.
    /// Nothing moves before a start, while it sleeps or when no time passes. Allocates nothing.
    pub fn update(&mut self, seconds: f32, ground: &RagdollGround, quality: RagdollQuality) -> RagdollWork {
        let mut work = RagdollWork { bodies: self.limbs.states.len() as u32, ..RagdollWork::default() };
        if !self.started || self.rest.is_asleep() || seconds.is_nan() || seconds < MIN_FRAME_SECONDS {
            return work;
        }
        work.stepped = true;
        work.shapes_dropped = ground.dropped();
        work.shapes_dropped += self.stand_on(ground);
        let seconds = min(seconds, MAX_FRAME_SECONDS);
        let settling = if self.powered.is_none() { self.rest.settling() } else { 0.0 };
        // Just under, so that a sixtieth's rounding doesn't add one.
        let wanted = max((seconds * 120.0 - 1e-3).ceil(), 1.0) as u32;
        let quality = if wanted > 4 { RagdollQuality::LONG_FRAME } else { quality };
        let steps = wanted.min(MAX_STEPS);
        let step = seconds / steps as f32;
        let mut pushing = false;
        for count in 1..=steps {
            self.limbs.damp(step, settling, self.touching);
            let hold =
                self.powered.map(|drives| self.drive(&drives, step, seconds, count as f32 / steps as f32));
            for body in &mut self.limbs.states {
                (body.velocity, body.spin) = (held(body.velocity, MAX_SPEED), held(body.spin, MAX_SPIN));
            }
            let request = FigureStep {
                seconds: step,
                gravity: if hold.is_some() { Vec3::ZERO } else { Vec3::NEG_Y * GRAVITY },
                velocity_passes: quality.velocity_passes,
                position_passes: quality.position_passes,
                hold,
            };
            let done = match self.figure.step(&request, &mut self.limbs.states) {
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
            work.joint_solves += self.limbs.joints.len() as u32 * quality.velocity_passes;
            work.overflowed += u32::from(done.overflowed);
            self.touching = done.touching;
            pushing |= done.touching != 0;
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
    fn drive(&mut self, drives: &[RagdollDrive; 3], step: f32, seconds: f32, along: f32) -> (Vec3, Quat) {
        for (joint, &carried) in self.limbs.joints.iter().zip(&self.carried) {
            let child = joint.child;
            let drive = drives[self.rig.groups()[child].index()];
            let (from, to) = (self.targets_from[child], self.targets[child]);
            let body = self.limbs.states[child];
            // Its speed and spin, less its target's own.
            let share = drive.damping_share(step);
            let target_velocity = held((to.0 - from.0) / seconds, MAX_SPEED);
            let target_spin = held(spin(from.1, to.1, seconds), MAX_SPIN);
            let velocity = body.velocity - (body.velocity - target_velocity) * share;
            let mut turning = body.spin - (body.spin - target_spin) * share;
            // The spin that has it on its target at the end of the step, as far as the drive's stiffness allows: a
            // spring between the two, solved where the step ends.
            let wanted = spin(body.rotation, quat_nlerp(from.1, to.1, along), step) - turning;
            let speed = wanted.length();
            if speed > 1e-7 {
                let axis = wanted / speed;
                let give = axis.dot(self.limbs.through_inertia(child, axis));
                let omega = std::f32::consts::TAU * drive.frequency;
                let compliance = 1.0 / (carried * omega * omega * step * step);
                turning += self.limbs.through_inertia(child, wanted / (give + compliance));
            }
            let body = &mut self.limbs.states[child];
            (body.velocity, body.spin) = (velocity, turning);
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
        self.box_round(|shape, body| shape.swept_box(body.position, body.velocity, seconds))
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
    /// How easily each body moves, and turns about its own axes. A powered one's root does neither.
    gives: Vec<(f32, Vec3)>,
    states: Vec<PartState>,
    /// What the character's body holds, if it's known.
    held: Option<HeldJoints>,
}

/// The joints that a character's body holds in place of its profile, by the segment that each moves.
#[derive(Debug)]
struct HeldJoints {
    body: Arc<Body>,
    joints: Vec<(usize, SegmentId)>,
}

impl Limbs {
    /// `rig`'s, still, as `rest` has them.
    fn new(rig: &mut RagdollRig, rest: &[Transform]) -> Self {
        let (still, limit) = (
            Part { shape: Shape::Sphere { radius: 1.0 }, mass: 1.0, inertia: Vec3::ONE },
            |limit| match limit {
                JointLimit::ConeTwist { swing, twist_min, twist_max } => {
                    Limit::Ball { swing: [-swing, swing, -swing, swing], twist: [twist_min, twist_max] }
                }
                JointLimit::Hinge { min, max } => Limit::Hinge { min, max },
            },
        );
        let count = rig.bodies().len();
        let mut limbs = Self {
            parts: vec![still; count],
            joints: rig
                .joints()
                .iter()
                .map(|joint| Joint {
                    parent: usize::from(joint.parent),
                    child: usize::from(joint.child),
                    anchor: [joint.anchor_in_parent, joint.anchor_in_child],
                    axis: [joint.axis_in_parent, joint.axis_in_child],
                    reference: [joint.reference_in_parent, joint.reference_in_child],
                    limit: limit(joint.limit),
                })
                .collect(),
            shapes: vec![BodyShape::Box { half_extents: Vec3::ONE }; count],
            gives: vec![(1.0, Vec3::ONE); count],
            states: vec![PartState::default(); count],
            held: None,
        };
        limbs.start(rig, (rest, rest, 0.0), &Mat4::IDENTITY, &Mat4::IDENTITY);
        limbs
    }

    /// Takes the elbows and knees of `body` for the joints between the same two bones.
    fn hold_to(&mut self, body: Arc<Body>, rig: &RagdollRig) {
        // The joint that moves a segment, if it's the segment's own: its frame is the segment's.
        let own = |id: SegmentId| Some(body.ride(id)).filter(|ride| ride.on == id).map(|ride| ride.joint);
        let mut joints = Vec::new();
        for (index, joint) in self.joints.iter_mut().enumerate() {
            let [parent, child] = [joint.parent, joint.child].map(|body| &rig.bodies()[body]);
            let bends = SegmentId::ALL.iter().find_map(|&id| {
                let BodyLimit::Hinge { axis, along, reference, .. } = body.segment(id).limit else {
                    return None;
                };
                let between = own(id) == Some(child.joint) && own(id.parent()?) == Some(parent.joint);
                between.then_some((id, axis, along, Quat::from_array(reference)))
            });
            let Some((id, axis, along, reference)) = bends else { continue };
            // As the parent has it and as the child does, which lie together where the joint rests.
            let of_both = |v: [f32; 3]| {
                let v = Vec3::from(v);
                [(parent, quat_rotate(reference, v)), (child, v)]
                    .map(|(body, v)| quat_rotate(quat_conjugate(body.turn), v).normalize())
            };
            (joint.axis, joint.reference) = (of_both(axis), of_both(along));
            joints.push((index, id));
        }
        self.held = Some(HeldJoints { body, joints });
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
            self.gives[index] = (start.inverse_mass, 1.0 / inertia);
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
        let Some(HeldJoints { body, joints }) = &self.held else { return };
        let limits = body.limits_widened_to(&body.segments_from_joints(moving.0));
        for &(joint, id) in joints {
            if let BodyLimit::Hinge { range: [min, max], slack, turn, .. } = limits[id.index()] {
                let slack = slack.clamp(LEAST_SLACK, MOST_SLACK);
                self.joints[joint].limit = Limit::LooseHinge { min, max, slack, turn };
            }
        }
    }

    fn desc(&self) -> FigureDesc<'_> {
        FigureDesc {
            parts: &self.parts,
            joints: &self.joints,
            friction: DYNAMIC_FRICTION,
            restitution: RESTITUTION,
            overlap: OVERLAP,
            max_speed: MAX_SPEED,
            max_spin: MAX_SPIN,
        }
    }

    /// `v` through the inverse of body `index`'s inertia, both in the world's space.
    fn through_inertia(&self, index: usize, v: Vec3) -> Vec3 {
        let rotation = self.states[index].rotation;
        quat_rotate(rotation, self.gives[index].1 * quat_rotate(quat_conjugate(rotation), v))
    }

    fn places(&self) -> impl ExactSizeIterator<Item = (Vec3, Quat)> + '_ {
        self.states.iter().map(|body| (body.position, body.rotation))
    }

    /// Slows how each joint's two bodies turn against each other, and every body.
    fn damp(&mut self, step: f32, settling: f32, touching: u32) {
        let share = min(JOINT_DAMPING * step, 1.0);
        for index in 0..self.joints.len() {
            let Joint { parent, child, .. } = self.joints[index];
            let apart = (self.states[child].spin - self.states[parent].spin) * share;
            let turn = apart.length();
            if turn < 1e-9 {
                continue;
            }
            let along = apart / turn;
            let give = along.dot(self.through_inertia(parent, along) + self.through_inertia(child, along));
            if give > 0.0 {
                let impulse = apart / give;
                let turns = [parent, child].map(|body| self.through_inertia(body, impulse));
                self.states[parent].spin += turns[0];
                self.states[child].spin -= turns[1];
            }
        }
        let damped = |rate: f32| 1.0 / (1.0 + (rate + settling) * step);
        let (linear, angular, rolling) =
            (damped(LINEAR_DAMPING), damped(ANGULAR_DAMPING), damped(ROLLING_DAMPING));
        for (index, body) in self.states.iter_mut().enumerate() {
            body.velocity *= linear;
            body.spin *= if touching & (1 << index) != 0 { rolling } else { angular };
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
    use super::*;

    /// A figure whose new ground is refused falls: it doesn't stand on the ground it had.
    #[test]
    fn refused_ground_leaves_nothing_to_stand_on() {
        let ball = Part { shape: Shape::Sphere { radius: 0.1 }, mass: 1.0, inertia: Vec3::splat(0.01) };
        let mut states = [PartState { position: Vec3::Y * 0.1, ..PartState::default() }];
        let desc = FigureDesc {
            parts: &[ball],
            joints: &[],
            friction: DYNAMIC_FRICTION,
            restitution: RESTITUTION,
            overlap: OVERLAP,
            max_speed: MAX_SPEED,
            max_spin: MAX_SPIN,
        };
        let mut figure = Figure::new(&desc, &states).expect("a ball");
        let step = FigureStep {
            seconds: 1.0 / 120.0,
            gravity: Vec3::NEG_Y * GRAVITY,
            velocity_passes: 4,
            position_passes: 2,
            hold: None,
        };
        let mut height = |figure: &mut Figure| {
            for _ in 0..60 {
                figure.step(&step, &mut states).expect("a step");
            }
            states[0].position.y
        };
        let floor = |normal| GroundPiece::Plane { normal, offset: 0.0 };
        assert!(lay(&mut figure, [floor(Vec3::Y)].into_iter()));
        assert!((height(&mut figure) - 0.1).abs() < 0.01);
        assert!(!lay(&mut figure, [floor(Vec3::Y), floor(Vec3::Y * 2.0)].into_iter()));
        assert!(height(&mut figure) < -0.5);
    }
}
