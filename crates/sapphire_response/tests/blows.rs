//! What a blow does to somebody, and that it's gone again.

use std::sync::Arc;

use sapphire_body::{Blow, Body, Frame, LimitReading, SegmentId, Segments};
use sapphire_math::Vec3;
use sapphire_math::det::quat_from_axis_angle;

mod common;
use common::*;

/// The bounds of the M7 plan's page on this: how far a blow may take any part, at least and at most in millimetres, and
/// after how many ticks it has to be back under 5 mm and 1°, by its weight.
const BOUNDS: [(f32, f32, usize); 3] = [(15.0, 26.0, 24), (25.0, 41.0, 30), (38.0, 60.0, 36)];

#[test]
fn a_blow_is_gone_in_time_while_a_clip_plays() {
    for (weight, (least, most, by)) in BOUNDS.into_iter().enumerate() {
        for way in 0..WAYS.len() {
            // Anywhere in the swing.
            for begun in [30, 41, 52, 73] {
                let mut stage = Stage::alone(1.0);
                stage.frames(begun);
                let (far, turned, ticks) = stage.struck(blow(weight, way), 80);
                let far = far * 1e3;
                assert!((least..=most).contains(&far), "weight {weight} way {way}: {far} mm");
                assert!(turned < 16.0, "weight {weight} way {way}: {turned}°");
                assert!(ticks <= by, "weight {weight} way {way}: {ticks} ticks");
                assert!(!stage.response.is_awake(), "weight {weight} way {way}: never at rest");
            }
        }
    }
}

#[test]
fn nobody_pushed_nothing_drawn() {
    let mut stage = Stage::alone(1.0);
    stage.frames(90);
    assert!(!stage.response.is_awake());
    let first = &stage.actors[0];
    assert!(stage.response.pushed(first.key, 0.5, &first.is).is_none());
}

/// It begins with no more than a part's speed gives it in a tick, and what's left as the bodies go fades.
#[test]
fn it_begins_and_ends_without_a_jump() {
    // In a tick, by weight: the prototype's 17, 26 and 39 mm, and a little.
    for (weight, most) in [0.019, 0.029, 0.042].into_iter().enumerate() {
        for way in 0..WAYS.len() {
            // One who swings twice a second is never near, so their bodies go wherever they are.
            for rate in [0.0, 1.0, 2.0] {
                let mut stage = Stage::alone(rate);
                stage.frames(30);
                stage.struck(blow(weight, way), 100);
                let went = stage.fastest(30);
                assert!(went < most, "weight {weight} way {way} at {rate} Hz: {went} m in a tick");
                // Long after the blow only the end is left to jump.
                let late = stage.fastest(30 + 45);
                assert!(late < 0.004, "weight {weight} way {way} at {rate} Hz: {late} m in a late tick");
                assert!(!stage.response.is_awake());
            }
        }
    }
}

/// And that fade neither begins nor ends with a jolt: it takes over at the speed at which they were coming home, and slows down.
#[test]
fn what_is_left_fades_without_a_jolt() {
    const FADES: usize = 12;
    for (weight, way) in (0..3).flat_map(|weight| (0..WAYS.len()).map(move |way| (weight, way))) {
        let mut stage = Stage::alone(1.0);
        stage.frames(30);
        stage.actors[0].blow = Some(blow(weight, way));
        let mut offs = Vec::new();
        while offs.is_empty() || stage.response.is_awake() {
            stage.frame(TICK);
            let [drawn, is] = [&stage.actors[0].drawn, &stage.actors[0].is].map(Body::in_model);
            offs.push(drawn.iter().zip(&is).map(|(a, b)| a.translation - b.translation).collect::<Vec<_>>());
        }
        offs.push(vec![Vec3::ZERO; offs[0].len()]);
        // By how much any joint's speed changes from a tick to the next, in millimetres a tick.
        let jolt = |three: &[Vec<Vec3>]| {
            let two = three[0].iter().zip(&three[2]);
            two.zip(&three[1]).map(|((&a, &c), &b)| (a - b * 2.0 + c).length() * 1e3).fold(0.0, f32::max)
        };
        let jolts: Vec<f32> = offs[offs.len() - FADES - 4..].windows(3).map(jolt).collect();
        let (begins, ends) = jolts.split_at(jolts.len() - 3);
        assert!(begins.iter().all(|&jolt| jolt < 0.33), "weight {weight} way {way}: {jolts:?}");
        assert!(ends.iter().all(|&jolt| jolt < 0.06), "weight {weight} way {way}: {jolts:?}");
    }
}

