//! Rule R6: the fixed step never allocates. Counted in three places: Rust's global allocator, which this test
//! binary installs `CountingAllocator` as, the hooks Jolt allocates through, and C++'s global `operator new`, which
//! its standard library uses and the hooks don't see.

#[path = "common/chain.rs"]
mod chain;
mod common;
#[path = "common/people.rs"]
mod people;

use std::alloc::System;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, MutexGuard, PoisonError};

use common::{CHARACTERS, Script, world};
use glam::Vec3;
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_jolt_sys::{Memory, Status, sj_memory};
use sapphire_physics::rigid::MAX_RIGID_PARTS;
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, MoveOptions, PhysicsWorld, Pose,
    QueryFilter, RayTally, RigidDesc, RigidId, RigidLimits, RigidPart, RigidParts, Shape, ShapeHit,
    StaticCollider, StaticShape,
};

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

/// Jolt's count and C++'s are the process's, so one test at a time builds its world and counts.
fn alone() -> MutexGuard<'static, ()> {
    static ALONE: Mutex<()> = Mutex::new(());
    ALONE.lock().unwrap_or_else(PoisonError::into_inner)
}

/// What Rust, Jolt and C++ allocated while `f` ran.
fn counted(f: impl FnOnce()) -> [u64; 3] {
    let jolt = || {
        let mut memory = Memory::default();
        // SAFETY: `memory` is a `Memory`, valid for the call.
        assert_eq!(unsafe { sj_memory(&mut memory) }, Status::OK);
        memory.allocations + memory.reallocations
    };
    let before = (jolt(), NEWS.load(Ordering::Relaxed));
    let ((), rust) = alloc::count_in_scope(f);
    [rust.allocations, jolt() - before.0, NEWS.load(Ordering::Relaxed) - before.1]
}

/// Each of the three sees what it should, so that the zeros below say something.
#[test]
fn each_counter_counts() {
    assert!(alloc::is_installed());
    let _alone = alone();
    let made = counted(|| drop(std::hint::black_box(world())));
    assert!(!PER_THREAD_COUNTS || made[0] > 0, "{made:?}");
    assert!(made[1] > 0, "{made:?}");
    // Through a pointer the optimizer can't see: it knows this name, and drops a call whose block nobody uses.
    let new: extern "C" fn(usize) -> *mut c_void = std::hint::black_box(operator_new);
    assert_eq!(counted(|| assert!(!new(8).is_null()))[2], 1);
}

/// Two capsules against 226 colliders for 1,000 steps with 20 queries each, counted from the very
/// first step: nothing here needs warming up.
#[test]
fn a_thousand_steps_allocate_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let _alone = alone();
    let mut world = world();
    let mut script = Script::default();
    let mut hits = 0u64;

    let counts = counted(|| {
        for tick in 0..1000 {
            script.step(&mut world, tick, &mut |bytes| hits += bytes.len() as u64);
        }
    });

    assert_eq!(counts, [0; 3], "allocated in the fixed step, by Rust, Jolt and C++");
    assert!(hits > 100_000, "the script must have done something: {hits} bytes logged");
    let stats = world.take_stats();
    assert_eq!(stats.moves, 2000);
    assert_eq!(stats.ray_casts, 8000);
    assert_eq!(stats.overlap_queries, 5000);
    assert!(stats.move_hits > 500, "the capsules must meet things: {stats:?}");
    assert!(stats.overlaps_resolved > 0, "the script must exercise overlaps: {stats:?}");
}

