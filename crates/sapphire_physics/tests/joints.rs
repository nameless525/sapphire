//! What stands on a joint between two parts of a rigid body, comes down on it or slides over it. One board and two statics
//! that lie flush are the measure.

mod common;

use common::{DT, Rng};
use glam::Vec3;
use sapphire_math::det::{
    quat_from_rotation_x, quat_from_rotation_y, quat_from_rotation_z, quat_mul, quat_normalize, quat_rotate,
};
use sapphire_physics::{
    ColliderId, CollisionGroups, Group, PhysicsWorld, Pose, RigidBody, RigidDesc, RigidId, RigidLimits,
    RigidPart, RigidParts, Shape, StaticCollider, StaticShape,
};

const LIMITS: RigidLimits = RigidLimits { bodies: 4, parts: 16, pairs: 256, contacts: 128, characters: 1 };
/// What the board is, and what's put on it.
const BOARD: RigidId = RigidId(0);
const THING: RigidId = RigidId(1);

type Piece = (Vec3, Vec3);

/// What a board is made of.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Made {
    Parts,
    Statics,
}

fn still(id: u32, half: Vec3, pose: Pose) -> StaticCollider {
    let shape = StaticShape::Convex(Shape::Box { half_extents: half });
    StaticCollider { id: ColliderId(id), shape, pose, memberships: Group::World.mask() }
}

fn prop(parts: RigidParts, pose: Pose, mass: f32) -> RigidDesc {
    RigidDesc {
        parts,
        pose,
        groups: CollisionGroups::new(Group::Prop.mask(), Group::World | Group::Prop | Group::Character),
        mass,
        friction: 0.5,
        restitution: 0.0,
        damping: 0.05,
        spin_damping: 0.05,
    }
}

fn cuboid(half: Vec3) -> RigidParts {
    RigidParts::one(Shape::Box { half_extents: half })
}

fn parts(pieces: &[Piece]) -> RigidParts {
    let of = |&(half, at): &Piece| RigidPart::new(Shape::Box { half_extents: half }, Pose::at(at));
    RigidParts::new(&pieces.iter().map(of).collect::<Vec<_>>()).unwrap()
}

/// A slab whose top is at 0, and a board of these pieces that has come to rest on it.
fn board(made: Made, pieces: &[Piece]) -> PhysicsWorld {
    let mut statics = vec![still(0, Vec3::new(40.0, 0.5, 40.0), Pose::at(Vec3::NEG_Y * 0.5))];
    if made == Made::Statics {
        statics.extend((1..).zip(pieces).map(|(id, &(half, at))| still(id, half, Pose::at(at))));
    }
    let mut world = PhysicsWorld::new(statics, 1).unwrap().with_rigid_bodies(&LIMITS).unwrap();
    if made == Made::Parts {
        world.add_rigid(BOARD, &prop(parts(pieces), Pose::IDENTITY, 400.0)).unwrap();
        for _ in 0..60 {
            world.step(DT).unwrap();
        }
    }
    world
}

/// So long and wide that a cube thrown down at 15 m/s doesn't roll off it, and 40 cm thick, in two that meet at X = 0.
const FLUSH: [Piece; 2] = [
    (Vec3::new(4.0, 0.2, 4.0), Vec3::new(-4.0, 0.2, 0.0)),
    (Vec3::new(4.0, 0.2, 4.0), Vec3::new(4.0, 0.2, 0.0)),
];
const TOP: f32 = 0.4;

fn thing(world: &PhysicsWorld) -> &RigidBody {
    world.rigid_body(THING).unwrap()
}

/// How low a box reaches.
fn lowest(body: &RigidBody) -> f32 {
    let Shape::Box { half_extents } = body.desc.parts[0].shape else { panic!("it's no box") };
    body.state.position.as_vec3().y - (body.state.rotation.inverse() * Vec3::Y).abs().dot(half_extents)
}

