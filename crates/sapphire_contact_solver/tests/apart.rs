//! Bodies keep out of each other and of themselves, by a measure that isn't the solver's: a search over both capsules.

use std::f32::consts::PI;

use sapphire_body::{Body, ProxyId, SegmentId};
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_contact_solver::{
    Free, Goal, Member, Obstacle, Place, Problem, Report, Room, Scratch, Site, Solid, Solution, Start,
    Unsolved, solve,
};
use sapphire_math::Vec3;
use sapphire_math::det::quat_rotate;

mod common;
use common::*;

/// A capsule where a pose has it: its ends and its radii there.
type Capsule = ([Vec3; 2], [f32; 2]);

fn capsules(scene: &Scene, pose: &Pose) -> Vec<(ProxyId, Capsule)> {
    let model = Body::in_model(pose);
    let place = |&id: &ProxyId| {
        let proxy = scene.body.proxy(id);
        let frame = model[id.segment().index()];
        let ends = [proxy.a, proxy.b].map(|end| frame.translation + frame.rotation * Vec3::from_array(end));
        (id, (ends, [proxy.radius_a, proxy.radius_b]))
    };
    ProxyId::ALL.iter().map(place).collect()
}

/// How far two are off each other, below zero where they overlap, within a hundredth of a millimetre.
fn gap(a: &Capsule, b: &Capsule) -> f32 {
    let least = |of: &dyn Fn(f32) -> f32| {
        let [mut low, mut high] = [0.0f32, 1.0];
        for _ in 0..40 {
            let [x, y] = [low + (high - low) * 0.382, low + (high - low) * 0.618];
            if of(x) < of(y) { high = y } else { low = x }
        }
        of((low + high) * 0.5)
    };
    let ball = |c: &Capsule, at: f32| (c.0[0].lerp(c.0[1], at), c.1[0] + (c.1[1] - c.1[0]) * at);
    least(&|s| {
        let (at, radius) = ball(a, s);
        least(&|t| {
            let (other, thick) = ball(b, t);
            at.distance(other) - radius - thick
        })
    })
}

fn is_hand(id: ProxyId) -> bool {
    matches!(id, ProxyId::LeftHand | ProxyId::RightHand)
}

/// How deep any two members are in each other, but for hands and for what a contact joins.
fn deepest(scene: &Scene, poses: &[Pose]) -> f32 {
    let bodies: Vec<_> = poses.iter().map(|pose| capsules(scene, pose)).collect();
    let on = |site| if let Site::On { segment, .. } = site { segment } else { SegmentId::Pelvis };
    let joined: Vec<_> = scene.goals.iter().map(|goal| goal.ends.map(on)).collect();
    let mut deepest = 0.0f32;
    for (m, one) in bodies.iter().enumerate() {
        for (a, x) in one {
            for (b, y) in bodies[m + 1..].iter().flatten() {
                if !is_hand(*a) && !is_hand(*b) && !joined.contains(&[a.segment(), b.segment()]) {
                    deepest = deepest.max(-gap(x, y));
                }
            }
        }
    }
    deepest
}

/// Two face to face and chest to chest, who each lay both palms on the other's back, with their arms open for it.
fn hug() -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.32, PI)]);
    // One arm of each over the other's and one under, as people do.
    for target in &mut scene.targets {
        for (upper, forearm, side, up) in [
            (SegmentId::LeftUpperArm, SegmentId::LeftForearm, 1.0, 1.75),
            (SegmentId::RightUpperArm, SegmentId::RightForearm, -1.0, 1.0),
        ] {
            turn(target, upper, Vec3::NEG_X, up);
            turn(target, upper, Vec3::Y, 0.6 * side);
            turn(target, forearm, Vec3::NEG_X, 0.3);
        }
    }
    for (member, other) in [(0, 1), (1, 0)] {
        for side in [Left, Right] {
            let ends = [on(member, 1.0, "palm", side), on(other, 1.0, "shoulder blade", side)];
            scene.add(Goal { slide: 0.05, ..goal(ContactKind::Touch, ends) });
        }
    }
    scene
}

/// Nobody is in anybody in any case, once it has settled, and the report says so as the search does.
#[test]
fn nobody_is_in_anybody() {
    let mut bench = Bench::new();
    for (name, _, scene) in cases().into_iter().chain([("a hug", 8, hug())]) {
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.deepest < 2e-3, "{name}: {report:?}");
        let deep = deepest(&scene, &bench.poses(&scene));
        assert!(deep < 2e-3, "{name}: {deep} m deep, {report:?}");
    }
}