/// With a pose that stands still a blow is the same to the bit at any frame rate. With one that swings, the clip is sampled
/// more or less finely.
#[test]
fn the_same_blow_at_30_60_and_144_frames() {
    let run = |span: u64, rate: f32| {
        let mut stage = Stage::alone(rate);
        // To the same tick at each rate, and there's a frame that ends on it.
        let to = |stage: &mut Stage, tick: usize| {
            while stage.ticks.len() < tick {
                stage.frame(span);
            }
        };
        to(&mut stage, 40);
        stage.actors[0].blow = Some(blow(1, 2));
        to(&mut stage, 120);
        stage
    };
    let still = RATES.map(|span| run(span, 0.0));
    let swings = RATES.map(|span| run(span, 1.0));
    for other in [0, 2] {
        assert_eq!(still[1].ticks[..120], still[other].ticks[..120], "rate {other}");
        let body = &swings[1].actors[0].body;
        for (tick, (a, b)) in swings[1].ticks.iter().zip(&swings[other].ticks).take(120).enumerate() {
            let (way, turn) = apart(body, a, b);
            assert!(way < 0.005 && turn < 1.0, "rate {other}, tick {tick}: {way} m, {turn}°");
        }
    }
}

/// What's drawn between two ticks lies between them, on the pose of the very frame.
#[test]
fn the_animation_isnt_late() {
    let mut stage = Stage::alone(1.0);
    stage.frames(30);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(4);
    let ticks = stage.ticks.len();
    stage.frame(TICK / 4);
    assert_eq!(stage.ticks.len(), ticks, "no tick is owed");
    let first = &stage.actors[0];
    let ends = [0.0, 1.0].map(|share| stage.response.pushed(first.key, share, &first.is).expect("struck"));
    let [before, now] = ends.map(|end| apart(&first.body, &end, &first.drawn).0);
    let all = apart(&first.body, &ends[0], &ends[1]).0;
    assert!(
        (before - all * 0.25).abs() < all * 0.1 && (now - all * 0.75).abs() < all * 0.1,
        "{before} {now}"
    );
}

/// A blow's first two ticks run. Then the body stays as far bent as it is, and goes on from there.
#[test]
fn hitstop_holds_the_body_bent() {
    let run = |stop: usize| {
        let mut stage = Stage::alone(1.0);
        stage.frames(30);
        stage.actors[0].blow = Some(blow(1, 0));
        stage.actors[0].is_frozen = stop > 0;
        stage.frames(stop);
        stage.actors[0].is_frozen = false;
        stage.frames(80);
        assert!(!stage.response.is_awake());
        stage
    };
    let (free, held) = (run(0), run(8));
    let body = &free.actors[0].body;
    let widest = free.seen(30).0;
    let stands = people::standing(1.0);
    let bent = |pose: &Pose| apart(body, &stands, pose).0;
    let first = bent(&held.ticks[31]);
    assert!(first > 0.9 * widest, "{first} of {widest} m after two ticks");
    for tick in 32..38 {
        let (way, turn) = apart(body, &held.ticks[31], &held.ticks[tick]);
        assert!(way < 1e-5 && turn < 0.01, "tick {tick}: {way} m, {turn}°");
    }
    // From there it goes home as it would have, but for the clip, which has swung no farther meanwhile.
    for (tick, (a, b)) in free.ticks[32..].iter().zip(&held.ticks[38..]).enumerate() {
        let (way, _) = apart(body, a, b);
        assert!(way < 0.006, "tick {tick}: {way} m");
    }
    assert!(held.seen(30).0 < 1.05 * widest, "it doesn't go on to bend");
}

/// Whoever stops on the way home goes on as fast as they were going.
#[test]
fn whoever_stops_in_a_recoil_gets_their_speed_back() {
    let run = |stop: usize| {
        let mut stage = Stage::alone(0.0);
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 0));
        stage.frames(8);
        stage.actors[0].is_frozen = true;
        stage.frames(stop);
        stage.actors[0].is_frozen = false;
        stage.frames(60);
        stage.ticks
    };
    let (free, held) = (run(0), run(6));
    let body = people::person(1.0);
    for (tick, (a, b)) in free[13..].iter().zip(&held[19..]).enumerate() {
        let (way, turn) = apart(&body, a, b);
        assert!(way < 5e-4 && turn < 0.1, "tick {tick}: {way} m, {turn}°");
    }
}

