//! How far a solve may take somebody.

use crate::capsule::{Line, RIDDEN};
use crate::figure::{Figure, SEGMENTS};
use crate::maths::{Axes, Motion, Vector};
use crate::real::Real;

/// A share of a step under which it's as good as none: whoever may take no more has gone as far as they may.
pub(crate) const HARDLY: f32 = 1.0 / 16.0;

/// Where a member's segments were as the solve began.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Began<R> {
    at: [Vector<R>; SEGMENTS],
    axes: [Axes<R>; SEGMENTS],
}

impl<R: Real> Began<R> {
    pub fn of(figure: &Figure<R>) -> Self {
        Self { at: figure.at, axes: figure.axes }
    }

    /// How much of `share` of a step that moves each segment of `figure` by `motions` it may take, if no point of its body is
    /// to be farther than `pace` from where it began. What counts is where it is, and not how it came there: the first step
    /// of a solve often goes too far, and the next ones come back.
    pub fn within(&self, figure: &Figure<R>, motions: &[Motion<R>; SEGMENTS], pace: R, mut share: R) -> R {
        for (c, capsule) in figure.capsules.iter().enumerate() {
            let s = RIDDEN[c];
            let (line, motion) = (Line::of(figure, c), &motions[s]);
            let began = Line::own(capsule);
            let turned = self.turned(figure, s);
            // On a segment one end of a capsule goes farthest, and its skin goes by the turn beyond.
            for end in [R::ZERO, R::ONE] {
                let at = line.at(end);
                let gone = at - (self.at[s] + self.axes[s].out(began.at(end)));
                let (way, thick) = (motion.at(at - figure.at[0]), capsule.thick(end));
                let far = |share: R| {
                    (gone + way.times(share)).length() + (turned + motion.turns.times(share)).length() * thick
                };
                // A step goes straight and a limb round, which may leave it a hair past the bound.
                let most = pace.max(far(R::ZERO));
                if far(share) <= most {
                    continue;
                }
                // The way is no farther anywhere between two shares than at one of them. Halved 10 times it's as good as exact.
                let (mut near, mut past) = (R::ZERO, share);
                for _ in 0..10 {
                    let middle = (near + past) * R::of(0.5);
                    if far(middle) > most { past = middle } else { near = middle }
                }
                share = near;
            }
        }
        share
    }

    /// The turn of segment `s` since it began, as its sine about its axis.
    fn turned(&self, figure: &Figure<R>, s: usize) -> Vector<R> {
        let (then, now) = (&self.axes[s], &figure.axes[s]);
        let turns = (0..3).map(|k| then.0[k].cross(now.0[k]));
        turns.fold(Vector::default(), |sum, turn| sum + turn).times(R::of(0.5))
    }
}
