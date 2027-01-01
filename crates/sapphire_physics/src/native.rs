//! The engine's side of `sapphire_jolt_sys`' static sets: owned handles and safe queries. All of this crate's
//! `unsafe` is here.

pub(crate) mod figure;
pub(crate) mod rigid;

use std::ffi::c_void;
use std::ptr::NonNull;
use std::sync::{Arc, OnceLock};

use glam::Vec3;
use sapphire_colliders::GroupMask;
use sapphire_jolt_sys as sys;
use sapphire_jolt_sys::Status;

use crate::field::HeightField;
use crate::shape::{Pose, Shape};
use crate::stats::SolverCounts;

/// Starts Jolt, once a process, or says what this machine or build lacks for it.
pub(crate) fn start() -> Result<(), &'static str> {
    static STARTED: OnceLock<Result<(), String>> = OnceLock::new();
    let started = STARTED.get_or_init(|| {
        check_cpu()?;
        sys::check_build().map_err(|mismatch| mismatch.to_string())?;
        // SAFETY: takes no pointer.
        match unsafe { sys::sj_start(sys::JOLT_VERSION_ID, sys::ABI_VERSION) } {
            Status::OK => Ok(()),
            status => Err(format!("the native physics library won't start: {status:?}")),
        }
    });
    started.as_ref().map(|&()| ()).map_err(String::as_str)
}

/// Jolt is built for more than the engine's own x86-64 baseline, and would end the process on the first instruction
/// a CPU lacks.
fn check_cpu() -> Result<(), String> {
    #[cfg(target_arch = "x86_64")]
    let has = [
        ("SSE4.2", std::arch::is_x86_feature_detected!("sse4.2")),
        ("POPCNT", std::arch::is_x86_feature_detected!("popcnt")),
    ];
    // Every arm64 CPU has what Jolt is built for there.
    #[cfg(not(target_arch = "x86_64"))]
    let has = [];
    has_all(&has)
}

fn has_all(has: &[(&str, bool)]) -> Result<(), String> {
    let missing: Vec<&str> = has.iter().filter(|(_, has)| !has).map(|&(name, _)| name).collect();
    if missing.is_empty() {
        return Ok(());
    }
    Err(format!("this processor lacks {}, which the physics needs", missing.join(" and ")))
}

fn convex(shape: &Shape) -> sys::Convex {
    match *shape {
        Shape::Box { half_extents } => sys::Convex { size: half_extents.to_array(), shape: sys::SHAPE_BOX },
        Shape::Sphere { radius } => sys::Convex { size: [radius, 0.0, 0.0], shape: sys::SHAPE_SPHERE },
        Shape::Capsule { half_height, radius } => {
            sys::Convex { size: [half_height, radius, 0.0], shape: sys::SHAPE_CAPSULE }
        }
    }
}

fn place(pose: &Pose) -> sys::Place {
    sys::Place { position: pose.position.to_array(), rotation: pose.rotation.to_array() }
}

fn entry((shape, pose, memberships): (&NativeShape, &Pose, GroupMask)) -> sys::Entry {
    sys::Entry { shape: shape.0.0.as_ptr(), place: place(pose), memberships: memberships.bits() }
}

/// What a solver's last step worked on. One call at a time is in a world, so another reader's is waited for.
fn counts(world: u64) -> SolverCounts {
    let mut counts = sys::WorldCounts::default();
    loop {
        // SAFETY: the counts are a `WorldCounts`, valid for the call.
        let status = unsafe { sys::sj_world_counts(world, &mut counts) };
        if status != Status::BUSY {
            debug_assert_eq!(status, Status::OK);
            return SolverCounts { awake: counts.awake, pairs: counts.pairs, contacts: counts.contacts };
        }
        std::thread::yield_now();
    }
}

/// A static shape as Jolt holds it.
#[derive(Clone)]
pub(crate) struct NativeShape(Arc<ShapeHandle>);

struct ShapeHandle(NonNull<sys::Shape>);

// SAFETY: a native shape never changes once made, and its count of holders is atomic.
unsafe impl Send for ShapeHandle {}
// SAFETY: as above.
unsafe impl Sync for ShapeHandle {}

impl Drop for ShapeHandle {
    fn drop(&mut self) {
        // SAFETY: the one release of a shape this handle was given, which nothing else here points to: a set counts
        // its own hold on the shapes it's made of.
        let status = unsafe { sys::sj_shape_release(self.0.as_ptr()) };
        debug_assert_eq!(status, Status::OK);
    }
}

impl NativeShape {
    /// Needs [`start`], as everything here does.
    pub(crate) fn convex(shape: &Shape) -> Result<Self, Status> {
        // SAFETY: the convex is one, valid for the call.
        Self::made(|out| unsafe { sys::sj_shape_convex(&convex(shape), out) })
    }

