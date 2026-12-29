//! How far a joint may turn, and the one way to read a turn against that.
//!
//! The cook reads its clips by this and whoever poses, drives or drops a body reads its poses by it, so the angle a
//! limit was widened to is the angle a solver finds. It is worked out in `f64`, which the cook's bytes rest on and
//! which costs a reader two arc tangents a joint. A solver that keeps eight bodies' limits at once writes that in
//! lanes of its own, and is held to this one by its tests.

use std::f64::consts::PI;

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
/// [`Self::widened_to`] is the limit to keep.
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
    /// `r` turns about `axis` alone, from `range`'s first to its last, and strays off it by `slack` at most.
    ///
    /// **A positive turn bends the joint,** from how it rests, and a negative one straightens it and then goes past.
    /// The far end sets off along `axis` × (the way from the joint to it): a hand forward, a foot back. Read each
    /// joint's own axis: how the two sides' compare depends on how the arms rest (opposite in a T-pose, the same
    /// where they hang).
    Hinge {
        axis: [f32; 3],
        reference: [f32; 4],
        range: [f32; 2],
        slack: f32,
        /// How far before a bound it starts to resist.
        margin: f32,
    },
    /// It turns freely: the pelvis.
    Free,
}

/// A turn from a limit's reference as a swing after a twist, in radians.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Turn {
    /// The swing's rotation vector: its part about the limit's swing axis, then the one about the twist axis × that.
    pub swing: [f64; 2],
    pub twist: f64,
}

impl Turn {
    /// The unit turn `r` about `twist_axis` and `swing_axis`, unit axes at right angles.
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

    /// The unit turn `r` of a hinge about the unit `axis`: its twist is the joint's bend and its swing how it
    /// strays off its axis.
    #[must_use]
    pub fn of_hinge(r: DQuat, axis: DVec3) -> Self {
        Self::new(r, axis, across(DVec3::X, axis))
    }

    /// How far it swings, whichever way.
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
/// A hinge's twist is its bend, and its swing how it strays off its axis.
///
/// **Near a half turn a swing can't be told from a twist,** so both change faster than the joint turns, the more the
/// nearer it comes. Of a limit widened to one tick of a shipped clip, the next tick is past by at most 1.4 times what
/// the joint turned while the swing is under 90°, 1.8 times under 120° and 4.7 times beyond: over 20° for a turn of 5°.
/// Wrists go there, since a hand that holds a spear can lie along its forearm. A swing that goes on through a half turn
/// comes out on the other side at once, up to all its way past the bound there. Whoever holds joints to a reading has
/// to live with that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct LimitReading {
    /// The swing's part about the limit's swing axis, then the one about the twist axis × that.
    pub swing: [f32; 2],
    pub twist: f32,
    /// How far its swing is from its bound, below zero past it: from the ellipse of the two bounds on the side it
    /// swings to, whatever the other two are. At no swing at all, the least of the four.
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

/// A limit's numbers as they're reckoned with.
struct Bounds {
    twist_axis: DVec3,
    swing_axis: DVec3,
    reference: DQuat,
    swing: [f64; 4],
    twist: [f64; 2],
}

impl Bounds {
    fn turn(&self, q: Quat) -> Turn {
        let r = (self.reference.conjugate() * wide(q.to_array())).normalize();
        Turn::new(r, self.twist_axis, self.swing_axis)
    }
}

fn wide(q: [f32; 4]) -> DQuat {
    DQuat::from_array(q.map(f64::from))
}

impl JointLimit {
    /// Its numbers, a hinge's as those of a joint that twists about its axis and swings by its slack: none where
    /// it turns freely.
    fn bounds(&self) -> Option<Bounds> {
        let axis = |axis: [f32; 3]| Vec3::from(axis).as_dvec3();
        match *self {
            Self::SwingTwist { twist_axis, swing_axis, reference, swing, twist, .. } => Some(Bounds {
                twist_axis: axis(twist_axis),
                swing_axis: axis(swing_axis),
                reference: wide(reference),
                swing: swing.map(f64::from),
                twist: twist.map(f64::from),
            }),
            Self::Hinge { axis: hinge, reference, range, slack, .. } => {
                let (hinge, slack) = (axis(hinge), f64::from(slack));
                Some(Bounds {
                    twist_axis: hinge,
                    swing_axis: across(DVec3::X, hinge),
                    reference: wide(reference),
                    swing: [-slack, slack, -slack, slack],
                    twist: range.map(f64::from),
                })
            }
            Self::Free => None,
        }
    }

