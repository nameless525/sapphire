//! The limits of a ragdoll that's held to its character's body open as far as it's told to stand, close again once it
//! isn't, and cost nothing in between.

use sapphire_anim::ragdoll::RagdollReactions;
use sapphire_anim::{CharacterPose, Skeleton, Transform};
use sapphire_body::{Body, JointLimit, SegmentId};
use sapphire_math::det::{quat_angle_between, quat_from_axis_angle, quat_mul, sin};
use sapphire_math::{Mat4, Quat, Vec3};
use sapphire_ragdoll::{
    Ragdoll, RagdollGround, RagdollMakeError, RagdollProfile, RagdollQuality, RagdollShape,
};

mod held;
#[path = "../../sapphire_anim/tests/humanoid/mod.rs"]
#[expect(dead_code, reason = "the ragdoll stands the test humanoid but doesn't solve its IK")]
mod humanoid;

/// The joints that the tests turn: the test humanoid's own.
const SPINE: usize = 1;
/// Between its spine's body and its chest's.
const HELPER: usize = 2;
const NECK: usize = 4;
const SHIN: usize = 7;
const ARM: usize = 14;
const FOREARM: usize = 15;

/// The test humanoid's pose, its ragdoll, not started, and its body.
fn humanoid() -> (CharacterPose, Ragdoll, Body) {
    let (skeleton, bones) = humanoid::humanoid(0);
    let bytes = skeleton.to_cooked().expect("cooked");
    let cooked = Skeleton::read(&bytes).expect("a valid skeleton");
    let pose = CharacterPose::new(cooked, &[], &[], Vec::new());
    let profile = RagdollProfile::humanoid(cooked, &bones).expect("a humanoid's ragdoll");
    let body = held::body(&pose, pose.rest());
    let ragdoll = Ragdoll::new(&profile, &pose).expect("a valid profile");
    (pose, ragdoll, body)
}

/// Nothing near to stand on.
fn no_ground() -> RagdollGround {
    let mut ground = RagdollGround::new();
    ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: -50.0 });
    ground
}

fn turned(local: &Transform, axis: Vec3, radians: f32) -> Transform {
    Transform { rotation: quat_mul(local.rotation, quat_from_axis_angle(axis, radians)), ..*local }
}

fn powered(ragdoll: &mut Ragdoll, pose: &[Transform]) {
    let still = Mat4::IDENTITY;
    ragdoll.start_powered((pose, pose, 1.0 / 60.0), &still, &still, RagdollReactions::shipped().drives());
}

/// Drives it to `target` for a frame: the joints made anew.
fn frame(ragdoll: &mut Ragdoll, target: &[Transform], ground: &RagdollGround) -> u32 {
    ragdoll.drive_toward(target, &Mat4::IDENTITY);
    let work = ragdoll.update(1.0 / 60.0, ground, RagdollQuality::DESKTOP_HIGH);
    assert!(work.stepped);
    work.joints_moved
}

/// Within its limits a target moves none of them. Past one, that joint alone opens, and once: a target that stays there
/// leaves it be. Back within, it closes once, on the frame after the one that began past it.
#[test]
fn only_a_limit_that_has_to_open_is_moved_and_it_closes_once() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    let mut target = rest.clone();
    powered(&mut ragdoll, &rest);
    for tick in 0..60 {
        let sway = sin(tick as f32 * 0.1);
        target[SPINE] = turned(&rest[SPINE], Vec3::X, 0.3 * sway);
        target[ARM] = turned(&rest[ARM], Vec3::Z, 0.4 * sway);
        target[FOREARM] = turned(&rest[FOREARM], Vec3::X, 0.6 * (sway + 1.0));
        assert_eq!(frame(&mut ragdoll, &target, &ground), 0, "at {tick}, with nothing to open");
    }
    // Its arm goes 1 rad about Z, and its limit is half of that.
    target.copy_from_slice(&rest);
    let moved = [1.0, 1.0, 1.0, 0.0, 0.0, 0.0].map(|lift| {
        target[ARM] = turned(&rest[ARM], Vec3::Z, lift);
        frame(&mut ragdoll, &target, &ground)
    });
    assert_eq!(moved, [1, 0, 0, 0, 1, 0]);
}

