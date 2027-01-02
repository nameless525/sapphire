//! Rigid bodies of several parts: one body to the solver, about the middle of its own mass, and each part a body to
//! whoever asks.

mod common;

use std::f32::consts::FRAC_PI_2;

use common::{DT, Rng};
use glam::{DVec3, Quat, Vec3};
use sapphire_math::det::{
    quat_from_rotation_x, quat_from_rotation_y, quat_from_rotation_z, quat_normalize, quat_rotate,
};
use sapphire_math::float_state::FloatState;
use sapphire_physics::rigid::{MAX_RIGID_BODIES, MAX_RIGID_PARTS, MAX_RIGID_SIZE};
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HitTarget, MoveOptions, PhysicsWorld,
    Pose, QueryFilter, RigidBody, RigidDesc, RigidId, RigidLimits, RigidPart, RigidParts, Shape, ShapeHit,
    StaticCollider, StaticShape, WorldError,
};

const LIMITS: RigidLimits =
    RigidLimits { bodies: 32, parts: 192, pairs: 2048, contacts: 1024, characters: 4 };
const PLAYER: BodyId = BodyId(1);
const PROPS: QueryFilter = QueryFilter::new(Group::Prop.mask());

fn cuboid(x: f32, y: f32, z: f32) -> Shape {
    Shape::Box { half_extents: Vec3::new(x, y, z) }
}

fn part(shape: Shape, x: f32, y: f32, z: f32) -> RigidPart {
    RigidPart::new(shape, Pose::at(Vec3::new(x, y, z)))
}

fn of(parts: &[RigidPart]) -> RigidParts {
    RigidParts::new(parts).unwrap()
}

/// One that stops characters.
fn prop(parts: RigidParts, position: Vec3, mass: f32) -> RigidDesc {
    let stops = Group::World | Group::Prop | Group::Character;
    RigidDesc {
        parts,
        pose: Pose::at(position),
        groups: CollisionGroups::new(Group::Prop.mask(), stops),
        mass,
        friction: 0.5,
        restitution: 0.0,
        damping: 0.05,
        spin_damping: 0.05,
    }
}

/// Its top 10 cm thick and at `height`, on four legs that go into it, its own place on the floor between them.
fn table(height: f32) -> RigidParts {
    let leg = (height - 0.05) / 2.0;
    let legs = [(-0.7, -0.45), (0.7, -0.45), (-0.7, 0.45), (0.7, 0.45)];
    let legs = legs.map(|(x, z)| part(cuboid(0.05, leg, 0.05), x, leg, z));
    of(&[&[part(cuboid(0.8, 0.05, 0.5), 0.0, height - 0.05, 0.0)], &legs[..]].concat())
}

/// A seat 45 cm high on two sides of board, 1.6 m long.
fn bench() -> RigidParts {
    let side = cuboid(0.05, 0.2, 0.2);
    of(&[part(cuboid(0.8, 0.05, 0.2), 0.0, 0.4, 0.0), part(side, -0.6, 0.2, 0.0), part(side, 0.6, 0.2, 0.0)])
}

/// A seat 45 cm high on four legs, and a back up to 95 cm at -X.
fn chair() -> RigidParts {
    let legs = [(-0.2, -0.2), (0.2, -0.2), (-0.2, 0.2), (0.2, 0.2)];
    let legs = legs.map(|(x, z)| part(cuboid(0.025, 0.2, 0.025), x, 0.2, z));
    let seat = part(cuboid(0.225, 0.025, 0.225), 0.0, 0.425, 0.0);
    of(&[&[seat, part(cuboid(0.025, 0.25, 0.225), -0.2, 0.7, 0.0)], &legs[..]].concat())
}

/// A handle along X, and at its end a head with four fifths of the mass.
fn hammer() -> RigidParts {
    let share = |share, part| RigidPart { share, ..part };
    of(&[
        share(1.0, part(cuboid(0.5, 0.05, 0.05), 0.0, 0.0, 0.0)),
        share(4.0, part(cuboid(0.1, 0.2, 0.1), 0.5, 0.0, 0.0)),
    ])
}

/// A slab whose top is at 0.
fn slab() -> StaticCollider {
    let shape = StaticShape::Convex(cuboid(40.0, 0.5, 40.0));
    let pose = Pose::at(Vec3::NEG_Y * 0.5);
    StaticCollider { id: ColliderId(0), shape, pose, memberships: Group::World.mask() }
}

/// A sheet a triangle thick at 0, in squares 1 m wide.
fn sheet() -> StaticCollider {
    sheet_of(1.0)
}

/// 40 of them to a side.
fn sheet_of(square: f32) -> StaticCollider {
    let vertices =
        (0..41 * 41).map(|v| Vec3::new((v % 41) as f32 - 20.0, 0.0, (v / 41) as f32 - 20.0) * square);
    let indices = (0..40 * 40_u32).flat_map(|square| {
        let a = square / 40 * 41 + square % 40;
        [[a, a + 41, a + 42], [a, a + 42, a + 1]]
    });
    let shape = StaticShape::Mesh { vertices: vertices.collect(), indices: indices.collect() };
    StaticCollider { shape, pose: Pose::IDENTITY, ..slab() }
}

fn on(ground: StaticCollider) -> PhysicsWorld {
    PhysicsWorld::new(vec![ground], 8).unwrap().with_rigid_bodies(&LIMITS).unwrap()
}

fn bytes(world: &PhysicsWorld) -> Vec<u8> {
    let mut bytes = Vec::new();
    world.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
    bytes
}

fn body(world: &PhysicsWorld, id: u32) -> &RigidBody {
    world.rigid_body(RigidId(id)).unwrap()
}

fn at(world: &PhysicsWorld, id: u32) -> Vec3 {
    body(world, id).state.position.as_vec3()
}

fn run(world: &mut PhysicsWorld, steps: u32) {
    for _ in 0..steps {
        world.step(DT).unwrap();
    }
}

fn awake(world: &PhysicsWorld) -> usize {
    world.rigid_bodies().iter().filter(|body| body.state.awake).count()
}

