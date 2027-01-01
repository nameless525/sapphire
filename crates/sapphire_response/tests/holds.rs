//! What a blow does to people who hold each other, and to who stands by. The contact solver has posed them.

use sapphire_body::{Blow, Body, Capsule, Frame, ProxyId, SegmentId, Segments};
use sapphire_math::Vec3;
use sapphire_math::det::{quat_angle_between, quat_conjugate, quat_mul};
use sapphire_response::Tie;

mod common;
use common::people::{Left, Right, Scene, handshake, hug};
use common::*;

/// After how many ticks a blow is back under 5 mm and 1°, by its weight.
const BACK: [usize; 3] = [24, 30, 36];

/// Moves nobody that anybody would see, but gives everybody bodies, or has them keep those.
const NOTHING: Blow = Blow { velocity: Vec3::new(1e-5, 0.0, 0.0), spin: Vec3::ZERO };

/// Two who stand beside each other, hand in hand.
fn hand_in_hand() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.6, 0.0, 0.0)]);
    scene.grip((0, "palm", Left), (1, "palm", Right));
    scene
}

/// Two who embrace, and `press` metres deeper in each other than the contact solver has them.
fn embrace(press: f32) -> Stage {
    let scene = hug();
    let mut bench = people::Bench::new();
    bench.solve(&scene, 200);
    let mut poses = bench.poses(&scene);
    poses[1][0].translation.z -= press;
    Stage::posed(poses, &scene)
}

/// Two who face each other, of whom the second has a palm on the first's breastbone.
fn hand_on_a_breastbone(apart: f32) -> Stage {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, apart, std::f32::consts::PI)]);
    scene.grip((1, "palm", Right), (0, "breastbone", Left));
    let mut bench = people::Bench::new();
    bench.solve(&scene, 200);
    Stage::posed(bench.poses(&scene), &scene)
}

/// Where the two ends of a tie are, the held one first, as people are drawn or as they're posed.
fn ends(stage: &Stage, tie: &Tie, drawn: bool) -> [Vec3; 2] {
    tie.ends.map(|(key, segment, point)| {
        let actor = stage.actors.iter().find(|actor| actor.key == key).expect("somebody");
        Body::in_model(if drawn { &actor.drawn } else { &actor.is })[segment.index()].point(point)
    })
}

/// The most that a push has any hand off where the pose has it on another, in metres.
fn slip(stage: &Stage) -> f32 {
    let off = |tie| {
        let [[a, b], [c, d]] = [true, false].map(|drawn| ends(stage, tie, drawn));
        (a - b).distance(c - d)
    };
    stage.ties.iter().map(off).fold(0.0, f32::max)
}

/// The most that a push has any hand turned on what it's on against how the pose has it, in degrees.
fn twist(stage: &Stage) -> f32 {
    let off = |tie: &Tie| {
        let turn = |drawn: bool| {
            let [held, hand] = tie.ends.map(|(key, segment, _)| {
                let actor = stage.actors.iter().find(|actor| actor.key == key).expect("somebody");
                Body::in_model(if drawn { &actor.drawn } else { &actor.is })[segment.index()].rotation
            });
            quat_mul(quat_conjugate(held), hand)
        };
        quat_angle_between(turn(true), turn(false)).to_degrees()
    };
    stage.ties.iter().map(off).fold(0.0, f32::max)
}

/// How far the push has the middle of a segment, in metres.
fn moved(actor: &Actor, segment: SegmentId) -> f32 {
    let middle = Vec3::from_array(actor.body.segment(segment).com_offset);
    let [bare, drawn] =
        [&actor.is, &actor.drawn].map(|pose| Body::in_model(pose)[segment.index()].point(middle));
    bare.distance(drawn)
}

fn trunk(actor: &Actor) -> f32 {
    let parts = [SegmentId::Pelvis, SegmentId::Abdomen, SegmentId::Chest];
    parts.into_iter().map(|part| moved(actor, part)).fold(0.0, f32::max)
}

/// How deep any capsule of the one's is in one of the other's as they're drawn, in metres, but for hands.
fn deepest(one: &Actor, other: &Actor) -> f32 {
    let skin = |actor: &Actor| {
        let model = Body::in_model(&actor.drawn);
        let arms_too = ProxyId::ALL.iter().filter(|id| !id.segment().is_hand());
        let capsules = arms_too.map(|&id| {
            let proxy = actor.body.proxy(id);
            let at = |end| model[proxy.segment.index()].point(Vec3::from_array(end)).as_dvec3();
            let [radius_a, radius_b] = [proxy.radius_a, proxy.radius_b].map(f64::from);
            Capsule { a: at(proxy.a), b: at(proxy.b), radius_a, radius_b }
        });
        capsules.collect::<Vec<_>>()
    };
    let (one, other) = (skin(one), skin(other));
    let pairs = one.iter().flat_map(|a| other.iter().map(move |b| -a.nearest(b).gap));
    pairs.fold(0.0, f64::max) as f32
}

