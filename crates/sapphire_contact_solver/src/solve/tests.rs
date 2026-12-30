//! The maths against itself: slopes against small moves, the matrix against the two sweeps, and where a solve ends
//! against what "balanced" means.

use sapphire_body::SegmentId;
use sapphire_contact::ContactFlags;
use sapphire_math::Vec3;
use sapphire_math::det::quat_from_axis_angle;

use super::*;
use crate::common::{Dice, Scene, apart, cases, fingers, hand_turned, handshake, palm_turned};
use crate::figure::Joint;
use crate::rows::{On, Push, Row, Unit};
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
        Push::Joints { on, side, .. } => (1 + on.member(), on.segment(), side.into()),
        Push::Ends([Some(end), _]) => (1 + end.on.member(), 0, usize::from(row.unit == Unit::Radians)),
        Push::Ends(_) => unreachable!("a goal's row"),
    }
}

/// Every case, and what none of them has: two whole frames that meet, and a palm turned so far that the hand's twist
/// is at its bound.
fn cases_and_facings() -> Vec<(&'static str, Scene)> {
    let askew = quat_from_axis_angle(Vec3::new(1.0, 1.0, 1.0).normalize(), 0.4);
    let round = quat_from_axis_angle(fingers(), 3.0);
    let facings = [
        ("two hands' frames", hand_turned(askew)),
        ("a palm turned round", palm_turned(round, ContactFlags::ALIGN_NORMAL)),
        ("a hand turned round", palm_turned(round, ContactFlags::ALIGN_FRAME)),
    ];
    cases().into_iter().map(|(case, _, scene)| (case, scene)).chain(facings).collect()
}

/// Every row's number changes with a small move of every joint by what its push says.
#[test]
fn a_row_says_how_its_number_changes() {
    let mut dice = Dice(1);
    let (mut limits_seen, mut twists_pressed, mut facings_seen) = (0, 0, [0; 2]);
    for (case, scene) in cases_and_facings() {
        for iterations in [0, 2, 6, 200] {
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
                work.rows.write(&work.figures, &mut work.limits, &mut work.matrix.spreads);
                work.rows.list
            });
            for (at, row) in work.rows.list.iter().enumerate() {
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

/// What the matrix gives moves every row in force by just what was wanted, as the two sweeps have it.
#[test]
fn the_matrix_solves_its_rows() {
    for (case, scene) in cases_and_facings() {
        for iterations in [1, 3, 6] {
            let mut work = after(&scene, iterations);
            work.set_out();
            // Every row in force, pressed or not.
            work.rows.list.iter_mut().for_each(|row| row.on = row.can_change());
            work.matrix.solve(&work.figures, &work.eases, &mut work.rows, &work.wanted);
            let mut motion = [[Motion::default(); SEGMENTS]; MEMBERS];
            let mut moves = Vec::new();
            for (m, figure) in work.figures.iter().enumerate() {
                moves.push(pulled(figure, m, &work.rows.list, &work.eases[m]));
                motion[m] = motions(figure, &moves[m], u32::MAX);
            }
            let strongest = work.rows.list.iter().fold(0.0f64, |most, row| most.max(row.pull.abs()));
            for (at, (row, wanted)) in work.rows.list.iter().zip(&work.wanted).enumerate() {
                if row.on {
                    let left = row.push.change(&motion, &moves) + row.softness * row.pull - wanted;
                    assert!(
                        left.abs() < 1e-9 * (1.0 + strongest),
                        "{case}, {iterations}, row {at}: {left:e}"
                    );
                }
            }
        }
    }
}

/// A step is stretched while it goes on the same way, longer or a little shorter, and damped where it goes back.
#[test]
fn a_step_is_taken_by_how_it_agrees_with_the_last() {
    let mut work = after(&handshake(0.75, 1.0), 0);
    work.set_out();
    assert!(work.press());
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
    work.last = first.clone();
    for (next, wanted) in
        [(3.0, most), (1.2, most), (0.8, most), (-0.5, 1.0 / 1.5), (-1.0, 0.5), (-9.0, least)]
    {
        work.step = scaled(next);
        let taken = work.relaxation(1.0);
        assert!((taken - wanted).abs() < 1e-6, "{next} times the last: {taken}, not {wanted}");
    }

    // Twice as long as one may be: half of it is taken, and of the same way back half as much again.
    work.step = scaled(1.0);
    let long = 2.0 * f64::from(STEP_MOVE) / work.length((STEP_MOVE / STEP_TURN).into());
    work.step = scaled(long);
    let taken = work.take_step(1.0);
    assert!((taken - 0.5).abs() < 1e-6, "{taken}");
    work.step = scaled(-long);
    let back = work.relaxation(taken);
    assert!((back - 0.25).abs() < 1e-6, "{back}");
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
}

/// Where a case settles is where it ends, to the way that may be left.
#[test]
fn a_settled_pose_goes_no_farther() {
    for (case, scene) in cases_and_facings() {
        let mut work = Work::<f64>::new(Room::EIGHT);
        assert!(scene.problem(200, |problem| work.solve(problem)).unwrap().settled, "{case}");
        let settled: Vec<_> = work.figures.iter().map(Figure::frames).collect();
        let mut omega = 1.0;
        for _ in 0..300 {
            work.rows.write(&work.figures, &mut work.limits, &mut work.matrix.spreads);
            work.set_out();
            work.press();
            omega = work.take_step(work.relaxation(omega));
        }
        let last = work.length(SETTLED_ARM.into());
        assert!(last < 1e-7, "{case}: still going by {last} m");
        for (pose, figure) in settled.iter().zip(&work.figures) {
            let off = apart(pose, &figure.frames());
            assert!(off < 1.5 * SETTLED_WAY, "{case}: {off} m on");
        }
    }
}

/// Where a solve settles, each joint is as far from its target as the pulls take it: the pose that costs least nearby.
#[test]
fn a_settled_pose_is_in_balance() {
    for (case, scene) in cases_and_facings() {
        let mut work = Work::<f64>::new(Room::EIGHT);
        let ended = scene.problem(200, |problem| work.solve(problem)).unwrap();
        assert!(ended.settled, "{case}");
        for (m, figure) in work.figures.iter().enumerate() {
            let (moves, offset) = (pulled(figure, m, &work.rows.list, &figure.eases), figure.offset());
            let apart = (moves.root - offset.root).length();
            assert!(apart < 5e-4, "{case}, member {m}'s root: {apart}");
            for s in 0..SEGMENTS {
                let apart = (moves.turns[s] - offset.turns[s]).length();
                // The last step was 0.4 mrad at most, and as much shorter as its joint was stiffened.
                assert!(apart < 5e-3, "{case}, member {m}, {:?}: {apart}", SegmentId::ALL[s]);
            }
        }
    }
}
