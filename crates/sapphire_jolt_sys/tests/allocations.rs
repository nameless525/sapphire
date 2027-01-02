//! Rule R6: a step or a cast never allocates, from the first one on. Counted in three places: Jolt's hooks, Rust's
//! global allocator, and C++'s global `operator new`, which `std::function` and the standard library use and
//! the hooks don't see.

mod common;

use std::alloc::System;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

use common::solids::{
    GROUND, PROP, Solids, character, config, falling, falling_only, flat, floor, place, sheet,
};
use common::{GRAVITY, Held, Random, Statics, UPRIGHT, World, at, body, memory, pile};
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
fn a_step_and_a_cast_allocate_nothing() {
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
    drop(world);

    casts();
    figures();
    solids();
}

/// Solids that come, go and are pushed and driven, on every kind of static, some fast enough to be swept, and one wide
/// enough to lie on more triangles than Jolt's own way over their seams has room for.
fn solids() {
    const COUNT: u32 = 60;
    let (slab, field, mesh) = (floor(), flat(80, 0.25), sheet(40, 0.25));
    let solids = Solids::try_new(
        &config(COUNT + 6),
        &Room { wholes: COUNT / 3, ..falling_only(COUNT) },
        &[
            (&slab, place([0.0, -5.0, 0.0]), GROUND),
            (&field, place([-20.0, 0.0, -10.0]), GROUND),
            // Four laid flush.
            (&mesh, place([5.0, 0.0, -5.0]), GROUND),
            (&mesh, place([15.0, 0.0, -5.0]), GROUND),
            (&mesh, place([5.0, 0.0, 5.0]), GROUND),
            (&mesh, place([15.0, 0.0, 5.0]), GROUND),
        ],
    )
    .unwrap();
    // A flat table on seven legs, as many parts as there can be.
    let parts: [SolidPart; MAX_SOLID_PARTS] = std::array::from_fn(|i| {
        let around = i as f32;
        let (position, size) = match i {
            0 => ([0.0, 0.5, 0.0], [0.7, 0.05, 0.7]),
            _ => ([0.18 * around - 0.72, 0.25, 0.5 * (around % 3.0 - 1.0)], [0.05, 0.25, 0.05]),
        };
        SolidPart { position, rotation: UPRIGHT, size, shape: SHAPE_BOX, share: 0.0 }
    });
    let (mut random, mut room) = (Random(21), solids.room());
    let mut there = [false; COUNT as usize];
    let (moved, counts) = counted(|| {
        let mut moved = 0;
        for step in 0..3000_u32 {
            let number = (random.unit() * f64::from(COUNT)) as u32;
            let pose = at(random.between(-18.0, 18.0), random.between(0.5, 6.0), random.between(-8.0, 8.0));
            let is_there = &mut there[number as usize];
            if *is_there && step % 3 == 0 {
                assert_eq!(solids.take(number), Status::OK);
                *is_there = false;
            } else if !*is_there && number % 3 == 1 {
                let whole = falling(SHAPE_PARTS, [0.0; 3], pose);
                // SAFETY: a `Solid`, and as many parts as the count says, all valid for the call.
                let put = unsafe {
                    sj_solids_put_parts(solids.world.0, number, &whole, parts.as_ptr(), 2 + (step % 4 * 2))
                };
                assert_eq!(put, Status::OK);
                *is_there = true;
            } else if !*is_there {
                let solid = match number % 5 {
                    0 if step % 2 == 0 => {
                        Solid { shape: SHAPE_CYLINDER, size: [0.9, 0.35, 0.0], ..character(pose) }
                    }
                    0 => character(pose),
                    1 => falling(SHAPE_BOX, [2.5, 0.2, 2.5], pose),
                    2 => falling(SHAPE_BOX, [0.3; 3], pose),
                    3 => falling(SHAPE_SPHERE, [0.1, 0.0, 0.0], pose),
                    _ => falling(SHAPE_CAPSULE, [0.4, 0.2, 0.0], pose),
                };
                assert_eq!(solids.put(number, &solid), Status::OK);
                *is_there = true;
            } else if number.is_multiple_of(5) && number % 3 != 1 {
                assert_eq!(solids.drive(number, &pose, [2.0, 0.0, 0.0]), Status::OK);
                assert_eq!(solids.set_groups(number, GROUND, PROP), Status::OK);
            } else {
                assert_eq!(solids.push(number, [90.0, -600.0, 30.0], pose.position), Status::OK);
            }
            solids.world.step();
            moved += solids.moved_into(&mut room).len();
        }
        moved
    });
    assert!(moved > 3000, "{moved}");
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in 3,000 steps of solids");
}