/// Set down square on a joint or near it, what's small or thin stays where it's put.
#[test]
fn what_stands_on_a_joint_stays() {
    for half in [
        Vec3::splat(0.05),
        Vec3::splat(0.03),
        // Planks and a book, on their edges.
        Vec3::new(0.02, 0.15, 0.1),
        Vec3::new(0.04, 0.15, 0.1),
        Vec3::new(0.01, 0.1, 0.07),
        Vec3::splat(0.15),
    ] {
        for made in [Made::Statics, Made::Parts] {
            for off in -10..=10 {
                let off = off as f32 * 0.004;
                let mut world = board(made, &FLUSH);
                let place = Pose::at(Vec3::new(off, TOP + 0.001 + half.y, 0.0));
                world.add_rigid(THING, &prop(cuboid(half), place, 3.0)).unwrap();
                for _ in 0..180 {
                    world.step(DT).unwrap();
                    let (low, up) =
                        (lowest(thing(&world)), quat_rotate(thing(&world).state.rotation, Vec3::Y));
                    assert!(
                        (low - TOP).abs() < 0.005 && up.y > 0.998,
                        "{half} on {made:?}, {off} m from the joint: its lowest is at {low}, up is {up}"
                    );
                }
            }
        }
    }
}

/// How deep a cube gets that comes down at `speed` with its lowest edge `off` from the joint, and how high over the
/// board it lies.
fn comes_down(made: Made, half: f32, tilt: f32, off: f32, speed: f32) -> (f32, f32) {
    let mut world = board(made, &FLUSH);
    let (rotation, mass) = (quat_from_rotation_z(tilt), 2500.0 * half * half * half * 8.0);
    let edge = quat_rotate(rotation, Vec3::new(-half, -half, 0.0));
    let pose = Pose::new(Vec3::new(off, TOP + 0.02, 0.0) - edge, rotation);
    world.add_rigid(THING, &prop(cuboid(Vec3::splat(half)), pose, mass)).unwrap();
    world.push_rigid(THING, Vec3::NEG_Y * speed * mass, pose.position).unwrap();
    let (mut deep, mut low) = (0.0_f32, 0.0);
    for _ in 0..240 {
        world.step(DT).unwrap();
        // Over where the board's top is now, since a heavy cube pushes it into the slab a little.
        let top = world.rigid_body(BOARD).map_or(TOP, |board| TOP + board.state.position.y as f32);
        low = lowest(thing(&world)) - top;
        deep = deep.max(-low);
    }
    (deep, low)
}

/// Let go tilted, or thrown down, it goes no deeper into a joint between two parts than between two statics.
#[test]
fn what_comes_down_on_a_joint_lies_on_it() {
    for half in [0.03, 0.05, 0.1, 0.2] {
        for speed in [0.0, 5.0, 15.0] {
            let mut deepest = [0.0_f32; 2];
            for tilt in [2.0_f32, 8.0, 30.0, 45.0, 60.0, 80.0] {
                for off in -5..=5 {
                    let (tilt, off) = (tilt.to_radians(), off as f32 * 0.008);
                    for (most, made) in deepest.iter_mut().zip([Made::Statics, Made::Parts]) {
                        let (deep, lies) = comes_down(made, half, tilt, off, speed);
                        *most = most.max(deep);
                        assert!(lies > -0.03, "{made:?}: {half} {speed} {tilt} {off}: it lies at {lies}");
                    }
                }
            }
            let [statics, parts] = deepest;
            assert!(parts < statics * 1.15 + 0.01, "{half} m at {speed} m/s: {parts} m in, and {statics}");
            assert!(speed > 0.0 || parts < 0.012, "{half} m let go: {parts} m in");
        }
    }
}