/// What somebody went through: how far any part of them was from their pose at most, in metres and in degrees, how far their
/// trunk, and the last tick in which any was over 5 mm or 1°.
#[derive(Clone, Copy, Debug, Default)]
struct Went {
    far: f32,
    turned: f32,
    trunk: f32,
    back: usize,
}

/// Goes on for so many ticks, after five of which nobody knows. The most that hands slipped, too.
fn goes(stage: &mut Stage, ticks: usize) -> (Vec<Went>, f32) {
    let mut went = vec![Went::default(); stage.actors.len()];
    let mut slipped = 0.0_f32;
    for tick in 1..=ticks {
        stage.frame(TICK);
        slipped = slipped.max(slip(stage));
        for (went, actor) in went.iter_mut().zip(&stage.actors) {
            let (far, turned) = actor.off();
            (went.far, went.turned) = (went.far.max(far), went.turned.max(turned));
            went.trunk = went.trunk.max(trunk(actor));
            if far >= 0.005 || turned >= 1.0 {
                went.back = tick;
            }
        }
    }
    (went, slipped)
}

/// Everybody has bodies and nobody a push, for so many ticks. How far any part of anybody is off then.
fn stays(stage: &mut Stage, ticks: usize) -> (f32, f32) {
    let mut most = (0.0_f32, 0.0_f32);
    for _ in 0..ticks {
        stage.actors.iter_mut().for_each(|actor| actor.blow = Some(NOTHING));
        stage.frame(TICK);
        assert!(stage.response.is_awake());
        for actor in &stage.actors {
            let (far, turned) = actor.off();
            most = (most.0.max(far), most.1.max(turned));
        }
    }
    most
}

/// Whoever holds somebody gives way when they're struck, with the hand still in theirs, and comes back as they do.
#[test]
fn whoever_holds_is_taken_along() {
    for (name, scene) in [("a handshake", handshake(0.7, 1.0)), ("hand in hand", hand_in_hand())] {
        for (weight, by) in BACK.into_iter().enumerate() {
            for way in 0..WAYS.len() {
                for struck in 0..2 {
                    let mut stage = Stage::of(&scene);
                    stage.frames(5);
                    stage.actors[struck].blow = Some(blow(weight, way));
                    let (went, slipped) = goes(&mut stage, 60);
                    let (one, other) = (went[struck], went[1 - struck]);
                    let case =
                        format!("{name}, {struck} struck, weight {weight} way {way}: {one:?} {other:?}");
                    assert!(one.far > 0.02 && one.back <= by, "{case}");
                    // The other's arm goes along, and their feet and hips stay.
                    assert!(other.far > 0.001 && other.far < 0.45 * one.far, "{case}");
                    assert!(other.trunk < 0.001 && other.back <= by + 2, "{case}");
                    assert!(slipped < 0.004, "{case}: hands slip {slipped} m");
                    assert!(!stage.response.is_awake(), "{case}");
                }
            }
        }
    }
}

/// An answer lets flesh give, and bodies as thick as the skin would push each other out of it: by 24 to 54 mm where it's 20.
#[test]
fn two_who_embrace_stay_as_they_were_told() {
    for press in [0.0, 0.004, 0.01, 0.02] {
        let mut stage = embrace(press);
        let (far, turned) = stays(&mut stage, 300);
        assert!(far < 1e-4 && turned < 0.05, "{press} m deeper: {far} m, {turned}°");
    }
}

/// A hand goes with whom it's on and stays as it lies there. If it only had its place its fingers would turn into them, whom it
/// doesn't meet.
#[test]
fn a_hand_turns_no_further_than_it_lies() {
    for (apart, way) in [(0.4, 0), (0.5, 0), (0.5, 1)] {
        let mut stage = hand_on_a_breastbone(apart);
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, way));
        let (mut most, mut slipped) = (0.0_f32, 0.0_f32);
        for _ in 0..40 {
            stage.frame(TICK);
            most = most.max(twist(&stage));
            slipped = slipped.max(slip(&stage));
        }
        assert!(most < 18.0 && slipped < 0.008, "{apart}, way {way}: turned {most}°, and {slipped} m off");
    }
}

