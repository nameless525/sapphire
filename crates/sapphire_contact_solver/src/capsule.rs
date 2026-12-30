//! A body's capsules, and where two of them, or one and a point, are nearest.
//!
//! A capsule has a radius at each end, so it's the hull of the balls along its middle line. How far off something is, is
//! the least of what it is off any of those balls. The nearest ball isn't the one that the nearest point of the line is
//! the middle of: it lies a little toward the thick end. That's worked out here and not searched for.

use sapphire_body::{Body, BodyProxy, ProxyId};

use crate::figure::Figure;
use crate::maths::Vector;
use crate::real::Real;

pub(crate) const CAPSULES: usize = ProxyId::COUNT;

/// The segment that each capsule rides.
pub(crate) const RIDDEN: [usize; CAPSULES] = {
    let mut segments = [0; CAPSULES];
    let mut c = 0;
    while c < CAPSULES {
        segments[c] = ProxyId::ALL[c].segment().index();
        c += 1;
    }
    segments
};

/// A capsule in its segment's own space.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Capsule<R> {
    /// One end of its middle line, and the way from there to the other.
    pub from: Vector<R>,
    pub along: Vector<R>,
    /// Its radius at the first end, and how much more it is at the other.
    pub radius: R,
    pub taper: R,
    /// One over the square of the line's length.
    inverse: R,
    /// How far toward the thick end the nearest ball is from the foot of the way there, for each metre of that way, as
    /// a share of the line.
    slant: R,
}

impl<R: Real> Capsule<R> {
    pub fn new(proxy: &BodyProxy) -> Self {
        let [from, to] = [proxy.a, proxy.b].map(|end| Vector(end.map(R::of)));
        Self::between(from, to - from, R::of(proxy.radius_a), R::of(proxy.radius_b))
    }

    pub fn between(from: Vector<R>, along: Vector<R>, radius: R, other: R) -> Self {
        let squared = along.squared().max(R::of(SHORTEST * SHORTEST));
        let (inverse, taper) = (R::ONE / squared, other - radius);
        // Where one end's ball holds the other's, that ball is all there is, and this sends every place to it.
        let straight = (R::ONE - taper * taper * inverse).max(R::of(1e-6)).sqrt();
        Self { from, along, radius, taper, inverse, slant: taper * inverse / straight }
    }

    /// A body's, by [`ProxyId`].
    pub fn all(body: &Body) -> [Self; CAPSULES] {
        std::array::from_fn(|c| Self::new(body.proxy(ProxyId::ALL[c])))
    }

    /// How thick it is `share` of the way along.
    pub fn thick(&self, share: R) -> R {
        self.radius + self.taper * share
    }

    /// The share of the way along where the ball is that's nearest to what is `foot` along it and `away` from its line.
    fn ball(&self, foot: R, away: R) -> R {
        within(foot + self.slant * away)
    }

    /// The nearest place on it to `point`, both in the space that its line is told in as `line`.
    pub fn nearest(&self, line: &Line<R>, point: Vector<R>) -> Nearest<R> {
        let by = point - line.from;
        let foot = by.dot(line.along) * self.inverse;
        let share = self.ball(foot, (by - line.along.times(foot)).length());
        let way = by - line.along.times(share);
        let far = way.length();
        Nearest { share, way, far, gap: far - self.thick(share) }
    }
}

/// A capsule's middle line in some other space than its own.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Line<R> {
    pub from: Vector<R>,
    pub along: Vector<R>,
}

impl<R: Real> Line<R> {
    /// Where the pose has capsule `c` of `figure`, in the group's frame.
    pub fn of(figure: &Figure<R>, c: usize) -> Self {
        let (capsule, s) = (&figure.capsules[c], RIDDEN[c]);
        Self { from: figure.point(s, capsule.from), along: figure.axes[s].out(capsule.along) }
    }

    /// The capsule's own line, in its own space.
    pub fn own(capsule: &Capsule<R>) -> Self {
        Self { from: capsule.from, along: capsule.along }
    }
}

/// Where a point is nearest to a capsule.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Nearest<R> {
    /// The ball's place along the line, from 0 to 1.
    pub share: R,
    /// From the ball's middle to the point, and how long that is.
    pub way: Vector<R>,
    pub far: R,
    /// How far off the capsule the point is, below zero inside.
    pub gap: R,
}

/// The shortest middle line there is, in metres. A shorter one is a ball.
const SHORTEST: f32 = 3e-5;

fn within<R: Real>(share: R) -> R {
    share.max(R::ZERO).min(R::ONE)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::Dice;

    /// The least of `f` between 0 and 1. It has one lowest place.
    fn least(f: impl Fn(f64) -> f64) -> f64 {
        let (mut low, mut high) = (0.0, 1.0);
        for _ in 0..60 {
            let [a, b] = [low + (high - low) * 0.4, low + (high - low) * 0.6];
            if f(a) < f(b) { high = b } else { low = a }
        }
        f(low).min(f(0.0)).min(f(1.0))
    }

    /// A capsule of any taper, up to one that is all its thick end's ball.
    fn any(dice: &mut Dice) -> Capsule<f64> {
        let radii = [dice.next(), dice.next()].map(|r| f64::from(0.06 + 0.05 * r));
        Capsule::between(
            Vector::of(dice.vector()),
            Vector::of(dice.vector() * (0.12 + 0.12 * dice.next())),
            radii[0],
            radii[1],
        )
    }

    #[test]
    fn the_nearest_ball_is_the_nearest() {
        let mut dice = Dice(3);
        let (mut on_the_side, mut one_ball) = (0, 0);
        for _ in 0..3000 {
            let capsule = any(&mut dice);
            let line = Line::own(&capsule);
            let point = capsule.from + Vector::of(dice.vector() * 0.3);
            let nearest = capsule.nearest(&line, point);
            let off =
                |share: f64| (point - line.from - line.along.times(share)).length() - capsule.thick(share);
            let wanted = least(off);
            on_the_side += usize::from(nearest.share > 0.0 && nearest.share < 1.0);
            one_ball += usize::from(capsule.taper * capsule.taper > capsule.along.squared());
            assert!((nearest.gap - wanted).abs() < 1e-7, "{capsule:?}: {nearest:?}, not {wanted}");
            assert!((off(nearest.share) - nearest.gap).abs() < 1e-12);
        }
        assert!(on_the_side > 500 && one_ball > 100, "{on_the_side} and {one_ball}");
    }
}
