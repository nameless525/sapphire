//! What a solve must come to, on made-up people who only have the contacts they're given: nothing keeps bodies apart
//! yet, so the cases are ones that needn't.

#![expect(clippy::print_stderr, reason = "how near the straight limbs come is the figure owed")]

use std::f32::consts::PI;
use std::thread;

use sapphire_body::{Body, SegmentId};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start,
    Unsolved, check_target, solve,
};
use sapphire_math::det::{cos, quat_from_axis_angle, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Quat, Vec3};

mod common;
use common::*;

#[test]
fn two_shake_hands() {
    let scene = handshake(0.75, 1.0);
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 8);
    assert!(report.settled, "{report:?}");
    // The hands' goal is the last, after eight places of the feet.
    let hands = scene.goals.len() - 1;
    assert!(bench.gap(&scene, hands) < 5e-4, "{}", bench.gap(&scene, hands));
    for foot in 0..hands {
        assert!(bench.gap(&scene, foot) < 1e-4, "a foot slid by {}", bench.gap(&scene, foot));
    }
    let [a, b] = scene.goals[hands].ends.map(|site| whereabouts(&bench.poses(&scene), &site));
    assert!((a.normal + b.normal).length() < 2e-3, "palm to palm: {} and {}", a.normal, b.normal);
    let met = bench.out.goal(hands);
    assert!((met.gap - bench.gap(&scene, hands)).abs() < 1e-5 && met.turn_left < 2e-3, "{met:?}");
}

/// What a contact joins isn't kept apart: a grip that presses into an arm gets as deep as it asks.
#[test]
fn a_grip_may_press_in() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.6, PI)]);
    let hand = scene.grip((0, "palm", Right), (1, "upper arm", Left));
    scene.goals[hand].gap = -0.015;
    let report = bench.solve(&scene, 200);
    let met = bench.out.goal(hand);
    assert!(report.settled && met.gap < 1e-3, "{met:?}, {report:?}");
}

/// A hold at any share of its weight closes about that share of the way.
#[test]
fn a_gap_closes_evenly_as_a_hold_ramps() {
    let mut bench = Bench::new();
    let mut gap = |weight: f32| {
        let scene = handshake(0.75, weight);
        bench.solve(&scene, 40);
        let last = scene.goals.len() - 1;
        (bench.gap(&scene, last), bench.out.goal(last))
    };
    let (whole, idle) = gap(0.0);
    assert_eq!(idle.pull, 0.0, "a weight of nothing pulls nothing");
    assert!((idle.gap - whole).abs() < 1e-5, "and its gap is still told");
    for fifths in 1..=5 {
        let weight = fifths as f32 / 5.0;
        let left = gap(weight).0 / whole;
        assert!((left - (1.0 - weight)).abs() < 0.1, "at {weight}: {left} of the way is left");
    }
}

/// Half a hold closes about half of the way whichever way that lies, and half of the turn with it. A bent arm gives far
/// more one way than another, by itself or with a body behind it.
#[test]
fn half_a_hold_closes_half_of_any_way() {
    use SegmentId as S;
    let mut bench = Bench::new();
    let an_arm = S::ALL.iter().fold(Free::ALL.holding_root(), |free, &id| match id {
        S::RightClavicle | S::RightUpperArm | S::RightForearm | S::RightHand => free,
        _ => free.holding(id),
    });
    let ways =
        (0..27).filter(|&at| at != 13).map(|at| [at % 3, at / 3 % 3, at / 9].map(|to| to as f32 - 1.0));
    for (way, turned, free) in ways.flat_map(|way| {
        [(false, Free::ALL), (true, Free::ALL), (false, an_arm), (true, an_arm)].map(|(t, f)| (way, t, f))
    }) {
        let way = Vec3::from_array(way).normalize();
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        scene.free[0] = free;
        turn(&mut scene.targets[0], S::RightUpperArm, Vec3::X, -0.5);
        turn(&mut scene.targets[0], S::RightForearm, Vec3::X, -PI / 2.0);
        let palm = on(0, 1.0, "palm", Right);
        let mut there = whereabouts(&scene.targets, &palm);
        there.point += way * 0.1;
        there.normal = -there.normal;
        if turned {
            let about = there.normal.cross(way).try_normalize().unwrap_or(there.tangent);
            let by = quat_from_axis_angle(about, 0.3);
            (there.normal, there.tangent) = (quat_rotate(by, there.normal), quat_rotate(by, there.tangent));
        }
        let hand = scene.add(goal(ContactKind::Grip, [palm, Site::At(there)]));
        scene.goals[hand].flags = if turned { ContactFlags::ALIGN_FRAME } else { ContactFlags::NONE };
        scene.goals[hand].weight = ContactLoad::from_share(0.5).expect("a half");
        let report = bench.solve(&scene, 40);
        let met = bench.out.goal(hand);
        let half = |left: f32, whole: f32, most: f32| (0.4..most).contains(&(left / whole));
        assert!(report.settled && half(met.gap, 0.1, 0.55), "{way}, {turned}: {met:?}, {report:?}");
        // A facing gives up sooner than a place.
        assert!(!turned || half(met.turn_left, 0.3, 0.58), "{way}: {met:?}");
    }
}

