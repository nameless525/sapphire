//! Bodies that fall: a [`Figure`] of up to [`MAX_PARTS`] parts held together by joints, on a ground of
//! [`GroundPiece`]s, in a world of its own. That's a ragdoll, or several people who touch.
//!
//! It's for presentation. A [`PhysicsWorld`](crate::PhysicsWorld) and a figure know nothing of each other, and nothing
//! in the simulation may read one.
//!
//! - **It solves** contacts, joints and their limits, in fixed steps the caller asks for ([`Figure::step`]). Parts meet
//!   the ground and each other, but not a part they're jointed to, nor one they overlap in the pose they're made in.
//! - **It doesn't** damp, drive or put anything to sleep. The caller has every part's velocity between steps, and
//!   changes it as it likes: [`damp_joint`], [`ease`], [`pull`] and [`strike`] are for that.
//! - **Parts and joints have places.** One may stand empty, so that somebody can go and no other part's number changes.
//! - **A part is one shape in the middle of its mass, or a limb:** one or two capsules anywhere about that, thicker at one
//!   end if need be, which may get thinner while the rest goes on ([`PartShape`], [`Figure::set_limbs`]).
//! - **Nothing allocates** after [`Figure::new`] or [`Figure::with_room`] (rule R6): not a start, new ground, new limits,
//!   other capsules or a step.
//! - **The same calls give the same bits**, per architecture, whatever the figure did before its last start, and however
//!   much room it has, as long as no step says that it overflowed.
//! - A figure may move between threads. Making one starts Jolt, as a world does.

mod drive;

use glam::{Quat, Vec3};

pub use drive::{
    Hung, Near, Pull, carried, damp_joint, damp_joints, ease, is_back, off_target, pull, strike,
};

use crate::native::figure::NativeFigure;
use crate::shape::Shape;
use crate::stats::SolverCounts;

/// The most parts a [`Figure`] has.
pub const MAX_PARTS: usize = 160;
/// The most joints it has.
pub const MAX_JOINTS: usize = 160;
/// The most pieces of ground under one.
pub const MAX_GROUND_PIECES: usize = 128;
/// The most slack a [`JointLimit::LooseHinge`] is sure to hold with, in radians, which is twice what any shipped clip asks
/// of an elbow. The solver's mix grows with it: at 45° a child may go round past the most it bends, and rest there. A
/// figure takes more, so whoever opens a limit keeps to this.
pub const MOST_SLACK: f32 = 0.5;

/// How many blocks the solver has asked the heap for since the process began, for every world and figure there has been:
/// for a test or a counter to see that stepping asks for none.
#[must_use]
pub fn solver_allocations() -> u64 {
    crate::native::figure::allocations()
}

/// A ball of a [`Limb`], in its part's own space: up to 100 m off, and from 0.1 mm to 100 m in radius.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ball {
    pub center: Vec3,
    pub radius: f32,
}

/// The hull of two balls: a capsule that may be thicker at one end. If the one ball holds the other it's that ball.
pub type Limb = [Ball; 2];

/// What a [`Part`] is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum PartShape {
    /// One shape, its middle at the part's centre of mass. A capsule's half height may be 0. A box's edges are rounded by up to
    /// 1 cm, its faces staying where they are.
    Middle(Shape),
    /// One or two capsules, wherever they are about the part's centre of mass. Only in a place that has room for them
    /// ([`FigureRoom::limbs`]).
    Limbs(Limb, Option<Limb>),
}

impl From<Shape> for PartShape {
    fn from(shape: Shape) -> Self {
        Self::Middle(shape)
    }
}

/// One rigid body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    pub shape: PartShape,
    /// kg.
    pub mass: f32,
    /// kg m² about its own axes.
    pub inertia: Vec3,
}

/// How far a joint lets its child turn against its parent, in radians within ±π.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum JointLimit {
    /// A shoulder: the child turns about its axis by `twist`, least and most, and then swings. The swing's rotation vector
    /// has a part about the reference and one about axis × reference, and `swing` has the least and the most of the first,
    /// then of the second, each pair either side of 0. Between two axes it stops at the ellipse through their bounds, so
    /// four equal ones are a cone. A swing bound under 0.6° is taken for that much.
    Ball { swing: [f32; 4], twist: [f32; 2] },
    /// A turn about the axis from `min` to `max`, by the right hand.
    Hinge { min: f32, max: f32 },
    /// An elbow: a hinge that gives a little and lets its child turn about its own length. The child lies along its
    /// reference, turns about that from `turn[0]` to `turn[1]`, then strays off the plane it bends in by up to `slack`
    /// either way, toward the axis or away, and then turns about the parent's axis from `min` to `max`. `slack` is above
    /// 0 and under a quarter turn, and holds up to [`MOST_SLACK`].
    ///
    /// The solver holds the three apart but for a small mix of them: with a slack of 5° and turned 80°, a child in the
    /// corner of all three rests up to 2.5° past `min` or `max` and strays 3° of the 5°, and less nearer the middle. At
    /// rest it's never past `slack` or `turn`.
    LooseHinge { min: f32, max: f32, slack: f32, turn: [f32; 2] },
}

