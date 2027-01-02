//! The maths against itself: slopes against small moves, the matrix against the two sweeps, and where a solve ends
//! against what "balanced" means.

use std::f32::consts::PI;

use sapphire_body::SegmentId;
use sapphire_contact::{ContactFlags, ContactKind, ContactLoad};
use sapphire_math::Vec3;
use sapphire_math::det::quat_from_axis_angle;

use super::*;
use crate::common::{
    Dice, Scene, Side, apart, cases, fingers, foot_under_way, goal, hand_on_a_shin, hand_slides, hand_turned,
    handshake, heap, huddle, mirrored, on, palm_turned, playing, ring_of_six, turn,
};
use crate::figure::Joint;
use crate::rows::{On, Push, Row, Unit, Why};
use crate::tuning::FACING_ARM;

impl Real for f64 {
    const ZERO: Self = 0.0;
    const ONE: Self = 1.0;

    fn of(value: f32) -> Self {
        value.into()
    }

    fn get(self) -> f32 {
        self as f32
    }

    fn sqrt(self) -> Self {
        Self::sqrt(self)
    }

    fn atan2(self, x: Self) -> Self {
        #[expect(clippy::disallowed_methods, reason = "a check that never leaves this process")]
        Self::atan2(self, x)
    }

    fn sin_cos(self) -> (Self, Self) {
        #[expect(clippy::disallowed_methods, reason = "a check that never leaves this process")]
        Self::sin_cos(self)
    }
}

/// `scene` after `iterations`, listed and ready for the next.
fn after(scene: &Scene, iterations: u8) -> Work<f64> {
    let mut work = Work::new(Room::EIGHT);
    scene.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
    work
}

/// What tells a row from every other.
fn name(row: &Row<f64>, at: usize, goals: usize) -> (usize, usize, usize) {
    match row.push {
        _ if at < goals => (0, at, 0),
        Push::Ends(_) if let Why::Pair { pair: [a, b], place } = row.why => {
            (9 + usize::from(place), a.into(), b.into())
        }
        Push::Joints { on, side, .. } => (1 + on.member(), on.segment(), side.into()),
        Push::Ends([Some(end), _]) => (1 + end.on.member(), 0, usize::from(row.unit == Unit::Radians)),
        Push::Ends(_) => unreachable!("a goal's row"),
    }
}

/// The longest way that the step moves anything, with a turn counted `arm` a radian.
fn longest(work: &Work<f64>, arm: f32) -> f64 {
    work.lengths(arm.into()).into_iter().fold(0.0, f64::max)
}

/// `work` after `iterations` more, whether it had settled or not. Gives how far the last step went, in metres.
fn go_on(work: &mut Work<f64>, iterations: usize) -> f64 {
    let mut ended = Ended::default();
    let mut went = [STEP_ABSURD.into(); MEMBERS];
    work.spare = usize::MAX;
    work.pairs.set_out(&work.figures);
    for _ in 0..iterations {
        assert_eq!(work.list(), 0, "there's room");
        work.go(0, false, &[Began::default(); MEMBERS], &mut Default::default(), &mut ended, &mut went)
            .expect("a step");
        assert!(ended.gave_up == 0, "{ended:?}");
    }
    longest(work, SETTLED_ARM)
}

/// Every case, and what none of them has: two whole frames that meet, a palm turned so far that the hand's twist is at
/// its bound, a leg that a hand holds while its foot stands, a hand that slides to the edge of its room or round a
/// leg, and a facing and a foot on their way.
fn cases_and_more() -> Vec<(&'static str, Scene)> {
    let askew = quat_from_axis_angle(Vec3::new(1.0, 1.0, 1.0).normalize(), 0.4);
    let round = quat_from_axis_angle(fingers(), 3.0);
    let mut half_a_palm = palm_turned(askew, ContactFlags::ALIGN_FRAME);
    half_a_palm.goals.last_mut().expect("the hand").weight = ContactLoad::from_share(0.5).expect("a half");
    let facings = [
        ("two hands' frames", hand_turned(askew)),
        ("a palm turned round", palm_turned(round, ContactFlags::ALIGN_NORMAL)),
        ("a hand turned round", palm_turned(round, ContactFlags::ALIGN_FRAME)),
        ("a hand on a shin", hand_on_a_shin()),
        ("a hand at the edge of its room", hand_slides("breastbone", 0.02, ContactFlags::ALIGN_FRAME)),
        ("a hand round a shin", hand_slides("shin", 0.06, ContactFlags::ALIGN_NORMAL)),
        ("half a turned palm", half_a_palm),
        ("a foot half way", foot_under_way(1, 0.5, Vec3::new(0.0, 0.05, 0.1))),
    ];
    cases().into_iter().map(|(case, _, scene)| (case, scene)).chain(facings).collect()
}

