//! How far a joint may turn, and the one way to read a turn against that.
//!
//! The cook reads its clips by this and whoever poses, drives or drops a body reads its poses by it, so the angle a
//! limit was widened to is the angle a solver finds. It is worked out in `f64`, which the cook's bytes rest on and
//! which costs a reader two or three arc tangents a joint. A solver that keeps eight bodies' limits at once writes that
//! in lanes of its own, and is held to this one by its tests.
//!
//! One joint's reading needs more than its own turn: a hand's twist is what its forearm's turn leaves of the whole
//! ([`JointLimit::Wrist`]). So nobody outside reads or widens a joint by itself. [`Body`](crate::Body) does all of
//! them, each after its parent.

use std::f64::consts::PI;

use sapphire_math::det::{max, min, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::glam::{DQuat, DVec3};
use sapphire_math::{Quat, Vec3};

/// How far a segment turns against its parent, in radians.
///
/// The turn is `r = reference⁻¹ · q`, where `q` is the segment's rotation in its parent's frame. `reference` is how
/// the segment rests, but for a shoulder and a hip: theirs is the middle of where they go, the arm out to its side
/// and 15° forward and the thigh 20° forward, so that no swing they are allowed comes near a half turn, where a
/// twist means nothing.
///
/// A joint's own clip can hold it past its limit: the cook widens a limit only as far as a body goes. So whoever
/// keeps a limit never pulls a joint back that its clip holds past it, and only stops it going further:
/// [`Body::limits_widened_to`](crate::Body::limits_widened_to) gives the limits to keep, and
/// [`Body::read_limits`](crate::Body::read_limits) says where a pose stands against the profile's.
#[derive(Clone, Copy, Debug, PartialEq, rkyv::Archive, rkyv::Serialize, rkyv::Deserialize)]
#[rkyv(derive(Debug))]
pub enum JointLimit {
    /// `r` is a swing after a twist about `twist_axis`. The swing's rotation vector has one part about
    /// `swing_axis` and one about `twist_axis × swing_axis`. Each has its own bounds, which `swing` holds as
    /// least and most of the first, then of the second. Between two axes the bound is the ellipse through theirs,
    /// so four equal bounds are a cone.
    SwingTwist {
        twist_axis: [f32; 3],
        swing_axis: [f32; 3],
        reference: [f32; 4],
        swing: [f32; 4],
        twist: [f32; 2],
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// An elbow or a knee: `r` is a bend about `axis`, after a stray sideways, after a turn about `along`, the
    /// segment's own length. The first two are where the segment points, so no turn of it changes them.
    ///
    /// **A positive bend bends the joint,** from how it rests, and a negative one straightens it and then goes past.
    /// The far end sets off along `axis` × `along`: a hand forward, a foot back. Read each joint's own axis: how the
    /// two sides' compare depends on how the arms rest (opposite in a T-pose, the same where they hang).
    Hinge {
        axis: [f32; 3],
        /// From the joint to the segment's far end, at right angles to `axis`.
        along: [f32; 3],
        reference: [f32; 4],
        /// The least and the most it bends.
        range: [f32; 2],
        /// How far it strays off the plane it bends in, either way: a quarter turn at most, where a bend is a turn.
        slack: f32,
        /// The least and the most it turns about its length: a forearm's roll, and the little a shin turns.
        turn: [f32; 2],
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// A hand: `r` is a twist about `twist_axis` after a swing, so the swing is about the palm's own axes, however far
    /// the forearm has rolled. `swing` is [`Self::SwingTwist`]'s.
    ///
    /// **`twist` bounds the whole turn from the upper arm to the hand:** the forearm's own turn and the hand's twist,
    /// added. A body rolls its hand by its forearm's two bones, and a skeleton puts what it likes of that on either
    /// joint, so neither part has a bound of its own that means anything here. The two add up because `reference` lays
    /// `twist_axis` along the forearm's `along`, whichever way the hand itself rests.
    /// [`Physique::to_cooked`](crate::Physique::to_cooked) and every reader refuse one that doesn't.
    Wrist {
        twist_axis: [f32; 3],
        swing_axis: [f32; 3],
        reference: [f32; 4],
        swing: [f32; 4],
        twist: [f32; 2],
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// It turns freely: the pelvis.
    Free,
}

/// A turn from a limit's reference, in radians: where the segment points, and how it is turned about its own length.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    /// A swing's rotation vector, its part about the limit's swing axis and then the one about the twist axis × that;
    /// or a hinge's bend, and then how far it strays sideways, toward its axis.
    pub swing: [f64; 2],
    /// About the segment's length, within a half turn either way: of a hand, the whole turn with its forearm's.
    pub twist: f64,
}

impl Turn {
    /// The unit turn `r` as a swing after a twist about `twist_axis`, whose swing's first part is about `swing_axis`.
    /// The two are unit axes at right angles.
    #[must_use]
    pub fn new(r: DQuat, twist_axis: DVec3, swing_axis: DVec3) -> Self {
        let r = if r.w < 0.0 { -r } else { r };
        let v = r.xyz();
        let along = v.dot(twist_axis);
        let twist = 2.0 * libm::atan2(along, r.w);
        // r = swing · twist, so the swing is r turned back by the twist.
        let length = (along * along + r.w * r.w).sqrt();
        let back = if length > 1e-12 {
            DQuat::from_xyzw(
                -twist_axis.x * along / length,
                -twist_axis.y * along / length,
                -twist_axis.z * along / length,
                r.w / length,
            )
        } else {
            DQuat::IDENTITY
        };
        let swing = r * back;
        let swing = if swing.w < 0.0 { -swing } else { swing };
        let about = swing.xyz();
        let sine = about.length();
        let angle = 2.0 * libm::atan2(sine, swing.w);
        let rate = if sine > 1e-12 { angle / sine } else { 2.0 };
        let twist = if twist > PI { twist - 2.0 * PI } else { twist };
        let swing = [about.dot(swing_axis) * rate, about.dot(twist_axis.cross(swing_axis)) * rate];
        Self { swing, twist }
    }

    /// The unit turn `r` of a hinge about `axis`, whose segment lies along `along`: unit axes at right angles.
    #[must_use]
    pub fn of_hinge(r: DQuat, axis: DVec3, along: DVec3) -> Self {
        let toward = axis.cross(along);
        let points = r * along;
        let (ahead, up, off) = (points.dot(along), points.dot(toward), points.dot(axis));
        let flat = (ahead * ahead + up * up).sqrt();
        // The plane it bends in, as far as it bent. Straight along the axis there is none, and any will do.
        let bent = if flat > 1e-12 { (along * ahead + toward * up) / flat } else { along };
        // Where the axis would be, had the segment not turned about itself.
        let still = axis * flat - bent * off;
        let axis = r * axis;
        Self {
            swing: [libm::atan2(bent.dot(toward), bent.dot(along)), libm::atan2(off, flat)],
            twist: libm::atan2(points.dot(still.cross(axis)), still.dot(axis)),
        }
    }

    /// The unit turn `r` of a hand as a twist about `twist_axis` after a swing, whose first part is about
    /// `swing_axis`. `forearm` is how far its forearm is turned about its own length ([`Self::of_hinge`]'s twist),
    /// which the hand's twist here counts too.
    ///
    /// The sum is brought back within a half turn, and not its two parts. So where either part passes a half turn and
    /// comes out on the other side, the sum goes on.
    #[must_use]
    pub fn of_wrist(r: DQuat, twist_axis: DVec3, swing_axis: DVec3, forearm: f64) -> Self {
        // Backward, a swing and then a twist is a twist and then a swing, which is what the other one reads.
        let Self { swing, twist } = Self::new(r.conjugate(), twist_axis, swing_axis);
        let whole = forearm - twist;
        let whole = if whole > PI {
            whole - 2.0 * PI
        } else if whole < -PI {
            whole + 2.0 * PI
        } else {
            whole
        };
        Self { swing: swing.map(|part| 0.0 - part), twist: whole }
    }

    /// How far it swings, whichever way, if it's no hinge's.
    #[must_use]
    pub fn swung(&self) -> f64 {
        let [one, other] = self.swing;
        (one * one + other * other).sqrt()
    }
}

/// Which of a limit's four swing bounds hold `swing`.
#[must_use]
pub fn swing_sides([one, other]: [f64; 2]) -> [usize; 2] {
    [usize::from(one > 0.0), 2 + usize::from(other > 0.0)]
}

/// How far out of the ellipse of the four `bounds` a swing is: 1 on its edge.
#[must_use]
pub fn swing_excess(swing: [f64; 2], bounds: [f64; 4]) -> f64 {
    let [(one, _), (other, _)] = shares(swing, bounds);
    (one * one + other * other).sqrt()
}

/// Each part of a swing against the bound that holds it, and that bound, which is never 0 here.
fn shares(swing: [f64; 2], bounds: [f64; 4]) -> [(f64, f64); 2] {
    let sides = swing_sides(swing);
    std::array::from_fn(|part| {
        let (value, bound) = (swing[part], bounds[sides[part]]);
        let bound = if bound.abs() < 1e-9 { 1e-9 } else { bound };
        (if value.abs() < 1e-9 { 0.0 } else { value / bound }, bound)
    })
}

/// How far inside the ellipse of the four `bounds` a swing is, below zero outside: the shortest way to its edge, to
/// the first order. A reader wants that and not how far the swing would have to shrink: where one bound is 0, the
/// least noise about its axis would have the whole swing undone.
///
/// From far outside, the first order falls well short past the tip of a narrow ellipse. The way to the box around
/// the ellipse doesn't there. Neither is ever longer than the way to the ellipse, so the longer of the two counts.
fn swing_room(swing: [f64; 2], bounds: [f64; 4]) -> f64 {
    let excess = swing_excess(swing, bounds);
    if excess == 0.0 {
        return bounds.map(f64::abs).into_iter().fold(f64::INFINITY, f64::min);
    }
    let shares = shares(swing, bounds);
    let [one, other] = shares.map(|(share, bound)| share / bound);
    let room = (1.0 - excess) * excess / (one * one + other * other).sqrt();
    if excess <= 1.0 {
        return room;
    }
    let sides = swing_sides(swing);
    (0..2).map(|part| bounds[sides[part]].abs() - swing[part].abs()).fold(room, f64::min)
}

/// How far inside its two bounds a twist is, below zero outside: past one it's the nearer way back, which can be on
/// round through a half turn.
fn twist_room(twist: f64, [least, most]: [f64; 2]) -> f64 {
    if most - least >= 2.0 * PI {
        // The two bounds are one place, and nothing stops there.
        return PI;
    }
    let past = [least - twist, twist - most];
    if past[0].max(past[1]) <= 0.0 {
        return -past[0].max(past[1]);
    }
    let [below, above] = past.map(|past| if past < 0.0 { past + 2.0 * PI } else { past });
    -below.min(above)
}

/// The bounds `range` of a twist, reaching to `twist`. A range can't run through a half turn, so where that's the
/// nearer way out it is all the way round: one that left some of that way out would bar the joint's way back.
fn twist_to(twist: f64, range: [f32; 2]) -> [f32; 2] {
    let [least, most] = range.map(f64::from);
    let straight = (least - twist).max(twist - most);
    if straight > 0.0 && -twist_room(twist, [least, most]) < straight {
        return [-std::f32::consts::PI, std::f32::consts::PI];
    }
    [range[0].min(twist as f32), range[1].max(twist as f32)]
}

/// The four `bounds` of a swing, reaching to `swing`: the two on its side grow, by one factor once each holds its own
/// part, until the ellipse runs through it. Neither passes a half turn, as no swing does and the format takes none.
fn swing_to(swing: [f64; 2], mut bounds: [f64; 4]) -> [f64; 4] {
    let sides = swing_sides(swing);
    // Each bound to its own part first, since one of 0 grows by no factor.
    for (side, part) in sides.into_iter().zip(swing) {
        if part.abs() > bounds[side].abs() {
            bounds[side] = part;
        }
    }
    let excess = swing_excess(swing, bounds);
    if excess <= 1.0 {
        // It's within them. A bound of a half turn is a hair past `f64`'s, and would be taken for one that grew too far.
        return bounds;
    }
    for side in sides {
        bounds[side] *= excess;
    }
    for (this, that) in [(0, 1), (1, 0)] {
        if bounds[sides[this]].abs() > PI {
            // What this one lacks the other makes up. It has no need to pass a half turn too: the whole swing doesn't.
            bounds[sides[this]] = PI.copysign(swing[this]);
            let [this, share] = [swing[this] / PI, swing[that] / PI];
            bounds[sides[that]] = swing[that] / (1.0 - this * this).max(share * share).sqrt();
        }
    }
    bounds
}

/// `v` made a unit vector at right angles to the unit `normal`, or any such vector where `v` runs along it.
#[must_use]
pub fn across(v: DVec3, normal: DVec3) -> DVec3 {
    let flat = |v: DVec3| v - normal * normal.dot(v);
    [v, DVec3::Y, DVec3::Z]
        .into_iter()
        .map(flat)
        .find(|flat| flat.length_squared() > 1e-6)
        .unwrap_or(DVec3::X)
        .normalize()
}

/// Where a joint stands against its limit, in radians.
///
/// Of every joint, its swing is where the segment points and its twist how it is turned about its own length.
///
/// **Near a half turn a swing can't be told from a twist,** so both change faster than the joint turns, the more the
/// nearer it comes. Of a limit widened to one tick of a shipped clip, the next tick is past by at most 1.4 times what
/// the joint turned while the swing is under 90°, and 1.8 times beyond, up to the 144° that a shoulder swings. Clips
/// that laid a hand along its forearm had it at 4.7 times by 165°. A swing that goes on through a half turn comes out
/// on the other side at once, up to all its way past the bound there. A hinge has the same near a quarter turn
/// sideways, where a bend can't be told from a turn: no shipped elbow or knee gets a sixth of the way there. Whoever
/// holds joints to a reading has to live with that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitReading {
    /// The swing's part about the limit's swing axis, then the one about the twist axis × that. Of a hinge, its bend
    /// and then how far it strays sideways.
    pub swing: [f32; 2],
    /// Its turn about its own length. Of a hand, the whole turn from the upper arm, its forearm's in it.
    pub twist: f32,
    /// How far its swing is from its bound, below zero past it: from the ellipse of the two bounds on the side it
    /// swings to, whatever the other two are. At no swing at all, the least of the four. Of a hinge, the least that
    /// either its bend or its stray has left, since each has bounds of its own.
    pub swing_room: f32,
    /// How far its twist is from the nearer of its two bounds, below zero past one: by the nearer way back, which can
    /// be on through a half turn. A half turn where it may twist all the way round.
    pub twist_room: f32,
}

impl LimitReading {
    /// How far past its limit it is, by the worse of its swing and its twist: 0 within it.
    #[must_use]
    pub fn past(&self) -> f32 {
        (-self.swing_room.min(self.twist_room)).max(0.0)
    }
}

fn wide(axis: [f32; 3]) -> DVec3 {
    Vec3::from(axis).as_dvec3()
}

impl JointLimit {
    /// The unit `q`, a segment's rotation in its parent's frame, as this limit reads it: none where it turns freely.
    /// `above` is how far the parent is turned about its own length, its own turn's twist. Only a hand's limit counts
    /// it.
    pub(crate) fn turn(&self, q: Quat, above: f64) -> Option<Turn> {
        let from = |reference: [f32; 4]| {
            let [q, reference] = [q.to_array(), reference].map(|q| DQuat::from_array(q.map(f64::from)));
            (reference.conjugate() * q).normalize()
        };
        Some(match *self {
            Self::SwingTwist { twist_axis, swing_axis, reference, .. } => {
                Turn::new(from(reference), wide(twist_axis), wide(swing_axis))
            }
            Self::Hinge { axis, along, reference, .. } => {
                Turn::of_hinge(from(reference), wide(axis), wide(along))
            }
            Self::Wrist { twist_axis, swing_axis, reference, .. } => {
                Turn::of_wrist(from(reference), wide(twist_axis), wide(swing_axis), above)
            }
            Self::Free => return None,
        })
    }

    /// Where a joint turned by its own [`Self::turn`] stands against it. None where it turns freely.
    pub(crate) fn read(&self, turn: &Turn) -> Option<LimitReading> {
        let Turn { swing: turned, twist: rolled } = *turn;
        let (swing_room, twist) = match *self {
            Self::SwingTwist { swing, twist, .. } | Self::Wrist { swing, twist, .. } => {
                (swing_room(turned, swing.map(f64::from)), twist)
            }
            Self::Hinge { range, slack, turn, .. } => {
                let [bend, stray] = turned;
                (twist_room(bend, range.map(f64::from)).min(f64::from(slack) - stray.abs()), turn)
            }
            Self::Free => return None,
        };
        Some(LimitReading {
            swing: turned.map(|part| part as f32),
            twist: rolled as f32,
            swing_room: swing_room as f32,
            twist_room: twist_room(rolled, twist.map(f64::from)) as f32,
        })
    }

    /// It, reaching to where its own [`Self::turn`] has the joint, if that is past it.
    ///
    /// It gives more than the pose alone. The swing's two bounds on the pose's side grow together, so the joint can
    /// go no further the way it swings, but further than it was the ways beside that. A hinge's bend, stray and turn
    /// each grow alone. A bend or a twist whose nearer way back is on through a half turn is let go all the way round,
    /// since no two bounds hold just that.
    pub(crate) fn widened_to(&self, turn: &Turn) -> Self {
        let Turn { swing: turned, twist: rolled } = *turn;
        let mut wider = *self;
        match &mut wider {
            Self::SwingTwist { swing, twist, .. } | Self::Wrist { swing, twist, .. } => {
                *twist = twist_to(rolled, *twist);
                *swing = swing_to(turned, swing.map(f64::from)).map(|bound| bound as f32);
            }
            Self::Hinge { range, slack, turn, .. } => {
                let [bend, stray] = turned;
                *range = twist_to(bend, *range);
                *slack = slack.max(stray.abs() as f32);
                *turn = twist_to(rolled, *turn);
            }
            Self::Free => {}
        }
        wider
    }

    /// It, letting its joint go wherever `other` does too: for whoever goes from one pose to another, with a limit widened
    /// to each. They're one joint's, so of one kind and about the same axes.
    #[must_use]
    pub fn either(self, other: &Self) -> Self {
        let wider = |[a, b]: [f32; 2], [c, d]: [f32; 2]| [min(a, c), max(b, d)];
        let mut both = self;
        match (&mut both, other) {
            (
                Self::SwingTwist { swing, twist, .. },
                Self::SwingTwist { swing: swings, twist: twists, .. },
            )
            | (Self::Wrist { swing, twist, .. }, Self::Wrist { swing: swings, twist: twists, .. }) => {
                let ([a, b, c, d], [e, f, g, h]) = (*swing, *swings);
                let ([a, b], [c, d]) = (wider([a, b], [e, f]), wider([c, d], [g, h]));
                (*swing, *twist) = ([a, b, c, d], wider(*twist, *twists));
            }
            (
                Self::Hinge { range, slack, turn, .. },
                Self::Hinge { range: ranges, slack: slacks, turn: turns, .. },
            ) => {
                (*range, *slack, *turn) =
                    (wider(*range, *ranges), max(*slack, *slacks), wider(*turn, *turns));
            }
            _ => debug_assert!(matches!((self, other), (Self::Free, Self::Free)), "{self:?} and {other:?}"),
        }
        both
    }

    /// The two axes it's measured about: the one it twists about and the one it swings about, or a hinge's own and the one
    /// along its segment. Each as the segment has it that this one hangs from, by the turn `seat`
    /// ([`Link::seat`](crate::Link::seat)), and then as this one has it. Where the joint reads 0 the two are one. None where
    /// it turns freely.
    #[must_use]
    pub fn axes(&self, seat: Quat) -> Option<[[Vec3; 2]; 2]> {
        let (Self::SwingTwist { twist_axis: one, swing_axis: other, reference, .. }
        | Self::Wrist { twist_axis: one, swing_axis: other, reference, .. }
        | Self::Hinge { axis: one, along: other, reference, .. }) = *self
        else {
            return None;
        };
        let reads_0 = quat_normalize(quat_mul(seat, Quat::from_array(reference)));
        Some([one, other].map(|axis| {
            let own = Vec3::from(axis);
            [quat_rotate(reads_0, own), own]
        }))
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::det::quat_from_axis_angle;

    use super::*;
    use crate::profile::limit_holds;

    const REFERENCE: [f32; 4] = [0.0, 0.6, 0.0, 0.8];

    /// Swings by 0.5 back and 1.0 on about x, 0.5 either way about -z, and twists by 0.3 about y.
    const BALL: JointLimit = JointLimit::SwingTwist {
        twist_axis: [0.0, 1.0, 0.0],
        swing_axis: [1.0, 0.0, 0.0],
        reference: REFERENCE,
        swing: [-0.5, 1.0, -0.5, 0.5],
        twist: [-0.3, 0.3],
        margin: 0.1,
    };
    /// Bends by 0.1 back and 2.6 on about z, and turns by 0.5 in and 0.9 out about y.
    const HINGE: JointLimit = JointLimit::Hinge {
        axis: [0.0, 0.0, 1.0],
        along: [0.0, 1.0, 0.0],
        reference: REFERENCE,
        range: [-0.1, 2.6],
        slack: 0.1,
        turn: [-0.5, 0.9],
        margin: 0.1,
    };
    /// Swings as [`BALL`] does and turns by 1.4 either way, its forearm's turn counted.
    const WRIST: JointLimit = JointLimit::Wrist {
        twist_axis: [0.0, 1.0, 0.0],
        swing_axis: [1.0, 0.0, 0.0],
        reference: REFERENCE,
        swing: [-0.5, 1.0, -0.5, 0.5],
        twist: [-1.4, 1.4],
        margin: 0.1,
    };

    /// What `limit` reads of `q`, a hand's under a forearm that is turned by `above`.
    fn read(limit: &JointLimit, q: Quat, above: f64) -> LimitReading {
        limit.read(&limit.turn(q, above).expect("it has a limit")).expect("it has a limit")
    }

    fn widened(limit: &JointLimit, q: Quat, above: f64) -> JointLimit {
        limit.widened_to(&limit.turn(q, above).expect("it has a limit"))
    }

    /// `parts` one after another, each an axis and an angle, from the reference.
    fn after(parts: &[(Vec3, f32)]) -> Quat {
        parts.iter().fold(Quat::from_array(REFERENCE), |q, &(axis, angle)| {
            quat_normalize(quat_mul(q, quat_from_axis_angle(axis, angle)))
        })
    }

    /// The segment's rotation under its parent, a swing after a twist (an axis and an angle) from the reference.
    fn turned(swing: (Vec3, f32), twist: (Vec3, f32)) -> Quat {
        after(&[swing, twist])
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
    }

    /// Each bound is the wider of the two's, whichever limit is asked, and nothing else changes.
    #[test]
    fn a_limit_of_two_poses_goes_wherever_either_does() {
        let mut others = [BALL, WRIST, HINGE];
        for other in &mut others {
            match other {
                JointLimit::SwingTwist { swing, twist, .. } | JointLimit::Wrist { swing, twist, .. } => {
                    (*swing, *twist) = ([-0.7, 0.6, -0.1, 0.9], [-0.2, 1.8]);
                }
                JointLimit::Hinge { range, slack, turn, .. } => {
                    (*range, *slack, *turn) = ([-0.3, 2.0], 0.2, [-0.9, 0.4]);
                }
                JointLimit::Free => unreachable!(),
            }
        }
        for (limit, other) in [BALL, WRIST, HINGE].into_iter().zip(others) {
            let mut wanted = limit;
            match &mut wanted {
                JointLimit::SwingTwist { swing, twist, .. } | JointLimit::Wrist { swing, twist, .. } => {
                    (*swing, *twist) = ([-0.7, 1.0, -0.5, 0.9], [twist[0], 1.8]);
                }
                JointLimit::Hinge { range, slack, turn, .. } => {
                    (*range, *slack, *turn) = ([-0.3, 2.6], 0.2, [-0.9, 0.9]);
                }
                JointLimit::Free => unreachable!(),
            }
            assert_eq!((limit.either(&other), other.either(&limit)), (wanted, wanted));
            assert_eq!(limit.either(&limit), limit);
        }
        assert_eq!(JointLimit::Free.either(&JointLimit::Free), JointLimit::Free);
    }

    /// The segment turned as its limit reads 0 has both axes where the one above has them, however it's seated there.
    #[test]
    fn a_limits_axes_are_one_where_its_joint_reads_0() {
        let seat = quat_normalize(Quat::from_xyzw(0.3, -0.2, 0.5, 0.7));
        for (limit, axes) in
            [(BALL, [Vec3::Y, Vec3::X]), (WRIST, [Vec3::Y, Vec3::X]), (HINGE, [Vec3::Z, Vec3::Y])]
        {
            let q = Quat::from_array(REFERENCE);
            let found = read(&limit, q, 0.0);
            assert!([found.swing[0], found.swing[1], found.twist].into_iter().all(|part| near(part, 0.0)));
            for ([above, own], axis) in limit.axes(seat).expect("it has axes").into_iter().zip(axes) {
                assert_eq!(own, axis);
                let there = quat_rotate(quat_mul(seat, q), own);
                assert!((above - there).length() < 1e-6, "{above} and {there}");
            }
        }
        assert_eq!(JointLimit::Free.axes(seat), None);
    }

    #[test]
    fn a_turn_splits_into_its_swing_and_its_twist() {
        let turn = |v: DVec3| {
            let half = v.length() * 0.5;
            let v = if half > 0.0 { v * (libm::sin(half) / (half * 2.0)) } else { v };
            DQuat::from_xyzw(v.x, v.y, v.z, libm::cos(half))
        };
        let (axis, swing_axis) = (DVec3::Y, DVec3::X);
        for (one, other, twist) in [(0.3, -0.7, 1.1), (-1.2, 0.0, -2.9), (0.0, 0.0, 0.4), (0.0, 1.5, 0.0)] {
            let swing = turn(swing_axis * one + axis.cross(swing_axis) * other);
            let whole = swing * turn(axis * twist);
            for whole in [whole, -whole] {
                let Turn { swing: [a, b], twist: c } = Turn::new(whole, axis, swing_axis);
                assert!((a - one).abs() < 1e-9 && (b - other).abs() < 1e-9 && (c - twist).abs() < 1e-9);
            }
        }
    }

    #[test]
    fn a_reading_says_how_much_room_is_left_each_way() {
        // y × x is -z.
        let sideways = Vec3::new(0.0, 0.0, -1.0);
        for (swing, twist, swing_room, twist_room) in [
            ((Vec3::X, 0.0), 0.0, 0.5, 0.3),
            ((Vec3::X, 0.4), 0.2, 0.6, 0.1),
            ((Vec3::X, -0.4), -0.2, 0.1, 0.1),
            ((Vec3::X, 1.2), 0.0, -0.2, 0.3),
            ((sideways, 0.6), 0.5, -0.1, -0.2),
        ] {
            let found = read(&BALL, turned(swing, (Vec3::Y, twist)), 0.0);
            assert!(near(found.swing_room, swing_room) && near(found.twist_room, twist_room), "{found:?}");
            assert!(near(found.past(), (-swing_room.min(twist_room)).max(0.0)), "{found:?}");
        }
        // Between two axes the bound is an ellipse's, here one of 1.0 by 0.5, which is nearer than straight on.
        let between =
            read(&BALL, turned((Vec3::new(1.0, 0.0, -1.0) / 2.0_f32.sqrt(), 0.3), (Vec3::Y, 0.0)), 0.0);
        assert!(near(between.swing_room, 0.285_078), "{between:?}");
        assert_eq!(JointLimit::Free.turn(Quat::IDENTITY, 0.0), None);
    }

    /// A bound of 0 is passed by as much as the joint swings about its axis, and by no more for how far it swings
    /// about the other.
    #[test]
    fn noise_about_a_shut_axis_is_only_noise() {
        let JointLimit::SwingTwist { twist_axis, swing_axis, reference, twist, margin, .. } = BALL else {
            unreachable!("it swings")
        };
        let swing = [-0.5, 1.0, 0.0, 0.0];
        let shut = JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin };
        for (off, past) in [(1e-6, 0.0), (0.01, 0.01)] {
            let q = turned((Vec3::new(0.5, 0.0, off).normalize(), 0.5), (Vec3::Y, 0.0));
            let found = read(&shut, q, 0.0).past();
            assert!((found - past).abs() < 1e-4, "{found} past by {off}");
        }
    }

    /// Past an ellipse a reading never says further than it is, nor less than to the box around it, however narrow.
    #[test]
    fn a_swing_far_past_a_narrow_limit_reads_far_past() {
        let degrees = |degrees: f64| degrees * PI / 180.0;
        for (wide, thin) in [(75.0, 15.0), (75.0, 0.0), (60.0, 60.0), (20.0, 90.0)] {
            let (wide, thin) = (degrees(wide), degrees(thin));
            let bounds = [-wide, wide, -thin, thin];
            for step in 0..400_u16 {
                let swing =
                    [degrees(f64::from(step % 20) * 8.0 - 76.0), degrees(f64::from(step / 20) * 8.0 - 76.0)];
                if swing_excess(swing, bounds) <= 1.0 {
                    continue;
                }
                let past = -swing_room(swing, bounds);
                let to_edge = (0..3600_u16)
                    .map(|at| degrees(f64::from(at) / 10.0))
                    .map(|at| [wide * libm::cos(at) - swing[0], thin * libm::sin(at) - swing[1]])
                    .map(|[one, other]| (one * one + other * other).sqrt())
                    .fold(f64::INFINITY, f64::min);
                let to_box = (swing[0].abs() - wide).max(swing[1].abs() - thin);
                assert!(past <= to_edge + 1e-9 && past >= to_box, "{swing:?}: {past}, not {to_edge}");
            }
        }
    }

    /// Two poses a little apart on each side of a half turn's twist read a little apart, and what one of them widens
    /// a limit to leaves the other little past it.
    #[test]
    fn a_twist_past_a_half_turn_is_as_far_as_its_nearer_way_back() {
        let twisted = |twist: f32| turned((Vec3::X, 0.3), (Vec3::Y, twist));
        let read = |limit: &JointLimit, twist: f32| read(limit, twisted(twist), 0.0);
        let (before, after) = (3.12, -3.12);
        assert!(near(read(&BALL, before).twist_room, -2.82) && near(read(&BALL, after).twist_room, -2.82));
        let (turned_on, half_turn) = (std::f32::consts::TAU - 6.24, std::f32::consts::PI);
        for (held, next) in [(before, after), (after, before)] {
            assert!(near(read(&widened(&BALL, twisted(held), 0.0), next).twist_room, -turned_on), "{held}");
        }

        // Most of the way back to one bound, a twist past the other is nearer the first, through the half turn.
        let JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, margin, .. } = BALL else {
            unreachable!("it swings")
        };
        for (twist, held, past) in [([-2.9, 0.3], 3.0, 0.383_185), ([-0.3, 2.9], -3.0, 0.383_185)] {
            let limit = JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin };
            assert!(near(read(&limit, held).twist_room, -past), "{:?}", read(&limit, held));
            let wider = widened(&limit, twisted(held), 0.0);
            let JointLimit::SwingTwist { twist, .. } = wider else { unreachable!("it swings") };
            assert_eq!(twist, [-half_turn, half_turn]);
            // All the way round there's nothing to be near.
            for twist in [held, half_turn, -3.1, 0.0] {
                assert!(near(read(&wider, twist).twist_room, half_turn), "{twist}");
            }
        }
    }

    /// A hinge's bend and stray are where its segment points: a turn about its own length changes neither, and each is
    /// held to bounds of its own.
    #[test]
    fn a_hinge_reads_its_bend_its_stray_and_its_turn_apart() {
        // The segment lies along y and bends about z. It strays about y × z, toward z.
        for (bend, stray, turn, swing_room, twist_room) in [
            (1.0, 0.0, 0.0, 0.1, 0.5),
            (2.55, 0.02, 0.6, 0.05, 0.3),
            (2.7, -0.04, -0.7, -0.1, -0.2),
            (-0.2, 0.3, 1.4, -0.2, -0.5),
            (1.3, -0.15, 3.0, -0.05, -2.1),
            // It bends on through a half turn, and is nearer its straight end.
            (-3.0, 0.0, 0.0, -0.683_185, 0.5),
        ] {
            let q = after(&[(Vec3::Z, bend), (Vec3::X, stray), (Vec3::Y, turn)]);
            let found = read(&HINGE, q, 0.0);
            let [a, b] = found.swing;
            assert!(near(a, bend) && near(b, stray) && near(found.twist, turn), "{found:?}");
            assert!(near(found.swing_room, swing_room) && near(found.twist_room, twist_room), "{found:?}");
        }
        // Straight along its axis a bend is a turn. It says one of the two, and nothing that isn't a number.
        let found = read(&HINGE, after(&[(Vec3::X, std::f32::consts::FRAC_PI_2)]), 0.0);
        assert!(found.swing[1] > 1.57 && found.past() > 1.4 && found.twist.is_finite(), "{found:?}");
    }

    /// A hand's swing is about its palm's own axes: a forearm that rolls, by either joint, doesn't move it.
    #[test]
    fn a_wrist_swings_about_its_palm_however_far_it_is_rolled() {
        // y × x is -z.
        let swing = Vec3::new(0.4, 0.0, -0.3);
        for (hands, forearms) in [(0.0, 0.0), (1.0, 0.0), (-0.3, 1.2), (2.0, -1.1), (-1.0, -1.0)] {
            let q = after(&[(Vec3::Y, hands), (swing.normalize(), swing.length())]);
            let found = read(&WRIST, q, f64::from(forearms));
            assert!(near(found.swing[0], 0.4) && near(found.swing[1], 0.3), "{found:?}");
            assert!(near(found.twist, hands + forearms), "{found:?}");
            assert!(near(found.twist_room, 1.4 - (hands + forearms).abs()), "{found:?}");
        }
    }

    /// The whole turn is that of the hand's joint and its forearm's as one: moving any of it from the one joint to the
    /// other changes nothing, bent wrist or not.
    #[test]
    fn a_wrists_whole_turn_is_the_same_on_whichever_joint_it_is() {
        let swing = (Vec3::new(0.7, 0.0, 0.4).normalize(), 0.9);
        for step in 0..=64_i8 {
            let whole = f32::from(step) * 0.05 - 1.6;
            let all = read(&WRIST, after(&[(Vec3::Y, whole), swing]), 0.0);
            for forearms in [-3.1, -1.4, 0.02, 2.2, 3.1_f32] {
                let split = read(&WRIST, after(&[(Vec3::Y, whole - forearms), swing]), f64::from(forearms));
                let off = (all.twist - split.twist).abs().max((all.past() - split.past()).abs());
                let swings =
                    (0..2).map(|part| (all.swing[part] - split.swing[part]).abs()).fold(off, f32::max);
                assert!(swings < 2e-5, "{whole} with {forearms} below: {all:?}, {split:?}");
            }
        }
    }

    /// Two poses a hair apart read a hair apart, wherever a forearm and a hand have it between them: past a half turn
    /// of the hand, of the forearm and of both. And what one of them widens a limit to leaves the other a hair past it.
    #[test]
    fn a_whole_turn_goes_on_evenly_through_each_parts_half_turn() {
        let hair = 1e-3_f32;
        let half_turn = std::f32::consts::PI;
        // A forearm's own turn as its hinge reads it, which comes out on the other side past a half turn.
        let rolled = |turn: f32| {
            let q = after(&[(Vec3::Z, 0.8), (Vec3::Y, turn)]);
            f64::from(read(&HINGE, q, 0.0).twist)
        };
        let swing = (Vec3::new(0.7, 0.0, 0.4).normalize(), 0.4);
        let pose = |hands: f32, forearms: f32| (after(&[(Vec3::Y, hands), swing]), rolled(forearms));
        let mut pairs = Vec::new();
        for held in [-3.0, -1.4, -0.6, 0.0, 0.3, 1.2, 2.9_f32] {
            for about in [half_turn, -half_turn, 0.0, half_turn - held, -half_turn - held] {
                // Either joint takes the hair's turn, or both do.
                pairs.push([(about - hair * 0.5, held), (about + hair * 0.5, held)]);
                pairs.push([(held, about - hair * 0.5), (held, about + hair * 0.5)]);
                pairs.push([
                    (about - hair * 0.25, held - hair * 0.25),
                    (about + hair * 0.25, held + hair * 0.25),
                ]);
            }
        }
        for pair in pairs {
            let [one, other] = pair.map(|(hands, forearms)| pose(hands, forearms));
            let [a, b] = [one, other].map(|(q, above)| read(&WRIST, q, above));
            assert!((a.past() - b.past()).abs() < hair * 1.1, "{pair:?}: {a:?}, {b:?}");
            assert!(a.twist.abs() <= half_turn && b.twist.abs() <= half_turn, "{pair:?}: {a:?}, {b:?}");
            assert!((a.twist_room - b.twist_room).abs() < hair * 1.1, "{pair:?}: {a:?}, {b:?}");
            for ((q, above), (next, over)) in [(one, other), (other, one)] {
                let past = read(&widened(&WRIST, q, above), next, over).past();
                assert!(past < hair * 1.1, "{pair:?}: {past}");
            }
        }
    }

    #[test]
    fn a_limit_widens_to_a_pose_past_it_and_to_no_other() {
        let ball = |swing: [f32; 4], twist: [f32; 2]| JointLimit::SwingTwist {
            twist_axis: [0.0, 1.0, 0.0],
            swing_axis: [1.0, 0.0, 0.0],
            reference: REFERENCE,
            swing,
            twist,
            margin: 0.1,
        };
        let half_turn = std::f32::consts::PI;
        let still = ball([0.0; 4], [0.0; 2]);
        let ankle = ball([-1.3, 1.3, -0.26, 0.26], [-2.9, 0.4]);
        let wide = ball([-half_turn, half_turn, -0.5, 0.5], [-0.4, 0.4]);
        for limit in [BALL, HINGE, WRIST, still, ankle, wide] {
            let mut widest = limit;
            for step in 0..2000_u16 {
                let share = |of: u16| f32::from(step % of) / f32::from(of) - 0.5;
                let axis = Vec3::new(share(7), share(5), share(11) + 0.01).normalize();
                // Every way there is to turn, a half turn's swing and twist among them, over every forearm.
                let q = turned((axis, share(13) * 6.8), (Vec3::Y, share(17) * 6.6));
                let above = f64::from(share(19) * 6.2);
                let past = read(&limit, q, above).past();
                let wider = widened(&limit, q, above);
                let after = read(&wider, q, above).past();
                assert!(after < 1e-5, "{limit:?}: {after} past {wider:?}");
                assert!(limit_holds(&wider), "the format refuses {wider:?}");
                if past == 0.0 {
                    assert_eq!(wider, limit, "a pose within it changes nothing");
                }
                // Nor does any pose take from a limit, one that was widened before included.
                for (was, now) in [(limit, wider), (widest, widened(&widest, q, above))] {
                    let shrunk = held(&was).into_iter().zip(held(&now)).any(|(was, now)| now < was - 1e-5);
                    assert!(!shrunk, "{was:?} shrank to {now:?}");
                }
                if step % 50 == 0 {
                    widest = widened(&widest, q, above);
                }
            }
        }
    }

    /// How far each bound of a limit is from straight.
    fn held(limit: &JointLimit) -> Vec<f32> {
        match limit {
            JointLimit::SwingTwist { swing, twist, .. } | JointLimit::Wrist { swing, twist, .. } => {
                swing.iter().chain(twist).map(|bound| bound.abs()).collect()
            }
            JointLimit::Hinge { range, slack, turn, .. } => {
                vec![-range[0], range[1], *slack, -turn[0], turn[1]]
            }
            JointLimit::Free => Vec::new(),
        }
    }
}