/// How far the body on `joint` is from its target's turn, as the pose it writes has it, in degrees.
fn off(ragdoll: &mut Ragdoll, target: &[Transform], joint: usize) -> f32 {
    let mut held = target.to_vec();
    ragdoll.write_pose(&mut held);
    quat_angle_between(held[joint].rotation, target[joint].rotation).to_degrees()
}

/// Driven as far past a limit as a clip goes, a limb gets there and is still: nothing pulls against its drive.
#[test]
fn a_target_past_a_limit_is_reached_and_held_still() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    for (joint, axis, most) in
        [(ARM, Vec3::Z, 1.3), (ARM, Vec3::Y, 0.9), (NECK, Vec3::X, -1.0), (FOREARM, Vec3::Z, 0.4)]
    {
        let mut target = rest.clone();
        powered(&mut ragdoll, &rest);
        for tick in 1..=120 {
            target[joint] = turned(&rest[joint], axis, most * (tick as f32 / 30.0).min(1.0));
            frame(&mut ragdoll, &target, &ground);
            if tick > 90 {
                // A neck has no body, so what it turns is the head's.
                let read = if joint == NECK { joint + 1 } else { joint };
                let off = off(&mut ragdoll, &target, read);
                let spin = ragdoll.off_target().1.to_degrees();
                assert!(off < 1.0 && spin < 1.0, "{joint} about {axis}, at {tick}: {off} and {spin}° off");
            }
        }
    }
}

/// Let loose where a target had taken it past its limits, or thrown there, a limb isn't thrown back within them.
#[test]
fn let_loose_past_a_limit_it_is_not_pulled_back() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    let mut target = rest.clone();
    target[ARM] = turned(&rest[ARM], Vec3::Z, 1.3);
    let loose: [fn(&mut Ragdoll); 3] = [
        |ragdoll| ragdoll.let_loose(),
        |ragdoll| ragdoll.throw(Vec3::ZERO, Vec3::ZERO),
        // A target it's given as it falls is nobody's, and moves nothing.
        |ragdoll| {
            ragdoll.let_loose();
            ragdoll.drive_toward(&[Transform::IDENTITY; 21], &Mat4::IDENTITY);
        },
    ];
    for (way, loose) in loose.into_iter().enumerate() {
        powered(&mut ragdoll, &target);
        for _ in 0..30 {
            frame(&mut ragdoll, &target, &ground);
        }
        loose(&mut ragdoll);
        for frame in 0..10 {
            // It falls with nothing near, so whatever turns its arm is its own.
            ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
            let off = off(&mut ragdoll, &target, ARM);
            assert!(off < 1.0, "way {way}, at {frame}: its arm turned {off}°");
        }
    }
}

/// Let loose where nothing had opened its limits for it, its target back within them and itself not yet, a limb isn't
/// thrown back either.
#[test]
fn let_loose_off_its_target_it_stays_where_it_is() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    let mut target = rest.clone();
    target[ARM] = turned(&rest[ARM], Vec3::Z, 1.3);
    powered(&mut ragdoll, &target);
    for _ in 0..30 {
        frame(&mut ragdoll, &target, &ground);
    }
    // Too short a frame for its arm to follow, and then its limits close on the target.
    ragdoll.drive_toward(&rest, &Mat4::IDENTITY);
    ragdoll.update(1e-4, &ground, RagdollQuality::DESKTOP_HIGH);
    ragdoll.drive_toward(&rest, &Mat4::IDENTITY);
    ragdoll.let_loose();
    for frame in 0..10 {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
        let off = off(&mut ragdoll, &target, ARM);
        assert!(off < 2.0, "at {frame}: its arm turned {off}°");
    }
}