/// How deep in `half` at `pose` a box is, whose sides are the world's: by the axes of both, 0 or less if it's outside.
fn deep_in(half: Vec3, pose: &Pose, (other, at): Piece) -> f32 {
    let own = [Vec3::X, Vec3::Y, Vec3::Z].map(|axis| quat_rotate(pose.rotation, axis));
    let crossed = own.iter().flat_map(|a| [Vec3::X, Vec3::Y, Vec3::Z].map(|b| a.cross(b)));
    let axes = own.into_iter().chain([Vec3::X, Vec3::Y, Vec3::Z]).chain(crossed);
    let deep = axes.filter(|axis| axis.length() > 1.0e-2).map(|axis| {
        let axis = axis.normalize();
        let reach = own[0].dot(axis).abs() * half.x + own[1].dot(axis).abs() * half.y;
        let reach = reach + own[2].dot(axis).abs() * half.z + other.dot(axis.abs());
        reach - (pose.position - at).dot(axis).abs()
    });
    deep.fold(f32::MAX, f32::min)
}

/// Slats with gaps between them hold what's thrown on them, as loose ones do.
#[test]
fn slats_hold_what_falls_on_them() {
    for gap in [0.01, 0.02, 0.03] {
        let slats: Vec<Piece> = (0..8)
            .map(|at| (Vec3::new(0.05, 0.2, 0.4), Vec3::new((at as f32 - 3.5) * (0.1 + gap), 0.2, 0.0)))
            .collect();
        let thrown = |made: Made| {
            let mut rng = Rng(77);
            let (mut over, mut rest) = (0, 0.0_f32);
            for turn in 0..30 {
                let half =
                    [Vec3::new(0.02, 0.15, 0.1), Vec3::splat(0.06), Vec3::splat(0.15)][turn as usize % 3];
                let mut world = board(made, &slats);
                let turned = quat_mul(
                    quat_from_rotation_x(rng.range(-1.5, 1.5)),
                    quat_from_rotation_z(rng.range(-1.5, 1.5)),
                );
                let place = Vec3::new(rng.range(-0.2, 0.2), TOP + 0.4, rng.range(-0.1, 0.1));
                let pose = Pose::new(place, quat_normalize(turned));
                world.add_rigid(THING, &prop(cuboid(half), pose, 8.0)).unwrap();
                world.push_rigid(THING, Vec3::NEG_Y * 16.0, place).unwrap();
                let (mut most, mut now) = (0.0_f32, 0.0);
                for _ in 0..240 {
                    world.step(DT).unwrap();
                    let at = thing(&world).state;
                    let pose = Pose::new(at.position.as_vec3(), at.rotation);
                    now = slats.iter().map(|&slat| deep_in(half, &pose, slat)).fold(0.0, f32::max);
                    most = most.max(now);
                }
                over += u32::from(most > 0.03);
                rest = rest.max(now);
            }
            (over, rest)
        };
        let ((loose, _), (held, rest)) = (thrown(Made::Statics), thrown(Made::Parts));
        assert!(held <= loose + 2, "{gap} m apart: {held} of 30 over 3 cm in, and {loose}");
        assert!(rest < 0.025, "{gap} m apart: one lies {rest} m in");
    }
}

/// How far along a board tipped by `slope` a crate slides in 1.5 s, and how far it hops off it.
fn slides(pieces: &[Piece], slope: f32, speed: f32, friction: f32, [under, over]: [u32; 2]) -> (f32, f32) {
    let tipped = quat_from_rotation_z(-slope);
    let down = |place: Vec3| quat_rotate(tipped, place);
    let ground = still(0, Vec3::new(40.0, 0.5, 40.0), Pose::new(down(Vec3::NEG_Y * 0.5), tipped));
    let world = PhysicsWorld::new(vec![ground], 1).unwrap();
    let mut world = world.with_rigid_bodies(&LIMITS).unwrap();
    // The board stays where it is, and the two together have the friction that's asked for.
    let board = RigidDesc { friction: 50.0, ..prop(parts(pieces), Pose::new(Vec3::ZERO, tipped), 2000.0) };
    world.add_rigid(RigidId(under), &board).unwrap();
    let pose = Pose::new(down(Vec3::new(-1.7, TOP + 0.21, 0.03)), tipped);
    let crated = prop(cuboid(Vec3::splat(0.2)), pose, 20.0);
    let crated = RigidDesc { friction: friction * friction / 50.0, damping: 0.0, ..crated };
    world.add_rigid(RigidId(over), &crated).unwrap();
    world.step(DT).unwrap();
    let place = |world: &PhysicsWorld| world.rigid_body(RigidId(over)).unwrap().state.position.as_vec3();
    let at = place(&world);
    world.push_rigid(RigidId(over), down(Vec3::X) * 20.0 * speed, at).unwrap();
    let back = |place: Vec3| quat_rotate(tipped.inverse(), place);
    let mut hops = 0.0_f32;
    for _ in 0..90 {
        world.step(DT).unwrap();
        let at = back(place(&world));
        // Until it comes to the end.
        hops = if at.x < 1.8 { hops.max(at.y - TOP - 0.2) } else { hops };
    }
    (back(place(&world)).x, hops)
}

