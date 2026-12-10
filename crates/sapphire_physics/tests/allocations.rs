//! Rule R6: the fixed step never allocates. Installs `CountingAllocator` as this test binary's
//! global allocator. The answer to M2 D3's second question.

mod common;

use std::alloc::System;

use common::{CHARACTERS, Script, world};
use glam::Vec3;
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, MoveOptions, PhysicsWorld, Pose,
    QueryFilter, RayTally, Shape, ShapeHit, StaticCollider, StaticShape,
};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

/// Two capsules against 226 colliders for 1,000 steps with 20 queries each, counted from the very
/// first step: nothing here needs warming up.
#[test]
fn a_thousand_steps_allocate_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut world = world();
    let mut script = Script::default();
    let mut hits = 0u64;

    let ((), counts) = alloc::count_in_scope(|| {
        for tick in 0..1000 {
            script.step(&mut world, tick, &mut |bytes| hits += bytes.len() as u64);
        }
    });

    assert_eq!(counts.allocations, 0, "{} bytes allocated in the fixed step", counts.bytes);
    assert!(hits > 100_000, "the script must have done something: {hits} bytes logged");
    let stats = world.take_stats();
    assert_eq!(stats.moves, 2000);
    assert_eq!(stats.ray_casts, 8000);
    assert_eq!(stats.overlap_queries, 5000);
    assert!(stats.move_hits > 500, "the capsules must meet things: {stats:?}");
    assert!(stats.overlaps_resolved > 0, "the script must exercise overlaps: {stats:?}");
}

/// The cases `parry3d` runs EPA for, whose `Vec`s the crate's own contact code exists to avoid.
#[test]
fn overlapping_shapes_allocate_nothing() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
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

    let ((), counts) = alloc::count_in_scope(|| {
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

    assert_eq!(counts.allocations, 0, "{} bytes allocated resolving overlaps", counts.bytes);
    assert!(deepest > 0.1, "these starts must overlap: deepest {deepest}");
}

/// A fixed-step spawn, within the capacity the world was built with.
#[test]
fn bodies_come_and_go_without_allocating() {
    assert!(alloc::is_installed());
    if !PER_THREAD_COUNTS {
        return;
    }
    let mut world = world();
    let free = world.body_capacity() - world.body_count();
    assert!(free >= 4);
    let body = |id| BodyDesc {
        id: BodyId(id),
        shape: Shape::Sphere { radius: 0.3 },
        pose: Pose::at(Vec3::new(0.0, 5.0, 0.0)),
        groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
    };

    let ((), counts) = alloc::count_in_scope(|| {
        for _ in 0..100 {
            for id in [500, 400, 600, 300] {
                world.add_body(body(id)).expect("within capacity");
            }
            for id in [400, 300, 600, 500] {
                assert!(world.remove_body(BodyId(id)));
            }
        }
    });

    assert_eq!(counts.allocations, 0, "{} bytes allocated by spawns", counts.bytes);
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

    let ((), counts) = alloc::count_in_scope(|| {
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

    assert_eq!(counts.allocations, 0, "{} bytes allocated over a height field", counts.bytes);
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

    let ((), counts) = alloc::count_in_scope(|| {
        for k in 0..100 {
            let (x, z) = ((k % 10) as f32 * 2.5 - 12.0, (k / 10) as f32 * 2.5 - 12.0);
            under += u32::from(world.ground_over(Vec3::new(x, common::field_ground(x, z) - 3.0, z), 64.0));
            under += u32::from(world.ground_over(Vec3::new(50.0 + x * 0.5, -3.0, z * 0.5), 64.0));
            under += u32::from(world.ground_over(Vec3::new(80.0 + x * 0.1, 0.5, z * 0.1), 64.0));
        }
    });

    assert_eq!(counts.allocations, 0, "{} bytes allocated", counts.bytes);
    assert_eq!(under, 300, "every ray met ground from under it");
    assert_eq!(world.take_stats().ray_casts, 300);
}
