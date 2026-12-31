//! Who does the reaching: the arm as far as it can, and the trunk for what's left.

use std::f32::consts::PI;

use sapphire_body::{Body, SegmentId};
use sapphire_contact::ContactLoad;
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start, solve,
};
use sapphire_math::Quat;

mod common;
use common::*;

/// How far the chest of `member` is turned from its clip, in degrees.
fn bent(scene: &Scene, bench: &Bench, member: usize) -> f32 {
    let chest = |pose: &Pose| Body::in_model(pose)[SegmentId::Chest.index()].rotation;
    let turned: Quat = chest(&scene.targets[member]).inverse() * chest(&bench.pose(member));
    angle(turned).to_degrees()
}

/// How far a place is from the shoulder of whoever's right hand is to hold it, in lengths of their arm to the palm.
fn share(scene: &Scene, hand: usize) -> f32 {
    let there = Body::in_model(&scene.targets[0]);
    let [shoulder, elbow, wrist] = [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand]
        .map(|id| there[id.index()].translation);
    let [palm, place] = scene.goals[hand].ends.map(|site| whereabouts(&scene.targets, &site).point);
    let long = shoulder.distance(elbow) + elbow.distance(wrist) + wrist.distance(palm);
    shoulder.distance(place) / long
}

/// One holds another, who stands anywhere near and turned any way, by a place on them. As far as the arm gets there alone,
/// the chest hardly comes along: 7° in the middle and 10° in the worst tenth, and it was 24° and 32° while an arm gave no more than its
/// pose weights say.
#[test]
fn a_chest_stays_up_for_what_the_arm_reaches() {
    let (mut dice, mut bench) = (Dice(11), Bench::with(Room::FOUR));
    let places = ["shoulder", "chest", "breastbone", "waist", "upper arm", "elbow", "upper back"];
    let mut chests = Vec::new();
    for draw in 0..600 {
        let (x, z, yaw) = (0.5 * dice.next(), 0.5 + 0.3 * dice.next(), PI * dice.next());
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (x, z, yaw)]);
        let side = if dice.next() > 0.0 { Left } else { Right };
        let hand = scene.grip((0, "palm", Right), (1, places[draw % places.len()], side));
        let report = bench.solve(&scene, 200);
        if share(&scene, hand) < 0.9 && report.settled && bench.gap(&scene, hand) < 5e-3 {
            chests.push(bent(&scene, &bench, 0));
        }
    }
    chests.sort_by(f32::total_cmp);
    let [middle, tenth] = [chests.len() / 2, chests.len() * 9 / 10].map(|at| chests[at]);
    eprintln!(
        "{} holds, the chest {middle:.1}° in the middle and {tenth:.1}° in the worst tenth",
        chests.len()
    );
    assert!(chests.len() > 100, "{}", chests.len());
    assert!(middle < 8.0 && tenth < 14.0, "{middle}°, {tenth}°");
}

/// A hold that comes in takes the arm over little by little: from tick to tick, as its weight ramps up in half a second,
/// nothing goes farther than the hand does by the ramp.
#[test]
fn an_arm_is_taken_over_without_a_jump() {
    let mut bench = Bench::new();
    for apart_by in [0.5, 0.65, 0.8, 1.0, 1.2] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, apart_by, PI)]);
        let hands = scene.grip((0, "palm", Right), (1, "shoulder", Left));
        let mut before = scene.targets.clone();
        for tick in 1..=60 {
            scene.goals[hands].weight =
                ContactLoad::from_share((tick as f32 / 30.0).min(1.0)).expect("a share");
            bench.tick(&mut scene, 8);
            let now = bench.poses(&scene);
            let most = before.iter().zip(&now).map(|(a, b)| apart(a, b)).fold(0.0, f32::max);
            assert!(most < 0.05, "{apart_by}, {tick}: {most} m");
            before = now;
        }
        assert!(bench.gap(&scene, hands) < 1e-3, "{apart_by}: {}", bench.gap(&scene, hands));
    }
}
