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
    /// The line's length squared, and one over it.
    squared: R,
    inverse: R,
    /// How far toward the thick end the nearest ball is from the foot of the way there, for each metre of that way, as
    /// a share of the line.
    slant: R,
    /// How deep its flesh gives.
    pub gives: R,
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
        Self {
            from,
            along,
            radius,
            taper,
            squared,
            inverse,
            slant: taper * inverse / straight,
            gives: R::ZERO,
        }
    }

    /// What its body gave it.
    pub fn numbers(&self) -> impl Iterator<Item = R> + use<R> {
        let Self { from, along, radius, taper, gives, .. } = *self;
        from.0.into_iter().chain(along.0).chain([radius, taper, gives])
    }

    /// A body's, by [`ProxyId`].
    pub fn all(body: &Body) -> [Self; CAPSULES] {
        let mut capsules = std::array::from_fn(|c| Self::new(body.proxy(ProxyId::ALL[c])));
        // The cook gives a capsule one region over all of it, or none.
        for region in body.soft() {
            let gives = &mut capsules[region.proxy.index()].gives;
            *gives = gives.max(R::of(region.compression_m));
        }
        capsules
    }

    /// It, ending `share` of the way along.
    pub fn up_to(&self, share: R) -> Self {
        let whole = Self::between(self.from, self.along.times(share), self.radius, self.thick(share));
        Self { gives: self.gives, ..whole }
    }

    pub fn squared(&self) -> R {
        self.squared
    }

    /// The box round it, in the space that its line is told in.
    pub fn bounds(&self, line: &Line<R>) -> Bounds<R> {
        let round = |at: Vector<R>, radius: R| Bounds { least: at, most: at }.widened(radius);
        round(line.from, self.radius).with(&round(line.from + line.along, self.radius + self.taper))
    }

    /// How far apart two places on its line are.
    pub fn run(&self, from: R, to: R) -> R {
        ((from - to) * (from - to) * self.squared).sqrt()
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

/// A box along the group's axes that holds something.
#[derive(Clone, Copy, Debug, Default)]
pub(crate) struct Bounds<R> {
    least: Vector<R>,
    most: Vector<R>,
}

impl<R: Real> Bounds<R> {
    /// The box that reaches so far from its middle.
    pub fn round(middle: Vector<R>, reach: Vector<R>) -> Self {
        Self { least: middle - reach, most: middle + reach }
    }

    /// The box round both.
    pub fn with(&self, other: &Self) -> Self {
        let each = |a: Vector<R>, b: Vector<R>, of: fn(R, R) -> R| {
            Vector(std::array::from_fn(|k| of(a.0[k], b.0[k])))
        };
        Self { least: each(self.least, other.least, R::min), most: each(self.most, other.most, R::max) }
    }

    pub fn widened(&self, by: R) -> Self {
        Self { least: Vector(self.least.0.map(|x| x - by)), most: Vector(self.most.0.map(|x| x + by)) }
    }

    pub fn meets(&self, other: &Self) -> bool {
        (0..3).all(|k| self.least.0[k] < other.most.0[k] && other.least.0[k] < self.most.0[k])
    }

    /// What's in the two is at least this far apart. Below zero it says nothing.
    pub fn apart(&self, other: &Self) -> R {
        let [a, b] = [self.least - other.most, other.least - self.most];
        a.0.into_iter().chain(b.0).fold(-R::ONE, R::max)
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
        Self::placed(&figure.capsules[c], figure, RIDDEN[c])
    }

    /// Where the pose has `capsule`, which rides segment `s` of `figure`.
    pub fn placed(capsule: &Capsule<R>, figure: &Figure<R>, s: usize) -> Self {
        Self { from: figure.point(s, capsule.from), along: figure.axes[s].out(capsule.along) }
    }

    /// The place `share` of the way along it.
    pub fn at(&self, share: R) -> Vector<R> {
        self.from + self.along.times(share)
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

/// The capsule of `segment` whose surface is nearest `point`, which is in the segment's own space. That is the one that an
/// anchor lies on, where a segment has two. None for a segment without.
pub(crate) fn touched<R: Real>(
    capsules: &[Capsule<R>; CAPSULES],
    segment: usize,
    point: Vector<R>,
) -> Option<(usize, Nearest<R>)> {
    let own = (0..CAPSULES).filter(|&c| RIDDEN[c] == segment);
    let all = own.map(|c| (c, capsules[c].nearest(&Line::own(&capsules[c]), point)));
    all.reduce(|a, b| if b.1.gap.abs() < a.1.gap.abs() { b } else { a })
}

/// How two capsules lie to each other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Between<'a, R> {
    capsules: [&'a Capsule<R>; 2],
    lines: [&'a Line<R>; 2],
    /// With r the way from the second line's beginning to the first's, and a and b the two lines: a·b, a·r, b·r, r·r.
    ab: R,
    ar: R,
    br: R,
    rr: R,
}

/// One of the balls of each of two capsules.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Balls<R> {
    /// Where along each line they are.
    pub shares: [R; 2],
    /// Their middles.
    pub at: [Vector<R>; 2],
    /// The way from the second to the first.
    pub apart: Vector<R>,
    /// How far they are off each other, below zero where they overlap.
    pub gap: R,
}

/// One way in which two capsules roll on each other.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Roll<R> {
    /// The slope's change with a move of the first's nearest place against the second's.
    pub force: Vector<R>,
    /// And with a turn of each.
    pub torques: [Vector<R>; 2],
    /// How the gap curves that way.
    pub curves: R,
}

impl<'a, R: Real> Between<'a, R> {
    pub fn new(capsules: [&'a Capsule<R>; 2], lines: [&'a Line<R>; 2]) -> Self {
        let [a, b] = [lines[0].along, lines[1].along];
        let r = lines[0].from - lines[1].from;
        Self { capsules, lines, ab: a.dot(b), ar: a.dot(r), br: b.dot(r), rr: r.squared() }
    }

    /// The two balls at those shares.
    pub fn balls(&self, shares: [R; 2]) -> Balls<R> {
        let at = [self.lines[0].at(shares[0]), self.lines[1].at(shares[1])];
        let way = at[0] - at[1];
        let far = way.length();
        let thick = self.capsules[0].thick(shares[0]) + self.capsules[1].thick(shares[1]);
        let apart = if far > R::of(NOWHERE) { way.times(R::ONE / far) } else { self.square() };
        Balls { shares, at, apart, gap: far - thick }
    }

    /// A way square to both lines, for two that lie in each other so that there's none between them. Which of the two is
    /// sent which way is all the same, but it has to be a whole one: a push with no direction moves nobody, however hard.
    fn square(&self) -> Vector<R> {
        let [a, b] = [self.lines[0].along, self.lines[1].along];
        let both = a.cross(b);
        if both.squared() > a.squared() * b.squared() * R::of(PARALLEL) {
            return both.times(R::ONE / both.length());
        }
        let long = if a.squared() > b.squared() { a } else { b };
        // Of the axes, the one that it leans to least.
        let least = (0..3).fold(0, |k, at| if long.0[at].abs() < long.0[k].abs() { at } else { k });
        let mut axis = Vector::default();
        axis.0[least] = R::ONE;
        let way = axis - long.times(long.0[least] / long.squared().max(R::of(NOWHERE * NOWHERE)));
        way.times(R::ONE / way.length())
    }

    /// The two that are nearest.
    ///
    /// How far two balls are off each other is a bowl over their two shares. Where its lowest place lies between the
    /// ends, the way between the two leans off square to each line by that capsule's taper. That gives both shares by
    /// how far the balls are apart, and that in turn. Otherwise it's at an end that the lowest place is beyond.
    pub fn nearest(&self) -> Balls<R> {
        let Self { capsules: [a, b], ab, ar, br, rr, .. } = *self;
        let whole = a.squared * b.squared;
        let cross = whole - ab * ab;
        let mut beyond = [true; 4];
        if cross > whole * R::of(PARALLEL) {
            let by = R::ONE / cross;
            let two = R::of(2.0);
            let (p, q) = (a.taper, b.taper);
            let lean = (p * p * b.squared + two * p * q * ab + q * q * a.squared) * by;
            if lean < R::of(0.99) {
                let square = rr - (ar * ar * b.squared - two * ar * br * ab + br * br * a.squared) * by;
                let apart = (square.max(R::ZERO) / (R::ONE - lean)).sqrt();
                let (x, y) = (ar - apart * p, br + apart * q);
                let shares = [(ab * y - b.squared * x) * by, (a.squared * y - ab * x) * by];
                beyond = [shares[0] < R::ZERO, shares[0] > R::ONE, shares[1] < R::ZERO, shares[1] > R::ONE];
                if beyond == [false; 4] {
                    return self.balls(shares);
                }
            }
        }
        let ends = [R::ZERO, R::ONE].map(|end| [self.across(0, end), self.across(1, end)]);
        let [[a0, b0], [a1, b1]] = ends;
        let mut nearest: Option<Balls<R>> = None;
        for (shares, _) in [a0, a1, b0, b1].into_iter().zip(beyond).filter(|(_, beyond)| *beyond) {
            let balls = self.balls(shares);
            if nearest.is_none_or(|nearest| balls.gap < nearest.gap) {
                nearest = Some(balls);
            }
        }
        nearest.unwrap_or_else(|| self.balls([R::ZERO; 2]))
    }

    /// The ball at `share` of capsule `one`, and the other's nearest to it.
    fn across(&self, one: usize, share: R) -> [R; 2] {
        let Self { capsules, ab, ar, br, rr, .. } = *self;
        let two = R::of(2.0);
        let (own, other, along, by) =
            if one == 0 { (capsules[0], capsules[1], ar, br) } else { (capsules[1], capsules[0], -br, -ar) };
        let foot = (by + share * ab) * other.inverse;
        let square = rr + share * (two * along + share * own.squared) - foot * foot * other.squared;
        let found = other.ball(foot, square.max(R::ZERO).sqrt());
        if one == 0 { [share, found] } else { [found, share] }
    }

    /// How the place where the two are nearest runs along them as they turn, by `balls`, which are the nearest.
    ///
    /// Their gap is the least over both shares, and that lets it shrink faster than a small move says: by half of
    /// gᵀ H⁻¹ g, with H how the gap curves over the shares and g how a move changes its slope along them. Each way that H
    /// curves in is a [`Roll`]. A share at its end stays there, and doesn't count.
    pub fn rolls(&self, balls: &Balls<R>) -> [Option<Roll<R>>; 2] {
        let n = balls.apart;
        let by = R::ONE / (balls.at[0] - balls.at[1]).length().max(R::of(NOWHERE));
        let mut across =
            [self.lines[0].along, self.lines[1].along].map(|along| along - n.times(n.dot(along)));
        for (across, share) in across.iter_mut().zip(balls.shares) {
            if share <= R::ZERO || share >= R::ONE {
                *across = Vector::default();
            }
        }
        // The gap's slope along the first share grows by a⊥·move / r + a × n · turn, and along the second by the same of b
        // the other way.
        let [a, b] = across;
        let (aa, bb, ab) = (a.squared() * by, b.squared() * by, -(a.dot(b) * by));
        let (half, off) = (R::of(0.5), (aa - bb) * R::of(0.5));
        let size = (off * off + ab * ab).sqrt();
        let steep = (aa + bb) * half + size;
        if steep <= R::of(NOWHERE) {
            return [None; 2];
        }
        let normal = a.cross(b).dot(n) * by;
        let flat = normal * normal / steep;
        // The way it's steep in, from whichever of the two forms loses nothing.
        let (x, y) = if off >= R::ZERO { (off + size, ab) } else { (ab, size - off) };
        let long = (x * x + y * y).sqrt();
        let (x, y) = if long > R::ZERO { (x / long, y / long) } else { (R::ONE, R::ZERO) };
        let turns = across.map(|across| across.cross(n));
        let roll = |x: R, y: R, curves: R| Roll {
            force: (a.times(x) - b.times(y)).times(by),
            torques: [turns[0].times(x), turns[1].times(-y)],
            curves,
        };
        let both = a.squared() > R::ZERO && b.squared() > R::ZERO;
        [Some(roll(x, y, steep)), both.then(|| roll(-y, x, flat))]
    }

    /// The balls at both ends of the stretch that the two lie side by side for.
    pub fn stretch(&self) -> [Balls<R>; 2] {
        let [a, b] = self.capsules;
        [R::ZERO, self.ab].map(|end| {
            let share = within((end - self.ar) * a.inverse);
            // The way from the second line's beginning, along it.
            let other = within((self.br + self.ab * share) * b.inverse);
            self.balls([share, other])
        })
    }
}

/// How near parallel two lines are when their nearest places are sought at the ends alone: the sine of the angle between
/// them, squared.
const PARALLEL: f32 = 1e-5;
/// Two balls' middles nearer than this have no way between them that's more than rounding, in metres.
const NOWHERE: f32 = 1e-4;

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

    /// The least that two capsules' balls are off each other, by a search.
    fn least_between(x: &Capsule<f64>, y: &Capsule<f64>) -> f64 {
        least(|s| {
            let at = x.from + x.along.times(s);
            least(|t| (at - y.from - y.along.times(t)).length() - y.thick(t)) - x.thick(s)
        })
    }

    #[test]
    fn the_nearest_balls_of_two_are_the_nearest() {
        let mut dice = Dice(5);
        let (mut between, mut clear) = (0, 0);
        for k in 0..2000 {
            let (x, mut y) = (any(&mut dice), any(&mut dice));
            if k % 4 == 0 {
                // Side by side, or all but.
                let askew = [0.0, 1e-3, 1e-2][k / 4 % 3];
                let along = x.along.times(0.8) + Vector::of(dice.vector()).times(askew * 0.1);
                y = Capsule::between(x.from + Vector::of(dice.vector() * 0.2), along, y.radius, y.thick(1.0));
            } else {
                y.from = x.from + Vector::of(dice.vector() * 0.15);
            }
            let nearest = Between::new([&x, &y], [&Line::own(&x), &Line::own(&y)]).nearest();
            let wanted = least_between(&x, &y);
            // Of two that cross each other the balls have one middle, and no search finds how deep that is.
            if wanted < -(x.radius.min(x.thick(1.0)) + y.radius.min(y.thick(1.0))) + 1e-3 {
                continue;
            }
            assert!((nearest.gap - wanted).abs() < 2e-6, "{k}: {nearest:?}, not {wanted}: {x:?}, {y:?}");
            between += usize::from(nearest.shares.iter().all(|share| *share > 0.0 && *share < 1.0));

            // What the two boxes say is never more.
            let [a, b] = [&x, &y].map(|c| c.bounds(&Line::own(c)));
            assert!(a.apart(&b) < wanted.max(0.0) + 1e-9, "{k}: {} of {wanted}", a.apart(&b));
            assert_eq!(a.meets(&b), a.apart(&b) < 0.0, "{k}");
            clear += usize::from(!a.meets(&b));

            // The same in the number that a game uses.
            let single = |c: &Capsule<f64>| {
                let [from, along] = [c.from, c.along].map(|v| Vector::of(v.get()));
                Capsule::<f32>::between(from, along, c.radius.get(), c.thick(1.0).get())
            };
            let (x, y) = (single(&x), single(&y));
            let near = Between::new([&x, &y], [&Line::own(&x), &Line::own(&y)]).nearest().gap;
            assert!((f64::from(near) - wanted).abs() < 5e-5, "{k}: {near}, not {wanted}, in single numbers");
        }
        assert!(between > 50, "{between} between their ends");
        assert!(clear > 50, "{clear} with boxes that don't meet");
    }

    /// How much faster than its own two balls come nearer a pair does, to the second order of a move.
    #[test]
    fn a_pair_rolls_as_its_rolls_say() {
        let mut dice = Dice(9);
        let mut seen = [0; 3];
        for k in 0..12000 {
            let (x, y) = (any(&mut dice), any(&mut dice));
            let own = Line::own(&x);
            let start = Line { from: x.from + Vector::of(dice.vector() * 0.3), along: y.along };
            let (shift, turn) = (Vector::of(dice.vector()), Vector::of(dice.vector()).times(3.0));
            let middle = start.at(0.5);
            // The second, `t` of the way through a turn about its middle and a shift.
            let moved = |t: f64| {
                let axis = turn.times(1.0 / turn.length());
                let (sin, cos) = Real::sin_cos(turn.length() * t);
                let turned = |v: Vector<f64>| {
                    v.times(cos) + axis.cross(v).times(sin) + axis.times(axis.dot(v) * (1.0 - cos))
                };
                Line {
                    from: middle + turned(start.from - middle) + shift.times(t),
                    along: turned(start.along),
                }
            };
            let between = Between::new([&x, &y], [&own, &start]);
            let nearest = between.nearest();
            let rolls = between.rolls(&nearest);
            // Clear of two that lie side by side, and of lines that nearly meet.
            let crossed = (nearest.at[0] - nearest.at[1]).length() < 0.05;
            if crossed || rolls.iter().flatten().any(|roll| roll.curves < 0.02) {
                continue;
            }
            let small = 1e-4;
            // And of where a share comes to its end.
            let ends = |balls: &Balls<f64>| balls.shares.map(|share| share <= 0.0 || share >= 1.0);
            let mut same = true;
            let [before, now, after] = [-small, 0.0, small].map(|t| {
                let line = moved(t);
                let between = Between::new([&x, &y], [&own, &line]);
                let there = between.nearest();
                same &= ends(&there) == ends(&nearest);
                between.balls(nearest.shares).gap - there.gap
            });
            if !same {
                continue;
            }
            let found = (before - 2.0 * now + after) / (small * small);
            let told: f64 = (rolls.iter().flatten())
                .map(|roll| {
                    let at = shift + turn.cross(nearest.at[1] - middle);
                    let slope = roll.torques[1].dot(turn) - roll.force.dot(at);
                    slope * slope / roll.curves
                })
                .sum();
            assert!((told - found).abs() < 1e-2 * (1.0 + told), "{k}: {told}, not {found}: {nearest:?}");
            seen[rolls.iter().flatten().count()] += 1;
        }
        assert!(seen[1] > 100 && seen[2] > 100, "{seen:?}");
    }
}
