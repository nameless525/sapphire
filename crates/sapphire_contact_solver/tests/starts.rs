//! A solve goes on from where the last one left each member.

use std::f32::consts::PI;

use sapphire_body::{Body, BodyProxy, ProxyId, SegmentId};
use sapphire_contact::{ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start,
    Unsolved, solve,
};
use sapphire_math::Vec3;

mod common;
use common::*;

/// `scene` moved by `by`, with all there is in it.
fn elsewhere(scene: &Scene, by: Vec3) -> Scene {
    let mut scene = scene.clone();
    for target in &mut scene.targets {
        target[0].translation += by;
    }
    for goal in &mut scene.goals {
        for end in &mut goal.ends {
            if let Site::At(place) = end {
                place.point += by;
            }
        }
    }
    for obstacle in &mut scene.obstacles {
        obstacle.at.translation += by;
    }
    scene
}

/// The farthest that a place is from itself in another answer, in metres.
fn farthest(one: &[Pose], other: &[Pose]) -> f32 {
    one.iter().zip(other).map(|(a, b)| apart(a, b)).fold(0.0, f32::max)
}

/// `scene` without `member` and what they have to do with.
fn without(scene: &Scene, member: u8) -> Scene {
    let mut scene = scene.clone();
    scene.targets.remove(member.into());
    scene.free.remove(member.into());
    if !scene.starts.is_empty() {
        scene.starts.remove(member.into());
    }
    let on = |site: &Site| if let Site::On { member, .. } = site { Some(*member) } else { None };
    scene.goals.retain(|goal| goal.ends.iter().all(|site| on(site) != Some(member)));
    for site in scene.goals.iter_mut().flat_map(|goal| &mut goal.ends) {
        if let Site::On { member: other, .. } = site {
            *other -= u8::from(*other > member);
        }
    }
    scene
}

/// The holds that have one answer only, wherever a solve begins.
fn with_one_answer() -> Vec<(&'static str, u8, Scene)> {
    let one = ["a handshake", "a handshake at half weight", "a handshake out of reach"];
    let more = ["one alone on low ground", "two back to back"];
    let mut cases = cases();
    cases.retain(|(name, ..)| one.contains(name) || more.contains(name));
    assert_eq!(cases.len(), 5);
    cases
}

/// With clips playing, a tick that goes on ends where 200 iterations from the clips do, and takes fewer.
#[test]
fn a_tick_goes_on_to_where_a_solve_from_the_clips_ends() {
    for (name, iterations, scene) in with_one_answer() {
        let (mut bench, mut fresh) = (Bench::new(), Bench::new());
        let mut starts = Vec::new();
        let (mut took, mut cold) = (0, 0);
        for tick in 0..40 {
            let mut now = Scene { starts, ..playing(&scene, tick) };
            let report = bench.tick(&mut now, iterations);
            starts = std::mem::take(&mut now.starts);
            let whole = fresh.solve(&now, 200);
            assert!(whole.settled, "{name}: {whole:?}");
            if tick > 4 {
                (took, cold) = (took + u32::from(report.iterations), cold + u32::from(whole.iterations));
                let off = farthest(&bench.poses(&now), &fresh.poses(&now));
                assert!(off < 2e-3, "{name}, tick {tick}: {off} m off");
            }
        }
        assert!(took * 10 < cold * 9, "{name}: {took} iterations, and {cold} from the clips");
    }
}

/// While nothing moves, neither does the pose. Without the last step one hand reached for another to and fro forever.
#[test]
fn a_hold_that_stands_still_stays_still() {
    for (name, iterations, mut scene) in cases() {
        let mut bench = Bench::new();
        // Seven who hold one stand in a second place first, and leave it after 30 to 40 ticks.
        for _ in 0..60 {
            bench.tick(&mut scene, iterations);
        }
        for tick in 0..30 {
            let before = bench.poses(&scene);
            bench.tick(&mut scene, iterations);
            let moved = farthest(&before, &bench.poses(&scene));
            assert!(moved < 5e-5, "{name}, tick {tick}: {moved} m");
        }
    }
}

