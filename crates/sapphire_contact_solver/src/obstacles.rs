//! What stands in the world: bodies keep out of it, and nothing pushes it.
//!
//! A capsule is off a round obstacle as it is off another capsule. How far its balls are off a box is a bowl over their
//! line as well, made of pieces: between two places where the line passes the plane of a face, one part of the box is
//! nearest, a face, an edge or a corner. Each piece's lowest place is worked out, and there are seven at most.

use crate::capsule::{Balls, Between, Bounds, Capsule, Line, Roll};
use crate::maths::{Axes, Rotation, Vector};
use crate::problem::{Obstacle, Solid};
use crate::real::Real;

/// The most in a problem: a contact says of each with a bit whether it touches it.
pub(crate) const MOST: usize = 64;

/// An obstacle, ready to use.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Standing<R> {
    shape: Shape<R>,
    pub bounds: Bounds<R>,
    key: u64,
}

#[derive(Clone, Copy, Debug)]
enum Shape<R> {
    Round { capsule: Capsule<R>, line: Line<R> },
    Block { at: Vector<R>, axes: Axes<R>, half: Vector<R> },
}

impl<R: Real> Standing<R> {
    pub fn new(obstacle: &Obstacle) -> Self {
        let at = Vector::of(obstacle.at.translation);
        let axes = Rotation::of(obstacle.at.rotation).axes();
        let (shape, bounds) = match obstacle.shape {
            Solid::Capsule { half, radius } => {
                let (half, radius) = (axes.0[1].times(R::of(half)), R::of(radius));
                let capsule = Capsule::between(at - half, half + half, radius, radius);
                let line = Line::own(&capsule);
                (Shape::Round { capsule, line }, capsule.bounds(&line))
            }
            Solid::Box { half } => {
                let half = Vector::of(half);
                let reach = std::array::from_fn(|k| {
                    axes.0.iter().zip(half.0).fold(R::ZERO, |sum, (axis, half)| sum + axis.0[k].abs() * half)
                });
                (Shape::Block { at, axes, half }, Bounds::round(at, Vector(reach)))
            }
        };
        Self { shape, bounds, key: obstacle.key }
    }

    pub fn key(&self) -> u64 {
        self.key
    }

    /// Whether `point` is less than `by` off it, or in it.
    pub fn is_near(&self, point: Vector<R>, by: R) -> bool {
        match &self.shape {
            Shape::Round { capsule, line } => capsule.nearest(line, point).gap < by,
            Shape::Block { at, axes, half } => {
                let point = axes.own(point - *at);
                (point - held(point, *half)).squared() < by * by
            }
        }
    }

    /// `capsule`, which is where `line` has it, against this.
    pub fn against<'a>(&'a self, capsule: &'a Capsule<R>, line: &'a Line<R>) -> Meeting<'a, R> {
        match &self.shape {
            Shape::Round { capsule: other, line: own } => {
                Meeting::Two(Between::new([capsule, other], [line, own]))
            }
            Shape::Block { at, axes, half } => {
                let own = Line { from: axes.own(line.from - *at), along: axes.own(line.along) };
                Meeting::Block(OnBlock { capsule, line, axes, half: *half, own })
            }
        }
    }
}

/// How a capsule lies to what it may meet.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Meeting<'a, R> {
    Two(Between<'a, R>),
    Block(OnBlock<'a, R>),
}

impl<R: Real> Meeting<'_, R> {
    /// The capsule's ball that's nearest, and the place that's nearest to it: another's ball, or a point of a box.
    pub fn nearest(&self) -> Balls<R> {
        match self {
            Self::Two(two) => two.nearest(),
            Self::Block(block) => block.nearest(),
        }
    }

    /// The same at both ends of the stretch that the two lie side by side for, with `nearest` as [`Self::nearest`] has it.
    pub fn stretch(&self, nearest: &Balls<R>) -> [Balls<R>; 2] {
        match self {
            Self::Two(two) => two.stretch(),
            Self::Block(block) => block.stretch(nearest),
        }
    }

    /// See [`Between::rolls`].
    pub fn rolls(&self, nearest: &Balls<R>) -> [Option<Roll<R>>; 2] {
        match self {
            Self::Two(two) => two.rolls(nearest),
            Self::Block(block) => block.rolls(nearest),
        }
    }
}

