//! A world's rigid bodies in Jolt, owned.

use glam::{DVec3, Quat, Vec3};
use sapphire_colliders::{CollisionGroups, Group, GroupMask};
use sapphire_jolt_sys as sys;
use sapphire_jolt_sys::Status;

use super::{NativeShape, convex, entry};
use crate::rigid::{
    GRAVITY, MAX_RIGID_BODIES, MAX_RIGID_PARTS, MAX_RIGID_SIZE, RigidDesc, RigidLimits, RigidPart,
    RigidParts, RigidState,
};
use crate::shape::{Pose, Shape};
use crate::stats::SolverCounts;
use crate::world::BodyEntry;

const _: () = assert!(sys::STATIC_FRICTION == crate::rigid::STATIC_FRICTION);
const _: () = assert!(sys::MAX_SOLID_SIZE == MAX_RIGID_SIZE);
const _: () = assert!(sys::MAX_SOLID_PARTS == MAX_RIGID_PARTS);

/// The first number that's no rigid body's.
const FIRST_STATIC: u32 = MAX_RIGID_BODIES;

/// What a light body meets of a character. No other solid may be in it.
const KICKS: GroupMask = GroupMask::mark(GroupMask::MARKS - 1);

fn without_kicks(groups: GroupMask) -> u32 {
    groups.bits() & !KICKS.bits()
}

/// The handle isn't a pointer, so this moves between threads as it is.
///
/// # Numbers
///
/// What a step gives depends on the solver's numbers. So they depend on what's in the world and not on the room it was made
/// with: a body's is its own, the statics' begin at [`FIRST_STATIC`], and two for each character come after them.
///
/// # A character is two solids
///
/// Its own shape is what a heavy body meets, since that's what moves over the body's edges. A capsule is no good for a light
/// one: its round foot touches a crate of 40 cm no lower than 30 cm up, over the crate's middle, so at a run the crate
/// turned right over and hopped 27 cm, and one of 20 cm was pressed 2 cm into the ground. An upright cylinder around it
/// pushes a crate all along its side, and the crate slides. But a cylinder's foot is in a heavy crate whose edge the capsule
/// comes down beside, and throws 300 kg aside at 3 m/s.
pub(crate) struct NativeSolids {
    world: u64,
    first_character: u32,
    /// Room for every solid, for [`Self::read_moved`].
    moved: Vec<sys::Moved>,
}

impl Drop for NativeSolids {
    fn drop(&mut self) {
        // SAFETY: takes no pointer.
        let status = unsafe { sys::sj_world_destroy(self.world) };
        debug_assert_eq!(status, Status::OK);
    }
}

fn pose(position: DVec3, rotation: Quat) -> sys::Pose {
    sys::Pose { position: position.to_array(), rotation: rotation.to_array() }
}

fn checked(status: Status) -> Result<(), Status> {
    if status == Status::OK { Ok(()) } else { Err(status) }
}

