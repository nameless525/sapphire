//! Which holds can be had when the hand has to go round somebody. **What the group is measured by.**
//!
//! A hand comes from in front of the skin, and no faster than somebody can move. When a scene changes, its row does too.

use std::f32::consts::PI;

use sapphire_body::Offset;
use sapphire_interaction::{Caps, Group, GroupEvent, GroupSize, Groups, Kept, What, Who, Work};

mod common;
use common::*;

/// How a hand comes to its place.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Way {
    /// Straight, no faster than its ramp has it: 25 mm a tick.
    Straight,
    /// Round somebody, as fast as anybody may be drawn elsewhere.
    Round,
    /// The arms hang, and the way to the place goes through a body: not found with 200 iterations either. The clip has to
    /// bring the arms round.
    ClipsToSolve,
}

/// Arms that hang, or that the clip has round whoever stands in front, the right one high and the left one low, so that
/// two who do so have theirs past each other.
#[derive(Clone, Copy, Debug, PartialEq)]
enum Arms {
    Hang,
    Round,
}
use Arms::Hang;

type Hold = [(usize, &'static str); 2];

struct Scene {
    name: &'static str,
    arms: Arms,
    places: Vec<(f32, f32, f32)>,
    holds: Vec<Hold>,
    then: Way,
    /// After how many ticks all are held, give or take 3. None if they aren't.
    closes: Option<usize>,
}

fn scenes() -> Vec<Scene> {
    use Way::*;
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
    let scene = |name, arms, places: &[_], holds: &Vec<Hold>, then, closes| Scene {
        name,
        arms,
        places: places.to_vec(),
        holds: holds.clone(),
        then,
        closes,
    };
    vec![
        scene("a handshake", Hang, &facing(0.75), &hands, Straight, Some(22)),
        scene("an embrace at 0.3 m", Arms::Round, &facing(0.3), &both_arms, Round, Some(26)),
        scene("an embrace at 0.35 m", Arms::Round, &facing(0.35), &both_arms, Round, Some(21)),
        scene("an embrace at 0.4 m", Arms::Round, &facing(0.4), &both_arms, Round, Some(20)),
        scene("an embrace at 0.5 m", Arms::Round, &facing(0.5), &both_arms, Round, Some(21)),
        scene("a hand on the back beside, 0.35 m", Hang, &beside(0.35), &on_the_back, ClipsToSolve, None),
        scene("a hand on the back beside, 0.5 m", Hang, &beside(0.5), &on_the_back, Round, Some(40)),
        scene("two beside one", Hang, &inward, &on_one, Round, Some(43)),
        scene("across to the far shoulder, 0.4 m", Hang, &facing(0.4), &across, Round, Some(48)),
        scene("across to the far shoulder, 0.5 m", Hang, &facing(0.5), &across, Round, Some(47)),
        scene("one's own breastbone, beside a handshake", Hang, &aside, &own, Round, Some(32)),
        scene("an embrace from hanging arms, 0.3 m", Hang, &facing(0.3), &both_arms, ClipsToSolve, None),
        scene("an embrace from hanging arms, 0.4 m", Hang, &facing(0.4), &both_arms, ClipsToSolve, None),
        scene("an embrace from hanging arms, 0.5 m", Hang, &facing(0.5), &both_arms, ClipsToSolve, None),
        scene("one arm each from hanging, 0.4 m", Hang, &facing(0.4), &one_arm, Round, Some(38)),
    ]
}

/// Runs a scene. Gives after how many ticks every hold is closed for good, and how far a hand went in a tick at most, in
/// millimetres. None if one isn't.
fn run(scene: &Scene) -> (Option<usize>, f32) {
    let mut stage = Stage::new(&scene.places);
    if scene.arms == Arms::Round {
        for actor in &mut stage.actors {
            arms_round(&mut actor.clip);
            actor.drawn = actor.clip;
        }
    }
    let (group, members) = stage.together(&(0..scene.places.len() as u64).collect::<Vec<_>>());
    stage.frame(TICK);
    let wish = |(number, [a, b]): (u16, &Hold)| grip(number, (members[a.0], a.1), (members[b.0], b.1), 0);
    let wishes: Vec<_> = (1..).zip(&scene.holds).map(wish).collect();
    stage.want(group, &wishes);
    let (mut closed, mut fastest) = (0, 0.0_f32);
    for tick in 1..=150 {
        let hands =
            |stage: &Stage| scene.holds.iter().map(|[a, _]| stage.at(a.0, a.1).point).collect::<Vec<_>>();
        let before = hands(&stage);
        stage.frame(TICK);
        for (before, now) in before.iter().zip(hands(&stage)) {
            fastest = fastest.max(1000.0 * before.distance(now));
        }
        if scene.holds.iter().any(|[a, b]| stage.gap(*a, *b) > 0.005) {
            closed = tick;
        }
    }
    let is_met = wishes.iter().all(|wish| stage.happened(What::Met(key(group, wish))));
    ((is_met && closed < 140).then_some(closed), fastest)
}

#[test]
fn what_can_be_held_round_somebody() {
    let mut wrong = Vec::new();
    for scene in scenes() {
        let (closed, fastest) = run(&scene);
        let most = if scene.then == Way::Straight { 25.0 } else { 1000.0 * Offset::MOST_WAY };
        let is_as_said = match (scene.closes, closed) {
            (Some(said), Some(closed)) => closed.abs_diff(said) <= 3 && fastest < most,
            (said, closed) => said.is_none() && closed.is_none(),
        };
        if !is_as_said {
            wrong.push(format!("{}: closed after {closed:?}, {fastest:.0} mm a tick", scene.name));
        }
    }
    assert!(wrong.is_empty(), "these are otherwise than the table has them: {wrong:#?}");
}