/// How a capsule lies to a box.
#[derive(Clone, Copy, Debug)]
pub(crate) struct OnBlock<'a, R> {
    capsule: &'a Capsule<R>,
    line: &'a Line<R>,
    axes: &'a Axes<R>,
    half: Vector<R>,
    /// Its middle line in the box's own space.
    own: Line<R>,
}

/// The place of a box that's nearest to `point`, both in its own space: the point itself if it's inside.
fn held<R: Real>(point: Vector<R>, half: Vector<R>) -> Vector<R> {
    Vector(std::array::from_fn(|k| point.0[k].max(-half.0[k]).min(half.0[k])))
}

impl<R: Real> OnBlock<'_, R> {
    fn nearest(&self) -> Balls<R> {
        // Where the line passes the plane of a face, in order.
        let mut cuts = [R::ZERO; 8];
        let mut last = 0;
        for k in 0..3 {
            for half in [-self.half.0[k], self.half.0[k]] {
                let share = (half - self.own.from.0[k]) / self.own.along.0[k];
                // Along the plane it's no number, or no end of them.
                if share > R::ZERO && share < R::ONE {
                    last += 1;
                    let mut at = last;
                    while cuts[at - 1] > share {
                        cuts[at] = cuts[at - 1];
                        at -= 1;
                    }
                    cuts[at] = share;
                }
            }
        }
        cuts[last + 1] = R::ONE;
        let mut nearest: Option<Balls<R>> = None;
        for piece in cuts[..last + 2].windows(2) {
            let Some(share) = self.lowest(piece[0], piece[1]) else { return self.way_out() };
            let Some(balls) = self.off(share) else { return self.way_out() };
            if nearest.is_none_or(|nearest| balls.gap < nearest.gap) {
                nearest = Some(balls);
            }
        }
        nearest.unwrap_or_else(|| self.way_out())
    }

    /// Where the ball is that's nearest between two shares, of which one part of the box is nearest to all between them.
    /// None where they're inside.
    fn lowest(&self, low: R, high: R) -> Option<R> {
        let middle = self.own.at((low + high) * R::of(0.5));
        // The line, and its way from that part, along the axes that the part is square to.
        let (mut along, mut from, mut outside) = (Vector::default(), Vector::default(), false);
        for k in 0..3 {
            let half = self.half.0[k];
            if middle.0[k].abs() > half {
                let face = if middle.0[k] > R::ZERO { half } else { -half };
                (along.0[k], from.0[k], outside) = (self.own.along.0[k], self.own.from.0[k] - face, true);
            }
        }
        if !outside {
            return None;
        }
        let (squared, taper) = (along.squared(), self.capsule.taper);
        let lean = squared - taper * taper;
        let share = if lean > squared * R::of(1e-6) {
            // Square to the line but for the taper, as with a capsule and a point.
            let foot = -from.dot(along) / squared;
            let away = (from + along.times(foot)).length();
            foot + taper * away / (squared * lean).sqrt()
        } else if taper > R::ZERO {
            // The balls grow faster than they go off.
            high
        } else {
            low
        };
        Some(share.max(low).min(high))
    }

    /// The ball there, and the place of the box that's nearest to its middle. None where that's inside.
    fn off(&self, share: R) -> Option<Balls<R>> {
        let at = self.own.at(share);
        let way = at - held(at, self.half);
        let far = way.length();
        (far > R::of(NOWHERE)).then(|| self.balls(share, way.times(R::ONE / far), far))
    }

    /// The ball at `share`, whose middle is `far` out of the box along `out`, which is told in the box's own space.
    fn balls(&self, share: R, out: Vector<R>, far: R) -> Balls<R> {
        let (at, apart) = (self.line.at(share), self.axes.out(out));
        let gap = far - self.capsule.thick(share);
        Balls { shares: [share, R::ZERO], at: [at, at - apart.times(far)], apart, gap }
    }

    /// For a capsule whose middle line goes into the box: the ball that's deepest behind the face through which all of it
    /// is out soonest.
    fn way_out(&self) -> Balls<R> {
        let mut soonest: Option<Balls<R>> = None;
        for k in 0..3 {
            for side in [R::ONE, -R::ONE] {
                let out = Vector::unit(k).times(side);
                let [a, b] = self.beside(out).map(|share| self.behind(share, out));
                let deepest = if b.gap < a.gap { b } else { a };
                if soonest.is_none_or(|soonest| deepest.gap > soonest.gap) {
                    soonest = Some(deepest);
                }
            }
        }
        soonest.unwrap_or_else(|| self.balls(R::ZERO, Vector::unit(1), R::ZERO))
    }

    /// The ball at `share` against the face that `out` is the way out of.
    fn behind(&self, share: R, out: Vector<R>) -> Balls<R> {
        let half = Vector(out.0.map(R::abs)).dot(self.half);
        self.balls(share, out, self.own.at(share).dot(out) - half)
    }

    /// The ends of the stretch of the line that is beside the part of the box which `out` is the way out of: between the
    /// faces that this doesn't lean to. Both are one where there is none.
    fn beside(&self, out: Vector<R>) -> [R; 2] {
        let (mut low, mut high) = (R::ZERO, R::ONE);
        for k in (0..3).filter(|&k| out.0[k].abs() < R::of(LEANS)) {
            let (from, along, half) = (self.own.from.0[k], self.own.along.0[k], self.half.0[k]);
            let [a, b] = [(-half - from) / along, (half - from) / along];
            // Along the two planes these are no numbers, or no end of them, and `max` and `min` then keep what they had.
            low = a.min(b).max(low);
            high = a.max(b).min(high);
        }
        if low < high { [low, high] } else { [low.min(R::ONE); 2] }
    }

    fn stretch(&self, nearest: &Balls<R>) -> [Balls<R>; 2] {
        let out = self.axes.own(nearest.apart);
        let inside = nearest.gap + self.capsule.thick(nearest.shares[0]) <= R::of(NOWHERE);
        self.beside(out).map(|share| {
            let off = if inside { None } else { self.off(share) };
            off.unwrap_or_else(|| self.behind(share, out))
        })
    }

    /// On a face nothing rolls: it's as far out all along. An edge is a capsule without a radius, and a corner a short one.
    fn rolls(&self, nearest: &Balls<R>) -> [Option<Roll<R>>; 2] {
        let out = self.axes.own(nearest.apart);
        let mut flat = (0..3).filter(|&k| out.0[k].abs() < R::of(LEANS));
        let edge = match (flat.next(), flat.next()) {
            (Some(_), Some(_)) => return [None; 2],
            (Some(k), None) => self.axes.0[k].times(self.half.0[k]),
            (None, _) => Vector::default(),
        };
        let edge = Capsule::between(nearest.at[1] - edge, edge + edge, R::ZERO, R::ZERO);
        let own = Line::own(&edge);
        let balls = Balls { shares: [nearest.shares[0], R::of(0.5)], ..*nearest };
        Between::new([self.capsule, &edge], [self.line, &own]).rolls(&balls)
    }
}

