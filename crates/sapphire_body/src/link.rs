//! The joint between two segments that a solver has bodies for, and what lies between the two.
//!
//! A solver has no body for every segment: a clavicle has no thickness, and a ragdoll leaves a neck to the chest. So what is
//! one joint to it can be two or three of the skeleton's, as an arm hangs from a chest over a clavicle. How far it goes is
//! the lower segment's limit, which is read under the segment right above, and none of the solver's bodies says how that one
//! is turned. A [`Link`] is the way from the one to the other.

use sapphire_math::Quat;
use sapphire_math::det::{quat_conjugate, quat_mul, quat_normalize};

use crate::body::Body;
use crate::frame::Frame;
use crate::id::SegmentId;
use crate::profile::SegmentBinding;

/// The joint that hangs a segment from one above it: see [`Body::link`].
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Link {
    above: SegmentId,
    segment: SegmentId,
    moves: bool,
}

impl Link {
    /// The segment whose joint it is, and whose limit says how far it goes.
    #[must_use]
    pub fn segment(self) -> SegmentId {
        self.segment
    }

    /// Whether a pose can move the segment's socket in the one above: a joint lies between the two's own, another segment's
    /// or a helper. A clip that slides the segment's own joint, for squash or stretch, with nothing between isn't seen: no
    /// shipped clip does.
    #[must_use]
    pub fn moves(self) -> bool {
        self.moves
    }

    /// Where the pose `segments`, as [`Body::segments_from_joints`] gives it, puts the segment in the one above, but for its
    /// own turn. A helper over any of those between counts, since it's in the frame of the segment it leads to.
    #[must_use]
    pub fn seat(self, segments: &[Frame; SegmentId::COUNT]) -> Frame {
        let hangs = Frame { rotation: Quat::IDENTITY, ..segments[self.segment.index()] };
        self.over(self.segment, segments).then(hangs)
    }

    /// The frame that `id` hangs in, its parent's, in the segment above.
    fn over(self, id: SegmentId, segments: &[Frame; SegmentId::COUNT]) -> Frame {
        match id.parent() {
            Some(parent) if parent != self.above => {
                self.over(parent, segments).then(segments[parent.index()])
            }
            _ => Frame::IDENTITY,
        }
    }

    /// How the segment is turned under its own parent, as its limit reads it, for two bodies whose segments are turned by
    /// `turns` in one space, the one above first. `seat` is the turn of the [`Self::seat`] they hang by.
    #[must_use]
    pub fn turn(seat: Quat, turns: [Quat; 2]) -> Quat {
        let [above, segment] = turns;
        quat_normalize(quat_mul(quat_conjugate(quat_mul(above, seat)), segment))
    }
}

