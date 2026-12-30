//! A solve goes on from where the last one left each member.

use sapphire_body::Body;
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
        let mut before = scene.clone();
        here.tick(&mut before, iterations);
        let mut stays = Scene { starts: before.starts, ..playing(&scene, 1) };
        let mut moves = elsewhere(&stays, far);
        let reports = [here.tick(&mut stays, iterations), there.tick(&mut moves, iterations)];
        assert_eq!(reports[0].iterations, reports[1].iterations, "{name}");
        for m in 0..scene.targets.len() {
            let added = [&here, &there].map(|b| Pose::try_from(b.out.offsets(m)).expect("a frame a segment"));
            let off = apart(&added[0], &added[1]);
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
    for _ in 0..120 {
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
    assert!(gave_up >= 10, "only {gave_up} gave up, so nothing is shown");
    assert!(apart * 10 >= gave_up * 8, "{apart} of {gave_up}");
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