/// Nor does what's left of a push fade while somebody's time stands still.
#[test]
fn what_fades_waits_too() {
    let mut stage = Stage::alone(0.0);
    stage.frames(5);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(3);
    // Their bodies go.
    stage.clock = stage.clock.cut().expect("a number");
    stage.frames(3);
    stage.actors[0].is_frozen = true;
    stage.frames(20);
    assert!(stage.actors[0].off().0 > 0.015, "{} m", stage.actors[0].off().0);
    let last = &stage.ticks[stage.ticks.len() - 19..];
    assert!(last.windows(2).all(|two| two[0] == two[1]), "held to the bit");
    stage.actors[0].is_frozen = false;
    stage.frames(12);
    assert!(!stage.response.is_awake());
}

#[test]
fn a_blow_in_a_hitstop_has_its_own_two_ticks() {
    let mut stage = Stage::alone(1.0);
    stage.frames(30);
    stage.actors[0].is_frozen = true;
    stage.frames(5);
    let (far, ..) = stage.struck(blow(1, 0), 10);
    assert!((0.025..0.041).contains(&far), "{far} m");
    let last = &stage.ticks[stage.ticks.len() - 8..];
    assert!(last.windows(2).all(|two| two[0] == two[1]), "held to the bit");
    stage.actors[0].is_frozen = false;
    stage.frames(80);
    assert!(!stage.response.is_awake());
}

/// So has the second, which comes while the first holds them bent.
#[test]
fn a_second_blow_in_a_hitstop_bends_them_further() {
    let mut stage = Stage::alone(1.0);
    stage.frames(30);
    stage.actors[0].is_frozen = true;
    let (once, ..) = stage.struck(blow(1, 0), 6);
    let (twice, ..) = stage.struck(blow(1, 0), 6);
    assert!(twice > 1.5 * once, "{once} m, then {twice}");
    let last = &stage.ticks[stage.ticks.len() - 4..];
    assert!(last.windows(2).all(|two| two[0] == two[1]), "held to the bit");
    stage.actors[0].is_frozen = false;
    stage.frames(80);
    assert!(!stage.response.is_awake());
}

#[test]
fn a_second_blow_adds_up() {
    let run = |second: bool| {
        let mut stage = Stage::alone(1.0);
        stage.frames(30);
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(4);
        stage.actors[0].blow = second.then(|| blow(1, 0));
        stage.frames(90);
        assert!(!stage.response.is_awake());
        stage.seen(30)
    };
    let (one, two) = (run(false), run(true));
    assert!((1.3..2.2).contains(&(two.0 / one.0)), "{} m, then {} m", one.0, two.0);
    // And a flurry comes to an end as well.
    let mut stage = Stage::alone(1.0);
    stage.frames(30);
    for _ in 0..6 {
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(4);
    }
    assert!(stage.actors[0].hips_off() < 0.045, "{} m", stage.actors[0].hips_off());
    stage.frames(80);
    assert!(!stage.response.is_awake());
}

/// The body is at the size it's drawn: every part goes as many millimetres, and so a small one turns farther.
#[test]
fn at_four_fifths_the_same_blow_goes_as_far() {
    let run = |scale: f32| {
        let mut stage = Stage::new(vec![Actor::new(0, scale, move |_| people::standing(scale))]);
        stage.frames(5);
        stage.struck(blow(1, 0), 80)
    };
    let ((far, turned, ticks), (small_far, small_turned, small_ticks)) = (run(1.0), run(0.8));
    assert!((small_far / far - 1.0).abs() < 0.1, "{small_far} of {far} m");
    assert!((1.1..1.4).contains(&(small_turned / turned)), "{small_turned} of {turned}°");
    assert!(small_ticks.abs_diff(ticks) <= 4, "{small_ticks} and {ticks} ticks");
}

