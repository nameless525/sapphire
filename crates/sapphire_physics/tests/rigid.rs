//! Rigid bodies in a world: they come to rest, sleep and wake, meet what their groups say, never pass the ground, and
//! give the same bytes whatever the world did before.

mod common;

use common::Rng;
use glam::{Quat, Vec3, Vec4};
use sapphire_math::det::{quat_from_rotation_y, quat_from_rotation_z, quat_is_normalized};
use sapphire_math::float_state::FloatState;
use sapphire_physics::rigid::MAX_RIGID_BODIES;
use sapphire_physics::{
    BodyDesc, BodyId, ColliderId, CollisionGroups, Group, GroupMask, HeightField, HitTarget, MoveOptions,
    PhysicsWorld, Pose, QueryFilter, RigidBody, RigidDesc, RigidId, RigidLimits, RigidState, Shape,
    SolverCounts, StaticCollider, StaticShape, WorldError,
};
use xxhash_rust::xxh3::Xxh3;

const DT: f32 = 1.0 / 60.0;
const LIMITS: RigidLimits = RigidLimits { bodies: 64, parts: 0, pairs: 2048, contacts: 1024, characters: 4 };
const PLAYER: BodyId = BodyId(1);
const HALF: Shape = Shape::Box { half_extents: Vec3::splat(0.5) };
const PROPS: QueryFilter = QueryFilter::new(Group::Prop.mask());

/// Characters are stopped by a heavy one, and not by a light one.
fn heavy() -> CollisionGroups {
    CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop | Group::Character)
}

fn light() -> CollisionGroups {
    CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop)
}

fn prop(shape: Shape, position: Vec3, groups: CollisionGroups, mass: f32) -> RigidDesc {
    RigidDesc {
        parts: shape.into(),
        pose: Pose::at(position),
        groups,
        mass,
        friction: 0.5,
        restitution: 0.0,
        damping: 0.05,
        spin_damping: 0.05,
    }
}

fn a_crate(position: Vec3) -> RigidDesc {
    prop(HALF, position, heavy(), 200.0)
}

fn fixed(id: u32, shape: StaticShape, position: Vec3, memberships: GroupMask) -> StaticCollider {
    StaticCollider { id: ColliderId(id), shape, pose: Pose::at(position), memberships }
}

/// A slab whose top is at 0.
fn slab() -> StaticCollider {
    let shape = Shape::Box { half_extents: Vec3::new(40.0, 0.5, 40.0) };
    fixed(0, StaticShape::Convex(shape), Vec3::new(0.0, -0.5, 0.0), Group::World.mask())
}

/// A sheet a triangle thick at 0, 200 m across in squares 10 m wide.
fn sheet() -> StaticCollider {
    let vertices = (0..21 * 21).map(|v| Vec3::new((v % 21) as f32, 0.0, (v / 21) as f32) * 10.0 - 100.0);
    let vertices = vertices.map(|v| Vec3::new(v.x, 0.0, v.z)).collect();
    let indices = (0..20 * 20_u32)
        .flat_map(|square| {
            let a = square / 20 * 21 + square % 20;
            [[a, a + 21, a + 22], [a, a + 22, a + 1]]
        })
        .collect();
    fixed(0, StaticShape::Mesh { vertices, indices }, Vec3::ZERO, Group::World.mask())
}

/// Ridges 2 m apart along the X axis, a triangle thick, whose sides go up by `rise` a metre.
fn ridges(rise: f32) -> StaticCollider {
    let height = |column: u32| if column.is_multiple_of(2) { 0.0 } else { rise };
    let vertices = (0..41 * 41)
        .map(|v| Vec3::new((v % 41) as f32 - 20.0, height(v % 41), (v / 41) as f32 - 20.0))
        .collect();
    let indices = (0..40 * 40_u32)
        .flat_map(|square| {
            let a = square / 40 * 41 + square % 40;
            [[a, a + 41, a + 42], [a, a + 42, a + 1]]
        })
        .collect();
    fixed(0, StaticShape::Mesh { vertices, indices }, Vec3::ZERO, Group::World.mask())
}

/// Flat, at `height`, about the origin.
fn plain(height: f32) -> HeightField {
    HeightField {
        spacing: 5.0,
        columns: 41,
        rows: 41,
        height_min: height,
        height_max: height + 1.0,
        heights: vec![0; 41 * 41].into(),
        holes: vec![0; HeightField::hole_words(41, 41)].into(),
    }
}

fn field(height: f32) -> StaticCollider {
    fixed(0, StaticShape::HeightField(plain(height)), Vec3::new(-100.0, 0.0, -100.0), Group::World.mask())
}

fn world(statics: Vec<StaticCollider>) -> PhysicsWorld {
    PhysicsWorld::new(statics, 8).unwrap().with_rigid_bodies(&LIMITS).unwrap()
}

fn on_the_slab() -> PhysicsWorld {
    world(vec![slab()])
}

fn bytes(world: &PhysicsWorld) -> Vec<u8> {
    let mut bytes = Vec::new();
    world.write_canonical(&mut |chunk| bytes.extend_from_slice(chunk));
    bytes
}

fn at(world: &PhysicsWorld, id: u32) -> Vec3 {
    world.rigid_body(RigidId(id)).unwrap().state.position.as_vec3()
}

fn awake(world: &PhysicsWorld) -> u32 {
    world.rigid_bodies().iter().filter(|body| body.state.awake).count() as u32
}

fn run(world: &mut PhysicsWorld, steps: u32) {
    for _ in 0..steps {
        world.step(DT).unwrap();
    }
}

fn settle(world: &mut PhysicsWorld) {
    for _ in 0..1200 {
        world.step(DT).unwrap();
        if awake(world) == 0 {
            return;
        }
    }
    panic!("still awake after twenty seconds: {:?}", world.rigid_bodies());
}

fn assert_near(value: f32, wanted: f32, by: f32) {
    assert!((value - wanted).abs() <= by, "{value} isn't within {by} of {wanted}");
}

/// A capsule 1.8 m tall that stands with its feet at `feet`.
fn walker(feet: Vec3) -> BodyDesc {
    let filter = Group::World | Group::Character | Group::Prop;
    let shape = Shape::Capsule { half_height: 0.55, radius: 0.35 };
    let groups = CollisionGroups::new(Group::Character.mask(), filter);
    BodyDesc { id: PLAYER, shape, pose: Pose::at(feet + Vec3::Y * 0.91), groups }
}

fn add_player(world: &mut PhysicsWorld, feet: Vec3) {
    world.add_body(walker(feet)).unwrap();
}

/// A tick as the simulation has it: the bodies, then the character by its mover, then what's left of its velocity.
/// Returns whether something stopped it.
fn walk(world: &mut PhysicsWorld, velocity: Vec3) -> bool {
    world.step(DT).unwrap();
    let outcome = world.move_and_collide(PLAYER, velocity * DT, &MoveOptions::default()).unwrap();
    let left =
        outcome.hits().iter().fold(velocity, |left, hit| left - hit.normal * left.dot(hit.normal).min(0.0));
    world.set_character(PLAYER, left).unwrap();
    !outcome.hits().is_empty()
}

/// Ten crates in a tower, a wall of twelve bricks and some balls and barrels thrown at them.
fn stack(world: &mut PhysicsWorld) {
    let mut number = 0..;
    let mut add = |desc: RigidDesc| world.add_rigid(RigidId(number.next().unwrap()), &desc).unwrap();
    for level in 0..10_u8 {
        add(a_crate(Vec3::new(0.0, 0.52 + 1.01 * f32::from(level), 0.0)));
    }
    let brick = Shape::Box { half_extents: Vec3::new(0.5, 0.25, 0.25) };
    for brick_at in 0..12_u8 {
        let (row, column) = (f32::from(brick_at / 3), f32::from(brick_at % 3));
        add(prop(
            brick,
            Vec3::new(4.0 + column * 1.02 + row % 2.0 * 0.5, 0.26 + row * 0.51, 0.0),
            light(),
            20.0,
        ));
    }
    let mut rng = Rng(7);
    for round in 0..12_u8 {
        let shape = if round % 2 == 0 {
            Shape::Sphere { radius: 0.3 }
        } else {
            Shape::Capsule { half_height: 0.3, radius: 0.25 }
        };
        let place = Vec3::new(rng.range(3.0, 7.0), rng.range(3.0, 6.0), rng.range(-1.0, 1.0));
        // They'd roll for a minute with only the air to stop them.
        add(RigidDesc { damping: 0.5, spin_damping: 2.0, ..prop(shape, place, light(), 30.0) });
    }
}

/// As the solver leaves them on arm64, whatever room the world has for others, and what x86-64 is held to too: Jolt
/// promises one value for every system.
const STACK: u64 = 0x4f88_952a_4cfb_7730;

#[test]
fn a_stack_settles_sleeps_and_gives_the_same_bytes() {
    let limits = RigidLimits { characters: 2, ..LIMITS };
    let mut world = PhysicsWorld::new(vec![slab()], 8).unwrap().with_rigid_bodies(&limits).unwrap();
    stack(&mut world);
    settle(&mut world);
    for level in 0..10_u8 {
        let place = at(&world, u32::from(level));
        assert_near(place.y, 0.5 + f32::from(level), 0.03 * f32::from(level + 1));
        assert!(Vec3::new(place.x, 0.0, place.z).length() < 0.05, "{level} is at {place}");
    }
    let asleep = bytes(&world);
    run(&mut world, 100);
    assert_eq!(bytes(&world), asleep, "nothing that sleeps moves");
    let mut hash = Xxh3::new();
    hash.update(&asleep);
    assert_eq!(hash.digest(), STACK, "{:#018x}", hash.digest());
}

/// Whatever becomes of a character or a prop far off, a stack that's settling stands as it would have.
#[test]
fn a_stack_stands_the_same_whatever_happens_far_away() {
    let far = Vec3::new(30.0, 0.0, 0.0);
    let run_it = |happens: &dyn Fn(&mut PhysicsWorld, u32)| {
        let mut world = on_the_slab();
        stack(&mut world);
        world.add_rigid(RigidId(60), &a_crate(far + Vec3::new(5.0, 0.6, 0.0))).unwrap();
        world.add_body(BodyDesc { id: BodyId(5), ..walker(far) }).unwrap();
        world.set_character(BodyId(5), Vec3::ZERO).unwrap();
        for tick in 0..240 {
            if tick % 30 == 10 {
                happens(&mut world, tick);
            }
            world.step(DT).unwrap();
        }
        world.rigid_bodies().iter().filter(|body| body.id != RigidId(60)).copied().collect::<Vec<_>>()
    };
    let alone = run_it(&|_, _| {});
    let groups = |tick: u32| if tick % 60 == 10 { Group::World.mask() } else { Group::World | Group::Prop };
    for (what, happens) in [
        (
            "a character's groups change",
            &(|world: &mut PhysicsWorld, tick| {
                let groups = CollisionGroups::new(Group::Character.mask(), groups(tick));
                world.set_body_groups(BodyId(5), groups).unwrap();
            }) as &dyn Fn(&mut PhysicsWorld, u32),
        ),
        ("characters come and go before it", &|world, _| {
            if !world.remove_body(BodyId(3)) {
                let place = far + Vec3::new(0.0, 0.0, 5.0);
                world.add_body(BodyDesc { id: BodyId(3), ..walker(place) }).unwrap();
                world.set_character(BodyId(3), Vec3::ZERO).unwrap();
            }
        }),
        ("a prop goes and comes", &|world, _| {
            assert!(world.remove_rigid(RigidId(60)));
            world.add_rigid(RigidId(60), &a_crate(far + Vec3::new(5.0, 0.6, 0.0))).unwrap();
        }),
    ] {
        assert!(run_it(happens) == alone, "{what}");
    }
}