/// An elbow that its clip bends past its range has no room left from the start, and its limit is in force at once. One
/// that is near its limit has to come there first.
#[test]
fn a_touched_limit_is_in_force_from_the_start() {
    let elbow = On::new(0, SegmentId::RightForearm.index());
    // Somebody who stands has it bent by 0.35 already, and it goes to 2.5.
    for (more, room, touched) in [(2.6, 0.0, true), (2.05, 0.1, false)] {
        let mut scene = handshake(0.75, 1.0);
        turn(&mut scene.targets[0], SegmentId::RightForearm, Vec3::X, -more);
        let work = after(&scene, 0);
        let mut rows = work.rows.list.iter();
        let own = rows.find(|row| matches!(row.push, Push::Joints { on, .. } if on == elbow));
        let own = own.expect("it's near its limit");
        assert!((own.error - room).abs() < 1e-5 && own.on == touched, "{own:?}");
    }
}

/// Every row's number changes with a small move of every joint by what its push says.
#[test]
fn a_row_says_how_its_number_changes() {
    let mut dice = Dice(1);
    let (mut limits_seen, mut twists_pressed, mut facings_seen) = (0, 0, [0; 2]);
    for (case, scene) in cases_and_more() {
        for iterations in [0, 2, 6, 20, 200] {
            let work = after(&scene, iterations);
            let goals = work.rows.of_goals();
            let moves: Vec<Moves<f64>> = (work.figures.iter())
                .map(|figure| {
                    let mut moves = Moves::default();
                    if figure.root_moves() {
                        moves.root = Vector::of(dice.vector());
                    }
                    for s in (0..SEGMENTS).filter(|s| figure.turning >> s & 1 != 0) {
                        moves.turns[s] = match figure.joints[s] {
                            Joint::Hinge { turns: false, .. } => Vector::of(Vec3::X * dice.next()),
                            Joint::Hinge { .. } => Vector::of(Vec3::new(dice.next(), dice.next(), 0.0)),
                            _ => Vector::of(dice.vector()),
                        };
                    }
                    moves
                })
                .collect();
            let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
            for (m, figure) in work.figures.iter().enumerate() {
                motion[m] = motions(figure, &moves[m], u32::MAX);
            }
            let small = 1e-5;
            let [back, on] = [-small, small].map(|small| {
                let mut work = work.clone();
                for (m, figure) in work.figures.iter_mut().enumerate() {
                    figure.step(&moves[m], small);
                    work.limits[m] = Limits::new(&scene.body, &scene.targets[m], figure);
                }
                work.pairs.follow(&work.figures);
                work.pairs.arrive();
                work.list();
                work.rows.list
            });
            // The ends of a pair's stretch are places of the capsules, and which ones they are changes with the pose.
            let own_number = |(_, row): &(usize, &Row<f64>)| {
                !matches!(row.why, Why::Round | Why::Roll | Why::Pair { place: 1.., .. })
            };
            for (at, row) in work.rows.list.iter().enumerate().filter(own_number) {
                let same = |list: &[Row<f64>]| {
                    let mut all = list.iter().enumerate();
                    let own = name(row, at, goals);
                    all.find(|&(at, row)| name(row, at, goals) == own).map(|(_, row)| row.error)
                };
                // One that's only just near its bound isn't listed on both sides.
                let (Some(back), Some(on)) = (same(&back), same(&on)) else { continue };
                let (told, seen) = (row.push.change(&motion, &moves), (on - back) / (2.0 * small));
                limits_seen += usize::from(row.only_pushes);
                if let Push::Joints { parts: [Some(_), Some(_)], .. } = row.push {
                    twists_pressed += usize::from(row.pull > 0.0);
                }
                // A facing's push is the turn that would bring it round, which is its slope once it's nearly there: by
                // as much as it's off, it isn't.
                let facing = if at < goals { work.rows.facing_of(at) } else { None };
                let mut most = 1e-6;
                if let Some((facing, [a, b])) = facing {
                    let off = work.rows.list[facing.clone()]
                        .iter()
                        .map(|row| row.error * row.error)
                        .sum::<f64>()
                        .sqrt();
                    let turns = |on: Option<On>| {
                        on.map_or(Vector::default(), |on| motion[on.member()][on.segment()].turns)
                    };
                    if off > 0.02 * f64::from(FACING_ARM) {
                        continue;
                    }
                    facings_seen[facing.len() - 2] += 1;
                    most += off * (turns(a).length() + turns(b).length());
                }
                assert!((told - seen).abs() < most, "{case}, {iterations}, row {at}: {told}, not {seen}");
            }
        }
    }
    assert!(facings_seen.iter().all(|&seen| seen > 5), "{facings_seen:?} rows of normals and of frames");
    assert!(limits_seen > 100, "{limits_seen} limits' rows");
    assert!(twists_pressed > 2, "{twists_pressed} hands' twists at their bounds");
}