/// Nor does it matter when the answer has them deeper: if they press each other while a blow is still in them, nobody's thrown,
/// and none is as they part again.
#[test]
fn who_presses_closer_in_a_recoil_is_thrown_by_nobody() {
    // `press` is how far the second has pressed on by a tick, in metres.
    let begin = |press: fn(f32) -> f32| {
        let mut stage = embrace(0.0);
        let stood = stage.actors[1].is;
        stage.actors[1].clip = Box::new(move |seconds| {
            let mut pose = stood;
            pose[0].translation.z -= press(seconds * 60.0);
            pose
        });
        stage
    };
    let struck = |press| {
        let mut stage = begin(press);
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 1));
        let mut fastest = 0.0_f32;
        let mut before = [0.0; 2];
        for tick in 1..=60 {
            stage.frame(TICK);
            for (actor, before) in stage.actors.iter().zip(&mut before) {
                let off = actor.off().0;
                fastest = fastest.max((off - *before).abs());
                *before = off;
                assert!(tick <= BACK[2] || off < 0.005, "tick {tick}: {off} m");
            }
        }
        assert!(!stage.response.is_awake());
        fastest
    };
    let quick = struck(|_| 0.0);
    let deeper = |tick: f32| 0.001 * tick.clamp(0.0, 20.0);
    let and_back = |tick: f32| 0.001 * (20.0 - (tick - 20.0).abs()).max(0.0);
    for press in [deeper, and_back] {
        let (off, _) = stays(&mut begin(press), 60);
        // Hands trail by that much on a back that moves under them.
        assert!(off < 0.003, "{off} m off with nobody struck");
        let went = struck(press);
        assert!(went < quick + 0.002, "{went} m in a tick, and {quick} with nobody pressing on");
    }
}

/// And yet a blow runs through from the one to the other, whose hands stay where they lie.
#[test]
fn a_blow_runs_through_both() {
    for (weight, by) in BACK.into_iter().enumerate() {
        let mut stage = embrace(0.004);
        stage.frames(5);
        // Into the other's arms.
        stage.actors[0].blow = Some(blow(weight, 1));
        let told = deepest(&stage.actors[0], &stage.actors[1]);
        let mut deeper = 0.0_f32;
        let mut went = [Went::default(); 2];
        for tick in 1..=60 {
            let (now, slipped) = goes(&mut stage, 1);
            assert!(slipped < 0.004, "weight {weight}, tick {tick}: hands slip {slipped} m");
            deeper = deeper.max(deepest(&stage.actors[0], &stage.actors[1]) - told);
            for (went, now) in went.iter_mut().zip(now) {
                went.trunk = went.trunk.max(now.trunk);
                went.back = if now.back > 0 { tick } else { went.back };
            }
        }
        let least = [0.002, 0.004, 0.007][weight];
        assert!(went[1].trunk > least, "weight {weight}: the other's trunk goes {} m", went[1].trunk);
        assert!(went.iter().all(|went| went.back <= by), "weight {weight}: {went:?}");
        assert!(deeper < 0.004, "weight {weight}: {deeper} m deeper in each other than they were told");
        assert!(!stage.response.is_awake());
    }
}

/// A cut in the tick of a blow takes everybody's bodies and gives them new ones. The hands that go on holding still don't meet
/// whom they hold, or a back would get thinner by them and the chest with it, where the other stands.
#[test]
fn a_cut_leaves_hands_where_they_hold() {
    let mut stage = embrace(0.0);
    stage.frames(5);
    stage.actors[0].blow = Some(blow(1, 1));
    stage.frames(3);
    stage.clock = stage.clock.cut().expect("one more");
    stage.actors[0].blow = Some(blow(2, 1));
    for tick in 0..40 {
        stage.frame(TICK);
        let deep = deepest(&stage.actors[0], &stage.actors[1]);
        assert!(deep < 0.003, "tick {tick}: {deep} m");
    }
}

/// A cut may also take whoever is held somewhere else, and a contact that hasn't been told of it still has the hand on them. It
/// lets go at once: no joint pulls the two together over what lies between them.
#[test]
fn a_cut_that_takes_two_apart_ends_their_hold() {
    let run = |away: f32| {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        stage.frames(5);
        stage.actors[0].blow = Some(blow(1, 1));
        stage.frames(3);
        stage.clock = stage.clock.cut().expect("one more");
        let mut stands = stage.actors[1].is;
        stands[0].translation.x += away;
        stage.actors[1].clip = Box::new(move |_| stands);
        stage.actors[0].blow = Some(blow(2, 1));
        (0..40).fold([0.0_f32; 2], |most, _| {
            stage.frame(TICK);
            [0, 1].map(|slot| most[slot].max(stage.actors[slot].off().0))
        })
    };
    // Out of reach is out of reach, however far.
    let [near, far] = [0.05, 1.0].map(run);
    for slot in 0..2 {
        assert!((near[slot] - far[slot]).abs() < 0.001, "{near:?} m off, and {far:?} from farther");
    }
}

/// Nor need it be a cut. Whoever is put elsewhere within a tick, more slowly than what counts as one, takes nobody along, and what
/// the blow did to the two goes on as if they stood there still.
#[test]
fn whoever_is_put_elsewhere_is_let_go_of() {
    let run = |away: f32| {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 1));
        stage.frames(3);
        let mut stands = stage.actors[1].is;
        stands[0].translation.x += away;
        stage.actors[1].clip = Box::new(move |_| stands);
        (0..40).fold([0.0_f32; 2], |most, _| {
            stage.frame(TICK);
            [0, 1].map(|slot| most[slot].max(stage.actors[slot].off().0))
        })
    };
    let still = run(0.0);
    for away in [0.07, 0.15, 0.3, 0.6] {
        let gone = run(away);
        assert!(
            (0..2).all(|slot| gone[slot] < still[slot] + 0.002),
            "{away}: {gone:?} m off, and {still:?} if not"
        );
    }
}