#[test]
fn what_the_world_did_before_changes_nothing() {
    let run_it = |world: &mut PhysicsWorld| {
        stack(world);
        add_player(world, Vec3::new(-3.0, 0.0, 0.1));
        let mut states = Vec::new();
        for tick in 0..400_u32 {
            walk(world, Vec3::new(3.0, 0.0, 0.0));
            if tick % 40 == 0 {
                states.push(bytes(world));
            }
        }
        states
    };
    let expected = run_it(&mut on_the_slab());

    let mut used = on_the_slab();
    let mut rng = Rng(3);
    // Other characters, that came in another order, and other bodies.
    let groups = CollisionGroups::new(Group::Character.mask(), GroupMask::ALL);
    for id in [9, 5, 7] {
        let pose = Pose::at(Vec3::new(id as f32 - 6.0, 0.95, 0.0));
        used.add_body(BodyDesc { id: BodyId(id), shape: HALF, pose, groups }).unwrap();
        used.set_character(BodyId(id), Vec3::X).unwrap();
        for _ in 0..30 {
            let id = RigidId(rng.next() % 60);
            let place = Vec3::new(rng.range(-3.0, 3.0), rng.range(0.6, 4.0), rng.range(-2.0, 2.0));
            if !used.remove_rigid(id) {
                used.add_rigid(id, &prop(HALF, place, light(), 5.0)).unwrap();
            }
            run(&mut used, 3);
        }
    }
    for id in 0..60 {
        used.remove_rigid(RigidId(id));
    }
    for id in [5, 7, 9] {
        assert!(used.remove_body(BodyId(id)));
    }
    assert!(run_it(&mut used) == expected);
}

/// A zone's crates go in, one is broken and a fight starts over between steps, on whatever thread does it, and each
/// computes. What's left is compared after each (M7 D1).
#[test]
fn rigid_bodies_come_out_the_same_on_a_spoiled_thread() {
    let given: Vec<_> = (0..8)
        .map(|n| {
            let (id, n) = (RigidId(n), n as f32);
            let rotation = turned(Vec4::new(0.3 * n, 0.7, 0.1 * n - 0.4, 1.0));
            let pose = Pose { rotation, ..Pose::at(Vec3::new(0.3 * n, 1.1 + 0.7 * n, -0.1 * n)) };
            (id, RigidDesc { pose, ..a_crate(Vec3::ZERO) })
        })
        .collect();
    let (impulse, point) = (Vec3::new(330.0, 170.0, -70.0), Vec3::new(0.1, 1.3, 0.2));
    let play = |state: FloatState| {
        let room = || PhysicsWorld::new(vec![slab()], 8).unwrap();
        let mut left = Vec::new();
        // SAFETY: whatever changes a rigid body takes the default state before it computes anything.
        unsafe {
            state.spoil_while(|| {
                let mut world = room().with_rigid_bodies(&LIMITS).unwrap();
                for (id, desc) in &given {
                    world.add_rigid(*id, desc).unwrap();
                }
                left.push(("added", bytes(&world)));
                world.push_rigid(RigidId(0), impulse, point).unwrap();
                left.push(("pushed", bytes(&world)));
                run(&mut world, 90);
                left.push(("stepped", bytes(&world)));
                assert!(world.remove_rigid(RigidId(1)));
                run(&mut world, 30);
                left.push(("one taken out", bytes(&world)));
                assert!(world.remove_rigid_under(0.6) > 0);
                run(&mut world, 30);
                left.push(("the lowest taken out", bytes(&world)));
                world.restart_rigid_bodies();
                left.push(("started over", bytes(&world)));
                run(&mut world, 90);
                left.push(("stepped again", bytes(&world)));
            });
        }
        left
    };
    let right = play(FloatState::DEFAULT);
    for &(name, state) in FloatState::SPOILED {
        for ((what, right), (_, left)) in right.iter().zip(play(state)) {
            assert!(left == *right, "{name}: {what}");
        }
    }
}

/// A field that nobody made level or even, edited under crates that came to rest on it, and taken back. Settled in the
/// default state, so that what's compared comes of the edits. Where the field is lowest is what a build works out.
#[test]
fn a_field_edited_under_crates_comes_out_the_same_on_a_spoiled_thread() {
    let bumps = |seed: u32, low: f32| {
        let mut rng = Rng(seed);
        let heights: Vec<u16> = (0..41 * 41).map(|_| (rng.next() >> 16) as u16).collect();
        HeightField { height_min: low, height_max: low + 0.7, heights: heights.into(), ..plain(0.0) }
    };
    let rotation = turned(Vec4::new(0.05, 0.3, -0.07, 1.0));
    let position = rotation * Vec3::new(-100.0, 0.0, -100.0);
    let play = |state: FloatState| {
        let ground = StaticCollider {
            shape: StaticShape::HeightField(bumps(7, -0.3)),
            pose: Pose { position, rotation },
            ..field(0.0)
        };
        let mut world = world(vec![ground]);
        for id in 0..6_u32 {
            let n = id as f32;
            let pose = Pose { rotation, ..Pose::at(Vec3::new(1.3 * n - 3.0, 1.5, 0.4 * n)) };
            let desc = RigidDesc { pose, friction: 1.0, ..a_crate(Vec3::ZERO) };
            world.add_rigid(RigidId(id), &desc).unwrap();
        }
        settle(&mut world);
        let before = world.statics_copy();
        let mut elsewhere = on_the_slab();
        let mut left = Vec::new();
        let mut keep = |what: &'static str, world: &PhysicsWorld| {
            left.push((what, world.lowest_static().map(f32::to_bits), bytes(world)));
        };
        // SAFETY: whatever changes the statics or a rigid body takes the default state before it computes anything.
        unsafe {
            state.spoil_while(|| {
                world.replace_height_field(ColliderId(0), bumps(8, -0.6)).unwrap();
                keep("edited", &world);
                run(&mut world, 90);
                keep("stepped", &world);
                world.retake_statics(&before).unwrap();
                keep("taken back", &world);
                run(&mut world, 20);
                keep("stepped again", &world);
                world.swap_statics(&mut elsewhere);
                world.swap_statics(&mut elsewhere);
                run(&mut world, 30);
                keep("gone from and come back to", &world);
            });
        }
        left
    };
    let right = play(FloatState::DEFAULT);
    for pair in right.windows(2) {
        assert!(pair[0].2 != pair[1].2, "nothing happened between {} and {}", pair[0].0, pair[1].0);
    }
    for &(name, state) in FloatState::SPOILED {
        for (right, left) in right.iter().zip(play(state)) {
            assert!(left == *right, "{name}: {}", right.0);
        }
    }
}

/// A character that goes with a swap wakes the crates within 5 cm of it. Stood so near that it's the last bit that says
/// whether it's within, the answer is the default state's.
#[test]
fn what_a_swap_wakes_is_the_same_on_a_spoiled_thread() {
    let wakes = |x: f32, state: FloatState| {
        let (mut here, mut there) = (on_the_slab(), on_the_slab());
        here.add_rigid(RigidId(0), &a_crate(Vec3::new(0.0, 0.6, 0.0))).unwrap();
        settle(&mut here);
        add_player(&mut here, Vec3::new(x, 0.0, 0.0));
        here.set_character(PLAYER, Vec3::ZERO).unwrap();
        settle(&mut here);
        // SAFETY: a swap takes the default state before it computes anything.
        unsafe { state.spoil_while(|| here.swap_statics(&mut there)) };
        there.step(DT).unwrap();
        awake(&there) == 1
    };
    for side in [-1.0_f32, 1.0] {
        let (mut near, mut far) = (0.8_f32.to_bits(), 1.0_f32.to_bits());
        let at = |bits: u32| side * f32::from_bits(bits);
        assert!(wakes(at(near), FloatState::DEFAULT) && !wakes(at(far), FloatState::DEFAULT));
        while far - near > 1 {
            let middle = near.midpoint(far);
            let end = if wakes(at(middle), FloatState::DEFAULT) { &mut near } else { &mut far };
            *end = middle;
        }
        for &(name, state) in FloatState::SPOILED {
            assert!(wakes(at(near), state), "{name}: {} wakes it", at(near));
            assert!(!wakes(at(far), state), "{name}: {} doesn't", at(far));
        }
    }
}

/// Turned by any four numbers that aren't all 0.
fn turned(by: Vec4) -> Quat {
    let [x, y, z, w] = by.to_array();
    Quat::from_vec4(by / (x * x + y * y + z * z + w * w).sqrt())
}

/// How low a body reaches.
fn lowest(shape: &Shape, pose: Pose) -> f32 {
    let down = pose.rotation.inverse() * Vec3::NEG_Y;
    pose.position.y
        - match *shape {
            Shape::Sphere { radius } => radius,
            Shape::Capsule { half_height, radius } => down.y.abs() * half_height + radius,
            Shape::Box { half_extents } => down.abs().dot(half_extents),
        }
}

/// Balls, barrels, plates and crates, from 5 cm to 3 m to a side and turned every way, thrown at the ground at 60 m/s from
/// a height that puts it anywhere in a step. A barrel or a plate that lands on one end turns the other through a sheet
/// in one step, which a sweep doesn't see.
#[test]
fn nothing_falls_through_the_ground_at_60_metres_a_second() {
    for (name, ground) in [("a mesh", sheet as fn() -> StaticCollider), ("a field", || field(0.0))] {
        let mut world = world(vec![ground()]);
        let mut rng = Rng(5);
        for size in [0.05, 0.2, 0.5, 1.0, 3.0] {
            for turn in 0..240_u8 {
                let (shape, reach) = match turn % 4 {
                    0 => (Shape::Sphere { radius: size }, size),
                    1 => (Shape::Capsule { half_height: size, radius: size * 0.5 }, size * 1.5),
                    2 => (Shape::Box { half_extents: Vec3::new(size, size * 0.1, size) }, size * 1.5),
                    _ => (Shape::Box { half_extents: Vec3::splat(size) }, size * 1.8),
                };
                let place =
                    Vec3::new(rng.range(-6.0, 6.0), reach + rng.range(0.0, 3.0), rng.range(-6.0, 6.0));
                let by = [(); 4].map(|()| rng.range(-1.0, 1.0));
                let mut desc = prop(shape, place, heavy(), 50.0);
                desc.pose.rotation = turned(by.into());
                world.add_rigid(RigidId(0), &desc).unwrap();
                world.push_rigid(RigidId(0), Vec3::NEG_Y * 60.0 * 50.0, place).unwrap();
                for step in 0..240 {
                    world.step(DT).unwrap();
                    let height = at(&world, 0).y;
                    assert!(
                        height > 0.0,
                        "{shape:?} from {place} is at {height} on {name} after {step} steps"
                    );
                }
                let under = lowest(&shape, world.body_pose(RigidId(0).body()).unwrap());
                // The solver lets things sink 2 cm into each other, and the widest plates a little more at one end.
                assert!(under > -0.06, "{shape:?} from {place} is stuck in {name}, {under} m deep");
                assert!(world.remove_rigid(RigidId(0)));
            }
        }
    }
}

/// What's put in half through the ground, its middle over it, comes out: it isn't held between two triangles.
#[test]
fn what_is_put_into_the_ground_comes_out() {
    for ground in [sheet(), field(0.0)] {
        let mut world = world(vec![ground]);
        let mut rng = Rng(31);
        for turn in 0..300_u16 {
            let size = [0.2, 0.5, 1.0, 3.0][usize::from(turn % 4)];
            let shape = match turn % 3 {
                0 => Shape::Capsule { half_height: size, radius: size * 0.3 },
                1 => Shape::Box { half_extents: Vec3::new(size, size * 0.1, size) },
                _ => Shape::Box { half_extents: Vec3::splat(size) },
            };
            let place = Vec3::new(rng.range(-6.0, 6.0), rng.range(0.02, 0.5) * size, rng.range(-6.0, 6.0));
            let mut desc = prop(shape, place, heavy(), 50.0);
            desc.pose.rotation = turned([(); 4].map(|()| rng.range(-1.0, 1.0)).into());
            world.add_rigid(RigidId(0), &desc).unwrap();
            run(&mut world, 300);
            let under = lowest(&shape, world.body_pose(RigidId(0).body()).unwrap());
            assert!(under > -0.06, "{shape:?} from {place} is still {under} m deep");
            assert!(world.remove_rigid(RigidId(0)));
        }
    }
}

/// Nor through steep ground: small plates and barrels at up to 60 m/s into the wedge between two ridges, at 45 and at 70
/// degrees, where what's straight off one side is through the other.
#[test]
fn nothing_falls_through_steep_ridges() {
    for rise in [1.0, 2.75] {
        let mut world = world(vec![ridges(rise)]);
        let mut rng = Rng(99);
        for turn in 0..1500_u16 {
            let size = [0.05, 0.2, 0.5][usize::from(turn % 3)];
            let shape = if turn % 4 == 3 {
                Shape::Capsule { half_height: size, radius: size * 0.2 }
            } else {
                Shape::Box { half_extents: Vec3::new(size, size * 0.1, size) }
            };
            let height = rise + 1.5 * size + rng.range(0.0, 3.0);
            let place = Vec3::new(rng.range(-6.0, 6.0), height, rng.range(-6.0, 6.0));
            let mut desc = prop(shape, place, heavy(), 50.0);
            desc.pose.rotation = turned([(); 4].map(|()| rng.range(-1.0, 1.0)).into());
            let speed = rng.range(0.0, 60.0);
            world.add_rigid(RigidId(0), &desc).unwrap();
            world.push_rigid(RigidId(0), Vec3::NEG_Y * speed * 50.0, place).unwrap();
            for step in 0..90 {
                world.step(DT).unwrap();
                let now = at(&world, 0);
                let from_valley = now.x - 2.0 * (now.x / 2.0).round();
                let over = now.y - rise * from_valley.abs();
                assert!(over > 0.0, "{shape:?} at {speed} m/s from {place} is {over} over at step {step}");
            }
            assert!(world.remove_rigid(RigidId(0)));
        }
    }
}

