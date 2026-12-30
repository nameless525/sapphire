//! Bodies keep out of each other and of themselves, by a measure that isn't the solver's: a search over both capsules.

use std::f32::consts::PI;

use sapphire_body::{ProxyId, SegmentId};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Unsolved,
    solve,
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

/// A list with room for fewer pairs goes less far and is made more often. It leaves none out, and the pose is the same.
#[test]
fn a_short_list_does_as_well() {
    let scene = five_hold_one();
    let [mut long, mut short] = [6000, 500].map(|pairs| Bench::with(Room { pairs, ..Room::EIGHT }));
    let ended = [&mut long, &mut short].map(|bench| bench.solve(&scene, 200));
    assert!(ended.iter().all(|report| report.settled && report.left_out == 0), "{ended:?}");
    for (a, b) in long.poses(&scene).iter().zip(&short.poses(&scene)) {
        let off = apart(a, b);
        assert!(off < 1e-3, "{off} m");
    }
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

/// A keep-out's two segments end as far apart as it asks and no farther, or as deep in each other as it lets them, and
/// half way there at half weight. Everybody else keeps off as before.
#[test]
fn a_keep_out_sets_how_near_two_come() {
    let mut bench = Bench::new();
    let hand = hand_slides("breastbone", 0.05, ContactFlags::NONE);
    let [forearm, chest] = [ProxyId::RightForearm, ProxyId::LowerChest];
    let off = |scene: &Scene, bench: &Bench| {
        let own = capsules(scene, &bench.pose(0));
        let of = |id| own.iter().find(|own| own.0 == id).expect("a capsule").1;
        // The chest has two.
        gap(&of(forearm), &of(chest)).min(gap(&of(forearm), &of(ProxyId::UpperChest)))
    };
    bench.solve(&hand, 200);
    let free = off(&hand, &bench);
    assert!((0.05..0.1).contains(&free), "the arm comes near by itself: {free}");
    for asked in [0.25, 0.15, 0.05] {
        for weight in [1.0, 0.5, 0.0] {
            let mut scene = hand.clone();
            let mut keep =
                goal(ContactKind::KeepOut, [on(0, 1.0, "elbow", Right), on(0, 1.0, "waist", Left)]);
            for (site, id) in keep.ends.iter_mut().zip([forearm, chest]) {
                let Site::On { segment, .. } = site else { unreachable!() };
                *segment = id.segment();
            }
            let keep =
                scene.add(Goal { gap: asked, weight: ContactLoad::from_share(weight).unwrap(), ..keep });
            let report = bench.solve(&scene, 200);
            let (found, met) = (off(&scene, &bench), bench.out.goal(keep));
            assert!(report.settled && report.deepest < 1e-4, "{asked}, {weight}: {report:?}");
            let wanted = free.max(asked * weight);
            assert!((found - wanted).abs() < 1e-3, "{asked}, {weight}: {found}, not {wanted}");
            assert!(
                (met.gap - (asked - found).max(0.0)).abs() < 1e-4 && met.pull == 0.0,
                "{asked}, {weight}: {met:?}"
            );
        }
    }

    // And nearer than they'd come by themselves, where all that would be in the way may.
    let mut two = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.15, PI)]);
    two.goals.clear();
    let [one, other] = [0, 1].map(|member| capsules(&two, &two.targets[member]));
    let mut asked = Vec::new();
    for ((a, x), (b, y)) in one.iter().flat_map(|a| other.iter().map(move |b| (a, b))) {
        let pair = [a.segment(), b.segment()];
        if gap(x, y) < 0.05 && !asked.contains(&pair) {
            asked.push(pair);
            let Site::On { place, .. } = on(0, 1.0, "waist", Left) else { unreachable!() };
            let ends = [0, 1].map(|member| Site::On { member: member as u8, segment: pair[member], place });
            two.add(Goal { gap: -0.02, ..goal(ContactKind::KeepOut, ends) });
        }
    }
    let report = bench.solve(&two, 200);
    let poses = bench.poses(&two);
    two.goals.clear();
    let deep = deepest(&two, &poses);
    assert!(report.settled && (0.019..0.0205).contains(&deep), "{deep}: {report:?}");
}

/// What two segments could never keep is refused.
#[test]
fn a_keep_out_is_for_two_that_can_be_apart() {
    use SegmentId as S;
    let Site::On { place, .. } = on(0, 1.0, "waist", Left) else { unreachable!() };
    let of = |member, segment| Site::On { member, segment, place };
    let ask = |ends: [Site; 2]| {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.8, PI)]);
        scene.add(goal(ContactKind::KeepOut, ends));
        let mut bench = Bench::new();
        scene.problem(8, |problem| solve(problem, &mut bench.scratch, &mut bench.out)).map(|_| ())
    };
    for ends in [
        [of(0, S::Head), Site::At(place)],
        [of(0, S::Head), of(0, S::Head)],
        [of(0, S::LeftForearm), of(0, S::LeftHand)],
        [of(0, S::LeftClavicle), of(1, S::Head)],
        [of(0, S::Head), of(2, S::Head)],
    ] {
        assert_eq!(ask(ends), Err(Unsolved::Mismatched), "{ends:?}");
    }
    assert_eq!(ask([of(0, S::Head), of(1, S::Head)]), Ok(()));
    assert_eq!(ask([of(0, S::LeftHand), of(0, S::Head)]), Ok(()));
}