/// How far the pulls of its own goal leave the row `at` open by that goal's weight, as the two sweeps have it: 1 / w − 1
/// times what they do to it by themselves.
fn loose(work: &Work<f64>, at: usize) -> f64 {
    let Some((own, times)) = work.rows.under_way(at) else { return 0.0 };
    let mut alone = work.rows.list.clone();
    for (other, row) in alone.iter_mut().enumerate() {
        row.pull *= f64::from(u8::from(own.contains(&other)));
    }
    let (motion, moves) = moved_by(work, &alone);
    (times - 1.0) * alone[at].push.change(&motion, &moves)
}

/// What the pulls of `rows` do to everybody.
fn moved_by(work: &Work<f64>, rows: &[Row<f64>]) -> ([[Motion<f64>; SEGMENTS]; MEMBERS], Vec<Moves<f64>>) {
    let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
    let mut moves = Vec::new();
    for (m, figure) in work.figures.iter().enumerate() {
        moves.push(pulled(figure, m, rows, &work.eases[m]));
        motion[m] = motions(figure, &moves[m], u32::MAX);
    }
    (motion, moves)
}

/// What the matrix gives moves every row in force by just what was wanted, as the two sweeps have it.
#[test]
fn the_matrix_solves_its_rows() {
    let mut weights_seen = 0;
    for (case, scene) in cases_and_more() {
        for iterations in [1, 3, 6] {
            let mut work = after(&scene, iterations);
            work.set_out(&[Began::default(); MEMBERS], &mut Default::default());
            // Every row in force, pressed or not.
            work.rows.list.iter_mut().for_each(|row| row.on = row.can_change());
            work.rows.make_fit();
            work.matrix.solve(&work.figures, &work.eases, &mut work.rows, Wanted::Listed(&work.wanted));
            let (motion, moves) = moved_by(&work, &work.rows.list);
            let strongest = work.rows.list.iter().fold(0.0f64, |most, row| most.max(row.pull.abs()));
            for (at, (row, wanted)) in work.rows.list.iter().zip(&work.wanted).enumerate() {
                if row.on {
                    let left = row.push.change(&motion, &moves) + row.softness * row.pull + loose(&work, at)
                        - wanted;
                    assert!(
                        left.abs() < 1e-9 * (1.0 + strongest),
                        "{case}, {iterations}, row {at}: {left:e}"
                    );
                }
            }
            // And the rows are told what their goal's weight leaves open.
            assert_eq!(work.press(), 0);
            let goals = work.rows.of_goals();
            for (at, row) in work.rows.list[..goals].iter().enumerate().filter(|(_, row)| row.on) {
                let wanted = loose(&work, at);
                weights_seen += usize::from(wanted != 0.0);
                let off = (row.loose - wanted).abs();
                assert!(
                    off < 1e-9 * (1.0 + strongest),
                    "{case}, {iterations}, row {at}: {off:e} off {wanted:e}"
                );
            }
        }
    }
    assert!(weights_seen > 30, "{weights_seen} rows of goals under way");
}

