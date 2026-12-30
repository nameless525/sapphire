//! People of one group who have nothing to do with each other: each part of it ends as if the others weren't there.

use std::f32::consts::PI;

use sapphire_contact::{ContactFlags, ContactKind};
use sapphire_contact_solver::*;

mod common;
use common::*;

/// Seat 0 to 2 of three: who lays a palm on their own breastbone, and two who shake hands `reach` apart, a way off.
fn three(seats: [usize; 3], reach: f32) -> Scene {
    let mut places = [(0.0, 0.0, 0.0); 3];
    for (seat, place) in seats.into_iter().zip([(0.0, 0.0, 0.0), (5.0, 0.0, 0.0), (5.0, reach, PI)]) {
        places[seat] = place;
    }
    let mut scene = Scene::standing(&places);
    own_chest(&mut scene, seats[0]);
    let hands = scene.grip((seats[1], "palm", Right), (seats[2], "palm", Right));
    scene.goals[hands].flags = ContactFlags::ALIGN_NORMAL;
    scene
}

/// Has `member` lay their right palm on their own breastbone, from where it hangs. It takes some twelve steps.
fn own_chest(scene: &mut Scene, member: usize) {
    let hand = scene
        .add(goal(ContactKind::Grip, [on(member, 1.0, "palm", Right), on(member, 1.0, "breastbone", Left)]));
    scene.goals[hand].flags = ContactFlags::ALIGN_NORMAL;
}

#[test]
fn nobody_disturbs_whom_they_have_nothing_to_do_with() {
    let mut bench = Bench::new();
    for iterations in [1, 4, 8, 12] {
        let mut alone = Scene::standing(&[(0.0, 0.0, 0.0)]);
        own_chest(&mut alone, 0);
        bench.solve(&alone, iterations);
        let wanted = bench.pose(0);
        // Near, with the arms almost straight, and too far off: there the first steps are long, and cross.
        for reach in [0.4, 0.75, 1.6, 1.9] {
            bench.solve(&three([0, 1, 2], reach), iterations);
            let moved = apart(&wanted, &bench.pose(0));
            assert!(moved < 5e-5, "{moved} m, beside two who are {reach} m apart, after {iterations}");
        }
    }
}

/// `scene` with so many more, who only stand there, a way off from everybody, and come without a start.
fn beside(scene: &Scene, others: usize) -> Scene {
    let mut scene = scene.clone();
    for _ in 0..others {
        let seat = scene.targets.len();
        scene.targets.push(moved(&standing(1.0), 5.0 + seat as f32, 0.0, 0.0));
        scene.free.push(Free::ALL);
        scene.starts.resize(seat + 1, None);
        scene.plant(seat, [0.0; 2]);
    }
    scene
}

/// Whoever goes on keeps the stiffness that they had, though somebody comes who has none, and though what their first step
/// takes through each other has it taken back.
#[test]
fn somebody_new_disturbs_nobody_who_goes_on() {
    let mut bench = Bench::new();
    // Four fill the room's rows when so much crosses at once, and then somebody new takes some of them.
    let mut scene = huddle(3, 0.5, 0.3);
    bench.tick(&mut scene, 8);
    for tick in (0..60).step_by(5) {
        // Clips that go so far in one tick make for a long step, and many of these are taken back.
        let now = playing(&scene, tick);
        bench.solve(&now, 1);
        let wanted = bench.poses(&now);
        bench.solve(&beside(&now, 1), 1);
        for (member, wanted) in wanted.iter().enumerate() {
            let moved = apart(wanted, &bench.pose(member));
            assert!(moved < 5e-5, "{moved} m for {member} at tick {tick}");
        }
    }
}

/// Somebody who has arrived is there, whatever rounding makes of their next steps: the others' solve ends when they do.
#[test]
fn who_only_stands_there_keeps_no_solve_going() {
    let steps = |scene: &Scene| {
        let mut bench = Bench::new();
        let mut now = scene.clone();
        let mut took = 0;
        for tick in 0..60 {
            now = Scene { starts: now.starts, ..playing(scene, tick) };
            took += u32::from(bench.tick(&mut now, 30).iterations);
        }
        took
    };
    for (name, scene) in [("two back to back", leaning()), ("a hand on a shin", hand_on_a_shin())] {
        let [alone, beside] = [0, 4].map(|others| steps(&beside(&scene, others)));
        assert!(
            beside * 10 < alone * 11,
            "{name}: {beside} steps beside four who stand there, and {alone} alone"
        );
    }
}

/// Two on one spot, whom no solve finds an answer for from their clips, a way off from two who shake hands.
#[test]
fn a_heap_that_gives_up_lets_go_of_nobody_elses_hands() {
    let mut bench = Bench::new();
    let mut scene = handshake(0.75, 1.0);
    let hands = scene.goals.len() - 1;
    for seat in [2, 3] {
        scene.targets.push(moved(&standing(1.0), 6.0 + 0.002 * seat as f32, 0.0, 0.0));
        scene.free.push(Free::ALL);
        scene.plant(seat, [0.0; 2]);
    }
    let mut now = scene.clone();
    let mut gave_up = 0;
    for tick in 0..60 {
        now = Scene { starts: now.starts, ..playing(&scene, tick) };
        let report = bench.tick(&mut now, 8);
        now.starts.truncate(2);
        assert!(matches!(report.gave_up, 0 | 0b1100), "tick {tick}: {report:?}");
        gave_up += u32::from(report.gave_up != 0);
        // Most solves are one step long, and the clips move on by up to 16 mm meanwhile.
        let gap = bench.gap(&now, hands);
        assert!(tick < 1 || gap < 0.02, "{gap} m at tick {tick}: {report:?}");
    }
    assert!(gave_up > 30, "{gave_up} gave up, so little is shown");
}

/// For parts, that is. Within one it can: see "Determinism" on the crate's page.
#[test]
fn who_sits_where_makes_no_difference() {
    let mut bench = Bench::new();
    let scene = three([0, 1, 2], 1.9);
    bench.solve(&scene, 8);
    let wanted = bench.poses(&scene);
    for seats in [[0, 2, 1], [1, 0, 2], [1, 2, 0], [2, 0, 1], [2, 1, 0]] {
        bench.solve(&three(seats, 1.9), 8);
        for (seat, wanted) in seats.into_iter().zip(&wanted) {
            let moved = apart(wanted, &bench.pose(seat));
            assert!(moved < 5e-5, "{moved} m at seat {seat} of {seats:?}");
        }
    }
}
