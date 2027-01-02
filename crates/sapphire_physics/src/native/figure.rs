//! A figure's world in Jolt, owned.

use std::ffi::c_void;

use glam::{Quat, Vec3};
use sapphire_jolt_sys as sys;
use sapphire_jolt_sys::Status;

use super::convex;
use crate::dynamics::{
    Ball, FigureDesc, FigureError, FigureRoom, FigureStep, FigureWork, GroundPiece, Joint, JointLimit, Led,
    Limb, MAX_GROUND_PIECES, MAX_JOINTS, MAX_PARTS, Met, Part, PartSet, PartShape, PartState, Push,
};
use crate::stats::SolverCounts;

const _: () = assert!(
    MAX_PARTS == sys::MAX_PARTS && MAX_JOINTS == sys::MAX_JOINTS && MAX_GROUND_PIECES == sys::MAX_PIECES
);

/// The handle isn't a pointer, so this moves between threads as it is. A world is used through `&mut` alone, so by one
/// thread at a time.
pub(crate) struct NativeFigure {
    world: u64,
    /// What its joints are held to.
    joints: Vec<Option<Joint>>,
    /// How many places it has for parts, filled or empty.
    places: usize,
    given: Given,
}

/// What the calls hand to Jolt, in lists with room for all the figure's places, so that no call allocates and none puts
/// 160 parts on the stack.
struct Given {
    room: FigureRoom,
    parts: Vec<sys::Part>,
    /// For the places that have room for them.
    limbs: Vec<sys::Limb>,
    joints: Vec<sys::Joint>,
    states: Vec<sys::PartState>,
    led: Vec<sys::Led>,
    /// Who comes in a change, one for each place.
    new: Vec<sys::PartState>,
    /// Who doesn't meet whom, [`sys::PART_WORDS`] words for each place.
    apart: Vec<u32>,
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

fn part(from: &Option<Part>) -> sys::Part {
    let Some(Part { shape, mass, inertia }) = from else {
        return sys::Part { shape: sys::NONE, ..sys::Part::default() };
    };
    let sys::Convex { size, shape } = match shape {
        PartShape::Middle(shape) => convex(shape),
        PartShape::Limbs(..) => sys::Convex { size: [0.0; 3], shape: sys::SHAPE_LIMB },
    };
    sys::Part { size, shape, mass: *mass, inertia: inertia.to_array() }
}

fn limbs(first: &Limb, second: Option<&Limb>) -> sys::Limb {
    let balls = |limb: &Limb| limb.map(|Ball { center, radius }| center.extend(radius).to_array());
    sys::Limb {
        count: 1 + u32::from(second.is_some()),
        balls: [balls(first), second.map_or([[0.0; 4]; 2], balls)],
    }
}

fn led(from: &Led) -> sys::Led {
    let place = sys::Place { position: from.position.to_array(), rotation: from.rotation.to_array() };
    // One past any part is as wrong as this is.
    sys::Led { part: u32::try_from(from.part).unwrap_or(u32::MAX), place }
}

/// Adds a push to the `Vec<Push>` that `context` is.
extern "C" fn keep(context: *mut c_void, push: *const sys::Push) {
    // SAFETY: a step hands back the context it was given, a list nobody else holds meanwhile, and a push that's valid for the
    // call.
    let (pushes, push) = unsafe { (&mut *context.cast::<Vec<Push>>(), &*push) };
    pushes.push(Push {
        part: push.part as usize,
        met: if push.met == sys::NONE { Met::Ground } else { Met::Part(push.met as usize) },
        push: Vec3::from_array(push.push),
        impulse: push.impulse,
        at: Vec3::from_array(push.at),
    });
}

impl Given {
    fn new(room: FigureRoom) -> Self {
        Self {
            room,
            parts: Vec::with_capacity(room.parts),
            limbs: Vec::with_capacity(room.limbs),
            joints: Vec::with_capacity(room.joints),
            states: Vec::with_capacity(room.parts),
            led: Vec::with_capacity(room.parts),
            new: Vec::with_capacity(room.parts),
            apart: Vec::with_capacity(room.parts * sys::PART_WORDS),
        }
    }

