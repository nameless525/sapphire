//! Bodies keep out of each other and of themselves, by a measure that isn't the solver's: a search over both capsules.

use std::f32::consts::PI;

use sapphire_body::{ProxyId, SegmentId};
use sapphire_contact::ContactKind;
use sapphire_contact_solver::{
    Free, Goal, Member, Place, Problem, Report, Room, Scratch, Site, Solution, solve,
};
use sapphire_math::Vec3;

mod common;
use common::*;

/// A capsule where a pose has it: its ends and its radii there.
type Capsule = ([Vec3; 2], [f32; 2]);

fn capsules(scene: &Scene, pose: &Pose) -> Vec<(ProxyId, Capsule)> {
    let model = sapphire_body::Body::in_model(pose);
    let place = |&id: &ProxyId| {
        let proxy = scene.body.proxy(id);
        let frame = model[id.segment().index()];
        let ends = [proxy.a, proxy.b].map(|end| frame.translation + frame.rotation * Vec3::from_array(end));
        (id, (ends, [proxy.radius_a, proxy.radius_b]))
    };
    ProxyId::ALL.iter().map(place).collect()
}

/// How far two are off each other, below zero where they overlap, within a hundredth of a millimetre.
fn gap(a: &Capsule, b: &Capsule) -> f32 {
    let least = |of: &dyn Fn(f32) -> f32| {
        let [mut low, mut high] = [0.0f32, 1.0];
        for _ in 0..40 {
            let [x, y] = [low + (high - low) * 0.382, low + (high - low) * 0.618];
            if of(x) < of(y) { high = y } else { low = x }
        }
        of((low + high) * 0.5)
    };
    let ball = |c: &Capsule, at: f32| (c.0[0].lerp(c.0[1], at), c.1[0] + (c.1[1] - c.1[0]) * at);
    least(&|s| {
        let (at, radius) = ball(a, s);
        least(&|t| {
            let (other, thick) = ball(b, t);
            at.distance(other) - radius - thick
        })
    })
}

/// How deep any two members are in each other, but for hands and for what a contact joins.
fn deepest(scene: &Scene, poses: &[Pose]) -> f32 {
    let bodies: Vec<_> = poses.iter().map(|pose| capsules(scene, pose)).collect();
    let on = |site| if let Site::On { segment, .. } = site { segment } else { SegmentId::Pelvis };
    let joined: Vec<_> = scene.goals.iter().map(|goal| goal.ends.map(on)).collect();
    let mut deepest = 0.0f32;
    for (m, one) in bodies.iter().enumerate() {
        for (a, x) in one {
            for (b, y) in bodies[m + 1..].iter().flatten() {
                let hand = [a, b].iter().any(|id| matches!(id, ProxyId::LeftHand | ProxyId::RightHand));
                if !hand && !joined.contains(&[a.segment(), b.segment()]) {
                    deepest = deepest.max(-gap(x, y));
                }
            }
        }
    }
    deepest
}

/// Two face to face and chest to chest, who each lay both palms on the other's back, with their arms open for it.
fn hug() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.32, PI)]);
    // One arm of each over the other's and one under, as people do.
    for target in &mut scene.targets {
        for (upper, forearm, side, up) in [
            (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0, 1.75),
            (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0, 1.0),
        ] {
            turn(target, upper, Vec3::NEG_X, up);
            turn(target, upper, Vec3::Y, 0.6 * side);
            turn(target, forearm, Vec3::NEG_X, 0.3);
        }
    }
    for (member, other) in [(0, 1), (1, 0)] {
        for side in [Left, Right] {
            let ends = [on(member, 1.0, "palm", side), on(other, 1.0, "shoulder blade", side)];
            scene.add(Goal { slide: 0.05, ..goal(ContactKind::Touch, ends) });
        }
    }
    scene
}

/// Nobody is in anybody in any case, once it has settled, and the report says so as the search does.
#[test]
fn nobody_is_in_anybody() {
    let mut bench = Bench::new();
    for (name, _, scene) in cases().into_iter().chain([("a hug", 8, hug())]) {
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.deepest < 2e-3, "{name}: {report:?}");
        let deep = deepest(&scene, &bench.poses(&scene));
        assert!(deep < 2e-3, "{name}: {deep} m deep, {report:?}");
    }
}

/// Arms go round a back and not through it, which without the pairs they do.
#[test]
fn a_hug_goes_round() {
    let (mut bench, mut scene) = (Bench::new(), hug());
    bench.solve(&scene, 200);
    let round = bench.widest(&scene);
    assert!(deepest(&scene, &bench.poses(&scene)) < 2e-3 && round < 0.03, "{round}");
    scene.keep_out = false;
    let report = bench.solve(&scene, 200);
    assert!(deepest(&scene, &bench.poses(&scene)) > 0.03 && report.deepest == 0.0, "{report:?}");
}

/// Two whose clips have them in each other are moved apart, though nobody asked for anything.
#[test]
fn clips_that_overlap_are_moved_apart() {
    let mut bench = Bench::new();
    for off in [0.1, 0.15] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.05, off, PI)]);
        scene.goals.clear();
        assert!(deepest(&scene, &scene.targets) > 0.02);
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.deepest < 1e-4, "{report:?}");
        let deep = deepest(&scene, &bench.poses(&scene));
        assert!(deep < 1e-3, "{off}: {deep} m deep");
    }
}

/// What a clip has of its own body stays as it is, however deep an arm is in the side.
#[test]
fn a_clip_may_touch_itself() {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    turn(&mut scene.targets[0], SegmentId::RightUpperArm, Vec3::Z, 0.35);
    let own = capsules(&scene, &scene.targets[0]);
    let of = |id| &own.iter().find(|own| own.0 == id).expect("a capsule").1;
    assert!(gap(of(ProxyId::RightForearm), of(ProxyId::Abdomen)) < -0.01, "the arm is in the side");
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 8);
    assert!(report.settled && report.iterations < 2 && report.deepest < 1e-6, "{report:?}");
    assert!(apart(&scene.targets[0], &bench.pose(0)) < 1e-5);
}
