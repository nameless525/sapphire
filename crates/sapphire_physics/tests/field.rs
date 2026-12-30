//! Height fields (M6 W12b) against the same ground as a triangle mesh: every query, and a body's moves, answer
//! alike over both, and a hole is nothing at all.

mod common;

use common::field_ground as ground;
use glam::Vec3;
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HeightField, HitTarget, MoveOptions,
    MoveOutcome, PhysicsWorld, Pose, QueryFilter, Shape, ShapeHit, StaticCollider, StaticShape, WorldError,
};

const ALL: QueryFilter = QueryFilter::new(GroupMask::ALL);
/// How far a field's answer may stand from its mesh's: the row's 1e-5 m.
const SAME: f32 = 1e-5;
/// And where a shape may stop anywhere within Jolt's own tolerance of touching, or the mesh's own rounding of its corners
/// adds up: 0.1 mm.
const TOUCHING: f32 = 1e-4;

/// The same ground as a mesh: each sample a vertex, each square that isn't a hole its two triangles, by
/// [`HeightField::square`]'s diagonal.
fn as_mesh(field: &HeightField) -> StaticShape {
    let vertices = (0..field.rows)
        .flat_map(|j| (0..field.columns).map(move |i| (i, j)))
        .map(|(i, j)| Vec3::new(i as f32 * field.spacing, field.height(i, j), j as f32 * field.spacing))
        .collect::<Vec<_>>();
    let mut indices = Vec::new();
    for j in 0..field.rows - 1 {
        for i in 0..field.columns - 1 {
            let Some(square) = field.square(i, j) else { continue };
            let at = |di: u32, dj: u32| (j + dj) * field.columns + i + di;
            let triangles = [[at(0, 0), at(0, 1), at(1, 1)], [at(0, 0), at(1, 1), at(1, 0)]];
            for (triangle, corners) in triangles.into_iter().zip(square) {
                assert_eq!(
                    triangle.map(|k| vertices[k as usize]),
                    corners,
                    "the mesh is the field's triangles"
                );
            }
            indices.extend(triangles);
        }
    }
    StaticShape::Mesh { vertices, indices }
}

/// Two cells side by side along X, from x = −16, z = −16, the first with a 3 × 2 m hole by (4, 4).
fn cells() -> Vec<(ColliderId, HeightField, Pose)> {
    let hole: Vec<(u32, u32)> = (4..7).flat_map(|i| (4..6).map(move |j| (i, j))).collect();
    [(-16.0, hole), (16.0, Vec::new())]
        .into_iter()
        .zip(1..)
        .map(|((x, holes), id)| {
            (ColliderId(id), common::field_cell([x, -16.0], &holes), Pose::at(Vec3::new(x, 0.0, -16.0)))
        })
        .collect()
}

fn hole_centre() -> Vec3 {
    Vec3::new(-16.0 + 5.5, 0.0, -16.0 + 5.0)
}

/// The two cells as fields, or as meshes.
fn world(meshes: bool) -> PhysicsWorld {
    let statics = cells()
        .into_iter()
        .map(|(id, field, pose)| StaticCollider {
            id,
            shape: if meshes { as_mesh(&field) } else { StaticShape::HeightField(field) },
            pose,
            memberships: Group::World.mask(),
        })
        .collect();
    PhysicsWorld::new(statics, 8).expect("the cells build")
}

#[track_caller]
fn same(field: Vec3, mesh: Vec3, what: &str) {
    same_within(SAME, field, mesh, what);
}

#[track_caller]
fn same_within(far: f32, field: Vec3, mesh: Vec3, what: &str) {
    assert!((field - mesh).abs().max_element() <= far, "{what}: the field says {field}, the mesh {mesh}");
}

/// How far apart two hits' points may be, in metres: a point where a shape touches a nearly flat face is poorly
/// held by its distance (3.7e-5 m apart for a capsule measured, its distance within [`SAME`]).
const POINT: f32 = 1e-3;

/// Whether two hits are the same: the same thing, as far within [`SAME`], facing the same way, at the same point
/// within [`POINT`]. Returns how far apart they are.
#[track_caller]
fn same_hit(field: Option<ShapeHit>, mesh: Option<ShapeHit>, what: &str) -> f32 {
    same_hit_within(SAME, field, mesh, what)
}