/// Arms go round a back and not through it, which without the pairs they do.
#[test]
fn a_hug_goes_round() {
    let (mut bench, mut scene) = (Bench::new(), hug());
    bench.solve(&scene, 200);
    let round = bench.widest(&scene);
    assert!(deepest(&scene, &bench.poses(&scene)) < 2e-3 && round < 0.03, "{round}");
    scene.keep_out = false;
    let report = bench.solve(&scene, 200);
    assert!(deepest(&scene, &bench.poses(&scene)) > 0.03 && report.deepest == 0.0, "{report:?}");
}

/// A list with room for fewer pairs goes less far and is made more often. It leaves none out, and the pose is the same.
#[test]
fn a_short_list_does_as_well() {
    let scene = five_hold_one();
    let [mut long, mut short] = [6000, 500].map(|pairs| Bench::with(Room { pairs, ..Room::EIGHT }));
    let ended = [&mut long, &mut short].map(|bench| bench.solve(&scene, 200));
    assert!(ended.iter().all(|report| report.settled && report.left_out == 0), "{ended:?}");
    for (a, b) in long.poses(&scene).iter().zip(&short.poses(&scene)) {
        let off = apart(a, b);
        assert!(off < 1e-3, "{off} m");
    }
}

/// Whether two lines pass through each other on their straight way from where they were, `[before, after]`, to where they
/// are: whether one is on the other's other side after, and the two met between their ends.
fn pass(a: [[Vec3; 2]; 2], b: [[Vec3; 2]; 2]) -> bool {
    let at = |line: [[Vec3; 2]; 2], t: f32| [0, 1].map(|end| line[0][end].lerp(line[1][end], t));
    let mut last: Option<(Vec3, f32)> = None;
    for step in 0..=20 {
        let ([a, a_end], [b, b_end]) = (at(a, step as f32 / 20.0), at(b, step as f32 / 20.0));
        let (u, v, w) = (a_end - a, b_end - b, b - a);
        let mut square = u.cross(v);
        if last.is_some_and(|(before, _)| before.dot(square) < 0.0) {
            square = -square;
        }
        let long = u.cross(v).dot(square).abs().max(1e-12);
        let shares = [w.cross(v).dot(u.cross(v)) / long, w.cross(u).dot(u.cross(v)) / long];
        let side = w.dot(square);
        if last.is_some_and(|(_, before)| before * side < 0.0)
            && shares.iter().all(|share| (0.0..=1.0).contains(share))
        {
            return true;
        }
        last = Some((square, side));
    }
    false
}

/// Four steps of `scene`: whether they say that one took something through, how many left something out, and the first
/// two limbs, but for hands, that go through each other without a word.
fn go_through(bench: &mut Bench, scene: &Scene) -> (bool, usize, Option<String>) {
    let clips: Vec<_> = scene.targets.iter().map(|pose| capsules(scene, pose)).collect();
    let (mut before, mut left_out) = (clips.clone(), 0);
    for iterations in 1..=4 {
        let report = bench.solve(scene, iterations);
        left_out += usize::from(report.left_out > 0);
        if report.gave_up | report.crossing != 0 {
            // Of those who gave up it only says more.
            return (report.crossing & !report.gave_up != 0, left_out, None);
        }
        let after: Vec<_> = bench.poses(scene).iter().map(|pose| capsules(scene, pose)).collect();
        for (n, m) in (0..clips.len()).flat_map(|n| (0..n).map(move |m| (n, m))) {
            for (a, x) in clips[m].iter().enumerate().filter(|(_, x)| !is_hand(x.0)) {
                for (b, y) in clips[n].iter().enumerate().filter(|(_, y)| !is_hand(y.0)) {
                    let way = |of: usize, c: usize| [before[of][c].1.0, after[of][c].1.0];
                    // Two that the clips have in each other may come out on either side.
                    if pass(way(m, a), way(n, b)) && gap(&x.1, &y.1) >= 0.0 {
                        let two = format!("{:?} of {m} and {:?} of {n} in step {iterations}", x.0, y.0);
                        return (false, left_out, Some(two));
                    }
                }
            }
        }
        before = after;
    }
    (false, left_out, None)
}

/// A room that such groups overfill more often than [`Room::SIX`], which had as many rows once.
const TIGHT: Room = Room { rows: 260, ..Room::SIX };