fn upright(world: &PhysicsWorld, id: u32) -> f32 {
    (body(world, id).state.rotation * Vec3::Y).y
}

fn assert_near(value: f32, wanted: f32, by: f32) {
    assert!((value - wanted).abs() <= by, "{value} isn't within {by} of {wanted}");
}

/// How low a box of it reaches.
fn lowest(body: &RigidBody, part: &RigidPart) -> f32 {
    let Shape::Box { half_extents } = part.shape else { panic!("{part:?} is no box") };
    let at = part.place(body.state.position, body.state.rotation);
    at.position.y - (at.rotation.inverse() * Vec3::Y).abs().dot(half_extents)
}

/// A capsule 1.8 m tall that stands with its feet at `feet`.
fn add_player(world: &mut PhysicsWorld, feet: Vec3) {
    let pose = Pose::at(feet + Vec3::Y * 0.91);
    let meets = Group::World | Group::Character | Group::Prop;
    let groups = CollisionGroups::new(Group::Character.mask(), meets);
    world.add_body(BodyDesc { id: PLAYER, shape: common::CAPSULE, pose, groups }).unwrap();
}

/// How far the player gets along X in `steps` at 3 m/s, among bodies that a step moves too.
fn walk(world: &mut PhysicsWorld, steps: u32) -> f32 {
    let from = world.body_pose(PLAYER).unwrap().position.x;
    for _ in 0..steps {
        world.step(DT).unwrap();
        world.move_and_collide(PLAYER, Vec3::X * 3.0 * DT, &MoveOptions::default()).unwrap();
        world.set_character(PLAYER, Vec3::ZERO).unwrap();
    }
    world.body_pose(PLAYER).unwrap().position.x - from
}

/// A body of one part says nothing of parts, and neither does the room for others.
#[test]
fn one_part_is_the_same_however_it_is_given() {
    let shapes = [
        cuboid(0.5, 0.4, 0.3),
        Shape::Sphere { radius: 0.4 },
        Shape::Capsule { half_height: 0.3, radius: 0.25 },
    ];
    let play = |parts: &dyn Fn(Shape) -> RigidParts, limits: RigidLimits| {
        let world = PhysicsWorld::new(vec![sheet()], 8).unwrap();
        let mut world = world.with_rigid_bodies(&limits).unwrap();
        for id in 0..12_u32 {
            let place = Vec3::new(0.3 * (id % 2) as f32, 1.0 + id as f32, 0.2 * (id % 3) as f32);
            let desc = prop(parts(shapes[id as usize % 3]), place, 30.0);
            world.add_rigid(RigidId(id), &desc).unwrap();
        }
        world.push_rigid(RigidId(3), Vec3::new(90.0, 10.0, 30.0), Vec3::new(0.3, 4.2, 0.0)).unwrap();
        run(&mut world, 600);
        bytes(&world)
    };
    let expected = play(&RigidParts::one, RigidLimits { parts: 0, ..LIMITS });
    let listed = |shape| of(&[RigidPart { share: 3.0, ..part(shape, 0.0, 0.0, 0.0) }]);
    assert!(play(&listed, RigidLimits { parts: 0, ..LIMITS }) == expected);
    assert!(play(&RigidParts::one, LIMITS) == expected);
}

/// Hit off its middle, in the air, it turns about that while the middle itself falls straight, and its own place goes round.
#[test]
fn a_hammer_turns_about_the_middle_of_its_mass() {
    let mut world = on(slab());
    let pose = Pose::new(Vec3::new(1.0, 20.0, 2.0), quat_from_rotation_y(0.0));
    let desc = RigidDesc { pose, damping: 0.0, spin_damping: 0.0, ..prop(hammer(), Vec3::ZERO, 5.0) };
    world.add_rigid(RigidId(0), &desc).unwrap();
    assert!(body(&world, 0).middle().distance(DVec3::new(1.4, 20.0, 2.0)) < 1.0e-6);

    // 0.4 m from the middle, across it. About Z, 1 kg of handle 0.4 m off and 4 kg of head 0.1 m off.
    let handle = (1.0 * 1.0 + 0.1 * 0.1) / 12.0 + 0.4 * 0.4;
    let head = 4.0 * ((0.2 * 0.2 + 0.4 * 0.4) / 12.0 + 0.1 * 0.1);
    world.push_rigid(RigidId(0), Vec3::Y * 2.0, Vec3::new(1.0, 20.0, 2.0)).unwrap();
    let hit = body(&world, 0).state;
    assert_near(hit.velocity.y, 2.0 / 5.0, 1.0e-4);
    assert_near(hit.spin.z, -0.4 * 2.0 / (handle + head), 1.0e-3);

    let mut turned = 0.0;
    let mut speed = hit.velocity.y;
    let mut height = 20.0;
    for _ in 0..90 {
        let before = *body(&world, 0);
        world.step(DT).unwrap();
        let now = body(&world, 0);
        speed -= 9.81 * DT;
        height += speed * DT;
        turned += now.state.spin.z * DT;
        let middle = now.middle().as_vec3();
        assert!(middle.distance(Vec3::new(1.4, height, 2.0)) < 0.005, "{middle}, {height}");
        assert_near(now.state.position.distance(now.middle()) as f32, 0.4, 1.0e-4);
        // What a point of it does is what its velocity there says, near enough for how far it turns in a step.
        let moved = (now.state.position - before.state.position).as_vec3() / DT;
        let off = |body: &RigidBody| (body.state.position - body.middle()).as_vec3();
        let said = now.velocity_at(middle + 0.5 * (off(&before) + off(now)));
        assert!(moved.distance(said) < 0.002, "{moved}, {said}");
    }
    let along = |turn: Quat| quat_rotate(turn, Vec3::X);
    let off = along(quat_from_rotation_z(turned)).distance(along(body(&world, 0).state.rotation));
    assert!(turned < -3.0 && off < 0.02, "{turned}: {off}");
}

