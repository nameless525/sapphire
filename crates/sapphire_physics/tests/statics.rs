//! What a world's statics promise whatever they're made of and however they got there: which of two equal answers a
//! query gives, how far a wide mesh is off, which side of the ground a body leaves by, and that a normal parts what
//! met.

mod common;

use common::{CAPSULE, Rng};
use glam::{DVec3, Quat, Vec3};
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HeightField, HitTarget, MoveOptions,
    PhysicsWorld, Pose, QueryFilter, Shape, ShapeHit, StaticCollider, StaticShape,
};

const ALL: QueryFilter = QueryFilter::new(GroupMask::ALL);

fn collider(id: u32, shape: StaticShape, pose: Pose) -> StaticCollider {
    StaticCollider { id: ColliderId(id), shape, pose, memberships: Group::World.mask() }
}

fn world(statics: Vec<StaticCollider>) -> PhysicsWorld {
    PhysicsWorld::new(statics, 0).expect("valid statics")
}

#[allow(clippy::disallowed_methods, reason = "a test's own turn, compared with nothing recorded")]
fn turn(rng: &mut Rng) -> Quat {
    Quat::from_xyzw(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(0.1, 1.0))
        .normalize()
}

fn way(rng: &mut Rng) -> Vec3 {
    turn(rng) * Vec3::Y
}

/// Every answer about a pile of colliders each there three times over, and more beside it.
fn answers(world: &PhysicsWorld) -> Vec<HitTarget> {
    let mut rng = Rng(77);
    let mut out = Vec::new();
    for _ in 0..300 {
        let from = Vec3::new(rng.range(-6.0, 6.0), rng.range(-6.0, 6.0), rng.range(-6.0, 6.0));
        let (along, pose) = (way(&mut rng), Pose::new(from, turn(&mut rng)));
        out.extend(world.cast_ray(from, along, 20.0, &ALL).map(|hit| hit.target));
        for shape in [Shape::Sphere { radius: 0.4 }, CAPSULE, Shape::Box { half_extents: Vec3::splat(0.3) }] {
            out.extend(world.cast_shape(&shape, pose, along, 20.0, &ALL).map(|hit| hit.target));
            out.extend(world.penetration(&shape, pose, &ALL).map(|found| found.target));
            let mut hits = [ShapeHit::NONE; 64];
            let written = world.cast_shape_all(&shape, pose, along, 20.0, &ALL, &mut hits).written;
            out.extend(hits[..written].iter().map(|hit| hit.target));
            let mut targets = [HitTarget::Static(ColliderId(0)); 64];
            let written = world.overlap(&shape, pose, &ALL, &mut targets).written;
            out.extend(&targets[..written]);
        }
    }
    out
}

/// Colliders 0 to 9, 10 to 19 and 20 to 29 are the same ten.
fn thrice() -> Vec<StaticCollider> {
    let tent = StaticShape::Mesh {
        vertices: vec![
            Vec3::new(-2.0, 0.0, -2.0),
            Vec3::new(-2.0, 0.0, 2.0),
            Vec3::new(0.0, 1.0, -2.0),
            Vec3::new(0.0, 1.0, 2.0),
            Vec3::new(2.0, 0.0, -2.0),
            Vec3::new(2.0, 0.0, 2.0),
        ],
        indices: vec![[0, 1, 2], [2, 1, 3], [2, 3, 4], [4, 3, 5]],
    };
    let ground = HeightField {
        spacing: 1.0,
        columns: 5,
        rows: 4,
        height_min: 0.0,
        height_max: 1.0,
        heights: (0..20_u16).map(|at| at * 2_900).collect(),
        holes: [1 << 5].into(),
    };
    (0..30)
        .map(|id| {
            let mut rng = Rng(id % 10 + 1);
            rng.next();
            let shape = match id % 5 {
                0 => StaticShape::Convex(Shape::Box { half_extents: Vec3::new(1.0, 0.5, 1.5) }),
                1 => StaticShape::Convex(Shape::Sphere { radius: 0.8 }),
                2 => StaticShape::Convex(Shape::Capsule { half_height: 1.0, radius: 0.4 }),
                3 => tent.clone(),
                _ => StaticShape::HeightField(ground.clone()),
            };
            let position = Vec3::new(rng.range(-4.0, 4.0), rng.range(-4.0, 4.0), rng.range(-4.0, 4.0));
            collider(id, shape, Pose::new(position, turn(&mut rng)))
        })
        .collect()
}

#[test]
fn an_exact_tie_goes_to_the_lower_collider_however_the_world_was_made() {
    let far = |id: u32| {
        let position = Vec3::new(id as f32 * 7.0, 200.0, 0.0);
        collider(id, StaticShape::Convex(Shape::Sphere { radius: 1.0 }), Pose::at(position))
    };
    let made = world(thrice());
    let expected = answers(&made);
    assert!(expected.len() > 1_000, "{} answers", expected.len());
    // The first of any answer is one of the first ten: the others only tie with it.
    for direction in [Vec3::NEG_Y, Vec3::X, Vec3::Z] {
        for step in 0..200 {
            let from =
                -direction * 12.0 + Vec3::splat(step as f32 * 0.04 - 4.0) * (Vec3::ONE - direction.abs());
            let hit = made.cast_shape(&Shape::Sphere { radius: 0.2 }, Pose::at(from), direction, 30.0, &ALL);
            let ray = made.cast_ray(from, direction, 30.0, &ALL);
            for target in hit.map(|hit| hit.target).into_iter().chain(ray.map(|hit| hit.target)) {
                assert!(
                    target < HitTarget::Static(ColliderId(10)),
                    "{target:?} from {from} along {direction}"
                );
            }
        }
    }

    let mut statics = thrice();
    statics.reverse();
    assert!(answers(&world(statics.clone())) == expected, "added the other way round");
    statics.rotate_left(11);
    statics.extend((1000..1200).map(far));
    let crowded = world(statics);
    assert!(answers(&crowded) == expected, "with colliders none of them meets");
    let copy = crowded.statics_copy();
    assert!(answers(&copy) == expected, "a copy of the statics");
    let (mut one, mut other) = (world(vec![far(1)]), copy);
    one.swap_statics(&mut other);
    assert!(answers(&one) == expected, "swapped in");
    drop((crowded, other));
    assert!(answers(&one) == expected, "with nobody else holding them");
}