/// A huddle can ask for more rows than its room has, or for a larger matrix. Still no step takes a limb of one through
/// another without a word: what it would take through gets its place from a row with more room left.
#[test]
fn a_huddle_that_overfills_its_room_stays_apart() {
    let small = Room { numbers: 3_000, ..TIGHT };
    for (room, count, off, up) in [
        (TIGHT, 5, 0.6, 0.9),
        (TIGHT, 5, 0.7, 1.5),
        (TIGHT, 6, 0.7, 1.2),
        (TIGHT, 6, 0.7, 1.5),
        (small, 6, 0.7, 0.9),
        (small, 6, 0.7, 1.5),
    ] {
        let (mut bench, scene) = (Bench::with(room), huddle(count, off, up));
        let mut left_out = 0;
        for tick in (0..60).step_by(4) {
            let (said, full, two) = go_through(&mut bench, &playing(&scene, tick));
            assert_eq!(two, None, "{count} at {off}, {tick}");
            assert!(!said || room == small, "{count} at {off}, {tick}");
            left_out += full;
        }
        assert!(left_out > 10, "{count} at {off}: {left_out}");
    }
}

/// Six who stand half a metre to three quarters from each other, arms over their neighbours' shoulders, have more rows than
/// this room at every distance. A report says so, and nobody's limb goes through another's unless it says that too.
#[test]
fn a_crowd_of_six_goes_through_nobody_without_a_word() {
    let mut bench = Bench::with(TIGHT);
    for apart in [0.5, 0.55, 0.6, 0.65, 0.7, 0.75] {
        let mut left_out = 0;
        for up in [0.6, 0.9, 1.2, 1.5] {
            let scene = huddle(6, apart, up);
            // Fewer pairs are left out since arms do the reaching, so it takes more ticks to show anything.
            for tick in (0..60).step_by(4) {
                let (_, full, two) = go_through(&mut bench, &playing(&scene, tick));
                assert_eq!(two, None, "{apart}, arms up by {up}, {tick}");
                left_out += full;
            }
        }
        assert!(left_out > 20, "{apart}: {left_out}");
    }
}

/// A solve may do only so much work. One that spends it before it knows what presses gives up, as people packed close do. No
/// limb goes through another in it without a word.
#[test]
fn a_solve_that_has_spent_its_work_gives_up() {
    let [mut bench, mut whole] =
        [100_000, Room::SIX.work].map(|work| Bench::with(Room { work, ..Room::SIX }));
    let mut gave_up = 0;
    for off in [0.4, 0.5, 0.6, 0.7] {
        for tick in (0..60).step_by(6) {
            let scene = playing(&huddle(6, off, 0.3), tick);
            let (_, _, two) = go_through(&mut bench, &scene);
            assert_eq!(two, None, "at {off}, {tick}");
            let report = bench.solve(&scene, 4);
            assert!(report.cost.is_finite(), "at {off}, {tick}: {report:?}");
            gave_up += usize::from(report.gave_up != 0 && whole.solve(&scene, 4).gave_up == 0);
        }
    }
    assert!(gave_up > 20, "only {gave_up} gave up");
}

/// One that spends it with a step done takes no more, and hands out what it would if it were asked for no more.
#[test]
fn a_solve_that_has_spent_its_work_takes_fewer_steps() {
    let mut whole = Bench::new();
    let mut fewer = 0;
    for (name, _, scene) in cases() {
        for work in [30, 100] {
            let mut bench = Bench::with(Room { work, ..Room::EIGHT });
            let report = bench.solve(&scene, 8);
            if report.gave_up != 0 || report.settled {
                continue;
            }
            assert!(report.iterations < 8, "{name} with {work}: {report:?}");
            assert_eq!(report, whole.solve(&scene, report.iterations), "{name} with {work}");
            assert_eq!(bench.poses(&scene), whole.poses(&scene), "{name} with {work}");
            fewer += 1;
        }
    }
    assert_eq!(fewer, 3);
}