impl Body {
    /// The joint that hangs `segment` from `above`, for a solver that has bodies for these two and for none between them.
    /// None where `above` isn't above it, or where one of the two has no joint of its own.
    #[must_use]
    pub fn link(&self, above: SegmentId, segment: SegmentId) -> Option<Link> {
        if [above, segment].into_iter().any(|id| self.ride(id).on != id) {
            return None;
        }
        let helpers = |id: SegmentId| match self.segment(id).binding {
            SegmentBinding::Joint { helpers, .. } => Some(helpers.count),
            SegmentBinding::FixedParent { .. } => None,
        };
        let mut moves = helpers(segment) > Some(0);
        let mut at = segment.parent()?;
        while at != above {
            moves |= helpers(at).is_some();
            at = at.parent()?;
        }
        Some(Link { above, segment, moves })
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec3;
    use sapphire_math::det::quat_angle_between;

    use super::*;
    use crate::body::Joints;
    use crate::body::tests::{pose, worn};
    use crate::profile::tests::RIG;
    use SegmentId as S;

    /// What a ragdoll and a solver with hands make joints of, on one side, and whether a pose moves the socket: of the plain
    /// body, whose clavicles and neck have no joint and whose hand has a helper over it, and of [`jointed`].
    const PAIRS: [([SegmentId; 2], [bool; 2]); 9] = [
        ([S::Pelvis, S::Abdomen], [false, false]),
        ([S::Abdomen, S::Chest], [false, false]),
        ([S::Pelvis, S::Chest], [true, true]),
        ([S::Chest, S::Head], [false, true]),
        ([S::Chest, S::LeftUpperArm], [false, true]),
        ([S::LeftUpperArm, S::LeftForearm], [false, false]),
        ([S::LeftForearm, S::LeftHand], [true, false]),
        ([S::Pelvis, S::LeftThigh], [false, false]),
        ([S::LeftShin, S::LeftFoot], [false, false]),
    ];

    /// A body each of whose segments has a joint of its own, and no joint besides.
    fn jointed() -> Body {
        let profile = crate::plain::physique(RIG, S::COUNT as u16, |id| vec![id.index() as u16]);
        let parents: Vec<_> = S::ALL.iter().map(|id| id.parent().map(|above| above.index() as u16)).collect();
        let rest = pose(parents.len(), 0);
        let joints = Joints { parents: &parents, rest: &rest };
        Body::new(profile, RIG, joints).expect("its own skeleton").expect("a body")
    }

    /// The two bodies, and how many joints each has.
    fn both() -> [(Body, usize); 2] {
        let (plain, parents) = worn();
        [(plain, parents.len()), (jointed(), S::COUNT)]
    }

    /// Two bodies apart, and what's between them only in the seat: the way there ends where the pose has the segment, and
    /// the way back finds the turn its limit reads.
    #[test]
    fn a_link_has_a_segment_where_its_pose_does() {
        for (body, count) in both() {
            for seed in 1..10 {
                let segments = body.segments_from_joints(&pose(count, seed));
                let model = Body::in_model(&segments);
                for ([above, segment], _) in PAIRS {
                    let link = body.link(above, segment).expect("the one is above the other");
                    assert_eq!(link.segment(), segment);
                    let [above, own] = [above, segment].map(|id| model[id.index()]);
                    let seat = link.seat(&segments);
                    let off = above.point(seat.translation).distance(own.translation);
                    let turn = Link::turn(seat.rotation, [above.rotation, own.rotation]);
                    let turned = quat_angle_between(turn, segments[segment.index()].rotation);
                    assert!(off < 1e-5 && turned < 2e-3, "{segment:?} is {off} m and {turned} rad off");
                }
            }
        }
    }

    /// The seat is the same in every pose but where a joint lies between: another segment's, or a helper.
    #[test]
    fn a_pose_moves_a_socket_only_by_a_joint_between() {
        for (which, (body, count)) in both().into_iter().enumerate() {
            // Every joint turns, and none slides.
            let poses = [1, 2].map(|seed| {
                let mut joints = pose(count, seed);
                joints.iter_mut().for_each(|joint| joint.translation = Vec3::Y * 0.2);
                body.segments_from_joints(&joints)
            });
            for ([above, segment], moves) in PAIRS {
                let link = body.link(above, segment).expect("the one is above the other");
                assert_eq!(link.moves(), moves[which], "{segment:?} under {above:?}");
                let [one, other] = poses.each_ref().map(|segments| link.seat(segments));
                assert_eq!(one != other, moves[which], "{segment:?} under {above:?}");
            }
        }
    }

    #[test]
    fn nothing_hangs_from_what_isnt_above_it() {
        let (plain, _) = worn();
        for [above, segment] in [
            [S::LeftForearm, S::LeftUpperArm],
            [S::Chest, S::Chest],
            [S::RightUpperArm, S::LeftForearm],
            [S::Pelvis, S::Pelvis],
            // Neither its neck nor its clavicles have a joint.
            [S::Neck, S::Head],
            [S::Chest, S::Neck],
        ] {
            assert_eq!(plain.link(above, segment), None, "{segment:?} under {above:?}");
        }
        assert!(jointed().link(S::Neck, S::Head).is_some());
    }
}
