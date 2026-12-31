//! How far somebody is drawn from the pose they'd have: what a group leaves on whoever goes, and what a blow does to
//! them. It dies away, so nobody jumps back into their pose.

use std::f32::consts::PI;

use sapphire_math::det::{quat_angle_between, quat_conjugate, quat_mul, quat_normalize, quat_slerp};
use sapphire_math::{Quat, Vec3};

use crate::body::Body;
use crate::frame::Frame;
use crate::id::{ProxyId, SegmentId};

/// How far each joint may turn a tick where an offset fades, in radians.
const MOST_TURN: f32 = 10.0 * PI / 180.0;
/// Less than this can't be seen, in metres and in radians a joint.
const NOTHING_WAY: f32 = 1e-5;
const NOTHING_TURN: f32 = 1e-4;

/// A pose: a frame a segment under its parent's, and the pelvis's in the space of whoever poses.
type Pose = [Frame; SegmentId::COUNT];

/// What's added to a pose: a way for the pelvis and a turn for every joint. No bone gets longer by it.
#[derive(Clone, Debug, PartialEq)]
pub struct Offset {
    /// How far the pelvis is moved, along the axes of the space it's in.
    moved: Vec3,
    /// The turn that goes before each segment's own, in its parent's axes.
    turned: [Quat; SegmentId::COUNT],
}

impl Offset {
    /// How far anybody may be drawn elsewhere than they were in a tick, in metres, beyond what their clip and their own way
    /// do: this for the point of the body that goes farthest. A hand moves by all the joints above it, so a bound on the
    /// joints alone lets it jump. With half as much an arm that has to go round somebody comes too late.
    pub const MOST_WAY: f32 = 0.05;

    pub const NOTHING: Self = Self { moved: Vec3::ZERO, turned: [Quat::IDENTITY; SegmentId::COUNT] };

    /// What `drawn` adds to `target`.
    #[must_use]
    pub fn between(target: &[Frame; SegmentId::COUNT], drawn: &[Frame; SegmentId::COUNT]) -> Self {
        Self {
            moved: drawn[0].translation - target[0].translation,
            turned: std::array::from_fn(|s| {
                quat_normalize(quat_mul(drawn[s].rotation, quat_conjugate(target[s].rotation)))
            }),
        }
    }

    /// The same for a body `by` times as large.
    #[must_use]
    pub fn at_size(&self, by: f32) -> Self {
        Self { moved: self.moved * by, ..self.clone() }
    }

    /// `target` with this added.
    #[must_use]
    pub fn on(&self, target: &[Frame; SegmentId::COUNT]) -> [Frame; SegmentId::COUNT] {
        let mut pose = *target;
        pose[0].translation += self.moved;
        for (frame, &turn) in pose.iter_mut().zip(&self.turned) {
            frame.rotation = quat_normalize(quat_mul(turn, frame.rotation));
        }
        pose
    }

    /// The offset `share` of the way from this to `to`. All joints go the same share of their way, so a hand goes straight.
    #[must_use]
    pub fn blend(&self, to: &Self, share: f32) -> Self {
        Self {
            moved: self.moved.lerp(to.moved, share),
            turned: std::array::from_fn(|s| quat_slerp(self.turned[s], to.turned[s], share)),
        }
    }

    /// The largest turn between a joint's part of this and of `other`.
    fn turn_to(&self, other: &Self) -> f32 {
        let turns = self.turned.iter().zip(&other.turned).map(|(&one, &two)| quat_angle_between(one, two));
        turns.fold(0.0, f32::max)
    }

    /// Whether nobody could see it.
    #[must_use]
    pub fn is_nothing(&self) -> bool {
        self.moved.length() < NOTHING_WAY && self.turn_to(&Self::NOTHING) < NOTHING_TURN
    }

    /// As far from this toward `to` as may be drawn after `ticks`, for a body that is at `target` without either: no point of
    /// it goes more than [`Self::MOST_WAY`] a tick, nor any joint more than 10°.
    #[must_use]
    pub fn toward(&self, to: &Self, ticks: f32, body: &Body, target: &[Frame; SegmentId::COUNT]) -> Self {
        let from = Body::in_model(&self.on(target));
        let is_too_far = |share: f32| {
            farthest(body, &from, &Body::in_model(&self.blend(to, share).on(target))) > Self::MOST_WAY * ticks
        };
        let turn = self.turn_to(to);
        let mut share = if turn > MOST_TURN * ticks { MOST_TURN * ticks / turn } else { 1.0 };
        if is_too_far(share) {
            // The way grows with the share. Halved 16 times it's as good as exact, and never past the bound.
            let (mut near, mut far) = (0.0, share);
            for _ in 0..16 {
                let middle = (near + far) / 2.0;
                if is_too_far(middle) { far = middle } else { near = middle }
            }
            share = near;
        }
        if share < 1.0 { self.blend(to, share) } else { to.clone() }
    }

