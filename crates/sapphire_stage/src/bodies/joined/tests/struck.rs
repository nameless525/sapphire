//! Somebody is hit while another holds their hand: both give way and come back, and the hands stay together.

use sapphire_interaction::{Caps, GroupCounts, SolveFor};
use sapphire_physics::{ColliderId, Group as Layer, PhysicsWorld, Shape, StaticCollider, StaticShape};
use sapphire_ragdoll::RagdollReactions;

use super::wanted::Said;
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

/// How far the hand that holds is drawn from where another stage has it: what somebody feels of the other's push begins there.
fn hand_off(stage: &Stage, other: &Stage, who: usize) -> f32 {
    let [one, other] = [stage, other].map(|stage| stage.joint(who, SegmentId::RightHand.index()).w_axis);
    one.distance(other)
}

/// Whether two stages draw somebody's body alike, to the bit. Their hair swings on after they're home.
fn is_home(stage: &Stage, other: &Stage, who: usize) -> bool {
    let [one, other] = [stage, other].map(|stage| stage.drawn(who));
    one[..SegmentId::COUNT] == other[..SegmentId::COUNT]
}

/// Light, medium and heavy, while both sway. The other goes along by the hand, by less, and once it's over the bytes of both
/// are those of a hold in which nobody's hit.
#[test]
fn whoever_is_hit_in_a_hold_gives_way_and_comes_back() {
    for (weight, (least, most)) in [(0.01, 0.03), (0.018, 0.045), (0.03, 0.065)].into_iter().enumerate() {
        let [mut stage, mut quiet] = [(); 2].map(|()| Stage::shaking(SWAYS));
        assert!(strike(&mut stage, 0, weight));
        let (mut far, mut other) = (0.0_f32, 0.0_f32);
        for frame in 0..60 {
            stage.frame(1.0);
            quiet.frame(1.0);
            far = far.max(off(&stage, &quiet, 0));
            other = other.max(hand_off(&stage, &quiet, 1));
            assert!(stage.hands(0, 1) < 0.005, "frame {frame}: {} m", stage.hands(0, 1));
        }
        assert!((least..most).contains(&far), "weight {weight}: {far} m");
        assert!((0.0005..0.5 * far).contains(&other), "weight {weight}: the other by {other} m");
        assert!(is_home(&stage, &quiet, 0) && is_home(&stage, &quiet, 1));
        assert!(stage.is_in(0) && stage.is_in(1));
    }
}

/// Somebody is hit toward a wall close behind them. The scene's ground has it, so both their pose and the push keep out of it.
#[test]
fn whoever_is_hit_in_a_hold_stays_out_of_the_wall_behind() {
    let back = |stage: &Stage| {
        let ends = ProxyId::ALL.iter().map(|&id| *stage.body.proxy(id)).flat_map(|proxy| {
            let stands = matches!(proxy.segment, SegmentId::LeftFoot | SegmentId::RightFoot);
            let place = stage.joint(0, proxy.segment.index());
            let ends = [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)];
            ends.map(
                |(end, radius)| {
                    if stands { f32::MAX } else { place.transform_point3(end.into()).z - radius }
                },
            )
        });
        ends.fold(f32::INFINITY, f32::min)
    };
    let [bare, held] = [false, true].map(|is_there| {
        let mut stage = Stage::shaking(SWAYS);
        let face = back(&stage) - 0.005;
        if is_there {
            let wall = StaticCollider {
                id: ColliderId(0),
                shape: StaticShape::Convex(Shape::Box { half_extents: Vec3::new(3.0, 1.5, 0.1) }),
                pose: sapphire_physics::Pose::at(Vec3::new(0.0, 1.5, face - 0.1)),
                memberships: Layer::World.mask(),
            };
            stage.scene.stand_on(&PhysicsWorld::new(vec![wall], 0).expect("a world"));
        }
        stage.frame(1.0);
        assert!(strike(&mut stage, 0, 2));
        let (mut most, mut said) = (f32::MIN, 0.0_f32);
        for _ in 0..60 {
            stage.frame(1.0);
            most = most.max(face - back(&stage));
            let counts = stage.scene.hold_counts();
            assert_eq!((counts.obstacles, counts.obstacles_left_out), (is_there.into(), 0));
            said = said.max(counts.pushed_in_um as f32 / 1e6);
        }
        assert!(
            if is_there { (0.5 * most..0.006).contains(&said) } else { said == 0.0 },
            "{said} m, of {most}"
        );
        most
    });
    assert!(bare > 0.02 && held < 0.006, "{held} m in it, and {bare} without a wall");
}

