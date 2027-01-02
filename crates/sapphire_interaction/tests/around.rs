//! What stands around a group: everybody keeps out of it, it may come and go while they stand still, and nothing that's told
//! can leave them without a pose. Shipped bodies meet walls in `sapphire_stage`'s own tests, which finds those.

use std::f32::consts::PI;

use sapphire_body::{Blow, Frame, Offset};
use sapphire_interaction::{
    Caps, Group, GroupCounts, GroupEvent, GroupSize, Groups, Hold, HoldContact, HoldEvent, HoldKey, HoldNews,
    Kept, NoHold, Obstacle, Solid, What, Who, Work,
};
use sapphire_math::{Quat, Vec3};

mod common;
use common::*;

/// A wall a metre thick behind the first, whose face is at `z`.
fn wall(z: f32) -> Obstacle {
    let at = Frame { translation: Vec3::new(0.0, 1.0, z - 0.5), rotation: Quat::IDENTITY };
    Obstacle { shape: Solid::Box { half: Vec3::new(3.0, 1.0, 0.5) }, at, key: 4 }
}

/// How deep the first's trunk is in that wall.
fn deep(stage: &Stage, z: f32) -> f32 {
    let back = ["scapula_l", "scapula_r", "sacrum", "mid_back"].map(|place| stage.at(0, place).point.z);
    z - back.into_iter().fold(f32::INFINITY, f32::min)
}

/// Two who shake hands and have come to rest, `far` from where the world begins. Their clips give nothing new any more.
fn resting(far: Vec3) -> Stage {
    let mut stage = Stage::new(&[(0.0, 0.0, 0.0), (0.0, 0.75, PI)]);
    stage.actors.iter_mut().for_each(|actor| actor.root.translation += far);
    let hold = stage.hold(&[handshake()]);
    stage.until_held(hold);
    stage.actors.iter_mut().for_each(|actor| actor.is_still = true);
    stage.until("at rest", |stage| stage.is_at_rest());
    stage
}

trait Around {
    fn is_at_rest(&self) -> bool;
    fn tell(&mut self, around: &[Obstacle]);
}

impl Around for Stage {
    fn is_at_rest(&self) -> bool {
        self.rests >= 3
    }

    fn tell(&mut self, around: &[Obstacle]) {
        self.groups.groups()[0].stand_among(around);
    }
}

/// What comes up to people who stand still moves them, at the pace of any answer, and nothing else does: told the same again,
/// they rest on.
#[test]
fn a_wall_that_comes_up_wakes_a_group_at_rest() {
    let mut stage = resting(Vec3::ZERO);
    let face = -0.04;
    let was = deep(&stage, face);
    assert!(was > 0.02, "only {was} m in it, so nothing is shown");
    let before = stage.actors[0].drawn;
    stage.tell(&[wall(face)]);
    stage.frame(TICK);
    assert_eq!(stage.rests, 0, "they were posed anew");
    let way = before[0].translation.distance(stage.actors[0].drawn[0].translation);
    assert!(way > 0.001 && way < Offset::MOST_WAY * 1.05, "{way} m at once");
    stage.until("at rest", |stage| stage.is_at_rest());
    let is = deep(&stage, face);
    assert!(is < 0.010, "{is} m in it, from {was}");
    assert!(stage.hands() < 0.005, "{} m apart", stage.hands());

    let rest = stage.rests;
    stage.tell(&[wall(face)]);
    stage.frame(TICK);
    assert_eq!(stage.rests, rest + 1, "nothing was new");

    // It goes again, and they stand as before.
    stage.tell(&[]);
    stage.frame(TICK);
    assert_eq!(stage.rests, 0);
    stage.until("at rest", |stage| stage.is_at_rest());
    let off = before[0].translation.distance(stage.actors[0].drawn[0].translation);
    assert!(off < 0.002, "{off} m off");
}

/// Where nobody's clock goes on, as in a hitstop of both, what rolls up to them still moves them.
#[test]
fn a_wall_that_comes_up_moves_those_whose_time_stands_still() {
    let mut stage = resting(Vec3::ZERO);
    stage.actors.iter_mut().for_each(|actor| actor.plays = false);
    let before = stage.actors[0].drawn;
    for step in 1..=8 {
        stage.tell(&[wall(-0.20 + 0.02 * step as f32)]);
        stage.frame(TICK);
    }
    let way = before[0].translation.distance(stage.actors[0].drawn[0].translation);
    assert!(way > 0.02 && deep(&stage, -0.04) < 0.015, "{way} m, and {} in it", deep(&stage, -0.04));
}