/// Holds two parts together at a point. Each pair is the parent's and then the child's, in the part's own space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Joint {
    pub parent: usize,
    pub child: usize,
    pub anchor: [Vec3; 2],
    /// Unit vectors.
    pub axis: [Vec3; 2],
    /// Unit vectors at right angles to the axes, along each other where the turn about the axis is 0.
    pub reference: [Vec3; 2],
    pub limit: JointLimit,
}

/// What a [`Figure`] is given room for, once.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct FigureRoom {
    /// Places for its parts, 1 to [`MAX_PARTS`], and for its joints, at most [`MAX_JOINTS`].
    pub parts: usize,
    pub joints: usize,
    /// How many of the places for parts, from the first on, have room for [`PartShape::Limbs`]. Each takes about 0.7 KB.
    pub limbs: usize,
    /// Room for this many pairs of parts that come near each other in a step, the ground among them, from 4 on. It's
    /// no limit by itself: pairs share their room with contacts, so a step has more of them wherever contacts are
    /// fewer than [`Self::contacts`] or have under four points each.
    pub pairs: usize,
    /// How many pairs of surfaces may touch. A step that has no room for a pair or a contact leaves it out, and says so.
    pub contacts: usize,
}

impl FigureRoom {
    /// What [`Figure::new`] takes: the places `desc` has, and every part with every other and the ground.
    #[must_use]
    pub fn of(desc: &FigureDesc<'_>) -> Self {
        let parts = desc.parts.len();
        let is_limb = |part: &Option<Part>| matches!(part, Some(Part { shape: PartShape::Limbs(..), .. }));
        Self {
            parts,
            joints: desc.joints.len(),
            limbs: desc.parts.iter().rposition(is_limb).map_or(0, |last| last + 1),
            pairs: (parts * (parts + 1) / 2).max(4),
            // A limb meets the ground on one to three sides and other limbs on one or two. Jolt hands the room out 4 KiB
            // at a time, once for what a step begins with and again for what a swept part runs into, so a small figure
            // needs more than it could fill.
            contacts: (8 * parts).max(64),
        }
    }
}

/// What a [`Figure`] is made of.
#[derive(Clone, Copy, Debug)]
pub struct FigureDesc<'a> {
    /// By place, `None` in an empty one.
    pub parts: &'a [Option<Part>],
    /// As the parts. A joint tells its two by their places.
    pub joints: &'a [Option<Joint>],
    pub friction: f32,
    pub restitution: f32,
    /// How far two shapes may stay inside each other, in metres: what keeps a resting contact from flickering.
    pub overlap: f32,
    /// How fast two that wait until they're clear of each other are moved apart, in m/s, 0 to 10. Two wait that
    /// [`Figure::set_apart`] no longer has, and above 0 those too that are in each other as it starts. With 0 those meet at
    /// once and are thrown apart, and whoever waits is left to move by itself.
    pub parting: f32,
    /// The fastest a part moves, in m/s, and turns, in rad/s.
    pub max_speed: f32,
    pub max_spin: f32,
}

/// How a part stands and moves.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct PartState {
    /// Its middle, within 10 km of the origin. Its place is an `f32`, so keep a figure within some metres of it.
    pub position: Vec3,
    pub rotation: Quat,
    pub velocity: Vec3,
    pub spin: Vec3,
}

impl Default for PartState {
    fn default() -> Self {
        Self { position: Vec3::ZERO, rotation: Quat::IDENTITY, velocity: Vec3::ZERO, spin: Vec3::ZERO }
    }
}

/// A static piece of the ground.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum GroundPiece {
    /// Solid where `normal · p < offset`, `normal` a unit vector.
    Plane {
        normal: Vec3,
        offset: f32,
    },
    Sphere {
        center: Vec3,
        radius: f32,
    },
    /// A segment from `a` to `b`, rounded by `radius`.
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    Box {
        center: Vec3,
        rotation: Quat,
        half_extents: Vec3,
    },
    /// Counter-clockwise from its front. A part whose middle is behind it is lifted out in front, if no triangle is
    /// nearer, it's over this one and no more than 5 cm further behind than the part is thick from its middle. A deeper one
    /// isn't touched.
    Triangle {
        a: Vec3,
        b: Vec3,
        c: Vec3,
    },
}