/// Five who each hold both neighbours' shoulders, 66 to 88 cm apart, keep out of each other from tick to tick in their
/// room. Four steps a tick are few for them, so once in some hundred ticks somebody is a few millimetres deep, and over a
/// centimetre for a single tick at a time. With a matrix of 5,400 numbers they aren't kept apart: 290 ticks are over 10 mm, up to 10 in a row.
#[test]
fn five_who_hold_each_other_keep_apart() {
    let mut bench = Bench::with(Room::SIX);
    let (mut deep, mut deepest) = ([0; 2], 0.0_f32);
    for apart in (0..12).map(|step| 0.66 + 0.02 * step as f32) {
        let mut scene = huddle(5, apart, 0.0);
        for hand in scene.goals.iter_mut().filter(|goal| goal.kind == ContactKind::Touch) {
            (hand.kind, hand.flags, hand.slide) = (ContactKind::Grip, ContactFlags::ALIGN_NORMAL, 0.0);
        }
        let (mut starts, mut was_deep) = (Vec::new(), false);
        for tick in 0..120 {
            let mut now = Scene { starts, ..playing(&scene, tick) };
            let report = bench.tick(&mut now, 4);
            assert!(report.gave_up == 0, "{apart}, {tick}: {report:?}");
            for (count, most) in deep.iter_mut().zip([0.005, 0.01]) {
                *count += usize::from(report.deepest > most);
            }
            deepest = deepest.max(report.deepest);
            let is_deep = report.deepest > 0.01;
            assert!(!(was_deep && is_deep), "{apart}, {tick}: {report:?}");
            was_deep = is_deep;
            starts = now.starts;
        }
    }
    // Which tick it is and how deep are chance, so few ticks say little of the most. These 1,440 have 10, 6 and 17 mm, and
    // had 5, 1 and 10 while an arm gave no more than its pose weights say. But over 9,600 it's 48, 14 and 21 mm, and was 47,
    // 11 and 21 then.
    assert!(
        deep[0] <= 20 && deep[1] <= 8 && deepest < 0.02,
        "{deep:?} over 5 and 10 mm, {deepest} m at most"
    );
}

/// With no room for every pair the list goes less far than a cold start's step. What goes farther than it is looked at all
/// the same, so nobody goes through another for being left off it.
#[test]
fn a_short_list_hides_nothing() {
    let mut bench = Bench::with(Room { pairs: 200, ..Room::SIX });
    for (count, off) in [(3, 0.7), (5, 0.45)] {
        for tick in (0..60).step_by(6) {
            let (_, _, two) = go_through(&mut bench, &playing(&huddle(count, off, 0.3), tick));
            assert_eq!(two, None, "{count} at {off}, {tick}");
        }
    }
}

/// Two that are near already and whose row found no room are looked at like any others: a step that would take them
/// through each other gets them one.
#[test]
fn a_near_pair_without_a_row_is_found() {
    let mut bench = Bench::with(Room { rows: 180, ..Room::SIX });
    let mut full = 0;
    for off in [0.4, 0.45] {
        for tick in (0..60).step_by(3) {
            let (_, left_out, two) = go_through(&mut bench, &playing(&huddle(6, off, 0.3), tick));
            assert_eq!(two, None, "at {off}, {tick}");
            full += left_out;
        }
    }
    assert!(full > 100, "the room is full in only {full} steps");
}

/// A row as close as people stand fits the room of its size, and a report says so of each solve of it.
#[test]
fn a_row_fits_its_room() {
    for (room, count) in [(Room::FOUR, 4), (Room::SIX, 6), (Room::EIGHT, 8)] {
        let (mut bench, scene) = (Bench::with(room), row(count));
        for tick in [17, 40] {
            for iterations in [4, 8] {
                let report = bench.solve(&playing(&scene, tick), iterations);
                let whole = report.left_out == 0 && report.crossing | report.gave_up == 0;
                assert!(whole, "{count}, {tick}: {report:?}");
            }
        }
    }
}

/// A step that takes something through after its last retake says so.
#[test]
fn a_report_says_when_retakes_ran_out() {
    // The shipped rooms don't come to that, so this one has half the rows.
    let mut bench = Bench::with(Room { rows: 130, ..Room::SIX });
    for tick in [0, 12, 24, 36, 48] {
        let report = bench.solve(&playing(&huddle(5, 0.4, 0.3), tick), 1);
        assert!(report.crossing != 0 && report.gave_up == 0, "{tick}: {report:?}");
    }
}

/// Somebody with their right hand in the chest of one they face, where a touch at that weight has it.
fn hand_in_a_chest(weight: f32) -> Scene {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.62, PI)]);
    turn(&mut scene.targets[0], SegmentId::RightUpperArm, Vec3::NEG_X, 1.35);
    turn(&mut scene.targets[0], SegmentId::RightUpperArm, Vec3::Y, 0.25);
    let ends = [on(0, 1.0, "palm", Right), on(1, 1.0, "chest", Left)];
    let weight = ContactLoad::from_share(weight).unwrap();
    scene.add(Goal { weight, ..goal(ContactKind::Touch, ends) });
    scene
}