/// What a contact leaves open is a share of what its bodies give under the same pull, ten times as much for a grip as
/// for a support and ten times that for a touch. A facing leaves as much as a touch does, whatever it's of.
#[test]
fn a_contact_gives_way_by_its_kind() {
    for (kind, share) in [(ContactKind::Support, 1e-5), (ContactKind::Grip, 1e-4), (ContactKind::Touch, 1e-3)]
    {
        let mut scene = handshake(0.75, 1.0);
        scene.goals.last_mut().expect("the hands").kind = kind;
        let mut work = after(&scene, 200);
        go_on(&mut work, 100);
        work.list();
        let goals = work.rows.of_goals();
        let rows = work.rows.list[goals - 5..goals].split_at(3);
        for (rows, wanted) in [(rows.0, share), (rows.1, 1e-3)] {
            let size =
                |of: fn(&Row<f64>) -> f64| rows.iter().map(|row| of(row) * of(row)).sum::<f64>().sqrt();
            let give = rows.iter().map(|row| row.push.give(&work.matrix.spreads)[0]).sum::<f64>()
                / rows.len() as f64;
            let left = size(|row| row.error) / size(|row| row.pull) / give;
            assert!((left / wanted - 1.0).abs() < 0.02, "{kind:?}: {left:e}, not {wanted:e}");
        }
    }
}

/// A grip pulls with 3 at most, however far it is, and with a third of that at a third of its weight: from 30 m off it
/// comes near that and no nearer.
#[test]
fn a_hold_out_of_reach_pulls_as_hard_as_it_may() {
    for (apart, weight, least) in [(3.0, 1.0, 0.997), (30.0, 1.0 / 3.0, 0.9)] {
        let work = after(&handshake(apart, weight), 200);
        let goals = work.rows.of_goals();
        // Three for the hands' place, and two for how the palms face.
        let pulls = work.rows.list[goals - 5..goals - 2].iter().map(|row| row.pull * row.pull);
        let share = pulls.sum::<f64>().sqrt() / (3.0 * f64::from(weight));
        assert!((least..1.0033).contains(&share), "{apart} m, at {weight}: {share} of it");
    }
}

/// A handshake and a turned palm have one pose at one weight, whether it's ramping in or out. Not every hold with a
/// facing does ([`Goal::weight`](crate::Goal::weight)).
#[test]
fn a_weight_has_one_pose() {
    let palm = palm_turned(quat_from_axis_angle(fingers(), 0.5), ContactFlags::ALIGN_FRAME);
    for (case, mut scene) in [("a handshake", handshake(0.75, 1.0)), ("a palm turned", palm)] {
        for weight in [0.3, 0.5, 0.7] {
            let mut at = |weight: f32| {
                scene.goals.last_mut().expect("the hands").weight = ContactLoad::from_share(weight).unwrap();
                after(&scene, 200)
            };
            let ends = [at(weight - 0.2), at(weight + 0.2)].map(|from| {
                let mut work = at(weight);
                // Where they stand, with the arms as this weight has them.
                for (figure, mut there) in work.figures.iter_mut().zip(from.figures) {
                    there.eases = figure.eases;
                    *figure = there;
                }
                [0, 100].map(|iterations| {
                    go_on(&mut work, iterations);
                    work.figures.iter().map(Figure::frames).collect::<Vec<_>>()
                })
            });
            let [[from_below, up], [from_above, down]] = &ends;
            let most = |a: &[_], b: &[_]| a.iter().zip(b).map(|(a, b)| apart(a, b)).fold(0.0, f32::max);
            assert!(most(from_below, from_above) > 0.01, "{case}: they begin apart");
            let off = most(up, down);
            assert!(off < 1e-4, "{case} at {weight}: {off} m apart");
        }
    }
}

/// A foot on its way comes as far on the left as on the right, though one leg is folded into the matrix before the other.
#[test]
fn a_foot_ramps_in_alike_on_both_sides() {
    for (weight, up) in [(0.5, Vec3::Y * 0.1), (0.8, Vec3::Y * -0.1), (0.2, Vec3::new(0.0, 0.05, 0.1))] {
        let [left, right] = [0, 1].map(|foot| {
            let mut work = after(&foot_under_way(foot, weight, up), 200);
            go_on(&mut work, 100);
            work.figures[0].frames()
        });
        let off = apart(&left, &mirrored(&right));
        assert!(off < 1e-5, "at {weight}, {up} off: {off} m apart");
    }
}