    /// Takes `desc` as Jolt has it, and a state for each of its places. What it returns points to the lists, so it's good
    /// until they change.
    fn figure(&mut self, desc: &FigureDesc<'_>, states: &[PartState]) -> Result<sys::Figure, FigureError> {
        let (parts, joints) = (desc.parts.len(), desc.joints.len());
        if parts > self.room.parts || joints > self.room.joints || states.len() != parts {
            return Err(FigureError::Invalid);
        }
        self.parts.clear();
        self.parts.extend(desc.parts.iter().map(part));
        self.limbs.clear();
        self.limbs.extend(desc.parts.iter().take(self.room.limbs).map(|part| match part {
            Some(Part { shape: PartShape::Limbs(first, second), .. }) => limbs(first, second.as_ref()),
            _ => sys::Limb::default(),
        }));
        self.joints.clear();
        let none = sys::Joint { kind: sys::NONE, ..sys::Joint::default() };
        self.joints.extend(desc.joints.iter().map(|from| from.as_ref().map_or(none, joint)));
        self.states(states);
        Ok(sys::Figure {
            parts: self.parts.as_ptr(),
            limbs: self.limbs.as_ptr(),
            joints: self.joints.as_ptr(),
            part_count: parts as u32,
            joint_count: joints as u32,
            friction: desc.friction,
            restitution: desc.restitution,
            overlap: desc.overlap,
            parting: desc.parting,
            max_speed: desc.max_speed,
            max_spin: desc.max_spin,
        })
    }