/// A way out that leans less than this to an axis is square to it, as the cosine.
const LEANS: f32 = 1e-3;
/// A middle nearer to a box than this has no way out of it but a face's, in metres.
const NOWHERE: f32 = 1e-5;

#[cfg(test)]
mod tests {
    use super::*;
    use crate::common::Dice;
    use sapphire_body::Frame;
    use sapphire_math::Vec3;
    use sapphire_math::det::quat_normalize;

    /// A box anywhere near, turned anyhow, and some of them thin.
    fn block(dice: &mut Dice) -> Obstacle {
        let [x, y, z] = [dice.next(), dice.next(), dice.next()].map(|size| 0.16 + 0.14 * size);
        let turn = sapphire_math::Quat::from_xyzw(dice.next(), dice.next(), dice.next(), dice.next());
        let at = Frame { translation: dice.vector() * 0.1, rotation: quat_normalize(turn) };
        Obstacle { shape: Solid::Box { half: Vec3::new(x, y * 0.3, z) }, at, key: 0 }
    }

    fn limb(dice: &mut Dice) -> Capsule<f64> {
        let radii = [dice.next(), dice.next()].map(|r| f64::from(0.05 + 0.03 * r));
        let along = Vector::of(dice.vector() * (0.12 + 0.12 * dice.next()));
        Capsule::between(Vector::of(dice.vector() * 0.4), along, radii[0], radii[1])
    }

    /// `point` in a box's own space, and half the box's size along an axis.
    fn own(obstacle: &Obstacle, point: Vector<f64>) -> Vector<f64> {
        Rotation::<f64>::of(obstacle.at.rotation).axes().own(point - Vector::of(obstacle.at.translation))
    }