impl NativeSolids {
    /// The statics in the order [`Self::set_static`] numbers them.
    pub(crate) fn new<'a>(
        limits: &RigidLimits,
        statics: impl Iterator<Item = (&'a NativeShape, &'a Pose, GroupMask)>,
    ) -> Result<Self, Status> {
        let entries: Vec<sys::Entry> = statics.map(entry).collect();
        let driven = limits.characters.saturating_mul(2);
        // None has fewer than two parts.
        let wholes = limits.bodies.min(limits.parts / 2);
        let room = sys::Room { falling: limits.bodies, first_static: FIRST_STATIC, driven, wholes };
        let first_character = FIRST_STATIC.saturating_add(entries.len() as u32);
        let config = sys::WorldConfig {
            max_bodies: first_character.saturating_add(driven),
            max_body_pairs: limits.pairs,
            max_contact_constraints: limits.contacts,
            gravity: [0.0, -GRAVITY, 0.0],
        };
        let mut world = 0;
        // SAFETY: both pointers are to their types, valid for the call.
        checked(unsafe { sys::sj_world_create(&config, &mut world) })?;
        let made = Self {
            world,
            first_character,
            moved: vec![sys::Moved::default(); limits.bodies as usize + driven as usize],
        };
        // SAFETY: a room, and as many entries as the count says, each with a shape its borrow keeps alive for the call.
        checked(unsafe { sys::sj_solids_create(world, &room, entries.as_ptr(), entries.len() as u32) })?;
        Ok(made)
    }

    pub(crate) fn set_static(
        &mut self,
        number: usize,
        shape: &NativeShape,
        pose: &Pose,
        memberships: GroupMask,
    ) -> Result<(), Status> {
        // SAFETY: the entry is one, valid for the call, with a shape its borrow keeps alive.
        checked(unsafe {
            sys::sj_solids_static(self.world, number as u32, &entry((shape, pose, memberships)))
        })
    }

    pub(crate) fn add(&mut self, number: u32, desc: &RigidDesc) -> Result<(), Status> {
        let Some(parts) = several(&desc.parts) else { return self.put(number, &solid(desc)) };
        // SAFETY: a `Solid`, and as many parts as the count says, all valid for the call.
        checked(unsafe {
            sys::sj_solids_put_parts(
                self.world,
                number,
                &solid(desc),
                parts.as_ptr(),
                desc.parts.len() as u32,
            )
        })
    }

    /// The numbers of the solids a character is: its own shape, and the one that kicks.
    fn character(&self, slot: usize) -> [u32; 2] {
        let first = self.first_character + 2 * slot as u32;
        [first, first + 1]
    }

    /// Without friction: a character's velocity isn't that of its feet, so it would drag what it stands on.
    pub(crate) fn add_character(&mut self, slot: usize, body: &BodyEntry) -> Result<(), Status> {
        let own = convex(&body.shape);
        for ((number, (memberships, filter)), sys::Convex { size, shape }) in
            self.character(slot).into_iter().zip(character_groups(body.groups)).zip([own, kicker(own)])
        {
            self.put(
                number,
                &sys::Solid {
                    pose: pose(body.position.into(), body.rotation),
                    size,
                    shape,
                    motion: sys::MOTION_KINEMATIC,
                    memberships,
                    filter,
                    ..sys::Solid::default()
                },
            )?;
        }
        Ok(())
    }

    fn put(&mut self, number: u32, solid: &sys::Solid) -> Result<(), Status> {
        // SAFETY: `solid` is a `Solid`, valid for the call.
        checked(unsafe { sys::sj_solids_put(self.world, number, solid) })
    }

    pub(crate) fn remove(&mut self, number: u32) {
        // SAFETY: takes no pointer.
        let status = unsafe { sys::sj_solids_take(self.world, number) };
        debug_assert_eq!(status, Status::OK);
    }

    pub(crate) fn remove_character(&mut self, slot: usize) {
        for number in self.character(slot) {
            self.remove(number);
        }
    }

    pub(crate) fn set_character_groups(&mut self, slot: usize, groups: CollisionGroups) {
        for (number, (memberships, filter)) in self.character(slot).into_iter().zip(character_groups(groups))
        {
            // SAFETY: takes no pointer.
            let status = unsafe { sys::sj_solids_groups(self.world, number, memberships, filter) };
            debug_assert_eq!(status, Status::OK);
        }
    }

    pub(crate) fn push(&mut self, number: u32, impulse: Vec3, point: DVec3) -> Result<(), Status> {
        let (impulse, point) = (impulse.to_array(), point.to_array());
        // SAFETY: both are three numbers, valid for the call.
        checked(unsafe { sys::sj_solids_push(self.world, number, impulse.as_ptr(), point.as_ptr()) })
    }

    pub(crate) fn drive_character(
        &mut self,
        slot: usize,
        body: &BodyEntry,
        velocity: Vec3,
    ) -> Result<(), Status> {
        // Its next move stops at a heavy body, and the solver, which goes first, doesn't know that: a character that ended
        // a step just short of a crate would run into it there with no mass of its own to stop it.
        let pose = pose(body.position.into(), body.rotation);
        for (number, velocity) in self.character(slot).into_iter().zip([Vec3::ZERO, velocity]) {
            let velocity = sys::Velocity { linear: velocity.to_array(), angular: [0.0; 3] };
            // SAFETY: both pointers are to their types, valid for the call.
            checked(unsafe { sys::sj_solids_drive(self.world, number, &pose, &velocity) })?;
        }
        Ok(())
    }

    /// Whether every contact fitted.
    pub(crate) fn step(&mut self, seconds: f32) -> Result<bool, Status> {
        let mut report = sys::StepReport::default();
        // SAFETY: the report is one, valid for the call.
        match unsafe { sys::sj_world_step(self.world, seconds, &mut report) } {
            Status::OK => Ok(true),
            Status::STEP_OVERFLOW => Ok(false),
            status => Err(status),
        }
    }

    pub(crate) fn counts(&self) -> SolverCounts {
        super::counts(self.world)
    }

    /// Hands `each` the bodies that are awake or have been since this was last called, in the order of their numbers.
    pub(crate) fn read_moved(&mut self, mut each: impl FnMut(u32, RigidState)) {
        let mut count = 0;
        // SAFETY: there's room for as many as the capacity says, and the count is a `u32`, both valid for the call.
        let status = unsafe {
            sys::sj_solids_moved(self.world, self.moved.as_mut_ptr(), self.moved.len() as u32, &mut count)
        };
        debug_assert_eq!(status, Status::OK);
        for moved in &self.moved[..count as usize] {
            each(
                moved.number,
                RigidState {
                    position: moved.pose.position.into(),
                    rotation: Quat::from_array(moved.pose.rotation),
                    velocity: moved.velocity.linear.into(),
                    spin: moved.velocity.angular.into(),
                    awake: moved.awake != 0,
                },
            );
        }
    }
}