/// Shapes that start in what they're cast at or asked the way out of, whose answers a search would need room for.
#[test]
fn overlapping_shapes_allocate_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let _alone = alone();
    let mut world = world();
    // In the ground and in the first pillar's way, in and past a box on the grid, in the mesh.
    let starts = [
        Vec3::new(0.0, 0.3, 0.0),
        Vec3::new(-2.0, 0.2, -2.0),
        Vec3::new(2.0, 0.9, 2.0),
        Vec3::new(6.0, 0.5, 6.0),
        Vec3::new(-10.0, 0.1, -10.0),
    ];
    let everything = QueryFilter::new(GroupMask::ALL).excluding(CHARACTERS[0]);
    let sphere = Shape::Sphere { radius: 0.5 };
    let cube = Shape::Box { half_extents: Vec3::splat(0.5) };
    let mut deepest = 0.0f32;

    let counts = counted(|| {
        for start in starts {
            let pose = Pose::at(start);
            for shape in [&sphere, &cube, &common::CAPSULE] {
                std::hint::black_box(world.cast_shape(shape, pose, Vec3::NEG_Y, 1.0, &everything));
                std::hint::black_box(world.cast_shape(shape, pose, Vec3::Y, 1.0, &everything));
                std::hint::black_box(world.cast_shape(shape, pose, Vec3::X, 1.0, &everything));
                std::hint::black_box(world.overlap(shape, pose, &everything, &mut []));
                if let Some(found) = world.penetration(shape, pose, &everything) {
                    deepest = deepest.max(found.depth);
                }
            }
            world.set_body_pose(CHARACTERS[0], pose).expect("a valid pose");
            let outcome = world
                .move_and_collide(CHARACTERS[0], Vec3::new(0.5, -0.5, 0.0), &MoveOptions::default())
                .expect("a capsule moves");
            std::hint::black_box(outcome);
        }
    });

    assert_eq!(counts, [0; 3], "allocated resolving overlaps, by Rust, Jolt and C++");
    assert!(deepest > 0.1, "these starts must overlap: deepest {deepest}");
}

/// A fixed-step spawn, within the capacity the world was built with.
#[test]
fn bodies_come_and_go_without_allocating() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let _alone = alone();
    let mut world = world();
    let free = world.body_capacity() - world.body_count();
    assert!(free >= 4);
    let body = |id| BodyDesc {
        id: BodyId(id),
        shape: Shape::Sphere { radius: 0.3 },
        pose: Pose::at(Vec3::new(0.0, 5.0, 0.0)),
        groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
    };

    let counts = counted(|| {
        for _ in 0..100 {
            for id in [500, 400, 600, 300] {
                world.add_body(body(id)).expect("within capacity");
            }
            for id in [400, 300, 600, 500] {
                assert!(world.remove_body(BodyId(id)));
            }
        }
    });

    assert_eq!(counts, [0; 3], "allocated by spawns, by Rust, Jolt and C++");
}

