//! What stands around whoever takes a blow: they don't go through it, nothing in it throws them, and they come home from it.

use sapphire_body::{Blow, Body, ProxyId, SegmentId};
use sapphire_math::{Quat, Vec3};
use sapphire_response::GroundPiece;

mod common;
use common::people::{self, hug, standing};
use common::*;

/// Moves nobody that anybody would see, but gives everybody bodies.
const NOTHING: Blow = Blow { velocity: Vec3::new(1e-5, 0.0, 0.0), spin: Vec3::ZERO };

/// How far behind somebody's skin it is where they don't touch it.
const GAP: f32 = 0.002;

/// A wall behind people, a metre thick, whose face is at `z`.
fn behind(z: f32) -> GroundPiece {
    let half_extents = Vec3::new(3.0, 1.5, 0.5);
    GroundPiece::Box { center: Vec3::new(0.0, 1.5, z - 0.5), rotation: Quat::IDENTITY, half_extents }
}

/// The hindmost of somebody's skin in a pose, but for their feet, which stand.
fn back(actor: &Actor, pose: &Pose) -> f32 {
    let model = Body::in_model(pose);
    let but_feet = ProxyId::ALL
        .iter()
        .map(|&id| actor.body.proxy(id))
        .filter(|proxy| !matches!(proxy.segment, SegmentId::LeftFoot | SegmentId::RightFoot));
    let ends = but_feet.flat_map(|proxy| {
        let ends = [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)];
        ends.map(|(end, radius)| model[proxy.segment.index()].point(end.into()).z - radius)
    });
    ends.fold(f32::INFINITY, f32::min)
}

fn still() -> Stage {
    Stage::new(vec![Actor::new(0, 1.0, |_| standing(1.0))])
}

/// The most that the first one is drawn behind `z` from a blow on, for as long as anything of it is left.
fn farthest(stage: &mut Stage, blow: Blow, z: f32) -> f32 {
    stage.actors[0].blow = Some(blow);
    let mut most = f32::MIN;
    for _ in 0..120 {
        stage.frame(TICK);
        most = most.max(z - back(&stage.actors[0], &stage.actors[0].drawn));
    }
    assert!(!stage.response.is_awake(), "they never come home");
    assert!(stage.actors[0].drawn == stage.actors[0].is, "and then they stand as they would");
    most
}

/// However hard somebody is struck toward a wall close behind them, they stay in front of it. It gives no more than the
/// solver leaves two bodies in each other, and with no wall the same blows take them 1 to 3 cm past it.
#[test]
fn nobody_is_struck_into_a_wall() {
    let skin = back(&still().actors[0], &standing(1.0));
    for weight in 0..3 {
        let [bare, held] = [false, true].map(|is_there| {
            let mut stage = still();
            stage.ground.extend(is_there.then(|| behind(skin - GAP)));
            farthest(&mut stage, blow(weight, 0), skin - GAP)
        });
        eprintln!("weight {weight}: {:.1} mm past it, and {:.1} with a wall", bare * 1e3, held * 1e3);
        assert!(bare > 0.01, "{bare}");
        assert!(held < 0.006, "{held}");
    }
}

/// What a tick says of how deep it left somebody in a wall is what their skin shows, with what their pose has there. Once their
/// bodies have gone there's nothing to say.
#[test]
fn a_tick_says_how_deep_somebody_is_in_a_wall() {
    let skin = back(&still().actors[0], &standing(1.0));
    for face in [skin - GAP, skin + 0.02] {
        let mut stage = still();
        stage.ground.push(behind(face));
        stage.actors[0].blow = Some(blow(2, 0));
        stage.frames(90);
        let (mut most, mut wrong, mut told) = (0.0_f32, 0.0_f32, 0);
        assert!(stage.went.iter().all(|went| went.lost.is_none()));
        for (&said, pose) in stage.in_ground.iter().zip(&stage.ticks) {
            if said > 0.0 {
                let deep = (face - back(&stage.actors[0], pose)).max(0.0);
                (most, wrong) = (most.max(said), wrong.max((said - deep).abs()));
                told += 1;
            }
        }
        eprintln!("{:.1} mm in it at most, {:.2} off, {told} ticks", most * 1e3, wrong * 1e3);
        // The wall holds them off its face, so in front of it they're hardly in it.
        assert!(
            most > (face - skin - 1e-4).max(5e-5) && wrong < 1e-4 && told > 3,
            "{most} m, and {wrong} off"
        );
        assert!(stage.in_ground.last() == Some(&0.0));
    }
}