/// A body's parts as the solver takes them, where it has several. Past their count they say nothing.
fn several(parts: &RigidParts) -> Option<[sys::SolidPart; MAX_RIGID_PARTS]> {
    let mut all = [sys::SolidPart::default(); MAX_RIGID_PARTS];
    for (to, &RigidPart { shape, pose, share }) in all.iter_mut().zip(parts.iter()) {
        let sys::Convex { size, shape } = convex(&shape);
        let (position, rotation) = (pose.position.to_array(), pose.rotation.to_array());
        *to = sys::SolidPart { position, rotation, size, shape, share };
    }
    (parts.len() > 1).then_some(all)
}

fn solid(desc: &RigidDesc) -> sys::Solid {
    let sys::Convex { size, shape } = match &desc.parts[..] {
        [only] => convex(&only.shape),
        _ => sys::Convex { size: [0.0; 3], shape: sys::SHAPE_PARTS },
    };
    let filter = without_kicks(desc.groups.filter);
    let heavy = desc.groups.filter.intersects(Group::Character.mask());
    sys::Solid {
        pose: pose(desc.pose.position.into(), desc.pose.rotation),
        size,
        shape,
        motion: sys::MOTION_DYNAMIC,
        memberships: without_kicks(desc.groups.memberships),
        filter: if heavy { filter } else { filter | KICKS.bits() },
        mass: desc.mass,
        friction: desc.friction,
        restitution: desc.restitution,
        linear_damping: desc.damping,
        angular_damping: desc.spin_damping,
    }
}

/// The memberships and the filter of each solid of a character.
fn character_groups(groups: CollisionGroups) -> [(u32, u32); 2] {
    let character = groups.memberships.intersects(Group::Character.mask());
    let kicks = if character { KICKS } else { GroupMask::NONE };
    let filter = groups.filter.bits();
    [(without_kicks(groups.memberships), filter), (kicks.bits(), filter)]
}

/// The upright cylinder around a capsule, and any other shape itself.
fn kicker(own: sys::Convex) -> sys::Convex {
    let [half_height, radius, _] = own.size;
    match own.shape {
        sys::SHAPE_CAPSULE => {
            sys::Convex { size: [half_height + radius, radius, 0.0], shape: sys::SHAPE_CYLINDER }
        }
        _ => own,
    }
}

/// The middle of a body's mass in its own space, if it's one that the solver takes, given room for it.
pub(crate) fn middle_of(desc: &RigidDesc) -> Option<Vec3> {
    super::start().ok()?;
    let mut middle = [0.0; 3];
    let status = match several(&desc.parts) {
        // SAFETY: a `Solid`, valid for the call.
        None => unsafe { sys::sj_solid_check(&solid(desc)) },
        // SAFETY: a `Solid`, as many parts as the count says and three numbers, all valid for the call.
        Some(parts) => unsafe {
            sys::sj_solid_check_parts(
                &solid(desc),
                parts.as_ptr(),
                desc.parts.len() as u32,
                middle.as_mut_ptr(),
            )
        },
    };
    (status == Status::OK).then_some(middle.into())
}

/// Whether the solver takes a body like this one, moving like this, for a character.
pub(crate) fn takes_character(shape: &Shape, pose: &Pose, velocity: Vec3) -> bool {
    let size = Vec3::from_array(kicker(convex(shape)).size);
    shape.is_valid()
        && pose.is_valid()
        && size.max_element() <= MAX_RIGID_SIZE
        && pose.position.abs().max_element() <= 1.0e6
        && velocity.is_finite()
        && velocity.length() <= 500.0
}