/// Two hand in hand are struck toward each other: what holds are their hands, so their arms stay out of each other.
#[test]
fn arms_of_hands_that_hold_each_other_meet() {
    let mut stage = Stage::of(&hand_in_hand());
    stage.frames(5);
    let toward = (stage.actors[1].is[0].translation - stage.actors[0].is[0].translation).normalize();
    for (actor, way) in stage.actors.iter_mut().zip([toward, -toward]) {
        let heavy = blow(2, 0);
        actor.blow = Some(Blow { velocity: way * heavy.velocity.length(), ..heavy });
    }
    for tick in 0..40 {
        stage.frame(TICK);
        let deep = deepest(&stage.actors[0], &stage.actors[1]);
        assert!(deep < 0.002, "tick {tick}: {deep} m");
    }
}

/// A clip that has a hand in its own trunk: nothing presses it out, struck or not.
#[test]
fn a_hand_in_ones_own_trunk_stays_there() {
    let clip = |_: f32| {
        let mut pose = people::standing(1.0);
        people::turn(&mut pose, SegmentId::RightUpperArm, Vec3::X, -0.2);
        people::turn(&mut pose, SegmentId::RightUpperArm, Vec3::Y, 1.2);
        people::turn(&mut pose, SegmentId::RightForearm, Vec3::X, -2.1);
        pose
    };
    let mut stage = Stage::new(vec![Actor::new(0, 1.0, clip)]);
    let first = &stage.actors[0];
    let model = Body::in_model(&first.is);
    let capsule = |id: ProxyId| {
        let proxy = first.body.proxy(id);
        let at = |end| model[proxy.segment.index()].point(Vec3::from_array(end)).as_dvec3();
        Capsule {
            a: at(proxy.a),
            b: at(proxy.b),
            radius_a: proxy.radius_a.into(),
            radius_b: proxy.radius_b.into(),
        }
    };
    let trunk = [ProxyId::Abdomen, ProxyId::LowerChest, ProxyId::UpperChest].map(capsule);
    let deep = trunk.iter().map(|part| -part.nearest(&capsule(ProxyId::RightHand)).gap).fold(0.0, f64::max);
    assert!(deep > 0.02, "or this shows nothing: {deep} m");
    let (far, turned) = stays(&mut stage, 100);
    assert!(far < 1e-4 && turned < 0.05, "{far} m, {turned}°");
    stage.frames(40);
    let (far, turned, ticks) = stage.struck(blow(1, 0), 60);
    assert!(far < 0.041 && turned < 16.0 && ticks <= 30, "{far} m, {turned}°, {ticks} ticks");
}

/// They walk at 1.5 m/s and swing, and one is struck.
#[test]
fn two_who_walk_hand_in_hand_come_back() {
    for (weight, by) in BACK.into_iter().enumerate() {
        for way in 0..WAYS.len() {
            let mut stage = Stage::of(&hand_in_hand());
            for actor in &mut stage.actors {
                let stood = actor.is;
                actor.clip = Box::new(move |seconds| {
                    let mut pose = stood;
                    let swing = sapphire_math::det::sin_cos(6.0 * seconds).0;
                    pose[0].translation += Vec3::new(0.01 * swing, 0.0, 1.5 * seconds);
                    people::turn(&mut pose, SegmentId::Head, Vec3::Y, 0.1 * swing);
                    pose
                });
            }
            stage.frames(20);
            stage.actors[0].blow = Some(blow(weight, way));
            let (went, slipped) = goes(&mut stage, 60);
            let case = format!("weight {weight} way {way}: {went:?}");
            assert!(went[0].far > 0.02 && went[0].back <= by, "{case}");
            assert!((0.001..0.5 * went[0].far).contains(&went[1].far) && went[1].back <= by + 2, "{case}");
            assert!(slipped < 0.005, "{case}: hands slip {slipped} m");
            assert!(!stage.response.is_awake(), "{case}");
        }
    }
}

