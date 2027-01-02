//! Somebody is hit in a handshake: they give way and come back, their hand stays in the other's, who gives way with them, and
//! nothing else is otherwise than if nobody had hit them.

use std::f32::consts::PI;

use sapphire_body::{AnchorId, Blow, Segments};
use sapphire_contact::{
    Batch, Contact, ContactFlags, ContactId, ContactLoad, ContactSet, ContactSpec, Draft, Endpoint,
    GroupClock, Motion, ProbeDir, Request, SupportMode,
};
use sapphire_contact_solver::{Obstacle, Solid};
use sapphire_math::Vec3;
use sapphire_math::det::sin;
use sapphire_response::MAX_TIES;

use super::common::people::{apart, sway};
use super::*;
use crate::push::Leads;

/// What a light, a medium and a heavy blow of the game give, in metres a second.
const WEIGHTS: [f32; 3] = [2.1, 3.35, 5.0];
/// From in front of the first, from behind, and from their left with the turn that goes with it.
const WAYS: [(Vec3, f32); 3] = [(Vec3::NEG_Z, 0.0), (Vec3::Z, 0.0), (Vec3::NEG_X, -3.0)];

/// How close a hold is, in metres.
const HELD: f32 = 0.005;

pub(super) fn blow(weight: usize, way: usize) -> Blow {
    let (along, twist) = WAYS[way];
    Blow { velocity: along * WEIGHTS[weight], spin: Vec3::Y * twist }
}

/// Two whose hands have met, and as many responses as said.
pub(super) fn shaking(responses: u8) -> (Stage, HoldKey) {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    if responses != CAPS.responses {
        stage.groups = Groups::new(7, Caps { responses, ..CAPS });
    }
    stage.together(&[0, 1]);
    stage.frame(TICK);
    let hold = stage.hold(&[handshake()]);
    stage.frames(40);
    assert!(stage.hands() < 0.001, "{} m", stage.hands());
    (stage, hold)
}

fn drawn(stage: &Stage) -> [Pose; 2] {
    [stage.actors[0].drawn, stage.actors[1].drawn]
}

pub(super) fn is_same(one: &Pose, other: &Pose) -> bool {
    let bits = |pose: &Pose| {
        pose.map(|f| (f.translation.to_array().map(f32::to_bits), f.rotation.to_array().map(f32::to_bits)))
    };
    bits(one) == bits(other)
}

/// How far each of the two is drawn in every frame from where they are in a run in which nobody's struck. `strike` is called
/// before each frame, of which there are `many` in `of` ticks, with its number.
fn against_nobody_struck(
    responses: u8,
    [many, of]: [u64; 2],
    frames: usize,
    mut each: impl FnMut(&mut Stage, usize),
    mut strike: impl FnMut(&mut Stage, usize),
) -> Vec<[f32; 2]> {
    let ((mut stage, ..), (mut quiet, ..)) = (shaking(responses), shaking(0));
    let mut off = Vec::new();
    for frame in 0..frames {
        for stage in [&mut stage, &mut quiet] {
            each(stage, frame);
        }
        strike(&mut stage, frame);
        let begins = |frame: usize| frame as u64 * TICK * of / many;
        let before = drawn(&stage);
        for stage in [&mut stage, &mut quiet] {
            stage.frame(begins(frame + 1) - begins(frame));
        }
        let is_other = drawn(&stage).iter().zip(&before).any(|(now, before)| !is_same(now, before));
        assert!(!is_other || stage.groups.groups()[0].is_drawn_anew(), "frame {frame}: nobody is told");
        let hands = [&stage, &quiet].map(Stage::hands);
        // An offset of the tick before is laid on this frame's pose, so a hand is off by what the clip did since.
        assert!((hands[0] - hands[1]).abs() < 0.0025, "frame {frame}: the hands are {hands:?} m apart");
        let [now, without] = [&stage, &quiet].map(drawn);
        for (now, without) in now.iter().zip(&without) {
            assert!(apart(now, without) > 0.0 || is_same(now, without));
        }
        off.push([apart(&now[0], &without[0]), apart(&now[1], &without[1])]);
    }
    assert_eq!(stage.events, quiet.events, "a blow is nothing to the contacts");
    assert_eq!(stage.news, quiet.news, "nor to the holds");
    off
}