/// A start holds what a solve added to the target. So the group's origin may move between two ticks, and nobody tells it.
#[test]
fn a_start_is_the_same_wherever_the_origin_is() {
    let far = Vec3::new(40.0, -3.0, 25.0);
    for (name, iterations, scene) in cases() {
        let (mut here, mut there) = (Bench::new(), Bench::new());
        // Somebody who hasn't come to rest yet makes more of a last digit than the next step does.
        let mut before = scene.clone();
        for _ in 0..5 {
            here.tick(&mut before, iterations);
        }
        let mut stays = Scene { starts: before.starts, ..playing(&scene, 1) };
        let mut moves = elsewhere(&stays, far);
        let reports = [here.tick(&mut stays, iterations), there.tick(&mut moves, iterations)];
        assert_eq!(reports[0].iterations, reports[1].iterations, "{name}");
        for m in 0..scene.targets.len() {
            let mut moved = there.pose(m);
            moved[0].translation -= far;
            let off = apart(&here.pose(m), &moved);
            assert!(off < 5e-5, "{name}, member {m}: {off} m");
        }
    }
}

/// A start is laid on whatever target comes, so where a hold has one answer only, whoever was moved comes to it: a step
/// aside is made up for in three ticks, a reach over five metres in 25, and the way back in seven. With more than one
/// answer they may stay in a dearer one, so a caller leaves their start out ([`Member::start`]).
#[test]
fn whoever_is_moved_far_comes_to_the_only_answer() {
    for (name, iterations, scene) in with_one_answer() {
        let mut bench = Bench::new();
        let mut now = scene.clone();
        for _ in 0..10 {
            bench.tick(&mut now, iterations);
        }
        let (aside, away) = (Vec3::new(0.3, 0.0, 0.1), Vec3::new(0.0, 0.0, 5.0));
        for (by, ticks) in [(aside, 3), (away, 25), (-away, 7)] {
            // The last of them, and what their feet stand on.
            let one = now.targets.len() - 1;
            now.targets[one][0].translation += by;
            for goal in &mut now.goals {
                if let [Site::On { member, .. }, Site::At(place)] = &mut goal.ends
                    && usize::from(*member) == one
                {
                    place.point += by;
                }
            }
            for tick in 0..ticks {
                let report = bench.tick(&mut now, iterations);
                assert!(report.gave_up == 0, "{name}, tick {tick}: {report:?}");
                // The way back begins with arms stretched out through what's near by now, and takes three ticks to
                // get them out: 43 mm deep at most.
                assert!(report.deepest < 1e-3 || by == -away && tick < 3, "{name}, tick {tick}: {report:?}");
            }
            let poses = bench.poses(&now);
            let fresh = Scene { starts: Vec::new(), ..now.clone() };
            // Hands that are asked five metres away come to rest slowly: from the clips it takes a little over 200 steps.
            assert!(bench.solve(&fresh, u8::MAX).settled, "{name}");
            let off = farthest(&poses, &bench.poses(&fresh));
            assert!(off < 2e-3, "{name} moved by {by}: {off} m off");
        }
    }
}

/// Once the last contact with somebody is let go, the others don't notice that they leave. Their own starts fit them,
/// whatever number they have now.
#[test]
fn who_stays_stays_still_when_another_leaves() {
    for (name, iterations, scene) in
        [("a ring of six", 4, ring_of_six()), ("five hold one", 4, five_hold_one())]
    {
        for gone in 1..scene.targets.len() as u8 {
            let mut now = scene.clone();
            for goal in &mut now.goals {
                let of = |site: &Site| matches!(site, Site::On { member, .. } if *member == gone);
                if goal.kind != ContactKind::Support && goal.ends.iter().any(of) {
                    goal.weight = ContactLoad::ZERO;
                }
            }
            let mut bench = Bench::new();
            for _ in 0..60 {
                bench.tick(&mut now, iterations);
            }
            let mut before = bench.poses(&now);
            before.remove(gone.into());
            let mut left = without(&now, gone);
            bench.tick(&mut left, iterations);
            let moved = farthest(&before, &bench.poses(&left));
            assert!(moved < 5e-4, "{name}, {gone} leaves: {moved} m");
        }
    }
}