/// Who holds nobody feels nothing, and is nobody's to walk through: whoever is struck against them is stopped by them.
#[test]
fn who_isnt_held_feels_nothing_and_stands_in_the_way() {
    for (weight, behind) in [(1, 0.21), (1, 0.22), (2, 0.21), (2, 0.22), (2, 0.23)] {
        let mut scene =
            Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.7, std::f32::consts::PI), (0.0, -behind, 0.0)]);
        scene.grip((0, "palm", Right), (1, "palm", Right));
        let mut bench = people::Bench::new();
        bench.solve(&scene, 200);
        let poses = bench.poses(&scene);
        let run = |count: usize| {
            let mut stage = Stage::posed(poses[..count].to_vec(), &scene);
            stage.frames(5);
            stage.actors[0].blow = Some(blow(weight, 0));
            let (mut went, mut deep) = (0.0_f32, 0.0_f32);
            for _ in 0..60 {
                stage.frame(TICK);
                went = went.max(trunk(&stage.actors[0]));
                if let Some(third) = stage.actors.get(2) {
                    let pushed = stage.response.pushed(third.key, 1.0, &third.is);
                    assert!(pushed.is_none(), "whoever nobody holds is moved");
                    deep = deep.max(deepest(&stage.actors[0], third));
                }
            }
            assert!(!stage.response.is_awake());
            (went, deep)
        };
        let ((alone, _), (stopped, deep)) = (run(2), run(3));
        assert!(
            stopped < 0.95 * alone,
            "weight {weight}, {behind}: {stopped} m, and {alone} m with nobody there"
        );
        assert!(deep < 0.006, "weight {weight}, {behind}: {deep} m in who stands behind");
    }
}

/// Two heavy blows in one tick give a trunk 8 cm in a step, farther than the solver looks ahead for whoever goes slowly.
#[test]
fn nobody_is_struck_so_hard_that_they_go_through_another() {
    for behind in [0.225, 0.23, 0.24] {
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, -behind, 0.0)]);
        let mut stage = Stage::posed(scene.targets.clone(), &scene);
        stage.frames(5);
        let Blow { velocity, spin } = blow(2, 0);
        stage.actors[0].blow = Some(Blow { velocity: velocity * 2.0, spin });
        for tick in 0..30 {
            stage.frame(TICK);
            let deep = deepest(&stage.actors[0], &stage.actors[1]);
            assert!(deep < 0.008, "{behind}, tick {tick}: {deep} m");
        }
    }
}

/// Somebody else in the place of one who's gone: what the first had in others is nothing to them.
#[test]
fn who_comes_in_anothers_place_is_met_as_anybody() {
    let run = |behind: Option<f32>| {
        // The second is all but in the first, and gone as a third comes.
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, -0.02, 0.0), (0.0, behind.unwrap_or(3.0), 0.0)]);
        let mut stage = Stage::posed(scene.targets.clone(), &scene);
        let mut third = stage.actors.pop().expect("three");
        stage.frames(5);
        stage.actors[0].blow = Some(NOTHING);
        stage.frames(2);
        third.key = sapphire_contact::MemberKey::new(1, 2).expect("a key");
        stage.actors[1] = third;
        stage.actors[0].blow = Some(blow(2, 0));
        let (mut went, mut deep) = (0.0_f32, 0.0_f32);
        for _ in 0..30 {
            stage.frame(TICK);
            went = went.max(trunk(&stage.actors[0]));
            deep = deep.max(deepest(&stage.actors[0], &stage.actors[1]));
        }
        (went, deep)
    };
    let ((alone, _), (stopped, deep)) = (run(None), run(Some(-0.21)));
    assert!(stopped < 0.9 * alone && deep < 0.006, "{stopped} of {alone} m, {deep} m deep");
}

/// Somebody steps up to one who's bent by a blow, and would be in them: that moves the one by less than a light blow does.
#[test]
fn who_joins_a_recoil_jolts_nobody() {
    for after in [1, 3, 8, 20] {
        let run = |joins: bool| {
            let scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, -0.21, 0.0)]);
            let mut stage = Stage::posed(scene.targets.clone(), &scene);
            let third = stage.actors.pop().expect("two");
            stage.frames(5);
            stage.actors[0].blow = Some(blow(2, 0));
            stage.frames(after);
            stage.actors.extend(joins.then_some(third));
            let begun = stage.ticks.len();
            stage.frames(3);
            let fastest = stage.fastest(begun);
            let mut went = 0.0_f32;
            for _ in 0..20 {
                stage.frame(TICK);
                went = went.max(trunk(&stage.actors[0]));
            }
            (fastest, went)
        };
        let (with, without) = (run(true), run(false));
        assert!(with.0 < without.0.max(0.017), "{after} ticks after: {} m in a tick", with.0);
        // Who comes in time stands in the way.
        assert!(after > 1 || with.1 < 0.9 * without.1, "{} of {} m", with.1, without.1);
    }
}

/// A hand that lets go in the middle of a recoil: nobody jumps for it.
#[test]
fn a_grip_that_breaks_throws_nobody() {
    let fastest = |stage: &mut Stage, ticks: usize| {
        let mut most = 0.0_f32;
        for _ in 0..ticks {
            let before: Vec<Pose> = stage.actors.iter().map(|actor| actor.drawn).collect();
            stage.frame(TICK);
            let went =
                stage.actors.iter().zip(&before).map(|(actor, was)| apart(&actor.body, was, &actor.drawn).0);
            most = went.fold(most, f32::max);
        }
        most
    };
    for scene in [handshake(0.7, 1.0), hug()] {
        let mut stage = Stage::of(&scene);
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 0));
        let begins = fastest(&mut stage, 60);
        for after in [1, 2, 3, 6, 10] {
            let mut stage = Stage::of(&scene);
            stage.frames(5);
            stage.actors[0].blow = Some(blow(2, 0));
            stage.frames(after);
            stage.ties.clear();
            let went = fastest(&mut stage, 60);
            assert!(went <= begins, "gone after {after}: {went} m in a tick, and held on to {begins}");
            assert!(!stage.response.is_awake());
        }
    }
}

