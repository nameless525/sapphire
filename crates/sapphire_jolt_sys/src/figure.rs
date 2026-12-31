//! `cpp/figure.h`: up to 160 bodies held together by joints and the ground they fall on, in a world of their own.
//!
//! A world made by [`sj_world_create`](crate::sj_world_create) holds one figure. All its room is taken by
//! [`sj_figure_create`]; nothing after it touches the heap. Its parts and joints have places, some of which may stand
//! empty, and everything tells a part or a joint by its place.

use std::ffi::c_void;

use crate::{Place, Status};

/// The most parts a figure has.
pub const MAX_PARTS: usize = 160;
/// The most joints it has.
pub const MAX_JOINTS: usize = 160;
/// [`MAX_PARTS`] bits.
pub const PART_WORDS: usize = 5;
/// [`Part::shape`] and [`Joint::kind`] of an empty place, whose rest isn't read.
pub const NONE: u32 = u32::MAX;
/// The most pieces of ground.
pub const MAX_PIECES: usize = 128;

/// [`Part::shape`] of one that a [`Limb`] has.
pub const SHAPE_LIMB: u32 = 5;

/// One rigid body, its centre of mass at its shape's middle, or anywhere in a limb.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Part {
    /// As [`BodyDesc::size`](crate::BodyDesc::size), each from 0.1 mm to 100 m, but a capsule's half height may be
    /// less, to 0. A limb's are 0.
    pub size: [f32; 3],
    /// [`SHAPE_BOX`](crate::SHAPE_BOX), [`SHAPE_SPHERE`](crate::SHAPE_SPHERE),
    /// [`SHAPE_CAPSULE`](crate::SHAPE_CAPSULE) or [`SHAPE_LIMB`], or [`NONE`].
    pub shape: u32,
    /// kg, above 0.
    pub mass: f32,
    /// kg m² about the part's own axes, each above 0 and together over 1e-6, under which Jolt takes a body for a point.
    pub inertia: [f32; 3],
}

/// One capsule or two, each the hull of two balls: x, y, z in the part's own space, up to 100 m off, and the radius, from
/// 0.1 mm to 100 m. One whose one ball holds the other is that ball.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Limb {
    /// 1 or 2.
    pub count: u32,
    /// With 1 the second's are all 0.
    pub balls: [[[f32; 4]; 2]; 2],
}

/// [`Joint::limit`]: the child turns about its axis and then swings. The swing's rotation vector has a part about the
/// reference and one about axis × reference: the least and greatest of the first, then of the second, each pair either
/// side of 0, then the least and greatest turn about the axis. Between two axes a swing stops at the ellipse through their
/// bounds. A bound under 0.01 is taken for that much.
pub const JOINT_BALL: u32 = 0;
/// [`Joint::limit`]: the least and greatest turn about the axis, and 0s.
pub const JOINT_HINGE: u32 = 1;
/// [`Joint::limit`]: the least and greatest turn about the parent's axis, how far the child's reference may stray toward
/// that axis, either way, above 0 and under a quarter turn, the child's least and greatest turn about its reference, and 0.
/// The child turns about its reference first, strays next and turns about the parent's axis last.
pub const JOINT_LOOSE_HINGE: u32 = 2;

/// Holds two parts together at a point. Anchors, axes and references are in each part's own space, the parent's first.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Joint {
    pub parent: u32,
    pub child: u32,
    /// [`JOINT_BALL`], [`JOINT_HINGE`] or [`JOINT_LOOSE_HINGE`], or [`NONE`].
    pub kind: u32,
    pub anchor: [[f32; 3]; 2],
    /// Unit vectors.
    pub axis: [[f32; 3]; 2],
    /// Unit vectors at right angles to the axes.
    pub reference: [[f32; 3]; 2],
    /// Radians, within ±π.
    pub limit: [f32; 6],
}