/// A wall that somebody is too deep in holds nobody, and they're no less deep in it.
#[test]
fn a_tick_says_how_deep_somebody_is_in_a_wall_that_is_left_out() {
    let mut stage = still();
    let face = back(&stage.actors[0], &standing(1.0)) + 0.3;
    stage.ground.push(behind(face));
    stage.actors[0].blow = Some(blow(0, 0));
    stage.frame(TICK);
    let (said, deep) = (stage.in_ground[0], face - back(&stage.actors[0], &stage.ticks[0]));
    assert!(said > 0.29 && (said - deep).abs() < 0.001, "{said} m, and {deep}");
}

/// Whoever leans on a wall, or has their clip deep in it, is thrown out of it by no blow that they don't feel, and nobody sees
/// them go deeper than they were from one that they do, as long as their flesh could give as much.
#[test]
fn what_the_pose_has_in_a_wall_throws_nobody() {
    let skin = back(&still().actors[0], &standing(1.0));
    for deep in [0.005, 0.02, 0.04, 0.3] {
        let mut stage = still();
        stage.ground.push(behind(skin + deep));
        stage.actors[0].blow = Some(NOTHING);
        for _ in 0..30 {
            stage.frame(TICK);
            let (way, turn) = stage.actors[0].off();
            assert!(way < 0.001 && turn < 0.3, "{deep} m in it: {way} m and {turn}° off");
        }
        let mut stage = still();
        stage.ground.push(behind(skin + deep));
        let most = farthest(&mut stage, blow(2, 0), skin + deep);
        eprintln!("{:.0} mm in it, {:.1} at most", deep * 1e3, most * 1e3);
        assert!(deep > 0.03 || most < deep + 0.006, "{most} m in it, from {deep}");
    }
}

/// Somebody has a hand on a wall behind them, which the pose keeps there, and as far in it as their clip has it. That's no reason
/// for the rest of them not to be held up by it.
#[test]
fn a_hand_that_is_kept_in_a_wall_leaves_it_there_for_the_back() {
    let clip = |_: f32| {
        let mut pose = standing(1.0);
        people::turn(&mut pose, SegmentId::RightUpperArm, Vec3::X, 0.2);
        people::turn(&mut pose, SegmentId::RightHand, Vec3::X, 1.2);
        pose
    };
    // All but that arm.
    let trunk = |actor: &Actor, pose: &Pose| {
        let model = Body::in_model(pose);
        [ProxyId::Pelvis, ProxyId::LowerChest, ProxyId::UpperChest].into_iter().fold(
            f32::INFINITY,
            |far, id| {
                let proxy = actor.body.proxy(id);
                let at = |end: [f32; 3]| model[proxy.segment.index()].point(end.into()).z;
                far.min(at(proxy.a) - proxy.radius_a).min(at(proxy.b) - proxy.radius_b)
            },
        )
    };
    let [bare, held] = [false, true].map(|is_there| {
        let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
        stage.actors[0].led = feet().with(SegmentId::RightHand);
        let face = trunk(&stage.actors[0], &clip(0.0)) - GAP;
        stage.ground.extend(is_there.then(|| behind(face)));
        stage.actors[0].blow = Some(blow(2, 0));
        let most = (0..60).fold(f32::MIN, |most, _| {
            stage.frame(TICK);
            most.max(face - trunk(&stage.actors[0], &stage.actors[0].drawn))
        });
        let said = stage.in_ground.iter().copied().fold(0.0, f32::max);
        assert!(said < 0.006, "the hand, which stays there, is no news: {said} m");
        most
    });
    eprintln!("{:.1} mm past it, and {:.1} with a wall", bare * 1e3, held * 1e3);
    assert!(bare > 0.02 && held < 0.006, "{held} m in it, and {bare} without a wall");
}