/// What the pose doesn't let go of stays with it to the bit, however hard the trunk is struck: here both feet and the hand
/// that holds another's.
#[test]
fn what_is_led_stays_and_the_arm_follows() {
    let led = feet().with(SegmentId::RightHand);
    // A hand held out in front, as in a handshake.
    let clip = |_: f32| {
        let mut pose = people::standing(1.0);
        people::turn(&mut pose, SegmentId::RightUpperArm, Vec3::X, -0.4);
        people::turn(&mut pose, SegmentId::RightForearm, Vec3::X, -1.0);
        pose
    };
    for way in 0..WAYS.len() {
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.actors[0].led = led;
        stage.frames(3);
        stage.actors[0].blow = Some(blow(2, way));
        let mut widest = 0.0_f32;
        for _ in 0..60 {
            stage.frame(TICK);
            let first = &stage.actors[0];
            let [bare, drawn] = [&first.is, &first.drawn].map(Body::in_model);
            for id in [SegmentId::RightHand, SegmentId::LeftFoot, SegmentId::RightFoot] {
                let [bare, drawn] = [bare, drawn].map(|pose| pose[id.index()].translation);
                assert!(bare.distance(drawn) < 0.0015, "way {way}: {id:?} is {} m off", bare.distance(drawn));
            }
            widest = widest.max(first.off().0);
        }
        assert!(widest > 0.03, "way {way}: the trunk gives way by {widest} m");
        stage.frames(15);
        assert!(!stage.response.is_awake(), "way {way}");
    }
}

/// A foot that comes down in a recoil, or a hand that takes hold: the pose takes hold of it within a few ticks, not at once.
#[test]
fn the_pose_takes_hold_gently() {
    let mut stage = Stage::alone(0.0);
    stage.actors[0].led = Segments::NONE;
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    stage.frames(3);
    let free = stage.fastest(5);
    let begun = stage.ticks.len();
    stage.actors[0].led = feet();
    stage.frames(80);
    assert!(stage.fastest(begun) < free, "{} m in a tick, and {free} before", stage.fastest(begun));
    assert!(!stage.response.is_awake());
    // And lets go of it as gently.
    stage.actors[0].blow = Some(blow(2, 0));
    stage.frames(2);
    let begun = stage.ticks.len();
    stage.actors[0].led = Segments::NONE;
    stage.frames(80);
    assert!(stage.fastest(begun) < free);
}

/// The same of a hand, which is far off its place in a recoil: it gets there in a few ticks, and stays.
#[test]
fn a_hand_that_takes_hold_in_a_recoil_doesnt_jump() {
    let hand = |stage: &Stage, tick: usize| {
        let [bare, drawn] = [&people::standing(1.0), &stage.ticks[tick]].map(Body::in_model);
        bare[SegmentId::LeftHand.index()].translation - drawn[SegmentId::LeftHand.index()].translation
    };
    let mut stage = Stage::alone(0.0);
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    stage.frames(9);
    let begun = stage.ticks.len() - 1;
    stage.actors[0].led = feet().with(SegmentId::LeftHand);
    stage.frames(30);
    let off = hand(&stage, begun).length();
    assert!(off > 0.01, "{off} m");
    for tick in begun..begun + 10 {
        let went = hand(&stage, tick).distance(hand(&stage, tick + 1));
        assert!(went < 0.45 * off, "{went} m in tick {tick}, of {off}");
    }
    // It's drawn at the end of an arm, whose joints give the solver's little.
    assert!(hand(&stage, begun + 15).length() < 0.0025, "{} m left", hand(&stage, begun + 15).length());
}

/// A clip that shakes a forearm so fast that no part of it is ever near: the bodies go all the same, 60 ticks after the blow.
#[test]
fn whoever_is_never_near_is_let_go_in_the_end() {
    let shakes = |seconds: f32| {
        let mut pose = people::standing(1.0);
        let is_odd = (seconds * 60.0).round() as u32 % 2 == 1;
        people::turn(&mut pose, SegmentId::LeftForearm, Vec3::X, if is_odd { -0.5 } else { 0.0 });
        pose
    };
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, shakes)]);
    stage.frames(30);
    stage.actors[0].blow = Some(blow(0, 0));
    stage.frames(58);
    assert!(stage.response.is_awake(), "or this shows nothing");
    stage.frames(16);
    assert!(!stage.response.is_awake());
}