/// Hands that can't meet: the feet stay, the hips come along as far as they may, and the rest is left open.
#[test]
fn a_hold_out_of_reach_leaves_the_feet() {
    let scene = handshake(3.0, 1.0);
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 200);
    let hands = scene.goals.len() - 1;
    assert!(bench.gap(&scene, hands) > 0.3);
    for foot in 0..hands {
        assert!(bench.gap(&scene, foot) < 1.5e-4, "a foot slid by {}", bench.gap(&scene, foot));
    }
    // A grip pulls with 3 at most, however far it is.
    assert!((bench.out.goal(hands).pull - 3.0).abs() < 1e-2, "{:?}", bench.out.goal(hands));
    assert!(report.past_limit < 2.0 * PI / 180.0, "{report:?}");
    // Each would have to go farther toward the other than it may.
    let wants = [0, 1].map(|member| bench.out.root_wants(member));
    assert!(wants[0].z > 0.5 && wants[1].z < -0.5, "{wants:?}");
}

/// The most a hold pulls goes by its weight: at a third, one that's far out of reach comes near a third of it and no
/// nearer.
#[test]
fn a_hold_under_way_pulls_by_its_weight() {
    let scene = handshake(30.0, 1.0 / 3.0);
    let mut bench = Bench::new();
    bench.solve(&scene, 200);
    let hands = bench.out.goal(scene.goals.len() - 1);
    assert!((0.9..1.0).contains(&hands.pull), "{hands:?}");
}

/// A pelvis stops 0.25 m and 20° from its clip, and the report says so.
#[test]
fn a_root_stops_at_its_limit() {
    let mut bench = Bench::new();
    let mut scene = low_ground();
    let report = bench.solve(&scene, 200);
    assert_eq!(report.root_stopped, 1, "{report:?}");
    assert!(bench.widest(&scene) < 5e-4, "the feet reach: {}", bench.widest(&scene));

    scene.goals.clear();
    // Pulled by the breastbone to a place two metres off.
    let chest = on(0, 1.0, "breastbone", Left);
    let mut away = whereabouts(&scene.targets, &chest);
    away.point += Vec3::new(2.0, -0.5, 0.3);
    scene.add(goal(ContactKind::Support, [chest, Site::At(away)]));
    let report = bench.solve(&scene, 200);
    let (target, pose) = (&scene.targets[0][0], &bench.pose(0)[0]);
    let (moved, lean) =
        (pose.translation.distance(target.translation), between(target.rotation, pose.rotation));
    assert_eq!(report.root_stopped, 1);
    assert!(moved < 0.2515 && lean < 20.5 * PI / 180.0, "{moved} m, {lean} rad");
    assert!(moved > 0.249 || lean > 19.9 * PI / 180.0, "it goes as far as it may: {moved} m, {lean} rad");
    let wants = bench.out.root_wants(0);
    assert!(wants.x > 1.0, "and would go on: {wants}");
}

/// Somebody who may only move and lean as a whole, asked far past both limits, goes round along them to where they are
/// nearest.
#[test]
fn a_root_goes_round_its_limits() {
    let mut bench = Bench::new();
    let still = SegmentId::ALL[1..].iter().fold(Free::ALL, |free, &id| free.holding(id));
    for way in [Vec3::new(0.6, 0.0, 0.3), Vec3::new(-0.4, 0.5, 0.0), Vec3::new(0.0, -0.7, -0.5)] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
        scene.goals.clear();
        scene.free[0] = still;
        let palm = on(0, 1.0, "palm", Right);
        let mut there = whereabouts(&scene.targets, &palm);
        there.point += way;
        scene.add(goal(ContactKind::Support, [palm, Site::At(there)]));
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.iterations < 20 && report.root_stopped == 1, "{way}: {report:?}");
    }
}

/// Every case settles from the clips alone, with its contacts met and its joints inside their limits.
#[test]
fn every_case_finds_its_balance() {
    // In the ring each is tied to the next all the way round, and its first step has 11,200 numbers.
    let mut bench = Bench::with(Room { numbers: 12_000, ..Room::EIGHT });
    for (name, _, scene) in cases() {
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.gave_up == 0 && report.deepest < 1e-4, "{name}: {report:?}");
        assert!(report.left_out == 0 && report.crossing == 0, "{name}: {report:?}");
        assert!(report.past_limit < 1e-4, "{name}: {report:?}");
        if !name.contains("half weight") {
            assert!(bench.widest(&scene) < 1.2e-3, "{name}: {}", bench.widest(&scene));
        }
        for member in 0..scene.targets.len() {
            // By the body's own reading, against its limits as its clip widens them.
            let widened = scene.body.limits_widened_to(&scene.targets[member]);
            let read = scene.body.read_limits(&bench.pose(member));
            for (s, read) in read.iter().enumerate() {
                let own = scene.body.segment(SegmentId::ALL[s]).limit;
                if let Some(read) = read.filter(|_| widened[s] == own) {
                    assert!(read.past() < 1e-3, "{name}, member {member}, {:?}: {read:?}", SegmentId::ALL[s]);
                }
            }
        }
    }
}