/// 4 m long, and a block inside it, so that it's of two parts too.
const WHOLE: [Piece; 2] =
    [(Vec3::new(2.0, 0.2, 0.4), Vec3::new(0.0, 0.2, 0.0)), (Vec3::splat(0.1), Vec3::new(0.0, 0.1, 0.0))];

fn four() -> [Piece; 4] {
    [-1.5, -0.5, 0.5, 1.5].map(|x| (Vec3::new(0.5, 0.2, 0.4), Vec3::new(x, 0.2, 0.0)))
}

/// On the level and on a slope.
#[test]
fn a_crate_slides_over_joints_as_over_one_board() {
    for degrees in [0.0_f32, 5.0, 15.0, 25.0] {
        for speed in [1.0, 2.0, 4.0] {
            for order in [[0, 1], [1, 0]] {
                let slope = degrees.to_radians();
                let (joined, hops) = slides(&four(), slope, speed, 0.02, order);
                let (whole, _) = slides(&WHOLE, slope, speed, 0.02, order);
                assert!(
                    (joined - whole).abs() < 0.01 && hops < 0.011,
                    "{degrees} degrees, {speed} m/s, {order:?}: {joined} and {whole}, {hops} off the board"
                );
            }
        }
    }
}

/// Where one part reaches over the next, whichever comes first, the end that's hidden in it is no edge.
#[test]
fn a_crate_slides_over_parts_that_overlap() {
    for over in [0.005, 0.05, 0.3] {
        let reaches = (Vec3::new(1.0 + over / 2.0, 0.2, 0.4), Vec3::new(over / 2.0 - 1.0, 0.2, 0.0));
        let next = (Vec3::new(1.0, 0.2, 0.4), Vec3::new(1.0, 0.2, 0.0));
        for speed in [1.0, 2.0, 4.0] {
            let (whole, _) = slides(&WHOLE, 0.0, speed, 0.02, [0, 1]);
            for (pieces, order) in
                [([reaches, next], [0, 1]), ([next, reaches], [0, 1]), ([reaches, next], [1, 0])]
            {
                let (far, hops) = slides(&pieces, 0.0, speed, 0.02, order);
                assert!(
                    (far - whole).abs() < 0.01 && hops < 0.011,
                    "{over} m over, {speed} m/s, {order:?}: {far} and {whole}, {hops} off the board"
                );
            }
        }
    }
}

/// Half a millimetre is no gap, and 3 cm is a step.
#[test]
fn a_crack_is_slid_over_and_a_step_is_not() {
    let two = |gap: f32, step: f32| {
        let half = Vec3::new(1.0, 0.2 + step / 2.0, 0.4);
        [
            (Vec3::new(1.0 - gap, 0.2, 0.4), Vec3::new(-1.0 - gap, 0.2, 0.0)),
            (half, Vec3::new(1.0, half.y, 0.0)),
        ]
    };
    for order in [[0, 1], [1, 0]] {
        let (whole, _) = slides(&WHOLE, 0.0, 2.0, 0.02, order);
        let (far, _) = slides(&two(0.00025, 0.0), 0.0, 2.0, 0.02, order);
        assert!((far - whole).abs() < 0.01, "{order:?}: {far} and {whole}");
        let (stopped, _) = slides(&two(0.0, 0.03), 0.0, 2.0, 0.02, order);
        assert!(stopped < -0.15, "{order:?}: {stopped}");
    }
}