/// It lies on the edge of its head and the end of its handle, and sleeps.
#[test]
fn a_hammer_lies_on_its_head_and_its_handle() {
    for ground in [slab(), sheet()] {
        let mut world = on(ground);
        // From twice as high it lies over 2.5 cm in the sheet or not, by a millionth of a metre.
        world.add_rigid(RigidId(0), &prop(hammer(), Vec3::new(0.0, 0.5, 0.0), 5.0)).unwrap();
        run(&mut world, 600);
        let lies = body(&world, 0);
        assert!(!lies.state.awake, "{lies:?}");
        let [handle, head] = [0, 1].map(|part| lowest(lies, &lies.desc.parts[part]));
        assert!(handle.abs() < 0.025 && head.abs() < 0.025, "{handle}, {head}");
        // The head holds the handle's near end up.
        let along = lies.state.rotation * Vec3::X;
        assert!(along.y > 0.1, "{along}");
    }
}

/// What a hit says is the prop and the part, and where each of them is.
#[test]
fn a_table_is_met_by_its_parts() {
    let mut world = on(slab());
    let turn = quat_from_rotation_y(0.5);
    let desc =
        RigidDesc { pose: Pose::new(Vec3::new(3.0, 0.0, 1.0), turn), ..prop(table(0.8), Vec3::ZERO, 30.0) };
    world.add_rigid(RigidId(4), &desc).unwrap();
    run(&mut world, 60);
    let place = |local: Vec3| Vec3::new(3.0, 0.0, 1.0) + turn * local;
    let met = |hit: BodyId| RigidId::part_of(hit).unwrap();

    let down = world.cast_ray(place(Vec3::Y * 2.0), Vec3::NEG_Y, 5.0, &PROPS).unwrap();
    let HitTarget::Body(on) = down.target else { panic!("{down:?}") };
    assert_eq!((met(on), RigidId::from_body(on)), ((RigidId(4), 0), Some(RigidId(4))));
    assert_near(down.distance, 1.2, 0.02);
    for (part, x, z) in [(1, -0.7, -0.45), (2, 0.7, -0.45), (3, -0.7, 0.45), (4, 0.7, 0.45)] {
        let from = place(Vec3::new(x, 0.3, 3.0 * z));
        let hit = world.cast_ray(from, turn * (Vec3::NEG_Z * z), 2.0, &PROPS).unwrap();
        assert_eq!(hit.target, HitTarget::Body(RigidId(4).part(part)), "{hit:?}");
        assert_near(hit.distance, 0.85, 0.02);
        let alone = world.cast_ray_on_body(
            RigidId(4).part(part),
            from,
            turn * (Vec3::NEG_Z * z),
            2.0,
            &mut Default::default(),
        );
        assert_eq!(alone, Some(hit));
        let seen = world.body_pose(RigidId(4).part(part)).unwrap();
        assert!(seen.position.distance(place(Vec3::new(x, 0.375, z))) < 0.02, "{seen:?}");
    }
    // Between the legs there's nothing.
    assert_eq!(world.cast_ray(place(Vec3::new(0.0, 0.3, 2.0)), turn * Vec3::NEG_Z, 4.0, &PROPS), None);
    assert_eq!(world.body_pose(RigidId(4).part(5)), None);

    // Asked to leave it out, a query leaves out all of it, and one part's ID leaves out that part.
    let wide = cuboid(2.0, 2.0, 2.0);
    let count = |filter: &QueryFilter| {
        let mut out = [HitTarget::Body(PLAYER); 8];
        let found = world.overlap(&wide, Pose::at(place(Vec3::ZERO)), filter, &mut out);
        out[..found.written].to_vec()
    };
    let parts = |parts: &[usize]| {
        parts.iter().map(|&part| HitTarget::Body(RigidId(4).part(part))).collect::<Vec<_>>()
    };
    assert_eq!(count(&PROPS), parts(&[0, 1, 2, 3, 4]));
    assert_eq!(count(&PROPS.excluding(RigidId(4).part(2))), parts(&[0, 1, 3, 4]));
    assert_eq!(count(&PROPS.excluding(RigidId(4).body())), []);
}

/// Of two parts that are met at once it's the earlier, whichever that is.
#[test]
fn a_tie_goes_to_the_earlier_part() {
    let [left, right] = [-0.5, 0.5].map(|x| part(cuboid(0.5, 0.25, 0.5), x, 0.25, 0.0));
    for (first, second) in [(left, right), (right, left)] {
        let mut world = on(slab());
        world.add_rigid(RigidId(2), &prop(of(&[first, second]), Vec3::ZERO, 50.0)).unwrap();
        let first = HitTarget::Body(RigidId(2).part(0));
        let ball = Shape::Sphere { radius: 0.3 };
        let over = Vec3::Y * 2.0;
        assert_eq!(world.cast_ray(over, Vec3::NEG_Y, 5.0, &PROPS).unwrap().target, first);
        assert_eq!(world.cast_shape(&ball, Pose::at(over), Vec3::NEG_Y, 5.0, &PROPS).unwrap().target, first);
        let sunk = Pose::at(Vec3::Y * 0.7);
        assert_eq!(world.penetration(&ball, sunk, &PROPS).unwrap().target, first);
        let second = HitTarget::Body(RigidId(2).part(1));
        let none = ShapeHit {
            target: HitTarget::Body(PLAYER),
            distance: 0.0,
            fraction: 0.0,
            point: Vec3::ZERO,
            normal: Vec3::ZERO,
            started_overlapping: false,
        };
        let mut all = [none; 4];
        let found = world.cast_shape_all(&ball, Pose::at(over), Vec3::NEG_Y, 5.0, &PROPS, &mut all);
        assert_eq!(all[..found.written].iter().map(|hit| hit.target).collect::<Vec<_>>(), [first, second]);
    }
}

