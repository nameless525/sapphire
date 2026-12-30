//! Which holds can be had when the hand has to go round somebody. **What the group's third part, which goes on from the
//! last answer, is measured by.**
//!
//! Today a solve goes on from the last answer and is drawn as it comes out, so the hand jumps on its way, and a hold that
//! starts on the wrong side of somebody stays there. A solve from the clip that has 16 holds all but [`Then::ClipsToSolve`], jumps and all, so there's a pose for
//! them. When a scene changes for the better, its row does too.

use std::f32::consts::PI;

use sapphire_body::SegmentId;
use sapphire_interaction::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, What, Who, Work};
use sapphire_math::Vec3;

mod common;
use common::*;

/// What has to become of a scene once solves go on from the last answer.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Then {
    /// It's so today.
    HeldToday,
    /// Held, with no hand faster than in a handshake.
    Held,
    /// The arms hang, and the straight way to the place goes through a body: not found with 200 iterations either. The clip
    /// has to bring the arms round.
    ClipsToSolve,
}
use Then::*;

/// Arms that hang, or that the clip has round whoever stands in front, the right one high and the left one low, so that
/// two who do so have theirs past each other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Arms {
    Hang,
    Round,
}
use Arms::*;

type Hold = [(usize, &'static str); 2];

struct Scene {
    name: &'static str,
    arms: Arms,
    places: Vec<(f32, f32, f32)>,
    holds: Vec<Hold>,
    then: Then,
    /// How it is today, in millimetres: how far open a hold is at most in the ten ticks after it has come in, and how far a
    /// hand goes in a tick at most. None where clips that are 1e-7 otherwise already give other numbers, up to 114 mm for 17,
    /// so that nothing can be told from them but that it isn't held.
    today: Option<[f32; 2]>,
}

fn scenes() -> Vec<Scene> {
    let facing = |apart| vec![(0.0, 0.0, 0.0), (0.0, apart, PI)];
    let beside = |apart| vec![(0.0, 0.0, 0.0), (apart, 0.0, 0.0)];
    let hands = vec![[(0, "palm_r"), (1, "palm_r")]];
    let both_arms: Vec<Hold> = vec![
        [(0, "palm_r"), (1, "upper_back")],
        [(0, "palm_l"), (1, "mid_back")],
        [(1, "palm_r"), (0, "upper_back")],
        [(1, "palm_l"), (0, "mid_back")],
    ];
    let one_arm: Vec<Hold> = vec![[(0, "palm_r"), (1, "mid_back")], [(1, "palm_r"), (0, "mid_back")]];
    let on_the_back: Vec<Hold> = vec![[(1, "palm_r"), (0, "upper_back")]];
    let across: Vec<Hold> = vec![[(0, "palm_r"), (1, "shoulder_top_r")]];
    let inward = vec![(0.0, 0.0, 0.0), (-0.45, 0.0, PI / 2.0), (0.45, 0.0, -PI / 2.0)];
    let on_one: Vec<Hold> = vec![[(1, "palm_r"), (0, "mid_back")], [(2, "palm_l"), (0, "upper_back")]];
    let aside = vec![(0.0, 0.0, 0.0), (0.0, 0.75, PI), (1.5, 0.0, 0.0)];
    let own: Vec<Hold> = vec![[(0, "palm_r"), (1, "palm_r")], [(2, "palm_r"), (2, "sternum")]];
    let scene = |name, arms, places: &[_], holds: &Vec<Hold>, then, today| Scene {
        name,
        arms,
        places: places.to_vec(),
        holds: holds.clone(),
        then,
        today: Some(today),
    };
    let on_an_edge = |name, arms, then| Scene {
        today: None,
        ..scene(name, arms, &facing(0.3), &both_arms, then, [0.0; 2])
    };
    vec![
        scene("a handshake", Hang, &facing(0.75), &hands, HeldToday, [0.0, 20.0]),
        on_an_edge("an embrace at 0.3 m", Round, Held),
        scene("an embrace at 0.35 m", Round, &facing(0.35), &both_arms, Held, [1.0, 165.0]),
        scene("an embrace at 0.4 m", Round, &facing(0.4), &both_arms, Held, [1.0, 152.0]),
        scene("an embrace at 0.5 m", Round, &facing(0.5), &both_arms, Held, [1.0, 140.0]),
        scene(
            "a hand on the back beside, 0.35 m",
            Hang,
            &beside(0.35),
            &on_the_back,
            ClipsToSolve,
            [148.0, 120.0],
        ),
        scene("a hand on the back beside, 0.5 m", Hang, &beside(0.5), &on_the_back, Held, [148.0, 100.0]),
        scene("two beside one", Hang, &inward, &on_one, Held, [241.0, 189.0]),
        scene("across to the far shoulder, 0.4 m", Hang, &facing(0.4), &across, Held, [0.0, 248.0]),
        scene("across to the far shoulder, 0.5 m", Hang, &facing(0.5), &across, Held, [0.0, 196.0]),
        scene("one's own breastbone, beside a handshake", Hang, &aside, &own, Held, [0.0, 33.0]),
        on_an_edge("an embrace from hanging arms, 0.3 m", Hang, ClipsToSolve),
        scene(
            "an embrace from hanging arms, 0.4 m",
            Hang,
            &facing(0.4),
            &both_arms,
            ClipsToSolve,
            [145.0, 149.0],
        ),
        scene(
            "an embrace from hanging arms, 0.5 m",
            Hang,
            &facing(0.5),
            &both_arms,
            ClipsToSolve,
            [146.0, 145.0],
        ),
        scene("one arm each from hanging, 0.4 m", Hang, &facing(0.4), &one_arm, ClipsToSolve, [1.0, 119.0]),
    ]
}

/// Runs a scene. Gives the two numbers of [`Scene::today`], and whether every hold was met and still is.
fn run(scene: &Scene) -> ([f32; 2], bool) {
    let mut stage = Stage::new(&scene.places);
    if scene.arms == Round {
        for actor in &mut stage.actors {
            for (arm, forearm, side, up) in [
                (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0, 1.05),
                (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0, 1.55),
            ] {
                people::turn(&mut actor.clip, arm, Vec3::X, -up);
                people::turn(&mut actor.clip, arm, Vec3::Y, side * 0.35);
                people::turn(&mut actor.clip, forearm, Vec3::Z, -side);
            }
            actor.drawn = actor.clip;
        }
    }
    let (group, members) = stage.together(&(0..scene.places.len() as u64).collect::<Vec<_>>());
    stage.frame(TICK);
    let wish = |(number, [a, b]): (u16, &Hold)| grip(number, (members[a.0], a.1), (members[b.0], b.1), 0);
    let wishes: Vec<_> = (1..).zip(&scene.holds).map(wish).collect();
    stage.want(group, &wishes);
    let gaps = |stage: &Stage| scene.holds.iter().map(|[a, b]| stage.gap(*a, *b)).collect::<Vec<_>>();
    // At the pace that a group gives its hands, the ticks a hold takes to come in.
    let ramps: Vec<_> = gaps(&stage).iter().map(|way| (1.4 * way / 0.025).ceil() as usize).collect();
    let mut open = 0.0_f32;
    let mut fastest = 0.0_f32;
    for tick in 1..=120 {
        let hands =
            |stage: &Stage| scene.holds.iter().map(|[a, _]| stage.at(a.0, a.1).point).collect::<Vec<_>>();
        let before = hands(&stage);
        stage.frame(TICK);
        for (before, now) in before.iter().zip(hands(&stage)) {
            fastest = fastest.max(before.distance(now));
        }
        for (gap, ramp) in gaps(&stage).into_iter().zip(&ramps) {
            if (ramp + 2..=ramp + 11).contains(&tick) {
                open = open.max(gap);
            }
        }
    }
    let is_met = wishes.iter().all(|wish| stage.happened(What::Met(key(group, wish))));
    let is_held = is_met && gaps(&stage).iter().all(|gap| *gap < 0.005);
    ([open, fastest].map(|metres| 1000.0 * metres), is_held)
}

#[test]
fn what_can_be_held_round_somebody() {
    let mut wrong = Vec::new();
    for scene in scenes() {
        let ([open, fastest], is_held) = run(&scene);
        // A hand is meant to go 25 mm a tick at most.
        let is_held = is_held && fastest < 25.0;
        let is_near = |now: f32, then: f32| (now - then).abs() <= 1.0 + 0.1 * then;
        let is_as_today =
            |[open_then, fastest_then]: [f32; 2]| is_near(open, open_then) && is_near(fastest, fastest_then);
        if is_held != (scene.then == HeldToday) || !scene.today.is_none_or(is_as_today) {
            let Scene { name, then, .. } = scene;
            wrong.push(format!("{name} ({then:?}): {open:.0} mm, {fastest:.0} mm a tick, held: {is_held}"));
        }
    }
    assert!(wrong.is_empty(), "these are otherwise than the table has them: {wrong:#?}");
}
