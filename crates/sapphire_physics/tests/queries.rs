//! Each query and move against answers worked out by hand, in the comments beside them.

use glam::{Quat, Vec3};
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HitTarget, MoveOptions, Overlaps,
    PhysicsStats, PhysicsWorld, Pose, QueryFilter, Shape, ShapeHit, StaticCollider, StaticShape, WorldError,
};

const ALL: QueryFilter = QueryFilter::new(GroupMask::ALL);
const TOLERANCE: f32 = 2e-4;

#[track_caller]
fn assert_close(actual: f32, expected: f32) {
    assert!((actual - expected).abs() < TOLERANCE, "{actual} is not {expected}");
}

#[track_caller]
fn assert_near(actual: Vec3, expected: Vec3) {
    assert!((actual - expected).length() < TOLERANCE, "{actual} is not {expected}");
}

fn collider(id: u32, shape: Shape, position: Vec3) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Convex(shape),
        pose: Pose::at(position),
        memberships: Group::World.mask(),
    }
}

/// A horizontal triangle big enough to count as a plane near the origin, at height `y`.
fn plane_mesh(id: u32, y: f32) -> StaticCollider {
    StaticCollider {
        id: ColliderId(id),
        shape: StaticShape::Mesh {
            vertices: vec![
                Vec3::new(-100.0, 0.0, -100.0),
                Vec3::new(-100.0, 0.0, 300.0),
                Vec3::new(300.0, 0.0, -100.0),
            ],
            indices: vec![[0, 1, 2]],
        },
        pose: Pose::at(Vec3::new(0.0, y, 0.0)),
        memberships: Group::World.mask(),
    }
}

const UNIT_BOX: Shape = Shape::Box { half_extents: Vec3::ONE };
const SPHERE: Shape = Shape::Sphere { radius: 0.5 };
const CAPSULE: Shape = Shape::Capsule { half_height: 1.0, radius: 0.5 };

fn character(id: u32, position: Vec3) -> BodyDesc {
    BodyDesc {
        id: BodyId(id),
        shape: CAPSULE,
        pose: Pose::at(position),
        groups: CollisionGroups::new(Group::Character.mask(), Group::World | Group::Character),
    }
}

fn world(statics: Vec<StaticCollider>) -> PhysicsWorld {
    PhysicsWorld::new(statics, 8).expect("the test's colliders build")
}

// --- Rays ---

#[test]
fn a_ray_hits_a_box_top() {
    // From (0, 5, 0) straight down to the top of a 1 m half-extent box at the origin: y = 1, 4 away.
    let world = world(vec![collider(7, UNIT_BOX, Vec3::ZERO)]);
    let hit = world.cast_ray(Vec3::new(0.0, 5.0, 0.0), Vec3::NEG_Y, 100.0, &ALL).expect("a hit");
    assert_eq!(hit.target, HitTarget::Static(ColliderId(7)));
    assert_close(hit.distance, 4.0);
    assert_near(hit.point, Vec3::Y);
    assert_near(hit.normal, Vec3::Y);
}

#[test]
fn a_ray_hits_a_sphere_and_a_capsule() {
    // A 2 m sphere at x = 10 is met at x = 8. A capsule of radius 0.5 at z = 5 is met at z = 4.5.
    let world = world(vec![
        collider(1, Shape::Sphere { radius: 2.0 }, Vec3::new(10.0, 0.0, 0.0)),
        collider(2, CAPSULE, Vec3::new(0.0, 0.0, 5.0)),
    ]);
    let sphere = world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &ALL).expect("a hit");
    assert_eq!(sphere.target, HitTarget::Static(ColliderId(1)));
    assert_close(sphere.distance, 8.0);
    assert_near(sphere.normal, Vec3::NEG_X);
    let capsule = world.cast_ray(Vec3::ZERO, Vec3::Z, 100.0, &ALL).expect("a hit");
    assert_eq!(capsule.target, HitTarget::Static(ColliderId(2)));
    assert_close(capsule.distance, 4.5);
    assert_near(capsule.normal, Vec3::NEG_Z);
    // Over the capsule's cylinder, its cap: y = 1 is the cap's center, so at y = 1.3 the sphere of
    // radius 0.5 reaches sqrt(0.25 - 0.09) = 0.4 toward the ray, which meets it at z = 4.6.
    let cap = world.cast_ray(Vec3::new(0.0, 1.3, 0.0), Vec3::Z, 100.0, &ALL).expect("a hit");
    assert_close(cap.distance, 4.6);
}

#[test]
fn a_ray_meets_a_turned_box_on_its_face() {
    // A box at (5, 0, 5) turned 45° about Y has faces square to the diagonal. A ray along that
    // diagonal starts 5√2 from its center and meets the face 1 m short of it.
    // The quaternion's half angle is 22.5°: its sine and cosine, written out.
    let rotation = Quat::from_xyzw(0.0, 0.382_683_43, 0.0, 0.923_879_5);
    let world = world(vec![StaticCollider {
        pose: Pose::new(Vec3::new(5.0, 0.0, 5.0), rotation),
        ..collider(1, UNIT_BOX, Vec3::ZERO)
    }]);
    let diagonal = Vec3::new(1.0, 0.0, 1.0).normalize();
    let hit = world.cast_ray(Vec3::ZERO, diagonal, 100.0, &ALL).expect("a hit");
    assert_close(hit.distance, 5.0 * std::f32::consts::SQRT_2 - 1.0);
    assert_near(hit.normal, -diagonal);
}

#[test]
fn a_ray_hits_a_mesh_from_either_side() {
    // Triangles are two-sided: from 3 m above or 2 m below the plane at y = 0.
    let world = world(vec![plane_mesh(1, 0.0)]);
    let above = world.cast_ray(Vec3::new(1.0, 3.0, 1.0), Vec3::NEG_Y, 100.0, &ALL).expect("from above");
    assert_close(above.distance, 3.0);
    assert_near(above.point, Vec3::new(1.0, 0.0, 1.0));
    assert_near(above.normal, Vec3::Y);
    let below = world.cast_ray(Vec3::new(1.0, -2.0, 1.0), Vec3::Y, 100.0, &ALL).expect("from below");
    assert_close(below.distance, 2.0);
    assert_near(below.normal, Vec3::NEG_Y);
}

#[test]
fn a_ray_at_a_rotated_ramps_shared_edge_never_slips_through_to_the_floor() {
    // The cooked rotation is ten degrees around Z. Footing casts from 0.5 m above the joint.
    let rotation = Quat::from_xyzw(0.0, 0.0, 0.087_155_74, 0.996_194_7);
    let foot = Vec3::new(2.402_931, 0.423_701_52 + 0.08, 1.56);
    for split in [[[0, 1, 2], [2, 1, 3]], [[0, 1, 3], [0, 3, 2]]] {
        for reversed in [false, true] {
            let faces = split.map(|[a, b, c]| if reversed { [c, b, a] } else { [a, b, c] });
            for indices in [faces, [faces[1], faces[0]]] {
                let ramp = StaticCollider {
                    id: ColliderId(2),
                    shape: StaticShape::Mesh {
                        vertices: vec![Vec3::ZERO, Vec3::Z * 4.0, Vec3::X * 4.0, Vec3::new(4.0, 0.0, 4.0)],
                        indices: indices.to_vec(),
                    },
                    pose: Pose::new(Vec3::ZERO, rotation),
                    memberships: Group::World.mask(),
                };
                let world = world(vec![plane_mesh(1, 0.0), ramp]);
                for dx in [-0.001, 0.0, 0.001] {
                    let from = foot + Vec3::X * dx + Vec3::Y * 0.5;
                    let height = from.x * 0.176_326_98; // tan(10°)
                    let hit = world.cast_ray(from, Vec3::NEG_Y, 1.5, &ALL).expect("ramp");
                    assert_eq!(hit.target, HitTarget::Static(ColliderId(2)), "{indices:?}, {dx}");
                    assert!((hit.point.y - height).abs() < 1e-5);
                    assert!((world.floor_below(from, 1.5).unwrap() - height).abs() < 1e-5);
                    assert_eq!(world.ground_over(from - Vec3::Y * 0.6, 1.0), !reversed);
                    assert_near(hit.normal, rotation * Vec3::Y);
                    assert!(world.cast_ray(from, Vec3::NEG_Y, hit.distance, &ALL).is_some());
                    assert!(world.cast_ray(from, Vec3::NEG_Y, hit.distance.next_down(), &ALL).is_none());
                }
                let outside = Vec3::new(foot.x, foot.y, 4.0_f32.next_up());
                let floor = world.cast_ray(outside, Vec3::NEG_Y, 1.0, &ALL).expect("floor");
                assert_eq!(floor.target, HitTarget::Static(ColliderId(1)));
            }
        }
    }
}

/// A ray through a shared edge also runs along the edge of the boxes around the triangles, which are flat here.
/// Each box can round to just past the ray, and with both left out nothing was met.
#[test]
fn a_ray_onto_a_flat_meshs_shared_edges_never_slips_between_its_boxes() {
    const SIDE: u32 = 8;
    let corners = 0..=SIDE;
    let vertices =
        corners.clone().flat_map(|z| corners.clone().map(move |x| Vec3::new(x as f32, 0.0, z as f32)));
    let indices = (0..SIDE).flat_map(|z| {
        (0..SIDE).flat_map(move |x| {
            let a = z * (SIDE + 1) + x;
            let c = a + SIDE + 1;
            [[a, c, c + 1], [a, c + 1, a + 1]]
        })
    });
    let ground = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Mesh { vertices: vertices.collect(), indices: indices.collect() },
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    let world = world(vec![ground]);
    for i in 0..4_000u32 {
        // Along the edges at x = 1 to 7, from both sides and all heights.
        let on = Vec3::new((1 + i % 7) as f32, 0.0, 1.0 + (i * 37 % 600) as f32 * 0.01);
        let lean = Vec3::new((i * 53 % 200) as f32 * 0.01 - 1.0, -1.0, (i * 91 % 200) as f32 * 0.01 - 1.0);
        let way = lean.normalize();
        let length = 0.5 + (i * 17 % 90) as f32 * 0.1;
        let hit = world.cast_ray(on - way * length, way, 20.0, &ALL);
        let hit = hit.unwrap_or_else(|| panic!("the ray along {way} to {on} fell through"));
        assert!((hit.distance - length).abs() < 1e-4, "{on}: {hit:?}, not {length}");
    }
}

/// Rays straight along an axis, on the outer edges and corners of a flat mesh and just off them, from both sides.
/// Such a ray runs in the faces of the tree's boxes, where the time to reach a face is neither early nor late.
#[test]
fn a_ray_along_an_axis_meets_a_flat_meshs_rim_and_nothing_past_it() {
    let square = |side: f32| {
        let at = |x: f32, y: f32| [Vec3::new(x, y, 0.0), Vec3::new(0.0, x, y), Vec3::new(y, 0.0, x)];
        let corners = [at(-side, -side), at(side, -side), at(side, side), at(-side, side), at(0.0, 0.0)];
        [0, 1, 2].map(|axis| corners.map(|corner| corner[axis]).to_vec())
    };
    for (vertices, way) in square(2.0).into_iter().zip([Vec3::Z, Vec3::X, Vec3::Y]) {
        let mesh = StaticCollider {
            id: ColliderId(1),
            shape: StaticShape::Mesh {
                vertices: vertices.clone(),
                indices: vec![[0, 1, 4], [1, 2, 4], [2, 3, 4], [3, 0, 4]],
            },
            pose: Pose::IDENTITY,
            memberships: Group::World.mask(),
        };
        let world = world(vec![mesh]);
        for i in 0..4 {
            for on in [vertices[i], (vertices[i] + vertices[(i + 1) % 4]) * 0.5] {
                // Negated, so the other two parts of the direction are zeros of either sign.
                for way in [way, -way] {
                    let hit = world.cast_ray(on - way * 3.0, way, 3.0, &ALL);
                    assert_eq!(hit.map(|hit| hit.distance), Some(3.0), "along {way} to {on}");
                    assert_eq!(world.cast_ray(on * 1.001 - way * 3.0, way, 9.0, &ALL), None, "past {on}");
                }
            }
        }
    }
}

/// A ray in a slope's own plane meets it edge on, so not at all. Rounding left it facing the slope a hair, and
/// the distance that gave was anywhere: here 2 m, well short of the triangle.
#[test]
fn a_ray_running_in_a_slopes_plane_doesnt_hit_it() {
    let (run, rise) = (1.281_616_9, 1.880_425_2);
    let slope = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Mesh {
            vertices: vec![Vec3::ZERO, Vec3::Z, Vec3::new(run, rise, 0.0)],
            indices: vec![[0, 1, 2]],
        },
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    let world = world(vec![slope]);
    let up = Vec3::new(run, rise, 0.0).normalize();
    let from = Vec3::new(-1.934_437_8, -2.838_262_6, 0.526_801_8);
    assert_eq!(world.cast_ray(from, up, 50.0, &ALL), None);
    // Turned off the plane by a thousandth, it meets the slope where it lies.
    let hit = world.cast_ray(from + Vec3::Y * 0.004, up - Vec3::Y * 0.001, 50.0, &ALL).expect("the slope");
    assert!((3.4..5.8).contains(&hit.distance), "{hit:?}");
}

#[test]
fn a_ray_reports_the_nearest_of_statics_and_bodies() {
    let mut world = world(vec![collider(1, UNIT_BOX, Vec3::new(10.0, 0.0, 0.0))]);
    world.add_body(character(5, Vec3::new(4.0, 0.0, 0.0))).expect("fits");
    // The capsule's surface at x = 3.5 comes before the box's at x = 9.
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &ALL).expect("a hit");
    assert_eq!(hit.target, HitTarget::Body(BodyId(5)));
    assert_close(hit.distance, 3.5);
    // Asked to skip that body, the box.
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &ALL.excluding(BodyId(5))).expect("a hit");
    assert_eq!(hit.target, HitTarget::Static(ColliderId(1)));
    assert_close(hit.distance, 9.0);
    // A static nearer than the body wins too.
    world.set_body_pose(BodyId(5), Pose::at(Vec3::new(20.0, 0.0, 0.0))).expect("valid");
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &ALL).expect("a hit");
    assert_eq!(hit.target, HitTarget::Static(ColliderId(1)));
}