#[test]
fn nothing_asked_is_nothing_moved() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 1.0, PI)]);
    scene.goals.clear();
    let report = bench.solve(&scene, 8);
    assert!(report.settled && report.iterations == 0 && report.cost == 0.0, "{report:?}");
    assert_eq!(bench.poses(&scene), scene.targets);
    // Feet that stand where they are asked to be need nothing either.
    let scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let report = bench.solve(&scene, 8);
    assert!(report.settled && apart(&bench.pose(0), &scene.targets[0]) < 1e-5, "{report:?}");
}

/// What an answer says of itself is so after any number of iterations, settled or not.
#[test]
fn a_report_is_true_before_it_settles() {
    let mut bench = Bench::new();
    let mut stopped = 0;
    let far = [("hands 3 m apart", 8, handshake(3.0, 0.7)), ("eight holds on two", 8, many_faced(8))];
    for (name, _, scene) in cases().into_iter().chain(far) {
        for iterations in 0..=20 {
            let report = bench.solve(&scene, iterations);
            for (goal, asked) in scene.goals.iter().enumerate() {
                let most = if asked.kind == ContactKind::Support { 30.0 } else { 3.0 } * asked.weight.share();
                let met = bench.out.goal(goal);
                assert!(met.pull <= most, "{name}, {iterations}, goal {goal}: {met:?}");
                assert!((met.gap - bench.gap(&scene, goal)).abs() < 1e-5, "{name}, {iterations}: {met:?}");
            }
            for (member, target) in scene.targets.iter().enumerate() {
                let (from, to) = (target[0], bench.pose(member)[0]);
                let share = (from.translation.distance(to.translation) / 0.25)
                    .max(between(from.rotation, to.rotation) / 20.0f32.to_radians());
                let says = report.root_stopped >> member & 1 != 0;
                stopped += usize::from(says);
                assert!(
                    says == (share > 0.995) || (share - 0.995).abs() < 1e-4,
                    "{name}, {iterations}, member {member}: at {share} of its limit, {report:?}"
                );
            }
        }
    }
    assert!(stopped > 10, "{stopped} stopped roots");
}

/// With no iterations everybody stays as they are, also whoever has a straight arm to bend.
#[test]
fn no_iterations_move_nothing() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    scene.targets[0][SegmentId::RightForearm.index()].rotation = Quat::IDENTITY;
    let palm = on(0, 1.0, "palm", Right);
    let mut nearer = whereabouts(&scene.targets, &palm);
    nearer.point.y += 0.15;
    let hand = scene.add(goal(ContactKind::Grip, [palm, Site::At(nearer)]));
    let report = bench.solve(&scene, 0);
    assert!(!report.settled && report.iterations == 0, "{report:?}");
    assert_eq!(bench.poses(&scene), scene.targets);
    assert!((bench.out.goal(hand).gap - 0.15).abs() < 1e-5, "{:?}", bench.out.goal(hand));
}

/// Goals that nothing can change stay as open as they are, and don't spoil those beside them.
#[test]
fn what_nobody_can_move_is_left_as_it_is() {
    let mut bench = Bench::new();
    let mut plain = handshake(0.75, 1.0);
    let alone = bench.solve(&plain, 40);
    let poses = bench.poses(&plain);

    // One hand's palm on the back of the same hand.
    let palm = on(0, 1.0, "palm", Right);
    let Site::On { member, segment, mut place } = palm else { unreachable!() };
    place.point.x += 0.03;
    let inside = plain.add(goal(ContactKind::Grip, [palm, Site::On { member, segment, place }]));
    assert_eq!(bench.solve(&plain, 40).iterations, alone.iterations);
    assert_eq!(bench.poses(&plain), poses, "a hand that holds itself changes nothing");
    assert!((bench.out.goal(inside).gap - 0.03).abs() < 1e-6);
    assert_eq!(bench.out.goal(inside).pull, 0.0);

    // Two who are held where they stand, and one who isn't.
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.9, 0.0, 0.0)]);
    let still = scene.grip((0, "palm", Right), (1, "palm", Right));
    let moves = scene.grip((2, "palm", Right), (0, "palm", Left));
    let before = [still, moves].map(|goal| {
        let [a, b] = scene.goals[goal].ends.map(|site| whereabouts(&scene.targets, &site));
        a.point.distance(b.point)
    });
    (scene.free[0], scene.free[1]) = (Free::NONE, Free::NONE);
    let report = bench.solve(&scene, 40);
    assert!(report.settled, "{report:?}");
    assert_eq!(bench.poses(&scene)[..2], scene.targets[..2], "who is held doesn't move");
    assert!((bench.out.goal(still).gap - before[0]).abs() < 1e-5);
    assert!(before[1] > 0.05 && bench.out.goal(moves).gap < 5e-4, "{}", bench.out.goal(moves).gap);
}

/// A joint that's held stays as the clip has it, and the rest makes up for it.
#[test]
fn a_held_joint_doesnt_turn() {
    let mut scene = handshake(0.75, 1.0);
    scene.free[0] = Free::ALL.holding(SegmentId::RightForearm).holding(SegmentId::Pelvis).holding_root();
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 60);
    assert!(report.settled && bench.widest(&scene) < 1e-3, "{report:?}, {}", bench.widest(&scene));
    let (pose, target) = (bench.pose(0), scene.targets[0]);
    for held in [SegmentId::Pelvis, SegmentId::RightForearm].map(SegmentId::index) {
        assert_eq!(pose[held], target[held]);
    }
    assert_ne!(pose[SegmentId::RightUpperArm.index()], target[SegmentId::RightUpperArm.index()]);
}