/// What a figure is given room for.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FigureRoom {
    /// Places for its parts, 1 to [`MAX_PARTS`].
    pub parts: u32,
    /// Places for its joints, at most [`MAX_JOINTS`].
    pub joints: u32,
    /// How many of the places for parts, from the first on, may have a [`Limb`].
    pub limbs: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct Figure {
    pub parts: *const Part,
    /// As many as the room has, or as many as there are parts if that's fewer. Read where a part is one, and may be null if
    /// none is.
    pub limbs: *const Limb,
    pub joints: *const Joint,
    /// Places, 1 to its room's.
    pub part_count: u32,
    /// Places, at most its room's.
    pub joint_count: u32,
    /// At least 0.
    pub friction: f32,
    /// 0 to 1.
    pub restitution: f32,
    /// Metres two shapes may stay inside each other, at least 0.
    pub overlap: f32,
    /// m/s at which two that are apart until they're clear of each other are moved so, 0 to 10. Above 0, everybody that's
    /// in each other at a start is.
    pub parting: f32,
    /// m/s, above 0 and at most 500.
    pub max_speed: f32,
    /// rad/s, above 0 and at most 15π.
    pub max_spin: f32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct PartState {
    /// Metres, each at most 10,000 either way.
    pub position: [f32; 3],
    /// x, y, z, w: a unit quaternion, its squared length within 1e-3 of 1.
    pub rotation: [f32; 4],
    pub linear: [f32; 3],
    pub angular: [f32; 3],
}

/// [`Piece::values`]: a unit normal and an offset, solid where `normal · p < offset`.
pub const SHAPE_PLANE: u32 = 3;
/// [`Piece::values`]: its corners, counter-clockwise seen from outside. It holds nothing from behind.
pub const SHAPE_TRIANGLE: u32 = 4;

/// A piece of the ground, in the world's space.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Piece {
    pub shape: u32,
    /// A box's middle, rotation (x, y, z, w) and half extents, a sphere's middle and radius, or a capsule's two ends
    /// and radius. [`SHAPE_PLANE`] and [`SHAPE_TRIANGLE`] have theirs.
    pub values: [f32; 10],
}

/// Where a part is at the end of a step, whatever pushes it.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Led {
    pub part: u32,
    pub place: Place,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FigureStep {
    /// Above 0 and at most 0.1.
    pub seconds: f32,
    /// m/s².
    pub gravity: [f32; 3],
    /// 2 to 32.
    pub velocity_passes: u32,
    /// 0 to 32, and at least 12 for everybody who hangs together, by joints and touches, while one joint among them stands
    /// more than 3° past its limit as the step begins.
    pub position_passes: u32,
    /// By rising number of their part. Every other part falls.
    pub led: *const Led,
    pub led_count: u32,
    /// How close two surfaces are whose touch it foresees, 0.02 to 0.2 m.
    pub reach: f32,
}

/// How hard one part was pushed by another of a higher number, or by the ground, over a step. On the other it's the
/// opposite, at the same place.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Push {
    pub part: u32,
    /// A part, or [`NONE`] for the ground.
    pub met: u32,
    /// The sum on `part`, N s, without friction.
    pub push: [f32; 3],
    /// The sum of the sizes, N s.
    pub impulse: f32,
    /// The middle of it, each point as heavy as its push.
    pub at: [f32; 3],
}

/// Is told of each [`Push`] of a step, once for a pair, in no order. It may not call back in.
pub type Tell = extern "C" fn(context: *mut c_void, push: *const Push);

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FigureReport {
    /// The parts that touch the ground, a bit each.
    pub touching: [u32; PART_WORDS],
    /// Pairs of surfaces the solver took, the figure's own among them.
    pub contacts: u32,
    /// As [`StepReport::overflow`](crate::StepReport::overflow).
    pub overflow: u32,
    /// The joints, once for each position pass that one took.
    pub joint_passes: u32,
    /// Pairs that will meet once they're clear of each other, and weren't.
    pub waiting: u32,
    pub temp_peak: u64,
    pub temp_capacity: u64,
}

