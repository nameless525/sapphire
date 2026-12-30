//! Bodies that fall: a [`Figure`] of up to [`MAX_PARTS`] parts held together by joints, which is what a ragdoll is, on
//! a ground of [`GroundPiece`]s, in a world of its own.
//!
//! It's for presentation. A [`PhysicsWorld`](crate::PhysicsWorld) and a figure know nothing of each other, and nothing
//! in the simulation may read one.
//!
//! - **It solves** contacts, joints and their limits, in fixed steps the caller asks for ([`Figure::step`]). Parts meet
//!   the ground and each other, but not a part they're jointed to, nor one they overlap in the pose they're made in.
//! - **It doesn't** damp, drive or put anything to sleep. The caller has every part's velocity between steps, and
//!   changes it as it likes.
//! - **Nothing allocates** after [`Figure::new`] (rule R6): not a start, new ground, new limits or a step.
//! - **The same calls give the same bits**, per architecture, whatever the figure did before its last start.
//! - A figure may move between threads. Making one starts Jolt, as a world does.

use glam::{Quat, Vec3};

use crate::native::figure::NativeFigure;
use crate::shape::Shape;

/// The most parts a [`Figure`] has.
pub const MAX_PARTS: usize = 32;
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

/// One rigid body, its centre of mass at its shape's middle.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Part {
    /// A capsule's half height may be 0.
    pub shape: Shape,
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

/// What a [`Figure`] is made of.
#[derive(Clone, Copy, Debug)]
pub struct FigureDesc<'a> {
    pub parts: &'a [Part],
    pub joints: &'a [Joint],
    pub friction: f32,
    pub restitution: f32,
    /// How far two shapes may stay inside each other, in metres: what keeps a resting contact from flickering.
    pub overlap: f32,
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

/// One step of a [`Figure`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureStep {
    /// From 1e-7 to 0.1.
    pub seconds: f32,
    pub gravity: Vec3,
    /// How many times the solver goes over the velocities, 2 to 32, and then over what's still apart, at most 32.
    pub velocity_passes: u32,
    pub position_passes: u32,
    /// Where the first part is at the end of the step, whatever pushes it, or `None` for one that falls.
    pub hold: Option<(Vec3, Quat)>,
}

/// What a step came to.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FigureWork {
    /// The parts that touch the ground, a bit each.
    pub touching: u32,
    /// Pairs of surfaces that met, the figure's own among them.
    pub contacts: u32,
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
    /// A figure, standing in no ground. Parts that overlap in `rest` never meet. Allocates all it will ever need.
    pub fn new(desc: &FigureDesc<'_>, rest: &[PartState]) -> Result<Self, FigureError> {
        Ok(Self { native: NativeFigure::new(desc, rest)? })
    }

    /// Starts it afresh from `states`. `desc` is what it was made with, though perhaps of other sizes.
    pub fn start(&mut self, desc: &FigureDesc<'_>, states: &[PartState]) -> Result<(), FigureError> {
        self.native.start(desc, states)
    }

    /// Holds it to `joints`, those it was made with but for their limits, axes, references and anchors, from the next step
    /// on. No part moves for it. Only a joint that differs from what it holds is made anew, and only that one forgets what
    /// the solver kept for it. Returns how many did. One that isn't right leaves every joint as it was: other parts, another
    /// number of them, or another kind of limit.
    pub fn set_joints(&mut self, joints: &[Joint]) -> Result<u32, FigureError> {
        self.native.set_joints(joints)
    }

    /// The ground, in place of what it was: at most [`MAX_GROUND_PIECES`].
    pub fn set_ground(&mut self, pieces: impl Iterator<Item = GroundPiece>) -> Result<(), FigureError> {
        self.native.set_ground(pieces)
    }

    /// Moves it on. `states` holds the velocity each part begins with, and gets how each part stands and moves after.
    pub fn step(&mut self, step: &FigureStep, states: &mut [PartState]) -> Result<FigureWork, FigureError> {
        self.native.step(step, states)
    }
}

impl std::fmt::Debug for Figure {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.debug_struct("Figure").finish_non_exhaustive()
    }
}