/// The gap goes out along the surface's normal, or into it. A frame is matched whole.
#[test]
fn a_gap_and_a_frame_are_kept() {
    let mut bench = Bench::new();
    for gap in [0.05, -0.02] {
        let mut scene = handshake(0.75, 1.0);
        // Hands that point one way have their arms side by side, and so deep in each other they'd be in the way.
        scene.keep_out = false;
        let hands = scene.goals.len() - 1;
        scene.goals[hands].gap = gap;
        scene.goals[hands].flags = ContactFlags::ALIGN_FRAME;
        let report = bench.solve(&scene, 60);
        assert!(report.settled, "{report:?}");
        let [a, b] = scene.goals[hands].ends.map(|site| whereabouts(&bench.poses(&scene), &site));
        let way = a.point - b.point;
        assert!((way.dot(b.normal) - gap).abs() < 1e-3 && (way - b.normal * gap).length() < 1e-3, "{way}");
        assert!((a.normal + b.normal).length() < 3e-3, "{} and {}", a.normal, b.normal);
        assert!((a.tangent - b.tangent).length() < 1e-2, "{} and {}", a.tangent, b.tangent);
    }
}

/// A palm that faces the wrong way turns right round, and is never settled before it has.
#[test]
fn a_palm_that_faces_backwards_turns_round() {
    let mut bench = Bench::new();
    for flags in [ContactFlags::ALIGN_NORMAL, ContactFlags::ALIGN_FRAME] {
        for (away, most) in
            [(180.0f32, 30), (179.9, 30), (179.0, 30), (120.0, 12), (-179.0, 100), (-120.0, 12)]
        {
            let scene = palm_turned(quat_from_axis_angle(fingers(), away.to_radians()), flags);
            let palm = scene.goals.len() - 1;
            for iterations in (1..12).chain([most]) {
                let report = bench.solve(&scene, iterations);
                let [a, b] = scene.goals[palm].ends.map(|site| whereabouts(&bench.poses(&scene), &site));
                let mut off = a.normal.dot(-b.normal);
                if flags == ContactFlags::ALIGN_FRAME {
                    off = off.min(a.tangent.dot(b.tangent));
                }
                let right = off > cos(1.0f32.to_radians());
                assert!(right || !report.settled, "{flags:?}, {away}: settled with a cosine of {off}");
                if iterations == most {
                    let gap = bench.gap(&scene, palm);
                    assert!(right && gap < 1e-4, "{flags:?}, {away}: a cosine of {off}, {gap} m off");
                }
            }
        }
    }
}

/// A hand asked for a facing its wrist can't give stays where it's held, turned as far as it goes.
#[test]
fn a_facing_out_of_reach_leaves_the_hand_in_place() {
    let mut bench = Bench::new();
    let arm = [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand];
    let only_the_arm = (SegmentId::ALL.iter().filter(|id| !arm.contains(id)))
        .fold(Free::ALL.holding_root(), |free, &id| free.holding(id));
    let near = [-1.0, 0.0, 1.0f32];
    let ways = near.into_iter().flat_map(|x| near.map(|y| near.map(|z| Vec3::new(x, y, z)))).flatten();
    let (mut asked, mut short) = (0, 0);
    for way in ways.filter(|way| *way != Vec3::ZERO) {
        for by in [PI / 2.0, PI] {
            for free in [Free::ALL, only_the_arm] {
                let turn = quat_from_axis_angle(way.normalize(), by);
                let mut scene = palm_turned(turn, ContactFlags::ALIGN_FRAME);
                scene.free[0] = free;
                let report = bench.solve(&scene, 200);
                let palm = scene.goals.len() - 1;
                assert!(report.settled && report.past_limit < 1e-4, "{way}, {by}: {report:?}");
                assert!(bench.gap(&scene, palm) < 1e-3, "{way}, {by}: {} m off", bench.gap(&scene, palm));
                (asked, short) = (asked + 1, short + usize::from(bench.out.goal(palm).turn_left > 0.2));
            }
        }
    }
    assert_eq!(asked, 104);
    assert!(short > 52, "{short} asked for more than they can give");
}

/// A facing pulls with 0.7 at most, on an arm of 0.1 m, and what it's off by costs as much.
#[test]
fn a_facing_costs_no_more_than_it_pulls() {
    let mut bench = Bench::new();
    for (away, costs) in [(PI, 0.14), (PI / 3.0, 0.07)] {
        let turn = quat_from_axis_angle(fingers(), away);
        // As the clip has it, with the palm on its place.
        let report = bench.solve(&palm_turned(turn, ContactFlags::ALIGN_FRAME), 0);
        assert!((report.cost - costs).abs() < 1e-2 * costs, "{away}: {report:?}");
    }
}