/// A hand that takes hold while everybody has bodies, though the pose has it short of what it holds.
#[test]
fn a_joint_that_begins_tugs_nobody() {
    for open in [0.002, 0.005, 0.01] {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        stage.ties[0].ends[0].2 += Vec3::Y * open;
        stage.ties[0].is_firm = false;
        assert!(stays(&mut stage, 4).0 < 1e-4);
        stage.ties[0].is_firm = true;
        let (far, turned) = stays(&mut stage, 60);
        assert!(far < 5e-4 && turned < 0.1, "{open} m open: {far} m, {turned}°");
    }
}

/// In a recoil the hand is wherever it is, and is taken from there to where the pose has it.
#[test]
fn nor_does_one_that_begins_in_a_recoil() {
    let mut stage = Stage::of(&handshake(0.7, 1.0));
    stage.ties[0].is_firm = false;
    stage.frames(5);
    stage.actors[0].blow = Some(blow(1, 0));
    let before = goes(&mut stage, 4).0;
    let off = slip(&stage);
    assert!((0.005..0.02).contains(&off), "or this shows nothing: {off} m");
    stage.ties[0].is_firm = true;
    // What's drawn is a tick late.
    let after = goes(&mut stage, 2).0;
    assert!(slip(&stage) > 0.8 * off, "{off} m off, and {} a tick later", slip(&stage));
    assert!(after[1].far < before[1].far + 0.004, "{after:?}");
    stage.frames(12);
    assert!(slip(&stage) < 0.001, "{} m", slip(&stage));
    // Once it's no longer firm nothing holds them together, but both still feel it.
    stage.ties[0].is_firm = false;
    stage.actors[0].blow = Some(blow(1, 0));
    stage.frames(6);
    assert!(slip(&stage) > 0.005, "{} m", slip(&stage));
    stage.frames(60);
    assert!(!stage.response.is_awake());
}

/// Nor does what it was off by go while both stand still in a hitstop: they go on from there as if there had been none.
#[test]
fn a_hand_that_took_hold_waits_out_a_hitstop() {
    let run = |stop: usize| {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        stage.ties[0].is_firm = false;
        stage.frames(5);
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(4);
        stage.ties[0].is_firm = true;
        stage.frames(1);
        stage.actors.iter_mut().for_each(|actor| actor.is_frozen = true);
        stage.frames(stop);
        stage.actors.iter_mut().for_each(|actor| actor.is_frozen = false);
        (0..30)
            .map(|_| {
                stage.frame(TICK);
                [stage.actors[0].drawn, stage.actors[1].drawn]
            })
            .collect::<Vec<_>>()
    };
    let body = people::person(1.0);
    for (tick, (free, held)) in run(0).iter().zip(&run(8)).enumerate() {
        for (free, held) in free.iter().zip(held) {
            let (way, turn) = apart(&body, free, held);
            assert!(way < 0.001 && turn < 0.3, "tick {tick}: {way} m, {turn}°");
        }
    }
}

/// Whoever is held walks off: past what a hand holds it pulls, and once the pose has had it half as far again for over two
/// ticks it lets go. One that only comes near that stays.
#[test]
fn a_grip_out_of_reach_pulls_and_then_lets_go() {
    // How far off its pose that has the first one's hand, by ticks.
    let run = |way: fn(f32) -> f32, ticks: usize| {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        let stood = stage.actors[1].is;
        stage.actors[1].clip = Box::new(move |seconds| {
            let mut pose = stood;
            pose[0].translation.z += way(seconds * 60.0);
            pose
        });
        let mut pulled = Vec::new();
        for _ in 0..ticks {
            stage.actors[0].blow = Some(NOTHING);
            stage.frame(TICK);
            pulled.push(moved(&stage.actors[0], SegmentId::RightHand));
        }
        pulled
    };
    let most = |pulled: &[f32]| pulled.iter().copied().fold(0.0, f32::max);
    // By half a millimetre a tick to 28 mm, and there it stays: 8 mm past what it holds.
    let held = run(|tick| (0.0005 * tick).min(0.028), 90);
    // The joint has the two go at one speed, so while they part the hand trails by a little.
    assert!(most(&held[..36]) < 0.002, "within its reach next to nothing pulls: {held:?}");
    assert!(most(&held[60..]) > 0.004, "past it the hand is pulled: {held:?}");
    // On to 40 mm.
    let gone = run(|tick| (0.0005 * tick).min(0.040), 100);
    assert!(most(&gone[..60]) > 0.004 && most(&gone[90..]) < 0.0015, "it has let go: {gone:?}");
    // Out to 34 mm and back within two ticks, over and over.
    let sways = run(
        |tick| {
            let is_out = tick > 60.0 && tick as u32 % 6 < 2;
            if is_out { 0.034 } else { (0.0005 * tick).min(0.026) }
        },
        120,
    );
    assert!(sways[60..].iter().all(|&pulled| pulled > 0.002), "{:?}", &sways[60..]);
}