/// Of hits a hair apart, the nearest is told whatever else is there and in whichever order: what a crowd answers is the
/// nearest of what each of it answers alone, then the lower target. A search that takes the first of two near hits
/// answers by its tree instead, for a ray that grazes a round side most of all.
#[test]
fn the_nearest_hit_wins_however_near_the_next_one_is() {
    let mut rng = Rng(97);
    // Round sides and faces within a tenth of a millimetre of one another, and a mesh and a field among them.
    let mut shapes = Vec::new();
    for index in 0..36_u32 {
        let hair = |rng: &mut Rng| rng.range(-1.0e-4, 1.0e-4);
        let radius = 1.0 + hair(&mut rng);
        let shape = match index % 6 {
            0 | 1 => StaticShape::Convex(Shape::Sphere { radius }),
            2 | 3 => StaticShape::Convex(Shape::Capsule { half_height: 2.0, radius }),
            4 => StaticShape::Convex(Shape::Box { half_extents: Vec3::new(radius, 1.0, 2.0) }),
            _ => {
                let corner = |x: f32, z: f32| Vec3::new(3.0 * x, 1.0 + hair(&mut Rng(index + 1)), 3.0 * z);
                StaticShape::Mesh {
                    vertices: vec![
                        corner(-1.0, -1.0),
                        corner(1.0, -1.0),
                        corner(1.0, 1.0),
                        corner(-1.0, 1.0),
                    ],
                    indices: vec![[0, 2, 1], [0, 3, 2]],
                }
            }
        };
        let place = Vec3::new(hair(&mut rng), hair(&mut rng), hair(&mut rng));
        shapes.push((shape, Pose::at(place)));
    }
    let build = |order: &[usize], extras: u32| {
        let far = (0..extras).map(|id| {
            let position = Vec3::new(id as f32 * 5.0 - 200.0, 60.0 + (id % 7) as f32, (id % 11) as f32 * 9.0);
            collider(1000 + id, StaticShape::Convex(Shape::Sphere { radius: 1.0 }), Pose::at(position))
        });
        let near = order.iter().enumerate().map(|(id, &index)| {
            let (shape, pose) = shapes[index].clone();
            collider(id as u32, shape, pose)
        });
        // Every third stands there as a body, added from the last to the first.
        let (bodies, near): (Vec<_>, Vec<_>) =
            near.partition(|each| each.id.0 % 3 == 2 && matches!(each.shape, StaticShape::Convex(_)));
        let mut world =
            PhysicsWorld::new(near.into_iter().chain(far).collect(), bodies.len()).expect("valid statics");
        for body in bodies.into_iter().rev() {
            let StaticShape::Convex(shape) = body.shape else { unreachable!("only convex ones are bodies") };
            let groups = CollisionGroups::new(Group::Character.mask(), GroupMask::ALL);
            world
                .add_body(BodyDesc { id: BodyId(body.id.0), shape, pose: body.pose, groups })
                .expect("it fits");
        }
        world
    };
    let straight: Vec<usize> = (0..shapes.len()).collect();
    let alone: Vec<PhysicsWorld> = straight.iter().map(|&index| build(&[index], 0)).collect();
    // As they are, the other way round, and three shuffles, some with far ones that give the tree another shape.
    let mut orders = vec![(straight.clone(), 0), (straight.iter().rev().copied().collect(), 0)];
    for extras in [0, 40, 300] {
        let mut order = straight.clone();
        for index in (1..order.len()).rev() {
            order.swap(index, rng.next() as usize % (index + 1));
        }
        orders.push((order, extras));
    }
    let worlds: Vec<_> = orders.into_iter().map(|(order, extras)| (build(&order, extras), order)).collect();
    let balls = [Shape::Sphere { radius: 0.3 }, CAPSULE, Shape::Box { half_extents: Vec3::splat(0.3) }];
    let mut near = [0; 2];
    for index in 0..4000 {
        // Past the round sides' rims, from a hair outside to a tenth of the way in, and as often anywhere.
        let along = way(&mut rng);
        let beside = along.cross(way(&mut rng)).normalize_or(along.any_orthonormal_vector());
        let graze = index % 2 == 0;
        let aside = if graze { 1.0 - rng.range(-1.0e-4, 0.03) } else { rng.range(0.0, 1.0) };
        let cast = index % 4 >= 2;
        let shape = balls[index % 3];
        let extent = if cast && index % 3 == 0 { 0.3 } else { 0.0 };
        let from = beside * (aside + extent) - along * 6.0;
        let pose = Pose::new(from, turn(&mut rng));
        let ask = |world: &PhysicsWorld| {
            if cast {
                world.cast_shape(&shape, pose, along, 12.0, &ALL).map(|hit| (hit.distance, hit.target))
            } else {
                world.cast_ray(from, along, 12.0, &ALL).map(|hit| (hit.distance, hit.target))
            }
        };
        let each: Vec<_> = alone.iter().map(|world| ask(world).map(|(distance, _)| distance)).collect();
        for (world, order) in &worlds {
            let nearest = order.iter().enumerate().filter_map(|(id, &index)| {
                let body = id % 3 == 2 && matches!(shapes[index].0, StaticShape::Convex(_));
                let id = id as u32;
                let target =
                    if body { HitTarget::Body(BodyId(id)) } else { HitTarget::Static(ColliderId(id)) };
                Some((each[index]?, target))
            });
            let nearest = nearest.min_by(|one, other| one.0.total_cmp(&other.0).then(one.1.cmp(&other.1)));
            assert_eq!(ask(world), nearest, "{index}: cast {cast} {shape:?} from {pose:?} along {along}");
        }
        let mut sorted: Vec<f32> = each.into_iter().flatten().collect();
        sorted.sort_by(f32::total_cmp);
        near[usize::from(cast)] += u32::from(sorted.len() > 1 && sorted[1] - sorted[0] < 1.0e-4);
    }
    assert!(near.into_iter().all(|near| near > 500), "hits near one another: {near:?}");
}

/// Two triangles at once, and the lower one's normal, whichever of them that is.
#[test]
fn an_exact_tie_goes_to_the_lower_triangle() {
    let corners = [
        Vec3::new(-1.0, 0.0, -1.0),
        Vec3::new(-1.0, 0.0, 1.0),
        Vec3::new(0.0, 1.0, 0.0),
        Vec3::new(1.0, 0.0, -1.0),
        Vec3::new(1.0, 0.0, 1.0),
    ];
    let (left, right) = ([0, 1, 2], [3, 4, 2]);
    for (indices, lower) in [(vec![left, right], -1.0), (vec![right, left], 1.0)] {
        let world = world(vec![collider(
            1,
            StaticShape::Mesh { vertices: corners.to_vec(), indices },
            Pose::IDENTITY,
        )]);
        // Down onto the corner they share, and a ball already in both.
        let ray = world.cast_ray(Vec3::Y * 3.0, Vec3::NEG_Y, 5.0, &ALL).expect("a hit");
        assert_eq!(ray.normal.x.signum(), lower, "{ray:?}");
        let ball = Shape::Sphere { radius: 0.5 };
        let inside = world.cast_shape(&ball, Pose::at(Vec3::Y * 0.5), Vec3::NEG_Y, 5.0, &ALL).expect("a hit");
        assert!(inside.started_overlapping);
        // From under the roof, so away from the sheet it's under.
        assert_eq!(inside.normal.x.signum(), -lower, "{inside:?}");
    }
}