#[track_caller]
fn same_hit_within(far: f32, field: Option<ShapeHit>, mesh: Option<ShapeHit>, what: &str) -> f32 {
    match (field, mesh) {
        (None, None) => 0.0,
        (Some(field), Some(mesh)) => {
            assert_eq!(
                (field.target, field.started_overlapping),
                (mesh.target, mesh.started_overlapping),
                "{what}"
            );
            let apart = (field.distance - mesh.distance).abs();
            assert!(apart <= far, "{what}: {field:?} against {mesh:?}");
            assert!(field.normal.dot(mesh.normal) > 0.999, "{what}: {field:?} against {mesh:?}");
            let off = (field.point - mesh.point).abs().max_element();
            assert!(off <= POINT, "{what}: {field:?} against {mesh:?}");
            apart
        }
        _ => panic!("{what}: the field says {field:?}, the mesh {mesh:?}"),
    }
}

/// An xorshift's places over both cells, a little past their edges, and directions mostly down.
fn places(count: u32) -> impl Iterator<Item = (Vec3, Vec3)> {
    let mut rng = common::Rng(0x5eed_f1e1);
    (0..count).map(move |_| {
        let x = rng.range(-18.0, 50.0);
        let z = rng.range(-18.0, 18.0);
        let at = Vec3::new(x, ground(x, z) + rng.range(-0.4, 3.0), z);
        let along = Vec3::new(rng.range(-1.0, 1.0), rng.range(-1.0, 0.3), rng.range(-1.0, 1.0));
        (at, along)
    })
}

#[test]
fn rays_and_floors_meet_a_field_where_they_meet_its_mesh() {
    let (fields, meshes) = (world(false), world(true));
    let mut hits = 0;
    for (at, along) in places(2_000) {
        let [field, mesh] =
            [&fields, &meshes].map(|world| world.cast_ray(at + Vec3::Y * 4.0, along, 40.0, &ALL));
        match (field, mesh) {
            (None, None) => {}
            (Some(field), Some(mesh)) => {
                hits += 1;
                assert_eq!(field.target, mesh.target);
                assert!((field.distance - mesh.distance).abs() <= SAME, "{field:?} against {mesh:?}");
                same(field.normal, mesh.normal, "a ray's normal");
            }
            _ => panic!("from {at} along {along}: the field says {field:?}, the mesh {mesh:?}"),
        }
        let [field, mesh] = [&fields, &meshes].map(|world| world.floor_below(at + Vec3::Y * 4.0, 64.0));
        assert_eq!(field.is_some(), mesh.is_some(), "the floor below {at}");
        if let (Some(field), Some(mesh)) = (field, mesh) {
            assert!((field - mesh).abs() <= SAME, "the floor below {at}: {field} against {mesh}");
        }
    }
    // Those that miss go up, or off the cells, or leave 40 m along a shallow line first.
    assert!(hits > 800, "plenty of them reach the ground: {hits}");
    // Straight down onto a sample, the floor is its height as decoded, to a ray's rounding.
    let field = &cells()[1].1;
    let floor = fields.floor_below(Vec3::new(16.0 + 7.0, 30.0, -16.0 + 9.0), 64.0).expect("the ground");
    assert!((floor - field.height(7, 9)).abs() <= SAME, "{floor} against {}", field.height(7, 9));
}