/// Every query and a capsule's moves over a height field (M6 W12b), whose triangles are made on the stack as
/// a walk reaches them: sweeps of each shape, every hit along one, overlaps, the way out of the ground, rays
/// counted both ways and the floor below.
#[test]
fn a_height_field_is_walked_without_allocating() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let _alone = alone();
    let mut world = common::field_world(4);
    let walker = BodyDesc {
        id: BodyId(1),
        shape: common::CAPSULE,
        pose: Pose::at(Vec3::new(0.0, common::field_ground(0.0, 0.0) + 1.0, 0.0)),
        groups: CollisionGroups::new(Group::Character.mask(), Group::World.mask()),
    };
    world.add_body(walker).expect("it fits");
    let everything = QueryFilter::new(GroupMask::ALL).excluding(BodyId(1));
    let shapes =
        [Shape::Sphere { radius: 0.5 }, Shape::Box { half_extents: Vec3::splat(0.4) }, common::CAPSULE];
    let mut hits = [ShapeHit::NONE; 4];
    let mut tally = RayTally::default();
    let mut met = 0u32;

    let counts = counted(|| {
        for k in 0..200 {
            let (x, z) = ((k % 20) as f32 * 1.5 - 15.0, (k / 20) as f32 * 3.0 - 14.0);
            let at = Vec3::new(x, common::field_ground(x, z), z);
            for shape in &shapes {
                let above = Pose::at(at + Vec3::Y * 2.0);
                let down = world.cast_shape(shape, above, Vec3::new(0.3, -1.0, 0.2), 6.0, &everything);
                met += u32::from(down.is_some());
                let along = world.cast_shape_all(
                    shape,
                    above,
                    Vec3::new(1.0, -0.2, 0.0),
                    8.0,
                    &everything,
                    &mut hits,
                );
                std::hint::black_box(along);
                let low = Pose::at(at + Vec3::Y * 0.2);
                met += u32::from(world.overlap(shape, low, &everything, &mut []).found > 0);
                std::hint::black_box(world.penetration(shape, low, &everything));
            }
            let from = at + Vec3::Y * 3.0;
            met += u32::from(world.cast_ray(from, Vec3::new(0.2, -1.0, 0.1), 10.0, &everything).is_some());
            met +=
                u32::from(world.cast_ray_tallied(from, Vec3::NEG_Y, 10.0, &everything, &mut tally).is_some());
            met += u32::from(world.floor_below(from, 10.0).is_some());
            let motion = Vec3::new(0.12, -0.15, 0.05);
            std::hint::black_box(
                world.move_and_collide(BodyId(1), motion, &MoveOptions::default()).expect("it moves"),
            );
        }
    });

    assert_eq!(counts, [0; 3], "allocated over a height field, by Rust, Jolt and C++");
    assert!(met > 1_000, "the queries must meet the field: {met}");
    let stats = world.take_stats();
    assert_eq!(stats.moves, 200);
    assert!(stats.move_hits > 100, "the capsule must walk on it: {stats:?}");
}

/// A ray up for ground over a point (M6 W2b), meeting a height field and a mesh from behind and starting inside a
/// solid, counted from the first: the water query's second ray allocates nothing on any ground it meets.
#[test]
fn ground_over_a_point_allocates_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let _alone = alone();
    let field = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::HeightField(common::field_cell([-16.0, -16.0], &[])),
        pose: Pose::at(Vec3::new(-16.0, 0.0, -16.0)),
        memberships: Group::World.mask(),
    };
    // A sheet of mesh ground at y = 0 from x = 40 to 60, facing up, and a solid box at x = 80.
    let corner = |x: f32, z: f32| Vec3::new(x, 0.0, z);
    let mesh = StaticCollider {
        id: ColliderId(2),
        shape: StaticShape::Mesh {
            vertices: vec![corner(40.0, -10.0), corner(60.0, -10.0), corner(60.0, 10.0), corner(40.0, 10.0)],
            indices: vec![[0, 3, 2], [0, 2, 1]],
        },
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    let solid = StaticCollider {
        id: ColliderId(3),
        shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::splat(2.0) }),
        pose: Pose::at(Vec3::new(80.0, 0.0, 0.0)),
        memberships: Group::World.mask(),
    };
    let world = PhysicsWorld::new(vec![field, mesh, solid], 0).expect("the ground builds");
    let mut under = 0u32;

    let counts = counted(|| {
        for k in 0..100 {
            let (x, z) = ((k % 10) as f32 * 2.5 - 12.0, (k / 10) as f32 * 2.5 - 12.0);
            under += u32::from(world.ground_over(Vec3::new(x, common::field_ground(x, z) - 3.0, z), 64.0));
            under += u32::from(world.ground_over(Vec3::new(50.0 + x * 0.5, -3.0, z * 0.5), 64.0));
            under += u32::from(world.ground_over(Vec3::new(80.0 + x * 0.1, 0.5, z * 0.1), 64.0));
        }
    });

    assert_eq!(counts, [0; 3], "allocated, by Rust, Jolt and C++");
    assert_eq!(under, 300, "every ray met ground from under it");
    assert_eq!(world.take_stats().ray_casts, 300);
}

