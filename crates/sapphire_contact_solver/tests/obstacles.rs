//! Bodies keep out of what stands in the world, by a measure that isn't the solver's: a good many balls of each capsule.

use sapphire_body::{Body, Frame, ProxyId, SegmentId};
use sapphire_contact::ContactKind;
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start,
    Unsolved, solve,
};
use sapphire_math::det::{quat_conjugate, quat_from_axis_angle, quat_from_rotation_arc, quat_rotate};
use sapphire_math::{Quat, Vec3};

mod common;
use common::*;

/// The middle line of each capsule where `pose` has it, with its two radii. A hand's goes to its palm alone, as its
/// fingers bend round what they meet.
fn lines(scene: &Scene, pose: &Pose) -> Vec<(ProxyId, [Vec3; 2], [f32; 2])> {
    let model = Body::in_model(pose);
    let line = |&id: &ProxyId| {
        let proxy = scene.body.proxy(id);
        let ends = [proxy.a, proxy.b].map(|end| model[id.segment().index()].point(Vec3::from_array(end)));
        let share = if matches!(id, ProxyId::LeftHand | ProxyId::RightHand) { 0.4 } else { 1.0 };
        let radius = proxy.radius_a + (proxy.radius_b - proxy.radius_a) * share;
        (id, [ends[0], ends[0].lerp(ends[1], share)], [proxy.radius_a, radius])
    };
    ProxyId::ALL.iter().map(line).collect()
}

/// How far `point` is off an obstacle, below zero inside.
fn off(obstacle: &Obstacle, point: Vec3) -> f32 {
    let own = quat_rotate(quat_conjugate(obstacle.at.rotation), point - obstacle.at.translation);
    match obstacle.shape {
        Solid::Capsule { half, radius } => (own - Vec3::Y * own.y.clamp(-half, half)).length() - radius,
        Solid::Box { half } => {
            let past = own.abs() - half;
            past.max(Vec3::ZERO).length() + past.max_element().min(0.0)
        }
    }
}

/// How deep the capsule `which` lets through is in an obstacle at most, below zero where it's off all of them.
fn deepest(scene: &Scene, pose: &Pose, which: impl Fn(ProxyId) -> bool) -> f32 {
    let mut deepest = f32::MIN;
    for (_, [a, b], [thick, other]) in lines(scene, pose).into_iter().filter(|line| which(line.0)) {
        for share in (0..=200).map(|k| k as f32 / 200.0) {
            for obstacle in &scene.obstacles {
                let radius = thick + (other - thick) * share;
                deepest = deepest.max(radius - off(obstacle, a.lerp(b, share)));
            }
        }
    }
    deepest
}

fn is_hand(id: ProxyId) -> bool {
    matches!(id, ProxyId::LeftHand | ProxyId::RightHand)
}

/// Palms lie on a table, and the arms come over its edge and not through it.
#[test]
fn palms_lie_on_a_table() {
    let mut bench = Bench::new();
    let mut through = 0.0f32;
    for (top, edge) in [(0.95, 0.2), (1.05, 0.2), (1.15, 0.15)] {
        let mut scene = at_a_table(top, edge);
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.deepest < 1e-4 && report.gave_up == 0, "{top}: {report:?}");
        assert!(bench.widest(&scene) < 1.2e-3, "{top}: {}", bench.widest(&scene));
        let deep = deepest(&scene, &bench.pose(0), |id| !is_hand(id));
        assert!(deep < 1e-3, "{top}: {deep} m deep");

        // As good as there in a tick from their clip.
        let tick = bench.solve(&scene, 8);
        let deep = deepest(&scene, &bench.pose(0), |id| !is_hand(id));
        assert!(deep < 3e-3 && bench.widest(&scene) < 0.02, "{top}: {deep}, {tick:?}");

        scene.keep_out = false;
        bench.solve(&scene, 200);
        through = through.max(deepest(&scene, &bench.pose(0), |id| !is_hand(id)));
    }
    assert!(through > 0.01, "a table that's in nobody's way: {through}");
}