/// How deep people stand in each other is told as far as no contact joins them, with no step where one begins.
#[test]
fn a_report_says_how_deep_anybody_is() {
    let mut bench = Bench::new();
    let mut two = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.1, PI)]);
    two.goals.clear();
    let [told, found] = [bench.solve(&two, 0).deepest, deepest(&two, &two.targets)];
    assert!(found > 0.05 && (told - found).abs() < 1e-4, "{told}, and it's {found}");
    // What nothing here can move isn't anybody's to mend.
    two.free = vec![stock_still(); 2];
    assert_eq!(bench.solve(&two, 8).deepest, 0.0);

    let [whole, faint, held] =
        [0.0, 0.004, 1.0].map(|weight| bench.solve(&hand_in_a_chest(weight), 0).deepest);
    assert!(whole > 0.03 && (whole - faint).abs() < 1e-3, "{faint}, and {whole} with no contact");
    // What the touch isn't on still counts.
    assert!(held < whole - 5e-3, "{held}, and {whole} with no contact");
    // Half a contact leaves something between the two.
    let half = bench.solve(&hand_in_a_chest(0.5), 0).deepest;
    assert!(half > held + 1e-3 && half < whole - 1e-3, "{half}, between {held} and {whole}");
}

/// A contact joins two as far as its weight goes: one that has hardly begun lets no hand into a chest.
#[test]
fn a_faint_contact_joins_nobody() {
    let mut bench = Bench::new();
    let mut deep = |weight: f32| {
        let scene = hand_in_a_chest(weight);
        bench.solve(&scene, 200);
        let of = |member, id| {
            let own = capsules(&scene, &bench.pose(member));
            own.into_iter().find(|own| own.0 == id).expect("a capsule").1
        };
        let ([wrist, tips], [thick, thin]) = of(0, ProxyId::RightHand);
        // As far as its palm.
        let palm = ([wrist, wrist.lerp(tips, 0.4)], [thick, thick + (thin - thick) * 0.4]);
        let chest = [ProxyId::LowerChest, ProxyId::UpperChest].map(|id| gap(&palm, &of(1, id)));
        -chest[0].min(chest[1])
    };
    let [faint, whole] = [0.004, 1.0].map(&mut deep);
    assert!(faint < 1e-3 && whole > 5e-3, "{faint} m deep, and {whole} at full weight");
}

/// What a keep-out tells is what the solve kept: a hand that holds something counts up to its palm.
#[test]
fn a_keep_out_measures_a_holding_hand_as_the_solve_does() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.62, PI)]);
    let palm = on(0, 1.0, "palm", Right);
    // Its fingers point at the other's chest.
    let there = Place { point: Vec3::new(-0.05, 1.15, 0.36), normal: Vec3::X, tangent: Vec3::Z };
    let hold = goal(ContactKind::Grip, [palm, Site::At(there)]);
    scene.add(Goal { flags: ContactFlags::ALIGN_FRAME, ..hold });
    let apart = goal(ContactKind::KeepOut, [palm, on(1, 1.0, "breastbone", Left)]);
    let keep = scene.add(Goal { gap: 0.1, ..apart });
    let report = bench.solve(&scene, 200);
    let met = bench.out.goal(keep);
    assert!(report.settled && met.gap < 1e-3, "{met:?}, {report:?}");
}

/// Two whose clips have them in each other are moved apart, though nobody asked for anything.
#[test]
fn clips_that_overlap_are_moved_apart() {
    let mut bench = Bench::new();
    for off in [0.1, 0.15] {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.05, off, PI)]);
        scene.goals.clear();
        assert!(deepest(&scene, &scene.targets) > 0.02);
        let report = bench.solve(&scene, 200);
        assert!(report.settled && report.deepest < 1e-4, "{report:?}");
        let deep = deepest(&scene, &bench.poses(&scene));
        assert!(deep < 1e-3, "{off}: {deep} m deep");
    }
}