#[test]
fn a_ray_respects_range_groups_and_direction() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::new(10.0, 0.0, 0.0))]);
    // The face is 9 away: not within 8.
    assert!(world.cast_ray(Vec3::ZERO, Vec3::X, 8.0, &ALL).is_none());
    assert!(world.cast_ray(Vec3::ZERO, Vec3::X, 9.5, &ALL).is_some());
    assert!(world.cast_ray(Vec3::ZERO, Vec3::NEG_X, 100.0, &ALL).is_none());
    assert!(world.cast_ray(Vec3::ZERO, Vec3::ZERO, 100.0, &ALL).is_none());
    assert!(world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &QueryFilter::new(Group::Hurtbox.mask())).is_none());
    // A direction needn't be unit length.
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X * 40.0, 100.0, &ALL).expect("a hit");
    assert_close(hit.distance, 9.0);
}

#[test]
fn a_ray_starting_inside_hits_at_once() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO), collider(2, SPHERE, Vec3::new(5.0, 0.0, 0.0))]);
    for (origin, direction) in [(Vec3::ZERO, Vec3::X), (Vec3::new(5.0, 0.1, 0.0), Vec3::Y)] {
        let hit = world.cast_ray(origin, direction, 100.0, &ALL).expect("a hit");
        assert_eq!(hit.distance, 0.0);
        assert_near(hit.point, origin);
        assert_near(hit.normal, -direction);
    }
}

#[test]
fn the_floor_below_is_the_first_scenery_straight_down() {
    // A plane at y = -4 and a unit box on it at x = 10, so its top is at y = -2.
    let mut world = world(vec![plane_mesh(1, -4.0), collider(2, UNIT_BOX, Vec3::new(10.0, -3.0, 0.0))]);
    assert_close(world.floor_below(Vec3::new(0.0, 0.0, 0.0), 256.0).expect("the plane"), -4.0);
    assert_close(world.floor_below(Vec3::new(10.0, 0.0, 0.0), 256.0).expect("the box"), -2.0);
    // A swimmer between the origin and the bed doesn't stand in for it.
    world.add_body(character(5, Vec3::new(0.0, -2.0, 0.0))).expect("fits");
    assert_close(world.floor_below(Vec3::ZERO, 256.0).expect("the plane"), -4.0);
    // Its reach includes its end, and stops there.
    assert_close(world.floor_below(Vec3::ZERO, 4.0).expect("at the end"), -4.0);
    assert!(world.floor_below(Vec3::ZERO, 3.5).is_none());
    // Under everything there's nothing.
    assert!(world.floor_below(Vec3::new(0.0, -5.0, 0.0), 256.0).is_none());
    // Starting inside the box, the floor is where the ray starts.
    assert_close(world.floor_below(Vec3::new(10.0, -2.5, 0.0), 256.0).expect("inside"), -2.5);
    // A camera blocker isn't a floor.
    let mut blocker = collider(3, UNIT_BOX, Vec3::new(-10.0, -3.0, 0.0));
    blocker.memberships = Group::CameraBlocker.mask();
    let world = self::world(vec![plane_mesh(1, -4.0), blocker]);
    assert_close(world.floor_below(Vec3::new(-10.0, 0.0, 0.0), 256.0).expect("the plane"), -4.0);
    // On a solid's top face the floor is where the ray starts. On its underside, flush with it (a dock or a raft
    // whose bottom lies at the water's surface, M6 W2b), the ray leaves it at once and passes it to the bed.
    let world = self::world(vec![plane_mesh(1, -4.0), collider(2, UNIT_BOX, Vec3::new(10.0, -1.0, 0.0))]);
    assert_close(world.floor_below(Vec3::new(10.0, 0.0, 0.0), 256.0).expect("its top"), 0.0);
    assert_close(world.floor_below(Vec3::new(10.0, -2.0, 0.0), 256.0).expect("the plane"), -4.0);
}

/// A box's underside is flush with a point within 0.1 mm of it (M6 W2b's review): authored heights that don't
/// subtract exactly in f32, a surface at 0.5 under a dock centred at 0.7 with a half-height of 0.2, whose underside
/// lies a hair inside 0.5 in the box's own space. Neither ray takes it: the floor under it is the bed, and it is no
/// ground over the surface. A point 1 mm inside is inside the dock.
#[test]
fn a_boxs_underside_is_flush_within_a_tenth_of_a_millimetre() {
    let dock = collider(2, Shape::Box { half_extents: Vec3::new(2.0, 0.2, 2.0) }, Vec3::new(10.0, 0.7, 0.0));
    let world = world(vec![plane_mesh(1, -4.0), dock]);
    let surface = Vec3::new(10.0, 0.5, 0.0);
    assert_close(world.floor_below(surface, 256.0).expect("the bed"), -4.0);
    assert!(!world.ground_over(surface, 256.0), "no ground over the surface");
    let inside = Vec3::new(10.0, 0.501, 0.0);
    assert_close(world.floor_below(inside, 256.0).expect("the dock"), 0.501);
    assert!(world.ground_over(inside, 256.0), "inside the dock");
}

/// Far from the origin the flush tolerance grows with the start, as f32's rounding does: at 2048 m a sea at 2048.1
/// under a dock centred at 2048.4, 0.3 high each way, starts 0.2 mm inside the dock in f32, over 0.1 mm, and is
/// still on its underside (M6 W2b).
#[test]
fn a_boxs_underside_is_flush_two_kilometres_up() {
    let dock =
        collider(2, Shape::Box { half_extents: Vec3::new(2.0, 0.3, 2.0) }, Vec3::new(10.0, 2048.4, 0.0));
    let world = world(vec![plane_mesh(1, 2040.0), dock]);
    let surface = Vec3::new(10.0, 2048.1, 0.0);
    assert_close(world.floor_below(surface, 256.0).expect("the bed"), 2040.0);
    assert!(!world.ground_over(surface, 256.0), "no ground over the surface");
    let inside = Vec3::new(10.0, 2048.11, 0.0);
    assert_close(world.floor_below(inside, 256.0).expect("the dock"), 2048.11);
    assert!(world.ground_over(inside, 256.0), "inside the dock");
}

/// Ground met at a ray's start wins over a box's underside flush with it, whichever the tree holds first: a deck
/// whose underside lies at a water's surface, on a piling whose top is at it, leaves the surface under ground there
/// (M6 W2b).
#[test]
fn a_flush_deck_on_a_piling_at_the_surface_is_ground() {
    let deck =
        || collider(1, Shape::Box { half_extents: Vec3::new(2.0, 0.2, 2.0) }, Vec3::new(10.0, 0.7, 0.0));
    let piling =
        || collider(2, Shape::Box { half_extents: Vec3::new(0.2, 1.0, 0.2) }, Vec3::new(10.0, -0.5, 0.0));
    let surface = Vec3::new(10.0, 0.5, 0.0);
    for statics in [vec![deck(), piling()], vec![piling(), deck()]] {
        let world = world(statics);
        assert!(world.ground_over(surface, 256.0), "on the piling's top, under the deck");
        assert_close(world.floor_below(surface, 256.0).expect("the piling"), 0.5);
    }
    // Beside the piling, the deck alone is over the surface.
    let world = world(vec![deck(), piling()]);
    assert!(!world.ground_over(Vec3::new(11.0, 0.5, 0.0), 256.0), "under the deck alone");
}

/// A frozen surface (M6 V6b) is ground to everything but the water's floor ray, which passes it to the bed: the
/// ice lies at the surface's own height, where the ray starts.
#[test]
fn the_floor_below_passes_ice() {
    let mut ice = plane_mesh(2, -1.0);
    ice.memberships = Group::World | Group::Ice;
    let world = world(vec![plane_mesh(1, -4.0), ice]);
    assert_close(world.floor_below(Vec3::new(0.0, -1.0, 0.0), 256.0).expect("the bed"), -4.0);
    assert_close(world.floor_below(Vec3::ZERO, 256.0).expect("the bed"), -4.0);
    // Anything else asking for the world meets the ice.
    let down = world.cast_ray(Vec3::ZERO, Vec3::NEG_Y, 256.0, &QueryFilter::new(Group::World.mask()));
    assert_eq!(down.map(|hit| hit.target), Some(HitTarget::Static(ColliderId(2))));
    let past = QueryFilter::new(GroupMask::ALL).excluding_colliders(Group::Ice.mask());
    let down = world.cast_ray(Vec3::ZERO, Vec3::NEG_Y, 256.0, &past);
    assert_eq!(down.map(|hit| hit.target), Some(HitTarget::Static(ColliderId(1))));
}

/// A frozen surface (M6 V6b) is no ground over its own water (M6 W2b): the ray up from the surface passes the ice
/// lying there, as the floor's ray down does, and meets the ground over it.
#[test]
fn ground_over_passes_ice() {
    let mut ice = plane_mesh(2, -1.0);
    ice.memberships = Group::World | Group::Ice;
    let world = world(vec![ice]);
    assert!(!world.ground_over(Vec3::new(0.0, -1.0, 0.0), 256.0), "on the ice");
    assert!(!world.ground_over(Vec3::new(0.0, -2.0, 0.0), 256.0), "under the ice");
    // The same plane untagged is ground's top, under which a point lies.
    let world = self::world(vec![plane_mesh(2, -1.0)]);
    assert!(world.ground_over(Vec3::new(0.0, -2.0, 0.0), 256.0), "under ground");
}

/// The plane as [`plane_mesh`] has it, its one triangle wound the other way: facing down.
fn ceiling_mesh(id: u32, y: f32) -> StaticCollider {
    let mut ceiling = plane_mesh(id, y);
    if let StaticShape::Mesh { indices, .. } = &mut ceiling.shape {
        indices[0] = [0, 2, 1];
    }
    ceiling
}

#[test]
fn ground_over_a_point_is_one_sided_grounds_underside_or_a_solid_it_is_in() {
    // Open mesh ground at y = 0, facing up, and a unit box standing on it at x = 10, from y = 0 to 2.
    let world = world(vec![plane_mesh(1, 0.0), collider(2, UNIT_BOX, Vec3::new(10.0, 1.0, 0.0))]);
    let _ = world.take_stats();
    // Under the mesh ground, its underside is over the point; over it, nothing is.
    assert!(world.ground_over(Vec3::new(1.0, -3.0, 1.0), 256.0), "under mesh ground");
    assert!(!world.ground_over(Vec3::new(1.0, 3.0, 1.0), 256.0), "over it");
    // Its reach includes its end, and stops there.
    assert!(world.ground_over(Vec3::new(1.0, -3.0, 1.0), 3.0), "at the end of its reach");
    assert!(!world.ground_over(Vec3::new(1.0, -3.0, 1.0), 2.5), "short of it");
    // Inside the solid box the point is under ground, and over it not; under the mesh ground under the box, the
    // mesh's underside is met first.
    assert!(world.ground_over(Vec3::new(10.0, 1.5, 0.0), 256.0), "inside a solid");
    assert!(!world.ground_over(Vec3::new(10.0, 2.5, 0.0), 256.0), "over a solid");
    assert!(world.ground_over(Vec3::new(10.0, -1.0, 0.0), 256.0), "under the ground under it");
    // Counted as rays, as every cast is.
    assert_eq!(world.take_stats().ray_casts, 7);

    // A solid's underside, and a mesh facing down onto the point, are scenery over it, not ground: the space under
    // a deck, a ceiling or an arch.
    let world = self::world(vec![ceiling_mesh(1, 6.0), collider(2, UNIT_BOX, Vec3::new(10.0, 4.0, 0.0))]);
    assert!(!world.ground_over(Vec3::new(1.0, 3.0, 1.0), 256.0), "under a ceiling");
    assert!(!world.ground_over(Vec3::new(10.0, 1.0, 0.0), 256.0), "under a solid");
    // Flush with its underside too: a dock or a raft whose bottom lies at the water's surface, where the water
    // query starts its ray, leaves the water under it.
    assert!(!world.ground_over(Vec3::new(10.0, 3.0, 0.0), 256.0), "on a solid's underside");
    assert!(!world.ground_over(Vec3::new(1.0, 7.0, 1.0), 256.0), "over the ceiling");
    // Inside a ball or a capsule, above its centre or at it, the point is under ground: the flush rule is a
    // box's alone.
    let ball = collider(1, Shape::Sphere { radius: 1.0 }, Vec3::new(20.0, 1.0, 0.0));
    let capsule = collider(2, Shape::Capsule { half_height: 1.0, radius: 0.5 }, Vec3::new(30.0, 2.0, 0.0));
    let round = self::world(vec![ball, capsule]);
    assert!(round.ground_over(Vec3::new(20.0, 1.5, 0.0), 256.0), "in a ball's upper half");
    assert!(round.ground_over(Vec3::new(20.0, 1.0, 0.0), 256.0), "at a ball's centre");
    assert!(round.ground_over(Vec3::new(20.0, 0.5, 0.0), 256.0), "in a ball's lower half");
    assert!(round.ground_over(Vec3::new(30.0, 3.2, 0.0), 256.0), "in a capsule's upper cap");
    assert!(round.ground_over(Vec3::new(30.0, 2.0, 0.0), 256.0), "at a capsule's centre");
    assert!(round.ground_over(Vec3::new(30.0, 0.8, 0.0), 256.0), "in a capsule's lower cap");
    // Only scenery counts: a camera blocker over the point isn't ground, nor is a body.
    let mut blocker = plane_mesh(1, 0.0);
    blocker.memberships = Group::CameraBlocker.mask();
    let mut world = self::world(vec![blocker]);
    world.add_body(character(5, Vec3::new(1.0, -1.0, 1.0))).expect("fits");
    assert!(!world.ground_over(Vec3::new(1.0, -3.0, 1.0), 256.0), "a camera blocker or a body");
}