    pub(crate) fn mesh(vertices: &[Vec3], triangles: &[[u32; 3]]) -> Result<Self, Status> {
        const { assert!(size_of::<Vec3>() == size_of::<[f32; 3]>()) };
        // No document holds as many as a `u32` counts.
        let (corners, count) = (vertices.len() as u32, triangles.len() as u32);
        let indices = triangles.as_flattened().as_ptr();
        // SAFETY: a `Vec3` is three floats in a row, and there are as many of them and of the indices as the counts say,
        // valid for the call.
        Self::made(|out| unsafe {
            sys::sj_shape_mesh(vertices.as_ptr().cast(), corners, indices, count, out)
        })
    }

    /// `field` must have as many heights and words of holes as its samples and squares need.
    pub(crate) fn field(field: &HeightField) -> Result<Self, Status> {
        assert_eq!(field.heights.len(), field.columns as usize * field.rows as usize);
        assert_eq!(field.holes.len(), HeightField::hole_words(field.columns, field.rows));
        let desc = sys::Field {
            spacing: field.spacing,
            columns: field.columns,
            rows: field.rows,
            height_min: field.height_min,
            height_max: field.height_max,
        };
        // SAFETY: the asserts hold the two slices to the lengths the call reads, and all three are valid for it.
        Self::made(|out| unsafe {
            sys::sj_shape_field(&desc, field.heights.as_ptr(), field.holes.as_ptr(), out)
        })
    }

    fn made(make: impl FnOnce(*mut *const sys::Shape) -> Status) -> Result<Self, Status> {
        let mut shape = std::ptr::null();
        match make(&mut shape) {
            Status::OK => {
                let shape = NonNull::new(shape.cast_mut()).expect("a call that's OK gives a shape");
                Ok(Self(Arc::new(ShapeHandle(shape))))
            }
            status => Err(status),
        }
    }
}

/// The static colliders under Jolt's own tree. Never changes once made.
pub(crate) struct NativeSet(NonNull<sys::Set>);

// SAFETY: a native set never changes once made. All a cast on it writes that others see is its hold on the lock of Jolt's
// tree, as one of any number of readers, and that lock is atomic. Nothing asks for it as a writer after the set is made.
unsafe impl Send for NativeSet {}
// SAFETY: as above.
unsafe impl Sync for NativeSet {}

impl Drop for NativeSet {
    fn drop(&mut self) {
        // SAFETY: the one release of the set this was given. `&mut self` says nobody is inside a call on it.
        let status = unsafe { sys::sj_set_release(self.0.as_ptr()) };
        debug_assert_eq!(status, Status::OK);
    }
}

/// A shape moving in a straight line, among the colliders a mask takes.
pub(crate) struct Cast<'a> {
    /// `None` is a point: a ray.
    pub(crate) shape: Option<&'a Shape>,
    pub(crate) pose: &'a Pose,
    /// A unit vector, or zero to stay in place.
    pub(crate) direction: Vec3,
    /// Finite, and at least 0.
    pub(crate) reach: f32,
    pub(crate) take: GroupMask,
    pub(crate) leave: GroupMask,
    /// What the visit returns bounds the rest of one collider, not the rest of the cast.
    pub(crate) all: bool,
    /// What a shape that stays in place overlaps is told how deep it is and the way out.
    pub(crate) depth: bool,
}

impl Cast<'_> {
    fn request(&self) -> sys::Cast {
        sys::Cast {
            shape: self.shape.map_or(sys::Convex { size: [0.0; 3], shape: sys::SHAPE_SPHERE }, convex),
            place: place(self.pose),
            direction: self.direction.to_array(),
            reach: self.reach,
            take: self.take.bits(),
            leave: self.leave.bits(),
            all: u32::from(self.all),
            depth: u32::from(self.depth),
        }
    }

    /// What it meets of one convex shape, whatever its groups.
    pub(crate) fn meet(&self, shape: &Shape, pose: &Pose) -> Option<sys::Hit> {
        let mut hit = sys::Hit::default();
        let mut met = 0;
        // SAFETY: every pointer is to its type, valid for the call.
        let status =
            unsafe { sys::sj_convex_meet(&convex(shape), &place(pose), &self.request(), &mut hit, &mut met) };
        debug_assert_eq!(status, Status::OK);
        (met != 0).then_some(hit)
    }
}

/// Where `mover`, cast from `start`, touches a convex shape on a hit [`Cast::meet`] gave of it.
pub(crate) fn point_on(shape: &Shape, pose: &Pose, mover: &Shape, start: &Pose, hit: &sys::Hit) -> Vec3 {
    let mut point = [0.0; 3];
    let (target, mover) = (convex(shape), convex(mover));
    // SAFETY: every pointer is to its type, valid for the call, and the last to three floats.
    let status = unsafe {
        sys::sj_convex_point(&target, &place(pose), &mover, &place(start), hit, point.as_mut_ptr())
    };
    debug_assert_eq!(status, Status::OK);
    point.into()
}