/// Of somebody who is gone only the places are left that others hold: the rest stand as if those were on somebody far off,
/// though one stands right where the body was. With the body there they don't.
#[test]
fn nobody_keeps_out_of_a_member_who_is_gone() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (-0.3, 0.0, 0.0), (0.1, 0.15, 0.0)]);
    scene.grip((0, "palm", Left), (2, "palm", Left));
    let chests = [on(0, 1.0, "chest", Left), on(2, 1.0, "chest", Left)];
    scene.add(Goal { gap: 0.3, ..goal(ContactKind::KeepOut, chests) });
    scene.free[2] = stock_still();

    // The same place, as if it were on somebody's hand who stands five metres off. In the world it wouldn't be the same: an
    // arm gives more only for a hold on somebody.
    let mut without = Scene::standing(&[(0.0, 0.0, 0.0), (-0.3, 0.0, 0.0), (0.1, 5.15, 0.0)]);
    let hand = without.grip((0, "palm", Left), (2, "palm", Left));
    let Site::On { segment, place, .. } = &mut without.goals[hand].ends[1] else { unreachable!() };
    let there = Body::in_model(&without.targets[2])[segment.index()].rotation.inverse();
    place.point += quat_rotate(there, Vec3::new(0.0, 0.0, -5.0));
    without.free[2] = stock_still();
    let report = bench.solve(&without, 200);
    assert!(report.settled && report.deepest < 1e-3, "{report:?}");
    let expected = bench.poses(&without);
    let off = |bench: &Bench, scene: &Scene| {
        let poses = bench.poses(scene);
        (0..2).map(|m| apart(&expected[m], &poses[m])).fold(0.0, f32::max)
    };
    bench.solve(&scene, 200);
    let there = off(&bench, &scene);
    assert!(there > 0.05, "the body moves nobody: {there}");
    scene.gone = 0b100;
    let report = bench.solve(&scene, 200);
    assert!(report.settled && report.deepest < 1e-3, "{report:?}");
    let gone = off(&bench, &scene);
    assert!(gone < 1e-4, "{gone}");
}

/// Somebody who is gone and still moves keeps out of nothing, not of an obstacle and not of themselves.
#[test]
fn a_member_who_is_gone_keeps_out_of_nothing() {
    let mut bench = Bench::new();
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    let at = scene.targets[0][0];
    scene.obstacles.push(Obstacle { shape: Solid::Capsule { half: 0.1, radius: 0.2 }, at, key: 1 });
    let [there, gone] = [0, 1].map(|gone| {
        scene.gone = gone;
        bench.solve(&scene, 200);
        apart(&scene.targets[0], &bench.poses(&scene)[0])
    });
    assert!(there > 0.05 && gone < 1e-5, "{there}, {gone}");
}

/// Nor does somebody who is gone hold up a step that goes farther than a list with room for few pairs.
#[test]
fn a_long_step_goes_through_a_member_who_is_gone() {
    let mut bench = Bench::with(Room { pairs: 60, ..Room::FOUR });
    let mut reach = |x: f32, z: f32, gone: u8| {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (x, z, 0.0)]);
        scene.goals.retain(|goal| matches!(goal.ends[0], Site::On { member: 0, .. }));
        (scene.free[1], scene.gone) = (stock_still(), gone);
        let there = Place { point: Vec3::new(0.2, 1.3, 0.9), normal: Vec3::Z, tangent: Vec3::Y };
        scene.add(goal(ContactKind::Grip, [on(0, 1.0, "palm", Left), Site::At(there)]));
        bench.solve(&scene, 1);
        bench.poses(&scene)[0]
    };
    let free = reach(4.0, 0.0, 0b00);
    let [there, gone] = [0b00, 0b10].map(|gone| apart(&free, &reach(0.0, 0.45, gone)));
    assert!(there > 0.2 && gone < 1e-5, "{there}, {gone}");
}

/// What a clip has of its own body stays as it is, however deep an arm is in the side.
#[test]
fn a_clip_may_touch_itself() {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0)]);
    turn(&mut scene.targets[0], SegmentId::RightUpperArm, Vec3::Z, 0.35);
    let own = capsules(&scene, &scene.targets[0]);
    let of = |id| &own.iter().find(|own| own.0 == id).expect("a capsule").1;
    assert!(gap(of(ProxyId::RightForearm), of(ProxyId::Abdomen)) < -0.01, "the arm is in the side");
    let mut bench = Bench::new();
    let report = bench.solve(&scene, 8);
    assert!(report.settled && report.iterations < 2 && report.deepest < 1e-6, "{report:?}");
    assert!(apart(&scene.targets[0], &bench.pose(0)) < 1e-5);
}