/// What's asked of a hand goes to the hips too, by the pose weights: the offsets say what was added to each target.
#[test]
fn offsets_are_what_the_pose_adds_to_its_target() {
    let scene = handshake(0.75, 1.0);
    let mut bench = Bench::new();
    bench.solve(&scene, 8);
    for (member, target) in scene.targets.iter().enumerate() {
        let (pose, offsets) = (bench.pose(member), bench.out.offsets(member));
        for (s, (from, offset)) in target.iter().zip(offsets).enumerate() {
            let turned = quat_normalize(quat_mul(offset.rotation, from.rotation));
            assert!(between(turned, pose[s].rotation) < 1e-3, "{member}, {s}");
            assert!((from.translation + offset.translation).distance(pose[s].translation) < 1e-6);
        }
    }
}

/// Arms and legs within 5° of straight that are asked 15 cm back along themselves, all of one body or one limb alone. They're
/// asked from the start, or only once a solve goes on from another.
#[test]
fn a_straight_limb_bends() {
    let mut bench = Bench::new();
    let (mut met, mut count, mut worst) = (0, 0, 0.0f32);
    for (limb, end) in [
        ([SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand], "palm"),
        ([SegmentId::LeftUpperArm, SegmentId::LeftForearm, SegmentId::LeftHand], "palm"),
        ([SegmentId::LeftThigh, SegmentId::LeftShin, SegmentId::LeftFoot], "ball"),
    ] {
        for raised in [0.0, 0.4, 0.8, 1.2] {
            for bent in [0.0, 0.1, 1.0, 5.0, 20.0f32] {
                for whole in [false, true] {
                    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
                    let target = &mut scene.targets[0];
                    for segment in limb {
                        target[segment.index()].rotation = Quat::IDENTITY;
                    }
                    turn(target, limb[0], Vec3::X, -raised);
                    // An elbow bends about -x and a knee about x.
                    let way = if end == "palm" { -1.0 } else { 1.0 };
                    turn(target, limb[1], Vec3::X, way * bent.to_radians());
                    // The place on the hand or foot that lies on the line through the limb.
                    let place = Place { point: Vec3::ZERO, normal: Vec3::Z, tangent: Vec3::X };
                    let acting = Site::On { member: 0, segment: limb[2], place };
                    let there = whereabouts(&scene.targets, &acting).point;
                    let root = Body::in_model(&scene.targets[0])[limb[0].index()].translation;
                    let asked = there + (root - there).normalize() * 0.15;
                    if whole {
                        // The leg that's asked is no longer planted.
                        scene.goals.truncate(if end == "palm" { 4 } else { 0 });
                    } else {
                        scene.goals.clear();
                        scene.free[0] = SegmentId::ALL
                            .iter()
                            .filter(|id| !limb.contains(id))
                            .fold(Free::ALL.holding_root(), |free, &id| free.holding(id));
                    }
                    let wanted = Site::At(Place { point: asked, ..place });
                    let asked = scene.add(goal(ContactKind::Grip, [acting, wanted]));
                    for later in [false, true] {
                        if later {
                            scene.goals[asked].weight = ContactLoad::ZERO;
                            bench.tick(&mut scene, 8);
                            scene.goals[asked].weight = ContactLoad::FULL;
                        }
                        bench.solve(&scene, 8);
                        let gap = bench.gap(&scene, asked);
                        (met, count) = (met + usize::from(gap < 5e-3), count + 1);
                        worst = worst.max(gap);
                    }
                }
            }
        }
    }
    eprintln!("{met} of {count} within 5 mm, the worst {:.2} mm off", worst * 1e3);
    assert_eq!(count, 240);
    assert_eq!(met, count, "{met} of {count} within 5 mm, the worst {worst} m off");
}

/// A mirrored problem has the mirrored answer.
#[test]
fn left_and_right_are_alike() {
    let mut bench = Bench::new();
    let alone = cases().into_iter().map(|(name, _, scene)| (name, Scene { keep_out: false, ..scene }));
    for (name, scene) in alone.chain(cases().into_iter().map(|(name, _, scene)| (name, scene))) {
        let report = bench.solve(&scene, 200);
        if report.left_out > 0 {
            // Of a left and a right that are as far off, one is left out.
            continue;
        }
        let poses = bench.poses(&scene);
        let mut other = scene.clone();
        for target in &mut other.targets {
            *target = mirrored(target);
        }
        let flip = |v: Vec3| Vec3::new(-v.x, v.y, v.z);
        for site in other.goals.iter_mut().flat_map(|goal| &mut goal.ends) {
            if let Site::On { segment, .. } = site {
                *segment = segment.mirror();
            }
            let (Site::On { place, .. } | Site::At(place)) = site;
            let Place { point, normal, tangent } = *place;
            *place = Place { point: flip(point), normal: flip(normal), tangent: flip(tangent) };
        }
        let mirror = bench.solve(&other, 200);
        assert!(
            (mirror.cost - report.cost).abs() < 1e-4 * report.cost.max(1e-2),
            "{name}: {report:?}, {mirror:?}"
        );
        for (member, pose) in poses.iter().enumerate() {
            let off = apart(&mirrored(pose), &bench.pose(member));
            assert!(off < 3e-3, "{name}, member {member}: {off}");
        }
    }
}