/// Legs hold a top up, and there's room under it.
#[test]
fn a_table_takes_one_on_its_top_and_one_under_it() {
    for ground in [slab(), sheet()] {
        let mut world = on(ground);
        world.add_rigid(RigidId(0), &prop(table(0.8), Vec3::ZERO, 30.0)).unwrap();
        let small = RigidParts::one(cuboid(0.2, 0.2, 0.2));
        world.add_rigid(RigidId(1), &prop(small, Vec3::new(0.3, 1.5, 0.1), 20.0)).unwrap();
        world.add_rigid(RigidId(2), &prop(small, Vec3::new(-0.2, 0.25, 0.0), 20.0)).unwrap();
        run(&mut world, 600);
        assert_eq!(awake(&world), 0);
        assert!(at(&world, 0).length() < 0.03, "{}", at(&world, 0));
        assert!(at(&world, 1).distance(Vec3::new(0.3, 1.0, 0.1)) < 0.05, "{}", at(&world, 1));
        assert!(at(&world, 2).distance(Vec3::new(-0.2, 0.2, 0.0)) < 0.03, "{}", at(&world, 2));
    }
}

#[test]
fn a_character_walks_under_a_high_table_and_is_stopped_by_a_low_one() {
    for (height, gets) in [(2.1, 6.0), (0.8, 1.84)] {
        let mut world = on(slab());
        world.add_rigid(RigidId(0), &prop(table(height), Vec3::ZERO, 200.0)).unwrap();
        add_player(&mut world, Vec3::new(-3.0, 0.0, 0.0));
        assert_near(walk(&mut world, 120), gets, 0.03);
    }
}

/// Over the joints of a seat made of three, as over one board.
#[test]
fn a_walk_along_a_seat_never_trips() {
    let seat = |parts: &[RigidPart]| {
        let mut world = on(slab());
        world.add_rigid(RigidId(0), &prop(of(parts), Vec3::ZERO, 200.0)).unwrap();
        run(&mut world, 120);
        let top = world.cast_ray(Vec3::Y, Vec3::NEG_Y, 5.0, &PROPS).unwrap().point.y;
        add_player(&mut world, Vec3::new(-1.4, top, 0.0));
        let mut way = Vec::new();
        for step in 0..56 {
            world.step(DT).unwrap();
            // Down as well, as one that walks is held to the ground.
            let down = Vec3::new(3.0, -9.81 * DT, 0.0) * DT;
            world.move_and_collide(PLAYER, down, &MoveOptions::default()).unwrap();
            let now = world.body_pose(PLAYER).unwrap().position;
            assert_near(now.x, -1.4 + 0.05 * (step + 1) as f32, 1.0e-3);
            assert_near(now.y, top + 0.9, 0.02);
            way.push(now.y);
        }
        way
    };
    let three = [-1.0, 0.0, 1.0].map(|x| part(cuboid(0.5, 0.2, 0.4), x, 0.2, 0.0));
    let (joined, whole) = (seat(&three), seat(&[part(cuboid(1.5, 0.2, 0.4), 0.0, 0.2, 0.0), three[1]]));
    for (joined, whole) in joined.iter().zip(whole) {
        assert_near(*joined, whole, 1.0e-3);
    }
}

#[test]
fn stacks_of_benches_and_chairs_come_to_rest() {
    for ground in [slab(), sheet()] {
        let mut world = on(ground);
        for level in 0..4_u8 {
            let level = f32::from(level);
            let pose = Pose::new(Vec3::Y * (0.01 + 0.46 * level), quat_from_rotation_y(0.02 * level));
            let desc = RigidDesc { pose, ..prop(bench(), Vec3::ZERO, 25.0) };
            world.add_rigid(RigidId(level as u32), &desc).unwrap();
        }
        // One on its feet, one on its back and one on its side.
        for (id, turn) in [(4, 0.0), (5, 1.5), (6, -1.5)] {
            let pose = Pose::new(Vec3::new(3.0 * id as f32, 0.5, 0.0), quat_from_rotation_z(turn));
            world.add_rigid(RigidId(id), &RigidDesc { pose, ..prop(chair(), Vec3::ZERO, 6.0) }).unwrap();
        }
        run(&mut world, 600);
        assert_eq!(awake(&world), 0);
        for level in 0..4 {
            assert!(
                at(&world, level).distance(Vec3::Y * 0.45 * level as f32) < 0.06,
                "{}",
                at(&world, level)
            );
            assert!(upright(&world, level) > 0.999);
        }
        assert!(upright(&world, 4) > 0.999);
        for tipped in [5, 6] {
            assert!(upright(&world, tipped) < 0.5, "{}", upright(&world, tipped));
        }
        let lie = bytes(&world);
        run(&mut world, 60);
        assert!(bytes(&world) == lie, "nothing stirs");
    }
}

/// A shove that high up sends a crate as heavy sliding, and the chair over.
#[test]
fn a_chair_pushed_at_its_back_tips_where_a_crate_slides() {
    let pushed = |parts: RigidParts, height: f32| {
        let mut world = on(slab());
        world.add_rigid(RigidId(0), &prop(parts, Vec3::ZERO, 8.0)).unwrap();
        run(&mut world, 30);
        world.push_rigid(RigidId(0), Vec3::NEG_X * 16.0, Vec3::new(0.0, height, 0.0)).unwrap();
        run(&mut world, 600);
        assert_eq!(awake(&world), 0);
        assert!(at(&world, 0).x < -0.1, "{}", at(&world, 0));
        upright(&world, 0)
    };
    assert!(pushed(chair(), 0.9) < 0.3);
    let box_as_wide =
        of(&[part(cuboid(0.225, 0.225, 0.225), 0.0, 0.225, 0.0), part(cuboid(0.2, 0.1, 0.2), 0.0, 0.1, 0.0)]);
    assert!(pushed(box_as_wide, 0.24) > 0.99);
}

/// Pushed at a leg, a table turns the way the leg goes.
#[test]
fn a_push_at_a_leg_turns_the_table() {
    for side in [-1.0, 1.0] {
        let mut world = on(slab());
        world.add_rigid(RigidId(0), &prop(table(0.8), Vec3::ZERO, 20.0)).unwrap();
        world.push_rigid(RigidId(0), Vec3::X * 40.0, Vec3::new(0.7, 0.3, 0.4 * side)).unwrap();
        let spin = body(&world, 0).state.spin.y;
        assert!(spin * side > 0.5, "{spin}");
        run(&mut world, 300);
        let along = body(&world, 0).state.rotation * Vec3::X;
        assert!(-along.z * side > 0.02, "{along}");
        assert!(upright(&world, 0) > 0.999);
    }
}