/// A limit pushes and never holds back, but for rounding: one that isn't in the way is let go at once.
#[test]
fn a_limit_only_pushes() {
    let mut pushed = 0;
    for (case, scene) in cases_and_more() {
        for iterations in 1..=12 {
            let work = after(&scene, iterations);
            let strongest = work.rows.list.iter().fold(0.0f64, |most, row| most.max(row.pull.abs()));
            for row in work.rows.list.iter().filter(|row| row.only_pushes) {
                pushed += usize::from(row.pull > 0.0);
                assert!(row.pull > -2e-3 * strongest, "{case}, {iterations}: {} of {strongest}", row.pull);
            }
        }
    }
    assert!(pushed > 100, "{pushed} limits pressed");
}

/// A step is stretched while it goes on the same way, longer or a little shorter, and damped where it goes back.
#[test]
fn a_step_is_taken_by_how_it_agrees_with_the_last() {
    let mut work = after(&handshake(0.75, 1.0), 0);
    work.set_out(&[Began::default(); MEMBERS], &mut Default::default());
    assert_eq!(work.press(), 0);
    let first = work.step.clone();
    let scaled = |by: f64| {
        let mut moves = first.clone();
        for moves in &mut moves {
            moves.root = moves.root.times(by);
            moves.turns = moves.turns.map(|turn| turn.times(by));
        }
        moves
    };
    let [least, most] = RELAXATION.map(f64::from);
    let last = |step: &[Moves<f64>], taken| step.iter().map(|moves| Some((*moves, taken))).collect();
    work.last = last(&first, 1.0);
    for (next, wanted) in
        [(3.0, most), (1.2, most), (0.8, most), (-0.5, 1.0 / 1.5), (-1.0, 0.5), (-9.0, least)]
    {
        work.step = scaled(next);
        let taken = work.relaxation(&Parts::of(&work.rows.list))[0];
        assert!((taken - wanted).abs() < 1e-6, "{next} times the last: {taken}, not {wanted}");
    }

    // Twice as long as one may be: half of it is taken, and of the same way back half as much again.
    work.step = scaled(1.0);
    let long = 2.0 * f64::from(STEP_MOVE) / longest(&work, STEP_MOVE / STEP_TURN);
    work.step = scaled(long);
    let parts = Parts::of(&work.rows.list);
    let taken = work.take_step(&parts, [1.0; MEMBERS], &[Began::default(); MEMBERS]).shares[0];
    work.last = last(&work.step, taken);
    assert!((taken - 0.5).abs() < 1e-6, "{taken}");
    work.step = scaled(-long);
    let back = work.relaxation(&parts)[0];
    assert!((back - 0.25).abs() < 1e-6, "{back}");
}

/// The final step goes past its own length as far as any other where nobody is near, and elsewhere only as far as leaves
/// every limit and pair it nears within what it may pass, in force or not.
#[test]
fn a_final_step_stops_at_what_it_would_pass() {
    let (mut whole, mut stopped, mut by_idle) = (0, 0, 0);
    let scenes = (0..40).map(|seed| heap(&mut Dice(seed), 3, 0.9, 0.1)).chain([handshake(0.75, 1.0)]);
    for (scene, steps) in scenes.flat_map(|scene| [1, 2, 3].map(|steps| (scene.clone(), steps))) {
        let mut work = after(&scene, steps);
        work.list();
        work.set_out(&[Began::default(); MEMBERS], &mut Default::default());
        if work.press() != 0 {
            continue;
        }
        let parts = Parts::of(&work.rows.list);
        let most = f64::from(RELAXATION[1]);
        let mut shares = [most; MEMBERS];
        work.stop_short(&parts, &mut shares);
        let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
        for (m, figure) in work.figures.iter().enumerate() {
            motion[m] = motions(figure, &work.step[m], work.rows.carrying[m]);
        }
        let limits = || work.rows.list.iter().filter(|row| row.only_pushes);
        for row in limits() {
            let share = shares[row.members().trailing_zeros() as usize];
            let change = row.push.change(&motion, &work.step);
            // What the whole step passes already isn't made worse, and what it leaves isn't asked to stop.
            let least = (row.error + change).min(-f64::from(MAY_PASS));
            assert!((1.0..=most).contains(&share), "{share}");
            assert!(row.error + change * share > least - 1e-9, "{} by {change} at {share}", row.error);
        }
        for (m, &share) in shares[..work.figures.len()].iter().enumerate() {
            // All of a part go as far, and one that's stopped has a row that any farther would pass.
            assert_eq!(share, shares[parts.part(m)]);
            let mut stops = limits().filter(|row| {
                let change = row.push.change(&motion, &work.step);
                parts.with(row.members()) >> m & 1 != 0
                    && change < 0.0
                    && row.error + change * (share + 1e-6) < -f64::from(MAY_PASS)
            });
            if share < most {
                let first = stops.next().expect("something stops it");
                by_idle += usize::from(!first.on && stops.all(|row| !row.on));
            }
            *if share == most { &mut whole } else { &mut stopped } += 1;
        }
    }
    assert!(
        whole > 0 && stopped > 0 && by_idle > 0,
        "{whole} went on and {stopped} were stopped, {by_idle} by what wasn't in force"
    );
}