/// Ground over a point (M6 W2b): under a field the ground's underside is over it, as under its mesh, wherever
/// the field reaches and from far under its lowest sample; over it, or under its hole, there's none.
#[test]
fn ground_over_a_point_is_a_fields_underside_as_its_meshs() {
    let (fields, meshes) = (world(false), world(true));
    let mut rng = common::Rng(0x0b5e_4ed0);
    let (mut under, mut over) = (0, 0);
    for _ in 0..2_000 {
        let x = rng.range(-18.0, 50.0);
        let z = rng.range(-18.0, 18.0);
        // Never within a few centimetres of the ground, which its 16-bit heights hold to a millimetre.
        let height = rng.range(0.05, 20.0) * if rng.next().is_multiple_of(2) { 1.0 } else { -1.0 };
        let at = Vec3::new(x, ground(x, z) + height, z);
        let [field, mesh] = [&fields, &meshes].map(|world| world.ground_over(at, 64.0));
        assert_eq!(field, mesh, "ground over {at}");
        let on_the_cells = (-16.0..48.0).contains(&x) && (-16.0..16.0).contains(&z);
        let in_the_hole = (-12.0..-9.0).contains(&x) && (-12.0..-10.0).contains(&z);
        // The cliff's face runs across the square from x = 23 to 24, where the field's surface isn't `ground`'s.
        let on_the_cliff = (23.0..=24.0).contains(&x);
        if on_the_cells && !in_the_hole && !on_the_cliff {
            assert_eq!(field, height < 0.0, "ground over {at}, {height} m off the ground");
        } else if !on_the_cells {
            assert!(!field, "nothing off the cells, over {at}");
        }
        under += u32::from(field);
        over += u32::from(!field);
    }
    assert!(under > 600 && over > 600, "both sides: {under} under, {over} over");
    // Under the hole there's no ground, though the ground stands round it.
    let hole = hole_centre();
    assert!(!fields.ground_over(Vec3::new(hole.x, ground(hole.x, hole.z) - 2.0, hole.z), 64.0), "the hole");
    let beside = Vec3::new(hole.x + 2.5, ground(hole.x + 2.5, hole.z) - 2.0, hole.z);
    assert!(fields.ground_over(beside, 64.0), "beside it");
}

#[test]
fn shapes_cast_onto_a_field_as_onto_its_mesh_once_a_cell() {
    let (fields, meshes) = (world(false), world(true));
    let shapes = [
        Shape::Sphere { radius: 0.4 },
        common::CAPSULE,
        Shape::Box { half_extents: Vec3::new(0.4, 0.3, 0.5) },
    ];
    let (mut hits, mut shallows, mut largest) = (0, 0, [0.0f32; 3]);
    for (k, (at, along)) in places(600).enumerate() {
        let shape = shapes[k % 3];
        let pose = Pose::at(at + Vec3::Y * 1.5);
        let [field, mesh] = [&fields, &meshes].map(|world| world.cast_shape(&shape, pose, along, 12.0, &ALL));
        hits += usize::from(field.is_some());
        // A round shape that closes on the ground at under 0.05 is left where Jolt stops it, which is within 0.1 mm of
        // touching: the field's triangle and the mesh's, a few micrometres apart as each stores it, stop it at two such
        // places. A hair of height is twenty and more along so shallow a way. Every other cast ends where the two touch.
        let shallow = k % 3 != 2
            && field.is_some_and(|hit| !hit.started_overlapping && -hit.normal.dot(along.normalize()) < 0.05);
        shallows += u32::from(shallow);
        let far = if shallow { TOUCHING } else { SAME };
        let apart = same_hit_within(far, field, mesh, &format!("{shape:?} from {at} along {along}"));
        largest[k % 3] = largest[k % 3].max(apart);
    }
    eprintln!(
        "casts onto a field stand from its mesh's by at most {largest:?} m: a sphere, a capsule, a box"
    );
    assert!(hits > 300, "most of them reach the ground: {hits}");
    assert!(shallows < 20, "few of them graze it: {shallows}");

    // Along the seam's line, a sphere crosses both cells and each reports its first hit once.
    let mut out = [ShapeHit::NONE; 4];
    let ball = Shape::Sphere { radius: 0.5 };
    let start = Pose::at(Vec3::new(8.0, ground(8.0, 2.0) + 0.2, 2.0));
    let [field, mesh] = [&fields, &meshes].map(|world| {
        let mut out = out;
        let found = world.cast_shape_all(&ball, start, Vec3::X, 30.0, &ALL, &mut out);
        (found, out)
    });
    assert_eq!(field.0, mesh.0);
    assert_eq!(field.0.found, 2, "both cells, once each: {:?}", field.1);
    for k in 0..2 {
        same_hit(Some(field.1[k]), Some(mesh.1[k]), "cast_shape_all");
    }
    assert_eq!(fields.cast_shape_all(&ball, start, Vec3::X, 30.0, &ALL, &mut out).found, 2);
}

