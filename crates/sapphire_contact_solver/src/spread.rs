//! What a pull at any place of a member moves, without writing down how each joint takes part.
//!
//! A pull at a segment turns every joint from it to the pelvis, and how the whole body answers is one symmetric 6×6: the
//! sum over those joints of what each gives. So a member's are summed once from the root out. The way a pull at one
//! segment moves another is the sum at the last joint that both hang from. This is the operational-space inertia of
//! articulated bodies (PV-OSIMr: Sathya, Decré and Swevers 2024), with a pose's eases for masses.

use crate::figure::{Eases, Figure, Joint, PARENT, SEGMENTS, fork};
use crate::maths::{Motion, Vector, Wrench};
use crate::real::Real;
use crate::rows::Push;

/// The [`Motion`] that a [`Wrench`] of 1 gives, for each of the wrench's six parts. Symmetric, so its two halves on the
/// diagonal hold `xx, xy, xz, yy, yz, zz`.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Spread<R> {
    moves_by_force: [R; 6],
    /// Row by row: how the part of a move grows with the torque's. Turned over, it's the turn by the force.
    moves_by_torque: [[R; 3]; 3],
    turns_by_torque: [R; 6],
}

/// Where each entry of a symmetric 3×3 is held.
const HELD: [[usize; 3]; 3] = [[0, 1, 2], [1, 3, 4], [2, 4, 5]];
const DIAGONAL: [usize; 3] = [0, 3, 5];

fn symmetric<R: Real>(held: &[R; 6], v: Vector<R>) -> Vector<R> {
    Vector(HELD.map(|[x, y, z]| held[x] * v.0[0] + held[y] * v.0[1] + held[z] * v.0[2]))
}

/// Adds `by` · `a` `aᵀ`.
fn add_square<R: Real>(held: &mut [R; 6], a: Vector<R>, by: R) {
    let [x, y, z] = a.0;
    let [bx, by, bz] = [x * by, y * by, z * by];
    for (to, more) in held.iter_mut().zip([bx * x, bx * y, bx * z, by * y, by * z, bz * z]) {
        *to = *to + more;
    }
}

impl<R: Real> Spread<R> {
    /// How a member's pelvis answers, by itself.
    pub fn of_root(moves: R, turns: R) -> Self {
        let mut spread = Self::default();
        for at in DIAGONAL {
            (spread.moves_by_force[at], spread.turns_by_torque[at]) = (moves, turns);
        }
        spread
    }

    pub fn answer(&self, wrench: &Wrench<R>) -> Motion<R> {
        let (f, t) = (wrench.force, wrench.torque);
        let mixed = &self.moves_by_torque;
        let by_torque = Vector(mixed.map(|row| Vector(row).dot(t)));
        let by_force = Vector(std::array::from_fn(|k| {
            mixed[0][k] * f.0[0] + mixed[1][k] * f.0[1] + mixed[2][k] * f.0[2]
        }));
        Motion {
            moves: symmetric(&self.moves_by_force, f) + by_torque,
            turns: by_force + symmetric(&self.turns_by_torque, t),
        }
    }

    /// Adds `by` times the square of `motion`.
    pub fn add(&mut self, motion: &Motion<R>, by: R) {
        add_square(&mut self.moves_by_force, motion.moves, by);
        add_square(&mut self.turns_by_torque, motion.turns, by);
        for (row, x) in self.moves_by_torque.iter_mut().zip(motion.moves.0) {
            let x = x * by;
            for (to, y) in row.iter_mut().zip(motion.turns.0) {
                *to = *to + x * y;
            }
        }
    }

    /// Adds a joint that is `from` the pelvis and turns every way with the same `ease`: [`Self::add`] for each of three
    /// axes, whichever they are.
    fn add_ball(&mut self, from: Vector<R>, ease: R) {
        let [x, y, z] = from.0;
        let [ex, ey, ez] = [x * ease, y * ease, z * ease];
        let (xx, yy, zz) = (ex * x, ey * y, ez * z);
        for (to, more) in
            self.moves_by_force.iter_mut().zip([yy + zz, -(ex * y), -(ex * z), xx + zz, -(ey * z), xx + yy])
        {
            *to = *to + more;
        }
        for at in DIAGONAL {
            self.turns_by_torque[at] = self.turns_by_torque[at] + ease;
        }
        let mixed = &mut self.moves_by_torque;
        for (row, column, more) in [(0, 1, -ez), (0, 2, ey), (1, 0, ez), (1, 2, -ex), (2, 0, -ey), (2, 1, ex)]
        {
            mixed[row][column] = mixed[row][column] + more;
        }
    }

    /// It, with the joint of segment `s` below it.
    fn below(mut self, figure: &Figure<R>, s: usize, ease: R) -> Self {
        let from = figure.past_pelvis(s);
        match figure.joints[s] {
            Joint::Held => {}
            Joint::Ball => self.add_ball(from, ease),
            Joint::Hinge { axis, along, turns, .. } => {
                let [bend, turn] = figure.hinge_axes(s, axis, along);
                self.add(&Motion::about(from, bend), ease);
                if turns {
                    self.add(&Motion::about(from, turn), ease);
                }
            }
        }
        self
    }
}

/// Fills `out` for those of `segments` (a bit each, with all above them) that hang below the pelvis, from what `out` has
/// for the pelvis itself.
pub(crate) fn spread_below<R: Real>(
    figure: &Figure<R>,
    eases: &Eases<R>,
    segments: u32,
    out: &mut [Spread<R>; SEGMENTS],
) {
    for s in 1..SEGMENTS {
        if segments >> s & 1 != 0 {
            out[s] = out[PARENT[s]].below(figure, s, eases.turns[s]);
        }
    }
}

/// Fills `out` for those of `segments` (a bit each, with all above them).
pub(crate) fn spread<R: Real>(
    figure: &Figure<R>,
    eases: &Eases<R>,
    segments: u32,
    out: &mut [Spread<R>; SEGMENTS],
) {
    out[0] = Spread::of_root(eases.root, eases.turns[0]);
    spread_below(figure, eases, segments, out);
}

impl<R: Real> Push<R> {
    /// How far a pull of 1 at its ends brings them, by what each segment `spreads`, and how far it moves both by
    /// themselves: more, where two ends of one body go along with each other. A limit's is its own joints' alone.
    pub fn give(&self, spreads: &[[Spread<R>; SEGMENTS]]) -> [R; 2] {
        let Self::Ends(ends) = self else { return [R::ZERO; 2] };
        let own = ends.iter().flatten().fold(R::ZERO, |sum, end| {
            sum + end.wrench.dot(&spreads[end.on.member()][end.on.segment()].answer(&end.wrench))
        });
        match ends {
            [Some(a), Some(b)] if a.on.member() == b.on.member() => {
                let across = &spreads[a.on.member()][fork(a.on.segment(), b.on.segment())];
                let both = a.wrench.dot(&across.answer(&b.wrench));
                [own + both + both, own]
            }
            _ => [own; 2],
        }
    }
}