    /// How far the point of a body goes that goes farthest from this to `other`, if it's at `target` without either.
    #[must_use]
    pub fn way_to(&self, other: &Self, body: &Body, target: &[Frame; SegmentId::COUNT]) -> f32 {
        farthest(body, &Body::in_model(&self.on(target)), &Body::in_model(&other.on(target)))
    }
}

/// How far the point of a body goes that goes farthest between two poses, each given in one space for all its segments.
fn farthest(body: &Body, from: &Pose, to: &Pose) -> f32 {
    let of_proxy = |&id: &ProxyId| {
        let proxy = body.proxy(id);
        let [from, to] = [from, to].map(|pose| pose[proxy.segment.index()]);
        let turn = quat_angle_between(from.rotation, to.rotation);
        // On a segment, what goes farthest is at one of the capsule's ends, and its skin goes by the turn beyond.
        let ends = [(proxy.a, proxy.radius_a), (proxy.b, proxy.radius_b)];
        let way = ends.map(|(end, radius)| {
            let end = Vec3::from_array(end);
            from.point(end).distance(to.point(end)) + turn * radius
        });
        way[0].max(way[1])
    };
    ProxyId::ALL.iter().map(of_proxy).fold(0.0, f32::max)
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::body::tests::{pose, worn};

    fn poses(body: &Body, count: usize) -> [Pose; 3] {
        [0, 1, 2].map(|seed| body.segments_from_joints(&pose(count, seed)))
    }

    /// What a pose adds to another gives it back, all but the bones' lengths, which are the first's.
    #[test]
    fn what_lies_between_two_poses_leads_from_one_to_the_other() {
        let (body, parents) = worn();
        let [target, drawn, _] = poses(&body, parents.len());
        let offset = Offset::between(&target, &drawn);
        for (s, (got, wanted)) in offset.on(&target).iter().zip(&drawn).enumerate() {
            assert!(quat_angle_between(got.rotation, wanted.rotation) < 1e-3, "segment {s}");
            let place = if s == 0 { wanted.translation } else { target[s].translation };
            assert!(got.translation.distance(place) < 1e-6, "segment {s}");
        }
        assert!(!offset.is_nothing());
        assert!(Offset::between(&target, &target).is_nothing());
        assert!(Offset::NOTHING.is_nothing());
    }

    /// It goes where it's told in steps that no point of the body and no joint breaks, and it gets there.
    #[test]
    fn it_fades_no_faster_than_anybody_may_be_drawn_elsewhere() {
        let (body, parents) = worn();
        let [target, drawn, _] = poses(&body, parents.len());
        let mut left = Offset::between(&target, &drawn);
        let mut ticks = 0;
        while !left.is_nothing() {
            let next = left.toward(&Offset::NOTHING, 0.5, &body, &target);
            assert!(left.way_to(&next, &body, &target) <= Offset::MOST_WAY * 0.5 * 1.001);
            assert!(left.turn_to(&next) <= MOST_TURN * 0.5 * 1.001);
            (left, ticks) = (next, ticks + 1);
            assert!(ticks < 400, "it never gets there");
        }
        assert_eq!(left, Offset::NOTHING, "to the bit");
        assert!(ticks > 4);
    }

    /// A share of the way between two is that share of every joint's turn and of the pelvis's way.
    #[test]
    fn a_blend_goes_the_same_share_of_every_way() {
        let (body, parents) = worn();
        let [target, one, other] = poses(&body, parents.len());
        let [one, other] = [&one, &other].map(|drawn| Offset::between(&target, drawn));
        let part = one.blend(&other, 0.25);
        assert!(part.moved.distance(one.moved + (other.moved - one.moved) * 0.25) < 1e-6);
        for s in 0..SegmentId::COUNT {
            let [way, all] =
                [part.turned[s], other.turned[s]].map(|to| quat_angle_between(one.turned[s], to));
            assert!((way - all * 0.25).abs() < 2e-3, "segment {s}: {way} of {all}");
        }
    }
}