/// Both sway as people do who stand and talk. `seconds` since they met.
fn talk(stage: &mut Stage, seconds: f32) {
    for (number, actor) in stage.actors.iter_mut().enumerate() {
        actor.clip = standing(1.0);
        sway(&mut actor.clip, number, seconds);
    }
}

/// From three sides, light to heavy: how far they go and how long it takes, that the other goes along by less, and that the hands
/// stay together.
#[test]
fn whoever_is_struck_in_a_handshake_gives_way_and_comes_back() {
    for weight in 0..3 {
        for way in 0..3 {
            let off = against_nobody_struck(
                1,
                [1, 1],
                60,
                |stage, frame| talk(stage, frame as f32 / 60.0),
                |stage, frame| {
                    if frame == 10 {
                        assert!(stage.groups.strike(who(0), blow(weight, way)));
                    }
                },
            );
            let far = off.iter().map(|off| off[0]).fold(0.0, f32::max);
            let back = 1 + off.iter().rposition(|off| off[0] > 0.005).expect("they went somewhere") - 10;
            let (least, most, ticks) = [(0.012, 0.03, 26), (0.022, 0.045, 32), (0.035, 0.065, 38)][weight];
            assert!((least..most).contains(&far) && back <= ticks, "{weight} {way}: {far} m, {back} ticks");
            let theirs = off.iter().map(|off| off[1]).fold(0.0, f32::max);
            let home = 1 + off.iter().rposition(|off| off[1] > 0.005).unwrap_or(10) - 10;
            assert!(
                (0.001..0.5 * far).contains(&theirs) && home <= ticks,
                "{theirs} of {far} m, {home} ticks"
            );
            assert!(off[..10].iter().chain(&off[58..]).all(|off| *off == [0.0; 2]), "the bits of the answer");
        }
    }
}

/// The same blow at 30, 60 and 144 frames a second, while both sway.
#[test]
fn it_looks_the_same_at_any_frame_rate() {
    // `many` frames in `of` ticks: how far they're off at the end of every tick at which a frame ends too.
    let run = |many: u64, of: u64| {
        let at = |tick: u64| (tick * many / of) as usize;
        let off = against_nobody_struck(
            1,
            [many, of],
            at(60),
            |stage, frame| talk(stage, (frame as u64 * of) as f32 / (60 * many) as f32),
            |stage, frame| {
                if frame == at(10) {
                    assert!(stage.groups.strike(who(0), blow(1, 0)));
                }
            },
        );
        (1..=60).map(|tick| (tick % of == 0).then(|| off[at(tick) - 1][0])).collect::<Vec<_>>()
    };
    let at_60 = run(1, 1);
    for other in [run(1, 2), run(12, 5)] {
        for (tick, (at_60, other)) in at_60.iter().zip(&other).enumerate() {
            let (Some(at_60), Some(other)) = (at_60, other) else { continue };
            assert!((at_60 - other).abs() < 3e-4, "tick {}: {other} and {at_60} m", tick + 1);
        }
    }
}

/// Nobody has a new pose, so nothing would be solved or drawn.
#[test]
fn whoever_stands_still_gives_way() {
    let still = |stage: &mut Stage, _: usize| stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    let off = against_nobody_struck(1, [1, 1], 70, still, |stage, frame| {
        if frame == 20 {
            assert!(!stage.groups.groups()[0].is_drawn_anew());
            assert!(stage.groups.strike(who(0), blow(1, 0)));
        }
        if (21..40).contains(&frame) {
            assert!(stage.groups.groups()[0].is_drawn_anew(), "frame {frame}");
        }
    });
    let far = off.iter().map(|off| off[0]).fold(0.0, f32::max);
    assert!((0.022..0.045).contains(&far), "{far} m");
    assert_eq!(off[69], [0.0; 2]);
}