/// Ground 12 km wide, all on one slope, with half-metre triangles in the middle and others kilometres long round them:
/// Jolt stores its corners in steps of 6 mm.
#[test]
fn a_mesh_kilometres_wide_is_met_within_a_millimetre() {
    let slope = |x: f32, z: f32| Vec3::new(x, x * 0.0625 - z * 0.03125, z);
    let (middle, side) = (Vec3::new(1000.0, 0.0, -2000.0), 64_u32);
    let mut vertices = Vec::new();
    for z in 0..=side {
        for x in 0..=side {
            vertices.push(slope(middle.x + x as f32 * 0.5, middle.z + z as f32 * 0.5));
        }
    }
    let at = |x: u32, z: u32| z * (side + 1) + x;
    let mut indices = Vec::new();
    for z in 0..side {
        for x in 0..side {
            indices.push([at(x, z), at(x, z + 1), at(x + 1, z)]);
            indices.push([at(x + 1, z), at(x, z + 1), at(x + 1, z + 1)]);
        }
    }
    let outer = vertices.len() as u32;
    let inner = [at(0, 0), at(side, 0), at(side, side), at(0, side)];
    for (x, z) in [(-6000.0, -6000.0), (6000.0, -6000.0), (6000.0, 6000.0), (-6000.0, 6000.0)] {
        vertices.push(slope(x, z));
    }
    for corner in 0..4 {
        let next = (corner + 1) % 4;
        indices.push([outer + corner, inner[corner as usize], outer + next]);
        indices.push([outer + next, inner[corner as usize], inner[next as usize]]);
    }
    let world = world(vec![collider(1, StaticShape::Mesh { vertices, indices }, Pose::IDENTITY)]);
    // A ball's surface meets a slope its radius over the slope's cosine above it.
    let normal = Vec3::new(-0.0625, 1.0, 0.03125);
    let lean = normal.length();
    let mut rng = Rng(5);
    for index in 0..6000 {
        let near = index % 3 != 0;
        let (low, high) = if near { (1.0, 31.0) } else { (-3500.0, 2500.0) };
        let (x, z) = (middle.x + rng.range(low, high), middle.z + rng.range(low, high));
        let from = slope(x, z) + Vec3::Y * 5.0;
        let ray = world.cast_ray(from, Vec3::NEG_Y, 10.0, &ALL).expect("no gap in the ground");
        assert!((ray.distance - 5.0).abs() < 1e-3, "a ray at {from}: {ray:?}");
        let radius = rng.range(0.05, 1.5);
        let hit = world
            .cast_shape(&Shape::Sphere { radius }, Pose::at(from), Vec3::NEG_Y, 10.0, &ALL)
            .expect("no gap in the ground");
        assert!((hit.distance - (5.0 - radius * lean)).abs() < 1e-3, "{radius} m at {from}: {hit:?}");
        assert!(hit.normal.distance(normal / lean) < 1e-2, "{radius} m at {from}: {hit:?}");
    }
}

/// Single precision over a triangle far wider than the body loses the ground under it: a search that trusts it stops metres
/// up in the air, or metres inside the ground.
/// A twig or a rope from across a room: where a ray meets it is right to a tenth of a millimetre, on a static and on a body.
#[test]
fn a_ray_meets_a_thin_capsule_from_far_off_where_it_is() {
    let mut rng = Rng(3);
    for case in 0..20_000 {
        let (half_height, radius) = (rng.range(0.2, 0.9), [0.01, 0.03, 0.1, 0.35][case % 4]);
        let capsule = Shape::Capsule { half_height, radius };
        // It stands at the origin, and the ray runs level toward a place across its side.
        let far = rng.range(2.0, 17.0);
        let angle = Vec3::new(rng.range(-1.0, 1.0), 0.0, rng.range(-1.0, 1.0));
        let Some(direction) = angle.try_normalize() else { continue };
        let side = Vec3::new(-direction.z, 0.0, direction.x);
        let aside = radius * rng.range(-0.97, 0.97);
        let height = Vec3::Y * half_height * rng.range(-0.9, 0.9);
        let origin = height + side * aside - direction * far;
        // Of the ray as it is in single precision.
        let [from, along, across] = [origin, direction, side].map(|v| v.as_dvec3());
        let off = from.dot(across) / across.length();
        let exact = -from.dot(along) / along.length() - (f64::from(radius * radius) - off * off).sqrt();
        let still = world(vec![collider(1, StaticShape::Convex(capsule), Pose::IDENTITY)]);
        let mut moving = PhysicsWorld::new(vec![], 1).expect("an empty world");
        let groups = CollisionGroups::new(Group::Character.mask(), Group::World.mask());
        let body = BodyDesc { id: BodyId(1), shape: capsule, pose: Pose::IDENTITY, groups };
        moving.add_body(body).expect("it fits");
        for (what, world) in [("static", still), ("body", moving)] {
            let hit = world.cast_ray(origin, direction, 30.0, &ALL);
            let met =
                hit.unwrap_or_else(|| panic!("case {case}: a ray through a {what} {capsule:?} missed it"));
            assert!(
                (f64::from(met.distance) - exact).abs() < 1e-4,
                "case {case}: a {what} {capsule:?} met after {}, not {exact}",
                met.distance
            );
        }
    }
}

