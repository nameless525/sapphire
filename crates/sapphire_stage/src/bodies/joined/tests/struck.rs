//! Somebody is hit while another holds their hand: they give way and come back, and the hands stay together.

use sapphire_ragdoll::RagdollReactions;

use super::*;
use crate::anim_graph::{HANDSHAKE_HITS, SHAKES_TO};

/// How a hit has somebody, light, medium or heavy, from in front of whoever stands first.
fn blow(weight: usize) -> Blow {
    Blow { velocity: Vec3::Z * -RagdollReactions::shipped().strike[weight], spin: Vec3::ZERO }
}

/// Strikes somebody of a pair, between two frames.
fn strike(stage: &mut Stage, who: usize, weight: usize) -> bool {
    stage.scene.hit(stage.people[who].entity, blow(weight))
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

/// Four pairs in jobs, with somebody struck again, and the two of a pair at once: everybody is drawn as without jobs, to the
/// bit. The bodies are one group's at a time, so for others there are none until it's done.
#[test]
fn groups_struck_in_jobs_draw_the_same() {
    // When, who, how hard, and whether there are bodies for it.
    let blows = [
        (0, 2, 2, true),
        (3, 5, 1, false),
        (4, 2, 0, true),
        (60, 0, 2, true),
        (61, 7, 2, false),
        (62, 1, 1, true),
        (110, 6, 1, true),
    ];
    let [mut one, mut many, mut quiet] = [false, true, false].map(|jobs| {
        let mut stage = Stage::pairs(SWAYS, 4);
        stage.scene.set_anim_jobs(jobs);
        stage.frame(1.0);
        (0..4).for_each(|pair| _ = stage.shake(2 * pair, 2 * pair + 1));
        stage.frames(40, 1.0);
        stage
    });
    let mut far = [0.0_f32; 8];
    for frame in 0..160 {
        for (_, who, weight, is_taken) in blows.into_iter().filter(|&(at, ..)| at == frame) {
            let taken = [&mut one, &mut many].map(|stage| strike(stage, who, weight));
            assert_eq!(taken, [is_taken; 2], "frame {frame}, {who}");
        }
        for stage in [&mut one, &mut many, &mut quiet] {
            stage.frame(1.0);
        }
        for (who, far) in far.iter_mut().enumerate() {
            assert!(one.drawn(who) == many.drawn(who), "frame {frame}, {who}");
            *far = far.max(off(&many, &quiet, who));
        }
    }
    for (who, far) in far.into_iter().enumerate() {
        assert_eq!(far > 0.01, [0, 1, 2, 6].contains(&who), "{who}: {far} m");
        assert!(is_home(&many, &quiet, who));
    }
}

/// The look-dev scene: three hits while the hands hold, each over before the next, and the hands stay together.
#[test]
fn the_look_dev_character_is_hit_three_times() {
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let body = body();
    let [mut struck, mut quiet] = [GraphScript::HandshakeStruck, GraphScript::Handshake].map(|script| {
        let mut scene =
            Scene::with_character(MeshHandle::from_raw(0), [[-0.5, 0.0, -0.5], [0.5, 2.0, 0.5]], false);
        scene.play_graph(driver(&table), GraphShow::new(script));
        scene.add_partner(driver(&table), &body).expect("they're alike");
        scene
    });
    // Everybody's joints as they're drawn, the character's first.
    let drawn = |scene: &mut Scene| {
        let character = scene.character();
        let mut poses = scene.world_mut().query::<(Entity, &RenderPose)>();
        let mut poses: Vec<_> =
            poses.iter(scene.world()).map(|(who, pose)| (who, pose.palette().to_vec())).collect();
        poses.sort_by_key(|&(who, _)| who != character);
        poses.into_iter().map(|(_, pose)| pose).collect::<Vec<_>>()
    };
    let mut off = Vec::new();
    for _ in 0..200 {
        for scene in [&mut struck, &mut quiet] {
            scene.step();
            scene.animate_graph(&table, 1.0);
        }
        let [now, without] = [&mut struck, &mut quiet].map(drawn);
        assert!(now[1] == without[1], "the partner feels nothing yet");
        let head = SegmentId::Head.index();
        off.push(Vec3::from(now[0][head].translation - without[0][head].translation));
    }
    let [(a, ..), (b, ..), (c, ..)] = HANDSHAKE_HITS.map(|(at, from, weight)| (at as usize, from, weight));
    assert!(off[..a].iter().all(|&off| off == Vec3::ZERO));
    // Away from where each came from: it stands at the origin and faces +Z, with its left at +X.
    let hits =
        [(a, b, Vec3::NEG_Z, 0.01), (b, c, Vec3::NEG_X, 0.018), (c, SHAKES_TO as usize, Vec3::Z, 0.03)];
    for (from, to, way, least) in hits {
        let ticks = off[from..to].iter().enumerate();
        let (after, widest) = ticks.max_by(|a, b| a.1.length().total_cmp(&b.1.length())).expect("some");
        assert!((1..6).contains(&after), "at {from}: widest after {after}");
        assert!(widest.dot(way) > 0.9 * widest.length(), "at {from}: {widest}");
        assert!((least..0.07).contains(&widest.length()), "at {from}: {widest}");
        assert!(off[to - 1].length() < 0.003, "at {from}: {} is left at {to}", off[to - 1]);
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

/// Phones have no bodies for it, and nobody has them who's in no group: there a hit is what it was before.
#[test]
fn whoever_has_no_bodies_is_told() {
    let mut stage = Stage::pairs(SWAYS, 1);
    assert!(!strike(&mut stage, 0, 1));
    stage.scene.set_motion_tier(TierId::MobileHigh);
    stage.frames(3, 1.0);
    stage.shake(0, 1);
    stage.frames(60, 1.0);
    assert!(!strike(&mut stage, 0, 1));
}
