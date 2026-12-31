//! Somebody is hit while another holds their hand: they give way and come back, and the hands stay together.

use sapphire_ragdoll::RagdollReactions;

use super::*;

/// How a hit has somebody, light, medium or heavy, from in front of whoever stands first.
fn blow(weight: usize) -> Blow {
    Blow { velocity: Vec3::Z * -RagdollReactions::shipped().strike[weight], spin: Vec3::ZERO }
}

/// Strikes somebody of a pair, between two frames.
fn strike(stage: &mut Stage, who: usize, weight: usize) -> bool {
    let who = stage.scene.who(stage.people[who].entity).expect("in a group");
    stage.scene.groups_mut().expect("no frame has them").strike(who, blow(weight))
}

/// How far somebody's chest and head are drawn from where another stage has them, the farther of the two.
fn off(stage: &Stage, other: &Stage, who: usize) -> f32 {
    let far = |id: SegmentId| {
        let [one, other] = [stage, other].map(|stage| stage.joint(who, id.index()).w_axis);
        one.distance(other)
    };
    far(SegmentId::Chest).max(far(SegmentId::Head))
}

/// Whether two stages draw somebody's body alike, to the bit. Their hair swings on after they're home.
fn is_home(stage: &Stage, other: &Stage, who: usize) -> bool {
    let [one, other] = [stage, other].map(|stage| stage.drawn(who));
    one[..SegmentId::COUNT] == other[..SegmentId::COUNT]
}

/// Light, medium and heavy, while both sway. The other's bytes are those of a hold in which nobody's hit, and so are
/// theirs once it's over.
#[test]
fn whoever_is_hit_in_a_hold_gives_way_and_comes_back() {
    for (weight, (least, most)) in [(0.01, 0.03), (0.018, 0.045), (0.03, 0.065)].into_iter().enumerate() {
        let [mut stage, mut quiet] = [(); 2].map(|()| Stage::shaking(SWAYS));
        assert!(strike(&mut stage, 0, weight));
        let mut far = 0.0_f32;
        for frame in 0..60 {
            stage.frame(1.0);
            quiet.frame(1.0);
            far = far.max(off(&stage, &quiet, 0));
            assert!(stage.hands(0, 1) < 0.005, "frame {frame}: {} m", stage.hands(0, 1));
            assert!(stage.drawn(1) == quiet.drawn(1), "frame {frame}: nobody feels what their partner takes");
        }
        assert!((least..most).contains(&far), "weight {weight}: {far} m");
        assert!(is_home(&stage, &quiet, 0));
        assert!(stage.is_in(0) && stage.is_in(1));
    }
}

/// Somebody hits whom they hold, and the hit stops both. The world goes on, so they're bent by it and held there.
#[test]
fn a_hit_that_stops_both_bends_them_meanwhile() {
    let mut stage = Stage::shaking(SWAYS);
    let still = [stage.joint(0, SegmentId::Head.index()), stage.joint(1, SegmentId::Head.index())];
    assert!(strike(&mut stage, 0, 2));
    stage.people.iter_mut().for_each(|person| person.runs = false);
    let head = |stage: &Stage, who: usize| {
        stage.joint(who, SegmentId::Head.index()).w_axis.distance(still[who].w_axis)
    };
    stage.frames(4, 1.0);
    let bent = head(&stage, 0);
    assert!(bent > 0.025, "{bent} m");
    stage.frames(6, 1.0);
    assert_eq!((head(&stage, 0), head(&stage, 1)), (bent, 0.0));
    // Their clocks go on, and so do they. Meanwhile their clip has gone nowhere.
    stage.people.iter_mut().for_each(|person| person.runs = true);
    stage.frames(2, 1.0);
    assert!((head(&stage, 0) - bent).abs() < 0.01, "{} m of {bent}", head(&stage, 0));
    stage.frames(50, 1.0);
    let mut quiet = Stage::shaking(SWAYS);
    quiet.frames(52, 1.0);
    assert!(is_home(&stage, &quiet, 0));
}

/// A fall that comes while they're bent begins there.
#[test]
fn whoever_falls_from_a_recoil_starts_from_the_drawn_pose() {
    let [mut stage, mut quiet] = [(); 2].map(|()| Stage::shaking(SWAYS));
    assert!(strike(&mut stage, 0, 2));
    stage.frames(5, 1.0);
    quiet.frames(5, 1.0);
    let pushed = off(&stage, &quiet, 0);
    assert!(pushed > 0.025, "{pushed} m");
    let mut ragdoll = fall();
    ragdoll.ask(Blow::default());
    assert!(ragdoll.take_slot(&mut stage.slots));
    stage.people[0].fall = Some(ragdoll);
    let drawn = stage.joint(0, SegmentId::Head.index()).w_axis;
    stage.frame(1.0);
    assert!(stage.people[0].fall.as_ref().is_some_and(RagdollDriver::is_active), "it has begun");
    let begins = stage.joint(0, SegmentId::Head.index()).w_axis;
    assert!(begins.distance(drawn) < 0.4 * pushed, "{} m from where it was", begins.distance(drawn));
}

/// Phones have no bodies for it: there a hit is what it was before.
#[test]
fn a_tier_without_bodies_says_so() {
    let mut stage = Stage::pairs(SWAYS, 1);
    stage.scene.set_motion_tier(TierId::MobileHigh);
    stage.frames(3, 1.0);
    stage.shake(0, 1);
    stage.frames(60, 1.0);
    assert!(!strike(&mut stage, 0, 1));
}