// `cpp/figure.cpp` holds its own to the same sizes.
const _: () = {
    assert!(size_of::<Part>() == 32);
    assert!(size_of::<Limb>() == 68);
    assert!(size_of::<Joint>() == 108);
    assert!(size_of::<FigureRoom>() == 12);
    assert!(size_of::<Figure>() == 56);
    assert!(size_of::<PartState>() == 52);
    assert!(size_of::<Piece>() == 44);
    assert!(size_of::<Led>() == 32);
    assert!(size_of::<Push>() == 36);
    assert!(size_of::<FigureStep>() == 40);
    assert!(size_of::<FigureReport>() == 56);
    assert!(PART_WORDS * 32 == MAX_PARTS);
};

// The contract is the crate's: a pointer that isn't null points to its type for the call, as many as the counts say. A
// figure's states are one for each of its places, and an empty one's isn't read.
unsafe extern "C" {
    /// Puts a figure in a world that has none, with room left for as many bodies as `room` has places for parts and one
    /// more, the ground. Two parts never meet if a joint holds them together, or if they overlap as they stand in `rest`.
    pub fn sj_figure_create(
        world: u64,
        room: *const FigureRoom,
        figure: *const Figure,
        rest: *const PartState,
    ) -> Status;
    /// Starts it afresh from `states`, and nothing it did before changes what it does next. `figure` has the parts and
    /// joints it has now, in the same places, though perhaps of other sizes.
    pub fn sj_figure_start(world: u64, figure: *const Figure, states: *const PartState) -> Status;
    /// Changes who is in it while the rest goes on. `figure` has as many places as its room has at most. A part with its bit
    /// in `is_new`, [`PART_WORDS`] words, is put there as in `states`, as if it had just come. Any other must be the same as
    /// before, to the bit, and keeps where it is, its contacts and its joints' pulls: `states` isn't read for it. A joint is
    /// made anew if it isn't the same as before or holds a new part. `rest` says which pairs with a new part overlap, and so
    /// never meet.
    pub fn sj_figure_change(
        world: u64,
        figure: *const Figure,
        rest: *const PartState,
        states: *const PartState,
        is_new: *const u32,
    ) -> Status;
    /// Gives a part that's a limb other capsules, from the next step on. It stays where it is, and so do its joints and who
    /// it doesn't meet. It forgets how it pushed whoever it touches.
    pub fn sj_figure_limb(world: u64, part: u32, limb: *const Limb) -> Status;
    /// Moves every part by `by`, 3 values. Nothing they know of each other is lost. The ground stays.
    pub fn sj_figure_shift(world: u64, by: *const f32) -> Status;
    /// All the pairs that don't meet from the next step on, besides those that never do: [`PART_WORDS`] words for each of
    /// the figure's places, with a bit for each part it doesn't meet. A pair counts if either says so. One that may meet
    /// again, here or because its joint went, does so once it's no deeper in each other than [`Figure::overlap`]. A start
    /// empties it, and a change takes out every pair with a part that came or went.
    pub fn sj_figure_apart(world: u64, apart: *const u32) -> Status;
    /// Holds one of its joints to `joint`, the same two parts by the same kind of limit, from the next step on. The parts
    /// stay as they are, and so does all the solver has kept for the other joints. A start makes every joint anew.
    pub fn sj_figure_joint(world: u64, index: u32, joint: *const Joint) -> Status;
    /// The ground, in place of what it was. At most [`MAX_PIECES`]. The parts forget how they pushed a piece that isn't the
    /// same as the one in its place before, and nothing else.
    pub fn sj_figure_ground(world: u64, pieces: *const Piece, count: u32) -> Status;
    /// Moves the figure on. `states` holds each part's velocity to begin with, though a led part's isn't read, and gets
    /// how each part stands and moves after it. An empty place's stays as it was. [`Status::STEP_OVERFLOW`] as in
    /// [`sj_world_step`](crate::sj_world_step), with everything written.
    ///
    /// `tell`, if there is one, hears of every push in this step, and of none if it overflowed. Not in them: friction, the
    /// joints, what puts places right after the speeds, a swept hit in the step it was swept in, and a led part on the ground.
    pub fn sj_figure_step(
        world: u64,
        step: *const FigureStep,
        states: *mut PartState,
        tell: Option<Tell>,
        context: *mut c_void,
        out: *mut FigureReport,
    ) -> Status;
}