    /// Where a segment turned by the unit `q` in its parent's frame stands against it. None where it turns freely.
    #[must_use]
    pub fn read(&self, q: Quat) -> Option<LimitReading> {
        let bounds = self.bounds()?;
        let turn = bounds.turn(q);
        Some(LimitReading {
            swing: turn.swing.map(|part| part as f32),
            twist: turn.twist as f32,
            swing_room: swing_room(turn.swing, bounds.swing) as f32,
            twist_room: twist_room(turn.twist, bounds.twist) as f32,
        })
    }

    /// It, reaching to where the unit `q` turns the segment, if that is past it. This is what to keep a joint to
    /// that its clip, or the pose a fall begins from, holds further than a body goes: no solver pulls it back.
    ///
    /// It gives more than the pose alone. The swing's two bounds on the pose's side grow together, so the joint can
    /// go no further the way it swings, but further than it was the ways beside that. A twist whose nearer way back
    /// is on through a half turn is let go all the way round, since no two bounds hold just that. So whoever follows a
    /// joint widens its own limit anew each time, and not the one it got last: it closes again as the joint comes back.
    #[must_use]
    pub fn widened_to(&self, q: Quat) -> Self {
        let Some(bounds) = self.bounds() else { return *self };
        let turn = bounds.turn(q);
        let mut wider = *self;
        match &mut wider {
            Self::SwingTwist { swing, twist, .. } => {
                *twist = twist_to(turn.twist, *twist);
                *swing = swing_to(turn.swing, bounds.swing).map(|bound| bound as f32);
            }
            Self::Hinge { range, slack, .. } => {
                *range = twist_to(turn.twist, *range);
                *slack = slack.max(turn.swung() as f32);
            }
            Self::Free => {}
        }
        wider
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::det::{quat_from_axis_angle, quat_mul, quat_normalize};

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
    const KNEE: JointLimit = JointLimit::Hinge {
        axis: [0.0, 0.0, 1.0],
        reference: REFERENCE,
        range: [-0.1, 2.6],
        slack: 0.1,
        margin: 0.1,
    };

    /// The segment's rotation under its parent, `swing` and then `twist` (an axis and an angle) from the reference.
    fn turned(swing: (Vec3, f32), twist: (Vec3, f32)) -> Quat {
        let turn = |(axis, angle): (Vec3, f32)| quat_from_axis_angle(axis, angle);
        let r = quat_mul(turn(swing), turn(twist));
        quat_normalize(quat_mul(Quat::from_array(REFERENCE), r))
    }

    fn near(a: f32, b: f32) -> bool {
        (a - b).abs() < 1e-5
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
            let found = BALL.read(turned(swing, (Vec3::Y, twist))).expect("it has a limit");
            assert!(near(found.swing_room, swing_room) && near(found.twist_room, twist_room), "{found:?}");
            assert!(near(found.past(), (-swing_room.min(twist_room)).max(0.0)), "{found:?}");
        }
        // Between two axes the bound is an ellipse's, here one of 1.0 by 0.5, which is nearer than straight on.
        let between = BALL.read(turned((Vec3::new(1.0, 0.0, -1.0) / 2.0_f32.sqrt(), 0.3), (Vec3::Y, 0.0)));
        assert!(near(between.expect("it has a limit").swing_room, 0.285_078), "{between:?}");
        assert_eq!(JointLimit::Free.read(Quat::IDENTITY), None);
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
            let found = shut.read(turned((Vec3::new(0.5, 0.0, off).normalize(), 0.5), (Vec3::Y, 0.0)));
            let found = found.expect("it has a limit").past();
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
        let read = |limit: &JointLimit, twist: f32| limit.read(twisted(twist)).expect("it has a limit");
        let (before, after) = (3.12, -3.12);
        assert!(near(read(&BALL, before).twist_room, -2.82) && near(read(&BALL, after).twist_room, -2.82));
        let (turned_on, half_turn) = (std::f32::consts::TAU - 6.24, std::f32::consts::PI);
        for (held, next) in [(before, after), (after, before)] {
            assert!(near(read(&BALL.widened_to(twisted(held)), next).twist_room, -turned_on), "{held}");
        }

        // Most of the way back to one bound, a twist past the other is nearer the first, through the half turn.
        let JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, margin, .. } = BALL else {
            unreachable!("it swings")
        };
        for (twist, held, past) in [([-2.9, 0.3], 3.0, 0.383_185), ([-0.3, 2.9], -3.0, 0.383_185)] {
            let limit = JointLimit::SwingTwist { twist_axis, swing_axis, reference, swing, twist, margin };
            assert!(near(read(&limit, held).twist_room, -past), "{:?}", read(&limit, held));
            let wider = limit.widened_to(twisted(held));
            let JointLimit::SwingTwist { twist, .. } = wider else { unreachable!("it swings") };
            assert_eq!(twist, [-half_turn, half_turn]);
            // All the way round there's nothing to be near.
            for twist in [held, half_turn, -3.1, 0.0] {
                assert!(near(read(&wider, twist).twist_room, half_turn), "{twist}");
            }
        }
    }