/// A cable is one capsule: what's cast at it stops within 0.1 mm of touching, however long it is.
#[test]
fn a_cast_at_a_long_capsule_stops_where_they_touch() {
    let mut rng = Rng(99);
    for case in 0..8_000 {
        let half_height = [5.0, 60.0, 200.0, 1000.0][case % 4];
        let cable = Shape::Capsule { half_height, radius: rng.range(0.1, 1.5) };
        let mover = Shape::Capsule { half_height: rng.range(0.2, 0.9), radius: rng.range(0.2, 0.5) };
        let (Shape::Capsule { radius: a, .. }, Shape::Capsule { radius: b, .. }) = (cable, mover) else {
            unreachable!()
        };
        // Both upright, so from above they're two circles. No cast climbs 5 m, so none passes the cable's end.
        let off = way(&mut rng).with_y(0.0).normalize_or_zero();
        if off == Vec3::ZERO {
            continue;
        }
        let from = off * (a + b + rng.range(1.0, 6.0)) + Vec3::Y * (half_height - 5.0) * rng.range(-1.0, 1.0);
        let at = Vec3::new(rng.range(-20.0, 20.0), 1.0, rng.range(-20.0, 20.0));
        let aside = Vec3::new(-off.z, 0.0, off.x) * rng.range(-0.3, 0.3);
        let direction = (aside - off + Vec3::Y * rng.range(-0.6, 0.6)).normalize();
        let level = direction.with_y(0.0).as_dvec3().normalize();
        let beside = from.as_dvec3().cross(level).y.abs();
        if beside > f64::from(a + b) - 0.05 {
            continue;
        }
        let post = world(vec![collider(1, StaticShape::Convex(cable), Pose::at(at))]);
        let hit = post.cast_shape(&mover, Pose::at(at + from), direction, 20.0, &ALL);
        let hit = hit.unwrap_or_else(|| panic!("case {case}: {mover:?} from {from} missed {cable:?}"));
        let stands = (at + from).as_dvec3() - at.as_dvec3() + direction.as_dvec3() * f64::from(hit.distance);
        let gap = stands.with_y(0.0).length() - f64::from(a) - f64::from(b);
        assert!(gap.abs() < 1.1e-4, "case {case}: {mover:?} stops {gap} m from {cable:?}: {hit:?}");
    }
}

/// A box beside a cable or a pole, a centimetre or more off it or in it: it's told which, and the pole is told the same.
#[test]
fn a_box_beside_a_long_capsule_is_told_whether_they_overlap() {
    let mut rng = Rng(7);
    for case in 0..40_000 {
        let half_height = [0.5, 60.0, 1500.0, 6000.0][case % 4];
        let radius = rng.range(0.02, 3.0);
        let half = Vec3::new(rng.range(0.01, 1.0), rng.range(0.01, 1.0), rng.range(0.01, 1.0));
        // By the box's own axes, with the pole upright: from above it's a circle beside a rectangle.
        let gap = rng.range(0.01, 0.9) * if case % 3 == 0 { -radius.min(1.0) } else { 1.0 };
        let away = way(&mut rng).with_y(0.0).normalize_or(Vec3::X);
        let edge = Vec3::new(half.x.copysign(away.x), 0.0, half.z.copysign(away.z));
        let along = (half_height - 0.4) * rng.range(-1.0, 1.0);
        let pole = edge + away * (radius + gap) + Vec3::Y * along;
        // And all of it turned as one.
        let turned = turn(&mut rng);
        let pole = Pose::new(turned * pole, turned);
        let stands = Pose::new(Vec3::ZERO, turned);
        let (cube, capsule) = (Shape::Box { half_extents: half }, Shape::Capsule { half_height, radius });
        let what = format!("case {case}: {cube:?} at {stands:?}, {gap} m off {capsule:?} at {pole:?}");
        let mut found = [HitTarget::Static(ColliderId(0)); 1];
        let post = world(vec![collider(1, StaticShape::Convex(capsule), pole)]);
        let over = post.overlap(&cube, stands, &ALL, &mut found).found == 1;
        assert_eq!(over, gap < 0.0, "{what}, the box asking");
        let hit = post.cast_shape(&cube, stands, turned * away, 0.0, &ALL);
        assert_eq!(hit.is_some(), gap < 0.0, "{what}, the box cast: {hit:?}");
        let block = world(vec![collider(1, StaticShape::Convex(cube), stands)]);
        let over = block.overlap(&capsule, pole, &ALL, &mut found).found == 1;
        assert_eq!(over, gap < 0.0, "{what}, the pole asking");
    }
}

/// A capsule sunk into a face by exactly its radius: its core ends on the face, or a hair off it. They overlap, whichever of
/// the two asks.
#[test]
fn a_core_that_ends_on_a_face_overlaps_it() {
    let mut rng = Rng(12_345);
    for case in 0..40_000 {
        let half = Vec3::new(rng.range(0.1, 3.0), rng.range(0.1, 3.0), rng.range(0.1, 3.0));
        let (half_height, radius) = (rng.range(0.2, 0.9), rng.range(0.1, 0.6));
        let hair = [0.0, 1e-7, -1e-7, 1e-6][case / 2 % 4];
        let turned = if case % 3 == 0 { Quat::IDENTITY } else { turn(&mut rng) };
        // Near the origin nothing rounds the two apart.
        let at = Vec3::new(rng.range(-50.0, 50.0), rng.range(-5.0, 5.0), rng.range(-50.0, 50.0));
        let at = if case % 5 == 0 { at } else { Vec3::ZERO };
        let (face, on) = if case % 2 == 0 {
            let on = Vec3::new(rng.range(-0.9, 0.9) * half.x, half.y, rng.range(-0.9, 0.9) * half.z);
            (StaticShape::Convex(Shape::Box { half_extents: half }), on)
        } else {
            let [a, b, c] = [[-2.0, 0.0, -2.0], [-1.0, 0.0, 2.0], [2.0, 0.0, 0.0]]
                .map(|corner| Vec3::from(corner) * Vec3::new(half.x, 1.0, half.z));
            let on = a + (b - a) * rng.range(0.1, 0.45) + (c - a) * rng.range(0.1, 0.45);
            (StaticShape::Mesh { vertices: vec![a, b, c], indices: vec![[0, 1, 2]] }, on)
        };
        let capsule = Shape::Capsule { half_height, radius };
        // Turned about its own axis too, as a character on a turned floor is.
        let about = Quat::from_xyzw(0.0, rng.range(-1.0, 1.0), 0.0, 1.0);
        let pose = Pose::new(at, turned);
        let stands = Pose::new(
            at + turned * (on + Vec3::Y * (half_height + hair)),
            sapphire_math::det::quat_normalize(turned * about),
        );
        let what = format!("case {case}: {capsule:?} at {stands:?}, {hair} m off {face:?} at {pose:?}");
        let mut found = [HitTarget::Static(ColliderId(0)); 1];
        let ground = world(vec![collider(1, face.clone(), pose)]);
        assert_eq!(ground.overlap(&capsule, stands, &ALL, &mut found).found, 1, "{what}");
        let out = ground.penetration(&capsule, stands, &ALL).unwrap_or_else(|| panic!("{what}: no way out"));
        assert!((out.depth - radius).abs() < 1e-4 + 2.0 * half_height * 1e-4, "{what}: {out:?}");
        if let StaticShape::Convex(cube) = face {
            let post = world(vec![collider(1, StaticShape::Convex(capsule), stands)]);
            assert_eq!(post.overlap(&cube, pose, &ALL, &mut found).found, 1, "{what}, the box asking");
        }
    }
}