// --- A query's range ---

fn in_the_world(id: u32, shape: Shape, position: Vec3) -> BodyDesc {
    BodyDesc {
        id: BodyId(id),
        shape,
        pose: Pose::at(position),
        groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
    }
}

/// What every query says of one target: one world, and where to look from.
struct RangeCase {
    what: &'static str,
    world: PhysicsWorld,
    from: Vec3,
    along: Vec3,
}

fn range_cases() -> Vec<RangeCase> {
    let ball = Shape::Sphere { radius: 1.0 };
    let at = Vec3::new(3.0, 0.0, 0.0);
    let mut body = world(Vec::new());
    body.add_body(in_the_world(1, ball, at)).expect("fits");
    let mut bodies = world(vec![collider(9, UNIT_BOX, Vec3::new(0.0, 50.0, 0.0))]);
    bodies.add_body(in_the_world(1, ball, at)).expect("fits");
    vec![
        RangeCase {
            what: "a sphere alone in the tree",
            world: world(vec![collider(1, ball, at)]),
            from: Vec3::ZERO,
            along: Vec3::X,
        },
        RangeCase {
            what: "a sphere in a tree of two",
            world: world(vec![collider(1, ball, at), collider(2, ball, Vec3::new(0.0, 50.0, 0.0))]),
            from: Vec3::ZERO,
            along: Vec3::X,
        },
        RangeCase {
            what: "a box",
            world: world(vec![collider(1, UNIT_BOX, at)]),
            from: Vec3::ZERO,
            along: Vec3::X,
        },
        RangeCase {
            what: "a mesh",
            world: world(vec![plane_mesh(1, 2.0)]),
            from: Vec3::new(1.0, 7.0, 1.0),
            along: Vec3::NEG_Y,
        },
        RangeCase { what: "a body", world: body, from: Vec3::ZERO, along: Vec3::X },
        RangeCase { what: "a body beside a static", world: bodies, from: Vec3::ZERO, along: Vec3::X },
    ]
}

/// A range is the distance a query is asked about, its end included, for first hits as for all of
/// them: what touches at exactly that distance is within it, and a float short of it isn't.
#[test]
fn a_querys_range_includes_its_end() {
    let mut hits = [ShapeHit::NONE; 4];
    for case in range_cases() {
        let RangeCase { what, world, from, along } = case;
        let ray = |limit: f32| world.cast_ray(from, along, limit, &ALL).map(|hit| hit.distance);
        let touches = ray(100.0).unwrap_or_else(|| panic!("{what}: a ray should reach it"));
        assert_eq!(ray(touches), Some(touches), "{what}: a ray that ends on it");
        assert_eq!(ray(touches.next_up()), Some(touches), "{what}: a ray a float past it");
        assert_eq!(ray(touches.next_down()), None, "{what}: a ray a float short of it");

        let ball = Shape::Sphere { radius: 1.0 };
        let pose = Pose::at(from);
        let first = |limit: f32| world.cast_shape(&ball, pose, along, limit, &ALL).map(|hit| hit.distance);
        let touches = first(100.0).unwrap_or_else(|| panic!("{what}: a cast should reach it"));
        assert_eq!(first(touches), Some(touches), "{what}: a cast that ends on it");
        assert_eq!(first(touches.next_up()), Some(touches), "{what}: a cast a float past it");
        assert_eq!(first(touches.next_down()), None, "{what}: a cast a float short of it");
        let mut all = |limit: f32| {
            let found = world.cast_shape_all(&ball, pose, along, limit, &ALL, &mut hits);
            (found.written == 1).then_some(hits[0].distance)
        };
        assert_eq!(all(touches), Some(touches), "{what}: all hits, ending on it");
        assert_eq!(all(touches.next_up()), Some(touches), "{what}: all hits, a float past it");
        assert_eq!(all(touches.next_down()), None, "{what}: all hits, a float short of it");
    }
}

/// A range of nothing still says what a shape starts in or on, and the two kinds of query say the same.
#[test]
fn a_range_of_nothing_says_what_a_shape_starts_in() {
    let ball = Shape::Sphere { radius: 1.0 };
    let mut hits = [ShapeHit::NONE; 4];
    // The sphere at the origin against one at these distances, as a static and as a body.
    for (apart, found, what) in [(1.5, true, "overlapping"), (2.0, true, "touching"), (2.5, false, "apart")] {
        let at = Vec3::new(apart, 0.0, 0.0);
        let mut body = world(Vec::new());
        body.add_body(in_the_world(1, ball, at)).expect("fits");
        for world in [world(vec![collider(1, ball, at)]), body] {
            let first = world.cast_shape(&ball, Pose::IDENTITY, Vec3::X, 0.0, &ALL);
            assert_eq!(first.is_some(), found, "first hit, {what}");
            let all = world.cast_shape_all(&ball, Pose::IDENTITY, Vec3::X, 0.0, &ALL, &mut hits);
            assert_eq!(all.written == 1, found, "all hits, {what}");
            if let Some(first) = first {
                assert_eq!(first.distance, 0.0, "{what}");
                assert_eq!(first, hits[0], "{what}");
                assert_eq!(first.started_overlapping, apart < 2.0, "{what}");
            }
        }
    }
    // A ray from inside something, with no range at all.
    let world = world(vec![collider(1, ball, Vec3::ZERO)]);
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 0.0, &ALL).expect("it starts inside");
    assert_eq!(hit.distance, 0.0);
}

/// A range under nothing has no path to sweep, whatever the shape starts in, and the two kinds of
/// query say the same. Cores that overlap are where a sweep once answered anyway: it asks about them
/// before it looks at the range.
#[test]
fn a_negative_range_says_nothing_even_inside_something() {
    let ball = Shape::Sphere { radius: 1.0 };
    let mut hits = [ShapeHit::NONE; 4];
    // A sphere's core is its center, so at no distance the cores are one point; a box has no radius,
    // so a sphere's center within one overlaps its core too.
    let solid = Shape::Box { half_extents: Vec3::ONE };
    for (target, apart, what) in [
        (ball, 0.0, "cores overlapping"),
        (solid, 0.5, "inside a box"),
        (ball, 1.5, "overlapping"),
        (ball, 2.0, "touching"),
        (ball, 2.5, "apart"),
    ] {
        let at = Vec3::new(apart, 0.0, 0.0);
        let mut body = world(Vec::new());
        body.add_body(in_the_world(1, target, at)).expect("fits");
        for world in [world(vec![collider(1, target, at)]), body] {
            for range in [-1.0, -1e-3, f32::MIN] {
                let first = world.cast_shape(&ball, Pose::IDENTITY, Vec3::X, range, &ALL);
                assert_eq!(first, None, "first hit, {what}, range {range}");
                let all = world.cast_shape_all(&ball, Pose::IDENTITY, Vec3::X, range, &ALL, &mut hits);
                assert_eq!(all, Overlaps::default(), "all hits, {what}, range {range}");
            }
        }
    }
}

#[test]
fn a_move_squeezed_with_no_way_out_says_so() {
    let wall = Shape::Box { half_extents: Vec3::new(0.5, 5.0, 5.0) };
    // Radius 0.5, so a body needs a gap of 1 and the skins: each push out of one wall goes into the other.
    let squeeze = |gap: f32, from: f32| {
        moving_world(
            vec![
                collider(1, wall, Vec3::new(-0.5 - gap / 2.0, 0.0, 0.0)),
                collider(2, wall, Vec3::new(0.5 + gap / 2.0, 0.0, 0.0)),
            ],
            Vec3::new(from, 0.0, 0.0),
        )
    };
    let options = MoveOptions::default();
    for (gap, from) in [(0.8, 0.0), (0.8, 0.05), (0.5, -0.13), (0.99, 0.0)] {
        let (mut world, id) = squeeze(gap, from);
        // Move after move, since the pushes can come back to where they started and add up to nothing.
        for tick in 0..3 {
            let outcome = world.move_and_collide(id, Vec3::new(0.0, 0.0, 0.1), &options).expect("moves");
            let what = format!("a gap of {gap} from {from}, move {tick}: {outcome:?}");
            assert!(outcome.started_overlapping(), "{what}");
            assert!(outcome.still_overlapping, "{what}");
            let stats = world.take_stats();
            assert_eq!((stats.overlaps_resolved, stats.overlaps_unresolved), (0, 1), "{what}");
        }
    }

    // Room enough: pushed clear of both, and it says that.
    let (mut world, id) = squeeze(1.5, 0.0);
    world.set_body_pose(id, Pose::at(Vec3::new(0.5, 0.0, 0.0))).expect("it's there");
    let outcome = world.move_and_collide(id, Vec3::ZERO, &options).expect("moves");
    assert!(outcome.started_overlapping(), "{outcome:?}");
    assert!(!outcome.still_overlapping, "{outcome:?}");
    let stats = world.take_stats();
    assert_eq!((stats.overlaps_resolved, stats.overlaps_unresolved), (1, 0));
    let outcome = world.move_and_collide(id, Vec3::ZERO, &options).expect("moves");
    assert!(!outcome.started_overlapping() && !outcome.still_overlapping, "{outcome:?}");
}

/// Taking the end of a range in changes who wins no tie: a static over a body and a lower ID over a
/// higher, wherever the tie falls.
#[test]
fn ties_at_a_querys_limit_go_as_every_tie_does() {
    let ball = Shape::Sphere { radius: 1.0 };
    let (near, far) = (Vec3::new(3.0, 0.0, 0.0), Vec3::new(-3.0, 0.0, 0.0));
    // A ray from the origin touches each after 2, and a cast of this size after 1, both exactly: each
    // pair is where the limit falls on the tie, a float past it, and well past it.
    let limits = [(2.0, 1.0), (2.0_f32.next_up(), 1.0_f32.next_up()), (100.0, 100.0)];
    let hits_first = |world: &PhysicsWorld, target: HitTarget| {
        for (ray, cast) in limits {
            let by_ray = world.cast_ray(Vec3::ZERO, Vec3::X, ray, &ALL).expect("a ray reaches it");
            assert_eq!((by_ray.target, by_ray.distance), (target, 2.0), "within {ray}");
            let by_cast =
                world.cast_shape(&ball, Pose::IDENTITY, Vec3::X, cast, &ALL).expect("a cast reaches it");
            assert_eq!((by_cast.target, by_cast.distance), (target, 1.0), "within {cast}");
        }
    };
    // A static and a body, and the body's ID lower.
    let mut mixed = world(vec![collider(9, ball, near), collider(8, ball, far)]);
    mixed.add_body(in_the_world(1, ball, near)).expect("fits");
    hits_first(&mixed, HitTarget::Static(ColliderId(9)));
    // Two bodies, added high to low.
    let mut bodies = world(Vec::new());
    bodies.add_body(in_the_world(5, ball, near)).expect("fits");
    bodies.add_body(in_the_world(2, ball, near)).expect("fits");
    hits_first(&bodies, HitTarget::Body(BodyId(2)));
}

/// A surface several skins beyond the motion doesn't stop the body.
#[test]
fn a_surface_at_the_end_of_a_moves_reach_doesnt_stop_it() {
    let options = MoveOptions::default();
    let motion = 0.5;
    let touches_after = motion + 4.0 * options.skin;
    // A radius of 0.5 and of 1 touch 1.5 apart.
    let target = collider(1, Shape::Sphere { radius: 1.0 }, Vec3::new(touches_after + 1.5, 0.0, 0.0));
    let mut world = world(vec![target]);
    let body = BodyDesc {
        id: BodyId(1),
        shape: SPHERE,
        pose: Pose::IDENTITY,
        groups: CollisionGroups::new(Group::Character.mask(), Group::World.mask()),
    };
    world.add_body(body).expect("fits");
    let outcome = world.move_and_collide(BodyId(1), Vec3::X * motion, &options).expect("moves");
    assert!(outcome.hits().is_empty(), "{:?}", outcome.hits());
    assert_close(outcome.position.x, motion);
}

// --- Shape casts ---

#[test]
fn shapes_cast_down_onto_a_box() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    // Each starts at y = 5 over a top at y = 1. A sphere's underside is 0.5 below its center, a
    // capsule's 1.5, a half-metre box's 0.5.
    let casts = [(SPHERE, 3.5), (CAPSULE, 2.5), (Shape::Box { half_extents: Vec3::splat(0.5) }, 3.5)];
    for (shape, expected) in casts {
        let hit = world
            .cast_shape(&shape, Pose::at(Vec3::new(0.0, 5.0, 0.0)), Vec3::NEG_Y, 10.0, &ALL)
            .expect("a hit");
        assert_eq!(hit.target, HitTarget::Static(ColliderId(1)));
        assert_close(hit.distance, expected);
        assert_close(hit.fraction, expected / 10.0);
        assert_near(hit.normal, Vec3::Y);
        assert_close(hit.point.y, 1.0);
        assert!(!hit.started_overlapping);
    }
}

