//! Where contacts are said to be drawn is where the tests' own kinematics find them.

use super::pushes::shaking;
use super::*;
use crate::touch::{Touch, TouchState};
use sapphire_contact_solver::Place;

fn touches(stage: &Stage) -> Vec<Touch> {
    let mut all = Vec::new();
    stage.groups.all().iter().for_each(|group| group.touches(|touch| all.push(touch)));
    all
}

/// The one contact there is, held to where the two places are drawn.
fn only(stage: &Stage, [from, to]: [(usize, &str); 2]) -> TouchState {
    let [touch] = touches(stage)[..] else { panic!("one contact, not {:?}", touches(stage)) };
    for (end, (who, anchor)) in touch.ends.into_iter().zip([from, to]) {
        let Place { point, .. } = stage.at(who, anchor);
        assert!(end.distance(point) < 1e-5, "{end} for {point}, {who}'s {anchor}");
    }
    let gap = stage.gap(from, to);
    assert!((touch.gap - gap).abs() < 1e-5, "{} m for {gap}", touch.gap);
    touch.state
}

const HANDS: [(usize, &str); 2] = [(0, "palm_r"), (1, "palm_r")];

/// From the first frame of a hold to its last, far from where the world begins too.
#[test]
fn a_contact_is_where_its_hands_are_drawn() {
    use TouchState::{Comes, Goes, Met};
    for away in [0.0, 60.0] {
        let mut stage = Stage::new(&[(away, 0.0, 0.0), (away, 0.75, PI)]);
        assert!(touches(&stage).is_empty());
        let hold = stage.hold(&[handshake()]);
        let mut states = Vec::new();
        for frame in 0..80 {
            if frame == 50 {
                stage.let_go(hold);
            }
            stage.frame(TICK);
            if touches(&stage).is_empty() {
                continue;
            }
            states.push(only(&stage, HANDS));
        }
        assert!(touches(&stage).is_empty(), "it's over");
        states.dedup();
        assert_eq!(states, [Comes, Met, Goes]);
    }
}

/// In a recoil the hands are where the push has them, and not where the answer does.
#[test]
fn a_push_is_in_it_and_rest_is_too() {
    let (mut stage, _) = shaking(1);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    stage.until("at rest", |stage| stage.rests > 1);
    assert_eq!(only(&stage, HANDS), TouchState::Met);
    let hit = Blow { velocity: Vec3::X * 5.0, ..Blow::default() };
    assert!(stage.groups.strike(who(0), hit));
    let before = touches(&stage)[0].ends[0];
    let mut far = 0.0_f32;
    for _ in 0..40 {
        stage.frame(TICK);
        only(&stage, HANDS);
        assert_eq!(stage.counts.solves(crate::SolveFor::Answer).solves, 0, "nothing else moves them");
        far = far.max(before.distance(touches(&stage)[0].ends[0]));
    }
    assert!(far > 0.005, "{far} m, so this says nothing of a push");
}

/// What may slide is there anywhere in its room, and what had closed and is farther open than looks held is open.
#[test]
fn a_gap_is_how_far_it_is_from_where_it_should_be() {
    let round = |slide: f32| {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.45, PI)]);
        let kind = ContactKind::Touch;
        stage.hold(&[HoldContact { slide, kind, ..grip((0, "palm_r"), (1, "shoulder_top_r"), 0) }]);
        stage.frames(90);
        let [touch] = touches(&stage)[..] else { panic!("one contact") };
        (touch.gap, touch.ends[0].distance(touch.ends[1]), touch.state)
    };
    let (gap, far, state) = round(0.05);
    assert!(gap < 0.002 && (far - gap - 0.05).abs() < 1e-5, "{gap} m past its room, {far} m from its place");
    assert_eq!(state, TouchState::Met);

    // One of the two goes off, slowly. The hand stays closed for as long as it can reach, and then for a quarter of a second
    // it's asked for all the same.
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    stage.hold(&[handshake()]);
    stage.frames(40);
    let mut states = Vec::new();
    for _ in 0..500 {
        stage.actors[1].root.translation.z += 0.005;
        stage.frame(TICK);
        states.extend(touches(&stage).iter().map(|touch| (touch.state, touch.gap > 0.02)));
    }
    states.dedup();
    assert_eq!(states[..2], [(TouchState::Met, false), (TouchState::Open, true)], "{states:?}");
    assert_eq!(states[2].0, TouchState::Goes, "{states:?}");
}