/// A mesh is where its corners say, however far that is from its own origin: it answers as the same mesh does that has
/// them round its origin and its pose moved instead.
#[test]
fn a_mesh_far_from_its_own_origin_is_met_where_its_corners_are() {
    // Bumpy ground of 1 m squares, its heights in 64ths of a metre, so that no corner rounds at 4 km. With `apron` it has
    // a triangle 60 m wide beside it, which makes it a mesh of two parts.
    let ground = |at: Vec3, apron: bool| {
        let side = 21_u32;
        let mut vertices: Vec<Vec3> = (0..side * side)
            .map(|k| {
                let bump = ((k * 7 + k / side * 13) % 5) as f32 / 64.0;
                at + Vec3::new((k % side) as f32 - 10.0, bump, (k / side) as f32 - 10.0)
            })
            .collect();
        let mut indices: Vec<[u32; 3]> = (0..(side - 1) * (side - 1))
            .flat_map(|k| {
                let a = k / (side - 1) * side + k % (side - 1);
                [[a, a + side, a + side + 1], [a, a + side + 1, a + 1]]
            })
            .collect();
        if apron {
            let first = vertices.len() as u32;
            vertices.extend(
                [[10.0, 0.0, -30.0], [10.0, 0.0, 30.0], [70.0, 0.0, 0.0]].map(|p| at + Vec3::from(p)),
            );
            indices.push([first, first + 1, first + 2]);
        }
        StaticShape::Mesh { vertices, indices }
    };
    let filter = QueryFilter::new(Group::World.mask());
    let groups = CollisionGroups::new(Group::Character.mask(), Group::World.mask());
    for apron in [false, true] {
        for axis in Vec3::AXES {
            for far in [0.0_f32, 400.0, 511.0, 513.0, 600.0, 1000.0, 4000.0, -600.0] {
                let at = axis * far;
                let what = format!("{at}, apron {apron}");
                let made = |shape, pose| PhysicsWorld::new(vec![collider(1, shape, pose)], 1).expect("valid");
                let mut worlds =
                    [made(ground(at, apron), Pose::IDENTITY), made(ground(Vec3::ZERO, apron), Pose::at(at))];
                // What a coordinate rounds by out there, over what two casts may differ by.
                let near = 2.0e-4 + 4.0 * f32::EPSILON * far.abs();
                let mut rng = Rng(5);
                for _ in 0..200 {
                    let over = Vec3::new(rng.range(-9.0, 9.0), rng.range(1.2, 3.0), rng.range(-9.0, 9.0));
                    let along = Vec3::new(rng.range(-0.4, 0.4), -1.0, rng.range(-0.4, 0.4)).normalize();
                    let turned = turn(&mut rng);
                    let [one, other] = worlds.each_ref().map(|world| {
                        world.cast_ray(at + over, along, 9.0, &filter).expect("ground").distance
                    });
                    assert!((one - other).abs() <= near, "{what}: a ray met it after {one}, not {other}");
                    for shape in [
                        CAPSULE,
                        Shape::Sphere { radius: 0.3 },
                        Shape::Box { half_extents: Vec3::splat(0.3) },
                    ] {
                        let pose = Pose::new(at + over, turned);
                        let [one, other] = worlds.each_ref().map(|world| {
                            let hit = world.cast_shape(&shape, pose, along, 9.0, &filter);
                            hit.unwrap_or_else(|| panic!("{what}: {shape:?} fell through from {over}"))
                        });
                        assert!(
                            (one.distance - other.distance).abs() <= 4.0 * near
                                && one.normal.dot(other.normal) > 0.99,
                            "{what}: {shape:?} from {over}: {one:?}, not {other:?}"
                        );
                        // As deep as its foot goes.
                        let sunk = Pose::new(at + Vec3::new(over.x, 0.2, over.z), turned);
                        let mut found = [HitTarget::Static(ColliderId(0)); 1];
                        assert_eq!(worlds[0].overlap(&shape, sunk, &filter, &mut found).found, 1, "{what}");
                        let [one, other] =
                            worlds.each_ref().map(|world| world.penetration(&shape, sunk, &filter));
                        assert_eq!(one.is_some(), other.is_some(), "{what}: {shape:?}");
                        if let Some((one, other)) = one.zip(other) {
                            assert!(
                                (one.depth - other.depth).abs() <= near,
                                "{what}: {shape:?}: {one:?}, not {other:?}"
                            );
                        }
                    }
                }
                // Two seconds of walking with gravity's pull.
                for world in &mut worlds {
                    let pose = Pose::at(at + Vec3::new(-3.0, 1.2, 0.4));
                    world
                        .add_body(BodyDesc { id: BodyId(1), shape: CAPSULE, pose, groups })
                        .expect("it fits");
                }
                for tick in 0..120 {
                    let [one, other] = worlds.each_mut().map(|world| {
                        let motion = Vec3::new(0.05, -0.1, 0.01);
                        let moved = world.move_and_collide(BodyId(1), motion, &MoveOptions::default());
                        moved.expect("it moves").position - at
                    });
                    assert!(one.distance(other) < 0.01, "{what}, tick {tick}: it's at {one}, not {other}");
                    assert!(one.y > 0.85, "{what}, tick {tick}: it sank to {one}");
                }
            }
        }
    }
}

#[test]
fn a_sweep_stops_on_the_ground_however_wide_its_triangles_are() {
    let mut rng = Rng(7);
    for side in [16.0_f32, 48.0, 1000.0, 32_000.0] {
        for slope in [0.0, 0.125] {
            let ground = |x: f32, z: f32| Vec3::new(x, slope * x, z);
            let far = side / 2.0;
            let vertices = vec![ground(-far, -far), ground(far, -far), ground(far, far), ground(-far, far)];
            let shape = StaticShape::Mesh { vertices, indices: vec![[0, 2, 1], [0, 3, 2]] };
            let world = world(vec![collider(1, shape, Pose::IDENTITY)]);
            let up = Vec3::new(-slope, 1.0, 0.0).normalize();
            for index in 0..6000 {
                let radius = rng.range(0.05, 0.6);
                let rotation = turn(&mut rng);
                let sides = [rotation * Vec3::X, rotation * Vec3::Y, rotation * Vec3::Z]
                    .map(|side| side.dot(up).abs());
                // The shape, and how far below its center it reaches.
                let (shape, below) = match index % 3 {
                    0 => (Shape::Sphere { radius }, radius),
                    1 => (
                        Shape::Capsule { half_height: radius * 1.5, radius },
                        radius + radius * 1.5 * sides[1],
                    ),
                    _ => {
                        let half = Vec3::new(radius, radius * 0.7, radius * 1.3);
                        (Shape::Box { half_extents: half }, half.dot(Vec3::from(sides)))
                    }
                };
                // Down onto a point near where the two triangles meet, well inside the rim.
                let along = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, -0.05), rng.range(-1.0, 1.0));
                let along = along.normalize();
                let room = (far - 5.0).min(4000.0);
                let x = rng.range(-room, room);
                let to = ground(x, x + rng.range(-2.0, 2.0));
                let height = rng.range(1.7, 2.5);
                let closing = -along.dot(up);
                let from = to + up * height;
                if closing < 0.05 || (from + along * height / closing - to).length() > 20.0 {
                    continue;
                }
                let start = (from - ground(0.0, 0.0)).dot(up) - below;
                let (expected, end) = (start / closing, from + along * (start / closing));
                if end.x.abs().max(end.z.abs()) > far - 2.0 {
                    continue;
                }
                let hit = world.cast_shape(&shape, Pose::new(from, rotation), along, 200.0, &ALL);
                let hit = hit.expect("there's no gap in the ground");
                // Across the ground: along a shallow way, a hair of height is a long way.
                assert!(
                    (hit.distance - expected).abs() * closing < 1e-3,
                    "{shape:?} from {from} along {along} at ground {side} m wide sloping {slope}: \
                     {} m and not {expected} m",
                    hit.distance
                );
                assert!(hit.normal.distance(up) < 0.02, "{shape:?} from {from} along {along}: {hit:?}");
            }
        }
    }
}