/// Where a field's answer turns on a tie, against its mesh: rays landing exactly on a square's diagonal and on a
/// sample, a ray running in a diagonal's own plane, rays landing exactly on the seam between the cells, and shapes
/// swept along the seam. Both cells hold the seam's samples, from the same ground, so there the ground is either
/// cell's at one distance; which of two equal hits a query keeps isn't the ground's to say, so on the seam this
/// holds the distance, the normal and the point, and the cell to be one of the two.
#[test]
fn rays_on_a_diagonal_and_on_the_seam_and_sweeps_along_it_meet_the_mesh() {
    const SEAM: f32 = 16.0;
    let (fields, meshes) = (world(false), world(true));
    let either = |target: HitTarget| matches!(target, HitTarget::Static(ColliderId(1 | 2)));

    // Straight down: within a square on its diagonal (each cell), on a sample, then on the seam, on it at a
    // sample, and on it by the cells' edge.
    let down = [(-8.75, -12.75), (20.5, 7.5), (-8.0, -8.0), (SEAM, 3.3), (SEAM, 0.0), (SEAM, -15.5)];
    // In a diagonal's own plane: x − z = 0 is every square's diagonal it crosses, through their samples.
    let slanted = [(Vec3::new(-12.0, ground(-12.0, -12.0) + 3.0, -12.0), Vec3::new(1.0, -0.5, 1.0))];
    let rays =
        down.into_iter().map(|(x, z)| (Vec3::new(x, ground(x, z) + 5.0, z), Vec3::NEG_Y)).chain(slanted);
    for (from, along) in rays {
        let [field, mesh] = [&fields, &meshes].map(|world| world.cast_ray(from, along, 40.0, &ALL));
        let (field, mesh) = (field.expect("the field's ground"), mesh.expect("the mesh's ground"));
        if from.x == SEAM {
            assert!(either(field.target) && either(mesh.target), "{field:?} against {mesh:?}");
        } else {
            assert_eq!(field.target, mesh.target, "from {from}");
        }
        assert!((field.distance - mesh.distance).abs() <= SAME, "{field:?} against {mesh:?}");
        same(field.normal, mesh.normal, "a ray's normal");
        assert!((field.point - mesh.point).abs().max_element() <= POINT, "{field:?} against {mesh:?}");
        let [field, mesh] = [&fields, &meshes].map(|world| world.floor_below(from, 64.0));
        let (field, mesh) = (field.expect("a floor"), mesh.expect("a floor"));
        assert!((field - mesh).abs() <= SAME, "the floor below {from}: {field} against {mesh}");
    }

    // Along the seam's line, low over the ground as it rises along +Z, and sinking towards it.
    let shapes = [
        Shape::Sphere { radius: 0.4 },
        common::CAPSULE,
        Shape::Box { half_extents: Vec3::new(0.4, 0.3, 0.5) },
    ];
    let mut hits = 0;
    for shape in shapes {
        for (over, along) in
            [(1.0, Vec3::Z), (2.5, Vec3::new(0.0, -0.15, 1.0)), (2.5, Vec3::new(0.0, -0.4, -1.0))]
        {
            let z = if along.z > 0.0 { -14.0 } else { 14.0 };
            let pose = Pose::at(Vec3::new(SEAM, ground(SEAM, z) + over, z));
            let [field, mesh] =
                [&fields, &meshes].map(|world| world.cast_shape(&shape, pose, along.normalize(), 30.0, &ALL));
            let what = format!("{shape:?} along the seam from {} along {along}", pose.position);
            let (field, mesh) = match (field, mesh) {
                (Some(field), Some(mesh)) => (field, mesh),
                (None, None) => continue,
                _ => panic!("{what}: the field says {field:?}, the mesh {mesh:?}"),
            };
            hits += 1;
            assert!(either(field.target) && either(mesh.target), "{what}: {field:?} against {mesh:?}");
            assert_eq!(field.started_overlapping, mesh.started_overlapping, "{what}");
            assert!((field.distance - mesh.distance).abs() <= SAME, "{what}: {field:?} against {mesh:?}");
            assert!(field.normal.dot(mesh.normal) > 0.999, "{what}: {field:?} against {mesh:?}");
            assert!(
                (field.point - mesh.point).abs().max_element() <= POINT,
                "{what}: {field:?} against {mesh:?}"
            );
        }
    }
    assert!(hits >= 6, "most sweeps along the seam meet the ground: {hits}");
}