    /// The same of a direction.
    fn own_way(obstacle: &Obstacle, way: Vector<f64>) -> Vector<f64> {
        Rotation::<f64>::of(obstacle.at.rotation).axes().own(way)
    }

    fn half(obstacle: &Obstacle, axis: usize) -> f64 {
        let Solid::Box { half } = obstacle.shape else { unreachable!() };
        f64::from(half[axis])
    }

    /// How far `point` is off a box, below zero inside: as far as to the nearest face.
    fn off(obstacle: &Obstacle, point: Vector<f64>) -> f64 {
        let at = own(obstacle, point);
        let past: [f64; 3] = std::array::from_fn(|k| at.0[k].abs() - half(obstacle, k));
        let out = past.iter().map(|past| past.max(0.0) * past.max(0.0)).sum::<f64>().sqrt();
        out + past.into_iter().fold(f64::MIN, f64::max).min(0.0)
    }

    /// The least that the balls of `capsule` are off it, of a good many.
    fn least(obstacle: &Obstacle, capsule: &Capsule<f64>) -> f64 {
        let balls = (0..=2000).map(|k| f64::from(k) / 2000.0);
        balls.fold(f64::MAX, |least, share| {
            let at = capsule.from + capsule.along.times(share);
            least.min(off(obstacle, at) - capsule.thick(share))
        })
    }

    #[test]
    fn the_nearest_ball_to_a_box_is_the_nearest() {
        let mut dice = Dice(5);
        let mut seen = [0; 4];
        for k in 0..3000 {
            let (obstacle, capsule) = (block(&mut dice), limb(&mut dice));
            let line = Line::own(&capsule);
            let standing = Standing::<f64>::new(&obstacle);
            let meeting = standing.against(&capsule, &line);
            let nearest = meeting.nearest();
            let found = least(&obstacle, &capsule);
            let goes_in = (0..=2000).any(|k| off(&obstacle, line.at(f64::from(k) / 2000.0)) < 0.0);
            if goes_in {
                // Of the ways out through a face, each as long as the deepest ball behind it wants, that's the shortest.
                let mut soonest = f64::MAX;
                for (k, side) in (0..3).flat_map(|k| [(k, 1.0), (k, -1.0)]) {
                    let balls = (0..=2000).map(|k| f64::from(k) / 2000.0);
                    let behind = balls.filter_map(|share| {
                        let at = own(&obstacle, line.at(share));
                        let beside = (0..3).all(|j| j == k || at.0[j].abs() <= half(&obstacle, j));
                        beside.then(|| half(&obstacle, k) - side * at.0[k] + capsule.thick(share))
                    });
                    soonest = soonest.min(behind.fold(0.0, f64::max));
                }
                assert!((nearest.gap + soonest).abs() < 1e-3, "{k}: {soonest}, {nearest:?}");
                // And then none of its middle line is in the box.
                let by = nearest.apart.times(-nearest.gap);
                assert!((0..=2000).all(|k| off(&obstacle, line.at(f64::from(k) / 2000.0) + by) > 0.0), "{k}");
                seen[0] += 1;
            } else {
                assert!((nearest.gap - found).abs() < 1e-5, "{k}: {found}, {nearest:?}");
                let out = own_way(&obstacle, nearest.apart);
                seen[out.0.iter().filter(|part| part.abs() > 1e-9).count()] += 1;
            }
            // The boxes say less, and each place is one of the capsule's.
            let bounds = capsule.bounds(&line).apart(&standing.bounds);
            assert!(bounds < nearest.gap.max(0.0) + 1e-9, "{k}: {bounds}");
            for end in meeting.stretch(&nearest) {
                assert!(end.gap > nearest.gap - 1e-9 && (0.0..=1.0).contains(&end.shares[0]), "{k}: {end:?}");
            }

            // The same in the number that a game uses.
            let [from, along] = [capsule.from, capsule.along].map(|v| Vector::of(v.get()));
            let single = Capsule::<f32>::between(from, along, capsule.radius.get(), capsule.thick(1.0).get());
            let gap = Standing::<f32>::new(&obstacle).against(&single, &Line::own(&single)).nearest().gap;
            assert!((f64::from(gap) - nearest.gap).abs() < 1e-5, "{k}: {gap}, not {}", nearest.gap);
        }
        // In it, and off a face, an edge and a corner.
        assert!(seen.iter().all(|&seen| seen > 100), "{seen:?}");
    }

