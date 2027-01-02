//! How far each joint is from its bounds, and which way a turn takes it nearer.
//!
//! The angles are `sapphire_body`'s own reading of a limit ([`sapphire_body::Turn`]), written again over
//! [`Real`]: a solve needs its slopes too, and lanes can't call that one. A test holds the two together. The bounds are
//! [`Body::limits_widened_to`] the target, so nobody is pulled back from where their own clip holds them.

use std::f32::consts::PI;

use sapphire_body::{Body, Frame, JointLimit, SegmentId};
use sapphire_math::Quat;

use crate::figure::{Figure, Joint, PARENT, SEGMENTS};
use crate::maths::{Motion, Rotation, Vector};
use crate::real::Real;
use crate::rows::Part;
use crate::tuning::{LIMIT_NEAR, READING_RATE};

/// The least and the most of an angle.
#[derive(Clone, Copy, Debug)]
struct Range<R> {
    least: R,
    most: R,
}

impl<R: Real> Range<R> {
    fn of([least, most]: [f32; 2]) -> Self {
        Self { least: R::of(least), most: R::of(most) }
    }

    /// The room `angle` has before each end, below zero past it. Past one it's the nearer way back, which can be on
    /// round through a half turn. Where it may turn all the way round there is no end.
    fn rooms(self, angle: R) -> Option<[R; 2]> {
        let round = R::of(2.0 * PI);
        if self.most - self.least >= round {
            return None;
        }
        let rooms = [angle - self.least, self.most - angle];
        Some(match rooms.map(|room| room < R::ZERO) {
            [true, _] if rooms[1] - round > rooms[0] => [rooms[0] + round, rooms[1] - round],
            [_, true] if rooms[0] - round > rooms[1] => [rooms[0] - round, rooms[1] + round],
            _ => rooms,
        })
    }
}

/// A joint's bounds.
#[derive(Clone, Copy, Debug)]
enum Bounds<R> {
    /// It has none, or doesn't turn.
    None,
    /// `bend` and `turn` as the target has them. A step adds to each alone, and nothing changes its stray sideways.
    Hinge {
        bends: Range<R>,
        turns: Range<R>,
        bend: R,
        turn: R,
    },
    Ball(Ball<R>),
}

#[derive(Clone, Copy, Debug)]
struct Ball<R> {
    twist_axis: Vector<R>,
    /// The two parts of a swing are about this axis and about the twist axis × this.
    swing_axis: Vector<R>,
    reference: Rotation<R>,
    swings: [R; 4],
    twists: Range<R>,
    /// Of a hand, how far the target turns its forearm. A hand is a twist after a swing, and its bounds hold the two
    /// turns together.
    forearm: Option<R>,
}

/// Where a ball stands, and what a small turn of it changes, told in its reference's axes. A room grows along its
/// slope.
#[derive(Clone, Copy, Debug)]
struct Reading<R> {
    room: R,
    room_slope: Vector<R>,
    twist: R,
    twist_slope: Vector<R>,
}

impl<R: Real> Ball<R> {
    /// Reads the joint's own turn `local`. A hand's twist lacks its forearm's part.
    fn read(&self, local: Rotation<R>) -> Reading<R> {
        let turn = self.reference.inverse().after(local);
        if self.forearm.is_none() {
            return self.swing_after_twist(turn, R::ONE);
        }
        // Backward, a twist after a swing is a swing after a twist, with both the other way round. So a small turn
        // counts there as its opposite, seen from the turned side.
        let back = self.swing_after_twist(turn.inverse(), -R::ONE);
        Reading {
            room_slope: -turn.turn(back.room_slope),
            twist: -back.twist,
            twist_slope: turn.turn(back.twist_slope),
            ..back
        }
    }