#[test]
fn overlaps_and_penetrations_read_a_field_as_its_mesh() {
    let (fields, meshes) = (world(false), world(true));
    let mut deep = 0;
    for (k, (at, _)) in places(800).enumerate() {
        let shape = if k % 2 == 0 { Shape::Sphere { radius: 0.5 } } else { common::CAPSULE };
        let pose = Pose::at(at - Vec3::Y * 0.6);
        let [field, mesh] = [&fields, &meshes].map(|world| {
            let mut out = [HitTarget::Static(ColliderId(0)); 4];
            let found = world.overlap(&shape, pose, &ALL, &mut out);
            (found, out)
        });
        assert_eq!(field, mesh, "{shape:?} at {pose:?}");
        let box_shape = Shape::Box { half_extents: Vec3::splat(0.4) };
        let [field, mesh] =
            [&fields, &meshes].map(|world| world.overlap(&box_shape, pose, &ALL, &mut []).found);
        assert_eq!(field, mesh, "a box at {pose:?}");
        let [field, mesh] = [&fields, &meshes].map(|world| world.penetration(&shape, pose, &ALL));
        match (field, mesh) {
            (None, None) => {}
            (Some(field), Some(mesh)) => {
                deep += 1;
                assert_eq!(field.target, mesh.target);
                assert!((field.depth - mesh.depth).abs() <= SAME, "{field:?} against {mesh:?}");
                same(field.normal, mesh.normal, "a way out");
                same(field.point, mesh.point, "a way out's point");
            }
            _ => panic!("{shape:?} at {pose:?}: the field says {field:?}, the mesh {mesh:?}"),
        }
    }
    assert!(deep > 200, "plenty of them start in the ground: {deep}");
}

fn walker(id: u32, at: Vec3) -> BodyDesc {
    BodyDesc {
        id: BodyId(id),
        shape: common::CAPSULE,
        pose: Pose::at(at),
        groups: CollisionGroups::new(Group::Character.mask(), Group::World.mask()),
    }
}

#[test]
fn a_capsule_moves_over_a_field_as_over_its_mesh() {
    let (mut fields, mut meshes) = (world(false), world(true));
    let starts = [Vec3::new(2.0, 0.0, 2.0), Vec3::new(20.0, 0.0, -6.0), Vec3::new(-12.0, 0.0, -12.0)];
    for (k, start) in starts.into_iter().enumerate() {
        let at = start + Vec3::Y * (ground(start.x, start.z) + 1.2);
        for world in [&mut fields, &mut meshes] {
            world.add_body(walker(k as u32 + 1, at)).expect("it fits");
        }
    }
    let mut rng = common::Rng(0xa11_0e5);
    let mut largest = 0.0f32;
    for tick in 0..600 {
        // A heading held for a second at a time, at a run, with gravity's pull.
        if tick % 60 == 0 {
            rng.next();
        }
        let heading = (rng.0 % 8) as f32;
        let run = Vec3::new(heading - 3.5, 0.0, (heading * 5.0) % 7.0 - 3.0).normalize_or_zero() * 0.1;
        for k in 1..=3 {
            let motion = run * k as f32 + Vec3::NEG_Y * 0.1;
            let [field, mesh] = [&mut fields, &mut meshes].map(|world| {
                world.move_and_collide(BodyId(k), motion, &MoveOptions::default()).expect("it moves")
            });
            largest = largest.max((field.position - mesh.position).abs().max_element());
            // The mesh's corners are Jolt's, stored in steps of a two-millionth of each part's width, so its ground is a few
            // micrometres off the field's, and a slide along an edge ends a few tens of them away.
            let what = format!("body {k} at tick {tick}");
            same_within(TOUCHING, field.position, mesh.position, &what);
            let targets = |moved: &MoveOutcome| moved.hits().iter().map(|hit| hit.target).collect::<Vec<_>>();
            assert_eq!(targets(&field), targets(&mesh), "body {k} at tick {tick}");
            // Each move starts where the field's body is, so what's compared is one move and not where hundreds led.
            meshes.set_body_pose(BodyId(k), Pose::at(field.position)).expect("a valid pose");
        }
    }
    eprintln!("a field's walks stand at most {largest:e} m from its mesh's");
}