/// Whoever comes in has no start. They begin at their clip, and those who are there go on.
#[test]
fn whoever_joins_begins_at_their_clip() {
    let mut scene = leaning();
    let mut bench = Bench::new();
    for _ in 0..20 {
        bench.tick(&mut scene, 8);
    }
    let before = bench.poses(&scene);
    // Before the two on the list, and out of their way. Their arms hang straight, and one hand is asked for.
    let mut three = Scene::standing(&[(1.0, 0.0, 0.0)]);
    three.targets.extend(&scene.targets);
    three.free.extend(&scene.free);
    three.starts = [None].into_iter().chain(scene.starts).collect();
    for goal in &scene.goals {
        let ends = goal.ends.map(|site| match site {
            Site::On { member, segment, place } => Site::On { member: member + 1, segment, place },
            Site::At(_) => site,
        });
        three.add(Goal { ends, ..*goal });
    }
    let palm = on(0, 1.0, "palm", Right);
    let Place { point, normal, tangent } = whereabouts(&three.targets, &palm);
    let there = Place { point: point + Vec3::new(-0.05, 0.25, 0.1), normal, tangent };
    let hand = three.add(goal(ContactKind::Grip, [palm, Site::At(there)]));
    let report = bench.tick(&mut three, 8);
    assert!(bench.gap(&three, hand) < 1e-3, "{report:?}");
    let moved = farthest(&before, &bench.poses(&three)[1..]);
    assert!(moved < 5e-4, "the two who were there moved by {moved} m");
}

/// A mesh that was swapped is somebody else, even on the same skeleton.
#[test]
fn a_start_of_another_body_is_refused() {
    let mut scene = handshake(0.75, 1.0);
    let mut bench = Bench::new();
    bench.tick(&mut scene, 8);
    let report = bench.solve(&scene, 8);
    let last = bits(&scene, &bench, &report);
    let same: Body = scene.body.clone();
    let swapped = Scene { body: person(1.01), ..scene.clone() };
    let refused = swapped.problem(8, |problem| solve(problem, &mut bench.scratch, &mut bench.out));
    assert_eq!(refused, Err(Unsolved::Mismatched));
    let again = Scene { body: same, ..scene.clone() };
    let report = bench.solve(&again, 8);
    assert_eq!(bits(&again, &bench, &report), last, "it's of a body, and not of where that is");
    let bare = Scene { starts: vec![None; 2], ..swapped };
    assert!(bench.solve(&bare, 8).settled, "without a start it's a body like any other");
}

/// The step that a solve gives up in comes from no solution. It's in the answer only if it leaves nobody deeper in anybody.
#[test]
fn giving_up_leaves_nobody_deeper() {
    let (mut gave_up, mut deeper) = (0, 0);
    let mut dice = Dice(5);
    let mut bench = Bench::new();
    for _ in 0..600 {
        let scene = heap(&mut dice, 2, 0.2, 0.3);
        let last = bench.solve(&scene, 8);
        if last.gave_up != 0 {
            let poses = bench.poses(&scene);
            let before = bench.solve(&scene, last.iterations - 1);
            // With fewer steps it may take fewer rounds, and can give up before.
            if before.gave_up != 0 {
                continue;
            }
            gave_up += 1;
            assert!(last.deepest <= before.deepest, "{last:?} after {before:?}");
            deeper += usize::from(farthest(&poses, &bench.poses(&scene)) == 0.0);
        }
    }
    assert!(gave_up >= 10 && deeper >= 3, "{gave_up} gave up, and {deeper} of the steps weren't taken");
}