/// `scene` as `after` has it, with room for so many rows and for any matrix.
fn with_rows(scene: &Scene, rows: usize, iterations: u8) -> (Work<f64>, Ended) {
    let mut work = Work::new(Room { rows, numbers: 100_000, ..Room::EIGHT });
    let ended = scene.problem(iterations, |problem| work.solve(problem)).expect("it's solved");
    (work, ended)
}

/// Where there isn't room for every row, those of the limits and pairs that have the most room left go without, half a
/// metre for a radian.
#[test]
fn a_full_room_keeps_what_presses_first() {
    let scene = heap(&mut Dice(4), 3, 0.5, 0.1);
    let rooms = |work: &Work<f64>| {
        let own = work.rows.list.iter().skip(work.rows.of_goals());
        let mut own: Vec<_> = own.map(|row| (row.room(), row.error)).collect();
        own.sort_by(|a, b| a.0.total_cmp(&b.0));
        own
    };
    let (whole, _) = with_rows(&scene, 1000, 0);
    let all = rooms(&whole);
    let mut by_number = false;
    for kept in 1..all.len() {
        let (tight, _) = with_rows(&scene, whole.rows.of_goals() + kept, 0);
        assert_eq!(rooms(&tight), all[..kept]);
        let (stay, gone) = all.split_at(kept);
        by_number |= stay.iter().any(|row| gone.iter().any(|other| other.1 < row.1));
    }
    assert!(by_number, "radians and metres alike would leave out the same");
}

/// What a step would take through each other is counted where it takes the place of others, though the list had room for
/// all that it began with.
#[test]
fn what_makes_way_for_a_crossed_pair_is_counted() {
    let scene = ring_of_six();
    let rows = after(&scene, 0).rows.list.len();
    let [wide, tight] = [rows + 250, rows].map(|rows| with_rows(&scene, rows, 1).1);
    assert!(wide.left_out == 0 && tight.left_out > 0, "{wide:?} and {tight:?}");
}

/// Whoever goes on is as stiff in the first step as at the end of the last solve, also when that step is taken back for what
/// it would take through each other. Only where somebody comes from their clip is it worked out anew by then.
#[test]
fn a_first_step_taken_back_leaves_who_goes_on_as_stiff() {
    let scene = huddle(4, 0.6, 0.3);
    let stiff = |work: &Work<f64>| -> Vec<_> {
        work.eases.iter().map(|eases| (eases.root.to_bits(), eases.turns.map(f64::to_bits))).collect()
    };
    let mut taken_back = 0;
    for tick in (0..60).step_by(5) {
        let mut work = after(&scene, 8);
        let starts = (0..4).map(|m| Some(work.start(m))).collect();
        // Clips that go so far in one tick make for a long step.
        Scene { starts, ..playing(&scene, tick) }.problem(1, |problem| {
            let swings = work.take(problem).expect("it's taken in");
            let before = stiff(&work);
            work.run(0, swings);
            let listed = work.rows.list.len();
            let swings = work.take(problem).expect("it's taken in");
            work.run(1, swings);
            assert_eq!(stiff(&work), before, "{tick}");
            // What it would take through each other got rows, and what those want was then worked out as well. The list
            // of rows itself is made anew after the step.
            taken_back += usize::from(work.wanted.len() > listed);
        });
    }
    assert!(taken_back > 2, "only {taken_back} were taken back");
}

