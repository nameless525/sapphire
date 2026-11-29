//! Looking at a world: what tools read is what went in, and reading changes nothing.

use std::alloc::System;

use glam::{Quat, Vec3};
use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HeightField, PhysicsStats, PhysicsWorld,
    Pose, QueryFilter, Shape, StaticCollider, StaticGeometryView, StaticShape, StaticView,
};

#[global_allocator]
static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

const TRIANGLE: [Vec3; 3] = [Vec3::ZERO, Vec3::X, Vec3::Z];

fn turned() -> Pose {
    Pose::new(Vec3::new(1.0, 2.0, 3.0), Quat::from_xyzw(0.0, 0.6, 0.0, 0.8))
}

fn world() -> PhysicsWorld {
    let statics = vec![
        StaticCollider {
            id: ColliderId(7),
            shape: StaticShape::Mesh { vertices: TRIANGLE.to_vec(), indices: vec![[0, 1, 2]] },
            pose: Pose::at(Vec3::Y),
            memberships: Group::World.mask(),
        },
        StaticCollider {
            id: ColliderId(1),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(1.0, 0.5, 2.0) }),
            pose: turned(),
            memberships: Group::World.mask(),
        },
        StaticCollider {
            id: ColliderId(2),
            shape: StaticShape::Convex(Shape::Capsule { half_height: 0.5, radius: 0.25 }),
            pose: Pose::IDENTITY,
            memberships: Group::CameraBlocker.mask(),
        },
        StaticCollider {
            id: ColliderId(3),
            shape: StaticShape::Convex(Shape::Sphere { radius: 2.0 }),
            pose: Pose::at(Vec3::X),
            memberships: Group::World.mask(),
        },
    ];
    let mut world = PhysicsWorld::new(statics, 4).unwrap();
    for (id, shape, pose) in [
        (BodyId(9), Shape::Capsule { half_height: 0.5, radius: 0.3 }, Pose::at(Vec3::Z)),
        (BodyId(2), Shape::Sphere { radius: 0.2 }, turned()),
    ] {
        let groups = CollisionGroups::new(Group::Character.mask(), GroupMask::NONE);
        world.add_body(BodyDesc { id, shape, pose, groups }).unwrap();
    }
    world
}

#[test]
fn statics_read_as_they_were_built_in_id_order() {
    let world = world();
    let statics: Vec<_> = world.statics().collect();
    assert_eq!(statics.iter().map(|view| view.id.0).collect::<Vec<_>>(), [1, 2, 3, 7]);
    assert_eq!(
        statics[0].geometry,
        StaticGeometryView::Convex(Shape::Box { half_extents: Vec3::new(1.0, 0.5, 2.0) })
    );
    assert_eq!(statics[0].pose, turned());
    assert_eq!(
        statics[1].geometry,
        StaticGeometryView::Convex(Shape::Capsule { half_height: 0.5, radius: 0.25 })
    );
    assert_eq!(statics[1].memberships, Group::CameraBlocker.mask());
    assert_eq!(statics[2].geometry, StaticGeometryView::Convex(Shape::Sphere { radius: 2.0 }));
    let StaticGeometryView::Mesh { vertices, triangles } = statics[3].geometry else {
        panic!("{:?}", statics[3].geometry);
    };
    assert_eq!((vertices, triangles), (&TRIANGLE[..], &[[0, 1, 2]][..]));
    assert_eq!(statics[3].pose, Pose::at(Vec3::Y));
}

/// A height field reads as its grid, its heights and its holes (M6 W12b), from which a tool draws its triangles
/// with [`HeightField::square`].
#[test]
fn a_height_field_reads_as_it_went_in() {
    let field = HeightField {
        spacing: 2.0,
        columns: 3,
        rows: 2,
        height_min: -1.0,
        height_max: 3.0,
        heights: vec![0, 100, 200, 300, 400, u16::MAX].into(),
        holes: vec![0b10].into(),
    };
    let collider = StaticCollider {
        id: ColliderId(4),
        shape: StaticShape::HeightField(field.clone()),
        pose: turned(),
        memberships: Group::World.mask(),
    };
    let world = PhysicsWorld::new(vec![collider], 0).unwrap();
    let view = world.statics().next().expect("the field");
    assert_eq!((view.id, view.pose), (ColliderId(4), turned()));
    let StaticGeometryView::HeightField(seen) = view.geometry else {
        panic!("{:?}", view.geometry);
    };
    assert_eq!(seen, &field);
    assert!(seen.square(0, 0).is_some() && seen.square(1, 0).is_none(), "the second square is a hole");
    let corner = Vec3::new(2.0, seen.height(1, 1), 2.0);
    assert_eq!(seen.square(0, 0).unwrap()[0][2], corner, "the first square's +X +Z corner");
    assert_eq!(seen.height(2, 1), 3.0, "the last sample, at the top of its range");
}