#[test]
fn shapes_cast_against_round_targets() {
    let world = world(vec![
        collider(1, Shape::Sphere { radius: 2.0 }, Vec3::new(10.0, 0.0, 0.0)),
        collider(2, CAPSULE, Vec3::new(0.0, 0.0, 10.0)),
    ]);
    // Radii 1 and 2 with centers 10 apart touch after 7. The point is on the target, at x = 8.
    let ball = Shape::Sphere { radius: 1.0 };
    let hit = world.cast_shape(&ball, Pose::IDENTITY, Vec3::X, 20.0, &ALL).expect("a hit");
    assert_eq!(hit.target, HitTarget::Static(ColliderId(1)));
    assert_close(hit.distance, 7.0);
    assert_near(hit.normal, Vec3::NEG_X);
    assert_near(hit.point, Vec3::new(8.0, 0.0, 0.0));
    // Two upright capsules of radius 0.5, cylinders side by side, touch when 1 apart: after 9.
    let hit = world.cast_shape(&CAPSULE, Pose::IDENTITY, Vec3::Z, 20.0, &ALL).expect("a hit");
    assert_eq!(hit.target, HitTarget::Static(ColliderId(2)));
    assert_close(hit.distance, 9.0);
    assert_near(hit.normal, Vec3::NEG_Z);
}

#[test]
fn a_turned_cast_shape_uses_its_turn() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    // A half turn about X keeps a capsule upright, so nothing changes: 2.5 as before. A quarter
    // turn about X (sin and cos of 45° below) lays it flat: its underside is only 0.5 down, so 3.5.
    let half_turn = Quat::from_xyzw(1.0, 0.0, 0.0, 0.0);
    let start = Vec3::new(0.0, 5.0, 0.0);
    let hit =
        world.cast_shape(&CAPSULE, Pose::new(start, half_turn), Vec3::NEG_Y, 10.0, &ALL).expect("a hit");
    assert_close(hit.distance, 2.5);
    let s = std::f32::consts::FRAC_1_SQRT_2;
    let flat = Quat::from_xyzw(s, 0.0, 0.0, s);
    let hit = world.cast_shape(&CAPSULE, Pose::new(start, flat), Vec3::NEG_Y, 10.0, &ALL).expect("a hit");
    assert_close(hit.distance, 3.5);
}

#[test]
fn a_shape_cast_hits_a_mesh() {
    let world = world(vec![plane_mesh(1, 2.0)]);
    let hit = world
        .cast_shape(&CAPSULE, Pose::at(Vec3::new(1.0, 7.0, 1.0)), Vec3::NEG_Y, 10.0, &ALL)
        .expect("a hit");
    assert_close(hit.distance, 3.5); // 7 - 1.5 down to 2.
    assert_near(hit.normal, Vec3::Y);
    assert_close(hit.point.y, 2.0);
    // A turned mesh: a half turn about Z flips its triangle's X, so it spans x from -300 to 100 and
    // still holds the point below; and the normal still faces the cast.
    let flipped = StaticCollider {
        pose: Pose::new(Vec3::new(0.0, 2.0, 0.0), Quat::from_xyzw(0.0, 0.0, 1.0, 0.0)),
        ..plane_mesh(1, 2.0)
    };
    let turned = self::world(vec![flipped]);
    let hit = turned
        .cast_shape(&CAPSULE, Pose::at(Vec3::new(1.0, 7.0, 1.0)), Vec3::NEG_Y, 10.0, &ALL)
        .expect("a hit");
    assert_close(hit.distance, 3.5);
    assert_near(hit.normal, Vec3::Y);
}

#[test]
fn a_cast_starting_in_something_says_so_whichever_way_it_goes() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    for direction in [Vec3::X, Vec3::Y, Vec3::NEG_Y] {
        for shape in [SPHERE, CAPSULE, Shape::Box { half_extents: Vec3::splat(0.25) }] {
            let hit = world
                .cast_shape(&shape, Pose::at(Vec3::new(0.0, 0.5, 0.0)), direction, 5.0, &ALL)
                .expect("a hit");
            assert_eq!(hit.distance, 0.0, "{shape:?}");
            assert!(hit.started_overlapping, "{shape:?}");
        }
    }
}

#[test]
fn a_sweep_follows_the_static_groups_when_zones_trade_places() {
    let mut first = world(vec![collider(1, SPHERE, Vec3::X * 2.0)]);
    let mut other = collider(2, SPHERE, Vec3::X * 2.0);
    other.memberships = Group::CameraBlocker.mask();
    let mut second = world(vec![other]);
    first.swap_statics(&mut second);
    let check = |world: &PhysicsWorld, group: Group, id| {
        let mut hits = [ShapeHit::NONE];
        let filter = QueryFilter::new(group.mask());
        let found = world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, 3.0, &filter, &mut hits);
        assert_eq!(found, Overlaps { found: 1, written: 1 });
        assert_eq!(hits[0].target, HitTarget::Static(ColliderId(id)));
    };
    check(&first, Group::CameraBlocker, 2);
    check(&second, Group::World, 1);
    check(&first.statics_copy(), Group::CameraBlocker, 2);
}

#[test]
fn cast_shape_all_sorts_and_keeps_the_nearest() {
    // Spheres along +x at 2, 4, 6 and 8, each 0.5 in radius. A 0.5 sphere from the origin touches
    // each 1 before its center: at 1, 3, 5 and 7. Listed out of order, so IDs and places differ.
    let mut world = world(vec![
        collider(4, SPHERE, Vec3::new(8.0, 0.0, 0.0)),
        collider(1, SPHERE, Vec3::new(4.0, 0.0, 0.0)),
        collider(3, SPHERE, Vec3::new(2.0, 0.0, 0.0)),
    ]);
    world
        .add_body(BodyDesc {
            id: BodyId(9),
            shape: SPHERE,
            pose: Pose::at(Vec3::new(6.0, 0.0, 0.0)),
            groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
        })
        .expect("fits");

    let mut hits = [ShapeHit::NONE; 8];
    let found = world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, 20.0, &ALL, &mut hits);
    assert_eq!(found, Overlaps { found: 4, written: 4 });
    let order: Vec<HitTarget> = hits[..4].iter().map(|hit| hit.target).collect();
    assert_eq!(
        order,
        [
            HitTarget::Static(ColliderId(3)),
            HitTarget::Static(ColliderId(1)),
            HitTarget::Body(BodyId(9)),
            HitTarget::Static(ColliderId(4)),
        ]
    );
    for (hit, expected) in hits[..4].iter().zip([1.0, 3.0, 5.0, 7.0]) {
        assert_close(hit.distance, expected);
    }

    // Two fit: the two nearest stay, the count says what was lost, and the stats notice.
    let mut two = [ShapeHit::NONE; 2];
    world.take_stats();
    let found = world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, 20.0, &ALL, &mut two);
    assert_eq!(found, Overlaps { found: 4, written: 2 });
    assert_eq!(two[0].target, HitTarget::Static(ColliderId(3)));
    assert_eq!(two[1].target, HitTarget::Static(ColliderId(1)));
    assert_eq!(world.take_stats().results_dropped, 2);

    // Range cuts the list; a group narrows it to the hurtbox alone, as M2 D4 will ask.
    let found = world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, 3.5, &ALL, &mut hits);
    assert_eq!(found.found, 2);
    let hurtboxes = QueryFilter::new(Group::Hurtbox.mask());
    let found = world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, 20.0, &hurtboxes, &mut hits);
    assert_eq!(found.found, 1);
    assert_eq!(hits[0].target, HitTarget::Body(BodyId(9)));
    assert_close(hits[0].distance, 5.0);
}

// --- Overlaps and penetration ---

#[test]
fn overlaps_list_what_a_shape_touches() {
    // Box top at y = 1. A sphere of radius 1 reaches it from y = 2 exactly: 0.5 above stays clear,
    // 0.5 below overlaps.
    let mut world =
        world(vec![collider(2, UNIT_BOX, Vec3::ZERO), collider(1, UNIT_BOX, Vec3::new(1.0, 0.0, 0.0))]);
    world.add_body(character(3, Vec3::new(0.0, 1.5, 5.0))).expect("fits");
    let ball = Shape::Sphere { radius: 1.0 };
    let mut out = [HitTarget::Body(BodyId(0)); 4];
    assert_eq!(world.overlap(&ball, Pose::at(Vec3::new(0.0, 2.5, 0.0)), &ALL, &mut out).found, 0);
    let found = world.overlap(&ball, Pose::at(Vec3::new(0.0, 1.5, 0.0)), &ALL, &mut out);
    assert_eq!(found, Overlaps { found: 2, written: 2 });
    assert_eq!(
        out[..2],
        [HitTarget::Static(ColliderId(1)), HitTarget::Static(ColliderId(2))],
        "sorted by ID"
    );
    // Beside the capsule, whose axis stands at z = 5 with a radius of 0.5. Radii together reach 1.5:
    // from z = 3.75 they overlap, and from z = 3.25 they don't. The boxes are out of reach of both.
    let found = world.overlap(&ball, Pose::at(Vec3::new(0.0, 1.5, 3.75)), &ALL, &mut out);
    assert_eq!(found.found, 1);
    assert_eq!(out[0], HitTarget::Body(BodyId(3)));
    assert_eq!(world.overlap(&ball, Pose::at(Vec3::new(0.0, 1.5, 3.25)), &ALL, &mut out).found, 0);
    // Filters.
    let found =
        world.overlap(&ball, Pose::at(Vec3::new(0.0, 1.5, 3.75)), &ALL.excluding(BodyId(3)), &mut out);
    assert_eq!(found.found, 0);
    let found = world.overlap(
        &ball,
        Pose::at(Vec3::new(0.0, 1.5, 0.0)),
        &QueryFilter::new(Group::Hurtbox.mask()),
        &mut out,
    );
    assert_eq!(found.found, 0);
    // A buffer too small keeps the lowest IDs.
    let mut one = [HitTarget::Body(BodyId(0)); 1];
    let found = world.overlap(&ball, Pose::at(Vec3::new(0.0, 1.5, 0.0)), &ALL, &mut one);
    assert_eq!(found, Overlaps { found: 2, written: 1 });
    assert_eq!(one[0], HitTarget::Static(ColliderId(1)));
}

#[test]
fn overlaps_reach_mesh_triangles() {
    let world = world(vec![plane_mesh(1, 0.0)]);
    let mut out = [HitTarget::Body(BodyId(0)); 2];
    let ball = Shape::Sphere { radius: 1.0 };
    assert_eq!(world.overlap(&ball, Pose::at(Vec3::new(1.0, 1.25, 1.0)), &ALL, &mut out).found, 0);
    assert_eq!(world.overlap(&ball, Pose::at(Vec3::new(1.0, 0.75, 1.0)), &ALL, &mut out).found, 1);
    assert_eq!(world.overlap(&CAPSULE, Pose::at(Vec3::new(1.0, 1.25, 1.0)), &ALL, &mut out).found, 1);
}

/// Boxes edge to edge, touching along X and Z both: rounding may call that a touch or a miss, but a
/// centimetre in is always one, and a centimetre out never is.
#[test]
fn a_box_edge_to_edge_with_a_turned_box_answers() {
    /// The sine and cosine of half a quarter turn.
    const HALF: f32 = std::f32::consts::FRAC_1_SQRT_2;
    // By half extents of (1, 0.25, 0.25) turned a quarter about Z, so (0.25, 1, 0.25) in the world, against
    // (1.25, 0.75, 0.5) turned a quarter about Y, so (0.5, 0.75, 1.25): 0.75 apart on X, and 1.5 on Z.
    let probe = Shape::Box { half_extents: Vec3::new(1.0, 0.25, 0.25) };
    let target = Shape::Box { half_extents: Vec3::new(1.25, 0.75, 0.5) };
    let probe_turn = Quat::from_xyzw(0.0, 0.0, HALF, HALF);
    let target_turn = Quat::from_xyzw(0.0, HALF, 0.0, HALF);
    let mut out = [HitTarget::Body(BodyId(0)); 1];
    for (step_x, step_z) in (-16..16).flat_map(|x| (-16..16).map(move |z| (x, z))) {
        let center = Vec3::new(step_x as f32 * 0.25, -2.75, step_z as f32 * 0.25);
        let mut turned = collider(1, target, center);
        turned.pose.rotation = target_turn;
        let world = world(vec![turned]);
        let mut found = |apart: f32| {
            let at = center + Vec3::new(0.75 + apart, 1.5, 1.5 + apart);
            world.overlap(&probe, Pose::new(at, probe_turn), &ALL, &mut out).found
        };
        found(0.0);
        assert_eq!(found(-0.01), 1, "a centimetre into the box at {center}");
        assert_eq!(found(0.01), 0, "a centimetre clear of the box at {center}");
    }
}

#[test]
fn penetration_finds_the_way_out() {
    let world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    // A capsule's underside is 1.5 below its center: at y = 2.25 it's 0.25 into the top at y = 1.
    let found = world.penetration(&CAPSULE, Pose::at(Vec3::new(0.0, 2.25, 0.0)), &ALL).expect("overlaps");
    assert_eq!(found.target, HitTarget::Static(ColliderId(1)));
    assert_near(found.normal, Vec3::Y);
    assert_close(found.depth, 0.25);
    assert_near(found.point, Vec3::Y);
    // Beside the box: 0.5 radius at x = 1.25 is 0.25 into the +x face.
    let found = world.penetration(&CAPSULE, Pose::at(Vec3::new(1.25, 0.0, 0.0)), &ALL).expect("overlaps");
    assert_near(found.normal, Vec3::X);
    assert_close(found.depth, 0.25);
    // Core inside: at x = 0.75 the nearest face is +x, 0.25 away, plus the radius.
    let found = world.penetration(&SPHERE, Pose::at(Vec3::new(0.75, 0.0, 0.0)), &ALL).expect("overlaps");
    assert_near(found.normal, Vec3::X);
    assert_close(found.depth, 0.75);
    // Clear, and a box, which has no core to measure from.
    assert!(world.penetration(&CAPSULE, Pose::at(Vec3::new(0.0, 2.75, 0.0)), &ALL).is_none());
    assert!(world.penetration(&UNIT_BOX, Pose::at(Vec3::new(0.0, 1.5, 0.0)), &ALL).is_none());
}