/// The same bytes on any number of workers, whatever each solved before, and whatever order the goals came in.
#[test]
fn an_answer_is_the_same_bytes_wherever_its_solved() {
    let cases = cases();
    let one = |bench: &mut Bench, at: usize| {
        let (_, iterations, scene) = &cases[at];
        let report = bench.solve(scene, *iterations);
        bits(scene, bench, &report)
    };
    let expected: Vec<Vec<u32>> = (0..cases.len()).map(|at| one(&mut Bench::new(), at)).collect();
    for workers in [1, 2, 3, 4, 8] {
        thread::scope(|scope| {
            for worker in 0..workers {
                let (one, cases, expected) = (&one, &cases, &expected);
                scope.spawn(move || {
                    let mut bench = Bench::new();
                    // Each has its own order, and does each case twice.
                    for step in 0..2 * cases.len() {
                        let at = (step * (1 + worker % 2) + worker) % cases.len();
                        assert_eq!(one(&mut bench, at), expected[at], "{} on worker {worker}", cases[at].0);
                    }
                });
            }
        });
    }

    for (name, iterations, scene) in &cases {
        let mut turned = scene.clone();
        turned.goals.reverse();
        let (mut bench, mut other) = (Bench::new(), Bench::new());
        assert_eq!(bench.solve(scene, *iterations), other.solve(&turned, *iterations), "{name}");
        assert_eq!(bench.poses(scene), other.poses(&turned), "{name}");
        // The answers come in the caller's own order.
        let last = scene.goals.len() - 1;
        for goal in 0..=last {
            assert_eq!(bench.out.goal(goal), other.out.goal(last - goal), "{name}, goal {goal}");
        }
    }
}

/// Where a group is, and which way it faces, changes nothing but rounding.
#[test]
fn a_group_may_be_anywhere_near_its_origin() {
    let mut bench = Bench::new();
    let scene = handshake(0.75, 1.0);
    bench.solve(&scene, 40);
    let poses = bench.poses(&scene);
    let (yaw, x, z) = (1.1, 60.0, -80.0);
    let turn = quat_from_axis_angle(Vec3::Y, yaw);
    let mut away = scene.clone();
    for target in &mut away.targets {
        *target = moved(target, x, z, yaw);
    }
    for site in away.goals.iter_mut().flat_map(|goal| &mut goal.ends) {
        if let Site::At(place) = site {
            place.point = quat_rotate(turn, place.point) + Vec3::new(x, 0.0, z);
            place.normal = quat_rotate(turn, place.normal);
            place.tangent = quat_rotate(turn, place.tangent);
        }
    }
    let report = bench.solve(&away, 40);
    assert!(report.settled, "{report:?}");
    for (member, pose) in poses.iter().enumerate() {
        let off = apart(&moved(pose, x, z, yaw), &bench.pose(member));
        assert!(off < 5e-4, "member {member}: {off}");
    }
}

/// A room too small for a pose's limits leaves out those with the most room to spare, and says how many.
#[test]
fn a_full_room_leaves_out_the_farthest_limits() {
    let scene = low_ground();
    let mut bench = Bench::new();
    let whole = bench.solve(&scene, 200);
    assert_eq!(whole.left_out, 0);
    // The feet's four places are twelve rows, six of each leg's own.
    let goals = Room {
        members: 1,
        goals: 4,
        rows: 12,
        numbers: 2 * 15,
        obstacles: 0,
        pairs: 200,
        work: Room::FOUR.work,
    };
    let mut last = usize::from(u16::MAX);
    for more in [0, 3, 8] {
        let mut small = Bench::with(Room { rows: goals.rows + more, ..Room { numbers: 400, ..goals } });
        let report = small.solve(&scene, 200);
        let left_out = usize::from(report.left_out);
        assert!(left_out < last && report.cost.is_finite(), "{more} more: {report:?}");
        last = left_out;
    }
    let numbers = Bench::with(Room { rows: 60, ..goals }).solve(&scene, 200);
    assert!(numbers.left_out > 0, "the matrix is full: {numbers:?}");

    // What was asked for is never left out.
    let refuse = |room: Room| {
        let mut small = Bench::with(room);
        let refused = scene.problem(8, |problem| solve(problem, &mut small.scratch, &mut small.out));
        assert_eq!(refused, Err(Unsolved::NoRoom), "{room:?}");
    };
    refuse(Room { goals: 3, ..goals });
    refuse(Room { rows: 11, ..goals });
    refuse(Room { numbers: 29, ..goals });
    refuse(Room { members: 0, ..goals });
}