    /// `turn` as a swing after a twist. The swing counts `sign` times against its bounds.
    fn swing_after_twist(&self, turn: Rotation<R>, sign: R) -> Reading<R> {
        let turn = if turn.w < R::ZERO { Rotation { v: -turn.v, w: -turn.w } } else { turn };
        let along = turn.v.dot(self.twist_axis);
        let half_twist = along.atan2(turn.w);
        // Where the segment points. Its swing is the shortest turn there.
        let points = turn.turn(self.twist_axis);
        let across = self.twist_axis.cross(points);
        let (sine, cosine) = (across.length(), self.twist_axis.dot(points));
        let still = sine < R::of(1e-6);
        let (axis, angle) = if still {
            (self.swing_axis, R::ZERO)
        } else {
            (across.times(R::ONE / sine), sine.atan2(cosine))
        };
        let other_axis = self.twist_axis.cross(self.swing_axis);
        let swing = [axis.dot(self.swing_axis), axis.dot(other_axis)].map(|part| part * angle * sign);
        let (room, [one, other]) = swing_room(swing, self.swings);
        // The room's slope against the swing's rotation vector, then against a small turn: along the swing's axis one
        // for one, and about the twist's faster, as it takes the swing's axis round.
        let slope = (self.swing_axis.times(one) + other_axis.times(other)).times(sign);
        let beside = self.twist_axis.cross(axis);
        let rate = if still { R::ONE } else { angle / sine };
        let room_slope = axis.times(slope.dot(axis)) + points.cross(axis).times(slope.dot(beside) * rate);
        let least = R::of(1e-6);
        let twist_slope = (self.twist_axis + points).times(R::ONE / (R::ONE + cosine).max(least));
        Reading { room, room_slope, twist: half_twist + half_twist, twist_slope }
    }
}

/// How far inside the ellipse of `bounds` a swing is, as `sapphire_body` reckons it, and the way that grows.
fn swing_room<R: Real>(swing: [R; 2], bounds: [R; 4]) -> (R, [R; 2]) {
    let least = R::of(1e-6);
    let held: [R; 2] = std::array::from_fn(|k| {
        let bound = bounds[2 * k + usize::from(swing[k] > R::ZERO)].abs();
        bound.max(least)
    });
    // The ellipse's own number, 1 on its edge, and how that grows.
    let [x, y] = [swing[0] / held[0], swing[1] / held[1]];
    let excess = (x * x + y * y).sqrt();
    if excess < least {
        // It doesn't swing: the nearest of the four bounds counts.
        let mut nearest = 0;
        for k in 1..4 {
            if bounds[k].abs() < bounds[nearest].abs() {
                nearest = k;
            }
        }
        let away = if nearest % 2 == 0 { R::ONE } else { -R::ONE };
        let slope = if nearest < 2 { [away, R::ZERO] } else { [R::ZERO, away] };
        return (bounds[nearest].abs(), slope);
    }
    // The way to the edge is what's left of that number over how fast it grows, which `way` is the inverse of.
    let [x, y] = [x / held[0], y / held[1]];
    let steep = R::ONE / (x * x + y * y);
    let way = excess * steep.sqrt();
    let left = R::ONE - excess;
    let slope = |x: R, held: R| {
        x * way * (left * (R::ONE / (excess * excess) - steep / (held * held)) - R::ONE / excess)
    };
    let mut nearest = (left * way, [slope(x, held[0]), slope(y, held[1])]);
    if excess > R::ONE {
        for k in 0..2 {
            // From far outside, the way to the box around the ellipse is the better measure.
            let room = held[k] - swing[k].abs();
            if room < nearest.0 {
                let mut slope = [R::ZERO; 2];
                slope[k] = if swing[k] > R::ZERO { -R::ONE } else { R::ONE };
                nearest = (room, slope);
            }
        }
    }
    nearest
}

/// A row that a limit gives: how much room is left, and what each joint's turn adds to it.
#[derive(Clone, Copy, Debug)]
pub(crate) struct LimitRow<R> {
    pub segment: usize,
    /// Which of its [`SIDES`].
    pub side: usize,
    pub room: R,
    pub parts: [Option<Part<R>>; 2],
}

/// The most bounds a joint has: a hinge's least and most bend, then its least and most turn. A ball has its swing's
/// one, then its twist's least and most.
pub(crate) const SIDES: usize = 4;

/// A member's limits.
#[derive(Clone, Debug)]
pub(crate) struct Limits<R> {
    bounds: [Bounds<R>; SEGMENTS],
    /// How far each joint may still turn before it can be near a bound. It isn't read until then.
    far: [R; SEGMENTS],
}