/// Somebody hits whom they hold: a hit stops both, and so the group's clock, but not the world's.
#[test]
fn a_hit_that_stops_everybody_still_bends_them() {
    let clocks = |stage: &mut Stage, frame: usize| {
        let goes_on = !(10..18).contains(&frame);
        stage.actors.iter_mut().for_each(|actor| actor.plays = goes_on);
    };
    let off = against_nobody_struck(1, [1, 1], 70, clocks, |stage, frame| {
        if frame == 10 {
            assert!(stage.groups.strike(who(0), blow(1, 0)));
        }
    });
    let held = off[12][0];
    assert!(held > 0.02, "bent by {held} m");
    assert!(off[12][1] > 0.005, "and the other by {} m", off[12][1]);
    assert!(off[12..18].iter().all(|it| *it == off[12]), "and held there");
    assert!(off[45..].iter().all(|off| off[0] < 0.005) && off[69] == [0.0; 2]);

    // Only the one who's struck stands still, and the other goes on.
    let theirs = |stage: &mut Stage, frame: usize| stage.actors[0].plays = !(10..18).contains(&frame);
    let alone = against_nobody_struck(1, [1, 1], 70, theirs, |stage, frame| {
        if frame == 10 {
            assert!(stage.groups.strike(who(0), blow(1, 0)));
        }
    });
    // The other's own time brings them back meanwhile, and all that tells whoever stands still is their hand.
    assert!(alone.iter().zip(&off).all(|(one, other)| (one[0] - other[0]).abs() < 3e-5));
    assert!(alone[13..18].iter().all(|[_, other]| *other < off[13][1] - 5e-4));
}

/// Nor does anybody go on twice in a frame, whether the group's clock moves them or the world's.
#[test]
fn a_frame_solved_twice_is_one_frame() {
    for plays in [true, false] {
        let run = |times: usize| {
            let (mut stage, ..) = shaking(1);
            assert!(stage.groups.strike(who(0), blow(2, 0)));
            stage.actors.iter_mut().for_each(|actor| actor.plays = plays);
            let begins = drawn(&stage)[0];
            let mut seen = Vec::new();
            for _ in 0..12 {
                stage.frame_solved(TICK, times);
                seen.push(drawn(&stage));
            }
            let far = seen.iter().map(|now| apart(&now[0], &begins)).fold(0.0, f32::max);
            assert!(far > 0.03, "{far} m, or this shows nothing");
            seen
        };
        for (frame, (once, twice)) in run(1).iter().zip(&run(2)).enumerate() {
            assert!((0..2).all(|who| is_same(&once[who], &twice[who])), "clocks run: {plays}, frame {frame}");
        }
    }
}

/// A game that's paused draws what it drew.
#[test]
fn a_pause_holds_everything() {
    let (mut stage, ..) = shaking(1);
    assert!(stage.groups.strike(who(0), blow(2, 0)));
    stage.frames(4);
    stage.frame(TICK / 3);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    let paused = drawn(&stage);
    for _ in 0..5 {
        stage.frame(0);
        let now = drawn(&stage);
        assert!(is_same(&now[0], &paused[0]) && is_same(&now[1], &paused[1]));
    }
    // One who turns while nothing goes by takes the push along.
    let before = stage.at(0, "sternum").point;
    stage.actors[0].root.translation.x += 0.01;
    stage.frame(0);
    let way = stage.at(0, "sternum").point - before;
    assert!(way.distance(Vec3::X * 0.01) < 0.003, "{way}");
}

/// Two within one tick are one, whatever frames they came in.
#[test]
fn blows_before_a_tick_add_up() {
    let run = |frames: &[(usize, Blow)]| {
        against_nobody_struck(
            1,
            [4, 1],
            200,
            |_, _| (),
            |stage, frame| {
                for (_, blow) in frames.iter().filter(|(at, _)| *at == frame) {
                    assert!(stage.groups.strike(who(0), *blow));
                }
            },
        )
    };
    let (one, other) = (blow(0, 0), blow(0, 2));
    let both = Blow { velocity: one.velocity + other.velocity, spin: one.spin + other.spin };
    assert_eq!(run(&[(41, one), (42, other)]), run(&[(43, both)]));
}