/// People who stand in each other can take more rounds than a solve has. The next goes on from there, and most are apart
/// after a few.
#[test]
fn a_solve_goes_on_after_one_that_gave_up() {
    let (mut gave_up, mut apart) = (0, 0);
    let mut dice = Dice(5);
    let mut bench = Bench::new();
    // One in eight gives up, and of a dozen alone the share says little.
    for _ in 0..2400 {
        let mut scene = heap(&mut dice, 2, 0.2, 0.3);
        if bench.tick(&mut scene, 8).gave_up == 0 {
            continue;
        }
        gave_up += 1;
        for _ in 0..10 {
            let report = bench.tick(&mut scene, 8);
            if report.gave_up == 0 && report.deepest < 0.01 {
                apart += 1;
                break;
            }
        }
    }
    assert!(gave_up >= 200, "only {gave_up} gave up, so nothing is shown");
    assert!(apart * 4 >= gave_up * 3, "{apart} of {gave_up}");
}

/// What nobody asks for any more goes back to its clip, though nothing is left to solve for.
#[test]
fn whoever_lets_go_is_back_at_their_clip() {
    for (name, iterations, scene) in cases() {
        let mut bench = Bench::new();
        let mut now = scene.clone();
        bench.tick(&mut now, iterations);
        now.goals.clear();
        now.obstacles.clear();
        now.keep_out = false;
        for _ in 0..2 {
            bench.tick(&mut now, iterations);
        }
        let off = farthest(&now.targets, &bench.poses(&now));
        assert!(off < 1e-5, "{name}: {off} m");
    }
}

/// The same ticks give the same bytes, whatever the scratch has solved before and in whatever order the goals come.
#[test]
fn the_same_ticks_give_the_same_bytes() {
    for (name, iterations, scene) in cases() {
        let mut answers = Vec::new();
        for dirty in [false, true] {
            let mut bench = Bench::new();
            let mut now = scene.clone();
            let mut bytes = Vec::new();
            for tick in 0..6 {
                if dirty {
                    bench.solve(&heap(&mut Dice(3 + tick), 3, 0.2, 0.3), 2);
                }
                now = Scene { starts: now.starts, ..playing(&scene, tick as usize) };
                let report = bench.tick(&mut now, iterations);
                bytes.extend(bits(&now, &bench, &report));
            }
            answers.push(bytes);
        }
        assert!(answers[0] == answers[1], "{name}");
    }
}

/// How far anything of anybody has gone at most between two answers of one problem: a capsule's end, with its skin.
fn went(scene: &Scene, from: &[Pose], to: &[Pose]) -> f32 {
    let ends = |pose: &Pose| {
        let segments = Body::in_model(pose);
        let of = |capsule: &BodyProxy| {
            [capsule.a, capsule.b].map(|end| segments[capsule.segment.index()].point(Vec3::from_array(end)))
        };
        ProxyId::ALL.iter().flat_map(|&id| of(scene.body.proxy(id))).collect::<Vec<_>>()
    };
    let ways = from.iter().zip(to).flat_map(|(from, to)| ends(from).into_iter().zip(ends(to)));
    ways.map(|(from, to)| from.distance(to)).fold(0.0, f32::max)
}

/// With a pace nobody goes farther in a solve than that, by every way there, and they come to the same hold in the end.
/// `held_back` says who is still on their way.
#[test]
fn nobody_goes_farther_in_a_solve_than_they_may() {
    let mut bench = Bench::new();
    for (name, iterations, scene) in with_one_answer() {
        bench.solve(&scene, 200);
        let wanted = bench.poses(&scene);
        for pace in [0.02, 0.05] {
            let mut now = Scene { pace: Some(pace), ..scene.clone() };
            let mut before = now.targets.clone();
            let mut solves = 0;
            loop {
                let report = bench.tick(&mut now, iterations);
                let poses = bench.poses(&now);
                let way = went(&now, &before, &poses);
                assert!(way < pace * 1.01, "{name}: {way} m in a solve, with {pace}");
                before = poses;
                solves += 1;
                assert!(solves < 150, "{name} with {pace}: {report:?}");
                if report.held_back == 0 && report.settled {
                    break;
                }
                assert!(!report.settled || report.held_back == 0, "{name}: {report:?}");
            }
            let off = farthest(&wanted, &before);
            assert!(off < 2e-3, "{name} with {pace}: {off} m from where it ends in one go, after {solves}");
        }
    }
}