/// A keep-out's two segments end as far apart as it asks and no farther, or as deep in each other as it lets them, and
/// half way there at half weight. Everybody else keeps off as before.
#[test]
fn a_keep_out_sets_how_near_two_come() {
    let mut bench = Bench::new();
    let hand = hand_slides("breastbone", 0.05, ContactFlags::NONE);
    let [forearm, chest] = [ProxyId::RightForearm, ProxyId::LowerChest];
    let off = |scene: &Scene, bench: &Bench| {
        let own = capsules(scene, &bench.pose(0));
        let of = |id| own.iter().find(|own| own.0 == id).expect("a capsule").1;
        // The chest has two.
        gap(&of(forearm), &of(chest)).min(gap(&of(forearm), &of(ProxyId::UpperChest)))
    };
    bench.solve(&hand, 200);
    let free = off(&hand, &bench);
    assert!((0.05..0.1).contains(&free), "the arm comes near by itself: {free}");
    for asked in [0.25, 0.15, 0.05] {
        for weight in [1.0, 0.5, 0.0] {
            let mut scene = hand.clone();
            let mut keep =
                goal(ContactKind::KeepOut, [on(0, 1.0, "elbow", Right), on(0, 1.0, "waist", Left)]);
            for (site, id) in keep.ends.iter_mut().zip([forearm, chest]) {
                let Site::On { segment, .. } = site else { unreachable!() };
                *segment = id.segment();
            }
            let keep =
                scene.add(Goal { gap: asked, weight: ContactLoad::from_share(weight).unwrap(), ..keep });
            let report = bench.solve(&scene, 200);
            let (found, met) = (off(&scene, &bench), bench.out.goal(keep));
            assert!(report.settled && report.deepest < 1e-4, "{asked}, {weight}: {report:?}");
            let wanted = free.max(asked * weight);
            assert!((found - wanted).abs() < 1e-3, "{asked}, {weight}: {found}, not {wanted}");
            assert!((met.gap - (asked - found).max(0.0)).abs() < 1e-4, "{asked}, {weight}: {met:?}");
        }
    }

    // And nearer than they'd come by themselves, where all that would be in the way may.
    let mut two = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.15, PI)]);
    two.goals.clear();
    let [one, other] = [0, 1].map(|member| capsules(&two, &two.targets[member]));
    let mut asked = Vec::new();
    for ((a, x), (b, y)) in one.iter().flat_map(|a| other.iter().map(move |b| (a, b))) {
        let pair = [a.segment(), b.segment()];
        if gap(x, y) < 0.05 && !asked.contains(&pair) {
            asked.push(pair);
            let Site::On { place, .. } = on(0, 1.0, "waist", Left) else { unreachable!() };
            let ends = [0, 1].map(|member| Site::On { member: member as u8, segment: pair[member], place });
            two.add(Goal { gap: -0.02, ..goal(ContactKind::KeepOut, ends) });
        }
    }
    let report = bench.solve(&two, 200);
    let poses = bench.poses(&two);
    two.goals.clear();
    let deep = deepest(&two, &poses);
    assert!(report.settled && (0.019..0.0205).contains(&deep), "{deep}: {report:?}");
}

/// What two segments could never keep is refused.
#[test]
fn a_keep_out_is_for_two_that_can_be_apart() {
    use SegmentId as S;
    let Site::On { place, .. } = on(0, 1.0, "waist", Left) else { unreachable!() };
    let of = |member, segment| Site::On { member, segment, place };
    let ask = |ends: [Site; 2]| {
        let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.8, PI)]);
        scene.add(goal(ContactKind::KeepOut, ends));
        let mut bench = Bench::new();
        scene.problem(8, |problem| solve(problem, &mut bench.scratch, &mut bench.out)).map(|_| ())
    };
    for ends in [
        [of(0, S::Head), Site::At(place)],
        [of(0, S::Head), of(0, S::Head)],
        [of(0, S::LeftForearm), of(0, S::LeftHand)],
        [of(0, S::LeftClavicle), of(1, S::Head)],
        [of(0, S::Head), of(2, S::Head)],
    ] {
        assert_eq!(ask(ends), Err(Unsolved::Mismatched), "{ends:?}");
    }
    assert_eq!(ask([of(0, S::Head), of(1, S::Head)]), Ok(()));
    assert_eq!(ask([of(0, S::LeftHand), of(0, S::Head)]), Ok(()));
}

/// A pose that's held goes with its clip and doesn't shiver, though what touches comes and goes from tick to tick: over 60
/// ticks nothing moves more than 3 mm farther in one than the clip itself does.
///
/// Each tick starts from its clip here. A palm on their own chest, a ring of six and seven who hold one have more than
/// one pose to end in, and go from one to another when they start so.
#[test]
fn a_held_pose_doesnt_shiver() {
    let mut bench = Bench::new();
    let several = ["a palm on their own chest", "a ring of six", "seven hold one"];
    let cases = cases().into_iter().filter(|(name, ..)| !several.contains(name));
    for (name, _, scene) in cases.chain([("a hug", 8, hug())]) {
        let mut last: Option<(Vec<Pose>, Vec<Pose>)> = None;
        for tick in 0..=60 {
            let now = playing(&scene, tick);
            assert!(bench.solve(&now, 200).settled, "{name}, {tick}");
            let held = bench.poses(&now);
            if let Some((clip, before)) = &last {
                let most =
                    |a: &[Pose], b: &[Pose]| a.iter().zip(b).map(|(a, b)| apart(a, b)).fold(0.0, f32::max);
                let [own, moved] = [most(clip, &now.targets), most(before, &held)];
                assert!(moved < own + 3e-3, "{name}, {tick}: {moved} m, and the clip {own}");
            }
            last = Some((now.targets, held));
        }
    }
}