#[test]
fn a_blow_that_nobody_answers_is_said_to_be_none() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (3.0, 0.0, 0.0), (3.0, 0.75, PI)]);
    let hit = blow(1, 0);
    assert!(!stage.groups.strike(who(0), hit), "in no group");
    let (one, _) = stage.together(&[0, 1]);
    let (other, _) = stage.together(&[2, 3]);
    assert!(!stage.groups.strike(who(0), hit), "not posed yet");
    stage.frames(2);
    assert!(stage.groups.strike(who(0), hit));
    assert!(stage.groups.strike(who(1), hit), "a group's others have the same");
    assert!(!stage.groups.strike(who(2), hit), "there is one alone");
    stage.frames(60);
    assert!(stage.groups.strike(who(2), hit), "the first are home");
    assert!(!stage.groups.strike(who(0), hit));

    // A group that ends in the middle of it leaves it to the next, and so does a restart.
    stage.frames(3);
    stage.groups.tear(who(2), Torn::Gone);
    stage.groups.tear(who(3), Torn::Gone);
    stage.frame(TICK);
    assert!(stage.groups.groups().iter().all(|group| group.key() != other));
    let before = drawn(&stage);
    // Who has the same place in the first group as the one who was struck had in theirs.
    assert!(stage.groups.strike(who(1), hit));
    stage.frames(3);
    assert!(apart(&drawn(&stage)[1], &before[1]) > 0.01);
    assert!(apart(&drawn(&stage)[0], &before[0]) < 1e-5, "nothing of it is left on them");
    stage.groups.restart(8);
    let (again, _) = stage.together(&[0, 1]);
    assert_ne!(again, one);
    stage.frame(TICK);
    let before = drawn(&stage);
    assert!(stage.groups.strike(who(0), hit));
    stage.frames(3);
    assert!(apart(&drawn(&stage)[1], &before[1]) < 1e-5);

    // Without any nobody gives way.
    let (mut stage, ..) = shaking(0);
    assert!(!stage.groups.strike(who(0), hit));
}

/// Whoever is torn out in the middle of a recoil is drawn on from where it had them.
#[test]
fn whoever_leaves_takes_the_push_along() {
    let ((mut stage, ..), (mut quiet, ..)) = (shaking(1), shaking(0));
    assert!(stage.groups.strike(who(0), blow(2, 0)));
    for stage in [&mut stage, &mut quiet] {
        stage.frames(5);
    }
    let [was, partner] = drawn(&stage);
    let pushed = apart(&was, &drawn(&quiet)[0]);
    assert!(pushed > 0.02, "{pushed} m");
    stage.groups.tear(who(0), Torn::Forced);
    stage.frame(TICK);
    let [(gone, kept)] = &mut stage.kept[..] else { panic!("they keep something") };
    assert_eq!(*gone, who(0));
    let mut pose = stage.actors[0].clip;
    assert!(kept.lay_on(&stage.body, &mut pose, 0));
    assert!(apart(&pose, &was) < 1e-5, "{} m", apart(&pose, &was));
    assert!(apart(&drawn(&stage)[1], &partner) < 0.03, "whoever stays lets go at the pace of a hand");

    // So is whoever goes by themselves, once nothing holds them, from where that frame had them.
    let recoil = |leaves: bool| {
        let (mut stage, hold) = shaking(1);
        stage.let_go(hold);
        stage.frames(40);
        assert!(stage.groups.strike(who(0), blow(1, 0)));
        stage.frames(4);
        if leaves {
            stage.leave(0);
        }
        stage.frame(TICK);
        stage
    };
    let (mut stage, was) = (recoil(true), recoil(false).actors[0].drawn);
    stage.frame(TICK);
    let [(_, kept)] = &mut stage.kept[..] else { panic!("they keep something") };
    let mut pose = stage.actors[0].clip;
    assert!(kept.lay_on(&stage.body, &mut pose, 0) && apart(&pose, &stage.actors[0].clip) > 0.02);
    assert!(apart(&pose, &was) < 1e-5, "{} m", apart(&pose, &was));

    // The other way round: the partner goes, and the recoil goes on.
    let run = |tears: bool| {
        let (mut stage, hold) = shaking(1);
        let hands = stage.key(hold);
        assert!(stage.groups.strike(who(0), blow(1, 0)));
        stage.frames(4);
        if tears {
            stage.groups.tear(who(1), Torn::Gone);
        } else {
            stage.let_go(hold);
        }
        let held = What::Ended(hands, Why::Torn);
        let sternum: Vec<_> = (0..30)
            .map(|_| {
                stage.frame(TICK);
                stage.at(0, "sternum").point
            })
            .collect();
        assert_eq!(stage.happened(held), tears);
        sternum
    };
    let most = run(true).iter().zip(run(false)).map(|(one, other)| one.distance(other)).fold(0.0, f32::max);
    assert!(most < 0.004, "{most} m");
}

