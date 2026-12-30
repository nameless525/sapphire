//! A figure's world in Jolt, owned.

use glam::{Quat, Vec3};
use sapphire_jolt_sys as sys;
use sapphire_jolt_sys::Status;

use super::convex;
use crate::dynamics::{
    FigureDesc, FigureError, FigureStep, FigureWork, GroundPiece, Joint, JointLimit, MAX_GROUND_PIECES,
    MAX_PARTS, Part, PartState,
};

const _: () = assert!(MAX_PARTS == sys::MAX_PARTS && MAX_GROUND_PIECES == sys::MAX_PIECES);

/// The handle isn't a pointer, so this moves between threads as it is. A world is used through `&mut` alone, so by one
/// thread at a time.
pub(crate) struct NativeFigure {
    world: u64,
    parts: usize,
    /// What its joints are held to.
    joints: Vec<Joint>,
}

impl Drop for NativeFigure {
    fn drop(&mut self) {
        // SAFETY: takes no pointer.
        let status = unsafe { sys::sj_world_destroy(self.world) };
        debug_assert_eq!(status, Status::OK);
    }
}

pub(crate) fn allocations() -> u64 {
    let mut memory = sys::Memory::default();
    // SAFETY: `memory` is a `Memory`, valid for the call.
    let status = unsafe { sys::sj_memory(&mut memory) };
    debug_assert_eq!(status, Status::OK);
    memory.allocations + memory.reallocations
}

fn checked(status: Status) -> Result<(), FigureError> {
    match status {
        Status::OK => Ok(()),
        Status::TOO_MANY_WORLDS => Err(FigureError::TooMany),
        // The others are of handles, which are this file's own.
        status => {
            debug_assert_eq!(status, Status::INVALID_VALUE);
            Err(FigureError::Invalid)
        }
    }
}

fn joint(from: &Joint) -> sys::Joint {
    let &Joint { parent, child, anchor, axis, reference, limit } = from;
    let (kind, limit) = match limit {
        JointLimit::Ball { swing: [a, b, c, d], twist: [least, most] } => {
            (sys::JOINT_BALL, [a, b, c, d, least, most])
        }
        JointLimit::Hinge { min, max } => (sys::JOINT_HINGE, [min, max, 0.0, 0.0, 0.0, 0.0]),
        JointLimit::LooseHinge { min, max, slack, turn: [least, most] } => {
            (sys::JOINT_LOOSE_HINGE, [min, max, slack, least, most, 0.0])
        }
    };
    // One past any part is as wrong as this is.
    let index = |part: usize| u32::try_from(part).unwrap_or(u32::MAX);
    sys::Joint {
        parent: index(parent),
        child: index(child),
        kind,
        anchor: anchor.map(|v| v.to_array()),
        axis: axis.map(|v| v.to_array()),
        reference: reference.map(|v| v.to_array()),
        limit,
    }
}

/// `desc` as Jolt takes it, valid for `call`, and on the stack: a start allocates nothing.
fn with_figure<R>(
    desc: &FigureDesc<'_>,
    call: impl FnOnce(&sys::Figure) -> Result<R, FigureError>,
) -> Result<R, FigureError> {
    if desc.parts.len() > MAX_PARTS || desc.joints.len() > MAX_PARTS {
        return Err(FigureError::Invalid);
    }
    let mut parts = [sys::Part::default(); MAX_PARTS];
    for (to, &Part { shape, mass, inertia }) in parts.iter_mut().zip(desc.parts) {
        let sys::Convex { size, shape } = convex(&shape);
        *to = sys::Part { size, shape, mass, inertia: inertia.to_array() };
    }
    let mut joints = [sys::Joint::default(); MAX_PARTS];
    for (to, from) in joints.iter_mut().zip(desc.joints) {
        *to = joint(from);
    }
    call(&sys::Figure {
        parts: parts.as_ptr(),
        joints: joints.as_ptr(),
        part_count: desc.parts.len() as u32,
        joint_count: desc.joints.len() as u32,
        friction: desc.friction,
        restitution: desc.restitution,
        overlap: desc.overlap,
        max_speed: desc.max_speed,
        max_spin: desc.max_spin,
    })
}

fn state(from: &PartState) -> sys::PartState {
    sys::PartState {
        position: from.position.to_array(),
        rotation: from.rotation.to_array(),
        linear: from.velocity.to_array(),
        angular: from.spin.to_array(),
    }
}

/// `count` states as Jolt takes them, or an error for another number.
fn states(from: &[PartState], count: usize) -> Result<[sys::PartState; MAX_PARTS], FigureError> {
    if from.len() != count {
        return Err(FigureError::Invalid);
    }
    let mut to = [sys::PartState::default(); MAX_PARTS];
    for (to, from) in to.iter_mut().zip(from) {
        *to = state(from);
    }
    Ok(to)
}

fn piece(from: &GroundPiece) -> sys::Piece {
    let mut values = [0.0; 10];
    let mut put = |parts: &[&[f32]]| {
        let mut at = 0;
        for part in parts {
            values[at..at + part.len()].copy_from_slice(part);
            at += part.len();
        }
    };
    let shape = match *from {
        GroundPiece::Plane { normal, offset } => {
            put(&[&normal.to_array(), &[offset]]);
            sys::SHAPE_PLANE
        }
        GroundPiece::Sphere { center, radius } => {
            put(&[&center.to_array(), &[radius]]);
            sys::SHAPE_SPHERE
        }
        GroundPiece::Capsule { a, b, radius } => {
            put(&[&a.to_array(), &b.to_array(), &[radius]]);
            sys::SHAPE_CAPSULE
        }
        GroundPiece::Box { center, rotation, half_extents } => {
            put(&[&center.to_array(), &rotation.to_array(), &half_extents.to_array()]);
            sys::SHAPE_BOX
        }
        GroundPiece::Triangle { a, b, c } => {
            put(&[&a.to_array(), &b.to_array(), &c.to_array()]);
            sys::SHAPE_TRIANGLE
        }
    };
    sys::Piece { shape, values }
}