/// Goals that don't fit the matrix are refused, and never at the cost of the joints' limits. What's past a limit is
/// said, listed or not.
#[test]
fn more_goals_than_the_matrix_holds_are_refused() {
    for (room, least) in [(Room::FOUR, 10), (Room::SIX, 10), (Room::EIGHT, 20)] {
        let mut bench = Bench::with(room);
        let (mut refused, mut left_out) = (None, None);
        for count in 0..=40 {
            // Nobody's hands could be in so many places if arms were in the way.
            let scene = Scene { keep_out: false, ..many_faced(count) };
            let solved = scene.problem(40, |problem| solve(problem, &mut bench.scratch, &mut bench.out));
            match solved {
                Ok(report) => {
                    assert_eq!(refused, None, "{count} fit, and fewer didn't");
                    left_out = left_out.or((report.left_out > 0).then_some(count));
                    let mut past = 0.0f32;
                    for (member, target) in scene.targets.iter().enumerate() {
                        let widened = scene.body.limits_widened_to(target);
                        let read = scene.body.read_limits(&bench.pose(member));
                        for (s, read) in read.iter().enumerate() {
                            if widened[s] == scene.body.segment(SegmentId::ALL[s]).limit {
                                past = past.max(read.map_or(0.0, |read| read.past()));
                            }
                        }
                    }
                    assert!((report.past_limit - past).abs() < 1e-3, "{count}: {past} past, {report:?}");
                    assert!(report.left_out > 0 || past < 1e-3, "{count}: {past} past, {report:?}");
                }
                Err(Unsolved::NoRoom) => refused = refused.or(Some(count)),
                Err(error) => panic!("{count}: {error}"),
            }
        }
        eprintln!(
            "{} members' room holds {refused:?} less one, and leaves out limits from {left_out:?} on",
            room.members
        );
        assert!(refused.is_some_and(|refused| refused > least), "{refused:?}");
    }
}

#[test]
fn goals_with_as_many_rows_as_a_room_says_are_never_refused() {
    for (room, rows) in [(Room::FOUR, 73), (Room::SIX, 83), (Room::EIGHT, 89)] {
        let room = Room { goals: 200, ..room };
        assert_eq!(room.rows_beside_soles(room.members), rows);
        let mut bench = Bench::with(room);
        let mut least = usize::MAX;
        // Some of them hold a foot to the ground, and all others lay a thigh on the same leg's foot.
        for folded in 0..=rows / 3 {
            let mut fits = |count: usize| {
                let mut scene = Scene::standing(&vec![(0.0, 0.0, 0.0); room.members]);
                for at in 0..count {
                    let foot = scene.goals[0];
                    let thigh = Site::On { member: 0, segment: SegmentId::LeftThigh, place: spot("palm").1 };
                    scene.add(if at < folded { foot } else { Goal { ends: [thigh, foot.ends[0]], ..foot } });
                }
                scene.keep_out = false;
                scene.problem(0, |problem| solve(problem, &mut bench.scratch, &mut bench.out)).is_ok()
            };
            assert!(fits(rows / 3), "{room:?}: {folded} on a foot");
            least = least.min((rows / 3..).find(|&count| !fits(count + 1)).expect("some don't fit"));
        }
        // It may be careful, but not by much.
        eprintln!("{} members: {rows} rows, and {} fit", room.members, 3 * least);
        assert!(3 * least < rows + 6, "{room:?}");
    }
}

#[test]
fn a_goal_has_as_many_rows_as_it_says() {
    use ContactFlags as F;
    let (none, normal, frame) = (F::NONE, F::ALIGN_NORMAL, F::ALIGN_FRAME);
    let pins = F::PIN_TANGENT;
    for (flags, slide, rows) in [
        (none, 0.0, 3),
        (normal, 0.0, 5),
        (frame, 0.0, 6),
        (normal | frame, 0.0, 6),
        (none, 0.05, 4),
        (normal, 0.05, 6),
        (frame, 0.05, 7),
        (frame | pins, 0.05, 6),
        (none, 0.0005, 3),
    ] {
        assert_eq!(Goal::rows(ContactKind::Touch, flags, slide), rows, "{flags:?}, {slide} m");
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
        scene.goals.clear();
        let hand = scene.grip((0, "palm", Right), (1, "chest", Right));
        (scene.goals[hand].flags, scene.goals[hand].slide) = (flags, slide);
        let fits = |scene: &Scene, rows| {
            let mut bench = Bench::with(Room { rows, ..Room::EIGHT });
            scene.problem(0, |problem| solve(problem, &mut bench.scratch, &mut bench.out)).is_ok()
        };
        assert_eq!([rows - 1, rows].map(|rows| fits(&scene, rows)), [false, true], "{flags:?}, {slide} m");
        // One that only says who touches whom takes none.
        scene.goals[hand].pulls = false;
        assert!(fits(&scene, 0), "{flags:?}, {slide} m");
    }
    assert_eq!(Goal::rows(ContactKind::KeepOut, frame, 0.05), 0);
    // What a group's budget counts on: a pin costs what no slide does, and more is never cheaper.
    let costs = |flags, slide| Goal::rows(ContactKind::Touch, flags, slide);
    let facings = [none, normal, frame, normal | frame];
    for flags in facings {
        for slide in [0.0, 0.0005, 0.05] {
            assert_eq!(costs(flags | pins, slide), costs(flags, 0.0), "{flags:?}, {slide} m");
            assert!(costs(flags, slide) >= costs(flags, 0.0), "{flags:?}, {slide} m");
            for more in facings {
                assert!(
                    costs(flags | more, slide) >= costs(flags, slide),
                    "{flags:?} and {more:?}, {slide} m"
                );
            }
        }
    }
}

