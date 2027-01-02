//! `cpp/solids.h`: numbered bodies that fall, are moved by the caller and stand on static shapes, each with groups, in a
//! world of their own.
//!
//! A world made by [`sj_world_create`](crate::sj_world_create) takes all its room in [`sj_solids_create`]. Nothing after
//! it touches the heap but [`sj_solids_static`], if it lets go of the last hold on a shape.
//! [`sj_world_step`](crate::sj_world_step) steps it.

use crate::{Entry, Pose, Status, Velocity};

/// [`Solid::motion`]: it goes where [`sj_solids_drive`] says, whatever is in its way.
pub const MOTION_KINEMATIC: u32 = 2;

/// [`Solid::shape`]: `size` is half its height, along y, then its radius and 0. A kinematic one pushes level. What's under it
/// goes aside, and so does what's against something that it doesn't push itself.
pub const SHAPE_CYLINDER: u32 = 5;

/// [`Solid::shape`] of one of several parts, whose `size` is 0: [`sj_solids_put_parts`] has them.
pub const SHAPE_PARTS: u32 = 6;

/// The most parts of a solid.
pub const MAX_SOLID_PARTS: usize = 8;

/// The friction of every static, whose restitution is 0.
pub const STATIC_FRICTION: f32 = 0.5;

/// m, each of [`Solid::size`].
pub const MAX_SOLID_SIZE: f32 = 100.0;

/// What a solid is made of and where it goes in.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Solid {
    /// As [`sj_solids_drive`] takes it.
    pub pose: Pose,
    /// As [`BodyDesc::size`](crate::BodyDesc::size), and none over [`MAX_SOLID_SIZE`].
    pub size: [f32; 3],
    /// [`SHAPE_BOX`](crate::SHAPE_BOX), [`SHAPE_SPHERE`](crate::SHAPE_SPHERE),
    /// [`SHAPE_CAPSULE`](crate::SHAPE_CAPSULE) or [`SHAPE_CYLINDER`].
    pub shape: u32,
    /// [`MOTION_DYNAMIC`](crate::MOTION_DYNAMIC) or [`MOTION_KINEMATIC`].
    pub motion: u32,
    /// Two solids meet if each has a membership in the other's filter. A static has every group in its filter.
    pub memberships: u32,
    pub filter: u32,
    /// kg, 0.1 to 1,000,000, spread evenly through the shape. 0 for a kinematic one.
    pub mass: f32,
    /// 0 to 100. Of two that touch it's the geometric mean.
    pub friction: f32,
    /// 0 to 1. Of two that touch it's the larger.
    pub restitution: f32,
    /// The share of its speed a dynamic one loses in a second, 0 to 100.
    pub linear_damping: f32,
    pub angular_damping: f32,
}

/// One of a solid's parts. They hold together and never meet each other.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct SolidPart {
    /// m, of its middle, in the solid's own space.
    pub position: [f32; 3],
    /// As [`Pose::rotation`], its squared length within 1e-3 of 1.
    pub rotation: [f32; 4],
    /// As [`Solid::size`].
    pub size: [f32; 3],
    /// [`SHAPE_BOX`](crate::SHAPE_BOX), [`SHAPE_SPHERE`](crate::SHAPE_SPHERE) or
    /// [`SHAPE_CAPSULE`](crate::SHAPE_CAPSULE).
    pub shape: u32,
    /// How much of the solid's mass it has, against the others' shares: 0 to 1,000,000. 0 for every part, and each has as
    /// much as it has volume, so what two of them share counts twice. It's 0 for all of them or for none.
    pub share: f32,
}

/// The solids a world will hold, and how its bodies are numbered: those that fall from 0, the statics from
/// `first_static`, and then the solids that are only ever driven. What a step gives depends on the numbers, and so on
/// `falling` only if `first_static` does, and not on `driven` or `wholes`.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Room {
    /// At least 1. A kinematic one may be among them.
    pub falling: u32,
    /// At least `falling`. What's between them costs room and is no body's number.
    pub first_static: u32,
    /// Kinematic ones.
    pub driven: u32,
    /// At most `falling`: how many of those that fall may be of several parts at once.
    pub wholes: u32,
}

