//! The maths against itself: slopes against small moves, the matrix against the two sweeps, and where a solve ends
//! against what "balanced" means.

use sapphire_body::SegmentId;
use sapphire_math::Vec3;

use super::*;
use crate::common::{Dice, Scene, cases};
use crate::figure::Joint;
use crate::rows::{Push, Row, Unit};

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

/// Every row's number changes with a small move of every joint by what its push says.
#[test]
fn a_row_says_how_its_number_changes() {
    let mut dice = Dice(1);
    let (mut limits_seen, mut facings_seen) = (0, 0);
    for (case, _, scene) in cases() {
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
                // A facing's push is the turn that would bring it round, which is its slope once it's nearly there.
                let facing =
                    !row.only_pushes && matches!(row.push, Push::Ends([Some(end), _]) if end.from.is_none());
                if facing && row.error.abs() > 1e-4 {
                    continue;
                }
                facings_seen += usize::from(facing);
                let most = if facing { 5e-3 } else { 1e-6 };
                assert!((told - seen).abs() < most, "{case}, {iterations}, row {at}: {told}, not {seen}");
            }
        }
    }
    assert!(facings_seen > 2, "{facings_seen} facings' rows");
    assert!(limits_seen > 100, "{limits_seen} limits' rows");
}

/// What the matrix gives moves every row in force by just what was wanted, as the two sweeps have it.
#[test]
fn the_matrix_solves_its_rows() {
    for (case, _, scene) in cases() {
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

/// Where a solve settles, each joint is as far from its target as the pulls take it: the pose that costs least nearby.
#[test]
fn a_settled_pose_is_in_balance() {
    for (case, _, scene) in cases() {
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
