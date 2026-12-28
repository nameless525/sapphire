//! Rule R6: a step never allocates, from the first one on. Counted in three places: Jolt's hooks, Rust's
//! global allocator, and C++'s global `operator new`, which `std::function` and the standard library use and
//! the hooks don't see.

mod common;

use std::alloc::System;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use common::{GRAVITY, World, at, body, memory, pile};
use sapphire_core::alloc::{self, CountingAllocator};
use sapphire_jolt_sys::*;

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

/// What all three counted while `f` ran: Rust's, on this thread, Jolt's and C++'s. The tests share the last
/// two, so they're one test.
fn counted<R>(f: impl FnOnce() -> R) -> (R, [u64; 3]) {
    let (jolt, news) = (memory(), NEWS.load(Ordering::Relaxed));
    let (result, rust) = alloc::count_in_scope(f);
    let after = memory();
    let jolt = after.allocations + after.reallocations - jolt.allocations - jolt.reallocations;
    (result, [rust.allocations, jolt, NEWS.load(Ordering::Relaxed) - news])
}

#[test]
fn a_step_allocates_nothing() {
    assert!(alloc::is_installed());

    // Each counter counts: a world and its state's bytes, which allocate.
    let ((world, bodies), made) = counted(pile);
    assert!(made[1] > 100, "Jolt's hooks saw a world of {} bodies made: {made:?}", bodies.len());
    assert!(!alloc::PER_THREAD_COUNTS || made[0] > 0, "{made:?}");
    let before = NEWS.load(Ordering::Relaxed);
    // Through a pointer the optimizer can't see: it knows this name, and drops a call whose block nobody uses.
    let new: extern "C" fn(usize) -> *mut c_void = std::hint::black_box(operator_new);
    assert!(!new(8).is_null());
    assert_eq!(NEWS.load(Ordering::Relaxed), before + 1);

    // The pile from its first step until it lies still, and pushed about.
    let mut peak = StepReport::default();
    let ((), counts) = counted(|| {
        for step in 0..900 {
            let report = world.step();
            peak.temp_peak = peak.temp_peak.max(report.temp_peak);
            peak.temp_capacity = report.temp_capacity;
            if step % 100 == 50 {
                for &falling in &bodies[common::STANDING..] {
                    let mut pose = world.pose(falling).unwrap();
                    pose.position[1] += 2.0;
                    assert_eq!(world.set_pose(falling, &pose), Status::OK);
                    let mut velocity = world.velocity(falling).unwrap();
                    velocity.linear[0] += 1.0;
                    assert_eq!(world.set_velocity(falling, &velocity), Status::OK);
                }
            }
        }
    });
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in 900 steps");
    // The step's own memory held, or the rest would be in Jolt's count: `temp_peak` stops at the capacity. What it
    // does say is measured: each step takes the room for all 2,048 contacts, 504 bytes each, and more.
    assert!(peak.temp_peak > 2048 * 504, "{peak:?}");
    drop(world);

    // A step that overflows its contacts drops them. It doesn't grow.
    let world = World::try_new(&WorldConfig {
        max_bodies: 101,
        max_body_pairs: 64,
        max_contact_constraints: 16,
        gravity: GRAVITY,
    })
    .unwrap();
    world.add(&body(SHAPE_BOX, [20.0, 0.5, 20.0], MOTION_STATIC, at(0.0, -0.5, 0.0))).unwrap();
    for index in 0..100 {
        let place = at(f64::from(index % 10) * 1.01 - 5.0, 0.49, f64::from(index / 10) * 1.01 - 5.0);
        world.add(&body(SHAPE_SPHERE, [0.5, 0.0, 0.0], MOTION_DYNAMIC, place)).unwrap();
    }
    let (overflows, counts) = counted(|| {
        (0..60)
            .filter(|_| {
                let (status, report) = world.step_for(common::STEP);
                assert_eq!(status == Status::STEP_OVERFLOW, report.overflow != 0);
                status == Status::STEP_OVERFLOW
            })
            .count()
    });
    assert!(overflows > 0, "100 contacts can't fit 16");
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in steps that overflow");
}
