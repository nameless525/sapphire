//! Where two shapes touch along a line or over a face, the point a hit answers is the middle of it, and stays there when a
//! rotation is off by a little. Combat puts a hit's effect there, and hashes it.

use glam::{Quat, Vec3};
use sapphire_math::det::{quat_from_rotation_x, quat_from_rotation_y, quat_from_rotation_z};
use sapphire_physics::{
    ColliderId, Group, GroupMask, HeightField, PhysicsWorld, Pose, QueryFilter, Shape, ShapeHit,
    StaticCollider, StaticShape,
};

const ALL: QueryFilter = QueryFilter::new(GroupMask::ALL);

/// Each has a side at x = 0, facing back along X, that reaches from the first height to the second.
fn targets() -> Vec<(&'static str, StaticShape, Pose, [f32; 2])> {
    let convex = |name, shape, at, reach| (name, StaticShape::Convex(shape), Pose::at(at), reach);
    let boxed = |half: Vec3| Shape::Box { half_extents: half };
    let (columns, rows) = (2, 2);
    let field = HeightField {
        spacing: 8.0,
        columns,
        rows,
        height_min: 0.0,
        height_max: 1.0,
        heights: vec![0; 4].into(),
        holes: vec![0; HeightField::hole_words(columns, rows)].into(),
    };
    vec![
        convex("a wall", boxed(Vec3::new(0.5, 2.0, 3.0)), Vec3::new(0.5, 1.0, 0.0), [-1.0, 3.0]),
        convex("a hit box", boxed(Vec3::new(0.2, 0.4, 0.3)), Vec3::new(0.2, 1.3, 0.0), [0.9, 1.7]),
        convex(
            "a capsule",
            Shape::Capsule { half_height: 0.55, radius: 0.35 },
            Vec3::new(0.35, 1.5, 0.0),
            [0.95, 2.05],
        ),
        (
            "a triangle",
            StaticShape::Mesh {
                vertices: vec![
                    Vec3::new(0.0, -20.0, -20.0),
                    Vec3::new(0.0, 60.0, -20.0),
                    Vec3::new(0.0, -20.0, 60.0),
                ],
                indices: vec![[0, 1, 2]],
            },
            Pose::IDENTITY,
            [-20.0, 40.0],
        ),
        (
            "a triangle 12 km across",
            StaticShape::Mesh {
                vertices: vec![
                    Vec3::new(0.0, -4.0e3, -4.0e3),
                    Vec3::new(0.0, 8.0e3, -4.0e3),
                    Vec3::new(0.0, -4.0e3, 8.0e3),
                ],
                indices: vec![[0, 1, 2]],
            },
            Pose::IDENTITY,
            [-4.0e3, 4.0e3],
        ),
        (
            "a height field",
            StaticShape::HeightField(field),
            Pose::new(Vec3::new(0.0, -4.8, -2.0), quat_from_rotation_z(std::f32::consts::FRAC_PI_2)),
            [-2.8, 3.2],
        ),
    ]
}