impl NativeSet {
    /// The shapes in the order a query's visits number them.
    pub(crate) fn new<'a>(
        entries: impl Iterator<Item = (&'a NativeShape, &'a Pose, GroupMask)>,
    ) -> Result<Self, Status> {
        let entries: Vec<sys::Entry> = entries.map(entry).collect();
        let mut set = std::ptr::null();
        // SAFETY: as many entries as the count says, each with a shape its borrow keeps alive for the call.
        match unsafe { sys::sj_set_create(entries.as_ptr(), entries.len() as u32, &mut set) } {
            Status::OK => Ok(Self(NonNull::new(set.cast_mut()).expect("a call that's OK gives a set"))),
            status => Err(status),
        }
    }

    /// Hands `visit` every part `cast` touches, and some it nearly does: the collider by its place in the set, and a
    /// mesh's or a height field's triangle. It returns how far, in metres, what comes next is still wanted, or less
    /// than 0 for no further. Returns how many colliders were tested past their bounds and groups.
    pub(crate) fn cast<V: FnMut(usize, Option<u32>) -> f32>(&self, cast: &Cast<'_>, mut visit: V) -> u32 {
        extern "C" fn visited<V: FnMut(usize, Option<u32>) -> f32>(
            context: *mut c_void,
            entry: u32,
            triangle: u32,
        ) -> f32 {
            // SAFETY: the context is the `V` below, which nothing else reaches until the cast returns. One thread
            // makes the calls, one after another.
            let visit = unsafe { &mut *context.cast::<V>() };
            visit(entry as usize, (triangle != sys::NO_TRIANGLE).then_some(triangle))
        }

        let request = cast.request();
        let mut tested = 0;
        // SAFETY: the set is alive while `self` is borrowed, the request and the count are valid for the call, and
        // `visited` is the instance for this `V`. It's `extern "C"`, so a panic in it ends the process there rather
        // than unwinding through C++.
        let status = unsafe {
            sys::sj_set_cast(
                self.0.as_ptr(),
                &request,
                Some(visited::<V>),
                (&raw mut visit).cast(),
                &mut tested,
            )
        };
        debug_assert_eq!(status, Status::OK, "{request:?}");
        tested
    }

    /// Hands `visit` every part `cast` meets, as [`Self::cast`] does. Returns how many colliders were tested, and how
    /// many triangles of theirs were met.
    pub(crate) fn meet(&self, cast: &Cast<'_>, mut visit: impl FnMut(&sys::Hit) -> f32) -> u32 {
        let mut triangles = 0;
        let tested = self.meet_all(cast, |hit| {
            triangles += u32::from(hit.triangle != sys::NO_TRIANGLE);
            visit(hit)
        });
        tested + triangles
    }

    /// Where `mover`, cast from `start`, touches what it met on a hit [`Self::meet`] gave. Asked of the hits that are
    /// kept, since most aren't.
    pub(crate) fn point(&self, mover: &Shape, start: &Pose, hit: &sys::Hit) -> Vec3 {
        let mut point = [0.0; 3];
        // SAFETY: the set is alive while `self` is borrowed, and every other pointer is to its type, valid for the call, the
        // last to three floats.
        let status = unsafe {
            sys::sj_set_point(self.0.as_ptr(), &convex(mover), &place(start), hit, point.as_mut_ptr())
        };
        debug_assert_eq!(status, Status::OK);
        point.into()
    }

    fn meet_all<V: FnMut(&sys::Hit) -> f32>(&self, cast: &Cast<'_>, mut visit: V) -> u32 {
        extern "C" fn met<V: FnMut(&sys::Hit) -> f32>(context: *mut c_void, hit: *const sys::Hit) -> f32 {
            // SAFETY: the context is the `V` below, which nothing else reaches until the call returns, and the hit is
            // one, valid for this call. One thread makes the calls, one after another.
            let (visit, hit) = unsafe { (&mut *context.cast::<V>(), &*hit) };
            visit(hit)
        }

        let request = cast.request();
        let mut tested = 0;
        // SAFETY: the set is alive while `self` is borrowed, the request and the count are valid for the call, and
        // `met` is the instance for this `V`. It's `extern "C"`, so a panic in it ends the process there rather than
        // unwinding through C++.
        let status = unsafe {
            sys::sj_set_meet(self.0.as_ptr(), &request, Some(met::<V>), (&raw mut visit).cast(), &mut tested)
        };
        debug_assert_eq!(status, Status::OK, "{request:?}");
        tested
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_processor_is_refused_by_what_it_lacks() {
        let lacks = |sse, popcnt| has_all(&[("SSE4.2", sse), ("POPCNT", popcnt)]);
        assert_eq!(lacks(true, true), Ok(()));
        let message = "this processor lacks POPCNT, which the physics needs";
        assert_eq!(lacks(true, false), Err(message.to_owned()));
        assert!(lacks(false, false).is_err_and(|message| message.contains("SSE4.2 and POPCNT")));
        assert_eq!(start(), Ok(()));
        let shown = crate::WorldError::Unsupported("this processor lacks POPCNT").to_string();
        assert_eq!(shown, "no collision world can be built here: this processor lacks POPCNT");
    }
}