    /// An arm that lies along a table's top is off it at both ends of what is over the table.
    #[test]
    fn it_lies_on_a_face_from_end_to_end() {
        let shape = Solid::Box { half: Vec3::new(0.3, 0.02, 0.3) };
        let table = Standing::<f64>::new(&Obstacle { shape, at: Frame::IDENTITY, key: 0 });
        for (height, tilt) in [(0.07, 0.0), (0.07, 0.01), (0.03, 0.0), (0.0, 0.0)] {
            let along = Vector([0.4, tilt, 0.0]);
            let arm = Capsule::between(Vector([0.1, height, 0.05]), along, 0.05, 0.05);
            let line = Line::own(&arm);
            let meeting = table.against(&arm, &line);
            let nearest = meeting.nearest();
            assert!((nearest.apart.0[1] - 1.0).abs() < 1e-12, "{height}, {tilt}: {nearest:?}");
            let ends = meeting.stretch(&nearest);
            for (end, share) in ends.iter().zip([0.0, 0.5]) {
                let gap = height + tilt * share - 0.02 - 0.05;
                assert!((end.shares[0] - share).abs() < 1e-6 && (end.gap - gap).abs() < 1e-6, "{end:?}");
            }
            assert!((nearest.gap - ends[0].gap.min(ends[1].gap)).abs() < 1e-9, "{height}, {tilt}");
            assert!(meeting.rolls(&nearest).iter().all(Option::is_none));
        }
    }

    /// How much faster than one of its balls comes nearer to one place it does, over an edge or a corner: to the second
    /// order of a move.
    #[test]
    fn it_rolls_over_an_edge_as_its_rolls_say() {
        let mut dice = Dice(9);
        let mut seen = [0; 3];
        for k in 0..6000 {
            let (obstacle, capsule) = (block(&mut dice), limb(&mut dice));
            let standing = Standing::<f64>::new(&obstacle);
            let line = Line::own(&capsule);
            let meeting = standing.against(&capsule, &line);
            let nearest = meeting.nearest();
            let rolls = meeting.rolls(&nearest);
            let share = nearest.shares[0];
            // Where an edge goes over into a face or a corner, one of them rolls and the other doesn't.
            let out = own_way(&obstacle, nearest.apart);
            let between = out.0.iter().any(|part| (1e-9..2e-3).contains(&part.abs()));
            if nearest.gap + capsule.thick(share) < 0.05
                || between
                || rolls.iter().all(Option::is_none)
                || rolls.iter().flatten().any(|roll| roll.curves < 0.02)
            {
                continue;
            }
            let (shift, turn) = (Vector::of(dice.vector()), Vector::of(dice.vector()).times(3.0));
            let small = 1e-4;
            let mut same = true;
            let [before, now, after] = [-small, 0.0, small].map(|t| {
                let turned = |v: Vector<f64>| {
                    let axis = turn.times(1.0 / turn.length());
                    let (sin, cos) = Real::sin_cos(turn.length() * t);
                    v.times(cos) + axis.cross(v).times(sin) + axis.times(axis.dot(v) * (1.0 - cos))
                };
                let line = Line { from: line.from + shift.times(t), along: turned(line.along) };
                let there = standing.against(&capsule, &line).nearest();
                let parts = |balls: &Balls<f64>| {
                    (
                        own_way(&obstacle, balls.apart).0.map(|part| part.abs() > 1e-9),
                        balls.shares[0] <= 0.0,
                        balls.shares[0] >= 1.0,
                    )
                };
                same &= parts(&there) == parts(&nearest);
                (line.at(share) - nearest.at[1]).length() - capsule.thick(share) - there.gap
            });
            if !same {
                continue;
            }
            let found = (before - 2.0 * now + after) / (small * small);
            let told: f64 = (rolls.iter().flatten())
                .map(|roll| {
                    let at = shift + turn.cross(nearest.at[0] - line.from);
                    let slope = roll.torques[0].dot(turn) + roll.force.dot(at);
                    slope * slope / roll.curves
                })
                .sum();
            assert!((told - found).abs() < 1e-2 * (1.0 + told), "{k}: {told}, not {found}: {nearest:?}");
            seen[rolls.iter().flatten().count()] += 1;
        }
        assert!(seen[1] > 100 && seen[2] > 100, "{seen:?}");
    }
}