/// It's told in the world's space, and so it holds wherever the group has its own origin: to less than a tenth of a millimetre
/// of what it is by the world's.
#[test]
fn a_wall_is_where_it_is_in_the_world() {
    let pose = |far: Vec3| {
        let mut stage = resting(far);
        let mut wall = wall(-0.04);
        wall.at.translation += far;
        stage.tell(&[wall]);
        stage.frame(TICK);
        stage.until("at rest", |stage| stage.is_at_rest());
        stage.actors[0].drawn
    };
    let here = pose(Vec3::ZERO);
    let there = pose(Vec3::new(768.0, 0.0, -512.0));
    let off = here[0].translation.distance(there[0].translation);
    assert!(off < 1e-4, "{off} m");
}

/// What no solve could read isn't handed on, and neither is what there's no room for: the rest still holds.
#[test]
fn what_cant_be_read_leaves_nobody_without_a_pose() {
    let mut stage = resting(Vec3::ZERO);
    let good = wall(-0.04);
    let with = |change: fn(&mut Obstacle)| {
        let mut bad = Obstacle { key: 9, ..good };
        change(&mut bad);
        bad
    };
    let bad = [
        with(|told| told.at.translation.x = f32::NAN),
        with(|told| told.at.translation.x = 300.0),
        with(|told| told.at.rotation = Quat::from_xyzw(0.0, 0.0, 0.0, 2.0)),
        with(|told| told.shape = Solid::Box { half: Vec3::new(1.0, 1.0, 400.0) }),
        with(|told| told.shape = Solid::Box { half: Vec3::new(1.0, -1.0, 1.0) }),
        with(|told| told.shape = Solid::Capsule { half: f32::NAN, radius: 1.0 }),
    ];
    for bad in bad {
        stage.tell(&[]);
        stage.frame(TICK);
        stage.until("at rest", |stage| stage.is_at_rest());
        assert!(deep(&stage, -0.04) > 0.02);
        stage.tell(&[bad, good]);
        stage.frame(TICK);
        stage.until("at rest", |stage| stage.is_at_rest());
        assert!(deep(&stage, -0.04) < 0.010, "{bad:?}");
        let rest = stage.rests;
        stage.tell(&[bad, good]);
        stage.frame(TICK);
        assert_eq!(stage.rests, rest + 1, "told the same again: {bad:?}");
    }
    let post = |key: u64| {
        let at = Frame { translation: Vec3::new(1.0 + key as f32, 1.0, 0.0), rotation: Quat::IDENTITY };
        Obstacle { shape: Solid::Capsule { half: 1.0, radius: 0.1 }, at, key: 10 + key }
    };
    let many: Vec<_> = [good].into_iter().chain((0..40).map(post)).collect();
    stage.tell(&many);
    assert_eq!(stage.groups.groups()[0].around(), &many[..GroupSize::MOST_AROUND]);
    stage.frame(TICK);
    stage.until("at rest", |stage| stage.is_at_rest());
    assert!(deep(&stage, -0.04) < 0.010);
}

/// A fight begun over is the same fight: the next group at the same wall takes the same blow to the bit, whatever the one
/// before was in the middle of. That one was too deep in the wall for its bodies to have it, and the next ones went 3 cm into it.
#[test]
fn a_wall_is_there_again_after_a_restart() {
    for face in [-0.10, -0.04, 0.0, 0.04] {
        let blow = Blow { velocity: Vec3::NEG_Z * 5.0, spin: Vec3::ZERO };
        let handshake_at_it = |stage: &mut Stage, first: usize, frames: usize| {
            let hold = stage.hold(&[handshake()]);
            stage.until_held(hold);
            (0..first + frames).fold((f32::MIN, Vec::new()), |(most, mut drawn), frame| {
                stage.tell(&[wall(face)]);
                if frame == first {
                    assert!(stage.groups.strike(who(0), blow));
                }
                stage.frame(TICK);
                drawn.push([0, 1].map(|who| stage.actors[who].drawn));
                (most.max(if frame < first { f32::MIN } else { deep(stage, face) }), drawn)
            })
        };
        let places = [(0.0, 0.0, 0.0), (0.0, 0.75, PI)];
        let (new, new_drawn) = handshake_at_it(&mut Stage::new(&places), 60, 90);
        let mut stage = Stage::new(&places);
        // The wall comes up in the frame of the blow, and the fight is over two frames later.
        handshake_at_it(&mut stage, 0, 2);
        stage.groups.restart(8);
        stage.news.clear();
        let (again, again_drawn) = handshake_at_it(&mut stage, 60, 90);
        assert!(
            again_drawn == new_drawn,
            "face at {face}: {new} m in it at first, and {again} m after a restart"
        );
    }
}