/// A core a fraction of a millimetre beside a triangle isn't through it.
#[test]
fn a_core_just_past_an_edge_leaves_by_the_edge() {
    let vertices = vec![Vec3::ZERO, Vec3::new(0.0, 0.0, 1.0), Vec3::new(-1.0, 0.0, 0.5)];
    let world =
        world(vec![collider(1, StaticShape::Mesh { vertices, indices: vec![[0, 1, 2]] }, Pose::IDENTITY)]);
    let (radius, half_height) = (0.25, 0.5);
    for micrometres in [10.0_f32, 100.0, 270.0, 1000.0] {
        for lift in [-0.4_f32, 0.1, 0.45] {
            let beside = micrometres * 1e-6;
            let pose = Pose::at(Vec3::new(beside, lift, 0.4));
            let found =
                world.penetration(&Shape::Capsule { half_height, radius }, pose, &ALL).expect("they overlap");
            assert!((found.depth - (radius - beside)).abs() < 1e-5, "{micrometres} µm: {found:?}");
            assert!(found.normal.distance(Vec3::X) < 0.02, "{micrometres} µm: {found:?}");
        }
    }
}

/// A core inside a box leaves through a face: over an edge can be shorter, but which edge changes with every step.
#[test]
fn a_core_in_a_box_leaves_through_the_nearest_face() {
    let mut rng = Rng(31);
    let mut inside = 0;
    for _ in 0..4000 {
        let half = Vec3::new(rng.range(0.3, 2.0), rng.range(0.3, 2.0), rng.range(0.3, 2.0));
        let place = Pose::new(Vec3::new(3.0, -2.0, 5.0), turn(&mut rng));
        let solid = StaticShape::Convex(Shape::Box { half_extents: half });
        let world = world(vec![collider(1, solid, place)]);
        let (radius, half_height) = (rng.range(0.1, 0.5), rng.range(0.1, 1.0));
        // Its center in the box, so its core goes into it whichever way it's turned.
        let center = Vec3::new(rng.range(-0.95, 0.95), rng.range(-0.95, 0.95), rng.range(-0.95, 0.95)) * half;
        let pose = Pose::new(place.position + place.rotation * center, turn(&mut rng));
        let end = (place.rotation.inverse() * (pose.rotation * Vec3::Y)).abs() * half_height;
        let least = (half - center.abs() + end).min_element() + radius;
        for shape in [Shape::Capsule { half_height, radius }, Shape::Sphere { radius }] {
            let found = world.penetration(&shape, pose, &ALL).expect("they overlap");
            let least = if matches!(shape, Shape::Sphere { .. }) {
                (half - center.abs()).min_element() + radius
            } else {
                least
            };
            assert!(
                (found.depth - least).abs() < 1e-5,
                "{shape:?} at {pose:?} in {half}: {least} m, {found:?}"
            );
            let normal = (place.rotation.inverse() * found.normal).abs();
            assert!(normal.max_element() > 0.99999, "{shape:?} at {pose:?} in {half}: {found:?}");
            let out = Pose::new(pose.position + found.normal * (found.depth + 1e-4), pose.rotation);
            assert!(world.penetration(&shape, out, &ALL).is_none(), "{shape:?} at {pose:?}: {found:?}");
            inside += 1;
        }
    }
    assert_eq!(inside, 8000);
}

/// A body pushed into the ground until its core is through it leaves by the side its center is on. The shortest way out
/// can be the other one.
#[test]
fn a_core_through_the_ground_leaves_by_the_side_it_came_from() {
    // Rough, and nowhere steeper than one in three.
    let (columns, rows) = (33, 33);
    let mut rng = Rng(12);
    let field = HeightField {
        spacing: 1.0,
        columns,
        rows,
        height_min: -10.0,
        height_max: 10.0,
        heights: (0..columns * rows).map(|_| 32_768 + (rng.next() % 760) as u16).collect(),
        holes: vec![0; HeightField::hole_words(columns, rows)].into(),
    };
    let mut vertices = Vec::new();
    for z in 0..rows {
        for x in 0..columns {
            vertices.push(Vec3::new(x as f32 * field.spacing, field.height(x, z), z as f32 * field.spacing));
        }
    }
    let mut indices = Vec::new();
    for z in 0..rows - 1 {
        for x in 0..columns - 1 {
            let at = |dx: u32, dz: u32| (z + dz) * columns + x + dx;
            indices.extend([[at(0, 0), at(0, 1), at(1, 1)], [at(0, 0), at(1, 1), at(1, 0)]]);
        }
    }
    let middle = Vec3::new((columns - 1) as f32, 0.0, (rows - 1) as f32) * field.spacing * 0.5;
    let shapes = [StaticShape::HeightField(field), StaticShape::Mesh { vertices, indices }];
    for shape in shapes {
        let world = world(vec![collider(1, shape, Pose::IDENTITY)]);
        let mut rng = Rng(11);
        for _ in 0..400 {
            let at = middle + Vec3::new(rng.range(-8.0, 8.0), 50.0, rng.range(-8.0, 8.0));
            let ground = world.floor_below(at, 100.0).expect("ground there");
            // Its center up to 0.4 m from the ground, and its core 0.55 m long each way.
            let over = rng.range(0.1, 0.4);
            for side in [1.0, -1.0] {
                let pose = Pose::at(at.with_y(ground + over * side));
                let found = world.penetration(&CAPSULE, pose, &ALL).expect("it's in the ground");
                assert!(found.normal.y * side > 0.5, "{over} m to the {side} side of {ground}: {found:?}");
                assert!(found.depth > 0.35, "past its radius: {found:?}");
            }
        }
    }
}