/// And what's swept at them, upright, with the heights its near side reaches from and to.
fn movers() -> [(&'static str, Shape, [f32; 2]); 2] {
    [
        ("a capsule", Shape::Capsule { half_height: 0.55, radius: 0.35 }, [0.65, 1.75]),
        ("a box", Shape::Box { half_extents: Vec3::new(0.1, 0.5, 0.1) }, [0.7, 1.7]),
    ]
}

fn world(shape: StaticShape, pose: Pose) -> PhysicsWorld {
    let memberships = Group::World.mask();
    PhysicsWorld::new(vec![StaticCollider { id: ColliderId(1), shape, pose, memberships }], 0)
        .expect("a valid collider")
}

fn swept(world: &PhysicsWorld, shape: &Shape, x: f32, turn: Quat) -> ShapeHit {
    world
        .cast_shape(shape, Pose::new(Vec3::new(x, 1.2, 0.0), turn), Vec3::X, 4.0, &ALL)
        .expect("it's in the way")
}

#[test]
fn a_line_or_a_face_is_touched_at_its_middle_however_it_leans() {
    for (target, target_shape, pose, [low, high]) in targets() {
        let world = world(target_shape, pose);
        for (mover, shape, [from, to]) in movers() {
            let middle = 0.5 * (low.max(from) + high.min(to));
            for lean in [0.0, 1e-7, -1e-7, 1e-5, -1e-5, 1e-4, -1e-4] {
                for turn in [
                    quat_from_rotation_z(lean),
                    quat_from_rotation_x(lean),
                    quat_from_rotation_z(lean) * quat_from_rotation_y(0.3 * lean),
                ] {
                    // From a way off, and from where the round one overlaps it by 5 cm.
                    let starts: &[f32] = if mover == "a box" { &[-3.0] } else { &[-3.0, -0.3] };
                    for &x in starts {
                        let hit = swept(&world, &shape, x, turn);
                        let off = (hit.point - Vec3::new(0.0, middle, 0.0)).abs();
                        assert!(
                            off.x <= 3e-4 && off.y <= 2e-3 && off.z <= 2e-3,
                            "{mover} at {target}, turned {lean}, from {x}: {hit:?} and not {middle}"
                        );
                    }
                }
            }
        }
    }
}

/// And as it leans further, the point goes to the end that touches with no jump on the way.
#[test]
fn the_point_goes_smoothly_from_the_middle_to_the_end_as_a_shape_leans() {
    for (target, target_shape, pose, [_, high]) in targets() {
        let world = world(target_shape, pose);
        for (mover, shape, [_, to]) in movers() {
            let mut before = swept(&world, &shape, -3.0, Quat::IDENTITY).point.y;
            for step in 1..=8000 {
                // Leaning forward: its top touches.
                let turn = quat_from_rotation_z(-1e-5 * step as f32);
                let point = swept(&world, &shape, -3.0, turn).point.y;
                assert!((point - before).abs() <= 0.02, "{mover} at {target}: {before}, then {point}");
                before = point;
            }
            assert!((before - high.min(to)).abs() <= 0.05, "{mover} at {target} ends at {before}");
        }
    }
}

/// A sword that sweeps into a body and a body that runs onto the sword touch it at one place.
#[test]
fn the_point_is_the_same_whichever_of_two_shapes_is_swept() {
    let capsule = |half_height, radius| Shape::Capsule { half_height, radius };
    let boxed = |x, y, z| Shape::Box { half_extents: Vec3::new(x, y, z) };
    let pairs = [
        ("a weapon and a body", capsule(0.5, 0.12), capsule(0.55, 0.35)),
        ("two bodies", capsule(0.55, 0.35), capsule(0.55, 0.35)),
        ("a giant and a body", capsule(2.0, 1.0), capsule(0.55, 0.35)),
        ("a body and a box it reaches past", capsule(0.55, 0.35), boxed(0.3, 0.4, 0.3)),
        ("a box and a body", boxed(0.05, 0.5, 0.05), capsule(0.55, 0.35)),
    ];
    for (name, moving, still) in pairs {
        for up in [0.0, 0.3, -0.3, 0.8] {
            for step in 0..=500 {
                let lean = 1e-4 * step as f32;
                for turn in [
                    quat_from_rotation_z(lean),
                    quat_from_rotation_z(-lean),
                    quat_from_rotation_x(lean),
                    quat_from_rotation_z(-lean) * quat_from_rotation_x(0.5 * lean),
                ] {
                    let (here, there) =
                        (Pose::new(Vec3::new(-3.0, 1.0 + up, 0.0), turn), Pose::at(Vec3::new(0.0, 1.0, 0.0)));
                    let cast = |shape: Shape, from, target: Shape, at, way| {
                        world(StaticShape::Convex(target), at)
                            .cast_shape(&shape, from, way, 4.0, &ALL)
                            .expect("it's in the way")
                    };
                    let one = cast(moving, here, still, there, Vec3::X);
                    let other = cast(still, there, moving, here, Vec3::NEG_X);
                    let apart = other.point + Vec3::X * other.distance - one.point;
                    assert!(
                        apart.length() <= 3e-3,
                        "{name}, {up} up, turned {turn}: {one:?}, and the other way {other:?}"
                    );
                }
            }
        }
    }
}