/// What a contact lays on an obstacle isn't kept off it, as far as its weight goes. All else is.
#[test]
fn a_hand_that_touches_may_be_there() {
    let mut bench = Bench::new();
    let mut scene = at_a_table(1.05, 0.2);
    for goal in scene.goals.iter_mut().filter(|goal| goal.kind == ContactKind::Touch) {
        goal.gap = -0.01;
    }
    let report = bench.solve(&scene, 200);
    assert!(report.settled && report.deepest < 1e-4, "{report:?}");
    let [hands, rest] = [true, false].map(|hands| deepest(&scene, &bench.pose(0), |id| is_hand(id) == hands));
    assert!(hands > 0.01 && rest < 1e-3, "{hands} and {rest}");

    // And a table that nobody touches holds off a hand whose clip has it in there.
    let mut scene = at_a_table(0.85, 0.0);
    scene.goals.truncate(4);
    scene.obstacles[0] = block(Vec3::new(-0.35, 0.8, 0.0), Vec3::new(0.08, 0.02, 0.3));
    let before = deepest(&scene, &scene.targets[0], |_| true);
    let report = bench.solve(&scene, 200);
    let after = deepest(&scene, &bench.pose(0), |_| true);
    assert!(before > 0.01 && after < 1e-3 && report.settled, "{before} to {after}: {report:?}");
}

/// A whole body goes back from what its clip has it in: a wall, a post, a ball.
#[test]
fn somebody_in_an_obstacle_is_moved_out() {
    let mut bench = Bench::new();
    let at = |x, y, z| Frame { translation: Vec3::new(x, y, z), rotation: Quat::IDENTITY };
    let post = Solid::Capsule { half: 1.5, radius: 0.1 };
    let ball = Solid::Capsule { half: 0.0, radius: 0.3 };
    for (name, obstacle) in [
        ("a wall", block(Vec3::new(0.0, 1.0, 0.58), Vec3::new(2.0, 1.0, 0.5))),
        ("a wall behind", block(Vec3::new(0.0, 1.0, -0.58), Vec3::new(2.0, 1.0, 0.5))),
        ("a post", Obstacle { shape: post, at: at(0.05, 1.0, 0.15), key: 1 }),
        ("a ball", Obstacle { shape: ball, at: at(0.0, 1.2, 0.35), key: 1 }),
    ] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        scene.goals.clear();
        scene.obstacles.push(obstacle);
        let before = deepest(&scene, &scene.targets[0], |_| true);
        let report = bench.solve(&scene, 200);
        let after = deepest(&scene, &bench.pose(0), |_| true);
        assert!(before > 0.01, "{name} is in nobody's way: {before}");
        assert!(report.settled && report.deepest < 1e-4 && after < 1e-3, "{name}: {after}, {report:?}");
    }
}

/// Whether a line that goes from `before` to `after` passes through a long bar on its way, by its side of it as seen along
/// the bar.
fn passes(before: [Vec3; 2], after: [Vec3; 2], bar: &Obstacle) -> bool {
    let along = quat_rotate(bar.at.rotation, Vec3::Y);
    let side = |t: f32| {
        let [a, b] = [0, 1].map(|k| {
            let from = before[k].lerp(after[k], t) - bar.at.translation;
            from - along * from.dot(along)
        });
        let way = b - a;
        let share = -a.dot(way) / way.length_squared();
        (a.cross(b).dot(along), (0.0..=1.0).contains(&share))
    };
    let mut last = side(0.0).0;
    (1..=20).any(|k| {
        let (now, beside) = side(k as f32 / 20.0);
        let through = last * now < 0.0 && beside;
        last = now;
        through
    })
}

/// Flesh gives way: a hip stands that much in a wall and no more.
#[test]
fn flesh_gives_against_an_obstacle() {
    let mut bench = Bench::new();
    for gives in [0.0, 0.012] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        scene.body = person_with_flesh(1.0, &[(ProxyId::Pelvis, gives)][..usize::from(gives > 0.0)]);
        scene.obstacles.push(block(Vec3::new(0.0, 0.92, 0.27), Vec3::new(1.0, 0.03, 0.2)));
        let hip = |pose: &Pose| deepest(&scene, pose, |id| id == ProxyId::Pelvis);
        let before = hip(&scene.targets[0]);
        let report = bench.solve(&scene, 200);
        let after = hip(&bench.pose(0));
        assert!(before > 0.025 && report.settled && report.deepest < 1e-4, "{before}: {report:?}");
        assert!((after - gives).abs() < 1e-3, "{after} m deep, and it gives {gives}");
    }
}