/// Four pairs, with somebody struck again, the two of a pair at once and two groups at once: everybody is drawn as in one job,
/// to the bit, in however many jobs and with however many groups solved at once. What's counted is the same as well.
#[test]
fn groups_struck_in_jobs_draw_the_same() {
    // When, who, how hard, and whether there are bodies for it: there are for two groups at a time.
    let blows = [
        (0, 2, 2, true),
        (3, 5, 1, true),
        (3, 6, 1, false),
        (4, 2, 0, true),
        (70, 0, 2, true),
        (71, 7, 2, true),
        (72, 1, 1, true),
        (72, 3, 1, false),
    ];
    let play = |works: usize, jobs: bool, is_struck: bool| {
        let mut stage = Stage::pairs(SWAYS, 4);
        stage.scene.set_anim_jobs(jobs);
        stage.frame(1.0);
        stage.shake(0, 1);
        // A tier has bodies for one group.
        let joins = stage.scene.joins().expect("somebody has held somebody");
        joins.groups = Groups::new(joins.run + 1, Caps { responses: 2, ..joins.caps.groups });
        stage.frame(1.0);
        (0..4).for_each(|pair| _ = stage.shake(2 * pair, 2 * pair + 1));
        stage.scene.joins().expect("still there").caps.works = works;
        stage.frames(40, 1.0);
        let drawn = (0..140).map(|frame| {
            for (_, who, weight, is_taken) in blows.into_iter().filter(|&(at, ..)| is_struck && at == frame) {
                assert_eq!(strike(&mut stage, who, weight), is_taken, "frame {frame}, {who}");
            }
            stage.frame(1.0);
            let drawn = std::array::from_fn::<_, 8, _>(|who| stage.drawn(who)[..SegmentId::COUNT].to_vec());
            (drawn, stage.scene.hold_counts())
        });
        drawn.collect::<(Vec<_>, Vec<_>)>()
    };
    let (one, quiet) = (play(1, false, true), play(1, false, false));
    for works in [1, 2, 4] {
        for jobs in [false, true] {
            assert!(play(works, jobs, true) == one, "{works} at once, jobs {jobs}");
        }
    }
    let ((one, counts), (quiet, _)) = (one, quiet);
    for (frame, counts) in counts.iter().enumerate() {
        assert_eq!((counts.groups, counts.members, counts.ticks), (4, 8, 4), "frame {frame}");
        assert_eq!(counts.solves(SolveFor::Answer).solves, 4, "frame {frame}");
        let refused = blows.iter().filter(|&&(at, .., is_taken)| at == frame && !is_taken).count();
        assert_eq!(counts.blows_without_bodies as usize, refused, "frame {frame}");
    }
    assert!(counts.iter().any(|counts| counts.responses == 2) && counts[139].responses == 0);
    // Everybody who was struck or held by whoever was is moved in the frames after it, and nobody else ever.
    let is_moved =
        |frames: std::ops::Range<usize>, who: usize| frames.clone().any(|at| one[at][who] != quiet[at][who]);
    for (who, (first, second)) in [
        (false, true),
        (false, true),
        (true, false),
        (true, false),
        (true, false),
        (true, false),
        (false, true),
        (false, true),
    ]
    .into_iter()
    .enumerate()
    {
        assert_eq!((is_moved(0..70, who), is_moved(70..140, who)), (first, second), "{who}");
        assert!(one[139][who] == quiet[139][who], "{who} isn't home");
    }
}