/// Every kind of shape against every kind of static, near and far, those that pass through many triangles included.
fn casts() {
    let mut random = Random(9);
    let (columns, rows) = (65_u32, 65_u32);
    let field = Field { spacing: 1.0, columns, rows, height_min: -4.0, height_max: 4.0 };
    let heights: Vec<u16> = (0..columns * rows).map(|_| random.between(0.0, 65_535.0) as u16).collect();
    let holes = vec![0x0100_0001_u32; 128];
    let ((), made) = counted(|| {
        drop(Held::field(&field, &heights, &holes).unwrap());
    });
    assert!(made[1] > 0, "Jolt's hooks see a shape made: {made:?}");
    let ground = Held::field(&field, &heights, &holes).unwrap();
    let vertices: Vec<[f32; 3]> =
        (0..3000).map(|_| std::array::from_fn(|_| random.between(-20.0, 20.0) as f32)).collect();
    let triangles: Vec<[u32; 3]> = (0..1000).map(|t| [t * 3, t * 3 + 1, t * 3 + 2]).collect();
    let mesh = Held::mesh(&vertices, &triangles).unwrap();
    let ball = Held::convex(SHAPE_SPHERE, [0.7, 0.0, 0.0]).unwrap();
    let at = |position: [f32; 3]| Place { position, rotation: UPRIGHT };
    let mut entries = vec![(&ground, at([-32.0, -8.0, -32.0]), 1), (&mesh, at([0.0; 3]), 1)];
    entries.extend(
        (0..500).map(|_| (&ball, at(std::array::from_fn(|_| random.between(-30.0, 30.0) as f32)), 1)),
    );
    let set = Statics::try_new(&entries).unwrap();

    let mut parts = 0_u64;
    let ((), counts) = counted(|| {
        for turn in 0..5000_u32 {
            let size = |random: &mut Random| random.between(0.05, 4.0) as f32;
            let shape = match turn % 4 {
                0 => Convex { size: [0.0; 3], shape: SHAPE_SPHERE },
                1 => Convex { size: [size(&mut random), 0.0, 0.0], shape: SHAPE_SPHERE },
                2 => Convex { size: [size(&mut random), size(&mut random), 0.0], shape: SHAPE_CAPSULE },
                _ => Convex { size: [0; 3].map(|_| size(&mut random)), shape: SHAPE_BOX },
            };
            // A ray has somewhere to go.
            let still = if turn % 4 == 0 { [1.0, 0.0, 0.0] } else { [0.0; 3] };
            let way = [still, [0.0, -1.0, 0.0], [0.6, 0.0, 0.8]][turn as usize % 3];
            let cast = Cast {
                shape,
                place: Place {
                    position: std::array::from_fn(|_| random.between(-25.0, 25.0) as f32),
                    rotation: random.rotation(),
                },
                direction: way,
                reach: 40.0,
                take: 1,
                leave: 0,
                all: turn % 2,
                // Which no box may ask.
                depth: if shape.shape == SHAPE_BOX { 0 } else { turn / 2 % 2 },
            };
            set.cast(&cast, &mut |_, _| {
                parts += 1;
                40.0
            })
            .unwrap();
        }
    });
    assert!(parts > 100_000, "{parts} parts");
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in 5000 casts");
}

/// A figure's starts, new grounds and steps, from the first of each on.
fn figures() {
    use common::figure::{fall, floor, made, sheet, slab};
    // 2 triangles a square: all the room there is.
    let grounds = [vec![floor()], vec![slab(100.0)], sheet(8), Vec::new()];
    let world = made(&[]);
    let ((), counts) = counted(|| {
        for ground in &grounds {
            assert_eq!(world.ground(ground), Status::OK);
        }
    });
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in new grounds");
    let joints = common::figure::joints();
    let ((), counts) = counted(|| {
        for wide in [1.5, 0.5, 1.0] {
            let limit = [-wide, wide, -wide, 1.0, -0.5, 0.5];
            assert_eq!(world.hold(0, &Joint { limit, ..joints[0] }), Status::OK);
            assert_eq!(world.hold(1, &joints[1]), Status::OK);
        }
    });
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in new limits");
    for ground in &grounds {
        let (_, counts) = counted(|| assert_eq!(world.ground(ground), Status::OK));
        assert_eq!(counts, [0; 3]);
        // The states handed over are the test's own.
        let (_, counts) = counted(|| fall(&world, 0.5, 240));
        assert_eq!(counts[1..], [0; 2], "allocations by Jolt and C++ in a fall on {} pieces", ground.len());
    }
}