/// Struck and gone before the next tick: nothing of the blow is seen on them or on whoever stays, and the bodies are there
/// for somebody else. Struck once they're gone, they're told.
#[test]
fn whoever_leaves_before_the_tick_takes_no_blow_along() {
    let leave = |strikes: bool, tears: bool| {
        let (mut stage, hold) = shaking(1);
        if !tears {
            // Nothing holds them any more, so they're out once no hold names them.
            stage.let_go(hold);
            stage.frames(40);
        }
        assert!(!strikes || stage.groups.strike(who(0), blow(2, 0)));
        if tears {
            stage.groups.tear(who(0), Torn::Forced);
        } else {
            // They go with the next frame, in which no tick comes.
            stage.leave(0);
            stage.frame(TICK / 4);
        }
        assert!(!stage.groups.strike(who(0), blow(2, 0)), "they're out");
        let mut seen = Vec::new();
        for _ in 0..30 {
            stage.frame(TICK);
            seen.push(drawn(&stage)[1]);
        }
        let mut pose = stage.actors[0].clip;
        if let Some((_, kept)) = stage.kept.first_mut() {
            kept.lay_on(&stage.body, &mut pose, 0);
        }
        seen.push(pose);
        (stage, seen)
    };
    for tears in [true, false] {
        let ((mut stage, struck), (_, quiet)) = (leave(true, tears), leave(false, tears));
        assert!(struck.iter().zip(&quiet).all(|(one, other)| is_same(one, other)), "torn: {tears}");
        assert!(stage.groups.strike(who(1), blow(1, 0)), "torn: {tears}, and the bodies are free");
    }

    // Whoever still has to let go is there for the tick, and gives way until they're out.
    let (mut stage, hold) = shaking(1);
    stage.let_go(hold);
    stage.leave(0);
    let before = drawn(&stage)[0];
    assert!(stage.groups.strike(who(0), blow(2, 0)));
    stage.frames(2);
    assert!(apart(&drawn(&stage)[0], &before) > 0.03);
}

/// A trunk goes with a blow, whoever's hand is on it, and the hand goes with the trunk: one that grips and one that only lies there.
#[test]
fn a_hand_on_a_chest_goes_with_it() {
    for kind in [ContactKind::Grip, ContactKind::Touch] {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.55, PI)]);
        stage.together(&[0, 1]);
        stage.frame(TICK);
        stage.hold(&[HoldContact { kind, ..grip((1, "palm_r"), (0, "sternum"), 0) }]);
        stage.frames(60);
        let (chest, hand) = (stage.at(0, "sternum").point, stage.at(1, "palm_r").point);
        let apart = chest.distance(hand);
        assert!(apart < HELD);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        let (mut far, mut open) = (0.0_f32, 0.0_f32);
        for _ in 0..60 {
            stage.frame(TICK);
            far = far.max(stage.at(0, "sternum").point.distance(chest));
            open = open.max(stage.at(0, "sternum").point.distance(stage.at(1, "palm_r").point));
        }
        assert!(far > 0.03, "{kind:?}: {far} m");
        assert!(open < apart + 0.008, "{kind:?}: {open} m apart, and {apart} before");
        let back =
            stage.at(0, "sternum").point.distance(chest).max(stage.at(1, "palm_r").point.distance(hand));
        assert!(back < 1e-4, "{kind:?}: {back} m");
        assert!(
            !stage.events.iter().any(|event| matches!(event.what, What::Ended(..))),
            "nor does it end the hold"
        );
    }
}