/// Somebody asked to put a palm there, past a level bar at that height, that far in front of them and tilted so much.
fn past_a_bar([height, far, tilt]: [f32; 3], to: Vec3) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let there = Site::At(Place { point: to, normal: Vec3::NEG_Z, tangent: Vec3::Y });
    scene.add(goal(ContactKind::Grip, [on(0, 1.0, "palm", Right), there]));
    let rotation = quat_from_axis_angle(Vec3::Z, std::f32::consts::FRAC_PI_2 + tilt);
    let at = Frame { translation: Vec3::new(0.0, height, far), rotation };
    scene.obstacles.push(Obstacle { shape: Solid::Capsule { half: 1.0, radius: 0.008 }, at, key: 1 });
    scene
}

/// How many capsules go through the first obstacle in any of the first 16 steps, and how many of those steps left
/// something out.
fn go_through(scene: &Scene, bench: &mut Bench) -> [usize; 2] {
    let (mut before, mut through, mut left_out) = (scene.targets[0], 0, 0);
    for iterations in 1..=16 {
        left_out += usize::from(bench.solve(scene, iterations).left_out > 0);
        let after = bench.pose(0);
        let [from, to] = [&before, &after].map(|pose| lines(scene, pose));
        through += from.iter().zip(&to).filter(|(a, b)| passes(a.1, b.1, &scene.obstacles[0])).count();
        before = after;
    }
    [through, left_out]
}

const BARS: [[f32; 3]; 5] =
    [[1.0, 0.25, 0.0], [1.1, 0.3, 0.0], [1.2, 0.3, 0.3], [1.25, 0.3, 0.2], [1.2, 0.25, 0.4]];
const PAST_THEM: [Vec3; 3] =
    [Vec3::new(-0.15, 1.25, 0.5), Vec3::new(-0.2, 1.05, 0.55), Vec3::new(0.05, 1.35, 0.45)];

/// No step takes an arm through a bar as thin as a finger, though a cold start's go farther than from one side of it to
/// the other. The arms are asked behind it, and end on the side that they came from.
#[test]
fn a_thin_bar_holds() {
    let mut bench = Bench::new();
    let mut in_the_way = 0;
    for bar in BARS {
        for to in PAST_THEM {
            let mut scene = past_a_bar(bar, to);
            assert_eq!(go_through(&scene, &mut bench), [0, 0], "{bar:?}, to {to}");
            scene.keep_out = false;
            in_the_way += usize::from(go_through(&scene, &mut bench)[0] > 0);
        }
    }
    assert!(in_the_way >= 5, "only {in_the_way} go through where nothing holds them");
}

/// Where there's no room for every row, what a step would take past the bar gets its place from one with more room left.
#[test]
fn a_thin_bar_holds_in_a_full_room() {
    let mut bench = Bench::with(Room { rows: 24, ..Room::EIGHT });
    let mut left_out = 0;
    for bar in BARS {
        for to in PAST_THEM {
            let [through, full] = go_through(&past_a_bar(bar, to), &mut bench);
            assert_eq!(through, 0, "{bar:?}, to {to}");
            left_out += full;
        }
    }
    assert!(left_out > 100, "the room is full in only {left_out} steps");
}