/// Two hold hands while their clips play, and somebody comes to stand in one of them who can only get out at a pace. Whoever
/// has gone as far as they may stops the others too, but not so that hands open: those are closed first. Without that they
/// open by more than 3 cm in 17 of these 40, and with it in 3, where the third is hemmed in and finds no way out. No joint
/// pays for it: with planted soles closed first too, one is over a degree past its limit in 184 ticks, by 20° at most. It's
/// 51 and 10° without any order, and 12 and 4° with it.
#[test]
fn a_pace_seldom_opens_a_hand_that_holds() {
    const PACE: f32 = 0.05;
    let mut bench = Bench::new();
    let pair = [(0.0, 0.0, 0.0), (0.75, 0.0, 0.0)];
    let mut dice = Dice(5);
    let (mut stopped, mut wide, mut bent, mut most_bent) = (0, 0, 0, 0.0_f32);
    for _ in 0..40 {
        let third = (0.3 * dice.next(), 0.3 * dice.next(), PI * dice.next());
        let mut scene = Scene::standing(&pair);
        let mut hands = scene.grip((0, "palm", Left), (1, "palm", Right));
        let (mut widest, mut fastest) = (0.0_f32, 0.0_f32);
        for tick in 0..80 {
            if tick == 40 {
                let starts = std::mem::take(&mut scene.starts);
                scene = Scene::standing(&[pair[0], pair[1], third]);
                hands = scene.grip((0, "palm", Left), (1, "palm", Right));
                scene.starts = starts.into_iter().chain([None]).collect();
            }
            scene.pace = Some(PACE);
            let mut now = playing(&scene, tick);
            // Without a step they stand where the last tick left them against their clips.
            bench.solve(&now, 0);
            let before = bench.poses(&now);
            let report = bench.tick(&mut now, 8);
            if tick >= 40 {
                stopped += usize::from(report.held_back != 0);
                widest = widest.max(bench.gap(&now, hands));
                bent += usize::from(report.past_limit > 0.02);
                most_bent = most_bent.max(report.past_limit);
                fastest = fastest.max(went(&now, &before, &bench.poses(&now)));
            }
            scene.starts = now.starts;
        }
        wide += usize::from(widest > 0.03);
        assert!(fastest < PACE * 1.01, "{third:?}: {fastest} m in a solve");
    }
    assert!(stopped > 300, "the pace stopped them in {stopped} solves only");
    assert!(wide < 5, "hands came open in {wide} of 40");
    assert!(bent < 30 && most_bent < 0.12, "over 1° past a limit in {bent} ticks, by {most_bent} at most");
}

/// A step in order takes up limits that are broken, and with a matrix that's full already they have to go without.
#[test]
fn a_step_in_order_keeps_to_its_room() {
    let mut dice = Dice(5);
    let pair = [(0.0, 0.0, 0.0), (0.75, 0.0, 0.0)];
    let mut full = 0;
    for run in 0..160 {
        let third = (0.3 * dice.next(), 0.3 * dice.next(), PI * dice.next());
        let mut scene = Scene::standing(&[pair[0], pair[1], third]);
        scene.grip((0, "palm", Left), (1, "palm", Right));
        scene.pace = Some(0.05);
        let mut bench = Bench::with(Room { numbers: 480 + 5 * run, ..Room::EIGHT });
        for tick in 0..20 {
            let mut now = playing(&scene, tick);
            full += usize::from(bench.tick(&mut now, 8).left_out > 0);
            scene.starts = now.starts;
        }
    }
    assert!(full > 200, "only {full} matrices were too small");
}

/// The first step of a solve often goes farther than its answer is. That ends nothing: with a pace a twentieth longer
/// than the way to the answer it's reached at once. Whoever's foot looks for low ground swings out farther on their way.
#[test]
fn a_step_that_goes_too_far_is_made_good() {
    let mut bench = Bench::new();
    for (name, _, scene) in with_one_answer() {
        bench.solve(&scene, 100);
        let wanted = bench.poses(&scene);
        let way = went(&scene, &scene.targets, &wanted);
        let more = if name == "one alone on low ground" { 1.3 } else { 1.05 };
        let report = bench.solve(&Scene { pace: Some(more * way), ..scene.clone() }, 100);
        let off = farthest(&wanted, &bench.poses(&scene));
        assert!(report.held_back == 0 && off < 2e-3, "{name}: {off} m off, {way} m away, {report:?}");
    }
}