#[test]
fn a_character_stands_on_a_heavy_crate_and_is_stopped_by_it() {
    let mut world = on_the_slab();
    world.add_rigid(RigidId(3), &a_crate(Vec3::new(2.0, 0.5, 0.0))).unwrap();
    settle(&mut world);
    let crate_at = at(&world, 3);

    // From above, onto its top, for three seconds.
    add_player(&mut world, Vec3::new(2.0, 1.4, 0.0));
    let mut fall = 0.0;
    for _ in 0..180 {
        fall = if walk(&mut world, Vec3::NEG_Y * fall) { 0.5 } else { fall + 9.81 * DT };
    }
    let feet = world.body_pose(PLAYER).unwrap().position.y - 0.9;
    assert_near(feet, 1.0, 0.03);
    assert!(at(&world, 3).distance(crate_at) < 0.02, "it bears the character: {}", at(&world, 3));

    // And from the side, at a run.
    world.set_body_pose(PLAYER, Pose::at(Vec3::new(0.0, 0.91, 0.0))).unwrap();
    for _ in 0..60 {
        walk(&mut world, Vec3::new(5.0, 0.0, 0.0));
    }
    let player = world.body_pose(PLAYER).unwrap().position;
    assert_near(player.x + 0.35, at(&world, 3).x - 0.5, 0.03);
    assert!(at(&world, 3).distance(crate_at) < 0.05, "a run alone doesn't throw it: {}", at(&world, 3));
    let hit = world.cast_ray(player, Vec3::X, 5.0, &PROPS).unwrap();
    assert_eq!(hit.target, HitTarget::Body(RigidId(3).body()));
    assert_eq!(RigidId::from_body(RigidId(3).body()), Some(RigidId(3)));
}

/// Its own move will stop at the crate, and the solver, which goes first, doesn't run it in.
#[test]
fn a_character_that_comes_near_a_heavy_crate_leaves_it() {
    for gap in [0.01, 0.05, 0.09] {
        let mut world = on_the_slab();
        world.add_rigid(RigidId(0), &prop(HALF, Vec3::new(0.0, 0.5, 0.0), heavy(), 60.0)).unwrap();
        settle(&mut world);
        let before = world.rigid_body(RigidId(0)).unwrap().state.position;
        add_player(&mut world, Vec3::new(-0.5 - 0.35 - gap, 0.0, 0.0));
        world.set_character(PLAYER, Vec3::X * 6.0).unwrap();
        run(&mut world, 30);
        let moved = (world.rigid_body(RigidId(0)).unwrap().state.position - before).length();
        assert!(moved < 1.0e-3, "{gap}: {moved}");
    }
}

#[test]
fn a_character_kicks_a_light_one_aside_and_is_never_moved_by_it() {
    let mut world = on_the_slab();
    let bucket = prop(Shape::Box { half_extents: Vec3::splat(0.2) }, Vec3::new(2.0, 0.2, 0.05), light(), 3.0);
    world.add_rigid(RigidId(0), &bucket).unwrap();
    settle(&mut world);
    add_player(&mut world, Vec3::ZERO);
    for tick in 1..=120_u8 {
        assert!(!walk(&mut world, Vec3::new(3.0, 0.0, 0.0)), "nothing stops it");
        let player = world.body_pose(PLAYER).unwrap().position;
        assert_near(player.x, 3.0 * DT * f32::from(tick), 1.0e-3);
        assert_eq!((player.y, player.z), (0.91, 0.0));
    }
    let bucket = at(&world, 0);
    assert!(bucket.x > 2.5, "it's kicked: {bucket}");

    // Thrown at one that stands, it bounces off and moves nobody.
    let player = world.body_pose(PLAYER).unwrap();
    world.remove_rigid(RigidId(0));
    let ball = prop(Shape::Sphere { radius: 0.2 }, player.position + Vec3::new(3.0, 0.0, 0.0), light(), 10.0);
    world.add_rigid(RigidId(0), &ball).unwrap();
    world.push_rigid(RigidId(0), Vec3::new(-150.0, 0.0, 0.0), ball.pose.position).unwrap();
    for _ in 0..60 {
        walk(&mut world, Vec3::ZERO);
        assert!(at(&world, 0).x > player.position.x + 0.5, "it doesn't pass: {}", at(&world, 0));
    }
    assert_eq!(world.body_pose(PLAYER), Some(player));
}

/// How far a body's lowest point is over 0.
fn bottom(body: &RigidBody) -> f32 {
    let RigidState { position, rotation, .. } = body.state;
    lowest(&body.desc.parts[0].shape, Pose::new(position.as_vec3(), rotation))
}

/// Walked and run into for 5 m, square on and askew, a light crate slides. Against a capsule, whose round foot touches it
/// over its middle, it turned over and hopped up to 27 cm.
#[test]
fn a_light_crate_is_kicked_along_the_ground() {
    let boxes = [Vec3::splat(0.15), Vec3::splat(0.2), Vec3::splat(0.25), Vec3::new(0.2, 0.1, 0.2)];
    for half_extents in boxes {
        for speed in [2.0, 6.0_f32] {
            for (aside, turn) in [(0.0, 0.0), (0.03, 0.0), (0.05, 0.15), (0.15, 0.3)] {
                let mut world = on_the_slab();
                let mut desc =
                    prop(Shape::Box { half_extents }, Vec3::new(1.5, half_extents.y, aside), light(), 3.0);
                desc.pose.rotation = turned(Vec4::new(0.0, turn, 0.0, 1.0));
                world.add_rigid(RigidId(0), &desc).unwrap();
                settle(&mut world);
                add_player(&mut world, Vec3::ZERO);
                for _ in 0..(6.0 / speed / DT) as u32 {
                    walk(&mut world, Vec3::new(speed, 0.0, 0.0));
                    let body = world.rigid_body(RigidId(0)).unwrap();
                    let (up, lean) = (bottom(body), (body.state.rotation * Vec3::Y).y);
                    assert!(up.abs() < 0.02, "{half_extents} at {speed}, {aside}: {up} m up");
                    assert!(lean > 0.998, "{half_extents} at {speed}, {aside}: it leans to {lean}");
                }
                let player = world.body_pose(PLAYER).unwrap().position;
                let gap = (at(&world, 0) - player).with_y(0.0).length();
                assert!(gap > 0.35 + half_extents.x - 0.02, "{half_extents} at {speed}: {gap} m from it");
            }
        }
    }
}

/// A light cube of 3 kg on the slab. `turn` is the tangent of half its angle about the vertical.
fn add_cube(world: &mut PhysicsWorld, id: u32, half: f32, position: Vec3, turn: f32) {
    let mut desc = prop(Shape::Box { half_extents: Vec3::splat(half) }, position.with_y(half), light(), 3.0);
    desc.pose.rotation = turned(Vec4::new(0.0, turn, 0.0, 1.0));
    world.add_rigid(RigidId(id), &desc).unwrap();
}

/// How high the crate gets while a character walks 5 m along X.
fn hop(world: &mut PhysicsWorld, speed: f32) -> f32 {
    settle(world);
    add_player(world, Vec3::ZERO);
    let steps = (5.0 / speed / DT) as u32;
    (0..steps).fold(0.0, |up, _| {
        walk(world, Vec3::new(speed, 0.0, 0.0));
        up.max(bottom(&world.rigid_bodies()[0]))
    })
}

/// Edge to edge the solver has one point to push at, at any height: it threw a crate of 40 cm 1.2 m up.
#[test]
fn a_light_crate_met_by_the_corner_stays_on_the_ground() {
    for half in [0.2, 0.4] {
        for speed in [2.0, 6.0, 8.0] {
            let up = |start: u8| {
                let mut world = on_the_slab();
                let there = Vec3::X * (1.5 + 0.01 * f32::from(start));
                add_cube(&mut world, 0, half, there, std::f32::consts::SQRT_2 - 1.0);
                hop(&mut world, speed)
            };
            let most = (0..40).map(up).fold(0.0, f32::max);
            assert!(most < 0.01, "{half} at {speed} m/s: {most} m up");
        }
    }
}

/// The solver leaves 2 cm of a prop in a character, and in a box at 8 m/s up to 4.1 cm have been seen.
const LEFT_IN: f32 = 0.045;

/// How far a ball, or a box that stands on one of its sides, reaches into the character, seen from above.
fn inside(world: &PhysicsWorld, id: u32) -> f32 {
    let body = world.rigid_body(RigidId(id)).unwrap();
    let player = world.body_pose(PLAYER).unwrap().position;
    let from = (player - body.state.position.as_vec3()).with_y(0.0);
    let half_extents = match body.desc.parts[0].shape {
        Shape::Box { half_extents } => half_extents,
        Shape::Sphere { radius } => return 0.35 + radius - from.length(),
        Shape::Capsule { .. } => panic!("a ball or a box"),
    };
    let out = ((body.state.rotation.inverse() * from).abs() - half_extents).max(Vec3::ZERO);
    0.35 - out.length()
}

/// A wall with its face at `x`.
fn wall_at(x: f32) -> StaticCollider {
    let wall = StaticShape::Convex(Shape::Box { half_extents: Vec3::new(0.5, 2.0, 20.0) });
    fixed(1, wall, Vec3::new(x + 0.5, 2.0, 0.0), Group::World.mask())
}

/// A wall 8 m long of boxes `wide` across, laid flush from `from` along `along`. `behind` is the way into it.
fn flush_wall(first: u32, from: Vec3, along: Vec3, behind: Vec3, wide: f32) -> Vec<StaticCollider> {
    let half = 0.5 * wide * along + 0.5 * behind + Vec3::Y;
    let shape = StaticShape::Convex(Shape::Box { half_extents: half });
    let boxes = (8.0 / wide) as u8;
    (0..boxes)
        .map(|at| {
            let middle = from + (f32::from(at) + 0.5) * wide * along + 0.5 * behind + Vec3::Y;
            fixed(first + u32::from(at), shape.clone(), middle, Group::World.mask())
        })
        .collect()
}

/// Numbers for a body. The solver goes in an order of them, and what goes wrong in one order may not in the next.
const PLACES: [u32; 4] = [0, 2, 13, 55];

/// A character and a wall both stand fast, and a crate between them was thrown up or left inside the character. It goes
/// along the wall. Up to 9 in 4,000 were still left inside, by the crate's number.
#[test]
fn a_light_crate_against_a_wall_goes_along_it() {
    for speed in [2.0, 8.0] {
        let mut rng = Rng(99);
        let mut most = 0.0_f32;
        for (run, id) in (0..4000).zip(PLACES.into_iter().cycle()) {
            let half = rng.range(0.1, 0.4);
            let mut world = world(vec![slab(), wall_at(1.5 + rng.range(1.5, 2.5) * half)]);
            let across = rng.range(-0.9, 0.9) * (half + 0.35);
            add_cube(&mut world, id, half, Vec3::new(1.5, 0.0, across), rng.range(-1.0, 1.0));
            most = most.max(hop(&mut world, speed));
            let left = inside(&world, id);
            assert!(left < LEFT_IN, "run {run}, number {id}, at {speed} m/s: {left} m in it");
        }
        assert!(most < 0.05, "at {speed} m/s: {most} m up");
    }
}