/// Whoever stands by holds nobody and feels nothing, to the bit, and whoever is out of the group but for letting go stops nobody.
#[test]
fn who_holds_nobody_feels_nothing_and_a_ghost_stops_nobody() {
    // The third stands right behind the first.
    let run = |third: Option<bool>, is_struck: bool| {
        let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI), (0.0, -0.21, 0.0)]);
        let everybody: &[usize] = if third.is_some() { &[0, 1, 2] } else { &[0, 1] };
        stage.together(everybody);
        stage.frame(TICK);
        stage.hold(&[handshake()]);
        if third == Some(true) {
            stage.hold(&[grip((2, "palm_r"), (0, "shoulder_top_r"), 0)]);
        }
        stage.frames(40);
        if third == Some(true) {
            stage.groups.tear(who(2), Torn::Forced);
        }
        assert!(!is_struck || stage.groups.strike(who(0), blow(2, 0)));
        let theirs = (0..12).map(|_| {
            stage.frame(TICK);
            (stage.at(0, "sternum").point, stage.actors[2].drawn)
        });
        theirs.collect::<Vec<_>>()
    };
    let [alone, stopped, gone] = [None, Some(false), Some(true)].map(|third| {
        let (struck, quiet) = (run(third, true), run(third, false));
        let is_alike = struck.iter().zip(&quiet).all(|(now, without)| is_same(&now.1, &without.1));
        assert!(is_alike, "{third:?}: who holds nobody is moved");
        struck.iter().zip(&quiet).map(|(now, without)| now.0.distance(without.0)).fold(0.0, f32::max)
    });
    assert!(stopped < 0.9 * alone, "{stopped} of {alone} m");
    assert!((gone - alone).abs() < 0.1 * alone, "{gone} m past a ghost, and {alone}");
}

/// Two holds of which one lets go in the middle of it, and a hand that's on its way to another: only what's firm holds.
#[test]
fn a_hold_that_ends_in_a_recoil_throws_nobody() {
    let run = |lets_go: Option<usize>| {
        let (mut stage, hold) = shaking(1);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        let mut most = 0.0_f32;
        for frame in 0..60 {
            if lets_go == Some(frame) {
                stage.let_go(hold);
            }
            let before = drawn(&stage);
            stage.frame(TICK);
            let now = drawn(&stage);
            most = most.max(apart(&now[0], &before[0])).max(apart(&now[1], &before[1]));
        }
        most
    };
    let held = run(None);
    for at in [0, 1, 3, 8] {
        let most = run(Some(at));
        assert!(most < held + 0.003, "let go at {at}: {most} m in a tick, and {held} held on to");
    }
}

/// If there are more contacts than a response minds, those that grip come first. The others here are within one hand or foot, and
/// older.
#[test]
fn what_grips_goes_before_what_lies_there() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    stage.together(&[0, 1]);
    stage.frame(TICK);
    for one in 0..2 {
        // Turned as they like, more of them have room.
        let feathers = feathers(one).into_iter();
        stage.hold(&feathers.map(|touch| HoldContact { facing: false, ..touch }).collect::<Vec<_>>());
    }
    stage.hold(&[handshake()]);
    stage.frames(60);
    assert!(stage.groups.strike(who(0), blow(1, 0)));
    stage.frame(TICK);
    let pushes = stage.groups.groups()[0].pushes.as_ref().expect("somebody was struck");
    let (_, ties) = pushes.leads.at(TICK);
    assert_eq!(ties.len(), MAX_TIES);
    assert_eq!(ties[0].ends.map(|(_, segment, _)| segment), [SegmentId::RightHand; 2]);
    assert!(ties[1..].iter().all(|tie| tie.ends[0].0 == tie.ends[1].0));
}