/// A blow bends nobody's joints past where their limits end, but for what a clip holds past them itself: there the joint
/// stays with the clip.
#[test]
fn no_joint_goes_past_its_limit() {
    // Both elbows straight, and the left one a fifth of a radian past that.
    let clip = |_: f32| {
        let mut pose = people::standing(1.0);
        people::turn(&mut pose, SegmentId::RightForearm, Vec3::X, 0.38);
        people::turn(&mut pose, SegmentId::LeftForearm, Vec3::X, 0.6);
        // And leaning back nearly as far as they can.
        people::turn(&mut pose, SegmentId::Abdomen, Vec3::X, -0.48);
        people::turn(&mut pose, SegmentId::Neck, Vec3::X, -0.48);
        pose
    };
    for way in 0..WAYS.len() {
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.frames(5);
        let body = Arc::clone(&stage.actors[0].body);
        let past = |pose: &Pose| body.read_limits(pose).map(|read| read.map_or(0.0, |read| read.past()));
        let bare = past(&stage.actors[0].is);
        assert!(bare[SegmentId::LeftForearm.index()] > 0.1 && bare[SegmentId::RightForearm.index()] == 0.0);
        stage.frame(TICK);
        assert_eq!(stage.offs[5], (0.0, 0.0));
        stage.actors[0].blow = Some(blow(2, way));
        for tick in 0..60 {
            stage.frame(TICK);
            let drawn = past(&stage.actors[0].drawn);
            for (segment, (drawn, bare)) in drawn.iter().zip(&bare).enumerate() {
                // The solver gives a little.
                assert!(
                    drawn - bare < 0.03,
                    "way {way}, tick {tick}, segment {segment}: {drawn} past, {bare} bare"
                );
            }
        }
        assert!(!stage.response.is_awake());
    }
}

/// Strikes somebody whose arms are held as `turns` say, the left and the right alike, from every side, and gives the farthest
/// that `past` finds any part of an arm in any tick.
fn farthest_past(
    turns: [(SegmentId, Vec3, f32); 2],
    past: impl Fn(&LimitReading) -> f32,
    parts: [SegmentId; 2],
) -> f32 {
    let clip = move |_: f32| {
        let mut pose = people::standing(1.0);
        for (id, axis, angle) in turns {
            people::turn(&mut pose, id, axis, angle);
            people::turn(&mut pose, id.mirror(), axis, angle);
        }
        pose
    };
    let mut most = 0.0_f32;
    for way in 0..WAYS.len() {
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, way));
        for _ in 0..40 {
            stage.frame(TICK);
            let first = &stage.actors[0];
            let read = first.body.read_limits(&first.drawn);
            let read = parts.map(|id| past(&read[id.index()].expect("an arm's joints have limits")));
            most = read.into_iter().fold(most, f32::max);
        }
    }
    most
}

/// A hand that's bent to its bound, whichever way its forearm's end turns it, and a forearm that's turned to its own. The
/// solver gives a little, and more of an elbow in the corner of all it holds. With no limit it's 0.1 to 0.2 past.
#[test]
fn an_arm_stays_within_its_limits() {
    let hands = [SegmentId::LeftHand, SegmentId::RightHand];
    for (across, bend) in [(Vec3::X, 1.19), (Vec3::X, -1.19), (Vec3::Z, 0.49), (Vec3::Z, -0.49)] {
        for turn in [0.0, 1.2, -1.2] {
            let turns = [(hands[0], across, bend), (hands[0], Vec3::Y, turn)];
            let past = farthest_past(turns, |read| -read.swing_room, hands);
            assert!(past < 0.03, "bent {bend} about {across}, turned {turn}: {past} past");
        }
    }
    let forearms = [SegmentId::LeftForearm, SegmentId::RightForearm];
    for turn in [1.39, -1.39] {
        let turns = [(forearms[0], Vec3::Y, turn), (forearms[0], Vec3::X, -1.2)];
        let past = farthest_past(turns, |read| -read.twist_room, forearms);
        assert!(past < 0.05, "turned {turn}: {past} past");
    }
}