/// Asked what holds a crate that touches a wall and no more, Jolt's sweep gave the way it was asked about for the wall's
/// normal. So the wall held the crate along itself too, and the character walked over it.
#[test]
fn a_light_crate_that_touches_a_wall_goes_along_it_whichever_way_it_is_met() {
    for id in PLACES {
        for speed in [2.0, 8.0_f32] {
            for step in -6..=6_i8 {
                let way = quat_from_rotation_y(0.15 * f32::from(step)) * Vec3::X;
                for aside in [0.0, 0.1, 0.2] {
                    let mut world = world(vec![slab(), wall_at(0.25)]);
                    add_cube(&mut world, id, 0.25, Vec3::ZERO, 0.0);
                    settle(&mut world);
                    add_player(&mut world, Vec3::Z * aside - way);
                    for _ in 0..(1.0 / speed / DT) as u32 + 60 {
                        walk(&mut world, way * speed);
                    }
                    let left = inside(&world, id);
                    assert!(left < LEFT_IN, "number {id}, {way} at {speed} m/s, {aside}: {left} m in it");
                }
            }
        }
    }
}

/// A wall along X, or across a bay's side, with its face at `z`. `out` is the way it faces.
fn wall_beside(id: u32, z: f32, out: f32) -> StaticCollider {
    let wall = StaticShape::Convex(Shape::Box { half_extents: Vec3::new(20.0, 2.0, 0.5) });
    fixed(id, wall, Vec3::new(0.0, 2.0, z - 0.5 * out), Group::World.mask())
}

/// A crate in a corner goes along one of the walls, past the character, to the nearer side that has room for it. It stayed,
/// and the character covered it. By the next few centimetres alone it swings: what it went out is room to go back.
#[test]
fn a_light_crate_leaves_a_corner_when_a_character_walks_in() {
    // How far the crate is from the wall beside it, how far the character's path is, and how far the crate may be turned.
    for (gap, path, most_turn) in
        [(0.0, 0.4, 0.0), (0.0, 0.36, 0.3), (0.05, 0.36, 0.3), (0.05, 0.9, 0.3), (0.0, 1.3, 0.3)]
    {
        for speed in [2.0, 8.0] {
            let mut rng = Rng(5);
            for (run, id) in (0..100).zip(PLACES.into_iter().cycle()) {
                let half = rng.range(0.1, 0.4);
                let turn = rng.range(-most_turn, most_turn);
                let reach = half * if most_turn == 0.0 { 1.0 } else { 1.4 };
                let mut world = world(vec![slab(), wall_at(1.5 + reach), wall_beside(2, path, -1.0)]);
                add_cube(&mut world, id, half, Vec3::new(1.5, 0.0, path - reach - gap), turn);
                let up = hop(&mut world, speed);
                let left = inside(&world, id);
                assert!(
                    up < 0.05 && left < LEFT_IN,
                    "{gap}, {path}, run {run}, {half} at {speed} m/s: {up} m up, {left} m in it"
                );
            }
        }
    }
}

#[test]
fn a_light_ball_leaves_a_corner_too() {
    for speed in [2.0, 8.0] {
        let mut rng = Rng(5);
        for (run, id) in (0..100).zip(PLACES.into_iter().cycle()) {
            let radius = rng.range(0.1, 0.35);
            let path = rng.range(0.36, 0.9);
            let mut world = world(vec![slab(), wall_at(1.5 + radius), wall_beside(2, path, -1.0)]);
            let place = Vec3::new(1.5, radius, path - radius);
            let ball = prop(Shape::Sphere { radius }, place, light(), 3.0);
            world.add_rigid(RigidId(id), &RigidDesc { spin_damping: 2.0, ..ball }).unwrap();
            let up = hop(&mut world, speed);
            let left = inside(&world, id);
            assert!(up < 0.05 && left < LEFT_IN, "run {run} at {speed} m/s: {up} m up, {left} m in it");
        }
    }
}

/// A kick leaves a prop a few centimetres in a wall. Where that's of boxes laid flush, the buried end of the next one was in
/// the prop's way along the wall, and the character stood in it for good.
#[test]
fn a_light_prop_goes_along_a_wall_of_flush_boxes() {
    let corners = [(2.0, true, false), (1.0, true, false), (0.5, true, false), (1.0, true, true)];
    for (wide, corner, ball) in corners.into_iter().chain([(0.25, false, false), (0.25, false, true)]) {
        for speed in [2.0, 8.0] {
            let mut rng = Rng(5);
            for (run, id) in (0..200).zip(PLACES.into_iter().cycle()) {
                let half = rng.range(0.1, 0.4);
                let turn = rng.range(-1.0, 1.0);
                let reach = if ball { half } else { 1.42 * half };
                let ahead = 1.5 + reach + rng.range(0.0, 0.3);
                let beside = rng.range(0.36, 0.9);
                let from = Vec3::new(ahead, 0.0, -4.0 + rng.range(0.0, wide));
                let mut statics = vec![slab()];
                statics.extend(flush_wall(1, from, Vec3::Z, Vec3::X, wide));
                let across = if corner {
                    let from = Vec3::new(ahead - 4.0 - rng.range(0.0, wide), 0.0, beside);
                    statics.extend(flush_wall(100, from, Vec3::X, Vec3::Z, wide));
                    beside - reach - rng.range(0.0, 0.05)
                } else {
                    rng.range(-0.9, 0.9) * (half + 0.35)
                };
                let mut world = world(statics);
                if ball {
                    let place = Vec3::new(1.5, half, across);
                    let desc = prop(Shape::Sphere { radius: half }, place, light(), 3.0);
                    world.add_rigid(RigidId(id), &RigidDesc { spin_damping: 2.0, ..desc }).unwrap();
                } else {
                    add_cube(&mut world, id, half, Vec3::new(1.5, 0.0, across), turn);
                }
                let up = hop(&mut world, speed);
                let left = inside(&world, id);
                assert!(
                    up < 0.05 && left < LEFT_IN,
                    "{wide} m, run {run}, {half} at {speed} m/s: {up} m up, {left} m in it"
                );
            }
        }
    }
}

/// A crate as wide as a corridor of flush boxes is always a little in one wall or the other, and so in the way of the next
/// box's end. It's pushed along all the same.
#[test]
fn a_light_crate_goes_along_a_corridor_of_flush_boxes() {
    let mut rng = Rng(5);
    for (run, id) in (0..100).zip(PLACES.into_iter().cycle()) {
        let half = rng.range(0.36, 0.5);
        let from = 1.0 + rng.range(0.0, 0.5);
        let mut statics = vec![slab()];
        for part in 0..3_u8 {
            let (from, first) = (Vec3::X * (from + 8.0 * f32::from(part)), 40 * u32::from(part));
            statics.extend(flush_wall(1 + first, from + Vec3::Z * half, Vec3::X, Vec3::Z, 0.5));
            let from = from - Vec3::Z * (half + 1.0);
            statics.extend(flush_wall(21 + first, from, Vec3::X, Vec3::Z, 0.5));
        }
        let mut world = world(statics);
        add_cube(&mut world, id, half, Vec3::new(from + 1.0, 0.0, 0.0), 0.0);
        settle(&mut world);
        add_player(&mut world, Vec3::ZERO);
        let mut up = 0.0_f32;
        for _ in 0..(16.0 / 2.0 / DT) as u32 {
            walk(&mut world, Vec3::X * 2.0);
            up = up.max(bottom(&world.rigid_bodies()[0]));
        }
        let ahead = at(&world, id).x - world.body_pose(PLAYER).unwrap().position.x;
        assert!(up < 0.05 && ahead > half, "run {run}, {half}: {up} m up, {ahead} m ahead");
    }
}

/// One that's shut in on every side is walked through. One wider than the character, as here, is behind it a second later. A
/// smaller one can stay in the character for as long as that stands at the wall.
#[test]
fn a_light_crate_with_nowhere_to_go_ends_up_behind_the_character() {
    for speed in [2.0, 8.0_f32] {
        for room in [0.0, 0.02, 0.1, 0.3] {
            let mut rng = Rng(5);
            for (run, id) in (0..40).zip(PLACES.into_iter().cycle()) {
                let half = rng.range(0.36, 0.4);
                let side = half + room;
                let mut world = world(vec![
                    slab(),
                    wall_at(1.5 + half),
                    wall_beside(2, side, -1.0),
                    wall_beside(3, -side, 1.0),
                ]);
                add_cube(&mut world, id, half, Vec3::new(1.5, 0.0, rng.range(-room, room)), 0.0);
                settle(&mut world);
                add_player(&mut world, Vec3::ZERO);
                for _ in 0..(1.5 / speed / DT) as u32 + 60 {
                    walk(&mut world, Vec3::X * speed);
                }
                let (left, up) = (inside(&world, id), bottom(&world.rigid_bodies()[0]));
                assert!(
                    left < LEFT_IN && up < 0.05,
                    "{room}, run {run}, {half} at {speed} m/s: {left} m in it, {up} m up"
                );
            }
        }
    }
}

/// A barrel on its side trips over a kerb of 10 cm, and rises no higher than the speed it's kicked at is worth. The solver
/// threw one 3.6 m up at 6 m/s, which is worth 1.8.
#[test]
fn a_light_barrel_is_kicked_over_a_kerb_and_not_thrown() {
    let mut rng = Rng(5);
    for speed in [2.0, 4.0, 6.0_f32] {
        let mut most = 0.0_f32;
        for _ in 0..200 {
            let radius = rng.range(0.1, 0.4);
            let kerb = Shape::Box { half_extents: Vec3::new(0.5, 0.1, 20.0) };
            let middle = Vec3::new(2.0 + rng.range(1.5, 2.5) * radius, 0.0, 0.0);
            let kerb = fixed(1, StaticShape::Convex(kerb), middle, Group::World.mask());
            let mut world = world(vec![slab(), kerb]);
            let shape = Shape::Capsule { half_height: radius * rng.range(0.3, 1.5), radius };
            let across = rng.range(-0.9, 0.9) * (radius + 0.35);
            let mut desc = prop(shape, Vec3::new(1.5, radius, across), light(), 3.0);
            desc.pose.rotation =
                turned(Vec4::new(0.0, rng.range(-1.0, 1.0), 0.0, 1.0)) * turned(Vec4::X + Vec4::W);
            world.add_rigid(RigidId(0), &desc).unwrap();
            run(&mut world, 30);
            add_player(&mut world, Vec3::ZERO);
            for _ in 0..(5.0 / speed / DT) as u32 {
                walk(&mut world, Vec3::X * speed);
                most = most.max(bottom(world.rigid_body(RigidId(0)).unwrap()));
            }
        }
        assert!(
            most < speed * speed / (2.0 * sapphire_physics::rigid::GRAVITY),
            "at {speed} m/s: {most} m up"
        );
    }
}

/// Jolt tells of a crate up to 2 cm before it's touched. One at a wall that was only walked past was taken 1.8 m along.
#[test]
fn a_light_crate_at_a_wall_is_left_by_who_walks_past_it() {
    for speed in [2.0, 4.0, 8.0] {
        for gap in [0.019, 0.001] {
            let half = 0.3;
            let wall = Shape::Box { half_extents: Vec3::new(0.5, 2.0, 20.0) };
            let wall = fixed(1, StaticShape::Convex(wall), Vec3::new(1.5, 2.0, 0.0), Group::World.mask());
            let mut world = world(vec![slab(), wall]);
            add_cube(&mut world, 0, half, Vec3::X * (0.999 - half), 0.0);
            settle(&mut world);
            let was = at(&world, 0);
            add_player(&mut world, Vec3::new(0.999 - 2.0 * half - 0.35 - gap, 0.0, -1.5));
            for _ in 0..(3.0 / speed / DT) as u32 {
                walk(&mut world, Vec3::Z * speed);
            }
            let went = (at(&world, 0) - was).length();
            assert!(went < 0.02, "{went} m, passed at {speed} m/s and {gap} m off");
        }
    }
}

/// The first of two gives way until the other can't, and was thrown up to 1.7 m up between them and the character.
#[test]
fn light_crates_in_a_row_at_a_wall_go_along_it() {
    let mut rng = Rng(5);
    for speed in [2.0, 4.0] {
        let mut most = 0.0_f32;
        for _ in 0..200 {
            let wall = Shape::Box { half_extents: Vec3::new(0.5, 2.0, 20.0) };
            let wall = fixed(1, StaticShape::Convex(wall), Vec3::new(4.5, 2.0, 0.0), Group::World.mask());
            let mut world = world(vec![slab(), wall]);
            let mut from = 4.0;
            for id in [1, 0] {
                let half = rng.range(0.1, 0.4);
                from -= 1.45 * half + rng.range(0.0, 0.2);
                let shape = Shape::Box { half_extents: Vec3::new(half, 0.4 * half, half) };
                let place = Vec3::new(from, 0.4 * half, rng.range(-0.1, 0.1));
                let mut desc = prop(shape, place, light(), 3.0);
                desc.pose.rotation = turned(Vec4::new(0.0, rng.range(-0.4, 0.4), 0.0, 1.0));
                world.add_rigid(RigidId(id), &desc).unwrap();
                from -= 1.45 * half;
            }
            settle(&mut world);
            add_player(&mut world, Vec3::X * (from - 0.6));
            for _ in 0..(5.0 / speed / DT) as u32 {
                walk(&mut world, Vec3::X * speed);
                most = world.rigid_bodies().iter().map(bottom).fold(most, f32::max);
            }
        }
        assert!(most < 0.1, "at {speed} m/s: {most} m up");
    }
}