#[test]
fn penetration_takes_the_deepest_and_reads_meshes() {
    let world = world(vec![plane_mesh(1, 0.0), collider(2, UNIT_BOX, Vec3::new(3.0, 1.0, 0.0))]);
    // A sphere of radius 0.5 at y = 0.25: into the plane by 0.25, and at x = 1.6 into the box's -x
    // face, at x = 2, by 0.1.
    let found = world.penetration(&SPHERE, Pose::at(Vec3::new(1.6, 0.25, 0.0)), &ALL).expect("overlaps");
    assert_eq!(found.target, HitTarget::Static(ColliderId(1)));
    assert_near(found.normal, Vec3::Y);
    assert_close(found.depth, 0.25);
    assert_near(found.point, Vec3::new(1.6, 0.0, 0.0));
}

/// What [`sapphire_physics::Penetration`] promises: moving along its normal by its depth separates the
/// shapes, from one target, wherever they stand. `what` says which pair, and its depth is returned.
#[track_caller]
fn depth_separates(what: impl std::fmt::Display, target: Shape, at: Pose, shape: Shape, pose: Pose) -> f32 {
    let collider = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Convex(target),
        pose: at,
        memberships: Group::World.mask(),
    };
    let world = PhysicsWorld::new(vec![collider], 0).expect("the test collider builds");
    let found = world.penetration(&shape, pose, &ALL).unwrap_or_else(|| panic!("{what}: they overlap"));
    assert!(found.depth > 0.0, "{what}: {found:?}");
    assert!((found.normal.length() - 1.0).abs() < 1e-5, "{what}: {found:?}");
    let out = Pose { position: pose.position + found.normal * (found.depth + 1e-4), ..pose };
    let left = world.penetration(&shape, out, &ALL);
    assert_eq!(left, None, "{what}: out by {} along {} wasn't enough", found.depth, found.normal);
    found.depth
}

fn capsule(half_height: f32, radius: f32) -> Shape {
    Shape::Capsule { half_height, radius }
}

/// Upright capsules on one line whose cores overlap: only their radii are in the way going sideways,
/// and going up they'd have their whole lengths to clear.
#[test]
fn capsules_along_one_line_leave_sideways_by_their_radii() {
    let character = capsule(0.5, 0.3);
    let rows = [
        ("thin and identical", capsule(0.55, 0.1), Vec3::ZERO, 0.2),
        ("characters, identical", character, Vec3::ZERO, 0.6),
        ("characters, one a little up", character, Vec3::new(0.0, 0.3, 0.0), 0.6),
        ("characters, one a little down", character, Vec3::new(0.0, -0.3, 0.0), 0.6),
        ("characters, cores only just overlapping", character, Vec3::new(0.0, 0.99, 0.0), 0.6),
    ];
    for (what, shape, offset, radii) in rows {
        let depth = depth_separates(what, shape, Pose::IDENTITY, shape, Pose::at(offset));
        assert_close(depth, radii);
    }
    // Different lengths and sizes.
    let depth = depth_separates(
        "long and short",
        capsule(10.0, 0.1),
        Pose::IDENTITY,
        capsule(0.5, 0.3),
        Pose::IDENTITY,
    );
    assert_close(depth, 0.4);
    // Far from the origin, and lying down on one line.
    let lying = Quat::from_xyzw(std::f32::consts::FRAC_1_SQRT_2, 0.0, 0.0, std::f32::consts::FRAC_1_SQRT_2);
    let at = Vec3::new(40.0, -3.0, 60.0);
    let depth = depth_separates(
        "lying",
        character,
        Pose::new(at, lying),
        character,
        Pose::new(at + Vec3::new(0.0, 0.0, 0.2), lying),
    );
    assert_close(depth, 0.6);
}

/// A sphere and a capsule with a center exactly on the other's core, and spheres on one point.
#[test]
fn a_sphere_on_a_core_leaves_by_their_radii() {
    let ball = Shape::Sphere { radius: 0.25 };
    let character = capsule(0.5, 0.3);
    let up = Pose::at(Vec3::new(0.0, 0.2, 0.0));
    assert_close(depth_separates("a sphere in a capsule", character, Pose::IDENTITY, ball, up), 0.55);
    assert_close(depth_separates("a capsule round a sphere", ball, up, character, Pose::IDENTITY), 0.55);
    assert_close(depth_separates("spheres on one point", ball, up, ball, up), 0.5);
}

/// Capsules whose cores cross at any angle, anywhere along them: a way out at right angles to both
/// takes just their radii, which no direction can better.
#[test]
fn crossing_capsules_leave_at_right_angles_to_both() {
    let mut state = 0x9e37_79b9_u32;
    let mut unit = move || {
        state ^= state << 13;
        state ^= state >> 17;
        state ^= state << 5;
        (state >> 8) as f32 / (1u32 << 24) as f32
    };
    // Enough cases to meet cores a rounding's width apart, where which way they're apart is mostly noise: on
    // this many they fall short in about 1 of 3,000, and 2,000 of them can pass by luck on one architecture.
    for case in 0..60_000 {
        let mut turn = || {
            #[allow(
                clippy::disallowed_methods,
                reason = "a test's random turn: its last bit matters to nothing"
            )]
            Quat::from_xyzw(unit() - 0.5, unit() - 0.5, unit() - 0.5, unit() - 0.5).normalize()
        };
        let (first, second) = (turn(), turn());
        let (first_half, first_radius) = (0.2 + unit() * 2.0, 0.05 + unit() * 0.4);
        let (second_half, second_radius) = (0.2 + unit() * 2.0, 0.05 + unit() * 0.4);
        let crossing = Vec3::new(unit() * 80.0 - 40.0, unit() * 80.0 - 40.0, unit() * 80.0 - 40.0);
        // Each center is back along its own axis from the crossing, within its core.
        let first_along = (unit() * 2.0 - 1.0) * first_half;
        let second_along = (unit() * 2.0 - 1.0) * second_half;
        let at = Pose::new(crossing - first * Vec3::Y * first_along, first);
        let pose = Pose::new(crossing - second * Vec3::Y * second_along, second);
        let depth = depth_separates(
            format_args!("case {case}"),
            capsule(first_half, first_radius),
            at,
            capsule(second_half, second_radius),
            pose,
        );
        let radii = first_radius + second_radius;
        let sine = (first * Vec3::Y).cross(second * Vec3::Y).length();
        if sine > 0.01 {
            assert!(depth < radii + 1e-3, "case {case}: {depth} to clear radii of {radii}");
        }
    }
}

/// Cores that all but touch, nearly along one line: what GJK measures between them is rounding, and the
/// line it gives can run along them, where moving by the radii clears nothing. Upright characters never
/// tilt, so this takes a leaning collider, a log say, and a capsule that starts inside it.
#[test]
fn capsules_nearly_along_one_line_leave_by_a_way_that_clears_them() {
    let shapes = [
        (capsule(10.0, 0.1), capsule(0.5, 0.3)),
        (capsule(2.0, 0.2), capsule(0.5, 0.3)),
        (capsule(0.5, 0.3), capsule(2.0, 0.2)),
        (capsule(1.0, 0.3), capsule(0.5, 0.3)),
        (capsule(0.5, 0.3), capsule(0.5, 0.3)),
    ];
    let sides = [Vec3::X, Vec3::Z, Vec3::new(0.6, 0.0, 0.8), Vec3::new(-0.8, 0.0, 0.6)];
    let mut checked = 0;
    for (target, shape) in shapes {
        for lateral in [0.0_f32, 1e-9, 1e-8, 1e-7, 1e-6, 1e-5, 1e-4, 1e-3] {
            for side in sides {
                for along in [0.0_f32, 0.3, -0.3, 0.99, 1.2] {
                    for lean in [1e-4_f32, 9e-4, 1.1e-3, 3e-3, 1e-2, 0.03] {
                        let at = side * lateral + Vec3::Y * along;
                        #[allow(
                            clippy::disallowed_methods,
                            reason = "a test's lean: its last bit matters to nothing"
                        )]
                        let pose = Pose::new(at, Quat::from_rotation_x(lean));
                        depth_separates(
                            format_args!(
                                "{target:?} and {shape:?}, {lateral} off along {side}, {along} along it, leaning by {lean}"
                            ),
                            target,
                            Pose::IDENTITY,
                            shape,
                            pose,
                        );
                        checked += 1;
                    }
                }
            }
        }
    }
    assert_eq!(checked, 5 * 8 * 4 * 5 * 6);
}

// --- Moves ---

/// A body whose core lies along another's clears it in one call, by one push, sideways, and doesn't pop
/// up by four pushes that each fall short. It allocates nothing, by `tests/allocations.rs`.
#[test]
fn a_body_on_anothers_line_clears_it_in_one_move() {
    let shape = capsule(0.55, 0.1);
    let obstacle = StaticCollider {
        id: ColliderId(1),
        shape: StaticShape::Convex(shape),
        pose: Pose::IDENTITY,
        memberships: Group::World.mask(),
    };
    for offset in [0.0, 0.3, -0.3, 1.0] {
        let mut world = world(vec![obstacle.clone()]);
        let groups = CollisionGroups::new(Group::Character.mask(), Group::World.mask());
        let start = Vec3::new(0.0, offset, 0.0);
        let body = BodyDesc { id: BodyId(1), shape, pose: Pose::at(start), groups };
        world.add_body(body).expect("fits");
        let options = MoveOptions::default();
        let outcome = world.move_and_collide(BodyId(1), Vec3::ZERO, &options).expect("moves");
        assert!(outcome.started_overlapping(), "from {offset}");
        assert_close(outcome.overlap_push.length(), 0.2 + options.skin);
        assert_close(outcome.position.y, offset);
        let others = ALL.excluding(BodyId(1));
        assert_eq!(world.penetration(&shape, Pose::at(outcome.position), &others), None, "from {offset}");
        assert_eq!(world.take_stats().overlaps_resolved, 1, "from {offset}");
    }
}

fn moving_world(statics: Vec<StaticCollider>, start: Vec3) -> (PhysicsWorld, BodyId) {
    let mut world = world(statics);
    world.add_body(character(1, start)).expect("fits");
    (world, BodyId(1))
}

const WALL_X3: fn(u32) -> StaticCollider =
    |id| collider(id, Shape::Box { half_extents: Vec3::new(0.5, 50.0, 50.0) }, Vec3::new(3.5, 0.0, 0.0));

#[test]
fn a_clear_move_goes_all_the_way() {
    let (mut world, id) = moving_world(vec![WALL_X3(1)], Vec3::ZERO);
    let motion = Vec3::new(1.0, 0.25, -2.0);
    let outcome = world.move_and_collide(id, motion, &MoveOptions::default()).expect("moves");
    assert_eq!(outcome.position, motion);
    assert_eq!(outcome.moved, motion);
    assert_eq!(outcome.remaining, Vec3::ZERO);
    assert!(outcome.hits().is_empty());
    assert!(!outcome.started_overlapping());
    assert_eq!(world.body_pose(id).expect("there").position, motion);
}

#[test]
fn a_move_stops_a_skin_short_and_reports_the_wall() {
    // Wall face at x = 3, radius 0.5: the capsule's center can reach 2.5, less the skin of 0.01.
    let (mut world, id) = moving_world(vec![WALL_X3(4)], Vec3::ZERO);
    let options = MoveOptions { max_sweeps: 1, ..MoveOptions::default() };
    let outcome = world.move_and_collide(id, Vec3::new(10.0, 0.0, 0.0), &options).expect("moves");
    assert_close(outcome.position.x, 2.49);
    assert_near(outcome.remaining, Vec3::new(10.0 - 2.49, 0.0, 0.0));
    let [hit] = outcome.hits() else {
        panic!("one hit, not {:?}", outcome.hits());
    };
    assert_eq!(hit.target, HitTarget::Static(ColliderId(4)));
    assert_near(hit.normal, Vec3::NEG_X);
    assert_close(hit.point.x, 3.0);
    assert_close(hit.fraction, 0.249);
    assert!(!hit.started_overlapping);
}

#[test]
fn shallow_motion_keeps_the_skin_without_reporting_an_overlap() {
    for shape in [SPHERE, CAPSULE] {
        let options = MoveOptions::default();
        let sweep = |gap: f32, motion| {
            let mut world = world(vec![WALL_X3(1)]);
            let body = BodyDesc { shape, ..character(1, Vec3::X * (2.5 - gap)) };
            world.add_body(body).expect("fits");
            let outcome = world.move_and_collide(body.id, motion, &options).expect("moves");
            assert!(!outcome.started_overlapping());
            assert!(outcome.hits().iter().all(|hit| !hit.started_overlapping));
            assert_close(outcome.moved.z, motion.z);
            outcome
        };
        let motion = Vec3::new(0.1, 0.0, 0.99_f32.sqrt());
        let shallow = sweep(0.105, motion);
        assert_eq!(shallow.hits().len(), 1);
        // Reach a 10 mm gap after 95 of the 100 mm of inward travel.
        assert_close(shallow.hits()[0].fraction, 0.95);
        assert_close(shallow.hits()[0].point.z, motion.z * 0.95);
        assert_close(2.5 - shallow.position.x, options.skin);
        assert_close(2.5 - sweep(0.105, Vec3::Z).position.x, 0.105);
        // Starting partway into the margin can stop inward motion, never motion out or along.
        assert_close(sweep(0.005, motion).moved.x, 0.0);
        assert!(sweep(0.005, Vec3::Z).hits().is_empty());
        assert!(sweep(0.005, -motion).hits().is_empty());
    }
}

#[test]
fn exact_contact_stays_a_touch_when_the_radius_plus_skin_rounds_up() {
    // The capsule centre is 0.5 m from the wall. In f32, 0.6 - 0.5 > 0.1.
    let mut world = world(vec![WALL_X3(1)]);
    let body = character(1, Vec3::X * 2.5);
    world.add_body(body).expect("fits");
    let options = MoveOptions { skin: 0.1, ..Default::default() };
    let outcome = world.move_and_collide(body.id, Vec3::X, &options).expect("moves");
    assert!(!outcome.started_overlapping());
    assert!(!outcome.hits()[0].started_overlapping);
    assert_eq!(outcome.moved, Vec3::ZERO);
}