/// A part that's led: where it is at the end of a step, whatever pushes it. What it touches is pushed by it all the same,
/// but not the ground, nor another part that's led.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Led {
    pub part: usize,
    pub position: Vec3,
    pub rotation: Quat,
}

/// The least [`FigureStep::reach`], and enough where nothing closes in by more in a step: 2.4 m/s at 120 a second.
pub const REACH: f32 = 0.02;

/// The [`FigureStep::reach`] for a step in which nothing moves faster than `fastest`, in m/s: what two such close in by,
/// from [`REACH`] to 0.05 m.
#[must_use]
pub fn reach_for(fastest: f32, seconds: f32) -> f32 {
    (2.0 * fastest * seconds).clamp(REACH, 0.05)
}

/// One step of a [`Figure`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureStep<'a> {
    /// From 1e-7 to 0.1.
    pub seconds: f32,
    pub gravity: Vec3,
    /// How many times the solver goes over the velocities, 2 to 32, and then over what's still apart, at most 32.
    ///
    /// The second is at least 12 while a joint stands more than 3° past its limit as the step begins, since a body's weight
    /// can hold one there against fewer. That's for everybody who hangs together with it, by joints and touches, and for
    /// nobody who lies apart. How they stand decides, and nothing is kept from one step to the next.
    pub velocity_passes: u32,
    pub position_passes: u32,
    /// The parts that are led, by rising number. The others fall.
    pub led: &'a [Led],
    /// How close two surfaces are whose touch the step foresees, from [`REACH`] to 0.2 m: [`reach_for`] gives it.
    ///
    /// Too small, and what closes in by more in a step ends it inside, unless it's so fast that it's swept, and nothing says
    /// so: at 0.02 a blow of 6 m/s drives one person 19 mm into another. Too large, and there's no room for all the contacts, so
    /// the step overflows and has no pushes: six in a heap have 172 at 0.02, 269 at 0.05 and 454 at 0.1.
    pub reach: f32,
}

/// What a part touched.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub enum Met {
    Part(usize),
    Ground,
}

/// How hard a part and another of a higher number pushed each other over a step, or a part and the ground. On the other it's
/// `-push`, at the same place.
///
/// Friction isn't in it, nor a joint's pull, nor what puts places right once the speeds are solved. A hit that only a fast
/// part's sweep found counts from the next step on. A led part and the ground don't push each other at all.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Push {
    pub part: usize,
    pub met: Met,
    /// The sum on `part`, N s.
    pub push: Vec3,
    /// The sum of the sizes, N s. It's also what a part wedged from two sides by one other feels, where `push` is nothing.
    pub impulse: f32,
    /// The middle of it, each point as heavy as its push, with everybody where they stood before the step.
    pub at: Vec3,
}

/// Some of a [`Figure`]'s parts.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PartSet(pub(crate) [u32; MAX_PARTS / 32]);

impl PartSet {
    #[must_use]
    pub fn contains(&self, part: usize) -> bool {
        self.0.get(part / 32).is_some_and(|word| word >> (part % 32) & 1 != 0)
    }

    pub(crate) fn insert(&mut self, part: usize) {
        self.0[part / 32] |= 1 << (part % 32);
    }

    #[must_use]
    pub fn is_empty(&self) -> bool {
        self.0 == [0; MAX_PARTS / 32]
    }

    /// How many.
    #[must_use]
    pub fn len(&self) -> usize {
        self.0.iter().map(|word| word.count_ones() as usize).sum()
    }
}

/// What a step came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FigureWork {
    /// The parts that touch the ground.
    pub touching: PartSet,
    /// Pairs of surfaces that met, the figure's own among them.
    pub contacts: u32,
    /// Its joints, once for each pass over what's still apart that one took.
    pub joint_passes: u32,
    /// Pairs that would have met but waited, since they weren't clear of each other yet.
    pub waiting: u32,
    /// Whether more met than there was room for, and some were left out.
    pub overflowed: bool,
    /// The most of the step's own memory it used, and what there is, in bytes.
    pub memory_used: usize,
    pub memory: usize,
}

/// Why a figure can't be made or moved.
#[derive(Clone, Debug, PartialEq, Eq, thiserror::Error)]
#[non_exhaustive]
pub enum FigureError {
    /// As [`WorldError::Unsupported`](crate::WorldError::Unsupported).
    #[error("{0}")]
    Unsupported(&'static str),
    #[error("a figure's part, joint, state, ground or step isn't finite or is out of its range")]
    Invalid,
    #[error("256 figures are alive")]
    TooMany,
}

/// Parts held together by joints, and the ground they fall on.
pub struct Figure {
    native: NativeFigure,
}

impl Figure {
    /// A figure, standing in no ground. Parts that overlap in `rest` never meet. Allocates all it will ever need. States
    /// are one for each of its places, here and in every other call, and an empty one's isn't read.
    pub fn new(desc: &FigureDesc<'_>, rest: &[PartState]) -> Result<Self, FigureError> {
        Self::with_room(FigureRoom::of(desc), desc, rest)
    }