/// What holds two together that both stand still as the pose has them, such as hands that are on a wall too.
#[test]
fn hands_that_nothing_moves_may_hold_each_other() {
    let mut stage = Stage::of(&handshake(0.7, 1.0));
    stage.actors.iter_mut().for_each(|actor| actor.led = feet().with(SegmentId::RightHand));
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    for _ in 0..60 {
        stage.frame(TICK);
        assert!(stage.actors.iter().all(|actor| moved(actor, SegmentId::RightHand) < 0.002));
    }
    assert!(!stage.response.is_awake());
}

/// A hitstop holds both as far bent as the blow takes them, and both go on from there.
#[test]
fn hitstop_holds_both() {
    let mut stage = Stage::of(&handshake(0.7, 1.0));
    stage.frames(5);
    stage.actors[0].blow = Some(blow(1, 0));
    stage.actors.iter_mut().for_each(|actor| actor.is_frozen = true);
    // Its two ticks, and one more to have the second drawn.
    stage.frames(3);
    let bent: Vec<Pose> = stage.actors.iter().map(|actor| actor.drawn).collect();
    assert!(stage.actors[1].off().0 > 0.002, "{} m", stage.actors[1].off().0);
    for _ in 0..8 {
        stage.frame(TICK);
        for (actor, bent) in stage.actors.iter().zip(&bent) {
            let (way, turn) = apart(&actor.body, &actor.drawn, bent);
            assert!(way < 1e-5 && turn < 0.01, "{way} m, {turn}°");
        }
    }
    stage.actors.iter_mut().for_each(|actor| actor.is_frozen = false);
    let (went, slipped) = goes(&mut stage, 60);
    assert!(went.iter().all(|went| went.back <= 30) && slipped < 0.003, "{went:?}, {slipped} m");
    assert!(!stage.response.is_awake());
}

/// So does a second blow, though only one of the two is struck: for both it has its own two ticks.
#[test]
fn a_second_blow_in_a_hitstop_bends_both_further() {
    let mut stage = Stage::of(&handshake(0.7, 1.0));
    stage.frames(5);
    stage.actors.iter_mut().for_each(|actor| actor.is_frozen = true);
    let mut bent = || {
        stage.actors[0].blow = Some(blow(1, 0));
        stage.frames(6);
        stage.actors[1].off().0
    };
    let (once, twice) = (bent(), bent());
    assert!(once > 0.002 && twice > 1.5 * once, "{once} m, then {twice}");
}

/// From one to the next, in whatever order the holds are told: in a ring all six feel it, less the farther they are, and all come
/// to rest together.
#[test]
fn a_blow_goes_round_a_ring() {
    for is_other_order in [false, true] {
        goes_round(is_other_order);
    }
}

fn goes_round(is_other_order: bool) {
    let mut stage = Stage::of(&people::ring_of_six());
    if is_other_order {
        stage.ties.reverse();
    }
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    let (went, slipped) = goes(&mut stage, 60);
    let far = |at: usize| went[at].far;
    assert!(far(0) > far(1) && far(0) > far(5) && far(1) > far(2) && far(5) > far(4), "{went:?}");
    // The one across is reached from both sides.
    assert!(went.iter().all(|went| went.far > 1e-4), "{went:?}");
    assert!(slipped < 0.006, "{slipped} m");
    assert!(!stage.response.is_awake());
}

/// A hand on itself, on its own forearm or on a chest through the shoulder blade is nothing that a joint could hold, or holds
/// already.
#[test]
fn whoever_holds_a_part_of_their_own_is_drawn() {
    let run = |ends: &[[SegmentId; 2]]| {
        let mut stage = Stage::of(&handshake(0.7, 1.0));
        let actor = &stage.actors[0];
        let model = Body::in_model(&actor.is);
        for (number, [held, hand]) in (1..).zip(ends) {
            // Where the hand is.
            let at = model[hand.index()].translation;
            let key = sapphire_contact::ContactKey {
                contact: sapphire_contact::ContactId::new(number).expect("a number"),
                ..stage.ties[0].key
            };
            let held = (actor.key, *held, model[held.index()].inverse().point(at));
            let ends = [held, (actor.key, *hand, Vec3::ZERO)];
            stage.ties.push(Tie { key, ends, tolerance: 0.02, is_firm: true });
        }
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 0));
        let (went, slipped) = goes(&mut stage, 60);
        (went[0], slipped)
    };
    use SegmentId::*;
    let (alone, _) = run(&[]);
    let (went, slipped) = run(&[[LeftHand; 2], [LeftForearm, LeftHand], [Chest, LeftClavicle]]);
    assert!((went.far - alone.far).abs() < 0.002 && went.back <= BACK[2], "{went:?}, and {alone:?}");
    assert!(slipped < 0.004, "{slipped} m");
}