/// A group's origin moves, and the wall stays where it is in the world.
#[test]
fn a_wall_stays_when_the_origin_moves() {
    let skin = back(&still().actors[0], &standing(1.0));
    let run = |by: Vec3| {
        let mut stage = still();
        stage.ground.push(behind(skin - GAP));
        stage.actors[0].blow = Some(blow(2, 0));
        let mut most = f32::MIN;
        for tick in 0..60 {
            if tick == 6 {
                stage.origin = by;
                let mut moved = standing(1.0);
                moved[0].translation -= by;
                stage.actors[0].is = moved;
                stage.actors[0].clip = Box::new(move |_| moved);
                let GroundPiece::Box { center, .. } = &mut stage.ground[0] else { unreachable!("a box") };
                *center -= by;
            }
            stage.frame(TICK);
            let actor = &stage.actors[0];
            let at = if tick < 6 { 0.0 } else { by.z };
            most = most.max(skin - GAP - at - back(actor, &actor.drawn));
        }
        most
    };
    let [stays, moves] = [Vec3::ZERO, Vec3::new(3.0, 0.0, 16.0)].map(run);
    assert!(moves < 0.006 && (moves - stays).abs() < 0.001, "{moves} m in it, and {stays} without a move");
}

/// Bodies that are another group's now have the wall that the one before was too deep in: it's the same blow to the bit as with
/// new ones.
#[test]
fn a_wall_is_back_for_the_next_group() {
    let face = back(&still().actors[0], &standing(1.0)) - GAP;
    let in_it = |_| {
        let mut pose = standing(1.0);
        pose[0].translation.z -= 0.15;
        pose
    };
    let run = |is_used: bool| {
        let mut stage = still();
        stage.ground.push(behind(face));
        if is_used {
            stage.actors = vec![Actor::new(0, 1.0, in_it)];
            stage.struck(blow(2, 0), 3);
            assert!(stage.response.is_awake(), "they're home, so nothing is shown");
            stage.response.clear();
            stage.ticks.clear();
            stage.actors = still().actors;
        }
        stage.struck(blow(2, 0), 90);
        stage.ticks
    };
    assert!(run(false) == run(true));
}

/// What nobody gets to changes nothing, to the bit, and neither does the order of what's out of reach.
#[test]
fn a_wall_out_of_reach_does_nothing() {
    let run = |ground: &[GroundPiece]| {
        let mut stage = Stage::alone(1.0);
        stage.ground.extend_from_slice(ground);
        stage.struck(blow(2, 1), 40);
        stage.ticks
    };
    let bare = run(&[]);
    assert!(run(&[behind(-3.0), behind(-4.0)]) == bare);
}

/// Two who embrace go against a wall together, with a hand of the one between it and the other's back.
#[test]
fn two_who_embrace_are_held_by_one_wall() {
    let mut bench = people::Bench::new();
    bench.solve(&hug(), 200);
    let poses = bench.poses(&hug());
    let hindmost = |stage: &Stage| {
        stage.actors.iter().map(|actor| back(actor, &actor.drawn)).fold(f32::INFINITY, f32::min)
    };
    let most = [false, true].map(|is_there| {
        let mut stage = Stage::posed(poses.clone(), &hug());
        let face = hindmost(&stage) - GAP;
        stage.ground.extend(is_there.then(|| behind(face)));
        stage.actors[0].blow = Some(blow(2, 0));
        let mut most = f32::MIN;
        for _ in 0..120 {
            stage.frame(TICK);
            most = most.max(face - hindmost(&stage));
        }
        assert!(!stage.response.is_awake(), "they never come home");
        most
    });
    eprintln!("{:.1} mm past it, and {:.1} with a wall", most[0] * 1e3, most[1] * 1e3);
    assert!(most[0] > 0.02 && most[1] < 0.006, "{most:?}");
}
