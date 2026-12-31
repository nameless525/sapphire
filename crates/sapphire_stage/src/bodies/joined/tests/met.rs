//! Groups beside what was made without knowing of them: reactions that a ragdoll holds, and props to stand on.

use sapphire_contact::Contact;
use sapphire_ground::{PropNumber, Weight};
use sapphire_physics::{Pose, Shape};
use sapphire_ragdoll::RagdollReactions;

use super::*;
use crate::ragdolls::PoweredReaction;

/// Pelvis and chest: a blow moves everything of a torso but its root.
fn reels() -> RagdollDriver {
    let bytes = skeleton();
    let pose = CharacterPose::new(Skeleton::read(&bytes).expect("a valid skeleton"), &[], &[], Vec::new());
    let part = |id: SegmentId| RagdollBody {
        joint: id.index() as u16,
        shape: BodyShape::Box { half_extents: Vec3::splat(0.1) },
        offset: Vec3::ZERO,
        turn: Quat::IDENTITY,
    };
    let (pelvis, chest) = (SegmentId::Pelvis.index(), SegmentId::Chest.index());
    let up = pose.model()[chest].translation - pose.model()[pelvis].translation;
    let spine =
        RagdollJoint { parent: 0, child: 1, anchor_in_parent: up.into(), anchor_in_child: Vec3::ZERO };
    let profile =
        RagdollProfile { bodies: vec![part(SegmentId::Pelvis), part(SegmentId::Chest)], joints: vec![spine] };
    RagdollDriver::new(&profile, Body::clone(&body()).into(), &pose).expect("a valid ragdoll")
}

/// A heavy blow takes somebody out of a hold, the ragdoll gives them back to their clip, and they take the same hand
/// again. The hand that let go of them doesn't jump, and theirs doesn't as they come back.
#[test]
fn whoever_was_struck_takes_the_hand_again() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.frames(3, 1.0);
    let group = stage.shake(0, 1);
    stage.frames(60, 1.0);
    assert!(stage.hands(0, 1) < 0.005, "{} m apart", stage.hands(0, 1));

    let reactions = *RagdollReactions::shipped();
    let mut ragdoll = reels();
    ragdoll.ask_powered(PoweredReaction {
        serial: STRUCK,
        lands: None,
        strike: RagdollThrow { velocity: Vec3::Z * -reactions.strike[2], spin: Vec3::ZERO },
        reactions,
    });
    assert!(ragdoll.take_slot(&mut stage.slots));
    (stage.people[0].fall, stage.people[0].struck) = (Some(ragdoll), Some(stage.people[0].ticks + 1.0));
    let mut most = stage.farthest(&[1], 1);
    assert_eq!(stage.left(), Some(Some(Torn::Fell)));
    assert!(!stage.is_in(0) && stage.is_in(1));

    let mut alone = Stage::pairs(SWAYS, 1);
    alone.frames(64, 1.0);
    let chest = |stage: &Stage| stage.joint(0, SegmentId::Chest.index());
    let (mut held, mut reeled) = (0, 0.0_f32);
    while stage.people[0].fall.as_ref().is_some_and(RagdollDriver::is_active) {
        most = most.max(stage.farthest(&[1], 1));
        alone.frame(1.0);
        reeled =
            reeled.max(chest(&stage).transform_vector3(Vec3::Y).distance(chest(&alone).y_axis.truncate()));
        held += 1;
        assert!(held < 40, "it never gave them back");
    }
    let least = reactions.timing(false).least;
    assert!(held > least && reeled > 0.05, "for {held} ticks, by {reeled}");

    let entity = stage.people[0].entity;
    let came = stage.scene.join(group, entity, &stage.body).expect("room for one");
    let other = stage.scene.who(stage.people[1].entity).expect("in the group");
    let groups = stage.scene.groups_mut().expect("no frame has them");
    let (_, other) = groups.seat(other).expect("in the group");
    // The blow ended the last use of the contact's number.
    let mut again = handshake([came, other]);
    let mut spec = *again.contact.spec();
    spec.generation = groups.next_generation(group, spec.id).expect("a number");
    again.contact = Contact::new(spec).expect("the same two hands");
    groups.want(group, Source::Authored, &[again]).expect("a list that can be had");
    most = most.max(stage.farthest(&[0, 1], 60));
    assert!(most < JUMP, "{most} m in a tick");
    assert!(stage.is_in(0) && stage.hands(0, 1) < 0.005, "{} m apart", stage.hands(0, 1));
}

/// A crate that comes under a member's feet lifts them in the very frame that has it there, as it lifts somebody in no
/// group, and the hands hold: props are placed, then everyone's posed on them, then the group is solved.
#[test]
fn a_member_steps_on_a_crate_and_holds_on() {
    let [mut bare, mut stage] = [(); 2].map(|()| {
        let mut stage = Stage::pairs(SWAYS, 2);
        stage.scene.stand_on(&RagdollBed::Floor.world());
        for person in &stage.people {
            let world = stage.scene.world_mut();
            let mut driver = world.get_mut::<GraphDriver>(person.entity).expect("spawned");
            let on_legs = with_legs(driver.clone());
            *driver = on_legs;
        }
        stage.frames(3, 1.0);
        stage.shake(0, 1);
        stage.frames(60, 1.0);
        stage
    });
    let feet = [SegmentId::LeftFoot, SegmentId::RightFoot].map(SegmentId::index);
    let heights = |stage: &Stage, who| feet.map(|foot| stage.joint(who, foot).w_axis.y);
    let stood = heights(&stage, 0);
    // Under the first of each pair. Only the first pair holds hands.
    let lid = |number: u64, x| GroundProp {
        number: PropNumber(number),
        named: None,
        shape: Shape::Box { half_extents: Vec3::new(0.4, 0.05, 0.3) },
        pose: Pose::at(Vec3::new(x, 0.05, 0.0)),
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
        weight: Weight::Heavy,
    };
    for frame in 0..120 {
        assert!(frame > 0 || (0..4).all(|who| stage.drawn(who) == bare.drawn(who)), "they began alike");
        stage.props = if frame < 60 { vec![lid(1, 0.0), lid(2, 9.0)] } else { Vec::new() };
        stage.frame(1.0);
        bare.frame(1.0);
        if frame == 0 {
            let moved = [0, 1, 2, 3].map(|who| stage.drawn(who) != bare.drawn(who));
            assert!(moved[0] && moved[2] && !moved[3], "in the frame that has it there: {moved:?}");
        }
        for (held, free) in heights(&stage, 0).into_iter().zip(heights(&stage, 2)) {
            assert!((held - free).abs() < 0.005, "{held} m up, and {free} in no group, in frame {frame}");
        }
        assert!(stage.hands(0, 1) < 0.005, "{} m in frame {frame}", stage.hands(0, 1));
        if frame == 59 {
            for (now, then) in heights(&stage, 0).into_iter().zip(stood) {
                assert!((now - then - 0.1).abs() < 0.01, "{now} from {then}");
            }
        }
    }
}