/// The same walks with nothing put back, for ten seconds: a difference that leans one way adds up, a micrometre a tick to
/// over half a millimetre, and would move most of the walkers. Where two slopes meet, a hair decides whether a move stops
/// short, so now and then two walks part by centimetres. That's bounded by a move's length: one that falls through the
/// ground, or is held by a wall that isn't there, is further off than that in a few ticks.
#[test]
fn a_walk_over_a_field_stays_with_its_meshs() {
    const WALKERS: u32 = 8;
    /// Along the ground and down, 0.1 m each.
    const MOVE: f32 = 0.142;
    let (mut from_mesh, mut from_nudged) = (Vec::new(), Vec::new());
    for walk in 1..=12u32 {
        // The last is the field again, its walkers set down 0.01 mm to one side: what a walk makes of a hair by itself.
        let mut worlds = [world(false), world(true), world(false)];
        let mut rng = common::Rng(walk.wrapping_mul(0x9e37_79b9));
        for id in 1..=WALKERS {
            let (x, z) = (rng.range(-12.0, 28.0), rng.range(-12.0, 12.0));
            let at = Vec3::new(x, ground(x, z) + 1.2, z);
            for (world, aside) in worlds.iter_mut().zip([0.0, 0.0, 1e-5]) {
                world.add_body(walker(id, at + Vec3::X * aside)).expect("it fits");
            }
        }
        let mut apart = [[0.0f32; 2]; WALKERS as usize];
        let mut turn = 0;
        for tick in 0..600 {
            if tick % 60 == 0 {
                turn = rng.next() >> 8;
            }
            for (id, apart) in (1..).zip(&mut apart) {
                let heading = ((turn + id) % 8) as f32;
                let run =
                    Vec3::new(heading - 3.5, 0.0, (heading * 5.0) % 7.0 - 3.0).normalize_or_zero() * 0.1;
                let motion = run + Vec3::NEG_Y * 0.1;
                let [field, mesh, nudged] = worlds.each_mut().map(|world| {
                    let moved = world.move_and_collide(BodyId(id), motion, &MoveOptions::default());
                    moved.expect("it moves").position
                });
                *apart = [apart[0].max(field.distance(mesh)), apart[1].max(field.distance(nudged))];
            }
        }
        from_mesh.extend(apart.map(|far| far[0]));
        from_nudged.extend(apart.map(|far| far[1]));
    }
    for far in [&mut from_mesh, &mut from_nudged] {
        far.sort_by(f32::total_cmp);
    }
    for (what, far) in [("mesh", &from_mesh), ("nudged self", &from_nudged)] {
        let [half, most, all] = [far.len() / 2, far.len() * 9 / 10, far.len() - 1].map(|k| far[k]);
        eprintln!("from a field's {what}: half its walkers within {half:e} m, 9 in 10 {most:e}, all {all:e}");
        assert!(half <= TOUCHING, "{what}: half the walkers are up to {half} m away");
        assert!(most <= 2e-3, "{what}: 9 in 10 of the walkers are up to {most} m away");
        assert!(all <= MOVE, "{what}: a walker is {all} m away");
    }
}