/// Jolt's own way over the edges of triangles takes a shape for convex, so each part has its own.
#[test]
fn a_bench_slides_over_triangles_as_over_a_slab() {
    let slid = |ground: StaticCollider, turn: f32| {
        let mut world = on(ground);
        let pose = Pose::new(Vec3::new(-8.0, 0.0, 0.3), quat_from_rotation_y(turn));
        let desc = RigidDesc { pose, friction: 0.1, ..prop(bench(), Vec3::ZERO, 20.0) };
        world.add_rigid(RigidId(0), &desc).unwrap();
        run(&mut world, 30);
        let middle = body(&world, 0).middle().as_vec3();
        // Low enough that it doesn't tip.
        world.push_rigid(RigidId(0), Vec3::X * 20.0 * 5.0, middle - Vec3::Y * 0.1).unwrap();
        let mut highest = 0.0_f32;
        for _ in 0..600 {
            world.step(DT).unwrap();
            highest = highest.max(at(&world, 0).y);
        }
        assert!(highest < 0.02 && awake(&world) == 0, "{highest}");
        at(&world, 0).x + 8.0
    };
    for turn in [0.0, 0.2, 0.4] {
        let (slab, sheet) = (slid(slab(), turn), slid(sheet(), turn));
        assert!(slab > 3.0, "{slab}");
        assert_near(sheet, slab, 0.25);
    }
}

/// What slides fast is cast along its way, and the slab it lies on isn't in it.
#[test]
fn nothing_is_stopped_by_the_slab_it_slides_on() {
    for parts in [table(0.8), bench()] {
        for turn in 0..20 {
            let turn = turn as f32 * 0.08;
            let mut world = on(slab());
            let pose = Pose::new(Vec3::new(-8.0, 0.0, 0.0), quat_from_rotation_y(turn));
            let desc = RigidDesc { pose, friction: 0.1, ..prop(parts, Vec3::ZERO, 20.0) };
            world.add_rigid(RigidId(0), &desc).unwrap();
            run(&mut world, 30);
            let middle = body(&world, 0).middle().as_vec3();
            world.push_rigid(RigidId(0), Vec3::X * 20.0 * 5.0, middle - Vec3::Y * 0.1).unwrap();
            run(&mut world, 600);
            let far = body(&world, 0).middle().x as f32 - middle.x;
            assert!(far > 4.8, "turned by {turn}: {far}");
        }
    }
}

/// On two runners as long as it is, its floor `gap` over the ground.
fn sledge(gap: f32) -> RigidParts {
    let runner = cuboid(0.3, gap / 2.0, 0.02);
    of(&[
        part(cuboid(0.3, 0.02, 0.2), 0.0, gap + 0.02, 0.0),
        part(runner, 0.0, gap / 2.0, -0.15),
        part(runner, 0.0, gap / 2.0, 0.15),
    ])
}

/// How low the sledge in `world` is at its lowest.
fn bottom(world: &PhysicsWorld) -> f32 {
    let now = body(world, 0);
    now.desc.parts.iter().map(|part| lowest(now, part)).fold(f32::MAX, f32::min)
}

/// A floor that hangs a little over the ground holds nothing up and brakes nothing. The runners do, and it goes as far as a
/// board does.
#[test]
fn a_part_that_hangs_low_bears_nothing() {
    for ground in [slab(), sheet_of(0.7)] {
        for turn in [0.0, 0.3] {
            let slides = |parts: RigidParts| {
                let mut world = on(ground.clone());
                let pose = Pose::new(Vec3::Y * 0.001, quat_from_rotation_y(turn));
                let desc = RigidDesc { pose, friction: 0.05, ..prop(parts, Vec3::ZERO, 20.0) };
                world.add_rigid(RigidId(0), &desc).unwrap();
                run(&mut world, 60);
                let (mut low, awake) = (bottom(&world), awake(&world));
                let middle = body(&world, 0).middle().as_vec3();
                world.push_rigid(RigidId(0), Vec3::X * 20.0 * 2.0, middle).unwrap();
                for _ in 0..30 {
                    run(&mut world, 1);
                    low = low.min(bottom(&world));
                }
                (body(&world, 0).middle().x as f32 - middle.x, low, awake)
            };
            let layer = cuboid(0.3, 0.015, 0.2);
            let (board, ..) = slides(of(&[part(layer, 0.0, 0.015, 0.0), part(layer, 0.0, 0.045, 0.0)]));
            for gap in [0.002, 0.005, 0.01, 0.015, 0.019] {
                let (far, low, awake) = slides(sledge(gap));
                assert_near(far, board, 0.02);
                assert!(
                    low > -0.003 && awake == 0,
                    "{gap} m over it: lowest at {low}, {awake} awake at rest"
                );
            }
        }
    }
}

/// Let go a little askew it comes to rest, and doesn't rock from one runner to the other for good.
#[test]
fn a_sledge_that_is_let_go_askew_comes_to_rest() {
    let mut rng = Rng(5);
    for turn in 0..30 {
        let mut world = on(slab());
        let (tilt, yaw) = (rng.range(-0.06, 0.06), rng.range(0.0, 6.0));
        let rotation = quat_normalize(quat_from_rotation_z(tilt) * quat_from_rotation_y(yaw));
        let pose = Pose::new(Vec3::Y * rng.range(0.1, 0.5), rotation);
        world.add_rigid(RigidId(0), &RigidDesc { pose, ..prop(sledge(0.01), Vec3::ZERO, 30.0) }).unwrap();
        run(&mut world, 180);
        assert_eq!(awake(&world), 0, "round {turn}");
    }
}