/// A figure's starts, at other sizes too, its new grounds, and its steps, held and falling.
#[test]
fn a_figure_allocates_nothing_once_it_is_made() {
    use sapphire_physics::dynamics::{Figure, Led};
    let _alone = alone();
    let chains = [1.0, 0.5, 1.3].map(chain::Chain::new);
    let grounds = [vec![chain::FLOOR], chain::sheet(8), Vec::new()];
    let mut states = chains[0].states.clone();
    let mut figure = None;
    let made = counted(|| figure = Some(Figure::new(&chains[0].desc(), &states).unwrap()));
    assert!(made[1] > 0, "{made:?}");
    let mut figure = figure.unwrap();
    let counts = counted(|| {
        for turn in 0..30 {
            let chain = &chains[turn % 3];
            states.copy_from_slice(&chain.states);
            figure.start(&chain.desc(), &states).unwrap();
            for step in 0..120 {
                if step % 40 == 0 {
                    figure.set_ground(grounds[(turn + step / 40) % 3].iter().copied()).unwrap();
                }
                let held = Led { part: 0, position: Vec3::Y, rotation: glam::Quat::IDENTITY };
                let hold = (turn % 2 == 0 && step < 60).then_some(held);
                figure.step(&chain::step(hold.as_slice()), &mut states, None).unwrap();
            }
        }
    });
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ over 30 starts and 90 new grounds");
}

/// People who come and go, are led, get thinner, are let through each other and moved with their origin, on ground that
/// changes.
#[test]
fn nothing_is_allocated_after_with_room() {
    use people::{Crowd, FLOOR, PERSON, step};
    use sapphire_physics::dynamics::{Ball, Figure, FigureRoom, Led, Limb, MAX_JOINTS, MAX_PARTS, PartShape};
    let _alone = alone();
    let mut two = Crowd::new(3, 0);
    for seat in 0..2 {
        two.sit(seat, Vec3::new(0.0, 0.05, 0.3 * seat as f32), glam::Quat::IDENTITY, Vec3::ZERO);
    }
    let mut three = two.clone();
    three.sit(2, Vec3::new(0.1, 0.4, 0.15), glam::Quat::IDENTITY, Vec3::ZERO);
    // One capsule or two, thicker at one end, or a ball.
    let limb = |way: Vec3, radius| -> Limb {
        [Ball { center: way, radius }, Ball { center: -way, radius: 0.8 * radius }]
    };
    for (place, part) in three.parts.iter_mut().skip(2 * PERSON).flatten().enumerate() {
        let way = if place % 5 == 0 { Vec3::ZERO } else { Vec3::Y * 0.1 };
        let second = place.is_multiple_of(3).then(|| limb(Vec3::X * 0.12, 0.04));
        part.shape = PartShape::Limbs(limb(way, 0.06), second);
    }
    let third = |part: usize| (part >= 2 * PERSON).then(|| three.states[part]);
    let comes: Vec<_> = (0..3 * PERSON).map(third).collect();
    let goes = vec![None; 3 * PERSON];
    let place =
        |part: usize| Led { part, position: two.states[part].position, rotation: glam::Quat::IDENTITY };
    let led = [place(0), place(PERSON + 3)];
    let apart = [[3, PERSON + 3], [4, PERSON + 4]];
    let grounds = [vec![FLOOR], chain::sheet(8)];
    let room = FigureRoom { parts: MAX_PARTS, joints: MAX_JOINTS, limbs: 60, pairs: 1024, contacts: 1024 };
    let mut states = two.states.clone();
    let mut pushes = Vec::with_capacity(room.pairs);
    let mut figure = Figure::with_room(room, &two.desc(), &two.rest).unwrap();
    let counts = counted(|| {
        for turn in 0..20 {
            figure.start(&two.desc(), &two.states).unwrap();
            for number in 0..120 {
                match number {
                    10 => figure.set_apart(apart.into_iter()).unwrap(),
                    20 => figure.change(&three.desc(), &three.rest, &comes).unwrap(),
                    21..50 => {
                        let limb = limb(Vec3::Y * 0.1, 0.06 - 0.001 * number as f32);
                        figure.set_limbs(2 * PERSON + number % PERSON, &limb, None).unwrap();
                    }
                    50 => figure.set_apart(std::iter::empty()).unwrap(),
                    60 => figure.shift(Vec3::X * 64.0).unwrap(),
                    70 => figure.shift(Vec3::X * -64.0).unwrap(),
                    90 => figure.change(&two.desc(), &two.rest, &goes).unwrap(),
                    _ => {}
                }
                if number % 15 == 0 {
                    figure.set_ground(grounds[(turn + number / 15) % 2].iter().copied()).unwrap();
                }
                let led: &[Led] = if number % 40 < 20 { &led } else { &[] };
                figure.step(&step(led), &mut states, Some(&mut pushes)).unwrap();
            }
        }
    });
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++");
}

