//! A world's rigid bodies in Jolt, owned.

use glam::{DVec3, Quat, Vec3};
use sapphire_colliders::{CollisionGroups, Group, GroupMask};
use sapphire_jolt_sys as sys;
use sapphire_jolt_sys::Status;

use super::{NativeShape, convex, entry};
use crate::rigid::{GRAVITY, MAX_RIGID_SIZE, RigidDesc, RigidLimits, RigidState};
use crate::shape::{Pose, Shape};
use crate::world::BodyEntry;

const _: () = assert!(sys::STATIC_FRICTION == crate::rigid::STATIC_FRICTION);
const _: () = assert!(sys::MAX_SOLID_SIZE == MAX_RIGID_SIZE);

/// The bodies come first, then the characters: a solid's number is its place among them. The handle isn't a pointer, so
/// this moves between threads as it is.
pub(crate) struct NativeSolids {
    world: u64,
    bodies: u32,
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
        let count = limits.bodies.saturating_add(limits.characters);
        let config = sys::WorldConfig {
            max_bodies: count.saturating_add(entries.len() as u32),
            max_body_pairs: limits.pairs,
            max_contact_constraints: limits.contacts,
            gravity: [0.0, -GRAVITY, 0.0],
        };
        let mut world = 0;
        // SAFETY: both pointers are to their types, valid for the call.
        checked(unsafe { sys::sj_world_create(&config, &mut world) })?;
        let made = Self { world, bodies: limits.bodies, moved: vec![sys::Moved::default(); count as usize] };
        // SAFETY: as many entries as the count says, each with a shape its borrow keeps alive for the call.
        checked(unsafe { sys::sj_solids_create(world, count, entries.as_ptr(), entries.len() as u32) })?;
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
        let sys::Convex { size, shape } = convex(&desc.shape);
        self.put(
            number,
            &sys::Solid {
                pose: pose(desc.pose.position.into(), desc.pose.rotation),
                size,
                shape,
                motion: sys::MOTION_DYNAMIC,
                memberships: desc.groups.memberships.bits(),
                // Its own filter says whether it stops a character's move. Here it's the character that moves it, which
                // its character's filter says.
                filter: (desc.groups.filter | Group::Character).bits(),
                mass: desc.mass,
                friction: desc.friction,
                restitution: desc.restitution,
                linear_damping: desc.damping,
                angular_damping: desc.spin_damping,
            },
        )
    }

    /// Without friction: a character's velocity isn't that of its feet, so it would drag what it stands on.
    pub(crate) fn add_character(&mut self, slot: usize, body: &BodyEntry) -> Result<(), Status> {
        let sys::Convex { size, shape } = convex(&body.shape);
        self.put(
            self.bodies + slot as u32,
            &sys::Solid {
                pose: pose(body.position.into(), body.rotation),
                size,
                shape,
                motion: sys::MOTION_KINEMATIC,
                memberships: body.groups.memberships.bits(),
                filter: body.groups.filter.bits(),
                ..sys::Solid::default()
            },
        )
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
        self.remove(self.bodies + slot as u32);
    }

    pub(crate) fn set_character_groups(&mut self, slot: usize, groups: CollisionGroups) {
        let (memberships, filter) = (groups.memberships.bits(), groups.filter.bits());
        // SAFETY: takes no pointer.
        let status =
            unsafe { sys::sj_solids_groups(self.world, self.bodies + slot as u32, memberships, filter) };
        debug_assert_eq!(status, Status::OK);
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
        let velocity = sys::Velocity { linear: velocity.to_array(), angular: [0.0; 3] };
        let (number, pose) = (self.bodies + slot as u32, pose(body.position.into(), body.rotation));
        // SAFETY: both pointers are to their types, valid for the call.
        checked(unsafe { sys::sj_solids_drive(self.world, number, &pose, &velocity) })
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

/// Whether the solver takes a body like this one, moving like this, for a character.
pub(crate) fn takes_character(shape: &Shape, pose: &Pose, velocity: Vec3) -> bool {
    let size = Vec3::from_array(convex(shape).size);
    shape.is_valid()
        && pose.is_valid()
        && size.max_element() <= MAX_RIGID_SIZE
        && pose.position.abs().max_element() <= 1.0e6
        && velocity.is_finite()
        && velocity.length() <= 500.0
}