    fn states(&mut self, from: &[PartState]) {
        self.states.clear();
        self.states.extend(from.iter().map(state));
    }
}

fn state(from: &PartState) -> sys::PartState {
    sys::PartState {
        position: from.position.to_array(),
        rotation: from.rotation.to_array(),
        linear: from.velocity.to_array(),
        angular: from.spin.to_array(),
    }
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
    pub(crate) fn new(
        room: FigureRoom,
        desc: &FigureDesc<'_>,
        rest: &[PartState],
    ) -> Result<Self, FigureError> {
        super::start().map_err(FigureError::Unsupported)?;
        if room.parts > MAX_PARTS || room.joints > MAX_JOINTS || room.limbs > room.parts {
            return Err(FigureError::Invalid);
        }
        let count = |count: usize| u32::try_from(count).map_err(|_| FigureError::Invalid);
        let config = sys::WorldConfig {
            max_bodies: room.parts as u32 + 1,
            max_body_pairs: count(room.pairs)?,
            max_contact_constraints: count(room.contacts)?,
            gravity: [0.0; 3],
        };
        let mut given = Given::new(room);
        let figure = given.figure(desc, rest)?;
        let mut world = 0;
        // SAFETY: both pointers are to their types, valid for the call.
        checked(unsafe { sys::sj_world_create(&config, &mut world) })?;
        let mut joints = Vec::with_capacity(room.joints);
        joints.extend_from_slice(desc.joints);
        let made = Self { world, joints, places: desc.parts.len(), given };
        let room = sys::FigureRoom {
            parts: room.parts as u32,
            joints: room.joints as u32,
            limbs: room.limbs as u32,
        };
        let rest = made.given.states.as_ptr();
        // SAFETY: `figure` points to as many parts and joints as it says and to a limb for each of them that has room for one, in
        // lists that moved with `given` and kept their places on the heap, and `rest` holds a state for each part.
        checked(unsafe { sys::sj_figure_create(world, &room, &figure, rest) })?;
        Ok(made)
    }

    pub(crate) fn start(&mut self, desc: &FigureDesc<'_>, from: &[PartState]) -> Result<(), FigureError> {
        let figure = self.given.figure(desc, from)?;
        // SAFETY: `figure` points to as many parts and joints as it says and to a limb for each part that has room for one, and
        // there's a state for each part.
        checked(unsafe { sys::sj_figure_start(self.world, &figure, self.given.states.as_ptr()) })?;
        self.joints.copy_from_slice(desc.joints);
        Ok(())
    }

    pub(crate) fn change(
        &mut self,
        desc: &FigureDesc<'_>,
        rest: &[PartState],
        new: &[Option<PartState>],
    ) -> Result<(), FigureError> {
        if new.len() != desc.parts.len() {
            return Err(FigureError::Invalid);
        }
        let figure = self.given.figure(desc, rest)?;
        self.given.new.clear();
        self.given.new.extend(new.iter().map(|new| new.as_ref().map(state).unwrap_or_default()));
        let mut is_new = PartSet::default();
        new.iter().enumerate().filter(|(_, new)| new.is_some()).for_each(|(part, _)| is_new.insert(part));
        let (rest, states) = (self.given.states.as_ptr(), self.given.new.as_ptr());
        // SAFETY: `figure` points to as many parts and joints as it says and to a limb for each part that has room for one, and
        // there are two states for each part and a bit for each there can be.
        checked(unsafe { sys::sj_figure_change(self.world, &figure, rest, states, is_new.0.as_ptr()) })?;
        self.places = desc.parts.len();
        self.joints.clear();
        self.joints.extend_from_slice(desc.joints);
        Ok(())
    }

    pub(crate) fn set_limbs(
        &mut self,
        part: usize,
        first: &Limb,
        second: Option<&Limb>,
    ) -> Result<(), FigureError> {
        // One past any part is as wrong as this is.
        let part = u32::try_from(part).unwrap_or(u32::MAX);
        // SAFETY: a `Limb`, valid for the call.
        checked(unsafe { sys::sj_figure_limb(self.world, part, &limbs(first, second)) })
    }

    pub(crate) fn shift(&mut self, by: Vec3) -> Result<(), FigureError> {
        // SAFETY: three values, valid for the call.
        checked(unsafe { sys::sj_figure_shift(self.world, by.to_array().as_ptr()) })
    }

    pub(crate) fn set_apart(&mut self, pairs: impl Iterator<Item = [usize; 2]>) -> Result<(), FigureError> {
        let Given { apart, .. } = &mut self.given;
        apart.clear();
        apart.resize(self.places * sys::PART_WORDS, 0);
        for [a, b] in pairs {
            if a.max(b) >= self.places {
                return Err(FigureError::Invalid);
            }
            apart[a * sys::PART_WORDS + b / 32] |= 1 << (b % 32);
        }
        // SAFETY: as many words for each of the figure's places as it takes.
        checked(unsafe { sys::sj_figure_apart(self.world, apart.as_ptr()) })
    }

    pub(crate) fn set_joints(&mut self, joints: &[Option<Joint>]) -> Result<u32, FigureError> {
        let same_places = |(a, b): (&Option<Joint>, &Option<Joint>)| a.is_some() == b.is_some();
        if joints.len() != self.joints.len() || !joints.iter().zip(&self.joints).all(same_places) {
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

    fn set_joint(&mut self, index: usize, to: &Option<Joint>) -> Result<(), FigureError> {
        let Some(to) = to else { return Ok(()) };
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

    pub(crate) fn counts(&mut self) -> SolverCounts {
        super::counts(self.world)
    }

    pub(crate) fn step(
        &mut self,
        step: &FigureStep<'_>,
        parts: &mut [PartState],
        mut pushes: Option<&mut Vec<Push>>,
    ) -> Result<FigureWork, FigureError> {
        if let Some(pushes) = &mut pushes {
            pushes.clear();
        }
        if parts.len() != self.places || step.led.len() > self.places {
            return Err(FigureError::Invalid);
        }
        self.given.states(parts);
        self.given.led.clear();
        self.given.led.extend(step.led.iter().map(led));
        let request = sys::FigureStep {
            seconds: step.seconds,
            gravity: step.gravity.to_array(),
            velocity_passes: step.velocity_passes,
            position_passes: step.position_passes,
            led: self.given.led.as_ptr(),
            led_count: self.given.led.len() as u32,
            reach: step.reach,
        };
        let mut report = sys::FigureReport::default();
        let states = &mut self.given.states;
        let (tell, context): (Option<sys::Tell>, _) = match &mut pushes {
            Some(pushes) => (Some(keep), std::ptr::from_mut::<Vec<Push>>(pushes).cast()),
            None => (None, std::ptr::null_mut()),
        };
        // SAFETY: `states` holds one for each place, `request` points to as many led parts as it says, `context` is what `keep`
        // takes, and all are valid for the call.
        let done = unsafe {
            sys::sj_figure_step(self.world, &request, states.as_mut_ptr(), tell, context, &mut report)
        };
        match done {
            // It ran, and says what it left out.
            Status::STEP_OVERFLOW => {}
            status => checked(status)?,
        }
        if let Some(pushes) = pushes {
            pushes.sort_unstable_by_key(|push| (push.part, push.met));
        }
        for (to, from) in parts.iter_mut().zip(&*states) {
            *to = PartState {
                position: Vec3::from_array(from.position),
                rotation: Quat::from_array(from.rotation),
                velocity: Vec3::from_array(from.linear),
                spin: Vec3::from_array(from.angular),
            };
        }
        Ok(FigureWork {
            touching: PartSet(report.touching),
            contacts: report.contacts,
            joint_passes: report.joint_passes,
            waiting: report.waiting,
            overflowed: report.overflow != 0,
            memory_used: report.temp_peak as usize,
            memory: report.temp_capacity as usize,
        })
    }
}