/// Rigid bodies that come, go, are pushed, kicked by a character and come to rest for 10,000 steps, zones changing under
/// them, beside a plain list of who's there.
#[test]
fn rigid_bodies_never_allocate_and_match_a_plain_list() {
    const COUNT: usize = 40;
    let _alone = alone();
    let zone = || {
        let half_extents = Vec3::new(30.0, 0.5, 30.0);
        let floor = StaticCollider {
            id: ColliderId(0),
            shape: StaticShape::Convex(Shape::Box { half_extents }),
            pose: Pose::at(Vec3::NEG_Y * 0.5),
            memberships: Group::World.mask(),
        };
        let limits =
            RigidLimits { bodies: COUNT as u32, parts: 0, pairs: 1024, contacts: 512, characters: 2 };
        PhysicsWorld::new(vec![floor], 4).unwrap().with_rigid_bodies(&limits).unwrap()
    };
    let (mut world, mut other) = (zone(), zone());
    let player = BodyId(1);
    let all = Group::World | Group::Character | Group::Prop;
    let shape = Shape::Capsule { half_height: 0.55, radius: 0.35 };
    let groups = CollisionGroups::new(Group::Character.mask(), all);
    world.add_body(BodyDesc { id: player, shape, pose: Pose::at(Vec3::Y * 0.91), groups }).unwrap();

    let mut rng = common::Rng(17);
    let mut lists = [[false; COUNT]; 2];
    let (mut slept, mut added, mut removed) = (0, 0, 0);
    let counts = counted(|| {
        for step in 0..10_000_u32 {
            // Left alone for a while now and then, they all come to rest.
            if step % 1000 < 500 && step % 7 == 0 {
                let number = rng.next() % COUNT as u32;
                let id = RigidId(number);
                let there = &mut lists[0][number as usize];
                let place = Vec3::new(rng.range(-4.0, 4.0), rng.range(0.5, 3.0), rng.range(-4.0, 4.0));
                if !*there {
                    let shape = match number % 3 {
                        0 => Shape::Box { half_extents: Vec3::splat(0.3) },
                        1 => Shape::Box { half_extents: Vec3::new(1.5, 0.05, 1.5) },
                        _ => Shape::Capsule { half_height: 0.3, radius: 0.2 },
                    };
                    let desc = RigidDesc {
                        parts: shape.into(),
                        pose: Pose::at(place),
                        groups: CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop),
                        mass: 10.0,
                        friction: 0.5,
                        restitution: 0.1,
                        damping: 0.5,
                        spin_damping: 2.0,
                    };
                    assert!(!world.remove_rigid(id));
                    world.add_rigid(id, &desc).unwrap();
                    *there = true;
                    added += 1;
                } else if step % 2 == 0 {
                    assert!(world.remove_rigid(id));
                    *there = false;
                    removed += 1;
                } else {
                    world.push_rigid(id, Vec3::new(20.0, 30.0, -10.0), place).unwrap();
                }
            }
            if step % 1000 == 990 {
                world.swap_statics(&mut other);
                lists.swap(0, 1);
            }
            world.step(common::DT).unwrap();
            let way = if step % 200 < 100 { Vec3::X } else { Vec3::NEG_X } * 2.0;
            world.move_and_collide(player, way * common::DT, &MoveOptions::default()).unwrap();
            world.set_character(player, if step % 1000 < 500 { way } else { Vec3::ZERO }).unwrap();

            let mut listed = (0..).zip(&lists[0]).filter(|(_, there)| **there).map(|(number, _)| number);
            for body in world.rigid_bodies() {
                assert_eq!(Some(body.id.0), listed.next(), "in step {step}");
                assert!(body.state.position.y > 0.0, "{body:?}");
            }
            assert_eq!(listed.next(), None);
            let stats = world.take_stats();
            assert_eq!(stats.rigid_steps_overflowed, 0);
            slept += u32::from(stats.rigid_bodies > 0 && stats.rigid_awake == 0);
        }
    });
    assert!(
        slept > 100 && added > 100 && removed > 100,
        "{slept} steps asleep, {added} in and {removed} out"
    );
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ in 10,000 steps");
}