/// A problem that can't be read is refused, and the last answer stays.
#[test]
fn a_bad_problem_moves_nothing() {
    let scene = handshake(0.75, 1.0);
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 8);
    let before = bits(&scene, &bench, &report);
    let mut refuse = |why: Unsolved, break_it: &dyn Fn(&mut Scene)| {
        let mut broken = scene.clone();
        break_it(&mut broken);
        let refused = broken.problem(8, |problem| solve(problem, &mut bench.scratch, &mut bench.out));
        assert_eq!(refused, Err(why), "{why}");
        assert_eq!(bits(&scene, &bench, &report), before);
        // Whose target it is can be asked beforehand.
        let unread = broken.targets.iter().find_map(|target| check_target(target).err());
        assert_eq!(unread, (broken.targets != scene.targets).then_some(why));
    };
    refuse(Unsolved::NotFinite, &|scene| scene.targets[1][3].translation.y = f32::NAN);
    refuse(Unsolved::NotFinite, &|scene| scene.targets[0][0].rotation.w = f32::INFINITY);
    refuse(Unsolved::NotFinite, &|scene| scene.goals[2].gap = f32::NAN);
    refuse(Unsolved::NotFinite, &|scene| {
        let Site::At(place) = &mut scene.goals[0].ends[1] else { unreachable!() };
        place.normal.x = f32::NAN;
    });
    // Numbers that are finite and still no turn, no direction and no place.
    refuse(Unsolved::Malformed, &|scene| scene.targets[1][8].rotation = Quat::from_xyzw(0.0, 0.0, 0.0, 0.0));
    refuse(Unsolved::Malformed, &|scene| scene.targets[0][0].rotation = Quat::from_xyzw(0.0, 0.0, 0.0, 2.0));
    refuse(Unsolved::Malformed, &|scene| scene.targets[0][0].translation.x = 1e30);
    refuse(Unsolved::Malformed, &|scene| scene.goals[1].gap = -1e20);
    let edit = |scene: &mut Scene, end: usize, edit: &dyn Fn(&mut Place)| {
        let hands = scene.goals.last_mut().expect("the hands");
        let (Site::On { place, .. } | Site::At(place)) = &mut hands.ends[end];
        edit(place);
    };
    for end in [0, 1] {
        refuse(Unsolved::Malformed, &|scene| edit(scene, end, &|place| place.normal = Vec3::ZERO));
        refuse(Unsolved::Malformed, &|scene| edit(scene, end, &|place| place.tangent *= 1e-3));
        refuse(Unsolved::Malformed, &|scene| edit(scene, end, &|place| place.point.z = 260.0));
        refuse(Unsolved::Malformed, &|scene| {
            scene.goals.last_mut().expect("the hands").flags = ContactFlags::ALIGN_FRAME;
            edit(scene, end, &|place| place.tangent = place.normal);
        });
    }
    // Of two palms that only face each other, nobody reads how the second lies.
    let mut fine = scene.clone();
    edit(&mut fine, 1, &|place| place.tangent = place.normal);
    assert!(
        fine.problem(8, |problem| solve(
            problem,
            &mut Scratch::new(Room::SIX),
            &mut Solution::new(Room::SIX)
        ))
        .is_ok()
    );
    refuse(Unsolved::Mismatched, &|scene| scene.goals[2].kind = ContactKind::KeepOut);
    refuse(Unsolved::Mismatched, &|scene| {
        let Site::On { member, .. } = &mut scene.goals[0].ends[0] else { unreachable!() };
        *member = 2;
    });

    let target = &scene.targets[0][..18];
    let members =
        [Member { body: &scene.body, target, free: Free::ALL, solid: true, start: None, pace: None }];
    let problem = Problem { members: &members, goals: &[], obstacles: &[], keep_out: true, iterations: 8 };
    assert_eq!(solve(&problem, &mut bench.scratch, &mut bench.out), Err(Unsolved::Mismatched));
}

/// Two in one place who pull on each other every way, asked for what no body can do: still a pose, and the same one.
#[test]
fn nonsense_is_still_a_pose() {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.0, 0.0)]);
    let places = ["palm", "elbow", "breastbone", "upper back", "shoulder", "waist"];
    for (at, a) in places.into_iter().enumerate() {
        let b = places[(at + 3) % places.len()];
        let ends = [on(0, 1.0, a, Left), on(1, 1.0, b, Right)];
        let flags = ContactFlags::ALIGN_FRAME;
        scene.add(Goal { flags, gap: -0.3, ..goal(ContactKind::Support, ends) });
    }
    scene.goals[0].weight = ContactLoad::from_share(1e-3).expect("a share");
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 200);
    let first = bits(&scene, &bench, &report);
    for (member, target) in scene.targets.iter().enumerate() {
        let pose = bench.pose(member);
        assert!(pose.iter().all(|frame| frame.translation.is_finite() && frame.rotation.is_finite()));
        assert!(pose[0].translation.distance(target[0].translation) < 0.2515);
        assert!(between(pose[0].rotation, target[0].rotation) < 20.5 * PI / 180.0);
    }
    let again = Bench::new().solve(&scene, 200);
    assert_eq!(again, report);
    bench.solve(&handshake(0.75, 1.0), 8);
    let report = bench.solve(&scene, 200);
    assert_eq!(bits(&scene, &bench, &report), first);
}