/// A plate with two rails on it bears by the rails, whoever comes first.
#[test]
fn what_lies_on_low_rails_lies_on_them() {
    for high in [0.003, 0.01, 0.019] {
        let rail = cuboid(0.5, high / 2.0, 0.02);
        let top = 0.1 + high;
        let rails = of(&[
            part(cuboid(0.6, 0.05, 0.4), 0.0, 0.05, 0.0),
            part(rail, 0.0, 0.1 + high / 2.0, -0.1),
            part(rail, 0.0, 0.1 + high / 2.0, 0.1),
        ]);
        for (half, mass) in [(Vec3::splat(0.2), 20.0), (Vec3::new(0.1, 0.015, 0.14), 1.0)] {
            for [under, over] in [[0, 1], [1, 0]] {
                let mut world = on(slab());
                world.add_rigid(RigidId(under), &prop(rails, Vec3::ZERO, 200.0)).unwrap();
                let thing = RigidParts::one(Shape::Box { half_extents: half });
                let place = Vec3::Y * (top + half.y + 0.001);
                world.add_rigid(RigidId(over), &prop(thing, place, mass)).unwrap();
                run(&mut world, 120);
                let lies = at(&world, over).y - half.y;
                assert_near(lies, top, 0.002);
            }
        }
    }
}

/// What comes down fast on one leg meets the ground with its others in the same step, and they aren't forgotten for the
/// first.
#[test]
fn a_table_that_lands_askew_goes_no_deeper_for_it() {
    let mut rng = Rng(5);
    let mut deep = 0.0;
    for _ in 0..60 {
        let mut world = on(slab());
        let [x, z] = [(); 2].map(|()| rng.range(-0.06, 0.06));
        let rotation = quat_normalize(quat_from_rotation_z(z) * quat_from_rotation_x(x));
        let pose = Pose::new(Vec3::Y * rng.range(0.1, 0.5), rotation);
        world.add_rigid(RigidId(0), &RigidDesc { pose, ..prop(table(0.8), Vec3::ZERO, 30.0) }).unwrap();
        let middle = body(&world, 0).middle().as_vec3();
        world.push_rigid(RigidId(0), Vec3::NEG_Y * 30.0 * 5.0, middle).unwrap();
        let mut most = 0.0_f32;
        for _ in 0..60 {
            run(&mut world, 1);
            most = most.max(-bottom(&world));
        }
        deep += most / 60.0;
    }
    assert!(deep < 0.025, "{deep} m in the ground, on average");
}

/// The middle of a table's mass is in the air, and held above the ground it would fall through on any leg.
#[test]
fn nothing_falls_through_the_ground_at_60_metres_a_second() {
    let mut world = on(sheet_of(8.0));
    let mut rng = Rng(5);
    for turn in 0..400_usize {
        let parts = [table(0.8), bench(), chair(), hammer()][turn % 4];
        let place = Vec3::new(rng.range(-6.0, 6.0), 2.0 + rng.range(0.0, 2.0), rng.range(-6.0, 6.0));
        let [x, y, z, w] = [(); 4].map(|()| rng.range(-1.0, 1.0));
        let pose = Pose::new(place, quat_normalize(Quat::from_xyzw(x, y, z, w)));
        world.add_rigid(RigidId(0), &RigidDesc { pose, ..prop(parts, Vec3::ZERO, 30.0) }).unwrap();
        let middle = body(&world, 0).middle().as_vec3();
        world.push_rigid(RigidId(0), Vec3::NEG_Y * 60.0 * 30.0, middle).unwrap();
        for step in 0..240 {
            world.step(DT).unwrap();
            let now = body(&world, 0);
            for part in now.desc.parts.iter() {
                let height = part.place(now.state.position, now.state.rotation).position.y;
                assert!(height > 0.0, "round {turn}, step {step}: {part:?} is at {height}");
            }
        }
        let now = body(&world, 0);
        for part in now.desc.parts.iter() {
            assert!(lowest(now, part) > -0.06, "round {turn}: {part:?} is stuck");
        }
        assert!(world.remove_rigid(RigidId(0)));
    }
}

/// Everything a pile of them does, on whatever came before: others of other counts, steps, a fall out of the world.
#[test]
fn what_was_there_before_changes_nothing() {
    let fill = |world: &mut PhysicsWorld| {
        for id in 0..20_u32 {
            let parts = [table(0.8), bench(), chair(), hammer(), RigidParts::one(cuboid(0.3, 0.3, 0.3))]
                [id as usize % 5];
            let place = Vec3::new(0.4 * (id % 3) as f32, 0.5 + 0.7 * id as f32, 0.3 * (id % 2) as f32);
            world.add_rigid(RigidId(id), &prop(parts, place, 10.0 + id as f32)).unwrap();
        }
    };
    let play = |world: &mut PhysicsWorld| {
        run(world, 240);
        world.push_rigid(RigidId(2), Vec3::new(50.0, 90.0, 0.0), at(world, 2)).unwrap();
        run(world, 240);
        bytes(world)
    };
    let mut fresh = on(sheet());
    fill(&mut fresh);
    let first = bytes(&fresh);
    let expected = play(&mut fresh);

    let mut used = on(sheet());
    for id in 0..20_u32 {
        let parts = [hammer(), RigidParts::one(Shape::Sphere { radius: 0.3 }), table(1.1)][id as usize % 3];
        used.add_rigid(RigidId(id), &prop(parts, Vec3::Y * id as f32, 15.0)).unwrap();
    }
    run(&mut used, 100);
    for id in 0..20 {
        assert!(used.remove_rigid(RigidId(id)));
    }
    fill(&mut used);
    assert!(play(&mut used) == expected);

    // Started over, those that fell out are back too.
    assert!(used.remove_rigid_under(0.5) > 2);
    used.restart_rigid_bodies();
    assert!(bytes(&used) == first);
    assert!(play(&mut used) == expected);
}

#[test]
fn a_table_comes_out_the_same_on_a_spoiled_thread() {
    let given: Vec<_> = (0..6)
        .map(|id| {
            let pose = Pose::new(Vec3::new(0.1, 0.4 + id as f32, 0.2), quat_from_rotation_y(0.3));
            RigidDesc { pose, ..prop([hammer(), table(0.7)][id as usize % 2], Vec3::ZERO, 9.0) }
        })
        .collect();
    let play = |state: FloatState| {
        let mut left = Vec::new();
        // SAFETY: whatever changes a rigid body takes the default state before it computes anything.
        unsafe {
            state.spoil_while(|| {
                let mut world = on(sheet());
                for (id, desc) in (0..).zip(&given) {
                    world.add_rigid(RigidId(id), desc).unwrap();
                }
                left.push(bytes(&world));
                world.push_rigid(RigidId(5), Vec3::new(33.0, 7.0, -13.0), Vec3::new(0.3, 5.1, 0.2)).unwrap();
                run(&mut world, 120);
                left.push(bytes(&world));
            });
        }
        left
    };
    let right = play(FloatState::DEFAULT);
    for &(name, state) in FloatState::SPOILED {
        assert!(play(state) == right, "{name}");
    }
}