/// The look-dev scene: three hits while the hands hold, each over before the next, and the hands stay together.
#[test]
fn the_look_dev_character_is_hit_three_times() {
    let clip = clip(SWAYS);
    let table = ClipTable::new(0, [(TURNS, Clip::read(&clip).ok())].into_iter());
    let [mut struck, mut quiet] = [GraphScript::HandshakeStruck, GraphScript::Handshake].map(|script| {
        let mut scene = Scene::with_character(MeshHandle::from_raw(0), BOUNDS, false);
        scene.play_graph(driver(&table), GraphShow::new(script));
        scene.add_partner(driver(&table)).expect("they're alike");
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
    let (mut off, mut partners) = (Vec::new(), Vec::new());
    for _ in 0..200 {
        for scene in [&mut struck, &mut quiet] {
            scene.step();
            scene.animate_graph(&table, 1.0);
        }
        let [now, without] = [&mut struck, &mut quiet].map(drawn);
        let of = |who: usize, id: SegmentId| {
            Vec3::from(now[who][id.index()].translation - without[who][id.index()].translation)
        };
        off.push(of(0, SegmentId::Head));
        partners.push(of(1, SegmentId::RightHand).length());
    }
    let [(a, ..), (b, ..), (c, ..)] = HANDSHAKE_HITS.map(|(at, from, weight)| (at as usize, from, weight));
    assert!(off[..a].iter().all(|&off| off == Vec3::ZERO) && partners[..a].iter().all(|&off| off == 0.0));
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
        // Whoever has it goes along, by less.
        let partner = partners[from..to].iter().copied().fold(0.0, f32::max);
        assert!((0.0005..0.5 * widest.length()).contains(&partner), "at {from}: the partner by {partner}");
    }
}

/// Somebody hits whom they hold, and the hit stops both. The world goes on, so both are bent by it and held there.
#[test]
fn a_hit_that_stops_both_bends_them_meanwhile() {
    let mut stage = Stage::shaking(SWAYS);
    // The head of whoever is hit, and the hand by which the other feels it.
    let felt = [SegmentId::Head, SegmentId::RightHand];
    let still = [0, 1].map(|who| stage.joint(who, felt[who].index()));
    assert!(strike(&mut stage, 0, 2));
    stage.people.iter_mut().for_each(|person| person.runs = false);
    let off = |stage: &Stage| {
        [0, 1].map(|who| stage.joint(who, felt[who].index()).w_axis.distance(still[who].w_axis))
    };
    stage.frames(4, 1.0);
    let bent = off(&stage);
    assert!(bent[0] > 0.025 && (0.001..0.5 * bent[0]).contains(&bent[1]), "{bent:?} m");
    stage.frames(6, 1.0);
    assert_eq!(off(&stage), bent);
    // Their clocks go on, and so do they. Meanwhile their clip has gone nowhere.
    stage.people.iter_mut().for_each(|person| person.runs = true);
    stage.frames(2, 1.0);
    assert!((off(&stage)[0] - bent[0]).abs() < 0.01, "{:?} m of {bent:?}", off(&stage));
    stage.frames(50, 1.0);
    let mut quiet = Stage::shaking(SWAYS);
    quiet.frames(52, 1.0);
    assert!(is_home(&stage, &quiet, 0) && is_home(&stage, &quiet, 1));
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
    let counted = [(); 2].map(|()| {
        stage.frame(1.0);
        stage.scene.hold_counts().blows_without_bodies
    });
    assert_eq!(counted, [1, 0]);
}

/// A push that comes to nothing counts each time and is said once until all starts over. No blow that the game gives does it, so
/// it's one that the solver refuses. One that finds no room is another, and is said all the same.
#[test]
fn a_push_that_is_lost_is_counted_and_said_once() {
    let mut stage = Stage::shaking(SWAYS);
    let said = Said::default();
    let mut lost = Vec::new();
    tracing::subscriber::with_default(said.clone(), || {
        for run in 0..2 {
            for _ in 0..3 {
                let nowhere = Blow { velocity: Vec3::splat(f32::NAN), spin: Vec3::ZERO };
                assert!(stage.scene.hit(stage.people[0].entity, nowhere));
                stage.frame(1.0);
                lost.push(stage.scene.hold_counts().ticks_refused);
                stage.frames(20, 1.0);
                lost.push(stage.scene.hold_counts().ticks_refused);
            }
            assert_eq!(said.times("a push on people who hold each other is refused"), run + 1);
            assert_eq!(said.times("a push on people who hold each other is lost"), run);
            for _ in 0..2 {
                let joins = stage.scene.joins().expect("somebody holds somebody");
                let mut counts = GroupCounts::default();
                counts.ticks_without_room = 1;
                joins.note(counts);
            }
            assert_eq!(said.times("a push on people who hold each other is lost"), run + 1);
            stage.scene.start_run_over();
            assert_eq!(stage.scene.hold_counts(), GroupCounts::default());
            stage.shake(0, 1);
            stage.frames(60, 1.0);
        }
    });
    assert_eq!(lost, [1, 0].repeat(6));
}