    /// As [`Self::new`], with more room than `desc` fills.
    pub fn with_room(
        room: FigureRoom,
        desc: &FigureDesc<'_>,
        rest: &[PartState],
    ) -> Result<Self, FigureError> {
        Ok(Self { native: NativeFigure::new(room, desc, rest)? })
    }

    /// Starts it afresh from `states`. `desc` is what it has now, in the same places, though perhaps of other sizes. Two that
    /// are in each other meet as [`FigureDesc::parting`] says.
    pub fn start(&mut self, desc: &FigureDesc<'_>, states: &[PartState]) -> Result<(), FigureError> {
        self.native.start(desc, states)
    }

    /// Other parts and joints, while the rest goes on. A state in `new` puts a part there as if it had just come. One left
    /// at `None` must be the same part as before, and keeps where it is, its contacts and its joints' pulls: only the caller
    /// can say who is new, since two with the same body may swap places. A joint is made anew if it isn't the same as before
    /// or holds a new part. Pairs with a new part never meet if they overlap in `rest`, so each person's own pose goes there,
    /// apart from the others'. A refused one changes nothing.
    pub fn change(
        &mut self,
        desc: &FigureDesc<'_>,
        rest: &[PartState],
        new: &[Option<PartState>],
    ) -> Result<(), FigureError> {
        self.native.change(desc, rest, new)
    }

    /// Gives a part of [`PartShape::Limbs`] other capsules, from the next step on: when it gets thinner, say. No part moves for
    /// it, and all joints and pairs that don't meet stay as they are. It forgets how it pushed whoever it touches. A later
    /// [`Self::change`] has to have it as it is from here on.
    pub fn set_limbs(&mut self, part: usize, first: &Limb, second: Option<&Limb>) -> Result<(), FigureError> {
        self.native.set_limbs(part, first, second)
    }

    /// Moves everybody by `by`, as when the origin moves. Nothing they know of each other is lost. The ground stays where it
    /// is, for the caller to set anew.
    pub fn shift(&mut self, by: Vec3) -> Result<(), FigureError> {
        self.native.shift(by)
    }

    /// All the pairs that don't meet from the next step on, over those that never do: jointed, or overlapping at rest. One
    /// that may meet again, here or because its joint went, waits until it's clear, which is no deeper in each other than
    /// [`FigureDesc::overlap`]: at once it would be thrown apart. A start empties the list, and a [`Self::change`] takes
    /// every pair out that a part came to or went from.
    pub fn set_apart(&mut self, pairs: impl Iterator<Item = [usize; 2]>) -> Result<(), FigureError> {
        self.native.set_apart(pairs)
    }

    /// Holds it to `joints`, those it was made with but for their limits, axes, references and anchors, from the next step
    /// on. No part moves for it. Only a joint that differs from what it holds is made anew, and only that one forgets what
    /// the solver kept for it. Returns how many did. One that isn't right leaves every joint as it was: other parts, another
    /// number of them, or another kind of limit.
    pub fn set_joints(&mut self, joints: &[Option<Joint>]) -> Result<u32, FigureError> {
        self.native.set_joints(joints)
    }

    /// The ground, in place of what it was: at most [`MAX_GROUND_PIECES`]. Nobody forgets how they push each other, nor a piece
    /// that's the same as the one in its place before. So give a piece the place it had: people who hold on to each other
    /// while a prop rolls past would tremble if they had to forget at each tick.
    pub fn set_ground(&mut self, pieces: impl Iterator<Item = GroundPiece>) -> Result<(), FigureError> {
        self.native.set_ground(pieces)
    }

    /// Moves it on. `states` holds the velocity each part begins with, and gets how each part stands and moves after. An
    /// empty place's stays as it was.
    ///
    /// `pushes` is emptied and filled with what pushed in this step, by part and then by what it met. It's empty after a step
    /// that overflowed: Jolt may have kept an old push for a contact it had no room to solve. It grows to one for each pair
    /// that touches, so one with room for [`FigureRoom::contacts`] never allocates.
    pub fn step(
        &mut self,
        step: &FigureStep<'_>,
        states: &mut [PartState],
        pushes: Option<&mut Vec<Push>>,
    ) -> Result<FigureWork, FigureError> {
        self.native.step(step, states, pushes)
    }

    /// What its last step worked on, all its parts being awake. For a test or a bench: it goes over every pair.
    #[must_use]
    pub fn solver_counts(&mut self) -> SolverCounts {
        self.native.counts()
    }
}

impl std::fmt::Debug for Figure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Figure").finish_non_exhaustive()
    }
}