#[test]
fn bodies_read_as_they_stand_now_in_id_order() {
    let mut world = world();
    let moved = Pose::at(Vec3::new(4.0, 0.0, 0.0));
    world.set_body_pose(BodyId(9), moved).unwrap();
    let bodies: Vec<_> = world.bodies().collect();
    assert_eq!(bodies.iter().map(|body| body.id.0).collect::<Vec<_>>(), [2, 9]);
    assert_eq!(bodies[0].shape, Shape::Sphere { radius: 0.2 });
    assert_eq!(bodies[0].pose, turned());
    assert_eq!(bodies[1].pose, moved);
    assert_eq!(bodies[1].groups.memberships, Group::Character.mask());
}

fn canonical(world: &PhysicsWorld) -> Vec<u8> {
    let mut bytes = Vec::new();
    world.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
    bytes
}

/// A view that looks every frame can't move a checksum, or fill the stats with its own work.
#[test]
fn looking_changes_no_state_and_no_counter_and_allocates_nothing() {
    assert!(alloc::is_installed());
    let world = world();
    // What a query does to the counters, to show they'd see a read that counted.
    let filter = QueryFilter::new(Group::World.mask());
    world.cast_ray(Vec3::new(0.0, 10.0, 0.0), Vec3::NEG_Y, 100.0, &filter);
    assert_ne!(world.take_stats().ray_casts, 0, "a query counts");

    let before = canonical(&world);
    let ((statics, bodies), counts) = alloc::count_in_scope(|| {
        let mut seen = (0, 0);
        for view in world.statics() {
            seen.0 += 1 + usize::from(matches!(view.geometry, StaticGeometryView::Mesh { .. }));
        }
        for body in world.bodies() {
            seen.1 += usize::from(body.shape.is_valid());
        }
        seen
    });
    assert_eq!((statics, bodies), (5, 2));
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0);
    }
    assert_eq!(canonical(&world), before);
    let at_rest = PhysicsStats { statics: 4, bodies: 2, ..PhysicsStats::default() };
    assert_eq!(world.take_stats(), at_rest, "looking isn't work");
}

/// The statics whose boxes meet a box, found through the tree (M6 A10's ragdolls gather by it), come in ID order,
/// each once, as a walk of every static keeping those whose boxes meet it gives them: for a few, for more than the
/// 64 a pass sorts on the stack, for all and for none. Counted, and with nothing moved or allocated.
#[test]
fn statics_meeting_a_box_come_in_id_order_through_the_tree() {
    // 300 boxes 0.8 m across on a grid a metre apart, their IDs scattered over it (7 is prime to 300).
    let statics = (0..300_u32)
        .map(|k| StaticCollider {
            id: ColliderId(k * 7 % 300),
            shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::splat(0.4) }),
            pose: Pose::at(Vec3::new((k % 20) as f32, 0.0, (k / 20) as f32)),
            memberships: Group::World.mask(),
        })
        .collect();
    let world = PhysicsWorld::new(statics, 0).unwrap();
    let walked = |low: Vec3, high: Vec3| -> Vec<u32> {
        let meets = |view: &StaticView<'_>| {
            let middle = view.pose.position;
            (middle - 0.4).cmple(high).all() && low.cmple(middle + 0.4).all()
        };
        world.statics().filter(meets).map(|view| view.id.0).collect()
    };
    let boxes = [
        (Vec3::new(2.5, -1.0, 2.5), Vec3::new(4.5, 1.0, 4.5)),
        (Vec3::new(-0.5, -1.0, -0.5), Vec3::new(9.5, 1.0, 9.5)),
        (Vec3::splat(-5.0), Vec3::splat(25.0)),
        (Vec3::new(0.0, 3.0, 0.0), Vec3::new(5.0, 4.0, 5.0)),
    ];
    let mut visits = Vec::new();
    for (low, high) in boxes {
        let mut seen = Vec::new();
        let visited = world.statics_meeting(low, high, |view| seen.push(view.id.0));
        assert_eq!(seen, walked(low, high), "the box from {low} to {high}");
        assert_eq!(visited as usize, seen.len());
        visits.push(visited);
    }
    assert_eq!(visits, [4, 100, 300, 0], "a few, past a pass's 64, all and none");

    let before = canonical(&world);
    let (visited, counts) = alloc::count_in_scope(|| {
        let mut visited = 0;
        for (low, high) in boxes {
            visited += world.statics_meeting(low, high, |view| {
                std::hint::black_box(view);
            });
        }
        visited
    });
    assert_eq!(visited, 404);
    if PER_THREAD_COUNTS {
        assert_eq!(counts.allocations, 0);
    }
    assert_eq!(canonical(&world), before);
    let at_rest = PhysicsStats { statics: 300, ..PhysicsStats::default() };
    assert_eq!(world.take_stats(), at_rest, "looking isn't work");
}
