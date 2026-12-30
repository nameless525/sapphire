//! The calls that others make of this one solve, each as its caller will: somebody alone at a ledge (M7 AK13), and a pose
//! that a blow has moved, put right again (M7 I8). A group's own ticks are in `starts.rs`.

#![expect(clippy::print_stderr, reason = "how many blows are put right is the figure owed")]

use sapphire_body::{Body, SegmentId};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Vec3;

mod common;
use common::*;

/// Where a palm that lies on a ledge so high and so far in front is, its fingers pointing away from the wall's face.
fn hold(x: f32, top: f32, front: f32) -> Place {
    Place { point: Vec3::new(x, top, front + 0.05), normal: Vec3::Y, tangent: Vec3::Z }
}

/// One alone who grabs a ledge with both hands, arms up as their clip has them, and with nothing under their feet. The wall
/// below it is in their way.
fn at_a_ledge(top: f32, front: f32) -> Scene {
    let mut scene = Scene::standing(&[]);
    let mut reaching = standing(1.0);
    for arm in [SegmentId::LeftUpperArm, SegmentId::RightUpperArm] {
        turn(&mut reaching, arm, Vec3::X, -2.0);
    }
    scene.targets.push(reaching);
    scene.free.push(Free::ALL);
    scene.obstacles.push(block(Vec3::new(0.0, top - 0.5, front + 0.25), Vec3::new(1.0, 0.5, 0.25)));
    for (side, x) in [(Left, 0.25), (Right, -0.25)] {
        let hand =
            scene.add(goal(ContactKind::Grip, [on(0, 1.0, "palm", side), Site::At(hold(x, top, front))]));
        scene.goals[hand].flags = ContactFlags::ALIGN_FRAME;
    }
    scene
}

/// How far a hand's wrist is from where its hold has it, by the turn that the hold asks for and not by the one the hand has.
fn wrist_off(bench: &Bench, scene: &Scene, hand: usize) -> f32 {
    let [Site::On { member, segment, place: palm }, Site::At(there)] = scene.goals[hand].ends else {
        unreachable!("a hand's hold")
    };
    let own = [palm.normal, palm.tangent, palm.normal.cross(palm.tangent)];
    let asked = [-there.normal, there.tangent, (-there.normal).cross(there.tangent)];
    let from_wrist: Vec3 = own.iter().zip(asked).map(|(own, asked)| asked * own.dot(palm.point)).sum();
    let hand = Body::in_model(&bench.pose(usize::from(member)))[segment.index()];
    hand.translation.distance(there.point - from_wrist)
}

/// AK13: one member, two grips on what doesn't move by itself, a start of their own, and as many iterations as it takes when
/// they grab. Its aim is 2 mm at the palm, and 2 mm at the wrist as the hold asks for it.
///
/// No wrist lays a palm flat on what's far over its shoulder. There the palm is still at its place, but the hand is turned
/// off, by 13 to 22° at 1.8 m and 27 to 29° at 2.0, and the wrist is 18 to 40 mm off. `Met::turn_left` says so. So a hold
/// up there has to ask for a turn that a hand can have.
#[test]
fn one_alone_holds_a_ledge_that_moves() {
    for (top, front, lies_flat) in
        [(1.3, 0.25, true), (1.6, 0.35, true), (1.8, 0.3, false), (2.0, 0.35, false)]
    {
        let wrists =
            |bench: &Bench, scene: &Scene| wrist_off(bench, scene, 0).max(wrist_off(bench, scene, 1));
        let mut bench = Bench::with(Room::FOUR);
        let mut scene = at_a_ledge(top, front);
        let report = bench.tick(&mut scene, 200);
        assert!(report.settled && report.iterations < 30, "a ledge at {top} m: {report:?}");
        assert!(bench.widest(&scene) < 2e-3, "a ledge at {top} m: {} m open", bench.widest(&scene));
        assert_eq!(wrists(&bench, &scene) < 2e-3, lies_flat, "a ledge at {top} m");
        let turned_off = bench.out.goal(0).turn_left.max(bench.out.goal(1).turn_left);
        assert_eq!(turned_off < 0.01, lies_flat, "a ledge at {top} m: {turned_off}");

        // A lift that goes up and down by 5 cm, up to 5 mm a tick, while the clip plays on.
        let still = scene.clone();
        for tick in 1..=60 {
            let up = Vec3::Y * 0.05 * sapphire_math::det::sin_cos(tick as f32 * 0.1).0;
            let mut now = Scene { starts: std::mem::take(&mut scene.starts), ..playing(&still, tick) };
            for hand in &mut now.goals {
                let Site::At(there) = &mut hand.ends[1] else { unreachable!("a hand's hold") };
                there.point += up;
            }
            now.obstacles[0].at.translation += up;
            let report = bench.tick(&mut now, 8);
            assert!(report.gave_up | report.crossing == 0, "tick {tick}: {report:?}");
            let open = bench.widest(&now);
            assert!(open < 2e-3, "a ledge at {top} m: {open} m open at tick {tick}");
            let off = wrists(&bench, &now);
            assert!(!lies_flat || off < 2e-3, "a ledge at {top} m: a wrist is {off} m off at tick {tick}");
            scene = now;
        }

        // One hand lets go. The other holds on.
        for weight in [0.6, 0.3, 0.0] {
            scene.goals[1].weight = ContactLoad::from_share(weight).expect("a share");
            bench.tick(&mut scene, 8);
            assert!(bench.gap(&scene, 0) < 2e-3, "{} m open at {weight}", bench.gap(&scene, 0));
        }
        assert!(bench.gap(&scene, 1) > 0.02, "the hand that let go is still there");
    }
}

