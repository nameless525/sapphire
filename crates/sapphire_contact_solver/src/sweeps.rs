//! The two ways through a body: how its segments move as its joints turn, from the root out, and what its rows' pulls
//! do to its joints, from the tips in.

use crate::figure::{Eases, Figure, Joint, Moves, PARENT, PATH, SEGMENTS};
use crate::maths::{Motion, Vector, Wrench};
use crate::real::Real;
use crate::rows::{MEMBERS, Push, Row};

/// How each of `segments` (a bit each, with all above them) of `figure` moves by `moves`.
pub(crate) fn motions<R: Real>(figure: &Figure<R>, moves: &Moves<R>, segments: u32) -> [Motion<R>; SEGMENTS] {
    let mut motions = [Motion::default(); SEGMENTS];
    motions[0] = Motion { moves: moves.root, turns: moves.turns[0] };
    for s in (1..SEGMENTS).filter(|s| segments >> s & 1 != 0) {
        let above = motions[PARENT[s]];
        let turn = match figure.joints[s] {
            Joint::Held => {
                motions[s] = above;
                continue;
            }
            Joint::Ball => moves.turns[s],
            Joint::Hinge { axis, along, turns, .. } => {
                let [bend, turn] = figure.hinge_axes(s, axis, along);
                let bend = bend.times(moves.turns[s].0[0]);
                if turns { bend + turn.times(moves.turns[s].0[1]) } else { bend }
            }
        };
        let own = Motion::about(figure.past_pelvis(s), turn);
        motions[s] = Motion { moves: above.moves + own.moves, turns: above.turns + own.turns };
    }
    motions
}

impl<R: Real> Push<R> {
    /// How much a row's number changes, by each member's [`motions`] and moves.
    pub fn change(&self, motions: &[[Motion<R>; SEGMENTS]; MEMBERS], moves: &[Moves<R>]) -> R {
        match self {
            Self::Ends(ends) => ends
                .iter()
                .flatten()
                .fold(R::ZERO, |sum, end| sum + end.wrench.dot(&motions[end.on.member()][end.on.segment()])),
            Self::Joints { on, parts, .. } => parts
                .iter()
                .flatten()
                .fold(R::ZERO, |sum, part| sum + part.slope.dot(moves[on.member()].turns[part.segment()])),
        }
    }
}

/// How far the pulls of `rows` move `figure`, the problem's `member`, that moves by `eases`.
pub(crate) fn pulled<R: Real>(
    figure: &Figure<R>,
    member: usize,
    rows: &[Row<R>],
    eases: &Eases<R>,
) -> Moves<R> {
    let mut moves = Moves::default();
    let mut wrenches = [Wrench::default(); SEGMENTS];
    let mut any = 1u32;
    for row in rows.iter().filter(|row| row.pull != R::ZERO) {
        match &row.push {
            Push::Ends(ends) => {
                for end in ends.iter().flatten().filter(|end| end.on.member() == member) {
                    let wrench = &mut wrenches[end.on.segment()];
                    *wrench = wrench.plus(row.pull, &end.wrench);
                    any |= PATH[end.on.segment()];
                }
            }
            Push::Joints { on, parts, .. } if on.member() == member => {
                for part in parts.iter().flatten() {
                    let turn = &mut moves.turns[part.segment()];
                    *turn = *turn + part.slope.times(row.pull * eases.turns[part.segment()]);
                }
            }
            Push::Joints { .. } => {}
        }
    }
    for s in (1..SEGMENTS).rev().filter(|s| any >> s & 1 != 0) {
        let Wrench { force, torque } = wrenches[s];
        let torque_here = torque - figure.past_pelvis(s).cross(force);
        let turn = match figure.joints[s] {
            Joint::Held => Vector::default(),
            Joint::Ball => torque_here,
            Joint::Hinge { axis, along, turns, .. } => {
                let [bend, turn] = figure.hinge_axes(s, axis, along);
                let turn = if turns { turn.dot(torque_here) } else { R::ZERO };
                Vector([bend.dot(torque_here), turn, R::ZERO])
            }
        };
        moves.turns[s] = moves.turns[s] + turn.times(eases.turns[s]);
        let above = &mut wrenches[PARENT[s]];
        *above = Wrench { force: above.force + force, torque: above.torque + torque };
    }
    moves.root = wrenches[0].force.times(eases.root);
    moves.turns[0] = wrenches[0].torque.times(eases.turns[0]);
    moves
}