/// What the rows of a tick come to: a hand on the world is led, and a trunk that leans on it goes along. What's between two people
/// is said once, what's held first, as far out of its skin as asked and as far off as it may slide.
#[test]
fn a_part_has_one_owner_in_a_tick() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.55, PI)]);
    let (_, members) = stage.together(&[0, 1]);
    let [a, b] = members[..] else { panic!("two") };
    stage.frame(TICK);
    let mut clock = GroupClock::start(GroupKey { run: 9, slot: 0, generation: 1 });
    let (mut set, mut draft) = (ContactSet::new(clock), Draft::new());
    for key in [a, b] {
        set.bind_member(key, stage.body.effectors().clone()).expect("a new one");
    }
    let on = |member, anchor: &str| ContactEnd::Anchor { member, anchor: AnchorId::named(anchor).unwrap() };
    let world = ContactEnd::World { dir: ProbeDir::AlongNormal, reach: 0.1 };
    let lies = |id, [one, other]: [ContactEnd; 2], effector_end| {
        let spec = ContactSpec {
            id: ContactId::new(id).expect("a number"),
            generation: 0,
            a: one,
            b: other,
            kind: ContactKind::Touch,
            effector_end,
            support_modes: [SupportMode::Free; 2],
            gap: 0.01,
            tolerance: 0.0,
            slide: 0.03,
            weight: ContactLoad::FULL,
            priority: 0,
            flags: ContactFlags::NONE,
            breaks: None,
        };
        let contact = Contact::new(spec).expect("a contact");
        Request { contact, motion: Motion::Follow, let_go_ticks: 9, make_way_ticks: 9 }
    };
    let requests = [
        lies(0, [on(b, "palm_l"), world], Some(Endpoint::A)),
        lies(1, [on(b, "upper_back"), world], None),
        lies(2, [on(a, "palm_r"), on(b, "sternum")], Some(Endpoint::A)),
    ];
    for _ in 0..9 {
        let interval = clock.advance(&[TICK]).expect("a tick");
        for tick in interval.ticks() {
            let batch = Batch { runtime: &requests, ..Batch::default() };
            set.propose(tick, &batch, &mut draft).expect("a batch").commit();
        }
        clock = interval.end();
    }
    let mut leads = Leads::new();
    leads.push(0, &stage.groups.groups()[0].seats, set.rows());
    let (led, ties) = leads.at(0);
    let feet = Segments::NONE.with(SegmentId::LeftFoot).with(SegmentId::RightFoot);
    assert_eq!(led[a.slot()], feet);
    assert_eq!(led[b.slot()], feet.with(SegmentId::LeftHand));
    let [tie] = ties else { panic!("{ties:?}") };
    let place = |name: &str| stage.body.anchor(AnchorId::named(name).unwrap()).unwrap();
    let [held, hand] = ["sternum", "palm_r"].map(place);
    let out = Vec3::from_array(held.point) + Vec3::from_array(held.normal) * 0.01;
    assert_eq!(tie.ends, [(b, held.segment, out), (a, hand.segment, Vec3::from_array(hand.point))]);
    assert!((tie.tolerance - 0.05).abs() < 1e-6 && tie.is_firm);
}

/// A foot that stands stays where it is, on its heel or its toes alone too, and one that's lifted goes along.
#[test]
fn a_foot_that_stands_isnt_moved() {
    for left in [[1.0, 0.6], [1.0, 0.0], [0.0, 1.0]] {
        stays_on(left);
    }
}

/// Strikes somebody whose left heel and ball stand so firmly, and whose right foot is all but lifted.
fn stays_on([heel, ball]: [f32; 2]) {
    let (mut stage, ..) = shaking(1);
    stage.actors[0].stands = [heel, ball, 0.3, 0.0];
    stage.frames(2);
    let feet = |stage: &Stage| ["heel_l", "heel_r"].map(|heel| stage.at(0, heel).point);
    let stood = feet(&stage);
    assert!(stage.groups.strike(who(0), blow(2, 0)));
    let mut most = [0.0_f32; 2];
    for _ in 0..50 {
        stage.frame(TICK);
        for (most, (now, stood)) in most.iter_mut().zip(feet(&stage).iter().zip(&stood)) {
            *most = most.max(now.distance(*stood));
        }
    }
    // Turns are all that's drawn, so what the solver leaves open in a knee is in the foot.
    assert!(most[0] < 5e-4 && most[1] > 0.005, "on {heel} and {ball}: {most:?} m");
}

/// Over four ticks owed the clock is cut, and nobody's body can go on from where it was: what's left of a blow fades.
#[test]
fn a_frame_that_took_too_long_ends_a_push() {
    let run = |ticks: u64| {
        let (mut stage, ..) = shaking(1);
        let quiet = drawn(&stage);
        assert!(stage.groups.strike(who(0), blow(2, 0)));
        stage.frames(3);
        stage.frame(ticks * TICK);
        let left = apart(&drawn(&stage)[0], &quiet[0]);
        stage.frames(9);
        (left, apart(&drawn(&stage)[0], &quiet[0]))
    };
    let ((goes_on, still), (faded, gone)) = (run(4), run(9));
    assert!(goes_on > 0.01 && still > 0.003, "{goes_on} and {still} m");
    assert!(faded > 0.01 && gone < 1e-4, "{faded} and {gone} m");
}

