//! Groups beside what was made without knowing of them: reactions that a ragdoll holds, and props to stand on.

use sapphire_ground::{PropNumber, Weight};
use sapphire_physics::{ColliderId, Group, PhysicsWorld, Pose, Shape, StaticCollider, StaticShape};
use sapphire_ragdoll::RagdollReactions;

use super::*;
use crate::ragdolls::PoweredReaction;

/// Pelvis and chest: a blow moves everything of a torso but its root. The chest's middle is over its joint, or no blow
/// would tilt it.
fn reels() -> RagdollDriver {
    const HIGH: Vec3 = Vec3::new(0.0, 0.15, 0.0);
    let bytes = skeleton();
    let pose = CharacterPose::new(Skeleton::read(&bytes).expect("a valid skeleton"), &[], &[], Vec::new());
    let part = |id: SegmentId| RagdollBody {
        joint: id.index() as u16,
        shape: BodyShape::Box { half_extents: Vec3::splat(0.1) },
        offset: if id == SegmentId::Chest { HIGH } else { Vec3::ZERO },
        turn: Quat::IDENTITY,
    };
    let (pelvis, chest) = (SegmentId::Pelvis.index(), SegmentId::Chest.index());
    let up = pose.model()[chest].translation - pose.model()[pelvis].translation;
    let spine = RagdollJoint { parent: 0, child: 1, anchor_in_parent: up.into(), anchor_in_child: -HIGH };
    let profile =
        RagdollProfile { bodies: vec![part(SegmentId::Pelvis), part(SegmentId::Chest)], joints: vec![spine] };
    RagdollDriver::new(&profile, Body::clone(&body()).into(), &pose).expect("a valid ragdoll")
}

/// A blow takes somebody out of a hold, the ragdoll gives them back to their clip, and they take the same hand
/// again. Neither hand jumps, from the blow until they hold on again.
#[test]
fn whoever_was_struck_takes_the_hand_again() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.frames(3, 1.0);
    stage.shake(0, 1);
    stage.frames(60, 1.0);
    assert!(stage.hands(0, 1) < 0.005, "{} m apart", stage.hands(0, 1));

    let reactions = *RagdollReactions::shipped();
    let mut ragdoll = reels();
    ragdoll.ask_powered(PoweredReaction {
        serial: STRUCK,
        lands: None,
        strike: Blow { velocity: Vec3::Z * -reactions.strike[0], spin: Vec3::ZERO },
        reactions,
    });
    assert!(ragdoll.take_slot(&mut stage.slots));
    (stage.people[0].fall, stage.people[0].struck) = (Some(ragdoll), Some(stage.people[0].ticks + 1.0));
    let mut most = stage.farthest(&[0, 1], 1);
    assert_eq!(stage.left(), Some(Some(Torn::Fell)));
    assert!(!stage.is_in(0) && stage.is_in(1));

    let mut alone = Stage::pairs(SWAYS, 1);
    alone.frames(64, 1.0);
    let chest = |stage: &Stage| stage.joint(0, SegmentId::Chest.index());
    let (mut held, mut reeled) = (0, 0.0_f32);
    while stage.people[0].fall.as_ref().is_some_and(RagdollDriver::is_active) {
        most = most.max(stage.farthest(&[0, 1], 1));
        alone.frame(1.0);
        reeled =
            reeled.max(chest(&stage).transform_vector3(Vec3::Y).distance(chest(&alone).y_axis.truncate()));
        held += 1;
        assert!(held < 40, "it never gave them back");
    }
    let least = reactions.timing(false).least;
    // The handshake alone has them lean by 0.03 as the blow falls.
    assert!(held > least && reeled > 0.1, "for {held} ticks, by {reeled}");

    // As long as the last frame drew them reeling, nobody can take their hand.
    assert_eq!(stage.try_to_shake(0, 1), Err(NotNow::NotDrawn.into()));
    most = most.max(stage.farthest(&[0, 1], 1));
    stage.shake(0, 1);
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

/// Two hold hands and their clocks stand, so nobody poses them. A crate pushed against the first one's arm moves it, and so
/// does a wall that's put there: this is drawn in the same frame, and they're out of it. With all of it gone again they're back,
/// and others who hold nobody never notice.
#[test]
fn what_comes_up_to_a_hold_at_rest_is_kept_out_of() {
    let mut stage = Stage::pairs(SWAYS, 2);
    stage.frames(3, 1.0);
    stage.shake(0, 1);
    stage.frames(60, 1.0);
    stage.people.iter_mut().for_each(|person| person.runs = false);
    stage.frames(30, 1.0);
    let rest = [0, 1, 2, 3].map(|who| stage.drawn(who));
    stage.frames(5, 1.0);
    assert!([0, 1, 2, 3].map(|who| stage.drawn(who)) == rest, "they rest");

    // How far over along X anything of the first one is: that's where their free arm hangs.
    let over = |stage: &Stage| {
        let ends = ProxyId::ALL.iter().flat_map(|&id| {
            let proxy = *stage.body.proxy(id);
            let place = stage.joint(0, proxy.segment.index());
            [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)]
                .map(|(end, radius)| place.transform_point3(end.into()).x + radius)
        });
        ends.fold(f32::MIN, f32::max)
    };
    let (bare, near) = (over(&stage), over(&stage) - 0.04);
    let half = Vec3::new(0.3, 1.0, 0.3);
    let at = |face: f32| Vec3::new(face + half.x, half.y, 0.0);
    let crate_at = |face: f32| GroundProp {
        number: PropNumber(1),
        named: None,
        shape: Shape::Box { half_extents: half },
        pose: Pose::at(at(face)),
        velocity: Vec3::ZERO,
        spin: Vec3::ZERO,
        weight: Weight::Heavy,
    };
    stage.props = vec![crate_at(bare + 0.02)];
    stage.frames(5, 1.0);
    // It's in their reach, so they're posed anew, but where they were.
    assert!((over(&stage) - bare).abs() < 1e-5, "{} m, and it's only beside them", over(&stage) - bare);
    let beside = stage.drawn(0);
    stage.props = vec![crate_at(near)];
    stage.frame(1.0);
    assert!(stage.drawn(0) != beside, "in the frame that has it there");
    stage.frames(60, 1.0);
    assert!(over(&stage) < near + 0.002, "{} m in a crate", over(&stage) - near);
    stage.props.clear();
    stage.frames(60, 1.0);
    assert!((over(&stage) - bare).abs() < 0.002, "{} m from where they were", over(&stage) - bare);

    let wall = StaticCollider {
        id: ColliderId(0),
        shape: StaticShape::Convex(Shape::Box { half_extents: half }),
        pose: Pose::at(at(near)),
        memberships: Group::World.mask(),
    };
    stage.scene.stand_on(&PhysicsWorld::new(vec![wall], 0).expect("a world"));
    stage.frames(60, 1.0);
    assert!(over(&stage) < near + 0.002, "{} m in a wall", over(&stage) - near);
    assert!(stage.hands(0, 1) < 0.005, "{} m apart", stage.hands(0, 1));
    assert!([2, 3].map(|who| stage.drawn(who)) == rest[2..]);
}