#[test]
fn a_short_initial_gap_takes_time_even_at_a_shallow_angle() {
    let (mut world, body) = moving_world(vec![WALL_X3(1)], Vec3::X * (2.49 - 4e-5));
    let options = MoveOptions::default();
    let motion = Vec3::new(0.01, 0.0, 1.0);
    let outcome = world.move_and_collide(body, motion, &options).unwrap();
    assert_close(outcome.hits()[0].fraction, 0.004);
    assert_close(outcome.hits()[0].point.z, 0.004);
    assert_close(outcome.moved.z, 1.0);
}

#[test]
fn a_fast_nearly_head_on_move_keeps_its_tangent() {
    let (mut world, body) = moving_world(vec![WALL_X3(1)], Vec3::X * 2.49);
    let motion = Vec3::new(100_000.0, 0.0, 1.0);
    let outcome = world.move_and_collide(body, motion, &MoveOptions::default()).unwrap();
    assert_close(outcome.moved.x, 0.0);
    assert_close(outcome.moved.z, 1.0);
}

#[test]
fn a_move_slides_along_a_wall() {
    // +x is blocked at 2.49; the +z part of the motion carries on.
    let (mut world, id) = moving_world(vec![WALL_X3(1)], Vec3::ZERO);
    let outcome =
        world.move_and_collide(id, Vec3::new(5.0, 0.0, 4.0), &MoveOptions::default()).expect("moves");
    assert_close(outcome.position.x, 2.49);
    assert_close(outcome.position.z, 4.0);
    assert_eq!(outcome.remaining, Vec3::ZERO);
    assert_eq!(outcome.hits().len(), 1);
}

#[test]
fn a_move_across_a_floor_keeps_its_skin() {
    // Floor at y = 0, capsule underside 1.5 below center: the center rests at 1.5 + skin. Falling
    // and running at once keeps all the running. Resting there, a sideways move touches nothing.
    let floor =
        collider(1, Shape::Box { half_extents: Vec3::new(50.0, 1.0, 50.0) }, Vec3::new(0.0, -1.0, 0.0));
    let (mut world, id) = moving_world(vec![floor], Vec3::new(0.0, 1.6, 0.0));
    let outcome =
        world.move_and_collide(id, Vec3::new(1.0, -1.0, 0.0), &MoveOptions::default()).expect("moves");
    assert_close(outcome.position.y, 1.51);
    assert_close(outcome.position.x, 1.0);
    assert_near(outcome.hits()[0].normal, Vec3::Y);

    for step in 1..=30 {
        let outcome =
            world.move_and_collide(id, Vec3::new(0.1, -0.05, 0.0), &MoveOptions::default()).expect("moves");
        assert_close(outcome.position.y, 1.51);
        assert_close(outcome.position.x, 1.0 + 0.1 * step as f32);
        assert_near(outcome.hits()[0].normal, Vec3::Y);
    }
    let sideways =
        world.move_and_collide(id, Vec3::new(0.1, 0.0, 0.0), &MoveOptions::default()).expect("moves");
    assert!(sideways.hits().is_empty(), "{:?}", sideways.hits());
}

#[test]
fn a_move_climbs_a_slope_by_sliding() {
    // A ramp rising along +x at 45°: normal (-1, 1, 0)/√2. A capsule walking +x slides up it. All
    // its motion along the normal is lost, leaving (1, 1, 0)/2 of each metre asked for.
    let ramp = StaticCollider {
        shape: StaticShape::Mesh {
            vertices: vec![
                Vec3::new(-50.0, -50.0, -50.0),
                Vec3::new(-50.0, -50.0, 50.0),
                Vec3::new(50.0, 50.0, 50.0),
                Vec3::new(50.0, 50.0, -50.0),
            ],
            indices: vec![[0, 1, 2], [0, 2, 3]],
        },
        ..plane_mesh(1, 0.0)
    };
    let ramp = StaticCollider { pose: Pose::IDENTITY, ..ramp };
    // Touching the slope: a sphere of radius 0.5 sits 0.5 along the normal, the lower cap's center
    // 1 below the capsule's. Center at (-1, 1, 0) * 0.5/√2 + (0, 1, 0), plus some gap.
    let gap = 0.1;
    let normal = Vec3::new(-1.0, 1.0, 0.0).normalize();
    let start = normal * (0.5 + gap) + Vec3::Y;
    let (mut world, id) = moving_world(vec![ramp], start);
    let outcome =
        world.move_and_collide(id, Vec3::new(1.0, 0.0, 0.0), &MoveOptions::default()).expect("moves");
    assert_near(outcome.hits()[0].normal, normal);
    // Heading in at 45°, the gap of 0.1 less the skin takes (0.1 - 0.01)·√2 along x. What's left
    // slides at half: (1 - 0.09√2) · (0.5, 0.5).
    let used = 0.09 * std::f32::consts::SQRT_2;
    let expected = Vec3::new(used + (1.0 - used) * 0.5, (1.0 - used) * 0.5, 0.0);
    assert_near(outcome.moved, expected);
    assert_near(outcome.hits()[0].normal, normal);
}

#[test]
fn a_move_into_a_corner_stops_in_it() {
    // Walls at x = 3 and z = 3, center reach 2.49 on each, then y carries on.
    let walls = vec![
        WALL_X3(1),
        collider(2, Shape::Box { half_extents: Vec3::new(50.0, 50.0, 0.5) }, Vec3::new(0.0, 0.0, 3.5)),
    ];
    let (mut world, id) = moving_world(walls, Vec3::ZERO);
    let outcome =
        world.move_and_collide(id, Vec3::new(9.0, 2.0, 9.0), &MoveOptions::default()).expect("moves");
    assert_close(outcome.position.x, 2.49);
    assert_close(outcome.position.z, 2.49);
    assert!(outcome.position.y > 0.5 && outcome.position.y <= 2.0 + TOLERANCE, "{}", outcome.position);
    assert!(outcome.hits().len() >= 2);
}

#[test]
fn a_move_out_of_an_overlap_pushes_first() {
    let floor =
        collider(1, Shape::Box { half_extents: Vec3::new(50.0, 1.0, 50.0) }, Vec3::new(0.0, -1.0, 0.0));
    // Center at y = 1.25: 0.25 into the floor, so pushed up by that and the skin to 1.51.
    let (mut world, id) = moving_world(vec![floor], Vec3::new(0.0, 1.25, 0.0));
    let outcome = world.move_and_collide(id, Vec3::ZERO, &MoveOptions::default()).expect("moves");
    assert!(outcome.started_overlapping());
    assert_near(outcome.overlap_push, Vec3::new(0.0, 0.26, 0.0));
    assert_close(outcome.position.y, 1.51);
    assert_eq!(world.take_stats().overlaps_resolved, 1);

    // Then it's clear, and stays so.
    let outcome = world.move_and_collide(id, Vec3::ZERO, &MoveOptions::default()).expect("moves");
    assert!(!outcome.started_overlapping());
    assert_close(outcome.position.y, 1.51);
}

#[test]
fn a_body_overlapping_from_both_sides_still_goes_on() {
    // Walls 0.5 apart around a capsule of diameter 1: no push can clear both. It mustn't hang,
    // mustn't produce NaN and mustn't end further in than a push from each side leaves it.
    let walls = vec![
        collider(1, Shape::Box { half_extents: Vec3::new(1.0, 50.0, 50.0) }, Vec3::new(-1.25, 0.0, 0.0)),
        collider(2, Shape::Box { half_extents: Vec3::new(1.0, 50.0, 50.0) }, Vec3::new(1.25, 0.0, 0.0)),
    ];
    let (mut world, id) = moving_world(walls, Vec3::ZERO);
    let outcome =
        world.move_and_collide(id, Vec3::new(0.0, 0.0, 1.0), &MoveOptions::default()).expect("moves");
    assert!(outcome.position.is_finite());
    assert!(outcome.started_overlapping());
    assert!(outcome.position.x.abs() < 1.0, "{}", outcome.position);
}

#[test]
fn a_push_out_of_a_character_stops_at_a_wall() {
    // Two characters on nearly the same spot beside walls 0.2 thick: a push clear of the other is longer
    // than a wall is thick, and would leave the one pushed in it or beyond it.
    let options = MoveOptions::default();
    let across_x = Shape::Box { half_extents: Vec3::new(0.1, 5.0, 5.0) };
    let across_z = Shape::Box { half_extents: Vec3::new(5.0, 5.0, 0.1) };
    let wall = collider(1, across_x, Vec3::new(0.62, 0.0, 0.0));
    let corner = collider(2, across_z, Vec3::new(0.0, 0.0, 0.62));
    for (what, walls, other) in [
        ("a wall", vec![wall.clone()], Vec3::new(-0.05, 0.0, 0.0)),
        ("a wall, aslant", vec![wall.clone()], Vec3::new(-0.05, 0.0, 0.03)),
        ("a corner", vec![wall, corner], Vec3::new(-0.04, 0.0, -0.04)),
    ] {
        let mut world = world(walls);
        world.add_body(character(1, Vec3::ZERO)).expect("fits");
        world.add_body(character(2, other)).expect("fits");
        for tick in 0..4 {
            let outcome =
                world.move_and_collide(BodyId(1), Vec3::new(1e-3, 0.0, 1e-3), &options).expect("moves");
            let at = outcome.position;
            // The walls' near faces are at 0.52, less the radius: 0.02 of play, with the skin in it.
            assert!(at.x < 0.021, "{what}, move {tick}: {outcome:?}");
            assert!(what != "a corner" || at.z < 0.021, "{what}, move {tick}: {outcome:?}");
        }
    }
}

#[test]
fn bodies_block_by_their_groups() {
    let mut world = world(vec![]);
    world.add_body(character(1, Vec3::ZERO)).expect("fits");
    world.add_body(character(2, Vec3::new(3.0, 0.0, 0.0))).expect("fits");
    world
        .add_body(BodyDesc {
            id: BodyId(3),
            shape: CAPSULE,
            pose: Pose::at(Vec3::new(1.5, 0.0, 0.0)),
            groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
        })
        .expect("fits");
    let options = MoveOptions { max_sweeps: 1, ..MoveOptions::default() };
    // The hurtbox at 1.5 is passed through. The other capsule's surface at 2.5, less this one's
    // radius and the skin, stops it at 1.99.
    let outcome = world.move_and_collide(BodyId(1), Vec3::new(5.0, 0.0, 0.0), &options).expect("moves");
    assert_close(outcome.position.x, 1.99);
    assert_eq!(outcome.hits()[0].target, HitTarget::Body(BodyId(2)));
    assert_near(outcome.hits()[0].normal, Vec3::NEG_X);
    assert_close(outcome.hits()[0].fraction, 1.99 / 5.0);
}

#[test]
fn a_body_moving_doesnt_hit_itself_and_only_it_moves() {
    let mut world = world(vec![]);
    world.add_body(character(1, Vec3::ZERO)).expect("fits");
    world.add_body(character(2, Vec3::new(0.5, 0.0, 0.0))).expect("fits");
    // Started overlapping the other capsule by 0.5, along +x from it: pushed -x by that and the
    // skin. The other stays put.
    let outcome = world.move_and_collide(BodyId(1), Vec3::ZERO, &MoveOptions::default()).expect("moves");
    assert_near(outcome.position, Vec3::new(-0.51, 0.0, 0.0));
    assert_eq!(world.body_pose(BodyId(2)).expect("there").position, Vec3::new(0.5, 0.0, 0.0));
}

#[test]
fn cast_body_probes_from_where_a_body_stands() {
    let floor =
        collider(1, Shape::Box { half_extents: Vec3::new(50.0, 1.0, 50.0) }, Vec3::new(0.0, -1.0, 0.0));
    let (world, id) = moving_world(vec![floor], Vec3::new(0.0, 1.6, 0.0));
    // Underside at y = 0.1: a ground probe finds the floor 0.1 down.
    let hit = world.cast_body(id, Vec3::ZERO, Vec3::NEG_Y, 1.0).expect("known").expect("a hit");
    assert_close(hit.distance, 0.1);
    assert_near(hit.normal, Vec3::Y);
    // From a metre up: 1.1. Up, nothing. Short of it, nothing.
    let hit = world.cast_body(id, Vec3::Y, Vec3::NEG_Y, 2.0).expect("known").expect("a hit");
    assert_close(hit.distance, 1.1);
    assert!(world.cast_body(id, Vec3::ZERO, Vec3::Y, 1.0).expect("known").is_none());
    assert!(world.cast_body(id, Vec3::ZERO, Vec3::NEG_Y, 0.05).expect("known").is_none());
    assert!(matches!(
        world.cast_body(BodyId(9), Vec3::ZERO, Vec3::Y, 1.0),
        Err(WorldError::UnknownBody(BodyId(9)))
    ));
}

// --- The same tick ---