/// A crate that's pushed at one shoves it along if that's the lighter. The cylinder doesn't slow for what weighs more: it
/// drove the crate up on that, so it goes past.
#[test]
fn a_light_crate_shoves_a_lighter_one_along_and_goes_past_a_heavier() {
    for speed in [2.0, 4.0, 8.0] {
        for (ahead, along) in [(2.0, true), (4.9, true), (5.0, false), (12.0, false)] {
            let mut world = on_the_slab();
            for (id, x, mass) in [(0, 1.0, 5.0), (1, 1.65, ahead)] {
                let shape = Shape::Box { half_extents: Vec3::splat(0.3) };
                world.add_rigid(RigidId(id), &prop(shape, Vec3::new(x, 0.3, 0.02), light(), mass)).unwrap();
            }
            settle(&mut world);
            add_player(&mut world, Vec3::ZERO);
            let mut most = 0.0_f32;
            for _ in 0..(3.0 / speed / DT) as u32 {
                walk(&mut world, Vec3::X * speed);
                most = world.rigid_bodies().iter().map(bottom).fold(most, f32::max);
            }
            let (first, player) = (at(&world, 0), world.body_pose(PLAYER).unwrap().position);
            let before = first.x > player.x + 0.3 && first.z.abs() < 0.3;
            assert!(before == along && most < 0.1, "at {speed} m/s, {ahead} kg: {first}, {most} m up");
        }
    }
}

/// The search for what holds a row reaches the wall behind a long one. Past it a crate was thrown up to 10 m up. Where the
/// first shoved the others along whatever they weighed, one went 2.6 m up at 8 m/s.
#[test]
fn a_long_row_of_light_crates_at_a_wall_isnt_thrown() {
    let mut rng = Rng(5);
    for speed in [2.0, 4.0, 8.0] {
        let mut most = 0.0_f32;
        for _ in 0..200 {
            let wall = Shape::Box { half_extents: Vec3::new(0.5, 2.0, 20.0) };
            let wall = fixed(1, StaticShape::Convex(wall), Vec3::new(30.5, 2.0, 0.0), Group::World.mask());
            let mut world = world(vec![slab(), wall]);
            let mut from = 30.0;
            for id in 0..12 {
                let half = rng.range(0.1, 0.4);
                from -= 1.1 * half + rng.range(0.0, 0.1);
                let shape = Shape::Box { half_extents: Vec3::splat(half) };
                let place = Vec3::new(from, half, rng.range(-0.1, 0.1));
                let mut desc = prop(shape, place, light(), rng.range(2.0, 8.0));
                desc.pose.rotation = turned(Vec4::new(0.0, rng.range(-0.05, 0.05), 0.0, 1.0));
                world.add_rigid(RigidId(id), &desc).unwrap();
                from -= 1.1 * half;
            }
            settle(&mut world);
            add_player(&mut world, Vec3::X * (from - 0.6));
            for _ in 0..((30.0 - from) / speed / DT) as u32 {
                walk(&mut world, Vec3::X * speed);
                most = world.rigid_bodies().iter().map(bottom).fold(most, f32::max);
            }
        }
        assert!(most < 0.3, "at {speed} m/s: {most} m up");
    }
}

/// Crates in a row at a wall, `up` over the ground, and where the row begins.
fn crates_at_a_wall(rng: &mut Rng, count: u32, up: f32) -> (PhysicsWorld, f32) {
    let mut world = world(vec![slab(), wall_at(20.0)]);
    let mut from = 20.0;
    for id in 0..count {
        let half = rng.range(0.1, 0.4);
        from -= 1.1 * half + rng.range(0.0, 0.1);
        let place = Vec3::new(from, half + up, rng.range(-0.1, 0.1));
        let mut desc =
            prop(Shape::Box { half_extents: Vec3::splat(half) }, place, light(), rng.range(2.0, 8.0));
        desc.pose.rotation = turned(Vec4::new(0.0, rng.range(-0.05, 0.05), 0.0, 1.0));
        world.add_rigid(RigidId(id), &desc).unwrap();
        from -= 1.1 * half;
    }
    (world, from)
}

/// Twenty props in a heap at a wall.
fn heap(rng: &mut Rng) -> PhysicsWorld {
    let mut world = world(vec![slab(), wall_at(20.0)]);
    for id in 0..20_u8 {
        let half = rng.range(0.1, 0.4);
        let shape = match id % 3 {
            0 => Shape::Box { half_extents: Vec3::splat(half) },
            1 => Shape::Capsule { half_height: 0.8 * half, radius: 0.7 * half },
            _ => Shape::Sphere { radius: 0.9 * half },
        };
        let [x, y, z] = [id % 7 / 2, id / 7, id % 7 % 2].map(f32::from);
        let place = Vec3::new(19.5 - 0.62 * x, 0.45 + 0.9 * y, 0.75 * z - 0.6);
        let near = Vec3::new(rng.range(-0.05, 0.05), 0.0, rng.range(-0.05, 0.05));
        let mut desc = prop(shape, place + near, light(), rng.range(2.0, 8.0));
        desc.pose.rotation = turned(Vec4::new(0.0, rng.range(-1.0, 1.0), 0.0, 1.0));
        desc.spin_damping = 1.0;
        world.add_rigid(RigidId(id.into()), &desc).unwrap();
    }
    run(&mut world, 180);
    world
}

/// Step after step the cylinder drove one of a pile further up, as fast as it goes itself: 1.3 m here.
#[test]
fn a_heap_at_a_wall_isnt_thrown() {
    let mut rng = Rng(5);
    let mut most = 0.0_f32;
    for _ in 0..100 {
        let mut world = heap(&mut rng);
        let before: Vec<f32> = world.rigid_bodies().iter().map(|body| body.state.position.y as f32).collect();
        add_player(&mut world, Vec3::X * 15.0);
        for _ in 0..(5.0 / 8.0 / DT) as u32 + 60 {
            walk(&mut world, Vec3::X * 8.0);
            let now = world.rigid_bodies().iter().map(|body| body.state.position.y as f32);
            most = now.zip(&before).map(|(now, before)| now - before).fold(most, f32::max);
        }
    }
    assert!(most < 0.8, "{most} m up");
}

/// Heavier ones stop a prop only until the character is over its middle. After that it can't go past, and it was waded
/// through for up to a quarter of a second.
#[test]
fn a_heap_is_waded_through_quickly() {
    let mut rng = Rng(5);
    let mut longest = 0;
    for _ in 0..100 {
        let mut world = heap(&mut rng);
        add_player(&mut world, Vec3::X * 15.0);
        let mut stay = [0; 20];
        for _ in 0..(5.0 / 2.0 / DT) as u32 {
            walk(&mut world, Vec3::X * 2.0);
            let player = world.body_pose(PLAYER).unwrap().position;
            for (body, stay) in world.rigid_bodies().iter().zip(&mut stay) {
                let off = (body.state.position.as_vec3() - player).with_y(0.0).length();
                let within = off < 0.35 && body.state.position.y < 1.8;
                *stay = if within { *stay + 1 } else { 0 };
                longest = longest.max(*stay);
            }
        }
    }
    assert!(longest < 8, "{longest} steps on end");
}

/// What goes up a ramp keeps its speed. Held at 1 m/s where it's shoved onto one, half the balls came less than 50 cm over its
/// top.
#[test]
fn a_ball_flies_off_the_top_of_a_ramp() {
    let mut rng = Rng(5);
    let mut highs = Vec::new();
    for _ in 0..60 {
        let long = rng.range(0.7, 2.0);
        let turn = quat_from_rotation_z(40.0_f32.to_radians());
        let top = 2.0 * long * (turn * Vec3::X).y;
        let half_extents = Vec3::new(long, 0.5, 5.0);
        let middle = Vec3::X * 4.0 - turn * Vec3::new(-long, 0.5, 0.0);
        let mut ramp =
            fixed(1, StaticShape::Convex(Shape::Box { half_extents }), middle, Group::World.mask());
        ramp.pose.rotation = turn;
        let mut world = world(vec![slab(), ramp]);
        let radius = rng.range(0.1, 0.35);
        let from = 4.0 - rng.range(0.0, 1.0) - radius;
        let place = Vec3::new(from, radius, rng.range(-0.05, 0.05));
        world.add_rigid(RigidId(0), &prop(Shape::Sphere { radius }, place, light(), 3.0)).unwrap();
        settle(&mut world);
        add_player(&mut world, Vec3::X * (from - radius - 0.6));
        let (mut fall, mut high) = (0.0, 0.0_f32);
        for _ in 0..90 {
            let before = world.body_pose(PLAYER).unwrap().position.y;
            fall -= 20.0 * DT;
            walk(&mut world, Vec3::new(8.0, fall, 0.0));
            if world.body_pose(PLAYER).unwrap().position.y - before > 0.5 * fall * DT {
                fall = 0.0;
            }
            high = high.max(at(&world, 0).y - top);
        }
        highs.push(high);
    }
    highs.sort_by(f32::total_cmp);
    assert!(highs[30] > 0.8, "half of them came no more than {} m over the top", highs[30]);
}

/// Nor is it by who comes down on it, or by whom it comes down on. A crate went 2.7 m up from under the others that fell.
#[test]
fn a_row_at_a_wall_isnt_thrown_by_what_falls() {
    let mut rng = Rng(5);
    for (falls, up, limit) in [("the character", 0.0, 0.1), ("the row", 2.2, 0.5)] {
        let mut most = 0.0_f32;
        for run in 0..200 {
            let (mut world, from) = crates_at_a_wall(&mut rng, 5 + run % 8, up);
            let mut fall = 0.0;
            if up == 0.0 {
                settle(&mut world);
                add_player(&mut world, Vec3::new(rng.range(from, 20.0), 2.6, rng.range(-0.3, 0.3)));
            } else {
                add_player(&mut world, Vec3::X * (from - 1.3));
            }
            let along = if up == 0.0 { rng.range(-3.0, 3.0) } else { 8.0 };
            let before: Vec<f32> =
                world.rigid_bodies().iter().map(|body| body.state.position.y as f32).collect();
            for _ in 0..90 {
                fall -= 20.0 * DT;
                if walk(&mut world, Vec3::new(along, fall, 0.0))
                    && world.body_pose(PLAYER).unwrap().position.y < 1.0
                {
                    fall = 0.0;
                }
                let now = world.rigid_bodies().iter().map(|body| body.state.position.y as f32);
                most = now.zip(&before).map(|(now, before)| now - before).fold(most, f32::max);
            }
        }
        assert!(most < limit, "{falls} fell: {most} m up");
    }
}

/// What a blow gives a crate is its own, whatever the character does in the same step.
#[test]
fn a_blow_throws_a_crate_that_is_pushed_in_the_same_step() {
    for hit in [0, 1] {
        for blow in [Vec3::Y * 6.0, Vec3::new(3.0, 6.0, 0.0), Vec3::new(-3.0, 6.0, 1.0)] {
            let mut world = on_the_slab();
            for (id, x, mass) in [(0, 1.0, 5.0), (1, 1.61, 3.0)] {
                let shape = Shape::Box { half_extents: Vec3::splat(0.3) };
                world.add_rigid(RigidId(id), &prop(shape, Vec3::new(x, 0.3, 0.0), light(), mass)).unwrap();
            }
            settle(&mut world);
            add_player(&mut world, Vec3::ZERO);
            for _ in 0..20 {
                walk(&mut world, Vec3::X * 4.0);
            }
            let before = at(&world, hit);
            let mass = world.rigid_body(RigidId(hit)).unwrap().desc.mass;
            world.push_rigid(RigidId(hit), blow * mass, before).unwrap();
            walk(&mut world, Vec3::X * 4.0);
            let after = world.rigid_body(RigidId(hit)).unwrap().state.velocity;
            let mut most = 0.0_f32;
            for _ in 0..60 {
                walk(&mut world, Vec3::X * 4.0);
                most = most.max(at(&world, hit).y - before.y);
            }
            assert!(after.y > 4.0 && most > 0.9, "{hit}, {blow}: {after}, {most} m up");
        }
    }
}