/// Two whose planted feet are in each other end with them side by side: each foot gives way by a few millimetres.
#[test]
fn feet_that_overlap_are_moved_apart() {
    let mut bench = Bench::new();
    for (x, z, yaw) in [(0.2, 0.05, 0.0), (0.0, 0.3, PI)] {
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (x, z, yaw)]);
        assert!(deepest(&scene, &scene.targets) > 0.01);
        let report = bench.solve(&scene, 200);
        let (deep, open) = (deepest(&scene, &bench.poses(&scene)), bench.widest(&scene));
        assert!(report.settled && deep < 1e-3 && open < 3e-3, "{x}, {z}: {deep}, {open}, {report:?}");
    }
}

/// Two whose clips have them ten centimetres deep in each other, face to face and with their feet planted, are out of
/// each other within a tick. Their roots go no farther than they may, and what that leaves is taken from the feet.
#[test]
fn two_deep_in_each_other_come_out() {
    let mut bench = Bench::new();
    for off in [0.1, 0.12, 0.15] {
        let scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, off, PI)]);
        assert!(deepest(&scene, &scene.targets) > 0.06, "{off}: {}", deepest(&scene, &scene.targets));
        for (iterations, most) in [(8, 3e-3), (200, 1e-3)] {
            let report = bench.solve(&scene, iterations);
            let poses = bench.poses(&scene);
            let deep = deepest(&scene, &poses);
            assert!(deep < most && report.gave_up == 0, "{off} at {iterations}: {deep}, {report:?}");
            assert!(bench.widest(&scene) < 0.03, "{off} at {iterations}: {}", bench.widest(&scene));
            for (pose, target) in poses.iter().zip(&scene.targets) {
                let moved = pose[0].translation.distance(target[0].translation);
                assert!(moved < 0.253, "{off} at {iterations}: {moved}");
            }
        }
    }
}

/// People on the very same spot have no way out that's nearer than another. What they get is a pose all the same, no
/// farther from its target than a root goes, the same one every time, and a report that doesn't call it settled.
#[test]
fn on_one_spot_everybody_still_has_a_pose() {
    let mut bench = Bench::new();
    for places in [
        vec![(0.0, 0.0, 0.0); 2],
        vec![(0.0, 0.0, 0.0), (0.0, 0.0, PI)],
        vec![(0.0, 0.0, 0.0), (0.16, 0.0, 0.0)],
        vec![(0.0, 0.0, 0.0); 3],
    ] {
        for planted in [true, false] {
            let mut scene = Scene::standing(&places);
            if !planted {
                scene.goals.clear();
            }
            let report = bench.solve(&scene, 8);
            assert!(
                report.settled || report.iterations == 8 || report.gave_up != 0,
                "{places:?}: {report:?}"
            );
            for (pose, target) in bench.poses(&scene).iter().zip(&scene.targets) {
                assert!(pose.iter().all(|frame| frame.translation.is_finite() && frame.rotation.is_finite()));
                let moved = pose[0].translation.distance(target[0].translation);
                assert!(moved < 0.3, "{places:?}: {moved}, {report:?}");
            }
            let met = (0..scene.goals.len()).map(|goal| bench.out.goal(goal));
            assert!(report.cost.is_finite() && met.into_iter().all(|met| met.gap.is_finite()));
            let first = bits(&scene, &bench, &report);
            let again = bench.solve(&scene, 8);
            assert_eq!(bits(&scene, &bench, &again), first, "{places:?}");
        }
    }
}

/// Where the list has no room for every pair, those that are farthest off are left out, and the report says how many.
#[test]
fn a_full_list_leaves_out_the_farthest_pairs() {
    let scene = handshake(0.75, 1.0);
    let mut all = Bench::new();
    assert_eq!(all.solve(&scene, 8).left_out, 0);
    let mut few = Bench::with(Room { pairs: 5, ..Room::EIGHT });
    let report = few.solve(&scene, 8);
    assert!(report.left_out > 0 && report.settled, "{report:?}");
    for (a, b) in all.poses(&scene).iter().zip(&few.poses(&scene)) {
        let off = apart(a, b);
        assert!(off < 1e-4, "{off} m");
    }
}