/// How a dynamic solid stands and moves.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Moved {
    pub pose: Pose,
    pub velocity: Velocity,
    pub number: u32,
    /// 1, or 0 for one that has gone to sleep.
    pub awake: u32,
}

// `cpp/solids.cpp` holds its own to the same sizes.
const _: () = {
    assert!(size_of::<Solid>() == 88);
    assert!(size_of::<Moved>() == 72);
    assert!(size_of::<Room>() == 16);
    assert!(size_of::<SolidPart>() == 48);
};

// The contract is the crate's: a pointer that isn't null points to its type for the call, as many as the counts say, and
// an impulse, a point and a middle to three numbers.
unsafe extern "C" {
    /// Makes that room in a world with no bodies, and puts in the statics, in their order. A world whose `max_bodies` is
    /// less than `first_static`, the statics and the driven together is [`Status::WORLD_FULL`].
    pub fn sj_solids_create(
        world: u64,
        room: *const Room,
        statics: *const Entry,
        static_count: u32,
    ) -> Status;
    /// Puts another static in the place of one, by its place among them, and wakes what's near either.
    pub fn sj_solids_static(world: u64, number: u32, entry: *const Entry) -> Status;
    /// [`Status::OK`] if [`sj_solids_put`] takes this solid, given room for it, and otherwise what it would say. Needs no
    /// world.
    pub fn sj_solid_check(solid: *const Solid) -> Status;
    /// Puts a solid in, awake if it's dynamic and still if it isn't. [`Status::TAKEN`] if there's one of that number, and
    /// [`Status::BAD_BODY`] if there's no room of that number, or it's for a driven one and this is dynamic.
    pub fn sj_solids_put(world: u64, number: u32, solid: *const Solid) -> Status;
    /// [`sj_solid_check`] for a dynamic solid of 2 to [`MAX_SOLID_PARTS`] parts, none of which reaches further than
    /// [`MAX_SOLID_SIZE`] from the solid's place along any of its axes. Its own shape is [`SHAPE_PARTS`]. Where it is, here
    /// and in all that follows, is where its own space begins, wherever in it its mass lies, and `middle`, in that space,
    /// is the middle of its mass. Its velocity is that of its middle, as it is for a solid of one shape. A kinematic
    /// cylinder pushes it wherever it touches it, not level or aside.
    pub fn sj_solid_check_parts(
        solid: *const Solid,
        parts: *const SolidPart,
        count: u32,
        middle: *mut f32,
    ) -> Status;
    /// Puts one in. [`Status::WORLD_FULL`] if as many as the room's `wholes` are in, and otherwise as
    /// [`sj_solids_put`].
    pub fn sj_solids_put_parts(
        world: u64,
        number: u32,
        solid: *const Solid,
        parts: *const SolidPart,
        count: u32,
    ) -> Status;
    /// Takes one out, and wakes what's near it.
    pub fn sj_solids_take(world: u64, number: u32) -> Status;
    /// Changes what a solid is in and what it meets, and wakes what's near it.
    pub fn sj_solids_groups(world: u64, number: u32, memberships: u32, filter: u32) -> Status;
    /// Changes a dynamic solid's velocity as a blow at `point` does, and wakes it. In N s, and in the world.
    pub fn sj_solids_push(world: u64, number: u32, impulse: *const f32, point: *const f64) -> Status;
    /// Puts a kinematic solid at a pose, to move on from there at a velocity until it's driven again. One that's driven
    /// to where it already is at no velocity is at rest: what lies on it may sleep. The pose's squared length may be off
    /// by 1e-3.
    pub fn sj_solids_drive(world: u64, number: u32, pose: *const Pose, velocity: *const Velocity) -> Status;
    /// Every dynamic solid that's awake, or has been since this was last called, in the order of their numbers.
    /// `capacity` must be as many as the world has room for, whatever comes.
    pub fn sj_solids_moved(world: u64, out: *mut Moved, capacity: u32, out_count: *mut u32) -> Status;
}