#[test]
fn a_capsule_falls_through_a_hole_and_stands_beside_it() {
    let mut world = world(false);
    let hole = hole_centre();
    let ground_there = ground(hole.x, hole.z);
    // Over the hole, it falls 20 m clean through; two metres to the side of the hole's edge, it lands, stopped at
    // the ground by its first sweep (the rest would slide it downhill).
    let side = hole.x - 3.5;
    world.add_body(walker(1, Vec3::new(hole.x, ground_there + 2.0, hole.z))).expect("fits");
    world.add_body(walker(2, Vec3::new(side, ground(side, hole.z) + 2.0, hole.z))).expect("fits");
    let fall = Vec3::NEG_Y * 20.0;
    let through = world.move_and_collide(BodyId(1), fall, &MoveOptions::default()).expect("it moves");
    assert_eq!(through.remaining, Vec3::ZERO, "nothing stops it: {through:?}");
    assert!(through.hits().is_empty(), "{through:?}");
    let first = MoveOptions { max_sweeps: 1, ..MoveOptions::default() };
    let beside = world.move_and_collide(BodyId(2), fall, &first).expect("it moves");
    assert!(!beside.hits().is_empty(), "the ground stops it: {beside:?}");
    // Its lowest point rests a skin over the ground, a little more where the ground slopes under its round foot.
    let feet = beside.position.y - 0.55 - 0.35;
    assert!((feet - ground(side, hole.z)).abs() < 0.05, "it stands on the ground: {feet}");

    // A ray, a cast and an overlap there meet no scenery (the first capsule is under it now), and there's no floor
    // below it.
    let scenery = QueryFilter::new(Group::World.mask());
    let above = Vec3::new(hole.x, ground_there + 3.0, hole.z);
    assert!(world.cast_ray(above, Vec3::NEG_Y, 40.0, &scenery).is_none());
    assert_eq!(world.floor_below(above, 64.0), None);
    let ball = Shape::Sphere { radius: 0.4 };
    assert!(world.cast_shape(&ball, Pose::at(above), Vec3::NEG_Y, 40.0, &scenery).is_none());
    let at_ground = Pose::at(Vec3::new(hole.x, ground_there, hole.z));
    assert_eq!(world.overlap(&ball, at_ground, &scenery, &mut []).found, 0);
    // Past its edge, the ground is back.
    let edge = Vec3::new(hole.x + 2.0, ground(hole.x + 2.0, hole.z) + 3.0, hole.z);
    assert!(world.floor_below(edge, 64.0).is_some());
}

#[test]
fn a_field_cell_off_its_world_origin_and_a_bad_one_are_told_apart() {
    // A field takes a pose like any collider: the second cell stands where its pose puts it.
    let world = world(false);
    let sample = world.floor_below(Vec3::new(16.0 + 3.0, 30.0, -16.0 + 5.0), 64.0).expect("the ground");
    let height = cells()[1].1.height(3, 5);
    assert!((sample - height).abs() <= SAME, "{sample} against {height}");
    // A field the world can't use is refused by its collider, by what's wrong with it.
    let mut bad = cells()[0].1.clone();
    bad.heights = bad.heights[..bad.heights.len() - 1].into();
    let refused = PhysicsWorld::new(
        vec![StaticCollider {
            id: ColliderId(7),
            shape: StaticShape::HeightField(bad),
            pose: Pose::IDENTITY,
            memberships: Group::World.mask(),
        }],
        0,
    );
    match refused {
        Err(WorldError::InvalidCollider { id, problem }) => {
            assert_eq!(id, ColliderId(7));
            assert!(problem.contains("heights"), "{problem}");
        }
        other => panic!("not refused as it should be: {:?}", other.map(|_| ())),
    }
}