/// Nor does a joint pull a part off its pose, however that turns it and bends it. A hand takes the two in the other order
/// than an upper arm does, and only one that's both turned and bent shows whether its joint knows.
#[test]
fn a_blow_of_nothing_moves_nobody() {
    let hands = [SegmentId::LeftHand, SegmentId::RightHand];
    for (turn, bend) in [(0.0, 0.0), (1.2, 0.0), (0.0, 1.0), (1.2, 1.0), (-1.2, 1.0), (1.5, -1.0)] {
        for (across, hand) in
            [Vec3::X, Vec3::Z].into_iter().flat_map(|across| hands.map(|hand| (across, hand)))
        {
            let clip = move |_: f32| {
                let mut pose = people::standing(1.0);
                people::turn(&mut pose, hand, across, bend);
                people::turn(&mut pose, hand, Vec3::Y, turn);
                pose
            };
            let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
            stage.frames(5);
            let (far, turned, _) = stage.struck(Blow { velocity: Vec3::NEG_Z * 0.001, spin: Vec3::ZERO }, 30);
            assert!(
                far < 1e-4 && turned < 0.02,
                "{hand:?} turned {turn}, bent {bend} about {across}: {far} m, {turned}°"
            );
        }
    }
}

/// A shoulder sits where the pose has the collar bone, which has no part of its own.
#[test]
fn a_shrug_stays_a_shrug() {
    let shrugs = |seconds: f32| {
        let mut pose = people::standing(1.0);
        let up = 0.3 * sapphire_math::det::sin_cos(3.0 * seconds).0;
        people::turn(&mut pose, SegmentId::LeftClavicle, Vec3::Z, up);
        people::turn(&mut pose, SegmentId::RightClavicle, Vec3::Z, -up);
        pose
    };
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, shrugs)]);
    stage.frames(12);
    let (far, _, ticks) = stage.struck(blow(0, 0), 60);
    assert!(far < 0.026 && ticks <= 24, "{far} m, {ticks} ticks");
    assert!(!stage.response.is_awake());
}

/// Somebody who runs, falls or is carried takes a blow as somebody who stands.
#[test]
fn a_blow_does_as_much_to_whoever_moves() {
    let run = |speed: Vec3| {
        let clip = move |seconds: f32| {
            let mut pose = people::standing(1.0);
            pose[0].translation += speed * seconds;
            pose
        };
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.actors[0].led = Segments::NONE;
        stage.frames(20);
        stage.struck(blow(1, 0), 80)
    };
    let stands = run(Vec3::ZERO);
    for speed in [Vec3::X * 1.5, Vec3::Z * 8.0, Vec3::NEG_Y * 30.0] {
        let moves = run(speed);
        assert!((moves.0 - stands.0).abs() < 0.001, "{speed}: {} m, and {} standing", moves.0, stands.0);
        assert!(moves.2.abs_diff(stands.2) <= 1, "{speed}: {} ticks, and {}", moves.2, stands.2);
    }
}

/// A clip that's cut takes nobody's limbs along through the air: the bodies go, and what they had added fades.
#[test]
fn a_pose_that_jumps_lets_go_of_the_bodies() {
    let jumps = |seconds: f32| {
        let mut pose = people::standing(1.0);
        if seconds > 0.55 {
            people::turn(&mut pose, SegmentId::LeftUpperArm, Vec3::X, -2.0);
        }
        pose
    };
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, jumps)]);
    stage.frames(30);
    stage.actors[0].blow = Some(blow(1, 0));
    // The cut is three ticks after the blow.
    stage.frames(3);
    let begun = stage.ticks.len();
    stage.frames(20);
    assert!(!stage.response.is_awake(), "faded in 12 ticks and no later");
    assert!(stage.fastest(begun) < 0.012, "{} m in a tick", stage.fastest(begun));

    // And a blow in the very tick of the cut finds them where they are by then, standing.
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, jumps)]);
    stage.frames(5);
    stage.actors[0].blow = Some(blow(0, 0));
    stage.frames(28);
    assert!(stage.response.is_awake());
    let (far, _, ticks) = stage.struck(blow(1, 0), 60);
    assert!((0.025..0.045).contains(&far) && ticks <= 30, "{far} m, {ticks} ticks");
}

/// After a pause of more than four ticks the clock begins anew, and what the bodies knew of the last tick with it.
#[test]
fn a_cut_clock_lets_go_and_a_blow_still_lands() {
    let mut stage = Stage::alone(1.0);
    stage.frames(30);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(3);
    stage.clock = stage.clock.cut().expect("a number");
    let begun = stage.ticks.len();
    stage.frames(16);
    assert!(!stage.response.is_awake());
    assert!(stage.fastest(begun) < 0.02);
    stage.clock = stage.clock.cut().expect("a number");
    let (far, _, ticks) = stage.struck(blow(1, 0), 80);
    assert!((0.025..0.041).contains(&far) && ticks <= 30, "{far} m, {ticks} ticks");
}