/// The list of pairs is made anew as bodies go: two who come together half a centimetre at a time from beyond it are found,
/// though no such step could take them through each other.
#[test]
fn a_list_goes_with_the_bodies() {
    let mut scene = Scene::standing(&[(0.0, 0.0, 0.0), (0.0, 0.55, PI)]);
    scene.goals.clear();
    let mut work = after(&scene, 0);
    assert_eq!(work.pairs.deepest, 0.0);
    for _ in 0..44 {
        for (figure, way) in work.figures.iter_mut().zip([0.005, -0.005]) {
            figure.step(&Moves { root: Vector::of(Vec3::Z * way), ..Moves::default() }, 1.0);
        }
        work.pairs.follow(&work.figures);
        work.pairs.arrive();
        work.list();
    }
    for (target, way) in scene.targets.iter_mut().zip([0.22, -0.22]) {
        target[0].translation.z += way;
    }
    let there = after(&scene, 0).pairs.deepest;
    assert!(there > 0.05 && (work.pairs.deepest - there).abs() < 1e-5, "{} of {there}", work.pairs.deepest);
}

/// Short steps aren't enough to be there: they have to shrink fast enough to come to little.
#[test]
fn a_pose_stands_still_when_little_way_is_left() {
    let short = f64::from(SETTLED_STEP) / 2.0;
    for (shrunk_to, still) in [(0.1, true), (0.8, true), (0.95, false), (1.0, false), (1.1, false)] {
        assert_eq!(stands_still(1.0, short, short / shrunk_to), still, "a step {shrunk_to} times the last");
    }
    assert!(!stands_still(1.0, 3.0 * short, 100.0), "a long one isn't still, however it shrank");
    assert!(stands_still(1.0, 0.0, 0.0), "nothing moves");
    // What rounding leaves of somebody who has arrived. It's as long each time.
    let least = f64::from(SETTLED_WAY) / 255.0;
    assert!(stands_still(1.0, 0.9 * least, 0.5 * least), "a whole solve of such steps comes to little");
    assert!(!stands_still(1.0, 1.1 * least, least), "one of longer ones may not");
}

/// Two or three near each other, in poses that nobody made for it, who hold each other at places drawn by lot, some of
/// them with a hand that may slide and some with only a part of its weight.
fn drawn(dice: &mut Dice) -> Scene {
    let apart = 0.3 + 0.15 * (dice.next() + 1.0);
    let mut places = vec![(0.0, 0.0, 0.0), (0.0, apart, PI)];
    if dice.next() > 0.0 {
        places.push((apart, 0.1, dice.next() * 3.0));
    }
    let mut scene = Scene::standing(&places);
    for target in &mut scene.targets {
        for id in [SegmentId::LeftUpperArm, SegmentId::RightUpperArm, SegmentId::Chest, SegmentId::LeftThigh]
        {
            turn(target, id, Vec3::X, dice.next() * 0.7);
            turn(target, id, Vec3::Z, dice.next() * 0.4);
        }
    }
    let spots = ["shoulder", "breastbone", "palm", "shin", "upper back", "upper arm"];
    for _ in 0..3 {
        let of = |x: f32, n: usize| (((x + 1.0) * 0.5 * n as f32) as usize).min(n - 1);
        let hand = of(dice.next(), places.len());
        let other = (hand + 1 + of(dice.next(), places.len() - 1)) % places.len();
        let sides = [dice.next(), dice.next()].map(|x| if x > 0.0 { Side::Left } else { Side::Right });
        let place = spots[of(dice.next(), spots.len())];
        let kind = if dice.next() > 0.0 { ContactKind::Touch } else { ContactKind::Grip };
        let mut goal = goal(kind, [on(hand, 1.0, "palm", sides[0]), on(other, 1.0, place, sides[1])]);
        goal.slide = if kind == ContactKind::Touch { 0.05 } else { 0.0 };
        goal.weight = ContactLoad::from_share((dice.next() + 1.2).min(1.0)).expect("a share");
        scene.add(goal);
    }
    scene
}