/// And clear of it, where the triangle's corners are kilometres off.
#[test]
fn a_core_through_a_triangle_12_km_across_is_pushed_clear() {
    let mut rng = Rng(31);
    for index in 0..2000 {
        let (u, v) = (way(&mut rng), way(&mut rng));
        let up = u.cross(v).normalize_or(Vec3::Y);
        let along = up.any_orthonormal_vector();
        let across = up.cross(along);
        // Round the origin, and up to a metre off it.
        let off = up * rng.range(-1.0, 1.0);
        let corners = [(-4e3, -4e3), (8e3, -3e3), (-3e3, 8e3)].map(|(x, y)| off + along * x + across * y);
        let [a, b, c] = corners.map(Vec3::as_dvec3);
        let normal = (b - a).cross(c - a).normalize();
        let level = normal.dot(a);
        let shape = StaticShape::Mesh { vertices: corners.to_vec(), indices: vec![[0, 1, 2]] };
        let world = world(vec![collider(1, shape, Pose::IDENTITY)]);
        // Its core goes through: the centre is up to 0.1 m off the plane, and an end is further.
        let pose = Pose::new((normal * level).as_vec3() + way(&mut rng) * 0.1, turn(&mut rng));
        let end = (pose.rotation * Vec3::Y * 0.55).as_dvec3();
        if end.dot(normal).abs() < 0.11 {
            continue;
        }
        let found = world.penetration(&CAPSULE, pose, &ALL).expect("it's in it");
        let out = pose.position.as_dvec3() + found.normal.as_dvec3() * f64::from(found.depth);
        let clear = (out.dot(normal) - level).abs() - end.dot(normal).abs() - 0.35;
        assert!(clear.abs() < 1e-5, "{index}: {clear} m clear, by {found:?}");
        assert!((found.point.as_dvec3().dot(normal) - level).abs() < 1e-5, "{index}: {found:?}");
    }
}

/// How far a shape's corners reach along `axis`.
fn reach(corners: impl Iterator<Item = Vec3>, axis: Vec3) -> (f32, f32) {
    corners
        .map(|corner| corner.dot(axis))
        .fold((f32::MAX, f32::MIN), |(low, high), at| (low.min(at), high.max(at)))
}

fn corners(half: Vec3, pose: Pose) -> impl Iterator<Item = Vec3> {
    (0..8).map(move |index| {
        let side = |bit: u32| if index >> bit & 1 == 0 { -1.0 } else { 1.0 };
        pose.position + pose.rotation * (half * Vec3::new(side(0), side(1), side(2)))
    })
}

/// A sharp box has no radius to blur where it touches, and its normal still has to part it from what it met.
#[test]
fn a_box_casts_normal_parts_it_from_what_it_met() {
    let mut rng = Rng(21);
    let half = |rng: &mut Rng| Vec3::new(rng.range(0.02, 1.5), rng.range(0.02, 1.5), rng.range(0.02, 1.5));
    let mut met = 0;
    for index in 0..6000 {
        let (other, at) = (half(&mut rng), Pose::new(way(&mut rng) * rng.range(0.0, 1.0), turn(&mut rng)));
        let flat = index % 2 == 0;
        let points: Vec<Vec3> =
            if flat { corners(other, at).step_by(3).collect() } else { corners(other, at).collect() };
        let target = if flat {
            StaticShape::Mesh { vertices: points.clone(), indices: vec![[0, 1, 2]] }
        } else {
            StaticShape::Convex(Shape::Box { half_extents: other })
        };
        let world = world(vec![collider(1, target, if flat { Pose::IDENTITY } else { at })]);
        let (size, along) = (half(&mut rng), way(&mut rng));
        let aim = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 1.0), rng.range(-1.0, 1.0));
        let start = Pose::new(aim - along * 8.0, turn(&mut rng));
        let Some(hit) = world.cast_shape(&Shape::Box { half_extents: size }, start, along, 16.0, &ALL) else {
            continue;
        };
        met += 1;
        assert!((hit.normal.length() - 1.0).abs() < 1e-5 && hit.normal.dot(along) < 1e-5, "{hit:?}");
        let there = Pose::new(start.position + along * hit.distance, start.rotation);
        let (_, top) = reach(points.into_iter(), hit.normal);
        let (bottom, _) = reach(corners(size, there), hit.normal);
        assert!((bottom - top).abs() < 2e-5, "{index}: they're {} m apart along {hit:?}", bottom - top);
    }
    assert!(met > 2000, "only {met} met");
}

/// How far a point of a round shape's core, or all of it, is from a box around the origin.
fn from_box(core: [DVec3; 2], half: DVec3) -> f64 {
    let far = |t: f64| {
        let point = core[0].lerp(core[1], t);
        (point.abs() - half).max(DVec3::ZERO).length()
    };
    // The distance along a segment is convex, so thirds find its least.
    let (mut low, mut high) = (0.0, 1.0);
    for _ in 0..80 {
        let (a, b) = (low + (high - low) / 3.0, high - (high - low) / 3.0);
        if far(a) <= far(b) { high = b } else { low = a }
    }
    far(low).min(far(0.0)).min(far(1.0))
}