impl NativeFigure {
    pub(crate) fn new(desc: &FigureDesc<'_>, rest: &[PartState]) -> Result<Self, FigureError> {
        super::start().map_err(FigureError::Unsupported)?;
        let parts = desc.parts.len();
        let rest = states(rest, parts)?;
        with_figure(desc, |figure| {
            let count = parts as u32;
            let config = sys::WorldConfig {
                max_bodies: count + 1,
                // Every part with every other and the ground.
                max_body_pairs: (count * (count + 1) / 2).max(4),
                // A limb meets the ground on one to three sides and other limbs on one or two: past this some are
                // left out, and the step says so. Jolt hands the room out 4 KiB at a time, once for what a step begins with
                // and again for what a swept part runs into, so a small figure needs more than it could fill.
                max_contact_constraints: (8 * count).max(64),
                gravity: [0.0; 3],
            };
            let mut world = 0;
            // SAFETY: both pointers are to their types, valid for the call.
            checked(unsafe { sys::sj_world_create(&config, &mut world) })?;
            let made = Self { world, parts, joints: desc.joints.to_vec() };
            // SAFETY: `with_figure` points it to as many parts and joints as it says, and `rest` holds a state for each.
            checked(unsafe { sys::sj_figure_create(world, figure, rest.as_ptr()) })?;
            Ok(made)
        })
    }

    pub(crate) fn start(&mut self, desc: &FigureDesc<'_>, from: &[PartState]) -> Result<(), FigureError> {
        if (desc.parts.len(), desc.joints.len()) != (self.parts, self.joints.len()) {
            return Err(FigureError::Invalid);
        }
        let states = states(from, self.parts)?;
        with_figure(desc, |figure| {
            // SAFETY: as in `new`.
            checked(unsafe { sys::sj_figure_start(self.world, figure, states.as_ptr()) })
        })?;
        self.joints.copy_from_slice(desc.joints);
        Ok(())
    }

    pub(crate) fn set_joints(&mut self, joints: &[Joint]) -> Result<u32, FigureError> {
        if joints.len() != self.joints.len() {
            return Err(FigureError::Invalid);
        }
        let mut made = 0;
        for (index, to) in joints.iter().enumerate() {
            if self.joints[index] == *to {
                continue;
            }
            if let Err(error) = self.set_joint(index, to) {
                // Those before it go back to what they were.
                for (index, to) in joints.iter().enumerate().take(index) {
                    let before = self.joints[index];
                    if before != *to {
                        let back = self.set_joint(index, &before);
                        debug_assert_eq!(back, Ok(()));
                    }
                }
                return Err(error);
            }
            made += 1;
        }
        self.joints.copy_from_slice(joints);
        Ok(made)
    }

    fn set_joint(&mut self, index: usize, to: &Joint) -> Result<(), FigureError> {
        // SAFETY: a `Joint`, valid for the call.
        checked(unsafe { sys::sj_figure_joint(self.world, index as u32, &joint(to)) })
    }

    pub(crate) fn set_ground(&mut self, from: impl Iterator<Item = GroundPiece>) -> Result<(), FigureError> {
        let mut pieces = [sys::Piece::default(); MAX_GROUND_PIECES];
        let mut count = 0;
        for from in from {
            *pieces.get_mut(count).ok_or(FigureError::Invalid)? = piece(&from);
            count += 1;
        }
        // SAFETY: as many pieces as the count says, valid for the call.
        checked(unsafe { sys::sj_figure_ground(self.world, pieces.as_ptr(), count as u32) })
    }

    pub(crate) fn step(
        &mut self,
        step: &FigureStep,
        parts: &mut [PartState],
    ) -> Result<FigureWork, FigureError> {
        let mut states = states(parts, self.parts)?;
        let (position, rotation) = step.hold.unwrap_or((Vec3::ZERO, Quat::IDENTITY));
        let request = sys::FigureStep {
            seconds: step.seconds,
            gravity: step.gravity.to_array(),
            velocity_passes: step.velocity_passes,
            position_passes: step.position_passes,
            hold: u32::from(step.hold.is_some()),
            place: sys::Place { position: position.to_array(), rotation: rotation.to_array() },
        };
        let mut report = sys::FigureReport::default();
        // SAFETY: `states` holds one for each part and more, and all three are valid for the call.
        match unsafe { sys::sj_figure_step(self.world, &request, states.as_mut_ptr(), &mut report) } {
            // It ran, and says what it left out.
            Status::STEP_OVERFLOW => {}
            status => checked(status)?,
        }
        for (to, from) in parts.iter_mut().zip(&states) {
            *to = PartState {
                position: Vec3::from_array(from.position),
                rotation: Quat::from_array(from.rotation),
                velocity: Vec3::from_array(from.linear),
                spin: Vec3::from_array(from.angular),
            };
        }
        Ok(FigureWork {
            touching: report.touching,
            contacts: report.contacts,
            overflowed: report.overflow != 0,
            memory_used: report.temp_peak as usize,
            memory: report.temp_capacity as usize,
        })
    }
}