/// A pose that's held goes with its clip and doesn't shiver, though what touches comes and goes from tick to tick: over 60
/// ticks nothing moves more than 3 mm farther in one than the clip itself does.
///
/// Each tick starts from its clip here. A palm on their own chest, a ring of six and seven who hold one have more than
/// one pose to end in, and go from one to another when they start so.
#[test]
fn a_held_pose_doesnt_shiver() {
    let mut bench = Bench::new();
    let several = ["a palm on their own chest", "a ring of six", "seven hold one"];
    let cases = cases().into_iter().filter(|(name, ..)| !several.contains(name));
    for (name, _, scene) in cases.chain([("a hug", 8, hug())]) {
        let mut last: Option<(Vec<Pose>, Vec<Pose>)> = None;
        for tick in 0..=60 {
            let now = playing(&scene, tick);
            assert!(bench.solve(&now, 200).settled, "{name}, {tick}");
            let held = bench.poses(&now);
            if let Some((clip, before)) = &last {
                let most =
                    |a: &[Pose], b: &[Pose]| a.iter().zip(b).map(|(a, b)| apart(a, b)).fold(0.0, f32::max);
                let [own, moved] = [most(clip, &now.targets), most(before, &held)];
                assert!(moved < own + 3e-3, "{name}, {tick}: {moved} m, and the clip {own}");
            }
            last = Some((now.targets, held));
        }
    }
}

/// Two whose planted feet are in each other end with them side by side: each foot gives way by a few millimetres.
#[test]
fn feet_that_overlap_are_moved_apart() {
    let mut bench = Bench::new();
    for (x, z, yaw) in [(0.2, 0.05, 0.0), (0.0, 0.3, PI)] {
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (x, z, yaw)]);
        assert!(deepest(&scene, &scene.targets) > 0.01);
        let report = bench.solve(&scene, 200);
        let (deep, open) = (deepest(&scene, &bench.poses(&scene)), bench.widest(&scene));
        assert!(report.settled && deep < 1e-3 && open < 3e-3, "{x}, {z}: {deep}, {open}, {report:?}");
    }
}

/// Two whose clips have them ten centimetres deep in each other, face to face and with their feet planted, are out of
/// each other within a tick. Their roots go no farther than they may, and what that leaves is taken from the feet.
#[test]
fn two_deep_in_each_other_come_out() {
    let mut bench = Bench::new();
    for off in [0.1, 0.12, 0.15] {
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, off, PI)]);
        assert!(deepest(&scene, &scene.targets) > 0.06, "{off}: {}", deepest(&scene, &scene.targets));
        for (iterations, most) in [(8, 3e-3), (200, 1e-3)] {
            let report = bench.solve(&scene, iterations);
            let poses = bench.poses(&scene);
            let deep = deepest(&scene, &poses);
            assert!(deep < most && report.gave_up == 0, "{off} at {iterations}: {deep}, {report:?}");
            assert!(bench.widest(&scene) < 0.03, "{off} at {iterations}: {}", bench.widest(&scene));
            for (pose, target) in poses.iter().zip(&scene.targets) {
                let moved = pose[0].translation.distance(target[0].translation);
                assert!(moved < 0.253, "{off} at {iterations}: {moved}");
            }
        }
    }
}

/// People on the very same spot have no way out that's nearer than another. What they get is a pose all the same, no
/// farther from its target than a root goes, the same one every time, and a report that doesn't call it settled.
#[test]
fn on_one_spot_everybody_still_has_a_pose() {
    let mut bench = Bench::new();
    for places in [
        vec![(0.0, 0.0, 0.0); 2],
        vec![(0.0, 0.0, 0.0), (0.0, 0.0, PI)],
        vec![(0.0, 0.0, 0.0), (0.16, 0.0, 0.0)],
        vec![(0.0, 0.0, 0.0); 3],
    ] {
        for planted in [true, false] {
            let mut scene = Scene::standing(&places);
            if !planted {
                scene.goals.clear();
            }
            let report = bench.solve(&scene, 8);
            assert!(report.settled || report.iterations == 8 || report.gave_up > 0, "{places:?}: {report:?}");
            for (pose, target) in bench.poses(&scene).iter().zip(&scene.targets) {
                assert!(pose.iter().all(|frame| frame.translation.is_finite() && frame.rotation.is_finite()));
                let moved = pose[0].translation.distance(target[0].translation);
                assert!(moved < 0.3, "{places:?}: {moved}, {report:?}");
            }
            let met = (0..scene.goals.len()).map(|goal| bench.out.goal(goal));
            assert!(report.cost.is_finite() && met.into_iter().all(|met| (met.gap + met.pull).is_finite()));
            let first = bits(&scene, &bench, &report);
            let again = bench.solve(&scene, 8);
            assert_eq!(bits(&scene, &bench, &again), first, "{places:?}");
        }
    }
}

/// Where the list has no room for every pair, those that are farthest off are left out, and the report says how many.
#[test]
fn a_full_list_leaves_out_the_farthest_pairs() {
    let scene = handshake(0.75, 1.0);
    let mut all = Bench::new();
    assert_eq!(all.solve(&scene, 8).left_out, 0);
    let mut few = Bench::with(Room { pairs: 5, ..Room::EIGHT });
    let report = few.solve(&scene, 8);
    assert!(report.left_out > 0 && report.settled, "{report:?}");
    for (a, b) in all.poses(&scene).iter().zip(&few.poses(&scene)) {
        let off = apart(a, b);
        assert!(off < 1e-4, "{off} m");
    }
}