/// A cell's field taken anew as the game runs (M6 W14b): a ray down meets the new height at once, the other cell
/// is as it was, the statics' digest is one no world built from colliders has, and an ID that isn't a height field
/// or a field that isn't valid is refused with the world unchanged.
#[test]
fn a_height_field_replaced_in_place_is_met_at_its_new_height() {
    let mut world = world(false);
    let fresh = world.statics_digest();
    let (id, mut field, _) = cells().swap_remove(1);
    let at = Vec3::new(16.0 + 7.0, 30.0, -16.0 + 9.0);
    let other = Vec3::new(-16.0 + 2.0, 30.0, -16.0 + 2.0);
    let (before, beside) = (world.floor_below(at, 64.0).expect("ground"), world.floor_below(other, 64.0));
    let mut heights = field.heights.to_vec();
    heights.iter_mut().for_each(|height| *height = height.saturating_add(20_000));
    field.heights = heights.into();
    world.replace_height_field(id, field.clone()).expect("a valid field");
    let after = world.floor_below(at, 64.0).expect("ground");
    assert!(after > before + 1.0, "the new ground: {after} against {before}");
    assert!((after - field.height(7, 9)).abs() <= SAME, "{after} against {}", field.height(7, 9));
    assert_eq!(world.floor_below(other, 64.0), beside, "the other cell stays");
    let hit = world.cast_ray(at, Vec3::NEG_Y, 64.0, &ALL).expect("meets it");
    assert_eq!(hit.target, HitTarget::Static(id));
    let edited = world.statics_digest();
    assert_ne!(edited, fresh);
    let built = |id: ColliderId, field: HeightField, pose: Pose| StaticCollider {
        id,
        shape: StaticShape::HeightField(field),
        pose,
        memberships: Group::World.mask(),
    };
    let [first, second] = [0, 1].map(|at| cells()[at].clone());
    let rebuilt =
        PhysicsWorld::new(vec![built(first.0, first.1, first.2), built(id, field.clone(), second.2)], 8)
            .expect("builds");
    assert_ne!(edited, rebuilt.statics_digest(), "an edited world digests as no built one");
    assert_eq!(rebuilt.floor_below(at, 64.0), Some(after), "and is met as the built one is");

    let mut bad = field.clone();
    bad.heights = bad.heights[1..].into();
    assert!(matches!(world.replace_height_field(id, bad), Err(WorldError::InvalidCollider { .. })));
    assert!(matches!(
        world.replace_height_field(ColliderId(9), field.clone()),
        Err(WorldError::InvalidCollider { .. })
    ));
    // A batch is all or none: one field named twice refuses the whole, the first taking nothing either.
    let twice = vec![(id, field.clone()), (id, field)];
    assert!(matches!(world.replace_height_fields(twice), Err(WorldError::InvalidCollider { .. })));
    assert_eq!(world.statics_digest(), edited, "a refusal changes nothing");
    world.replace_height_fields(Vec::new()).expect("nothing to take");
    assert_eq!(world.statics_digest(), edited, "nor does an empty batch");
    assert_eq!(world.floor_below(at, 64.0), Some(after));
}

/// A statics-only world copied, then the copy taking a field (M6 W14d: a scene's ground, which stands on a copy of its
/// fight's scenery and takes a terrain push of its own): the copy digests and is met as the world taking the same field
/// in place is, holds no body, and the world it was copied from stays as it was.
#[test]
fn a_world_copied_then_edited_is_the_world_edited_in_place() {
    let source = world(false);
    let fresh = source.statics_digest();
    let mut held = source.statics_copy();
    assert_eq!(held.statics_digest(), fresh, "a copy digests as its world");
    assert_eq!((held.body_count(), held.body_capacity()), (0, 0), "a copy holds no body");
    let (id, mut field, _) = cells().swap_remove(1);
    let mut heights = field.heights.to_vec();
    heights.iter_mut().for_each(|height| *height = height.saturating_add(20_000));
    field.heights = heights.into();
    let mut in_place = world(false);
    in_place.replace_height_field(id, field.clone()).expect("a valid field");
    held.replace_height_field(id, field).expect("a valid field");
    assert_eq!(held.statics_digest(), in_place.statics_digest(), "the same edit, the same digest");
    assert_eq!(source.statics_digest(), fresh, "the world copied from is as it was");
    let mut moved = 0;
    for (from, _) in places(32) {
        let from = from + Vec3::new(0.0, 30.0, 0.0);
        assert_eq!(held.floor_below(from, 64.0), in_place.floor_below(from, 64.0), "under {from}");
        moved += usize::from(held.floor_below(from, 64.0) != source.floor_below(from, 64.0));
    }
    assert!(moved > 0, "some places stand on the edited cell");
    assert_eq!(held.floor_below(hole_centre() + Vec3::Y * 30.0, 64.0), None, "the hole kept");
}