/// Neither of two characters gives way to the other's crate. It goes aside from between them, where it was pressed right into
/// the one behind it.
#[test]
fn a_light_crate_between_two_characters_goes_aside() {
    let other = BodyId(2);
    let mut rng = Rng(5);
    for speed in [2.0, 8.0] {
        for run in 0..100 {
            let half = rng.range(0.1, 0.4);
            let mut world = on_the_slab();
            add_cube(&mut world, 0, half, Vec3::X * 1.5, rng.range(-0.05, 0.05));
            let behind = Vec3::X * (1.5 + 1.03 * half + 0.36);
            world.add_body(BodyDesc { id: other, ..walker(behind) }).unwrap();
            world.set_character(other, Vec3::ZERO).unwrap();
            settle(&mut world);
            add_player(&mut world, Vec3::ZERO);
            for _ in 0..(3.0 / speed / DT) as u32 {
                walk(&mut world, Vec3::X * speed);
                let gap = (at(&world, 0) - world.body_pose(other).unwrap().position).with_y(0.0).length();
                assert!(gap > half + 0.33, "run {run} at {speed} m/s: {half} is {gap} m from them");
            }
        }
    }
}

/// A character stops at a heavy crate, and can't move it by way of a light one: it went off at up to 9 m/s.
#[test]
fn a_light_crate_against_a_heavy_one_doesnt_push_it() {
    let mut rng = Rng(5);
    for speed in [2.0, 8.0] {
        for run in 0..100 {
            let mut world = on_the_slab();
            let half = rng.range(0.1, 0.4);
            let heavy = prop(HALF, Vec3::new(2.0 + rng.range(1.5, 2.5) * half, 0.5, 0.0), heavy(), 300.0);
            world.add_rigid(RigidId(1), &heavy).unwrap();
            let across = rng.range(-0.5, 0.5) * (half + 0.35);
            add_cube(&mut world, 0, half, Vec3::new(1.5, 0.0, across), rng.range(-1.0, 1.0));
            let up = hop(&mut world, speed);
            let moved = (at(&world, 1) - heavy.pose.position).length();
            assert!(up < 0.05 && moved < 0.05, "run {run} at {speed} m/s: {up} m up, and {moved} m on");
        }
    }
}

/// Come down on, a light crate goes aside, and neither into the ground nor off at speed.
#[test]
fn a_light_crate_underfoot_goes_aside() {
    for fall in [2.0, 10.0_f32] {
        for aside in [0.0, 0.1, 0.2, 0.35] {
            let mut world = on_the_slab();
            let shape = Shape::Box { half_extents: Vec3::splat(0.2) };
            world.add_rigid(RigidId(0), &prop(shape, Vec3::new(0.0, 0.2, 0.0), light(), 3.0)).unwrap();
            settle(&mut world);
            add_player(&mut world, Vec3::new(aside, 1.4, 0.0));
            for _ in 0..120 {
                walk(&mut world, Vec3::NEG_Y * fall);
                let body = world.rigid_body(RigidId(0)).unwrap();
                assert!(bottom(body).abs() < 0.02, "at {fall}, {aside}: {} m up", bottom(body));
                assert!(body.state.velocity.length() < 2.0, "at {fall}, {aside}: {}", body.state.velocity);
            }
            let player = world.body_pose(PLAYER).unwrap().position;
            let gap = (at(&world, 0) - player).with_y(0.0).length();
            assert!(gap > 0.5, "at {fall}, {aside}: {gap} m from it");
        }
    }
}

/// Come down on by its edge, a heavy one stays: a cylinder's foot would be in it, and threw it aside at 3 m/s.
#[test]
fn a_character_slides_off_the_edge_of_a_heavy_crate_and_leaves_it() {
    for fall in [2.0, 10.0_f32] {
        for past in [0.0, 0.1, 0.15, 0.25, 0.3] {
            let mut world = on_the_slab();
            world.add_rigid(RigidId(0), &prop(HALF, Vec3::new(0.0, 0.5, 0.0), heavy(), 60.0)).unwrap();
            settle(&mut world);
            let before = at(&world, 0);
            add_player(&mut world, Vec3::new(0.5 + past, 2.0, 0.05));
            for _ in 0..120 {
                walk(&mut world, Vec3::NEG_Y * fall);
            }
            assert!(at(&world, 0).distance(before) < 0.002, "at {fall}, {past}: {}", at(&world, 0));
        }
    }
}

#[test]
fn a_crate_dropped_on_a_character_slides_off_or_rests() {
    for (shift, lean) in [(0.0, 0.0), (0.2, 0.0), (0.05, 0.3), (0.4, 0.7)] {
        let mut world = on_the_slab();
        add_player(&mut world, Vec3::ZERO);
        let mut desc = a_crate(Vec3::new(shift, 4.0, 0.03));
        desc.pose.rotation = turned(Vec4::new(lean, 0.0, 0.0, 1.0));
        world.add_rigid(RigidId(0), &desc).unwrap();
        for _ in 0..1200 {
            walk(&mut world, Vec3::ZERO);
            let speed = world.rigid_body(RigidId(0)).unwrap().state.velocity.length();
            assert!(speed < 12.0, "it's thrown off at {speed} m/s");
        }
        let body = world.rigid_body(RigidId(0)).unwrap();
        assert!(!body.state.awake, "{:?}", body.state);
        assert!(body.state.position.y > 0.4 && body.state.position.length() < 4.0, "{:?}", body.state);
    }
}

#[test]
fn props_stand_on_what_the_groups_let_them() {
    let shelf =
        |id, x, memberships| fixed(id, StaticShape::Convex(HALF), Vec3::new(x, -0.5, 0.0), memberships);
    let mut world = world(vec![
        shelf(0, 0.0, Group::World | Group::Ice),
        shelf(1, 5.0, Group::World | Group::Climbable),
        shelf(2, 10.0, Group::CharacterBlocker.mask()),
        shelf(3, 15.0, Group::CameraBlocker.mask()),
    ]);
    for (id, x) in (0..).zip([0.0, 5.0, 10.0, 15.0]) {
        world.add_rigid(RigidId(id), &a_crate(Vec3::new(x, 0.6, 0.0))).unwrap();
    }
    run(&mut world, 120);
    assert_near(at(&world, 0).y, 0.5, 0.03);
    assert_near(at(&world, 1).y, 0.5, 0.03);
    assert!(at(&world, 2).y < -5.0 && at(&world, 3).y < -5.0, "it isn't stopped by what only others meet");
}

/// A query meets a prop where it is by now, if it asks for props, and in the order of the IDs.
#[test]
fn a_query_opts_in() {
    let mut world = on_the_slab();
    world.add_rigid(RigidId(1), &a_crate(Vec3::new(0.0, 3.0, 0.0))).unwrap();
    world.add_rigid(RigidId(0), &a_crate(Vec3::new(0.0, 5.0, 0.0))).unwrap();
    add_player(&mut world, Vec3::new(0.0, 6.0, 0.0));
    let hurtbox = BodyDesc {
        id: BodyId(1 << 31),
        shape: HALF,
        pose: Pose::at(Vec3::new(0.0, 9.0, 0.0)),
        groups: CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE),
    };
    world.add_body(hurtbox).unwrap();
    settle(&mut world);
    let from = Vec3::new(0.0, 1.9, -5.0);
    let through = |filter| world.cast_ray(from, Vec3::Z, 10.0, &filter).map(|hit| hit.target);
    assert_eq!(through(PROPS), Some(HitTarget::Body(RigidId(0).body())));
    assert_eq!(through(PROPS.excluding(RigidId(0).body())), None);
    assert_eq!(through(QueryFilter::new(Group::World | Group::Character | Group::Hurtbox)), None);

    let mut found = [HitTarget::Static(ColliderId(9)); 8];
    let all = Shape::Box { half_extents: Vec3::splat(12.0) };
    let everything = QueryFilter::new(GroupMask::ALL);
    let overlaps = world.overlap(&all, Pose::IDENTITY, &everything, &mut found);
    let bodies = [PLAYER, RigidId(0).body(), RigidId(1).body(), hurtbox.id].map(HitTarget::Body);
    assert_eq!((overlaps.found, found[0]), (5, HitTarget::Static(ColliderId(0))));
    assert_eq!(found[1..5], bodies);
    assert_eq!(world.body_shape(RigidId(0).body()), Some(HALF));
    assert_eq!(world.body_groups(RigidId(0).body()), Some(heavy()));
    assert_eq!(world.body_pose(RigidId(0).body()).unwrap().position, at(&world, 0));
    assert_eq!(world.bodies().len(), 2, "rigid ones are apart");

    // The mover and the setters are for the kinematic ones.
    let id = RigidId(0).body();
    let refused = world.move_and_collide(id, Vec3::X, &MoveOptions::default());
    assert!(matches!(refused, Err(WorldError::UnknownBody(_))));
    assert!(matches!(world.set_body_pose(id, Pose::IDENTITY), Err(WorldError::UnknownBody(_))));
    assert!(!world.remove_body(id));
    let taken = world.add_body(BodyDesc { id, ..hurtbox });
    assert!(matches!(taken, Err(WorldError::ReservedBody(_))));
}

/// Two zones, each with its own bodies, change places and change back.
#[test]
fn rigid_bodies_go_with_the_statics_they_lie_on() {
    let mut here = on_the_slab();
    let mut there = world(vec![field(-3.0)]);
    let plain_zone = PhysicsWorld::new(vec![slab()], 0).unwrap();
    here.add_rigid(RigidId(0), &a_crate(Vec3::new(0.0, 0.6, 0.0))).unwrap();
    there.add_rigid(RigidId(5), &a_crate(Vec3::new(0.0, -2.4, 0.0))).unwrap();
    add_player(&mut here, Vec3::new(3.0, 0.0, 0.0));
    here.set_character(PLAYER, Vec3::ZERO).unwrap();
    settle(&mut here);
    settle(&mut there);
    let first = here.rigid_bodies().to_vec();
    let second = there.rigid_bodies().to_vec();

    here.swap_statics(&mut there);
    assert_eq!(here.rigid_bodies(), second);
    assert_eq!(there.rigid_bodies(), first);
    run(&mut here, 100);
    assert_eq!(here.rigid_bodies(), second, "it still sleeps on its own ground");
    assert_near(at(&here, 5).y, -2.5, 0.03);
    // The character left the other world's solver with the change: a crate put in where it stood falls to the ground.
    there.add_rigid(RigidId(1), &a_crate(Vec3::new(3.0, 1.0, 0.0))).unwrap();
    settle(&mut there);
    assert_near(at(&there, 1).y, 0.5, 0.03);
    assert!(there.remove_rigid(RigidId(1)));

    here.swap_statics(&mut there);
    assert_eq!(here.rigid_bodies(), first);
    here.push_rigid(RigidId(0), Vec3::new(400.0, 0.0, 0.0), at(&here, 0)).unwrap();
    settle(&mut here);
    assert!(at(&here, 0).x > 0.1);
    assert_near(at(&here, 0).y, 0.5, 0.03);

    // A zone without room for any.
    let mut plain_zone = plain_zone;
    here.swap_statics(&mut plain_zone);
    assert!(here.rigid_bodies().is_empty());
    assert!(matches!(here.set_character(PLAYER, Vec3::ZERO), Err(WorldError::NoRigidBodies)));
    here.step(DT).unwrap();
}

#[test]
fn a_field_edited_under_a_sleeping_stack_wakes_it() {
    let mut world = world(vec![field(0.0)]);
    for level in 0..3_u8 {
        let place = Vec3::new(0.3, 0.51 + 1.01 * f32::from(level), 0.4);
        world.add_rigid(RigidId(level.into()), &a_crate(place)).unwrap();
    }
    settle(&mut world);
    world.replace_height_field(ColliderId(0), plain(-0.5)).unwrap();
    assert!(world.rigid_body(RigidId(0)).unwrap().state.awake);
    settle(&mut world);
    for level in 0..3_u8 {
        assert_near(at(&world, level.into()).y, f32::from(level), 0.05);
    }
    // Raised, it pushes them up, and one refused leaves them asleep.
    let mut bad = plain(0.0);
    bad.spacing = f32::NAN;
    assert!(world.replace_height_field(ColliderId(0), bad).is_err());
    assert_eq!(awake(&world), 0);
    world.replace_height_field(ColliderId(0), plain(-0.3)).unwrap();
    settle(&mut world);
    assert_near(at(&world, 0).y, 0.2, 0.05);
    // Another holder of the statics still has the ones it had.
    let copy = world.statics_copy();
    world.replace_height_field(ColliderId(0), plain(-0.4)).unwrap();
    assert_ne!(copy.statics_digest(), world.statics_digest());
}