/// As many parts as a world has room for, from the first step on: eight to a table, all coming down on each other at once,
/// pushed about, taken out and put back.
#[test]
fn bodies_of_many_parts_never_allocate() {
    const COUNT: u32 = 24;
    let _alone = alone();
    let half_extents = Vec3::new(30.0, 0.5, 30.0);
    let floor = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents }),
        pose: Pose::at(Vec3::NEG_Y * 0.5),
        memberships: Group::World.mask(),
    };
    let parts = COUNT * MAX_RIGID_PARTS as u32;
    let limits = RigidLimits { bodies: COUNT, parts, pairs: 2048, contacts: 1024, characters: 0 };
    let mut world = PhysicsWorld::new(vec![floor], 0).unwrap().with_rigid_bodies(&limits).unwrap();
    let parts: [RigidPart; MAX_RIGID_PARTS] = std::array::from_fn(|at| match at {
        0 => RigidPart::new(Shape::Box { half_extents: Vec3::new(0.7, 0.05, 0.5) }, Pose::at(Vec3::Y * 0.55)),
        _ => {
            let (x, z) = ((at - 1) as f32 * 0.2 - 0.6, (at % 2) as f32 * 0.8 - 0.4);
            RigidPart::new(Shape::Capsule { half_height: 0.2, radius: 0.05 }, Pose::at(Vec3::new(x, 0.25, z)))
        }
    });
    let desc = |id: u32| RigidDesc {
        parts: RigidParts::new(&parts).unwrap(),
        pose: Pose::at(Vec3::new((id % 4) as f32 * 1.2, 0.1 + (id / 4) as f32 * 0.7, 0.0)),
        groups: CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop | Group::Character),
        mass: 20.0,
        friction: 0.5,
        restitution: 0.0,
        damping: 0.05,
        spin_damping: 0.05,
    };
    let counts = counted(|| {
        for id in 0..COUNT {
            world.add_rigid(RigidId(id), &desc(id)).unwrap();
        }
        for step in 0..1200_u32 {
            world.step(common::DT).unwrap();
            assert_eq!(world.take_stats().rigid_steps_overflowed, 0);
            let id = RigidId(step % COUNT);
            if step % 10 == 9 {
                let at = world.rigid_body(id).unwrap().state.position.as_vec3();
                world.push_rigid(id, Vec3::new(20.0, 60.0, 10.0), at).unwrap();
            }
            if step % 50 == 49 {
                assert!(world.remove_rigid(id));
                world.add_rigid(id, &desc(id.0)).unwrap();
            }
        }
        world.restart_rigid_bodies();
        world.step(common::DT).unwrap();
    });
    assert_eq!(world.rigid_bodies().len(), COUNT as usize);
    assert_eq!(counts, [0; 3], "allocations by Rust, Jolt and C++ from the first step on");
}
