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