/// Spec §5.22 runs Movement, then Hits, inside combat: hit queries must read this tick's positions
/// with no physics step between. A capsule that moved, or a hurtbox that followed it, is where
/// every query looks from the moment the call returns.
#[test]
fn a_run_of_excluded_bodies_takes_no_test_and_no_room() {
    let mut world = world(vec![]);
    for id in 10..=14 {
        world
            .add_body(BodyDesc {
                id: BodyId(id),
                shape: SPHERE,
                pose: Pose::at(Vec3::new(id as f32, 0.0, 0.0)),
                groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
            })
            .expect("fits");
    }
    let hurtboxes = QueryFilter::new(Group::Hurtbox.mask());
    let thin = Shape::Sphere { radius: 0.01 };
    let cast = |filter: &QueryFilter| {
        // Room for one result, so an excluded body in a list would push out what's behind it.
        let mut out = [ShapeHit::NONE; 1];
        world.take_stats();
        let found = world.cast_shape_all(&thin, Pose::at(Vec3::ZERO), Vec3::X, 100.0, filter, &mut out);
        (out[0].target, found.found, world.take_stats().narrow_tests)
    };

    assert_eq!(cast(&hurtboxes), (HitTarget::Body(BodyId(10)), 5, 5));
    // Both ends of the run are excluded, and neither body past them is.
    let middle = hurtboxes.excluding_bodies(BodyId(10), BodyId(13));
    assert_eq!(cast(&middle), (HitTarget::Body(BodyId(14)), 1, 1));
    let upper = hurtboxes.excluding_bodies(BodyId(11), BodyId(14));
    assert_eq!(cast(&upper), (HitTarget::Body(BodyId(10)), 1, 1));
    // Alongside one body on its own, and in every other query.
    let both = hurtboxes.excluding_bodies(BodyId(11), BodyId(14)).excluding(BodyId(10));
    assert_eq!(cast(&both).1, 0);
    assert!(world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &both).is_none());
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 100.0, &middle).expect("the ray finds the last");
    assert_eq!(hit.target, HitTarget::Body(BodyId(14)));
    let hit = world.cast_shape(&thin, Pose::at(Vec3::ZERO), Vec3::X, 100.0, &upper).expect("and the cast");
    assert_eq!(hit.target, HitTarget::Body(BodyId(10)));
}

#[test]
fn a_body_moved_this_tick_is_found_at_once() {
    let mut world = world(vec![]);
    world.add_body(character(1, Vec3::new(100.0, 0.0, 0.0))).expect("fits");
    world
        .add_body(BodyDesc {
            id: BodyId(2),
            shape: SPHERE,
            pose: Pose::at(Vec3::new(100.0, 0.0, 50.0)),
            groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
        })
        .expect("fits");
    let characters = QueryFilter::new(Group::Character.mask());
    let hurtboxes = QueryFilter::new(Group::Hurtbox.mask());
    let mut targets = [HitTarget::Body(BodyId(0)); 2];
    let mut hits = [ShapeHit::NONE; 2];
    let thin = Shape::Sphere { radius: 0.01 };

    // Before: the capsule is 100 m off, so a ray down at the origin finds nothing.
    let probe = Vec3::new(0.0, 5.0, 0.0);
    assert!(world.cast_ray(probe, Vec3::NEG_Y, 10.0, &characters).is_none());

    // A move and no other call: every kind of query sees it there.
    let moved = world
        .move_and_collide(BodyId(1), Vec3::new(-100.0, 0.0, 0.0), &MoveOptions::default())
        .expect("moves");
    assert_near(moved.position, Vec3::ZERO);
    // The capsule's top is 1.5 above its center, so 3.5 below the probe.
    let hit = world.cast_ray(probe, Vec3::NEG_Y, 10.0, &characters).expect("the ray finds it");
    assert_eq!(hit.target, HitTarget::Body(BodyId(1)));
    assert_close(hit.distance, 3.5);
    let hit =
        world.cast_shape(&thin, Pose::at(probe), Vec3::NEG_Y, 10.0, &characters).expect("the cast finds it");
    assert_close(hit.distance, 3.49);
    let found = world.cast_shape_all(&thin, Pose::at(probe), Vec3::NEG_Y, 10.0, &characters, &mut hits);
    assert_eq!(found.found, 1);
    let found = world.overlap(&SPHERE, Pose::IDENTITY, &characters, &mut targets);
    assert_eq!(found.found, 1);
    let found = world.penetration(&SPHERE, Pose::IDENTITY, &characters).expect("it overlaps");
    assert_eq!(found.target, HitTarget::Body(BodyId(1)));
    // And it has left where it was, as far as any query knows.
    let old = Pose::at(Vec3::new(100.0, 0.0, 0.0));
    assert_eq!(world.overlap(&SPHERE, old, &characters, &mut targets).found, 0);

    // A hurtbox set by its table is the same, in its own group.
    world.set_body_pose(BodyId(2), Pose::at(Vec3::new(2.0, 0.0, 0.0))).expect("valid");
    let swing = Pose::at(Vec3::new(0.0, 0.0, 0.0));
    let found = world.cast_shape_all(&thin, swing, Vec3::X, 5.0, &hurtboxes, &mut hits);
    assert_eq!(found.found, 1);
    assert_eq!(hits[0].target, HitTarget::Body(BodyId(2)));
    assert_close(hits[0].distance, 1.49);

    // A second capsule's move later in the tick sees the first where it is now.
    world.add_body(character(3, Vec3::new(5.0, 0.0, 0.0))).expect("fits");
    let options = MoveOptions { max_sweeps: 1, ..MoveOptions::default() };
    let blocked = world.move_and_collide(BodyId(3), Vec3::new(-9.0, 0.0, 0.0), &options).expect("moves");
    assert_eq!(blocked.hits()[0].target, HitTarget::Body(BodyId(1)));
    assert_close(blocked.position.x, 1.01);
}

// --- Tunnelling ---

/// The speed of a fast dash in one tick, and then absurd ones. A 2 cm wall has nowhere near a
/// tick's travel of thickness, so only continuous sweeps can stop these.
#[test]
fn no_speed_tunnels_through_a_thin_wall() {
    let thin_wall =
        collider(1, Shape::Box { half_extents: Vec3::new(0.01, 50.0, 50.0) }, Vec3::new(3.0, 0.0, 0.0));
    let thin_mesh = StaticCollider {
        id: ColliderId(2),
        shape: StaticShape::Mesh {
            vertices: vec![
                Vec3::new(0.0, -100.0, -100.0),
                Vec3::new(0.0, -100.0, 300.0),
                Vec3::new(0.0, 300.0, -100.0),
            ],
            indices: vec![[0, 1, 2]],
        },
        pose: Pose::at(Vec3::new(-3.0, 0.0, 0.0)),
        memberships: Group::World.mask(),
    };
    for speed_per_tick in [0.2, 3.5, 40.0, 1_000.0, 1e7] {
        let (mut world, id) = moving_world(vec![thin_wall.clone(), thin_mesh.clone()], Vec3::ZERO);
        let options = MoveOptions::default();
        for _ in 0..60 {
            let outcome =
                world.move_and_collide(id, Vec3::new(speed_per_tick, 0.0, 0.0), &options).expect("moves");
            // Face at 2.99, radius 0.5.
            assert!(
                outcome.position.x <= 2.49 + TOLERANCE,
                "through the wall at {speed_per_tick}: {}",
                outcome.position
            );
        }
        assert_close(world.body_pose(id).expect("there").position.x, 2.48);

        // The other way, a single triangle at x = -3.
        for _ in 0..60 {
            let outcome =
                world.move_and_collide(id, Vec3::new(-speed_per_tick, 0.0, 0.0), &options).expect("moves");
            assert!(
                outcome.position.x >= -2.49 - TOLERANCE,
                "through the mesh at {speed_per_tick}: {}",
                outcome.position
            );
        }
    }
}

#[test]
fn casts_and_rays_dont_tunnel_either() {
    let thin_wall =
        collider(1, Shape::Box { half_extents: Vec3::new(0.001, 5.0, 5.0) }, Vec3::new(1000.0, 0.0, 0.0));
    let world = world(vec![thin_wall]);
    let hit = world.cast_ray(Vec3::ZERO, Vec3::X, 2000.0, &ALL).expect("a hit");
    assert_close(hit.distance, 999.999);
    let hit = world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 2000.0, &ALL).expect("a hit");
    assert!((hit.distance - 999.499).abs() < 2e-2, "{}", hit.distance);
}

// --- Errors and bookkeeping ---

#[test]
fn a_world_refuses_what_it_cant_build() {
    let duplicate = PhysicsWorld::new(vec![collider(1, SPHERE, Vec3::ZERO), collider(1, SPHERE, Vec3::X)], 0);
    assert!(matches!(duplicate, Err(WorldError::DuplicateCollider(ColliderId(1)))));
    let flat = PhysicsWorld::new(vec![collider(1, Shape::Sphere { radius: 0.0 }, Vec3::ZERO)], 0);
    assert!(flat.expect_err("refused").to_string().contains("collider 1"));
    let lost = PhysicsWorld::new(vec![collider(2, SPHERE, Vec3::splat(f32::NAN))], 0);
    assert!(lost.expect_err("refused").to_string().contains("collider 2"));
    let noisy = StaticCollider {
        pose: Pose::new(Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 3.0)),
        ..collider(3, SPHERE, Vec3::ZERO)
    };
    assert!(PhysicsWorld::new(vec![noisy], 0).expect_err("refused").to_string().contains("unit"));
    let groupless = StaticCollider { memberships: GroupMask::NONE, ..collider(4, SPHERE, Vec3::ZERO) };
    assert!(PhysicsWorld::new(vec![groupless], 0).expect_err("refused").to_string().contains("no group"));
    let broken = StaticCollider {
        shape: StaticShape::Mesh { vertices: vec![Vec3::ZERO, Vec3::X], indices: vec![[0, 1, 2]] },
        ..collider(5, SPHERE, Vec3::ZERO)
    };
    assert!(PhysicsWorld::new(vec![broken], 0).expect_err("refused").to_string().contains("names vertex 2"));
}

#[test]
fn turning_a_capsule_updates_the_overlap_bounds() {
    let mut world = world(vec![]);
    let mut body = character(1, Vec3::ZERO);
    body.shape = Shape::Capsule { half_height: 2.0, radius: 0.25 };
    let hits =
        |world: &PhysicsWorld, offset| world.overlap(&SPHERE, Pose::at(offset), &ALL, &mut []).found != 0;
    world.add_body(body).unwrap();
    assert!(hits(&world, Vec3::Y) && !hits(&world, Vec3::X));
    body.pose.rotation = sapphire_math::det::quat_from_rotation_z(std::f32::consts::FRAC_PI_2);
    world.set_body(body).unwrap();
    assert!(hits(&world, Vec3::X) && !hits(&world, Vec3::Y));
}

#[test]
fn replacing_only_the_pose_checks_the_turn_and_translated_bounds() {
    let mut world = world(vec![]);
    let mut body = character(1, Vec3::ZERO);
    body.shape = Shape::Sphere { radius: f32::MAX };
    world.add_body(body).unwrap();
    for pose in [
        Pose::new(Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)),
        Pose::at(Vec3::NAN),
        Pose::at(Vec3::X * f32::MAX),
    ] {
        assert!(matches!(world.set_body(BodyDesc { pose, ..body }), Err(WorldError::InvalidBody(BodyId(1)))));
        assert_eq!(world.body_pose(body.id), Some(body.pose));
    }
    body.pose.position.x = -0.0;
    world.set_body(body).unwrap();
    assert!(world.body_pose(body.id).unwrap().position.x.is_sign_negative());
}

#[test]
fn bodies_are_checked() {
    let mut world = world(vec![]);
    world.add_body(character(1, Vec3::ZERO)).expect("fits");
    assert!(matches!(world.add_body(character(1, Vec3::X)), Err(WorldError::DuplicateBody(BodyId(1)))));
    assert!(matches!(world.add_body(character(9, Vec3::NAN)), Err(WorldError::InvalidBody(BodyId(9)))));
    assert!(matches!(world.set_body_pose(BodyId(1), Pose::at(Vec3::NAN)), Err(WorldError::InvalidBody(_))));
    assert!(matches!(world.set_body_pose(BodyId(9), Pose::IDENTITY), Err(WorldError::UnknownBody(_))));
    assert!(matches!(
        world.move_and_collide(BodyId(9), Vec3::X, &MoveOptions::default()),
        Err(WorldError::UnknownBody(BodyId(9)))
    ));
    assert!(matches!(
        world.move_and_collide(BodyId(1), Vec3::NAN, &MoveOptions::default()),
        Err(WorldError::InvalidBody(BodyId(1)))
    ));
    for id in 2..=8 {
        world.add_body(character(id, Vec3::new(id as f32 * 3.0, 0.0, 0.0))).expect("fits");
    }
    assert!(matches!(
        world.add_body(character(100, Vec3::ZERO)),
        Err(WorldError::TooManyBodies { capacity: 8 })
    ));
    assert!(!world.remove_body(BodyId(100)));
    assert!(world.remove_body(BodyId(5)));
    world.add_body(character(100, Vec3::ZERO)).expect("room again");

    let mut boxes = self::world(vec![]);
    boxes
        .add_body(BodyDesc {
            id: BodyId(1),
            shape: UNIT_BOX,
            pose: Pose::IDENTITY,
            groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
        })
        .expect("fits");
    assert!(matches!(
        boxes.move_and_collide(BodyId(1), Vec3::X, &MoveOptions::default()),
        Err(WorldError::CannotMove(BodyId(1)))
    ));
}

#[test]
fn an_empty_world_answers_nothing() {
    let world = world(vec![]);
    assert!(world.cast_ray(Vec3::ZERO, Vec3::X, 10.0, &ALL).is_none());
    assert!(world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 10.0, &ALL).is_none());
    assert!(world.penetration(&SPHERE, Pose::IDENTITY, &ALL).is_none());
    assert_eq!(world.overlap(&SPHERE, Pose::IDENTITY, &ALL, &mut []), Overlaps::default());
}

#[test]
fn a_single_collider_world_works() {
    // Its tree is one leaf, with no branch over it.
    let world = world(vec![collider(1, UNIT_BOX, Vec3::new(5.0, 0.0, 0.0))]);
    let hit = world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 10.0, &ALL).expect("a hit");
    assert_close(hit.distance, 3.5);
    assert!(world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 3.0, &ALL).is_none());
}