#[test]
fn one_too_many_is_refused_and_changes_nothing() {
    let limits = RigidLimits { bodies: 2, characters: 1, ..LIMITS };
    let mut world = PhysicsWorld::new(vec![slab()], 8).unwrap().with_rigid_bodies(&limits).unwrap();
    let good = a_crate(Vec3::new(0.0, 0.5, 0.0));
    good.check(RigidId(1)).unwrap();
    world.add_rigid(RigidId(1), &good).unwrap();
    add_player(&mut world, Vec3::new(5.0, 0.0, 0.0));
    let another = BodyDesc { id: BodyId(2), ..world.bodies().next().unwrap() };
    world.add_body(BodyDesc { pose: Pose::at(Vec3::new(9.0, 1.0, 0.0)), ..another }).unwrap();
    world.set_character(PLAYER, Vec3::ZERO).unwrap();
    let before = bytes(&world);

    assert!(matches!(
        world.add_rigid(RigidId(2), &good),
        Err(WorldError::TooManyRigidBodies { capacity: 2 })
    ));
    assert!(matches!(world.add_rigid(RigidId(1), &good), Err(WorldError::DuplicateBody(_))));
    for bad in [
        RigidDesc { mass: 0.0, ..good },
        RigidDesc { mass: f32::NAN, ..good },
        RigidDesc { mass: 0.09, ..good },
        RigidDesc { friction: -1.0, ..good },
        RigidDesc { restitution: 1.5, ..good },
        RigidDesc { damping: f32::INFINITY, ..good },
        RigidDesc { spin_damping: -0.1, ..good },
        RigidDesc { parts: Shape::Sphere { radius: 0.0 }.into(), ..good },
        RigidDesc { parts: Shape::Sphere { radius: 100.1 }.into(), ..good },
        RigidDesc { parts: Shape::Box { half_extents: Vec3::splat(0.001) }.into(), mass: 0.1, ..good },
        RigidDesc { pose: Pose::at(Vec3::splat(f32::NAN)), ..good },
        RigidDesc { pose: Pose::new(Vec3::ZERO, Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)), ..good },
    ] {
        assert!(matches!(bad.check(RigidId(0)), Err(WorldError::InvalidRigidBody(RigidId(0)))), "{bad:?}");
        let refused = world.add_rigid(RigidId(0), &bad);
        assert!(matches!(refused, Err(WorldError::InvalidRigidBody(RigidId(0)))), "{bad:?}: {refused:?}");
    }
    let push = world.push_rigid(RigidId(1), Vec3::splat(f32::NAN), Vec3::ZERO);
    assert!(matches!(push, Err(WorldError::InvalidPush(_))));
    let push = world.push_rigid(RigidId(0), Vec3::X, Vec3::ZERO);
    assert!(matches!(push, Err(WorldError::UnknownBody(_))));
    assert!(!world.remove_rigid(RigidId(0)));
    let second = world.set_character(BodyId(2), Vec3::ZERO);
    assert!(matches!(second, Err(WorldError::TooManyCharacters { capacity: 1 })));
    assert!(matches!(world.set_character(BodyId(7), Vec3::ZERO), Err(WorldError::UnknownBody(_))));
    assert!(matches!(world.set_character(PLAYER, Vec3::X * 501.0), Err(WorldError::InvalidBody(_))));
    for seconds in [-DT, 1.0e-6, 0.2, f32::NAN, f32::INFINITY] {
        assert!(matches!(world.step(seconds), Err(WorldError::InvalidStep(_))), "{seconds}");
    }
    world.step(0.0).unwrap();
    assert_eq!(bytes(&world), before);
    world.step(DT).unwrap();
    assert_ne!(bytes(&world), before);

    for bad in [
        RigidLimits { bodies: 0, ..LIMITS },
        RigidLimits { bodies: MAX_RIGID_BODIES + 1, ..LIMITS },
        RigidLimits { characters: 32_768, ..LIMITS },
        RigidLimits { bodies: u32::MAX, characters: u32::MAX, ..LIMITS },
        RigidLimits { pairs: 3, ..LIMITS },
        RigidLimits { contacts: 200_000, ..LIMITS },
    ] {
        let refused = PhysicsWorld::new(vec![slab()], 0).unwrap().with_rigid_bodies(&bad);
        assert!(matches!(refused, Err(WorldError::InvalidRigidLimits(_))), "{bad:?}");
    }
    let mut none = PhysicsWorld::new(vec![slab()], 0).unwrap();
    assert!(matches!(none.add_rigid(RigidId(0), &good), Err(WorldError::NoRigidBodies)));
}

#[test]
fn a_world_says_what_room_it_has() {
    let mut world = PhysicsWorld::new(vec![slab()], 4).unwrap();
    assert_eq!(world.rigid_limits(), None);
    let limits = RigidLimits { bodies: 2, parts: 0, pairs: 64, contacts: 64, characters: 1 };
    world.make_rigid_room(&limits).unwrap();
    assert_eq!(world.rigid_limits(), Some(limits));
    assert!(matches!(world.make_rigid_room(&limits), Err(WorldError::HasRigidBodies)));
}

/// However much room there is for others, a pile that a character walks into ends the same, to the bit, on a floor of
/// boxes whose number in the solver counts.
#[test]
fn room_that_goes_unused_changes_nothing() {
    let run = |limits: RigidLimits| {
        let floor = (0..9).map(|at| {
            let position = Vec3::new((at % 3) as f32 * 4.0 - 4.0, -0.5, (at / 3) as f32 * 4.0 - 4.0);
            let shape = Shape::Box { half_extents: Vec3::new(2.0, 0.5, 2.0) };
            fixed(at, StaticShape::Convex(shape), position, Group::World.mask())
        });
        let world = PhysicsWorld::new(floor.collect(), 8).unwrap();
        let mut world = world.with_rigid_bodies(&limits).unwrap();
        for id in 0..30 {
            let at =
                Vec3::new((id % 3) as f32 * 1.02, 0.5 + (id / 9) as f32 * 1.01, (id / 3 % 3) as f32 * 1.02);
            world.add_rigid(RigidId(id), &a_crate(at)).unwrap();
        }
        add_player(&mut world, Vec3::new(-3.0, 0.0, 1.0));
        (0..240)
            .map(|step| {
                let x = -3.0 + (step as f32 * 0.05).min(4.0);
                world.set_body_pose(PLAYER, Pose::at(Vec3::new(x, 0.9, 1.0))).unwrap();
                world.set_character(PLAYER, Vec3::X * 3.0).unwrap();
                world.step(DT).unwrap();
                bytes(&world)
            })
            .collect::<Vec<_>>()
    };
    let expected = run(LIMITS);
    for limits in [
        RigidLimits { bodies: 30, characters: 1, ..LIMITS },
        RigidLimits { bodies: MAX_RIGID_BODIES, characters: 200, ..LIMITS },
        RigidLimits { pairs: 9000, contacts: 5000, ..LIMITS },
    ] {
        assert!(run(limits) == expected, "{limits:?}");
    }
}

#[test]
fn a_world_has_one_room_for_rigid_bodies() {
    let mut world = on_the_slab();
    world.add_rigid(RigidId(0), &a_crate(Vec3::Y)).unwrap();
    assert!(matches!(world.with_rigid_bodies(&LIMITS), Err(WorldError::HasRigidBodies)));
}

/// The ends of every range, all in one heap: each is taken or refused, and what's taken stays a number.
#[test]
fn what_is_taken_can_be_solved() {
    let mut rng = Rng(77);
    // As often near one power of ten as near the next, and at both ends.
    let mut between = |low: f32, high: f32| {
        let mut value = low;
        while value < high && rng.range(0.0, 1.0) > 0.15 {
            value *= rng.range(1.0, 10.0);
        }
        value.min(high)
    };
    let mut world = world(vec![slab(), fixed(1, sheet().shape, Vec3::Y, Group::World.mask())]);
    let mut taken = 0;
    for round in 0..6000_u32 {
        let id = RigidId(round * 7 % 16);
        if !world.remove_rigid(id) || round % 3 != 0 {
            let [x, y, z] = [(); 3].map(|()| between(0.001, 100.0));
            let shape = match round % 4 {
                0 => Shape::Sphere { radius: x },
                1 => Shape::Capsule { half_height: x, radius: y },
                _ => Shape::Box { half_extents: Vec3::new(x, y, z) },
            };
            let place = Vec3::new(between(0.01, 1.0e3) - 5.0, between(0.01, 20.0), between(0.01, 10.0));
            let mut desc = prop(shape, place, heavy(), between(0.1, 1.0e6));
            desc.pose.rotation = turned(Vec4::new(x, -y, z, 1.0));
            desc.restitution = 1.0 / between(1.0, 100.0);
            desc.friction = between(0.01, 100.0);
            match world.add_rigid(id, &desc) {
                Ok(()) => {
                    taken += 1;
                    let blow = Vec3::new(between(0.01, 1.0e9), -between(0.01, 1.0e9), between(0.01, 1.0e9));
                    world.push_rigid(id, blow, place + Vec3::X * between(0.01, 1.0e3)).unwrap();
                }
                refused => assert!(matches!(refused, Err(WorldError::InvalidRigidBody(_)))),
            }
        }
        world.step(between(1.0e-4, 0.1)).unwrap();
        for RigidBody { desc, state, .. } in world.rigid_bodies() {
            let numbers = state.position.is_finite() && state.velocity.is_finite() && state.spin.is_finite();
            assert!(numbers && quat_is_normalized(state.rotation), "round {round}: {desc:?} is at {state:?}");
        }
    }
    assert!(taken > 2000, "{taken}");
}

/// A character is one as long as its body is there, whether the world has a prop then or not.
#[test]
fn a_character_goes_with_its_body() {
    let limits = RigidLimits { characters: 1, ..LIMITS };
    for props in [false, true] {
        let mut world = PhysicsWorld::new(vec![slab()], 8).unwrap().with_rigid_bodies(&limits).unwrap();
        if props {
            world.add_rigid(RigidId(1), &a_crate(Vec3::new(20.0, 0.5, 0.0))).unwrap();
        }
        // One goes and another comes, within a tick and a tick apart.
        for id in 2..6 {
            let body = BodyDesc { id: BodyId(id), ..walker(Vec3::ZERO) };
            world.add_body(body).unwrap();
            world.set_character(body.id, Vec3::ZERO).unwrap();
            if id % 2 == 0 {
                world.step(DT).unwrap();
            }
            assert!(world.remove_body(body.id));
        }
        // The same body again isn't one until it's said to be: what lands on it falls through.
        add_player(&mut world, Vec3::ZERO);
        world.set_character(PLAYER, Vec3::ZERO).unwrap();
        world.step(DT).unwrap();
        assert!(world.remove_body(PLAYER));
        add_player(&mut world, Vec3::ZERO);
        world.add_rigid(RigidId(0), &prop(HALF, Vec3::new(0.0, 0.5, 0.0), light(), 20.0)).unwrap();
        run(&mut world, 30);
        let place = at(&world, 0);
        assert!(place.distance(Vec3::new(0.0, 0.5, 0.0)) < 0.01, "{place}");
    }
}

/// How fast a character went is of that step alone, and not of the step after some prop comes.
#[test]
fn a_velocity_said_before_there_was_a_prop_is_gone() {
    let kicked = |said: Vec3| {
        let mut world = on_the_slab();
        add_player(&mut world, Vec3::ZERO);
        world.set_character(PLAYER, said).unwrap();
        world.step(DT).unwrap();
        world.add_rigid(RigidId(0), &prop(HALF, Vec3::new(0.8, 0.5, 0.0), light(), 20.0)).unwrap();
        run(&mut world, 30);
        bytes(&world)
    };
    assert!(kicked(Vec3::X * 6.0) == kicked(Vec3::ZERO));
}