    #[test]
    fn a_hinges_twist_is_its_bend_and_its_swing_how_it_strays() {
        for (stray, bend, swing_room, twist_room) in
            [(0.0, 1.0, 0.1, 1.1), (0.04, 2.5, 0.06, 0.1), (0.3, -0.2, -0.2, -0.1)]
        {
            let found = KNEE.read(turned((Vec3::Y, stray), (Vec3::Z, bend))).expect("it has a limit");
            let swung = (found.swing[0] * found.swing[0] + found.swing[1] * found.swing[1]).sqrt();
            assert!(near(found.twist, bend) && near(swung, stray), "{found:?}");
            assert!(near(found.swing_room, swing_room) && near(found.twist_room, twist_room), "{found:?}");
        }
    }

    #[test]
    fn a_limit_widens_to_a_pose_past_it_and_to_no_other() {
        let still = JointLimit::SwingTwist {
            twist_axis: [0.0, 1.0, 0.0],
            swing_axis: [1.0, 0.0, 0.0],
            reference: REFERENCE,
            swing: [0.0; 4],
            twist: [0.0; 2],
            margin: 0.1,
        };
        let ankle = JointLimit::SwingTwist {
            twist_axis: [0.0, 1.0, 0.0],
            swing_axis: [1.0, 0.0, 0.0],
            reference: REFERENCE,
            swing: [-1.3, 1.3, -0.26, 0.26],
            twist: [-2.9, 0.4],
            margin: 0.1,
        };
        let half_turn = JointLimit::SwingTwist {
            twist_axis: [0.0, 1.0, 0.0],
            swing_axis: [1.0, 0.0, 0.0],
            reference: REFERENCE,
            swing: [-std::f32::consts::PI, std::f32::consts::PI, -0.5, 0.5],
            twist: [-0.4, 0.4],
            margin: 0.1,
        };
        for limit in [BALL, KNEE, still, ankle, half_turn] {
            let mut widest = limit;
            for step in 0..2000_u16 {
                let share = |of: u16| f32::from(step % of) / f32::from(of) - 0.5;
                let axis = Vec3::new(share(7), share(5), share(11) + 0.01).normalize();
                // Every way there is to turn, a half turn's swing and twist among them.
                let q = turned((axis, share(13) * 6.8), (Vec3::Y, share(17) * 6.6));
                let past = limit.read(q).expect("it has a limit").past();
                let wider = limit.widened_to(q);
                let after = wider.read(q).expect("it has a limit").past();
                assert!(after < 1e-5, "{limit:?}: {after} past {wider:?}");
                assert!(limit_holds(&wider), "the format refuses {wider:?}");
                if past == 0.0 {
                    assert_eq!(wider, limit, "a pose within it changes nothing");
                }
                // Nor does any pose take from a limit, one that was widened before included.
                for (was, now) in [(limit, wider), (widest, widest.widened_to(q))] {
                    let shrunk = held(&was).into_iter().zip(held(&now)).any(|(was, now)| now < was - 1e-5);
                    assert!(!shrunk, "{was:?} shrank to {now:?}");
                }
                if step % 50 == 0 {
                    widest = widest.widened_to(q);
                }
            }
        }
        assert_eq!(JointLimit::Free.widened_to(Quat::IDENTITY), JointLimit::Free);
    }

    /// How far each bound of a limit is from straight.
    fn held(limit: &JointLimit) -> Vec<f32> {
        match limit {
            JointLimit::SwingTwist { swing, twist, .. } => {
                swing.iter().chain(twist).map(|bound| bound.abs()).collect()
            }
            JointLimit::Hinge { range, slack, .. } => vec![-range[0], range[1], *slack],
            JointLimit::Free => Vec::new(),
        }
    }
}