impl<R: Real> Limits<R> {
    /// The limits that hold a member of this `body`, which stands at `target`.
    pub fn new(body: &Body, target: &[Frame; SEGMENTS], figure: &Figure<R>) -> Self {
        Self::reaching(&body.limits_widened_to(target), body, target, figure)
    }

    fn reaching(
        limits: &[JointLimit; SEGMENTS],
        body: &Body,
        target: &[Frame; SEGMENTS],
        figure: &Figure<R>,
    ) -> Self {
        let read = body.read_limits(target);
        let turned = |s: usize| R::of(read[s].map_or(0.0, |read| read.twist));
        let bounds = std::array::from_fn(|s| match (figure.joints[s], limits[s]) {
            (Joint::Held, _) | (_, JointLimit::Free) => Bounds::None,
            (_, JointLimit::Hinge { range, turn, .. }) => Bounds::Hinge {
                bends: Range::of(range),
                turns: Range::of(turn),
                bend: R::of(read[s].map_or(0.0, |read| read.swing[0])),
                turn: turned(s),
            },
            (_, JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, .. })
            | (_, JointLimit::Wrist { twist_axis, swing_axis, reference, swing, twist, .. }) => {
                Bounds::Ball(Ball {
                    twist_axis: Vector(twist_axis.map(R::of)),
                    swing_axis: Vector(swing_axis.map(R::of)),
                    reference: Rotation::of(Quat::from_array(reference)),
                    swings: swing.map(R::of),
                    twists: Range::of(twist),
                    forearm: matches!(limits[s], JointLimit::Wrist { .. }).then(|| turned(PARENT[s])),
                })
            }
        });
        Self { bounds, far: [R::ZERO; SEGMENTS] }
    }

    /// How far hinge `s` may still straighten and still bend.
    pub fn bend_rooms(&self, figure: &Figure<R>, s: usize) -> Option<[R; 2]> {
        let (Bounds::Hinge { bends, bend, .. }, Joint::Hinge { bent, .. }) =
            (self.bounds[s], figure.joints[s])
        else {
            return None;
        };
        bends.rooms(bend + bent.angle())
    }

    /// Takes note that joint `s` turned by `angle`.
    pub fn turned(&mut self, s: usize, angle: R) {
        let nearer = angle * R::of(READING_RATE);
        self.far[s] = self.far[s] - nearer;
        for hand in [SegmentId::LeftHand, SegmentId::RightHand].map(SegmentId::index) {
            if PARENT[hand] == s {
                self.far[hand] = self.far[hand] - nearer;
            }
        }
    }

    /// Gives `out` a row for each bound that a joint of `figure` is within [`LIMIT_NEAR`] of, by segment and side.
    pub fn rows(&mut self, figure: &Figure<R>, mut out: impl FnMut(LimitRow<R>)) {
        let near = R::of(LIMIT_NEAR);
        for s in 1..SEGMENTS {
            if matches!(self.bounds[s], Bounds::None) || self.far[s] > R::ZERO {
                continue;
            }
            let mut least = R::of(PI);
            self.read(figure, s, |row| {
                least = least.min(row.room);
                if row.room < near {
                    out(row);
                }
            });
            self.far[s] = least - near;
        }
    }

    /// How far past its bounds the farthest joint of `figure` is, in radians: every joint is read, near a bound or not.
    pub fn past(&self, figure: &Figure<R>) -> R {
        let mut past = R::ZERO;
        for s in 1..SEGMENTS {
            self.read(figure, s, |row| past = past.max(-row.room));
        }
        past
    }

    /// Reads joint `s` of `figure` and gives `out` each side it has.
    fn read(&self, figure: &Figure<R>, s: usize, mut out: impl FnMut(LimitRow<R>)) {
        let from = figure.past_pelvis(s);
        let ends = [(0, R::ONE), (1, -R::ONE)];
        match self.bounds[s] {
            Bounds::None => {}
            Bounds::Hinge { bends, turns, bend, turn } => {
                let Joint::Hinge { axis, along, turns: may_turn, bent, turned } = figure.joints[s] else {
                    return;
                };
                let axes = figure.hinge_axes(s, axis, along);
                let mut about = |k: usize, angle: R, range: Range<R>| {
                    let Some(rooms) = range.rooms(angle) else { return };
                    for (end, sign) in ends {
                        let spin = Motion::about(from, axes[k].times(sign));
                        let part = Part::new(s, Vector::unit(k).times(sign), spin);
                        let parts = [Some(part), None];
                        out(LimitRow { segment: s, side: 2 * k + end, room: rooms[end], parts });
                    }
                };
                about(0, bend + bent.angle(), bends);
                if may_turn {
                    about(1, turn + turned.angle(), turns);
                }
            }
            Bounds::Ball(ball) => {
                let reading = ball.read(figure.local(s));
                let part = |slope: Vector<R>| {
                    let slope = figure.axes[PARENT[s]].out(ball.reference.turn(slope));
                    Part::new(s, slope, Motion::about(from, slope))
                };
                let parts = [Some(part(reading.room_slope)), None];
                out(LimitRow { segment: s, side: 0, room: reading.room, parts });
                let (mut twist, mut forearm) = (reading.twist, None);
                if let Some(turn) = ball.forearm {
                    twist = turn + twist;
                    let f = PARENT[s];
                    if let Joint::Hinge { axis, along, turns: true, turned, .. } = figure.joints[f] {
                        twist = twist + turned.angle();
                        let spin = Motion::about(figure.past_pelvis(f), figure.hinge_axes(f, axis, along)[1]);
                        forearm = Some(Part::new(f, Vector::unit(1), spin));
                    }
                    let (half, round) = (R::of(PI), R::of(2.0 * PI));
                    if twist > half {
                        twist = twist - round;
                    } else if twist < -half {
                        twist = twist + round;
                    }
                }
                let Some(rooms) = ball.twists.rooms(twist) else { return };
                let hand = part(reading.twist_slope);
                for (end, sign) in ends {
                    let parts = [Some(hand.times(sign)), forearm.map(|forearm| forearm.times(sign))];
                    out(LimitRow { segment: s, side: 1 + end, room: rooms[end], parts });
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;

    use super::*;
    use crate::Free;
    use crate::common::{Dice, person, standing, turn};
    use crate::figure::Moves;
    use crate::problem::Member;

    /// Poses all over a body's range and well past it, half of them moved there by a step.
    #[test]
    fn a_limit_is_read_as_the_body_reads_it() {
        let body = person(1.0);
        let own = std::array::from_fn(|s| body.segment(SegmentId::ALL[s]).limit);
        let mut dice = Dice(7);
        let mut past = 0;
        for _ in 0..400 {
            let mut target = standing(1.0);
            for &id in &SegmentId::ALL[1..] {
                let axis = if id.is_hinged() { Vec3::X } else { dice.vector().normalize_or(Vec3::Y) };
                turn(&mut target, id, axis, dice.next());
            }
            let member = Member {
                body: &body,
                target: &target,
                free: Free::ALL,
                solid: true,
                start: None,
                pace: None,
                drawn: None,
            };
            let mut figure = Figure::<f32>::new(&member, &target);
            let mut moves = Moves::default();
            for turn in &mut moves.turns[1..] {
                *turn = Vector::of(dice.vector() * 0.6);
            }
            figure.step(&moves, 1.0);
            let limits = Limits::reaching(&own, &body, &target, &figure);
            let read = body.read_limits(&figure.frames());
            for (s, id) in SegmentId::ALL.iter().enumerate() {
                let Some(body_says) = read[s] else { continue };
                let hinged = id.is_hinged();
                let mut rooms = [f32::INFINITY; 2];
                limits.read(&figure, s, |row| {
                    let twist = row.side >= if hinged { 2 } else { 1 };
                    let room = &mut rooms[usize::from(twist)];
                    *room = room.min(row.room);
                });
                if let JointLimit::Hinge { slack, .. } = own[s] {
                    // The body also reads how far it strays sideways, which no step changes. Here it doesn't.
                    rooms[0] = rooms[0].min(slack);
                }
                past += usize::from(body_says.past() > 0.0);
                for (ours, body_says) in rooms.into_iter().zip([body_says.swing_room, body_says.twist_room]) {
                    // A shin's turn is the clip's, so it has no row.
                    if ours < f32::INFINITY {
                        assert!((ours - body_says).abs() < 1e-4, "{id:?}: {ours}, not {body_says}");
                    }
                }
            }
        }
        assert!(past > 1000, "{past} were past their limits");
    }
}