/// A blow throws an arm that somebody holds, and it's drawn exactly there. Whoever holds it is there in the same solve, with a
/// third's hand on their shoulder that may go no faster than ever. Then the arm is free again: it begins at its clip, all
/// else goes on from where it was, and they're together again at a pace.
#[test]
fn a_hand_follows_a_struck_arm_at_once_and_that_comes_back_at_a_pace() {
    const PACE: f32 = 0.05;
    let arm = [SegmentId::RightUpperArm, SegmentId::RightForearm, SegmentId::RightHand];
    let mut bench = Bench::new();
    let mut now = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.7, PI), (0.6, 0.0, 0.0)]);
    let holds = now.grip((0, "palm", Right), (1, "palm", Right));
    now.grip((2, "palm", Right), (0, "shoulder", Left));
    now.pace = Some(PACE);
    for _ in 0..40 {
        bench.tick(&mut now, 8);
    }
    assert!(bench.widest(&now) < 1e-3, "all is held: {}", bench.widest(&now));
    let held = bench.poses(&now);
    let clips = now.targets.clone();

    // Where the hold has the arm, and thrown aside from there.
    for id in arm {
        now.targets[1][id.index()] = held[1][id.index()];
        now.free[1] = now.free[1].holding(id);
    }
    turn(&mut now.targets[1], SegmentId::RightUpperArm, Vec3::Z, 0.9);
    now.at_once = 0b11;
    let report = bench.tick(&mut now, 8);
    let struck = bench.poses(&now);
    let hand = |poses: &[Pose], scene: &Scene| whereabouts(poses, &scene.goals[holds].ends[0]).point;
    let thrown = hand(&held, &now).distance(hand(&struck, &now));
    assert!(thrown > 2.0 * PACE, "the hand went {thrown} m");
    assert!(bench.gap(&now, holds) < 2e-3, "{} m off, {report:?}", bench.gap(&now, holds));
    let one = |poses: &[Pose], m: usize| [poses[m]];
    let third = went(&now, &one(&held, 2), &one(&struck, 2));
    assert!(third < PACE * 1.01, "the third went {third} m");

    // Its joints have no start, and all others have.
    (now.targets, now.at_once) = (clips, 0);
    now.free[1] = Free::ALL;
    now.goals[holds].weight = ContactLoad::ZERO;
    bench.solve(&now, 0);
    let begins = bench.poses(&now);
    for id in SegmentId::ALL {
        let [from, clip] = [&begins, &now.targets].map(|poses| poses[1][id.index()].rotation);
        let off = between(from, clip);
        assert!(!arm.contains(id) || off < 1e-5, "{id:?} begins {off} from its clip");
    }
    assert!(begins[1][0].translation.distance(now.targets[1][0].translation) > 1e-3, "the root goes on");
    now.goals[holds].weight = ContactLoad::FULL;
    let mut before = begins;
    for tick in 0..30 {
        bench.tick(&mut now, 8);
        let poses = bench.poses(&now);
        let way = went(&now, &before, &poses);
        assert!(way < PACE * 1.01, "{way} m in tick {tick}");
        before = poses;
    }
    assert!(bench.gap(&now, holds) < 1e-3, "{} m off in the end", bench.gap(&now, holds));
}

/// What the clip does itself isn't held back by it.
#[test]
fn a_pace_lets_the_clips_go_where_they_go() {
    let mut bench = Bench::new();
    let mut now = Scene { pace: Some(0.01), ..Scene::standing(&[(0.0, 0.0, 0.0)]) };
    bench.tick(&mut now, 4);
    now = elsewhere(&now, Vec3::new(0.0, 0.0, 0.3));
    let report = bench.tick(&mut now, 4);
    let off = farthest(&now.targets, &bench.poses(&now));
    assert!(report.settled && report.held_back == 0 && off < 1e-3, "{off} m: {report:?}");
}