/// A sweep of a round shape that closes on what it meets at under 0.05 stops where Jolt's does, which can be millimetres
/// along the way from where the two touch. They're within 0.1 mm of touching there all the same, to either side.
#[test]
#[allow(clippy::disallowed_methods, reason = "a test's own spread, compared with nothing recorded")]
fn a_shallow_sweep_stops_within_a_tenth_of_a_millimetre_of_touching() {
    const TOUCHING: f64 = 1.0e-4;
    let mut rng = Rng(41);
    for (half, at) in [
        (Vec3::new(0.3, 0.5, 0.2), Vec3::ZERO),
        (Vec3::new(4.0, 1.0, 3.0), Vec3::new(8000.0, 100.0, -6000.0)),
        (Vec3::new(100.0, 0.5, 100.0), Vec3::ZERO),
        (Vec3::new(3000.0, 1.0, 3000.0), Vec3::ZERO),
    ] {
        let place = Pose::new(at, turn(&mut rng));
        let solid = StaticShape::Convex(Shape::Box { half_extents: half });
        let world = world(vec![collider(1, solid, place)]);
        let back = place.rotation.as_dquat().normalize().inverse();
        let mut shallow = 0;
        for index in 0..4000 {
            // Onto a point of a face, at every size of approach alike.
            let spot = Vec3::new(rng.range(-1.0, 1.0), 1.0, rng.range(-1.0, 1.0)) * half;
            let approach = rng.range(-11.5, -3.0).exp();
            let heading = Vec3::new(rng.range(-1.0, 1.0), 0.0, rng.range(-1.0, 1.0)).normalize_or(Vec3::X);
            let along = place.rotation * (heading * (1.0 - approach * approach).sqrt() - Vec3::Y * approach);
            let (radius, half_height, rotation) =
                (rng.range(0.05, 0.6), rng.range(0.05, 1.2), turn(&mut rng));
            let round = index % 2 == 0;
            let shape = if round { Shape::Sphere { radius } } else { Shape::Capsule { half_height, radius } };
            let half_height = if round { 0.0 } else { half_height };
            let below = (place.rotation.inverse() * (rotation * Vec3::Y)).y.abs() * half_height + radius;
            let from =
                place.position + place.rotation * (spot + Vec3::Y * below) - along * rng.range(0.0, 6.0);
            let Some(hit) = world.cast_shape(&shape, Pose::new(from, rotation), along, 9.0, &ALL) else {
                continue;
            };
            if hit.started_overlapping || -hit.normal.dot(along) >= 0.05 {
                continue;
            }
            shallow += 1;
            let center = from.as_dvec3() + along.as_dvec3() * f64::from(hit.distance) - at.as_dvec3();
            let end = rotation.as_dquat().normalize() * DVec3::Y * f64::from(half_height);
            let gap =
                from_box([back * (center - end), back * (center + end)], half.as_dvec3()) - f64::from(radius);
            // And what single precision makes of a distance and a box this wide.
            let rounding = 1.0e-6 + 1.0e-8 * f64::from(half.max_element());
            assert!(
                gap.abs() <= TOUCHING + rounding,
                "{shape:?} from {from} along {along} stops {gap} m from a box of {half}: {hit:?}"
            );
        }
        assert!(shallow > 2000, "{shallow}");
    }
}

/// A shape well inside the top of a very wide box overlaps it. Jolt's search over the whole box misses a few places in a
/// hundred thousand, 20 cm in as much as anywhere and most near the diagonal, so past 32 m it's asked of the piece nearby
/// too.
#[test]
fn a_shape_well_inside_a_very_wide_box_overlaps_it() {
    let mut rng = Rng(53);
    for (side, places) in [(200.0_f32, 100_000), (1000.0, 60_000), (6000.0, 30_000), (30_000.0, 30_000)] {
        let half = side / 2.0;
        let block = StaticShape::Convex(Shape::Box { half_extents: Vec3::new(half, 1.0, half) });
        let world = world(vec![collider(1, block, Pose::IDENTITY)]);
        for index in 0..places {
            let rotation = turn(&mut rng);
            let radius = rng.range(0.1, 0.6);
            let sides = [Vec3::X, Vec3::Y, Vec3::Z].map(|side| (rotation * side).y.abs());
            let (shape, below) = if index % 4 == 0 {
                (Shape::Capsule { half_height: 0.7, radius }, radius + 0.7 * sides[1])
            } else {
                let half = Vec3::new(radius, 0.4, 0.8);
                (Shape::Box { half_extents: half }, half.dot(Vec3::from(sides)))
            };
            let room = half - 1.5;
            let into = [0.05, 0.1, 0.2][index % 3];
            let x = rng.range(-room, room);
            let z = if index % 2 == 0 {
                (x + rng.range(-0.5, 0.5)).clamp(-room, room)
            } else {
                rng.range(-room, room)
            };
            let at = Vec3::new(x, 1.0 + below - into, z);
            let pose = Pose::new(at, rotation);
            let found = world.overlap(&shape, pose, &ALL, &mut []).found;
            assert_eq!(found, 1, "{shape:?} {into} m into {side} m, {pose:?}");
            if index % 4 == 0 {
                let out = world.penetration(&shape, pose, &ALL).expect("a way out of what it overlaps");
                assert!(
                    (out.depth - into).abs() < 1e-3 && out.normal.y > 0.999,
                    "{into} m into {side} m: {out:?}"
                );
            }
        }
    }
}

/// A shape a hair off a very large one doesn't overlap it. Jolt's search for the nearest points takes shapes a few
/// ten-thousandths of their size apart for ones that touch, which is a metre beside a box of kilometres: its search for
/// an overlap parts them first.
#[test]
fn a_shape_beside_a_very_large_one_doesnt_overlap_it() {
    let mut rng = Rng(53);
    for side in [30.0_f32, 200.0, 6000.0, 30_000.0] {
        let far = side / 2.0;
        let corner = |x: f32, z: f32| Vec3::new(x * far, 0.0, z * far);
        let sheet = StaticShape::Mesh {
            vertices: vec![corner(-1.0, -1.0), corner(1.0, -1.0), corner(1.0, 1.0), corner(-1.0, 1.0)],
            indices: vec![[0, 2, 1], [0, 3, 2]],
        };
        let block = StaticShape::Convex(Shape::Box { half_extents: Vec3::new(far, 1.0, far) });
        for (shape, top) in [(sheet, 0.0), (block, 1.0)] {
            let world = world(vec![collider(1, shape, Pose::IDENTITY)]);
            for index in 0..3000 {
                let rotation = turn(&mut rng);
                let radius = rng.range(0.1, 0.6);
                let sides = [Vec3::X, Vec3::Y, Vec3::Z].map(|side| (rotation * side).y.abs());
                let (shape, below) = match index % 3 {
                    0 => (Shape::Sphere { radius }, radius),
                    1 => (Shape::Capsule { half_height: 0.7, radius }, radius + 0.7 * sides[1]),
                    _ => {
                        let half = Vec3::new(radius, 0.4, 0.8);
                        (Shape::Box { half_extents: half }, half.dot(Vec3::from(sides)))
                    }
                };
                // Well inside the rim, and near the line the two triangles share.
                let x = rng.range(-0.3, 0.3) * side;
                let at = |gap: f32| {
                    Pose::new(
                        Vec3::new(x, top + below + gap, x + if index % 2 == 0 { 0.1 } else { 3.0 }),
                        rotation,
                    )
                };
                let overlaps = |pose| world.overlap(&shape, pose, &ALL, &mut []).found != 0;
                for gap in [0.0001, 0.001, 0.01, 0.1, 0.5] {
                    assert!(!overlaps(at(gap)), "{shape:?} {gap} m above {side} m, {:?}", at(gap));
                    assert!(world.penetration(&shape, at(gap), &ALL).is_none(), "{shape:?} {gap} m off");
                }
            }
        }
    }
}