/// Everything a part is shows, and not only once it has changed how the body moves.
#[test]
fn a_part_shows_in_the_bytes() {
    let of_two = |second: RigidPart| {
        let mut world = on(slab());
        let first = RigidPart { share: 1.0, ..part(cuboid(0.5, 0.1, 0.5), 0.0, 0.0, 0.0) };
        world.add_rigid(RigidId(0), &prop(of(&[first, second]), Vec3::Y, 20.0)).unwrap();
        bytes(&world)
    };
    let second = RigidPart { share: 2.0, ..part(cuboid(0.1, 0.3, 0.1), 0.0, 0.4, 0.0) };
    let base = of_two(second);
    assert!(of_two(second) == base);
    for other in [
        RigidPart { share: 2.5, ..second },
        RigidPart { shape: cuboid(0.1, 0.3, 0.11), ..second },
        RigidPart { pose: Pose::at(Vec3::new(0.0, 0.41, 0.0)), ..second },
        RigidPart { pose: Pose::new(second.pose.position, quat_from_rotation_y(0.1)), ..second },
    ] {
        assert!(of_two(other) != base, "{other:?}");
    }
}

#[test]
fn what_is_wrong_is_refused_and_changes_nothing() {
    let block = part(cuboid(0.2, 0.2, 0.2), 0.0, 0.0, 0.0);
    assert_eq!(RigidParts::new(&[]), None);
    assert!(
        RigidParts::new(&[block; MAX_RIGID_PARTS]).is_some()
            && RigidParts::new(&[block; MAX_RIGID_PARTS + 1]).is_none()
    );

    let limits = RigidLimits { bodies: 4, parts: 7, ..LIMITS };
    let world = PhysicsWorld::new(vec![slab()], 2).unwrap();
    let mut world = world.with_rigid_bodies(&limits).unwrap();
    world.add_rigid(RigidId(0), &prop(table(0.8), Vec3::ZERO, 30.0)).unwrap();
    run(&mut world, 30);
    let before = bytes(&world);

    let good = prop(of(&[block, part(cuboid(0.1, 0.1, 0.1), 0.0, 0.3, 0.0)]), Vec3::X * 3.0, 20.0);
    good.check(RigidId(1)).unwrap();
    let with = |second: RigidPart| RigidDesc { parts: of(&[block, second]), ..good };
    for bad in [
        with(part(cuboid(0.1, 0.0, 0.1), 0.0, 0.3, 0.0)),
        with(part(Shape::Sphere { radius: 0.0005 }, 0.0, 0.3, 0.0)),
        with(part(Shape::Sphere { radius: 1.0 }, MAX_RIGID_SIZE - 0.5, 0.0, 0.0)),
        with(part(Shape::Sphere { radius: 1.0 }, 0.0, f32::NAN, 0.0)),
        with(RigidPart { pose: Pose::new(Vec3::Y, Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)), ..block }),
        with(RigidPart { share: 1.0, ..block }),
        RigidDesc { parts: of(&[RigidPart { share: -1.0, ..block }; 2]), ..good },
        RigidDesc { parts: of(&[RigidPart { share: f32::INFINITY, ..block }; 2]), ..good },
        RigidDesc { mass: 0.0, ..good },
    ] {
        assert!(matches!(bad.check(RigidId(1)), Err(WorldError::InvalidRigidBody(RigidId(1)))), "{bad:?}");
        assert!(matches!(world.add_rigid(RigidId(1), &bad), Err(WorldError::InvalidRigidBody(_))), "{bad:?}");
    }
    let light = CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop);
    let alone = |part: RigidPart| RigidDesc { parts: of(&[part]), ..good };
    for (bad, says) in [
        (RigidDesc { groups: light, ..good }, "light"),
        (alone(part(cuboid(0.1, 0.1, 0.1), 0.0, 0.1, 0.0)), "alone"),
        (alone(RigidPart { share: f32::NAN, ..block }), "share"),
        (alone(RigidPart { share: -1.0, ..block }), "share"),
    ] {
        let refused = world.add_rigid(RigidId(1), &bad).unwrap_err();
        assert!(matches!(refused, WorldError::InvalidRigidParts { id: RigidId(1), .. }), "{refused:?}");
        assert!(refused.to_string().contains(says), "{refused}");
    }
    let three = RigidDesc { parts: bench(), ..good };
    let full = world.add_rigid(RigidId(1), &three);
    assert!(matches!(full, Err(WorldError::TooManyRigidParts { capacity: 7 })), "{full:?}");
    assert!(bytes(&world) == before);

    // The two that are left go to one of two, and one of a single part needs none.
    world.add_rigid(RigidId(1), &good).unwrap();
    world.add_rigid(RigidId(2), &RigidDesc { parts: RigidParts::one(block.shape), ..good }).unwrap();
    // One that fell out keeps its own, since a restart brings it back.
    assert_eq!(world.remove_rigid_under(1.0e3), 3);
    assert!(matches!(world.add_rigid(RigidId(3), &good), Err(WorldError::TooManyRigidParts { .. })));
    world.add_rigid(RigidId(0), &three).unwrap();
    world.restart_rigid_bodies();
    assert_eq!(world.rigid_bodies().iter().map(|body| body.desc.parts.len()).collect::<Vec<_>>(), [3, 2, 1]);

    for parts in [MAX_RIGID_BODIES * MAX_RIGID_PARTS as u32 + 1, u32::MAX] {
        let bad = RigidLimits { parts, ..limits };
        let refused = PhysicsWorld::new(vec![slab()], 0).unwrap().with_rigid_bodies(&bad);
        assert!(matches!(refused, Err(WorldError::InvalidRigidLimits(_))));
    }
}