/// A crate that has come down hard lies 2 cm in the board, as the solver leaves it, and still isn't caught.
#[test]
fn a_crate_that_lies_deep_slides_over_joints() {
    for down in [4.0, 6.0] {
        let far = [&four()[..], &WHOLE].map(|pieces| {
            let mut world = board(Made::Statics, &[]);
            let under = prop(parts(pieces), Pose::IDENTITY, 2000.0);
            world.add_rigid(BOARD, &RigidDesc { friction: 50.0, ..under }).unwrap();
            let place = Vec3::new(-0.8, TOP + 0.25, 0.0);
            let crated = prop(cuboid(Vec3::splat(0.2)), Pose::at(place), 20.0);
            world.add_rigid(THING, &RigidDesc { friction: 0.0, damping: 0.0, ..crated }).unwrap();
            world.push_rigid(THING, Vec3::NEG_Y * 20.0 * down, place).unwrap();
            for _ in 0..30 {
                world.step(DT).unwrap();
            }
            assert!(lowest(thing(&world)) < TOP - 0.015, "it isn't deep: {}", lowest(thing(&world)));
            let at = thing(&world).state.position.as_vec3();
            world.push_rigid(THING, Vec3::X * 20.0 * 2.0, at).unwrap();
            for _ in 0..40 {
                world.step(DT).unwrap();
            }
            thing(&world).state.position.x
        });
        assert!((far[0] - far[1]).abs() < 0.01, "down at {down} m/s: {far:?}");
    }
}

/// A joint is let go of, and not what stands on one.
#[test]
fn a_sill_on_a_joint_stops_a_crate() {
    let sill = (Vec3::new(0.02, 0.06, 0.4), Vec3::new(0.0, 0.46, 0.0));
    for order in [[0, 1], [1, 0]] {
        let (stopped, _) = slides(&[&four()[..], &[sill]].concat(), 0.0, 2.0, 0.02, order);
        assert!(stopped < -0.15, "{stopped}");
    }
}

/// Every part of the board's stands where it is and as it's turned, whatever its shape.
#[test]
fn what_stands_on_a_turned_or_round_part_stays() {
    let turned = quat_from_rotation_z(std::f32::consts::FRAC_PI_2);
    let foot =
        RigidPart::new(Shape::Box { half_extents: Vec3::new(0.3, 0.05, 0.3) }, Pose::at(Vec3::Y * 0.05));
    let long = Shape::Box { half_extents: Vec3::new(0.15, 0.04, 0.2) };
    let log = |half_height: f32| Shape::Capsule { half_height, radius: 0.1 };
    for (shape, pose) in [
        (long, Pose::new(Vec3::Y * 0.25, turned)),
        (log(0.2), Pose::new(Vec3::Y * 0.3, turned)),
        (log(0.1), Pose::at(Vec3::Y * 0.2)),
        (Shape::Sphere { radius: 0.15 }, Pose::at(Vec3::Y * 0.25)),
    ] {
        let mut world = board(Made::Statics, &[]);
        let post = RigidParts::new(&[foot, RigidPart::new(shape, pose)]).unwrap();
        world.add_rigid(BOARD, &prop(post, Pose::IDENTITY, 100.0)).unwrap();
        let place = Pose::at(Vec3::Y * (TOP + 0.051));
        world.add_rigid(THING, &prop(cuboid(Vec3::new(0.2, 0.05, 0.2)), place, 1.0)).unwrap();
        for _ in 0..30 {
            world.step(DT).unwrap();
        }
        let low = lowest(thing(&world));
        assert!((low - TOP).abs() < 0.005, "{shape:?}: its lowest is at {low}");
    }
}