/// However many hands are between, and in whatever order they're told.
#[test]
fn a_blow_goes_down_a_row() {
    for is_other_order in [false, true] {
        let mut stage = Stage::of(&people::row(4));
        if is_other_order {
            stage.ties.reverse();
        }
        stage.frames(5);
        stage.actors[0].blow = Some(blow(2, 0));
        let (went, _) = goes(&mut stage, 60);
        assert!(went.iter().all(|went| went.far > 1e-4), "{is_other_order}: {went:?}");
    }
}

/// People in each other any way that a caller's mistake could have them: every tick has room, all is a pose, and it ends.
#[test]
fn a_heap_of_six_has_room_and_ends() {
    let mut dice = people::Dice(7);
    for (wide, bent) in [(0.6, 0.3), (0.4, 0.3), (0.2, 0.3), (0.1, 0.6)] {
        for run in 0..4 {
            let mut stage = Stage::of(&people::heap(&mut dice, 6, wide, bent));
            stage.frames(3);
            for (at, actor) in stage.actors.iter_mut().enumerate() {
                actor.blow = Some(blow(2, (at + run) % 3));
            }
            stage.frames(2);
            // A tick without room would have nothing drawn of it.
            assert!(stage.actors.iter().all(|actor| actor.off().0 > 0.01), "{wide} m, run {run}");
            for _ in 0..75 {
                stage.frame(TICK);
                let is_whole = |frame: &Frame| frame.translation.is_finite() && frame.rotation.is_finite();
                assert!(stage.actors.iter().all(|actor| actor.drawn.iter().all(is_whole)));
                assert!(stage.actors.iter().all(|actor| actor.off().0 < 0.12), "{wide} m, run {run}");
            }
            assert!(!stage.response.is_awake(), "{wide} m, run {run}");
        }
    }
}

/// Whoever finds no place in it stands as their pose has them, and the others recoil as ever.
#[test]
fn more_people_than_there_is_room_for() {
    let mut dice = people::Dice(3);
    let scene = people::heap(&mut dice, 6, 0.2, 0.3);
    let mut stage = Stage::of(&scene);
    // Room for two, of whom there are six: four have no place in it.
    stage.response = sapphire_response::Response::new(2).expect("a solver");
    stage.actors.iter_mut().for_each(|actor| actor.blow = Some(blow(2, 0)));
    let mut most = [0.0_f32; 6];
    for _ in 0..80 {
        stage.frame(TICK);
        most = std::array::from_fn(|slot| most[slot].max(stage.actors[slot].off().0));
    }
    assert!(!stage.response.is_awake());
    assert!(most[..2].iter().all(|&off| off > 0.02) && most[2..] == [0.0; 4], "{most:?} m off");
}

/// The bits don't hang on what the response did before, nor on how the contacts are ordered that don't hold yet.
#[test]
fn two_holds_have_the_same_bits() {
    let run = |response: Option<sapphire_response::Response>| {
        let mut stage = embrace(0.004);
        if let Some(mut response) = response {
            response.clear();
            stage.response = response;
        }
        stage.frames(5);
        stage.actors[1].blow = Some(blow(2, 2));
        stage.frames(10);
        stage.actors[0].blow = Some(blow(1, 1));
        stage.frames(20);
        stage
    };
    let first = run(None);
    let ticks = first.ticks.clone();
    let drawn = first.actors.iter().map(|actor| actor.drawn).collect::<Vec<_>>();
    let again = run(Some(first.response));
    assert!(ticks == again.ticks);
    assert!(again.actors.iter().zip(&drawn).all(|(actor, drawn)| actor.drawn == *drawn));
}

/// A blow into a trunk that a hand lies on, while the holder's own trunk, head and legs are somebody else's: only their arms give
/// way.
#[test]
fn whose_trunk_is_led_gives_way_in_the_arms_alone() {
    let mut stage = Stage::of(&handshake(0.7, 1.0));
    let arms = [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand];
    stage.actors[1].led =
        SegmentId::ALL.iter().filter(|id| !arms.contains(id)).fold(Segments::NONE, |led, &id| led.with(id));
    stage.frames(5);
    stage.actors[0].blow = Some(blow(2, 0));
    let (went, slipped) = goes(&mut stage, 60);
    assert!(went[1].trunk < 1e-5 && went[1].far > 0.005 && slipped < 0.003, "{went:?}, {slipped} m");
    assert!(!stage.response.is_awake());
}