/// Which rows push is always found, given the rounds, and every step is one. Single numbers go where double
/// ones do, but for the few groups where a hair decides which way round two limbs go: these stand
/// deep in each other, as nobody asks.
#[test]
fn the_rows_that_push_are_found() {
    let (mut dice, mut parted) = (Dice(7), 0);
    for k in 0..300 {
        let scene = drawn(&mut dice);
        for iterations in [1, 4] {
            let mut single = Work::<f32>::new(Room::EIGHT);
            let swings = scene.problem(iterations, |problem| single.take(problem)).expect("it's taken in");
            single.spare = 2000;
            let ended = single.run(iterations, swings);
            assert!(ended.gave_up == 0, "{k}");
            assert!(ended.settled || ended.iterations == iterations, "{k}: {ended:?}");
            let mut double = Work::<f64>::new(Room::EIGHT);
            let swings = scene.problem(iterations, |problem| double.take(problem)).expect("it's taken in");
            double.spare = 2000;
            double.run(iterations, swings);
            let joints = |a: &Figure<f32>, b: &Figure<f64>| {
                let off = |(a, b): (&Vector<f32>, &Vector<f64>)| {
                    (0..3).map(|i| (a.0[i] - b.0[i].get()).abs()).fold(0.0, f32::max)
                };
                a.at.iter().zip(&b.at).map(off).fold(0.0, f32::max)
            };
            let off = single.figures.iter().zip(&double.figures).map(|(a, b)| joints(a, b));
            parted += usize::from(off.fold(0.0, f32::max) > 1e-2);
        }
    }
    // 10 to 21 with other draws.
    assert!(parted <= 30, "{parted} of 600 are over a centimetre apart");
}

/// Where a case settles is where it ends, to the way that may be left.
#[test]
fn a_settled_pose_goes_no_farther() {
    let alone = cases_and_more().into_iter().map(|(case, scene)| (case, Scene { keep_out: false, ..scene }));
    for (case, scene) in alone.chain(cases_and_more()) {
        let mut work = Work::<f64>::new(Room::EIGHT);
        assert!(scene.problem(200, |problem| work.solve(problem)).unwrap().settled, "{case}");
        let settled: Vec<_> = work.figures.iter().map(Figure::frames).collect();
        let last = go_on(&mut work, 300);
        assert!(last < 1e-7, "{case}: still going by {last} m");
        for (pose, figure) in settled.iter().zip(&work.figures) {
            let off = apart(pose, &figure.frames());
            // One arm on the round of another is in balance as a ball on a ball is: seven who hold one end so, and after
            // some 20 iterations more an arm rolls off.
            let rolls_off = scene.keep_out && case == "seven hold one";
            // The way left is told by the last two steps, and it's more where they shrink unevenly: up to 1.76 times that, by
            // a hundred tries of each case a hair apart.
            let most = if rolls_off { 0.02 } else { 1.9 * SETTLED_WAY };
            assert!(off < most, "{case}: {off} m on");
        }
    }
}

/// Where a solve settles, each joint is as far from its target as the pulls take it: the pose that costs least nearby.
///
/// **What's left there is measured by the turn of the next step.** What the pulls would still turn a joint by says nothing
/// alone: a step goes only as much of it as the joint isn't stiffened, and one that weighs a quarter has four times as much
/// left for the same pull. A solve ends by how far its next steps would still go, [`SETTLED_WAY`] at [`SETTLED_ARM`] from
/// the joint, and that is the limit here. The most is 1.5 mrad of 2.
///
/// **Going on, nothing is left at all,** whatever a joint weighs and however much it's stiffened. The limit above is only
/// sound with that, so the 300 steps aren't to be shortened: with joints stiffened 20 times too much a ring of six calls
/// itself settled with 18 mrad left, of which the next step goes 0.33, and then moves by 4 mm.
#[test]
fn a_settled_pose_is_in_balance() {
    for (case, scene) in cases_and_more() {
        let mut work = Work::<f64>::new(Room::EIGHT);
        let ended = scene.problem(200, |problem| work.solve(problem)).unwrap();
        assert!(ended.settled, "{case}");
        for goes_on in [false, true] {
            if goes_on {
                go_on(&mut work, 300);
            }
            for (m, figure) in work.figures.iter().enumerate() {
                let (moves, offset) = (pulled(figure, m, &work.rows.list, &figure.eases), figure.offset());
                let root = (moves.root - offset.root).length();
                assert!(root < 5e-4, "{case}, member {m}'s root: {root}");
                for s in (0..SEGMENTS).filter(|s| figure.turning >> s & 1 != 0) {
                    let left = (moves.turns[s] - offset.turns[s]).length();
                    let next = left * work.eases[m].turns[s] / figure.eases.turns[s];
                    let id = SegmentId::ALL[s];
                    assert!(
                        next < f64::from(SETTLED_WAY / SETTLED_ARM),
                        "{case}, member {m}, {id:?}: {next}"
                    );
                    assert!(
                        !goes_on || left < 1e-6,
                        "{case}, member {m}, {id:?}: {left} after 300 steps more"
                    );
                }
            }
        }
    }
}
