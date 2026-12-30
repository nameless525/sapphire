//! How much stiffer a joint is than its pose weight says, while something pulls on what hangs from it.
//!
//! A pulled arm swings on an arc, which a step's slopes leave out, so a step along them overshoots. The second
//! derivative of the pulls' work has a part for each two joints on one path. With `G` the sum of force ⊗ way over the
//! pulls below a joint, the way being from that joint, the part of a joint and one above it is at most the size of
//! `K = tr(G) I − Gᵀ` of the lower. So a joint's row of that derivative sums to at most its own `K` once for each joint
//! from the pelvis to it, and once each `K` below it. A diagonal of that size makes the step's matrix positive
//! (Gershgorin). [`CURVATURE`] of it is added here.
//!
//! **The root's own two limits are round as well:** its reach is a ball and its lean a cone. Pressed against one, it goes
//! along it, and a straight step along a round wall leads off it by the push over the radius. All of that is added.
//!
//! It only shortens a step, and where a solve ends doesn't depend on it while every goal has its full weight. A goal
//! that's under way pulls by how its bodies give in the matrix, so with these joints as stiff as they are here.

use crate::figure::{Eases, Figure, PARENT, PATH, SEGMENTS};
use crate::maths::Vector;
use crate::real::Real;
use crate::rows::{Push, Row, Unit};
use crate::tuning::{CURVATURE, ROOT_LEAN, ROOT_REACH};

/// The pulls at a segment and below it.
#[derive(Clone, Copy, Debug, Default)]
struct Pulls<R> {
    force: Vector<R>,
    /// Force ⊗ way from the pelvis, a row for each part of the force.
    moment: [Vector<R>; 3],
}

impl<R: Real> Pulls<R> {
    fn add(&mut self, force: Vector<R>, moment: [Vector<R>; 3]) {
        self.force = self.force + force;
        for (to, more) in self.moment.iter_mut().zip(moment) {
            *to = *to + more;
        }
    }

    /// The size of `K` at a joint that is `from` the pelvis.
    fn size(&self, from: Vector<R>) -> R {
        let about: [_; 3] = std::array::from_fn(|k| self.moment[k] - from.times(self.force.0[k]));
        let trace = about[0].0[0] + about[1].0[1] + about[2].0[2];
        about.iter().fold(trace * trace, |sum, row| sum + row.squared()).sqrt()
    }
}

/// How easily `figure`, the problem's `member`, moves while `rows` pull as they did in the last step.
pub(crate) fn stiffened<R: Real>(figure: &Figure<R>, member: usize, rows: &[Row<R>]) -> Eases<R> {
    let mut pulls = [Pulls::default(); SEGMENTS];
    let mut pulled = 0u32;
    for row in rows.iter().filter(|row| row.pull != R::ZERO) {
        let Push::Ends(ends) = &row.push else { continue };
        for end in ends.iter().flatten().filter(|end| end.on.member() == member) {
            let Some(from) = end.from else { continue };
            let force = end.wrench.force.times(row.pull);
            pulls[end.on.segment()].add(force, force.0.map(|part| from.times(part)));
            pulled |= PATH[end.on.segment()];
        }
    }
    let mut eases = figure.eases;
    for row in rows.iter().filter(|row| row.pull > R::ZERO && row.root_limit() == Some(member)) {
        let (ease, radius) = match row.unit {
            Unit::Metres => (&mut eases.root, ROOT_REACH),
            Unit::Radians => (&mut eases.turns[0], ROOT_LEAN),
        };
        *ease = *ease / (R::ONE + *ease * row.pull * R::of(1.0 / radius));
    }
    let mut below = [R::ZERO; SEGMENTS];
    for s in (0..SEGMENTS).rev().filter(|s| pulled >> s & 1 != 0) {
        let mut own = R::ZERO;
        if figure.turning >> s & 1 != 0 {
            own = pulls[s].size(figure.past_pelvis(s));
            let depth = (figure.turning & PATH[s]).count_ones();
            let stiffer = (own * R::of(depth as f32) + below[s]) * R::of(CURVATURE);
            let ease = eases.turns[s];
            eases.turns[s] = ease / (R::ONE + ease * stiffer);
        }
        if s > 0 {
            let (above, parent) = (pulls[s], PARENT[s]);
            pulls[parent].add(above.force, above.moment);
            below[parent] = below[parent] + below[s] + own;
        }
    }
    eases
}