/// A shoulder and an elbow that turn against each other leave the hand where it is and swing the elbow to the other side.
/// No bar as thin as a finger is passed by that, though a cold start's first step would go past it.
#[test]
fn turns_that_cancel_carry_nothing_through() {
    let mut bench = Bench::new();
    for point in [Vec3::new(-0.2, 1.3, 0.35), Vec3::new(-0.1, 1.15, 0.3), Vec3::new(-0.2, 1.05, 0.25)] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        let held = Site::At(Place { point, normal: Vec3::NEG_Z, tangent: Vec3::Y });
        scene.add(goal(ContactKind::Grip, [on(0, 1.0, "palm", Right), held]));
        assert!(bench.solve(&scene, 200).settled);
        scene.targets = bench.poses(&scene);
        // How the elbow hangs out from the line between the shoulder and the hand.
        let [shoulder, elbow, hand] =
            [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand]
                .map(|id| Body::in_model(&scene.targets[0])[id.index()].translation);
        let along = (hand - shoulder).normalize();
        let foot = shoulder + along * (elbow - shoulder).dot(along);
        let round =
            |angle, share| foot + quat_rotate(quat_from_axis_angle(along, angle), elbow - foot) * share;
        let to = Site::At(Place { point: round(1.6, 1.0), normal: Vec3::Y, tangent: Vec3::X });
        scene.add(goal(ContactKind::Grip, [on(0, 1.0, "elbow", Right), to]));
        let at = Frame { translation: round(0.8, 0.5), rotation: quat_from_rotation_arc(Vec3::Y, along) };
        scene.obstacles.push(Obstacle { shape: Solid::Capsule { half: 0.12, radius: 0.008 }, at, key: 1 });
        for keep_out in [true, false] {
            scene.keep_out = keep_out;
            let [through, _] = go_through(&scene, &mut bench);
            assert_eq!(through > 0, !keep_out, "{point}: {through} go through");
        }
    }
}

/// The order they come in changes nothing, to the bit.
#[test]
fn obstacles_go_by_their_keys() {
    let mut scene = at_a_table(1.05, 0.2);
    let post = Solid::Capsule { half: 0.6, radius: 0.05 };
    let at = Frame { translation: Vec3::new(-0.3, 1.0, 0.1), rotation: Quat::IDENTITY };
    scene.obstacles.push(Obstacle { shape: post, at, key: 9 });
    scene.obstacles.push(Obstacle { key: 5, ..block(Vec3::new(0.35, 1.0, 0.0), Vec3::new(0.05, 1.0, 0.2)) });
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 8);
    let first = bits(&scene, &bench, &report);
    scene.obstacles.reverse();
    let report = bench.solve(&scene, 8);
    assert_eq!(bits(&scene, &bench, &report), first);
}

/// What can't stand anywhere is refused, and more than there is room for.
#[test]
fn an_obstacle_is_checked() {
    let ask = |obstacles: Vec<Obstacle>| {
        let scene = Scene { obstacles, ..Scene::standing(&[(0.0, 0.0, 0.0)]) };
        let mut bench = Bench::new();
        scene.problem(8, |problem| solve(problem, &mut bench.scratch, &mut bench.out)).map(|_| ())
    };
    let fine = block(Vec3::new(0.0, 0.0, 3.0), Vec3::ONE);
    let shape = |shape| Obstacle { shape, ..fine };
    let at = |at| Obstacle { at, ..fine };
    let turn = |rotation| at(Frame { rotation, ..fine.at });
    for (obstacle, refused) in [
        (shape(Solid::Box { half: Vec3::new(1.0, -0.1, 1.0) }), Unsolved::Malformed),
        (shape(Solid::Box { half: Vec3::new(1.0, f32::INFINITY, 1.0) }), Unsolved::NotFinite),
        (shape(Solid::Capsule { half: 1.0, radius: -0.1 }), Unsolved::Malformed),
        (shape(Solid::Capsule { half: f32::NAN, radius: 0.1 }), Unsolved::NotFinite),
        (turn(Quat::from_xyzw(0.0, 0.0, 0.0, 0.0)), Unsolved::Malformed),
        (at(Frame { translation: Vec3::X * 1e6, ..fine.at }), Unsolved::Malformed),
    ] {
        assert_eq!(ask(vec![fine, obstacle]), Err(refused), "{obstacle:?}");
    }
    let many = |count: usize| (0..count as u64).map(|key| Obstacle { key, ..fine }).collect::<Vec<_>>();
    assert_eq!(ask(many(Room::EIGHT.obstacles)), Ok(()));
    assert_eq!(ask(many(Room::EIGHT.obstacles + 1)), Err(Unsolved::NoRoom));
}