/// How far what's made of these parts slides along a board of these pieces in 50 steps.
fn goes(pieces: &[Piece], made: &[Piece], speed: f32, [under, over]: [u32; 2]) -> f32 {
    let mut world = board(Made::Statics, &[]);
    let under = RigidId(under);
    world
        .add_rigid(under, &RigidDesc { friction: 1.0, ..prop(parts(pieces), Pose::IDENTITY, 2000.0) })
        .unwrap();
    let over = RigidId(over);
    let thing =
        RigidDesc { friction: 0.04, ..prop(parts(made), Pose::at(Vec3::new(-0.3, TOP + 0.001, 0.03)), 20.0) };
    world.add_rigid(over, &thing).unwrap();
    for _ in 0..5 {
        world.step(DT).unwrap();
    }
    let from = world.rigid_body(over).unwrap().state.position.x;
    let middle = world.rigid_body(over).unwrap().middle().as_vec3();
    world.push_rigid(over, Vec3::X * 20.0 * speed, middle).unwrap();
    for _ in 0..50 {
        world.step(DT).unwrap();
    }
    (world.rigid_body(over).unwrap().state.position.x - from) as f32
}

/// A crate in two, one on the other, slides over the joints as over one board, whichever of the two comes first, and so it
/// does where one part of the board reaches over the next.
#[test]
fn what_is_of_parts_slides_over_joints_too() {
    let half = Vec3::new(0.2, 0.1, 0.2);
    let halved = [(half, Vec3::Y * 0.1), (half, Vec3::Y * 0.3)];
    let reaches = (Vec3::new(1.15, 0.2, 0.4), Vec3::new(-0.85, 0.2, 0.0));
    let next = (Vec3::new(1.0, 0.2, 0.4), Vec3::new(1.0, 0.2, 0.0));
    for order in [[0, 1], [1, 0]] {
        for speed in [1.0, 2.0] {
            let whole = goes(&WHOLE, &halved, speed, order);
            for pieces in [&four()[..], &[reaches, next], &[next, reaches]] {
                let far = goes(pieces, &halved, speed, order);
                assert!((far - whole).abs() < 0.01, "{speed} m/s, {order:?}, {pieces:?}: {far} and {whole}");
            }
        }
    }
}

/// A leg isn't let go of for the thin top over it.
#[test]
fn a_leg_under_a_thin_top_meets_a_wall() {
    let legs = [(-0.5, -0.25), (0.5, -0.25), (-0.5, 0.25), (0.5, 0.25)]
        .map(|(x, z)| (Vec3::new(0.025, 0.225, 0.025), Vec3::new(x, 0.225, z)));
    for thick in [0.01_f32, 0.02, 0.03] {
        for gap in [0.002_f32, 0.006, 0.02] {
            for speed in [0.5_f32, 1.5, 3.0] {
                for turn in [0.0_f32, 0.05, 0.3] {
                    let top = (Vec3::new(0.7, thick / 2.0, 0.4), Vec3::Y * (0.45 + thick / 2.0));
                    // The top goes over it, and the legs don't.
                    let wall =
                        (Vec3::new(0.2, (0.45 - gap) / 2.0, 2.0), Vec3::new(1.2, (0.45 - gap) / 2.0, 0.0));
                    let mut world = board(Made::Statics, &[wall]);
                    let table = parts(&[&[top], &legs[..]].concat());
                    let pose = Pose::new(Vec3::Y * 0.001, quat_from_rotation_y(turn));
                    world.add_rigid(THING, &RigidDesc { friction: 0.1, ..prop(table, pose, 20.0) }).unwrap();
                    for step in 0..90 {
                        if step < 60 {
                            let middle = thing(&world).middle().as_vec3();
                            let way = if step == 0 { speed } else { 0.1 };
                            world.push_rigid(THING, Vec3::X * 20.0 * way, middle).unwrap();
                        }
                        world.step(DT).unwrap();
                    }
                    let at = thing(&world).state;
                    for (half, leg) in legs {
                        let place = at.position.as_vec3() + quat_rotate(at.rotation, leg);
                        let deep = deep_in(half, &Pose::new(place, at.rotation), wall);
                        assert!(
                            deep < 0.01,
                            "{thick} m thick, {gap} m over the wall, {speed} m/s, {turn}: {deep} m in"
                        );
                    }
                }
            }
        }
    }
}