/// Struck again while the last push fades, they go on from how they're drawn.
#[test]
fn a_blow_goes_on_from_what_is_left() {
    let mut stage = Stage::alone(0.0);
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    stage.frames(4);
    stage.clock = stage.clock.cut().expect("a number");
    stage.frames(2);
    let begun = stage.ticks.len();
    let off = stage.actors[0].off().0;
    // From behind, so what's left goes the way that the blow does.
    stage.actors[0].blow = Some(blow(0, 1));
    stage.frame(TICK);
    assert!(
        off > 0.035 && stage.fastest(begun) < 0.025,
        "{off} m were left, and {} went",
        stage.fastest(begun)
    );
    stage.frames(60);
    assert!(!stage.response.is_awake());
}

/// Where the space begins that everybody's in is nobody's concern.
#[test]
fn an_origin_that_moves_is_not_seen() {
    let run = |moves: bool| {
        let mut stage = Stage::alone(1.0);
        stage.frames(30);
        stage.actors[0].blow = Some(blow(1, 1));
        stage.frames(5);
        if moves {
            let by = Vec3::new(16.0, 0.0, -9.0);
            stage.origin += by;
            let clip = std::mem::replace(&mut stage.actors[0].clip, Box::new(|_| people::standing(1.0)));
            stage.actors[0].clip = Box::new(move |seconds| {
                let mut pose = clip(seconds);
                pose[0].translation -= by;
                pose
            });
            stage.actors[0].is[0].translation -= by;
        }
        stage.frames(40);
        stage
    };
    let (stays, moves) = (run(false), run(true));
    let body = &stays.actors[0].body;
    for (tick, (a, b)) in stays.ticks.iter().zip(&moves.ticks).enumerate() {
        let (way, turn) = apart(body, a, b);
        assert!(way < 1e-4 && turn < 0.05, "tick {tick}: {way} m, {turn}°");
    }
}

/// Everybody may be struck at once, and whoever meets nobody goes as they would alone. All bodies go together, so beside each is
/// whoever is home last.
#[test]
fn six_at_once_go_as_each_alone() {
    let clip = |slot: u8| {
        move |seconds: f32| {
            let mut pose = swinging(1.0, 1.0, seconds + f32::from(slot) * 0.13);
            // Out of each other's reach, and turned.
            let turn = quat_from_axis_angle(Vec3::Y, f32::from(slot));
            let at = Frame { translation: Vec3::X * 2.0 * f32::from(slot), rotation: turn };
            pose[0] = at.then(pose[0]);
            pose
        }
    };
    let run = |slots: &[u8]| {
        let mut stage = Stage::new(slots.iter().map(|&slot| Actor::new(slot, 1.0, clip(slot))).collect());
        stage.frames(10);
        for actor in &mut stage.actors {
            actor.blow = Some(blow(usize::from(actor.key.slot() as u8 % 3), 0));
        }
        let (mut drawn, mut awake) = (Vec::new(), 0);
        for _ in 0..70 {
            stage.frame(TICK);
            awake += usize::from(stage.response.is_awake());
            drawn.push(stage.actors.iter().map(|actor| actor.drawn).collect::<Vec<_>>());
        }
        assert!(!stage.response.is_awake());
        (drawn, awake)
    };
    let (all, _) = run(&[0, 1, 2, 3, 4, 5]);
    let last = (0..6).max_by_key(|&slot| run(&[slot]).1).expect("six");
    let body = people::person(1.0);
    for slot in 0..6 {
        let (alone, _) = if slot == last { run(&[slot]) } else { run(&[slot, last]) };
        for (tick, (all, alone)) in all.iter().zip(&alone).enumerate() {
            let (way, turn) = apart(&body, &all[usize::from(slot)], &alone[0]);
            assert!(way < 2e-4 && turn < 0.05, "{slot} in tick {tick}: {way} m, {turn}°");
        }
    }
}