/// People who run hand in hand for so long that the group's space begins elsewhere twice.
#[test]
fn whoever_runs_gives_way_as_whoever_stands() {
    // At 30 frames a second, so that a tick is in the middle of a frame.
    let run = |speed: f32| {
        let step = move |stage: &mut Stage, _: usize| {
            for actor in &mut stage.actors {
                actor.root.translation.x += speed / 30.0;
            }
        };
        against_nobody_struck(1, [1, 2], 200, step, |stage, frame| {
            // One is under way as the space moves, after 16 m.
            if frame % 20 == 15 {
                assert!(stage.groups.strike(who(0), blow(1, frame / 20 % 3)));
            }
        })
    };
    let (stands, runs) = (run(0.0), run(6.0));
    for (frame, (one, other)) in stands.iter().zip(&runs).enumerate() {
        assert!((one[0] - other[0]).abs() < 5e-4, "frame {frame}: {} and {} m", one[0], other[0]);
    }
}

/// At 15 frames a second somebody who spins round turns by 60° in one. Their bodies follow a tick at a time.
#[test]
fn whoever_spins_gives_way_at_few_frames_too() {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0)]);
    let _ = stage.together(&[0]);
    let mut turned = 0.0;
    let mut far = Vec::new();
    for frame in 0..26 {
        turned += PI / 3.0;
        stage.actors[0].root = root(0.0, 0.0, turned);
        if frame == 5 {
            assert!(stage.groups.strike(who(0), blow(2, 0)));
        }
        stage.frame(4 * TICK);
        far.push(apart(&stage.actors[0].drawn, &stage.actors[0].clip));
    }
    // So fast they trail by some 5 mm, and so it ends 60 ticks after the blow, and 12 more.
    assert!(far[5] > 0.03 && far[8] > 0.005 && far[17] < 0.01 && far[25] < 1e-6, "{far:?}");
}

/// Both are struck again and again beside a wall, while an arm goes round between it and the body. How far that may go goes by the
/// answer that was drawn, without the push on it, so every answer has the bits it has where nobody's struck.
#[test]
fn a_push_changes_no_answer_beside_a_wall() {
    let (mut struck, mut quiet) = (shaking(1).0, shaking(0).0);
    let wall = Obstacle {
        shape: Solid::Box { half: Vec3::new(0.5, 1.5, 3.0) },
        at: Frame { translation: Vec3::new(-0.72, 1.0, 0.3), ..Frame::IDENTITY },
        key: 0,
    };
    let mut pushed = 0;
    for frame in 0..300 {
        if frame % 20 == 0 {
            assert!(struck.groups.strike(who(frame / 20 % 2), blow(2, frame as usize / 20 % 3)));
        }
        let answers = [&mut struck, &mut quiet].map(|stage| {
            for (n, actor) in stage.actors.iter_mut().enumerate() {
                actor.clip = standing(1.0);
                let angle = 0.3 * sin(frame as f32 / 60.0 * 0.7 * 2.0 * PI + n as f32);
                actor.clip[SegmentId::LeftUpperArm.index()].rotation *= quat_from_axis_angle(Vec3::X, angle);
            }
            stage.groups.groups()[0].stand_among(&[wall]);
            stage.frame(TICK);
            let seats = stage.groups.groups()[0].seats.iter().flatten();
            seats.map(|seat| seat.drawn.expect("an answer")).collect::<Vec<_>>()
        });
        pushed += usize::from(!is_same(&struck.actors[1].drawn, &quiet.actors[1].drawn));
        for (n, (answer, without)) in answers[0].iter().zip(&answers[1]).enumerate() {
            assert!(is_same(answer, without), "frame {frame}: {n} has other bits");
        }
    }
    assert!(pushed > 200, "pushed in {pushed} frames");
}