/// A segment that no body of a ragdoll has, a neck here, carries the joint past it: a head on a bowed neck may turn as far
/// from the neck as it may from an upright one, and it hangs from where the neck puts it.
#[test]
fn a_segment_with_no_body_carries_the_next_ones_limits() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    let mut target = rest.clone();
    target[NECK] = turned(&rest[NECK], Vec3::X, 0.45);
    target[NECK + 1] = turned(&rest[NECK + 1], Vec3::X, 0.9);
    powered(&mut ragdoll, &rest);
    // Well over the 1 rad either may bend alone, so its joint moves as the neck does, once, and nothing opens.
    let moved = [0; 3].map(|_| frame(&mut ragdoll, &target, &ground));
    assert_eq!(moved, [1, 0, 0]);
    for _ in 0..60 {
        frame(&mut ragdoll, &target, &ground);
    }
    // How the bodies lie, since a pose has a place for the root alone.
    let apart = ragdoll.off_target().0;
    assert!(apart < 2e-3, "its head is {apart} m off its neck");
}

/// A joint between two bodies' own that's no segment's, a helper in a spine here, puts the chest where its clip has it.
/// Let go there it isn't thrown to where the rest has it, and driven there it gets there.
#[test]
fn a_helper_between_two_bodies_moves_the_socket() {
    let (pose, ragdoll, body) = humanoid();
    let mut ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    let (rest, ground) = (pose.rest().to_vec(), no_ground());
    let mut target = rest.clone();
    target[HELPER] = turned(&rest[HELPER], Vec3::X, 0.4);
    ragdoll.start(&target, &target, 0.0, &Mat4::IDENTITY);
    for _ in 0..2 {
        ragdoll.update(1.0 / 60.0, &ground, RagdollQuality::DESKTOP_HIGH);
    }
    for joint in [SPINE, HELPER + 1] {
        let off = off(&mut ragdoll, &target, joint);
        assert!(off < 0.1, "joint {joint} was thrown by {off}°");
    }
    powered(&mut ragdoll, &rest);
    for _ in 0..60 {
        frame(&mut ragdoll, &target, &ground);
    }
    let apart = ragdoll.off_target().0;
    assert!(apart < 2e-3, "its chest is {apart} m off its spine");
}

/// A body is taken only on the skeleton it rests on, however many joints another has.
#[test]
fn a_body_on_another_skeleton_is_refused() {
    let (pose, _, _) = humanoid();
    let on = |rest: &[Transform]| {
        let (_, ragdoll, _) = humanoid();
        ragdoll.held_to(held::body(&pose, rest).into())
    };
    let rest = pose.rest().to_vec();
    assert!(on(&rest).is_ok());
    let refused = |rest: &[Transform]| matches!(on(rest), Err(RagdollMakeError::OtherSkeleton));
    assert!(refused(&rest[..rest.len() - 1]), "a joint fewer");
    let mut taller = rest.clone();
    taller[SHIN].translation.y -= 0.02;
    assert!(refused(&taller), "the same joints, one of them 2 cm lower");
    let mut askew = rest;
    askew[ARM].rotation = Quat::from_rotation_z(0.05);
    assert!(refused(&askew), "the same joints, one of them turned");
}

/// It says whose limits it's held to.
#[test]
fn it_knows_the_body_that_holds_it() {
    let (_, ragdoll, body) = humanoid();
    assert!(ragdoll.body().is_none());
    let limit = body.segment(SegmentId::LeftUpperArm).limit;
    assert!(matches!(limit, JointLimit::SwingTwist { .. }));
    let ragdoll = ragdoll.held_to(body.into()).expect("its own body");
    assert_eq!(ragdoll.body().map(|body| body.segment(SegmentId::LeftUpperArm).limit), Some(limit));
}