#[test]
fn stats_count_the_work_and_reset() {
    let (mut world, id) = moving_world(vec![WALL_X3(1)], Vec3::ZERO);
    assert_eq!(
        world.take_stats(),
        PhysicsStats { statics: 1, bodies: 1, ..PhysicsStats::default() },
        "nothing done yet"
    );
    world.move_and_collide(id, Vec3::new(10.0, 0.0, 0.0), &MoveOptions::default()).expect("moves");
    world.cast_ray(Vec3::ZERO, Vec3::X, 10.0, &ALL);
    world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 10.0, &ALL);
    world.overlap(&SPHERE, Pose::IDENTITY, &ALL, &mut []);
    world.penetration(&SPHERE, Pose::IDENTITY, &ALL);
    let stats = world.take_stats();
    assert_eq!(stats.moves, 1);
    assert_eq!(stats.move_hits, 1);
    assert!(stats.move_sweeps >= 1);
    assert_eq!(stats.ray_casts, 1);
    assert_eq!(stats.shape_casts, 1);
    assert_eq!(stats.overlap_queries, 1);
    assert_eq!(stats.penetration_queries, 1);
    assert!(stats.narrow_tests >= 2);
    assert_eq!(world.take_stats().moves, 0);
}

/// Queries take `&self` and a world is `Sync`, so animation jobs (M2 N4's foot casts) can share one
/// between steps.
#[test]
fn a_world_can_be_shared_between_threads() {
    fn shared<T: Send + Sync>() {}
    shared::<PhysicsWorld>();
    let (world, _) = moving_world(vec![WALL_X3(1)], Vec3::ZERO);
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| {
                let hit = world.cast_ray(
                    Vec3::new(0.0, 5.0, 0.0),
                    Vec3::X,
                    10.0,
                    &QueryFilter::new(Group::World.mask()),
                );
                assert_close(hit.expect("a hit").distance, 3.0);
            });
        }
    });
}

#[test]
fn shallow_approaching_shape_queries_reach_the_face() {
    let world = world(vec![collider(
        1,
        Shape::Box { half_extents: Vec3::new(20.0, 0.5, 20.0) },
        Vec3::new(0.0, -0.5, 0.0),
    )]);
    let pose = Pose::at(Vec3::new(0.0, 0.501, 0.0));
    for slope in [0.01_f32, 0.002, 0.001, 0.0005, 0.0001] {
        let direction = Vec3::new(1.0, -slope, 0.0);
        // Use the represented starting gap, rather than rounding it to an authored 0.001.
        let expected = (pose.position.y - 0.5) * direction.length() / slope;
        let hit =
            world.cast_shape(&SPHERE, pose, direction, 15.0, &ALL).expect("the face closes within range");
        assert!((hit.distance - expected).abs() < 0.005, "slope {slope}: {hit:?}, expected {expected}");
        let mut all = [hit; 2];
        let found = world.cast_shape_all(&SPHERE, pose, direction, 15.0, &ALL, &mut all);
        assert_eq!(found.written, 1);
        assert_eq!(all[0], hit);
        assert!(world.cast_shape(&SPHERE, pose, direction, expected * 0.5, &ALL).is_none());
    }
    assert!(world.cast_shape(&SPHERE, pose, Vec3::X, 15.0, &ALL).is_none());
    assert!(world.cast_shape(&SPHERE, pose, Vec3::new(1.0, 0.0001, 0.0), 15.0, &ALL).is_none());
}

#[test]
fn invalid_moves_leave_the_stored_pose_unchanged() {
    let mut world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    let id = BodyId(1);
    let desc = BodyDesc {
        id,
        shape: SPHERE,
        pose: Pose::IDENTITY,
        groups: CollisionGroups::new(Group::Character.mask(), Group::World.mask()),
    };
    world.add_body(desc).expect("valid body");
    for skin in [f32::NAN, f32::INFINITY, f32::NEG_INFINITY, f32::MAX] {
        assert!(matches!(
            world.move_and_collide(id, Vec3::ZERO, &MoveOptions { skin, ..MoveOptions::default() }),
            Err(WorldError::InvalidBody(_))
        ));
        assert_eq!(world.body_pose(id), Some(desc.pose));
    }
    world.set_body_pose(id, Pose::at(Vec3::new(f32::MAX, 0.0, 0.0))).expect("finite pose");
    let before = world.body_pose(id);
    for motion in
        [Vec3::new(f32::MAX, 0.0, 0.0), Vec3::new(f32::NAN, 0.0, 0.0), Vec3::new(f32::INFINITY, 0.0, 0.0)]
    {
        assert!(matches!(
            world.move_and_collide(id, motion, &MoveOptions::default()),
            Err(WorldError::InvalidBody(_))
        ));
        assert_eq!(world.body_pose(id), before);
    }
}

#[test]
fn touching_query_shapes_report_zero_even_when_tangent_or_separating() {
    for shape in [Shape::Sphere { radius: 1.0 }, Shape::Box { half_extents: Vec3::ONE }] {
        let at = Vec3::new(2.0, 0.0, 0.0);
        let mut body_world = world(Vec::new());
        body_world.add_body(in_the_world(1, shape, at)).expect("fits");
        for world in [world(vec![collider(1, shape, at)]), body_world] {
            for direction in [Vec3::X, Vec3::NEG_X, Vec3::Y] {
                let first =
                    world.cast_shape(&shape, Pose::IDENTITY, direction, 0.0, &ALL).expect("starts touching");
                assert_eq!(first.distance, 0.0);
                assert!(!first.started_overlapping);
                assert_eq!((first.normal, first.point.x), (Vec3::NEG_X, 1.0));
                let mut hits = [ShapeHit::NONE; 2];
                let found = world.cast_shape_all(&shape, Pose::IDENTITY, direction, 0.0, &ALL, &mut hits);
                assert_eq!(found.written, 1);
                assert_eq!(hits[0], first);
            }
        }
    }
}

/// Jolt's own sweep of a sharp box that starts at a touch gives the way it's swept for the normal. This holds our queries to
/// the face's. The solver's sweeps for light props are its own, and the tests of `rigid` hold those.
#[test]
fn boxes_that_touch_have_one_normal_whichever_way_one_is_swept() {
    let half = Vec3::new(0.5, 1.0, 2.0);
    let shape = Shape::Box { half_extents: half };
    let near = [-1.0, -0.2, 0.0, 0.2, 1.0_f32];
    for normal in [Vec3::X, Vec3::Y, Vec3::Z, Vec3::NEG_X, Vec3::NEG_Y, Vec3::NEG_Z] {
        let world = world(vec![collider(1, shape, -2.0 * half * normal + 0.25 * (Vec3::ONE - normal.abs()))]);
        for (x, y, z) in near.iter().flat_map(|x| near.iter().flat_map(move |y| near.map(|z| (*x, *y, z)))) {
            let Some(way) = Vec3::new(x, y, z).try_normalize() else { continue };
            let hit = world.cast_shape(&shape, Pose::IDENTITY, way, 0.05, &ALL).expect("it touches");
            assert_eq!((hit.distance, hit.normal), (0.0, normal), "swept along {way}");
        }
    }
}

/// A mark on some of a group's bodies leaves them out as `excluding_bodies` does, with no test and no room
/// in a list, while they stay what every other query finds. Nothing's a collider's to leave out.
#[test]
fn a_query_can_leave_out_bodies_with_a_mark() {
    let marked = GroupMask::mark(0);
    let body = |id: u32, x: f32, memberships: GroupMask| BodyDesc {
        id: BodyId(id),
        shape: SPHERE,
        pose: Pose::at(Vec3::new(x, 0.0, 0.0)),
        groups: CollisionGroups::new(memberships, GroupMask::NONE),
    };
    let wall = collider(0, UNIT_BOX, Vec3::new(40.0, 0.0, 0.0));
    let mut world = PhysicsWorld::new(vec![wall], 8).expect("builds");
    world.add_body(body(1, 5.0, Group::Hurtbox.mask() | marked)).expect("adds");
    world.add_body(body(2, 10.0, Group::Hurtbox.mask() | GroupMask::mark(1))).expect("adds");
    world.add_body(body(3, 15.0, Group::Hurtbox.mask())).expect("adds");

    let hurtboxes = QueryFilter::new(Group::Hurtbox.mask());
    let thin = Shape::Sphere { radius: 0.01 };
    let cast = |filter: &QueryFilter| {
        let mut out = [ShapeHit::NONE; 1];
        world.take_stats();
        let found = world.cast_shape_all(&thin, Pose::at(Vec3::ZERO), Vec3::X, 100.0, filter, &mut out);
        (out[0].target, found.found, world.take_stats().narrow_tests)
    };
    assert_eq!(cast(&hurtboxes), (HitTarget::Body(BodyId(1)), 3, 3));
    assert_eq!(cast(&hurtboxes.excluding_groups(marked)), (HitTarget::Body(BodyId(2)), 2, 2));
    let both = hurtboxes.excluding_groups(marked | GroupMask::mark(1));
    assert_eq!(cast(&both), (HitTarget::Body(BodyId(3)), 1, 1));

    let everything = QueryFilter::new(GroupMask::ALL).excluding_groups(Group::World.mask());
    let ray =
        world.cast_ray(Vec3::new(30.0, 0.0, 0.0), Vec3::X, 100.0, &everything).expect("it finds the wall");
    assert_eq!(ray.target, HitTarget::Static(ColliderId(0)), "a collider isn't asked");
}

#[test]
fn a_bodys_groups_change_where_it_stands() {
    let mut world = PhysicsWorld::new(Vec::new(), 8).expect("builds");
    world.add_body(character(1, Vec3::ZERO)).expect("adds");
    let found = world.cast_ray(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 100.0, &ALL);
    assert!(found.is_some());
    let gone = CollisionGroups::new(GroupMask::NONE, Group::World.mask());
    world.set_body_groups(BodyId(1), gone).expect("it's there");
    assert_eq!(world.body_groups(BodyId(1)), Some(gone));
    assert!(world.cast_ray(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 100.0, &ALL).is_none());
    assert_eq!(world.body_pose(BodyId(1)), Some(Pose::at(Vec3::ZERO)));
    assert!(matches!(world.set_body_groups(BodyId(2), gone), Err(WorldError::UnknownBody(_))));
}

#[test]
fn an_axis_aligned_sweep_at_maximum_range_keeps_nearby_bodies() {
    for axis in [Vec3::X, Vec3::NEG_Y, Vec3::Z] {
        let mut world = world(Vec::new());
        world.add_body(in_the_world(1, SPHERE, axis * 3.0)).expect("fits");
        for range in [100.0, f32::MAX / 2.0, f32::MAX] {
            let first = world.cast_shape(&SPHERE, Pose::IDENTITY, axis, range, &ALL).expect("a body");
            assert_close(first.distance, 2.0);
            let mut hits = [ShapeHit::NONE];
            let all = world.cast_shape_all(&SPHERE, Pose::IDENTITY, axis, range, &ALL, &mut hits);
            assert_eq!(all.found, 1);
            assert_eq!(hits[0], first);
        }
    }
}

#[test]
fn a_thin_slabs_nearer_face_decides_whether_the_ray_passes() {
    let centre = Vec3::X * 10_000.0;
    let slab = Shape::Box { half_extents: Vec3::new(1.0, 0.001, 1.0) };
    let world = world(vec![collider(1, slab, centre), collider(2, UNIT_BOX, centre - Vec3::Y * 2.0)]);
    for y in [0.001, 0.0009, 0.0, -0.0009, -0.001] {
        let at = centre + Vec3::Y * y;
        let inside = y >= 0.0;
        assert_eq!(world.ground_over(at, 5.0), inside, "from {at}");
        assert_close(world.floor_below(at, 5.0).expect("a floor"), if inside { y } else { -1.0 });
    }
}

#[test]
fn invalid_query_geometry_never_reaches_a_collider() {
    let mut world = world(vec![collider(1, UNIT_BOX, Vec3::ZERO)]);
    let bad_turn = Pose::new(Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 2.0));
    let huge = Pose::at(Vec3::X * f32::MAX);
    for (shape, pose) in [
        (Shape::Sphere { radius: -0.5 }, Pose::IDENTITY),
        (Shape::Capsule { half_height: f32::NAN, radius: 1.0 }, Pose::IDENTITY),
        (SPHERE, bad_turn),
        (SPHERE, Pose::at(Vec3::NAN)),
        (Shape::Sphere { radius: f32::MAX }, huge),
    ] {
        assert!(world.cast_shape(&shape, pose, Vec3::X, 1.0, &ALL).is_none());
        assert_eq!(world.cast_shape_all(&shape, pose, Vec3::X, 1.0, &ALL, &mut []).found, 0);
        assert_eq!(world.overlap(&shape, pose, &ALL, &mut []).found, 0);
        assert!(world.penetration(&shape, pose, &ALL).is_none());
    }
    let id = BodyId(5);
    world.add_body(character(5, Vec3::ZERO)).expect("fits");
    for range in [f32::NAN, f32::INFINITY, -1.0] {
        assert!(world.cast_ray(Vec3::ZERO, Vec3::X, range, &ALL).is_none());
        assert!(world.floor_below(Vec3::ZERO, range).is_none());
        assert!(!world.ground_over(Vec3::ZERO, range));
        assert!(world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, range, &ALL).is_none());
        assert_eq!(world.cast_shape_all(&SPHERE, Pose::IDENTITY, Vec3::X, range, &ALL, &mut []).found, 0);
        assert!(world.cast_body(id, Vec3::ZERO, Vec3::X, range).expect("known").is_none());
    }
    assert!(matches!(
        world.cast_body(id, Vec3::splat(f32::INFINITY), Vec3::X, 1.0),
        Err(WorldError::InvalidBody(BodyId(5)))
    ));
    assert_eq!(world.take_stats().narrow_tests, 0);
    assert!(world.cast_shape(&SPHERE, Pose::IDENTITY, Vec3::X, 0.0, &ALL).is_some());
}
