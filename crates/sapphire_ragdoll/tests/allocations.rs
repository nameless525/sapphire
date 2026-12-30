//! Rule R6: once a ragdoll is made nothing it does allocates, new ground included. Counted in three places: Rust's
//! global allocator, the hooks the solver allocates through, and C++'s global `operator new`, which its standard
//! library uses and the hooks don't see.

use std::alloc::System;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use sapphire_anim::{CharacterPose, Skeleton};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_physics::dynamics::solver_allocations;
use sapphire_ragdoll::{Ragdoll, RagdollGround, RagdollProfile, RagdollQuality, RagdollShape};

mod held;
#[path = "../../sapphire_anim/tests/humanoid/mod.rs"]
#[expect(dead_code, reason = "the ragdoll stands the test humanoid but doesn't solve its IK")]
mod humanoid;

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

static NEWS: AtomicU64 = AtomicU64::new(0);

unsafe extern "C" {
    fn malloc(size: usize) -> *mut c_void;
}

/// C++ lets a program replace `operator new(size_t)`. This binary does, under the name each ABI gives it. The
/// C++ library's `operator delete` hands the block to `free`, so it comes from `malloc`.
#[cfg_attr(not(target_env = "msvc"), unsafe(export_name = "_Znwm"))]
#[cfg_attr(target_env = "msvc", unsafe(export_name = "??2@YAPEAX_K@Z"))]
extern "C" fn operator_new(size: usize) -> *mut c_void {
    NEWS.fetch_add(1, Ordering::Relaxed);
    // SAFETY: `malloc` takes any size. C++ asks for one byte at least where the size is 0.
    let block = unsafe { malloc(size.max(1)) };
    if block.is_null() {
        std::process::abort();
    }
    block
}

/// The solver's count and C++'s are the process's, so one test at a time counts.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What Rust, the solver and C++ allocated while `f` ran, and what it returned.
fn counted<R>(f: impl FnOnce() -> R) -> (R, [u64; 3]) {
    let before = (solver_allocations(), NEWS.load(Ordering::Relaxed));
    let (out, rust) = alloc::count_in_scope(f);
    let rust = if PER_THREAD_COUNTS { rust.allocations } else { 0 };
    (out, [rust, solver_allocations() - before.0, NEWS.load(Ordering::Relaxed) - before.1])
}

/// A ragdoll's start, its steps against ground gathered again each second, and its pose written, over
/// drops that sleep and start again (M6 A10).
#[test]
fn a_ragdoll_allocates_nothing_once_it_is_made() {
    let _alone = alone();
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let mut pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let (made, counts) = counted(|| Ragdoll::new(&profile, &pose));
    assert!(counts[1] > 0, "the solver's own are counted: {counts:?}");
    let mut ragdoll = made.expect("a valid profile");
    let mut ground = RagdollGround::new();
    let rest = pose.rest().to_vec();
    let (sum, counts) = counted(|| {
        let mut sum = 0.0;
        for frame in 0..1_200_u32 {
            if frame % 240 == 0 {
                let place = Mat4::from_translation(Vec3::new(0.0, 0.1, frame as f32 * 0.01));
                ragdoll.start(&rest, &rest, 1.0 / 60.0, &place);
                ragdoll.throw(Vec3::new(0.5, 0.0, -1.0), Vec3::X * -1.5);
            }
            if frame % 60 == 0 {
                ground.clear();
                ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
                ground.push(RagdollShape::Box {
                    center: Vec3::new(1.0, 0.1, 0.0),
                    rotation: Quat::IDENTITY,
                    half_extents: Vec3::new(0.5, 0.1, 2.0),
                });
                ground.push(RagdollShape::Triangle {
                    a: Vec3::new(-2.0, 0.0, -2.0),
                    b: Vec3::new(2.0, 0.0, -2.0),
                    c: Vec3::new(0.0, 1.0, -3.0),
                });
            }
            let quality =
                if frame % 2 == 0 { RagdollQuality::DESKTOP_HIGH } else { RagdollQuality::MOBILE_LOW };
            let work = ragdoll.update(1.0 / 60.0, &ground, quality);
            ragdoll.write_pose(pose.locals_mut());
            pose.finish();
            sum += pose.model()[0].translation.y + work.contacts as f32 * 1e-6;
        }
        sum
    });
    assert!(sum.is_finite());
    assert_eq!(counts, [0; 3], "allocations by Rust, the solver and C++");
}

/// A powered reaction's start, its drives fed a moving target each frame, a second blow, its pose written,
/// and its letting loose into a fall, over reactions started again and again (M6 A12). The same of one held to its body,
/// whose limits open and close as its target goes.
#[test]
fn a_powered_ragdoll_allocates_nothing_once_it_is_made() {
    let _alone = alone();
    for held in [false, true] {
        let (moved, counts) = powered(held);
        assert_eq!(counts, [0; 3], "allocations by Rust, the solver and C++, held to its body: {held}");
        assert_eq!(moved > 100, held, "{moved} joints' limits moved");
    }
}

/// Reactions of a ragdoll, `held` to its body or not: the joints whose limits moved, and what was allocated.
fn powered(held: bool) -> (u32, [u64; 3]) {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let mut pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let mut ragdoll = Ragdoll::new(&profile, &pose).expect("a valid profile");
    if held {
        ragdoll = ragdoll.held_to(held::body(&pose, pose.rest()).into()).expect("its own body");
    }
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
    let rest = pose.rest().to_vec();
    let mut target = rest.clone();
    let reactions = sapphire_anim::ragdoll::RagdollReactions::shipped();
    let ((sum, moved), counts) = counted(|| {
        let (mut sum, mut moved) = (0.0, 0);
        for frame in 0..1_200_u32 {
            let place = Mat4::from_translation(Vec3::new(0.0, 0.05, frame as f32 * 0.01));
            if frame % 120 == 0 {
                ragdoll.start_powered((&rest, &rest, 1.0 / 60.0), &place, &place, reactions.drives());
                ragdoll.strike(Vec3::new(0.0, 0.0, -3.0), Vec3::Y);
            }
            if frame % 120 == 40 {
                ragdoll.strike(Vec3::new(2.0, 0.0, 0.0), Vec3::ZERO);
            }
            if frame % 240 == 100 {
                ragdoll.throw(Vec3::new(0.5, 0.0, -1.0), Vec3::X * -1.5);
            }
            target[1].rotation = Quat::from_rotation_x(0.01 * (frame % 30) as f32);
            // Past what its body's arm goes, and back.
            target[14].rotation = Quat::from_rotation_z(0.03 * (frame % 40) as f32);
            if ragdoll.is_powered() {
                ragdoll.drive_toward(&target, &place);
            }
            let quality =
                if frame % 2 == 0 { RagdollQuality::DESKTOP_HIGH } else { RagdollQuality::MOBILE_LOW };
            let work = ragdoll.update(1.0 / 60.0, &ground, quality);
            ragdoll.write_pose(pose.locals_mut());
            pose.finish();
            moved += work.joints_moved;
            sum += pose.model()[0].translation.y + ragdoll.off_target().0 + work.contacts as f32 * 1e-6;
        }
        (sum, moved)
    });
    assert!(sum.is_finite());
    (moved, counts)
}