/// Nor is it kept from before the last prop went, by a world that isn't stepped while it has none.
#[test]
fn a_velocity_said_goes_with_the_last_prop() {
    let kicked = |said: Vec3, fell: bool| {
        let mut world = on_the_slab();
        add_player(&mut world, Vec3::ZERO);
        world.add_rigid(RigidId(1), &a_crate(Vec3::new(9.0, 0.5, 0.0))).unwrap();
        world.step(DT).unwrap();
        world.set_character(PLAYER, said).unwrap();
        assert!(if fell { world.remove_rigid_under(9.0) == 1 } else { world.remove_rigid(RigidId(1)) });
        // A centimetre from the capsule's side.
        world.add_rigid(RigidId(0), &prop(HALF, Vec3::new(0.81, 0.5, 0.0), light(), 20.0)).unwrap();
        run(&mut world, 30);
        bytes(&world)
    };
    for fell in [false, true] {
        assert!(kicked(Vec3::X * 6.0, fell) == kicked(Vec3::ZERO, fell));
    }
}

/// One that fell out of the world is back after a restart, unless it was taken out for good meanwhile.
#[test]
fn one_taken_out_after_it_fell_stays_out() {
    let mut world = on_the_slab();
    for (id, x) in [(0, 0.0), (1, 3.0)] {
        world.add_rigid(RigidId(id), &a_crate(Vec3::new(x, 0.5, 0.0))).unwrap();
    }
    assert_eq!(world.remove_rigid_under(9.0), 2);
    assert!(!world.remove_rigid(RigidId(1)), "it isn't there to take");
    world.restart_rigid_bodies();
    assert_eq!(world.rigid_bodies().iter().map(|body| body.id).collect::<Vec<_>>(), [RigidId(0)]);
}

/// Each body is asked for in order, the rigid ones aren't, and what's answered is what queries go by.
#[test]
fn every_body_changes_its_groups_at_once() {
    let mut world = on_the_slab();
    let hurtbox = BodyDesc { id: BodyId(1 << 31), ..walker(Vec3::X * 5.0) };
    world.add_body(hurtbox).unwrap();
    add_player(&mut world, Vec3::ZERO);
    world.add_rigid(RigidId(0), &a_crate(Vec3::new(9.0, 0.5, 0.0))).unwrap();
    let only_hurtboxes = CollisionGroups::new(Group::Hurtbox.mask(), GroupMask::NONE);
    let mut asked = Vec::new();
    world.regroup_bodies(|id, groups| {
        asked.push(id);
        if id == PLAYER { groups } else { only_hurtboxes }
    });
    assert_eq!(asked, [PLAYER, hurtbox.id]);
    assert_eq!(world.body_groups(PLAYER), Some(walker(Vec3::ZERO).groups));
    assert_eq!(world.body_groups(hurtbox.id), Some(only_hurtboxes));
    let down = |x: f32, groups| {
        world.cast_ray(Vec3::new(x, 5.0, 0.0), Vec3::NEG_Y, 4.9, &QueryFilter::new(groups)).is_some()
    };
    assert!(down(5.0, Group::Hurtbox.mask()) && !down(5.0, Group::Character.mask()));
    assert!(down(0.0, Group::Character.mask()));
}

#[test]
fn a_step_that_drops_contacts_says_so() {
    let limits = RigidLimits { bodies: 64, parts: 0, pairs: 64, contacts: 8, characters: 0 };
    let mut world = PhysicsWorld::new(vec![slab()], 0).unwrap().with_rigid_bodies(&limits).unwrap();
    for id in 0..64_u8 {
        let place = Vec3::new(f32::from(id % 8) * 1.5, 0.49, f32::from(id / 8) * 1.5);
        world.add_rigid(RigidId(id.into()), &a_crate(place)).unwrap();
    }
    run(&mut world, 5);
    let stats = world.take_stats();
    assert_eq!((stats.rigid_bodies, stats.rigid_awake, stats.rigid_steps_overflowed), (64, 64, 5));
    assert_eq!(world.take_stats().rigid_steps_overflowed, 0);

    let mut roomy = on_the_slab();
    roomy.add_rigid(RigidId(0), &a_crate(Vec3::Y)).unwrap();
    settle(&mut roomy);
    let stats = roomy.take_stats();
    assert_eq!((stats.rigid_bodies, stats.rigid_awake, stats.rigid_steps_overflowed), (1, 0, 0));
}

/// A crate on another, and a ball beside their foot whose box is in the crate's and that touches the ground alone.
#[test]
fn the_solvers_counts_tell_who_is_near_from_who_touches() {
    assert_eq!(PhysicsWorld::new(vec![slab()], 0).unwrap().solver_counts(), SolverCounts::default());
    let mut world = on_the_slab();
    assert_eq!(world.solver_counts(), SolverCounts::default());
    let ball = prop(Shape::Sphere { radius: 0.45 }, Vec3::new(0.87, 0.45, 0.87), light(), 10.0);
    for (id, desc) in [(0, a_crate(Vec3::Y * 0.5)), (1, a_crate(Vec3::Y * 1.5)), (2, ball)] {
        world.add_rigid(RigidId(id), &desc).unwrap();
    }
    run(&mut world, 2);
    let before = bytes(&world);
    let counts = SolverCounts { awake: 3, pairs: 4, contacts: 3 };
    // Jolt lets one reader in at a time, and the others wait.
    std::thread::scope(|scope| {
        for _ in 0..4 {
            scope.spawn(|| (0..1000).for_each(|_| assert_eq!(world.solver_counts(), counts)));
        }
    });
    assert_eq!(bytes(&world), before);
    settle(&mut world);
    let asleep = world.solver_counts();
    assert_eq!(asleep.awake, 0);
    (0..3).for_each(|id| assert!(world.remove_rigid(RigidId(id))));
    run(&mut world, 1);
    assert_eq!(world.solver_counts(), asleep);
}

/// A ball in a valley of a mesh is one pair with it, and touches both sides.
#[test]
fn a_pair_that_touches_with_two_surfaces_counts_two_contacts() {
    let mut world = world(vec![ridges(1.0)]);
    // Off the middle of the squares, where their two triangles meet.
    let ball = prop(Shape::Sphere { radius: 0.3 }, Vec3::new(0.0, 0.3 * 2.0_f32.sqrt(), 0.3), light(), 10.0);
    world.add_rigid(RigidId(0), &ball).unwrap();
    run(&mut world, 1);
    assert_eq!(world.solver_counts(), SolverCounts { awake: 1, pairs: 1, contacts: 2 });
}

/// [`RigidLimits::pairs`] isn't where pairs end: contacts' room is theirs too, until both have filled it.
#[test]
fn pairs_go_on_in_the_room_that_contacts_leave() {
    for (contacts, fits) in [(128, true), (64, false)] {
        let limits = RigidLimits { bodies: 64, parts: 0, pairs: 4, contacts, characters: 0 };
        let mut world = PhysicsWorld::new(vec![slab()], 0).unwrap().with_rigid_bodies(&limits).unwrap();
        for id in 0..64_u8 {
            let place = Vec3::new(f32::from(id % 8) * 1.5, 0.49, f32::from(id / 8) * 1.5);
            world.add_rigid(RigidId(id.into()), &a_crate(place)).unwrap();
        }
        run(&mut world, 1);
        let counts = world.solver_counts();
        assert_eq!((counts.pairs == 64, counts.contacts == 64), (fits, fits), "{contacts}: {counts:?}");
        assert_eq!(world.take_stats().rigid_steps_overflowed == 0, fits, "{contacts}: {counts:?}");
    }
}

/// Room for rigid bodies alone changes no byte, and each thing one is made of does.
#[test]
fn the_bytes_have_every_rigid_body_and_nothing_without_one() {
    let mut plain = PhysicsWorld::new(vec![slab()], 8).unwrap();
    let mut roomy = on_the_slab();
    for world in [&mut plain, &mut roomy] {
        add_player(world, Vec3::ZERO);
        world.step(DT).unwrap();
    }
    assert_eq!(bytes(&plain), bytes(&roomy));

    let good = a_crate(Vec3::new(3.0, 0.5, 0.0));
    let of = |id: u32, desc: RigidDesc| {
        let mut world = on_the_slab();
        world.add_rigid(RigidId(id), &desc).unwrap();
        bytes(&world)
    };
    assert_eq!(of(0, good), of(0, good));
    for (id, other) in [
        (1, good),
        (0, RigidDesc { mass: 201.0, ..good }),
        (0, RigidDesc { friction: 0.4, ..good }),
        (0, RigidDesc { restitution: 0.1, ..good }),
        (0, RigidDesc { damping: 0.1, ..good }),
        (0, RigidDesc { spin_damping: 0.1, ..good }),
        (0, RigidDesc { groups: light(), ..good }),
        (0, RigidDesc { parts: Shape::Sphere { radius: 0.5 }.into(), ..good }),
        (0, a_crate(Vec3::new(3.0, 0.5, 0.1))),
    ] {
        assert_ne!(of(0, good), of(id, other), "{other:?}");
    }
}

/// A copy of the statics from before an edit is taken back under the bodies that lie on them.
#[test]
fn an_edit_is_undone_under_what_lies_on_it() {
    let mut world = world(vec![field(0.0)]);
    let before = world.statics_copy();
    world.add_rigid(RigidId(0), &a_crate(Vec3::Y * 0.5)).unwrap();
    settle(&mut world);
    world.replace_height_field(ColliderId(0), plain(-2.0)).unwrap();
    settle(&mut world);
    assert_near(at(&world, 0).y, -1.5, 0.05);
    world.remove_rigid(RigidId(0));

    world.retake_statics(&before).unwrap();
    assert_eq!(world.statics_digest(), before.statics_digest());
    world.add_rigid(RigidId(1), &a_crate(Vec3::Y * 0.5)).unwrap();
    settle(&mut world);
    assert_near(at(&world, 1).y, 0.5, 0.02);

    let other =
        PhysicsWorld::new(vec![slab(), fixed(1, StaticShape::Convex(HALF), Vec3::Y, Group::World.mask())], 0);
    assert!(world.retake_statics(&other.unwrap()).is_err());
    assert_eq!(world.statics_digest(), before.statics_digest());
}

#[test]
fn what_falls_out_goes_in_the_order_of_its_id() {
    let mut world = on_the_slab();
    assert_eq!(PhysicsWorld::new(Vec::new(), 0).unwrap().lowest_static(), None);
    assert_near(world.lowest_static().unwrap(), -1.0, 0.01);
    for (id, height) in [(3, -60.0), (1, -52.0), (2, 0.5), (0, -50.0)] {
        world.add_rigid(RigidId(id), &a_crate(Vec3::new(id as f32 * 3.0, height, 0.0))).unwrap();
    }
    assert_eq!(world.remove_rigid_under(-51.0), 2);
    let left: Vec<_> = world.rigid_bodies().iter().map(|body| body.id.0).collect();
    assert_eq!(left, [0, 2]);
    assert_eq!(world.remove_rigid_under(-51.0), 0);
}

/// Started over, a world goes on as it did the first time, with what fell out of it, and without what was taken out.
#[test]
fn a_world_started_over_goes_the_same_way() {
    let mut world = on_the_slab();
    add_player(&mut world, Vec3::new(0.0, 0.0, -3.0));
    stack(&mut world);
    world.add_rigid(RigidId(40), &a_crate(Vec3::new(60.0, 0.0, 0.0))).unwrap();
    world.add_rigid(RigidId(41), &a_crate(Vec3::new(10.0, 3.0, 0.0))).unwrap();
    world.remove_rigid(RigidId(41));
    let start = bytes(&world);
    let go = |world: &mut PhysicsWorld| {
        world.push_rigid(RigidId(2), Vec3::X * 300.0, at(world, 2)).unwrap();
        for _ in 0..240 {
            world.set_character(PLAYER, Vec3::Z).unwrap();
            world.step(DT).unwrap();
            world.remove_rigid_under(-20.0);
        }
        assert!(world.rigid_body(RigidId(40)).is_none(), "it fell out");
        bytes(world)
    };
    let first = go(&mut world);
    world.restart_rigid_bodies();
    assert_eq!(bytes(&world), start);
    assert_eq!(go(&mut world), first);
}

#[test]
fn what_is_no_character_any_more_stops_nothing() {
    let mut world = on_the_slab();
    add_player(&mut world, Vec3::ZERO);
    world.set_character(PLAYER, Vec3::ZERO).unwrap();
    world.add_rigid(RigidId(0), &prop(HALF, Vec3::Y * 3.0, light(), 5.0)).unwrap();
    run(&mut world, 60);
    assert!(at(&world, 0).y > 1.0, "it's on the character");
    world.unset_character(PLAYER);
    run(&mut world, 90);
    assert_near(at(&world, 0).y, 0.5, 0.02);
}