/// By the middle of its mass, wherever its own place is.
#[test]
fn what_falls_out_of_the_world_goes_by_its_middle() {
    let mut world = on(slab());
    for (id, upright) in [(0, 1.0), (1, -1.0)] {
        // The head under the line and the own place over it, and the other way round.
        let pose =
            Pose::new(Vec3::new(3.0 * id as f32, 5.0, 0.0), quat_from_rotation_z(-FRAC_PI_2 * upright));
        world.add_rigid(RigidId(id), &RigidDesc { pose, ..prop(hammer(), Vec3::ZERO, 5.0) }).unwrap();
    }
    assert_eq!(world.remove_rigid_under(4.8), 1);
    assert_eq!(world.rigid_bodies()[0].id, RigidId(1));
    assert_eq!((world.remove_rigid_under(5.2), world.remove_rigid_under(5.6)), (0, 1));
}

/// A part that's turned in its body weighs, turns, lies and is met the way it's turned.
#[test]
fn a_part_may_be_turned() {
    // Turned a quarter, a box is the one with its sides the other way round.
    let board = part(cuboid(0.8, 0.05, 0.1), 0.0, 0.05, 0.0);
    let place = Vec3::new(0.3, 0.15, 0.2);
    let swapped = RigidPart::new(cuboid(0.1, 0.05, 0.5), Pose::at(place));
    let turned = RigidPart::new(cuboid(0.5, 0.05, 0.1), Pose::new(place, quat_from_rotation_y(FRAC_PI_2)));
    let flown = |second: RigidPart| {
        let mut world = on(slab());
        world.add_rigid(RigidId(0), &prop(of(&[board, second]), Vec3::Y * 1.5, 20.0)).unwrap();
        let middle = body(&world, 0).middle().as_vec3();
        world.push_rigid(RigidId(0), Vec3::new(5.0, 3.0, -8.0), middle + Vec3::new(0.3, 0.1, 0.2)).unwrap();
        run(&mut world, 30);
        body(&world, 0).state
    };
    let (one, other) = (flown(swapped), flown(turned));
    assert!(one.position.distance(other.position) < 1.0e-3, "{one:?}, {other:?}");
    let off = |axis: Vec3| quat_rotate(one.rotation, axis).distance(quat_rotate(other.rotation, axis));
    assert!(off(Vec3::X) < 2.0e-3 && off(Vec3::Z) < 2.0e-3, "{one:?}, {other:?}");

    // Whichever way it falls it lies on the slab by its own corners, and is met where it's drawn.
    let plate = part(cuboid(0.5, 0.05, 0.5), 0.0, 0.05, 0.0);
    for angle in [0.3, 0.8, 1.2, 2.5] {
        let arm = Pose::new(Vec3::new(0.4, 0.4, 0.0), quat_from_rotation_z(angle));
        for tilt in [0.0, 1.0, 2.0, 3.1] {
            let mut world = on(slab());
            let parts = of(&[plate, RigidPart::new(cuboid(0.6, 0.05, 0.1), arm)]);
            let pose = Pose::new(Vec3::Y * 1.5, quat_from_rotation_z(tilt));
            world.add_rigid(RigidId(0), &RigidDesc { pose, ..prop(parts, Vec3::ZERO, 20.0) }).unwrap();
            run(&mut world, 500);
            let lies = body(&world, 0);
            let low = lies.desc.parts.iter().map(|part| lowest(lies, part)).fold(f32::MAX, f32::min);
            assert!((-0.025..0.006).contains(&low), "{angle}, {tilt}: {low}");
            let at = lies.desc.parts[1].place(lies.state.position, lies.state.rotation);
            let along = quat_rotate(at.rotation, Vec3::Z);
            let hit = world.cast_ray(at.position + along * 2.0, -along, 3.0, &PROPS).unwrap();
            assert_near(hit.distance, 1.9, 1.0e-3);
        }
    }
}

#[test]
fn a_body_goes_with_all_its_parts() {
    let mut world = on(slab());
    for id in 0..3 {
        world.add_rigid(RigidId(id), &prop(table(0.8), Vec3::X * 3.0 * id as f32, 30.0)).unwrap();
    }
    assert!(world.remove_rigid(RigidId(1)));
    let mut out = [HitTarget::Body(PLAYER); 32];
    let everywhere = cuboid(20.0, 5.0, 5.0);
    let found = world.overlap(&everywhere, Pose::IDENTITY, &QueryFilter::new(GroupMask::ALL), &mut out);
    let parts: Vec<_> = out[..found.written]
        .iter()
        .filter_map(|target| if let HitTarget::Body(id) = target { RigidId::part_of(*id) } else { None })
        .collect();
    let expected: Vec<_> = (0..5).flat_map(|part| [(RigidId(0), part), (RigidId(2), part)]).collect();
    assert_eq!(parts, expected);
}

/// What a table on seven legs costs a step beside eight crates, and beside one. However many parts two bodies meet with,
/// they're one pair, and the legs that stand on one floor are one surface.
#[test]
fn a_table_of_eight_parts_is_one_body_to_the_solver() {
    let counts = |parts: RigidParts, count: u32, height: f32| {
        let mut world = on(slab());
        for id in 0..count {
            world
                .add_rigid(RigidId(id), &prop(parts, Vec3::new(1.2 * id as f32, height, 0.0), 30.0))
                .unwrap();
        }
        run(&mut world, 5);
        let counts = world.solver_counts();
        (counts.awake, counts.pairs, counts.contacts)
    };
    let legs: Vec<_> =
        (0..7).map(|at| part(cuboid(0.05, 0.3, 0.05), at as f32 * 0.25 - 0.75, 0.3, 0.0)).collect();
    let table = of(&[&[part(cuboid(0.9, 0.05, 0.5), 0.0, 0.65, 0.0)], &legs[..]].concat());
    assert_eq!(counts(table, 1, 0.0), (1, 1, 1));
    assert_eq!(counts(RigidParts::one(cuboid(0.3, 0.3, 0.3)), 8, 0.3), (8, 8, 8));
}