/// Whoever is struck while others recoil jolts nobody who doesn't hold them, and whoever goes takes nothing of the others' along.
/// Somebody else is struck last in either run, so that all bodies go at the same time.
#[test]
fn others_come_and_go_unseen() {
    let run = |with_others: bool| {
        let clip = |slot: u8| {
            move |seconds| {
                let mut pose = swinging(1.0, 1.0, seconds);
                pose[0].translation.x += 2.0 * f32::from(slot);
                pose
            }
        };
        let actors = (0..4).map(|slot| Actor::new(slot, 1.0, clip(slot))).collect();
        let mut stage = Stage::new(actors);
        stage.frames(10);
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(3);
        stage.actors[1].blow = with_others.then(|| blow(2, 1));
        stage.frames(3);
        stage.actors[2].blow = with_others.then(|| blow(2, 2));
        stage.frames(2);
        stage.actors.remove(2);
        stage.actors[2].blow = Some(blow(2, 0));
        stage.frames(60);
        stage
    };
    let (alone, among) = (run(false), run(true));
    let body = &alone.actors[0].body;
    for (tick, (a, b)) in alone.ticks.iter().zip(&among.ticks).enumerate() {
        let (way, turn) = apart(body, a, b);
        assert!(way < 2e-4 && turn < 0.05, "tick {tick}: {way} m, {turn}°");
    }
    assert!(!among.response.is_awake());
}

/// Whoever has somebody else's place by now has nothing of theirs.
#[test]
fn somebody_new_in_a_place_is_pushed_by_nothing() {
    let mut stage = Stage::alone(1.0);
    stage.frames(10);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(4);
    stage.actors[0].key = sapphire_contact::MemberKey::new(0, 2).expect("a key");
    let first = &stage.actors[0];
    assert!(stage.response.pushed(first.key, 1.0, &first.is).is_none());
    stage.frame(TICK);
    assert!(!stage.response.is_awake());
}

/// Two runs come to the same bits, and so do two of whom one was used for another group before.
#[test]
fn two_runs_have_the_same_bits() {
    let run = |response: Option<sapphire_response::Response>| {
        let mut stage = Stage::alone(1.0);
        if let Some(mut response) = response {
            response.clear();
            assert!(!response.is_awake());
            stage.response = response;
        }
        stage.frames(30);
        stage.struck(blow(2, 2), 20);
        stage.struck(blow(0, 1), 10);
        stage
    };
    let first = run(None);
    let ticks = first.ticks.clone();
    let again = run(Some(first.response));
    assert!(ticks == again.ticks && ticks == run(None).ticks);
}

/// A number that's none in a pose ends the push, and the next blow lands.
#[test]
fn a_pose_that_is_none_ends_the_push() {
    let broken = |seconds: f32| {
        let mut pose = people::standing(1.0);
        if (0.55..0.56).contains(&seconds) {
            pose[3].translation = Vec3::NAN;
        }
        pose
    };
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, broken)]);
    stage.frames(30);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(30);
    assert!(!stage.response.is_awake());
    assert!(stage.ticks.iter().flatten().all(|frame| frame.translation.is_finite()));
    let (far, ..) = stage.struck(Blow { velocity: Vec3::NAN, ..Blow::default() }, 20);
    assert!(far == 0.0 && !stage.response.is_awake(), "{far} m");
    let (far, ..) = stage.struck(blow(1, 0), 80);
    assert!((0.025..0.041).contains(&far), "{far} m");
}

/// A blow is along the axes of the space that everybody's in, whichever way they face.
#[test]
fn a_blow_goes_its_way_whoever_faces_where() {
    let pushed = |yaw: f32| {
        let turn = quat_from_axis_angle(Vec3::Y, yaw);
        let clip = move |_: f32| {
            let mut pose = people::standing(1.0);
            pose[0] = Frame { translation: Vec3::ZERO, rotation: turn }.then(pose[0]);
            pose
        };
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.frames(3);
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(3);
        let [bare, drawn] = [stage.actors[0].is, stage.actors[0].drawn];
        let head = |pose: &Pose| Body::in_model(pose)[4].translation;
        head(&drawn) - head(&bare)
    };
    for yaw in [0.0, 1.0, 2.5] {
        let way = pushed(yaw);
        assert!(way.normalize().dot(Vec3::NEG_Z) > 0.97, "facing {yaw}: {way}");
    }
}