/// I8: the pose that a blow left is the target, nobody has a start, and there are 12 iterations. What held holds again, and
/// nobody goes much farther than the blow took them. Palms on a table are the slowest: two of 30 blows have some
/// millimetres left, which is what I8's fallback is for.
#[test]
fn what_a_blow_tore_open_closes_again() {
    use SegmentId as S;
    let held = [
        ("a handshake", handshake(0.75, 1.0)),
        ("two back to back", leaning()),
        ("a hand on a shin", hand_on_a_shin()),
        ("a ring of six", ring_of_six()),
        ("palms on a table", at_a_table(1.05, 0.2)),
    ];
    let struck =
        [S::Abdomen, S::Chest, S::Head, S::LeftUpperArm, S::RightUpperArm, S::LeftForearm, S::RightForearm];
    for (name, scene) in held {
        let mut bench = Bench::new();
        bench.solve(&scene, 60);
        let quiet = bench.poses(&scene);
        let (mut closed, mut widest, mut farthest): (_, f32, f32) = (0, 0.0, 0.0);
        let mut dice = Dice(7);
        for blow in 0..30 {
            // Up to 0.08 of a radian about each axis of each joint, and the whole body by up to 2 cm.
            let mut struck_by = quiet.clone();
            for pose in &mut struck_by {
                for id in struck {
                    let by = dice.vector() * 0.08;
                    for (axis, angle) in [(Vec3::X, by.x), (Vec3::Y, by.y), (Vec3::Z, by.z)] {
                        turn(pose, id, axis, angle);
                    }
                }
                pose[0].translation += dice.vector() * 0.02;
            }
            let repair = Scene { targets: struck_by, ..scene.clone() };
            bench.solve(&repair, 0);
            let open = bench.widest(&repair);
            let report = bench.solve(&repair, 12);
            let left = bench.widest(&repair);
            assert!(open > 5e-3, "{name}, blow {blow}: only {open} m were open");
            assert!(report.gave_up | report.crossing == 0, "{name}, blow {blow}: {report:?}");
            closed += usize::from(left < 1e-3);
            widest = widest.max(left);
            for (member, struck) in repair.targets.iter().enumerate() {
                let (moved, by) = (apart(struck, &bench.pose(member)), apart(struck, &quiet[member]));
                farthest = farthest.max(by);
                assert!(
                    moved < 3.0 * by.max(open),
                    "{name}, blow {blow}: {member} moved {moved} m after {by}"
                );
            }
        }
        let [widest_mm, farthest_mm] = [widest, farthest].map(|way| way * 1e3);
        eprintln!(
            "{name}: {closed} of 30 blows of up to {farthest_mm:.0} mm closed to 1 mm, {widest_mm:.2} left at most"
        );
        assert!(closed >= 28 && widest < 0.02, "{name}: {closed} of 30, {widest} m left");
    }
}

/// I5's last call: a pose that's drawn lies between two that were solved, so the feet are off the ground by a little. The hold
/// only says who touches whom, and the feet pull. In three iterations they stand, and nothing pulled at the hands.
#[test]
fn feet_are_put_back_and_a_hold_doesnt_pull() {
    let mut bench = Bench::new();
    let mut scene = handshake(0.75, 1.0);
    bench.solve(&scene, 60);
    let quiet = bench.poses(&scene);
    scene.targets = quiet.clone();
    for (target, lift) in scene.targets.iter_mut().zip([0.012, -0.008]) {
        target[0].translation.y += lift;
    }
    let hands = scene.goals.len() - 1;
    scene.goals[hands].pulls = false;
    bench.solve(&scene, 3);
    for foot in 0..hands {
        assert!(bench.gap(&scene, foot) < 5e-4, "a foot is {} m off", bench.gap(&scene, foot));
    }
    assert_eq!(bench.out.goal(hands).pull, 0.0);
    // They stand where they stood, so the hands are together again as well.
    assert!(bench.gap(&scene, hands) < 1e-3, "{}", bench.gap(&scene, hands));
}
