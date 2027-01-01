//! A body that can be used: a profile on the skeleton it was cooked on, and the way between that skeleton's joints
//! and the body's segments.

use sapphire_math::{Mat4, Quat, Transform};
use sapphire_serialize::AssetId;

use crate::anchor::{ANCHORS, AnchorId};
use crate::effector::EffectorMap;
use crate::frame::{Frame, is_same_size};
use crate::id::{ProxyId, SegmentId};
use crate::limit::{JointLimit, LimitReading, Turn};
use crate::profile::{
    BodyAnchor, BodyMeasures, BodyProxy, FitSource, MOST_LENGTH, Physique, PhysiqueError, Segment,
    SegmentBinding, SelfPair, SoftRegion,
};

/// A skeleton, as its joints' parents and how each joint rests under its own. A parent comes before its children.
#[derive(Clone, Copy, Debug)]
pub struct Joints<'a> {
    pub parents: &'a [Option<u16>],
    pub rest: &'a [Transform],
}

/// What moves a segment: itself, or the nearest one above it that has a joint.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Ride {
    /// The segment that moves it. A solver makes the two one rigid part.
    pub on: SegmentId,
    /// The joint that moves both.
    pub joint: u16,
    /// Its frame in `on`'s, and so in the joint's: [`Frame::IDENTITY`] for one with a joint of its own.
    pub offset: Frame,
}

/// A mesh's body on its skeleton: all its 19 segments, 18 proxies and 67 standard anchors, there to be looked up.
///
/// Only [`Self::new`] makes one, so whoever holds one never asks whether it is there or fits.
///
/// # Joints and segments
///
/// A segment's pose is its [`Frame`] in its parent segment's, and the pelvis's in the model's space. A skeleton can
/// have joints between two segments (a twist helper, a lower chest under the upper one) and can lack one a segment
/// needs, which then rides its parent. [`Self::segments_from_joints`] and [`Self::joints_from_segments`] are the one
/// way there and back. Helpers keep the locals the pose gives them, and no joint's scale is read or written: a body is
/// rigid.
///
/// # Its size
///
/// Some characters are drawn larger or smaller than their mesh was made, by a scale in their root. Their joints know
/// nothing of it. A body does: [`Self::at_size`] makes the one for such a root, and all of it is in the world's metres,
/// its parts, its segments and [where it stands](Self::placed). The two that go between joints and segments take the
/// size in and out, and nobody else has to think of it.
#[derive(Clone, Debug, PartialEq)]
pub struct Body {
    /// Checked, and never the "none": every segment, proxy and standard anchor is at its number.
    profile: Physique,
    effectors: EffectorMap,
    rides: [Ride; SegmentId::COUNT],
    /// For a segment with a joint whose parent rides another, that other's frame in its parent's.
    above: [Option<Frame>; SegmentId::COUNT],
    /// By joint.
    owners: Vec<SegmentId>,
    rest: [Frame; SegmentId::COUNT],
    size: f32,
}

impl Body {
    /// `profile` as a body on the skeleton `joints`, whose ID is `rig`: what a reader makes once, when it has both,
    /// and keeps. None where the profile is the cook's "none". Refused unless it was cooked on that skeleton and
    /// every segment's path is one the skeleton has.
    pub fn new(profile: Physique, rig: AssetId, joints: Joints<'_>) -> Result<Option<Self>, PhysiqueError> {
        let other = |problem: String| Err(PhysiqueError::OtherRig(problem));
        if profile.rig != rig {
            return other(format!("it was cooked on {}, not {rig}", profile.rig));
        }
        if profile.is_none() {
            return Ok(None);
        }
        profile.check().map_err(PhysiqueError::Damaged)?;
        let Joints { parents, rest } = joints;
        if parents.len() != usize::from(profile.joint_count) || rest.len() != parents.len() {
            return other(format!("it has {} joints, not {}", parents.len(), profile.joint_count));
        }
        // On the paths the profile says who is whose parent. Off them only the skeleton does.
        for (joint, parent) in parents.iter().enumerate() {
            if parent.is_some_and(|parent| usize::from(parent) >= joint) {
                return other(format!("joint {joint} comes before its parent"));
            }
        }

        let still = Ride { on: SegmentId::Pelvis, joint: 0, offset: Frame::IDENTITY };
        let mut rides = [still; SegmentId::COUNT];
        let mut above = [None; SegmentId::COUNT];
        for segment in &profile.segments {
            let id = segment.id;
            let parent = id.parent().map(|parent| rides[parent.index()]);
            rides[id.index()] = match segment.binding {
                SegmentBinding::Joint { joint, helpers } => {
                    let path =
                        &profile.joint_paths[usize::from(helpers.first)..][..usize::from(helpers.count)];
                    let mut at = parent.map(|parent| parent.joint);
                    for &step in path.iter().chain([&joint]) {
                        if parents[usize::from(step)] != at {
                            return other(format!("joint {step} isn't where {id:?}'s path has it"));
                        }
                        at = Some(step);
                    }
                    let rides_on = parent.filter(|parent| Some(parent.on) != id.parent());
                    above[id.index()] = rides_on.map(|parent| parent.offset.inverse());
                    Ride { on: id, joint, offset: Frame::IDENTITY }
                }
                SegmentBinding::FixedParent { translation, rotation } => {
                    let parent = parent.expect("a checked profile's pelvis has a joint");
                    let fixed =
                        Frame { translation: translation.into(), rotation: Quat::from_array(rotation) };
                    Ride { offset: parent.offset.then(fixed), ..parent }
                }
            };
        }
        let moving = |id: SegmentId| {
            let ride = rides[id.index()];
            (ride.on == id).then_some(ride.joint)
        };
        let mut body = Self {
            effectors: profile.effectors().map_err(PhysiqueError::Damaged)?,
            owners: segments_by_joint(moving, parents),
            profile,
            rides,
            above,
            rest: [Frame::IDENTITY; SegmentId::COUNT],
            size: 1.0,
        };
        body.rest = Self::in_model(&body.segments_from_joints(rest));
        Ok(Some(body))
    }

    /// The same body for a character that's drawn `size` times as large as its mesh was made, whatever size this one
    /// is. It weighs what it did. None for no size at all, and for one that has it over [`MOST_LENGTH`] tall. Allocates.
    #[must_use]
    pub fn at_size(&self, size: f32) -> Option<Self> {
        let by = size / self.size;
        let is_one = size > 0.0 && by.is_finite() && self.profile.measures.stature * by <= MOST_LENGTH;
        is_one.then(|| Self {
            profile: self.profile.at_size(by),
            effectors: self.effectors.clone(),
            rides: self.rides.map(|ride| Ride { offset: ride.offset.at_size(by), ..ride }),
            above: self.above.map(|above| above.map(|frame| frame.at_size(by))),
            owners: self.owners.clone(),
            rest: self.rest.map(|frame| frame.at_size(by)),
            size,
        })
    }

    /// How many times as large as its mesh was made it is.
    #[must_use]
    pub fn size(&self) -> f32 {
        self.size
    }

    /// Where a character's `root` has it stand, in metres and with no scale: what goes before [`Self::in_model`]'s
    /// frames for the world's. None if the root draws the character at another size than this body's, or at none.
    #[must_use]
    pub fn placed(&self, root: &Mat4) -> Option<Frame> {
        Frame::and_size(root).filter(|&(_, size)| is_same_size(size, self.size)).map(|(at, _)| at)
    }

    /// The skeleton it is on.
    #[must_use]
    pub fn rig(&self) -> AssetId {
        self.profile.rig
    }

    #[must_use]
    pub fn fit(&self) -> FitSource {
        self.profile.fit
    }

    #[must_use]
    pub fn measures(&self) -> &BodyMeasures {
        &self.profile.measures
    }

    #[must_use]
    pub fn segment(&self, id: SegmentId) -> &Segment {
        &self.profile.segments[id.index()]
    }

    #[must_use]
    pub fn proxy(&self, id: ProxyId) -> &BodyProxy {
        &self.profile.proxies[id.index()]
    }

    /// None for a number of the body's own that it doesn't use. Every standard anchor is there.
    #[must_use]
    pub fn anchor(&self, id: AnchorId) -> Option<&BodyAnchor> {
        let (standard, own) = self.profile.anchors.split_at(ANCHORS.len());
        if id.is_standard() {
            return Some(&standard[id.index()]);
        }
        own.binary_search_by_key(&id.number(), |anchor| anchor.id).ok().map(|at| &own[at])
    }

    /// The flesh under an anchor, if it gives there.
    #[must_use]
    pub fn soft_under(&self, anchor: &BodyAnchor) -> Option<&SoftRegion> {
        self.profile.soft.get(usize::from(anchor.region?))
    }

    /// Everywhere it gives: see [`Physique::soft`].
    #[must_use]
    pub fn soft(&self) -> &[SoftRegion] {
        &self.profile.soft
    }

    /// Its own parts that a pose most often brings together: see [`Physique::self_pairs`].
    #[must_use]
    pub fn self_pairs(&self) -> &[SelfPair] {
        &self.profile.self_pairs
    }

    /// Which part of it each anchor moves.
    #[must_use]
    pub fn effectors(&self) -> &EffectorMap {
        &self.effectors
    }

    /// What moves a segment.
    #[must_use]
    pub fn ride(&self, id: SegmentId) -> Ride {
        self.rides[id.index()]
    }

    /// The segment that joint `joint` goes with: its own, or that of the nearest joint above it that has one, as a
    /// finger goes with its hand. A joint over the pelvis is the pelvis's. None for a joint the skeleton doesn't
    /// have.
    #[must_use]
    pub fn segment_of_joint(&self, joint: u16) -> Option<SegmentId> {
        self.owners.get(usize::from(joint)).copied()
    }

    /// Where each segment is in the model as the skeleton rests, by its number.
    #[must_use]
    pub fn rest(&self) -> &[Frame; SegmentId::COUNT] {
        &self.rest
    }

    /// Each segment's frame in its parent segment's, by its number and the pelvis's in the model's space, from every
    /// joint's local transform.
    ///
    /// # Panics
    ///
    /// If `joints` aren't as many as the skeleton's.
    #[must_use]
    pub fn segments_from_joints(&self, joints: &[Transform]) -> [Frame; SegmentId::COUNT] {
        assert_eq!(joints.len(), self.owners.len(), "a pose has its skeleton's joints");
        let mut segments = [Frame::IDENTITY; SegmentId::COUNT];
        for (to, segment) in segments.iter_mut().zip(&self.profile.segments) {
            *to = match segment.binding {
                SegmentBinding::Joint { joint, .. } => {
                    let local = self.of(&joints[usize::from(joint)]);
                    self.over_joint(segment, joints).map_or(local, |over| over.then(local))
                }
                SegmentBinding::FixedParent { translation, rotation } => {
                    Frame { translation: translation.into(), rotation: Quat::from_array(rotation) }
                }
            };
        }
        segments
    }

    /// Writes the pose `segments`, as [`Self::segments_from_joints`] gives it, back into `joints`: each segment's own
    /// joint, and no other. A joint whose segment is where `joints` already has it keeps its bits, and every joint
    /// keeps its scale. A segment that rides its parent can't be moved, so its frame isn't read.
    ///
    /// # Panics
    ///
    /// If `joints` aren't as many as the skeleton's.
    pub fn joints_from_segments(&self, segments: &[Frame; SegmentId::COUNT], joints: &mut [Transform]) {
        assert_eq!(joints.len(), self.owners.len(), "a pose has its skeleton's joints");
        for (&wanted, segment) in segments.iter().zip(&self.profile.segments) {
            let SegmentBinding::Joint { joint, .. } = segment.binding else { continue };
            let over = self.over_joint(segment, joints);
            let joint = &mut joints[usize::from(joint)];
            let local = self.of(joint);
            if over.map_or(local, |over| over.then(local)) == wanted {
                continue;
            }
            let local = over.map_or(wanted, |over| over.inverse().then(wanted));
            (joint.translation, joint.rotation) = (local.translation / self.size, local.rotation);
        }
    }

    /// A joint's place under its parent, at this body's size.
    fn of(&self, joint: &Transform) -> Frame {
        Frame::of(joint).at_size(self.size)
    }

    /// Where a segment's joint hangs from, in its parent segment's frame. None where that is the parent's own joint.
    fn over_joint(&self, segment: &Segment, joints: &[Transform]) -> Option<Frame> {
        let SegmentBinding::Joint { helpers, .. } = segment.binding else { return None };
        let path = &self.profile.joint_paths[usize::from(helpers.first)..][..usize::from(helpers.count)];
        path.iter().fold(self.above[segment.id.index()], |over, &helper| {
            let local = self.of(&joints[usize::from(helper)]);
            Some(over.map_or(local, |over| over.then(local)))
        })
    }

    /// Where each segment of the pose `segments` is in the model's space, by its number.
    #[must_use]
    pub fn in_model(segments: &[Frame; SegmentId::COUNT]) -> [Frame; SegmentId::COUNT] {
        let mut model = *segments;
        for &id in SegmentId::ALL {
            if let Some(parent) = id.parent() {
                model[id.index()] = model[parent.index()].then(segments[id.index()]);
            }
        }
        model
    }

    /// Where each joint of the pose `segments` stands against its limit, by its segment's number, as
    /// [`Self::segments_from_joints`] gives the pose. None for the pelvis, which turns freely.
    #[must_use]
    pub fn read_limits(
        &self,
        segments: &[Frame; SegmentId::COUNT],
    ) -> [Option<LimitReading>; SegmentId::COUNT] {
        let turns = self.turns(segments);
        std::array::from_fn(|index| self.profile.segments[index].limit.read(turns[index].as_ref()?))
    }

    /// Each joint's limit, by its segment's number, reaching to where the pose `segments` has the joint if that is
    /// past it. These are what to keep the joints to that a clip, or the pose a fall begins from, holds further than a
    /// body goes: no solver pulls them back.
    ///
    /// They give more than the pose alone, since a bound can't grow for one way of turning only. So whoever follows a
    /// pose widens the profile's limits anew each time, and not the ones it got last: they close again as the pose
    /// comes back.
    #[must_use]
    pub fn limits_widened_to(&self, segments: &[Frame; SegmentId::COUNT]) -> [JointLimit; SegmentId::COUNT] {
        let turns = self.turns(segments);
        std::array::from_fn(|index| {
            let limit = &self.profile.segments[index].limit;
            turns[index].as_ref().map_or(*limit, |turn| limit.widened_to(turn))
        })
    }

    /// Each joint's turn as its limit reads it. A segment comes after its parent, whose own turn a hand's counts.
    fn turns(&self, segments: &[Frame; SegmentId::COUNT]) -> [Option<Turn>; SegmentId::COUNT] {
        let mut turns = [None; SegmentId::COUNT];
        for &id in SegmentId::ALL {
            let above =
                id.parent().and_then(|above| turns[above.index()]).map_or(0.0, |turn: Turn| turn.twist);
            turns[id.index()] = self.segment(id).limit.turn(segments[id.index()].rotation, above);
        }
        turns
    }
}

/// Which segment each joint of a skeleton goes with ([`Body::segment_of_joint`]), where `moving` gives the joint a
/// segment has of its own. For the cook, which has to know before there is a body. A joint comes after its parent, as
/// in every skeleton.
#[must_use]
pub fn segments_by_joint(
    moving: impl Fn(SegmentId) -> Option<u16>,
    parents: &[Option<u16>],
) -> Vec<SegmentId> {
    let mut owners: Vec<SegmentId> = Vec::with_capacity(parents.len());
    for (joint, parent) in parents.iter().enumerate() {
        let own = SegmentId::ALL.iter().copied().find(|&id| moving(id).map(usize::from) == Some(joint));
        let above = parent.map_or(SegmentId::Pelvis, |parent| owners[usize::from(parent)]);
        owners.push(own.unwrap_or(above));
    }
    owners
}

#[cfg(test)]
pub(crate) mod tests {
    use std::alloc::System;

    use sapphire_core::alloc::{self, CountingAllocator, PER_THREAD_COUNTS};
    use sapphire_math::Vec3;
    use sapphire_math::det::{quat_from_axis_angle, quat_mul, quat_rotate};

    use super::*;
    use crate::profile::JointRest;
    use crate::profile::tests::{RIG, body, mesh};

    #[global_allocator]
    static GLOBAL: CountingAllocator<System> = CountingAllocator::new(System);

    /// A pose of `count` joints that all turn and move, a different one for each `seed`.
    pub(crate) fn pose(count: usize, seed: u32) -> Vec<Transform> {
        (0..count as u32)
            .map(|joint| {
                let part = |by: u32| ((joint * 31 + seed * 17 + 5) * by % 101) as f32 / 101.0 - 0.5;
                let axis = Vec3::new(part(3), part(7), part(11) + 0.6).normalize();
                Transform {
                    translation: Vec3::new(part(13), part(19), part(23)),
                    rotation: quat_from_axis_angle(axis, part(29) * 4.0),
                    scale: Vec3::ONE,
                }
            })
            .collect()
    }

    pub(crate) fn worn() -> (Body, Vec<Option<u16>>) {
        let (profile, parents) = body();
        let rest = pose(parents.len(), 0);
        let joints = Joints { parents: &parents, rest: &rest };
        (Body::new(profile, RIG, joints).expect("its own skeleton").expect("a body"), parents)
    }

    /// Where each joint of a pose is in the model.
    fn model(parents: &[Option<u16>], joints: &[Transform]) -> Vec<Frame> {
        let mut model: Vec<Frame> = Vec::new();
        for (joint, parent) in joints.iter().zip(parents) {
            let local = Frame::of(joint);
            model.push(parent.map_or(local, |parent| model[usize::from(parent)].then(local)));
        }
        model
    }

    /// How far apart the two are, in metres: at their middles or a metre out.
    fn apart(a: Frame, b: Frame) -> f32 {
        [Vec3::ZERO, Vec3::X, Vec3::Y, Vec3::Z]
            .map(|point| (a.point(point) - b.point(point)).length())
            .into_iter()
            .fold(0.0, f32::max)
    }

    #[test]
    fn a_body_fits_the_skeleton_it_was_cooked_on_and_no_other() {
        let (profile, parents) = body();
        let rest = pose(parents.len(), 0);
        let joints = Joints { parents: &parents, rest: &rest };
        // The cook's "none" is its skeleton's too, and no body.
        let none = Physique::none(RIG);
        assert!(Body::new(none.clone(), RIG, joints).expect("its own skeleton").is_none());
        assert!(Body::new(none, mesh(8), joints).is_err());
        let refused = |profile: Physique, rig: AssetId, joints: Joints<'_>, word: &str| {
            let error = Body::new(profile, rig, joints).expect_err(word).to_string();
            assert!(error.contains(word), "{error}");
        };
        refused(profile.clone(), mesh(8), joints, "cooked on");
        refused(profile.clone(), RIG, Joints { rest: &rest[1..], ..joints }, "joints");
        refused(profile.clone(), RIG, Joints { parents: &parents[1..], rest: &rest[1..] }, "joints");
        // The same joints in another order.
        let mut moved = profile.clone();
        let (thigh, shin) = (SegmentId::LeftThigh.index(), SegmentId::LeftShin.index());
        moved.segments[thigh].binding = profile.segments[shin].binding;
        moved.segments[shin].binding = profile.segments[thigh].binding;
        refused(moved, RIG, joints, "path");
        // A hair's joint, which is on no segment's path, before the one it hangs from, and one that hangs from none.
        let (mut loose, mut rest) = (parents.clone(), rest.clone());
        loose.extend([Some(0), Some(0)]);
        rest.extend(pose(2, 0));
        let hairy = Physique { joint_count: loose.len() as u16, ..profile.clone() };
        assert!(Body::new(hairy.clone(), RIG, Joints { parents: &loose, rest: &rest }).is_ok());
        let last = loose.len() as u16 - 1;
        for parent in [last, last + 1, u16::MAX] {
            loose[usize::from(last) - 1] = Some(parent);
            refused(hairy.clone(), RIG, Joints { parents: &loose, rest: &rest }, "before its parent");
        }
        // A record that no reader of its bytes would have passed is no body either.
        let mut cut = profile;
        cut.proxies.pop();
        refused(cut, RIG, joints, "18");
    }

    #[test]
    fn every_part_is_found_by_its_id() {
        let (mut profile, parents) = body();
        for id in [75, 80] {
            profile.anchors.push(BodyAnchor { id, effector: 38, region: None, ..profile.anchors[0] });
        }
        let rest = pose(parents.len(), 0);
        let joints = Joints { parents: &parents, rest: &rest };
        let body = Body::new(profile, RIG, joints).expect("its own skeleton").expect("a body");
        assert!(SegmentId::ALL.iter().all(|&id| body.segment(id).id == id));
        assert!(ProxyId::ALL.iter().all(|&id| body.proxy(id).id == id));
        for number in 0..AnchorId::LIMIT as u8 {
            let Some(id) = AnchorId::new(number) else { continue };
            let found = body.anchor(id).map(|anchor| anchor.id);
            assert_eq!(found, (id.is_standard() || [75, 80].contains(&number)).then_some(number));
            assert_eq!(body.effectors().part(id).is_some(), found.is_some(), "{number}");
        }
        let anchor = |number| body.anchor(AnchorId::new(number).expect("a number")).expect("there");
        assert_eq!(body.soft_under(anchor(0)), Some(&body.soft()[0]));
        assert_eq!(body.soft_under(anchor(80)), None);
    }

    #[test]
    fn a_segment_without_a_joint_rides_the_nearest_above_that_has_one() {
        let (body, parents) = worn();
        let chest = body.ride(SegmentId::Chest);
        assert_eq!((chest.on, chest.offset), (SegmentId::Chest, Frame::IDENTITY));
        for id in [SegmentId::Neck, SegmentId::LeftClavicle] {
            let ride = body.ride(id);
            assert_eq!((ride.on, ride.joint), (SegmentId::Chest, chest.joint));
            assert!(apart(ride.offset, Frame::IDENTITY) > 0.1);
        }
        // Wherever a pose puts them, the ride's joint and offset say where a segment is.
        let joints = pose(parents.len(), 9);
        let (segments, joints) =
            (Body::in_model(&body.segments_from_joints(&joints)), model(&parents, &joints));
        for &id in SegmentId::ALL {
            let ride = body.ride(id);
            let found = apart(joints[usize::from(ride.joint)].then(ride.offset), segments[id.index()]);
            assert!(found < 1e-5, "{id:?} is {found} m off");
        }
    }

    #[test]
    fn a_joint_goes_with_its_segment_or_the_nearest_above_it() {
        let (body, parents) = worn();
        assert_eq!(body.segment_of_joint(0), Some(SegmentId::Pelvis), "the root is the pelvis's");
        for &id in SegmentId::ALL {
            let ride = body.ride(id);
            assert_eq!(body.segment_of_joint(ride.joint), Some(ride.on));
        }
        // The twist helper over a hand moves with the forearm.
        let helper = parents[usize::from(body.ride(SegmentId::LeftHand).joint)].expect("a parent");
        assert_eq!(body.segment_of_joint(helper), Some(SegmentId::LeftForearm));
        assert_eq!(body.segment_of_joint(parents.len() as u16), None);
    }

    #[test]
    fn a_pose_goes_to_segments_and_back() {
        let (body, parents) = worn();
        for seed in 1..20 {
            let (from, to) = (pose(parents.len(), seed), pose(parents.len(), seed + 100));
            let segments = body.segments_from_joints(&to);
            // `from` with its helpers where `to` has them, and every joint of a segment's own somewhere else.
            let own =
                |joint: usize| SegmentId::ALL.iter().any(|&id| usize::from(body.ride(id).joint) == joint);
            let mut joints: Vec<Transform> =
                (0..parents.len()).map(|joint| if own(joint) { from[joint] } else { to[joint] }).collect();
            joints[3].scale = Vec3::splat(1.5);
            body.joints_from_segments(&segments, &mut joints);
            assert_eq!(joints[3].scale, Vec3::splat(1.5), "a body has no say in a scale");
            for (joint, (found, wanted)) in
                model(&parents, &joints).iter().zip(model(&parents, &to)).enumerate()
            {
                let found = apart(*found, wanted);
                assert!(found < 1e-5, "joint {joint} is {found} m off");
            }
        }
    }

    /// A character drawn at 0.8 is where its scaled root puts its joints, whichever way it stands.
    #[test]
    fn a_body_at_a_size_is_where_a_root_of_that_size_draws_it() {
        let (body, parents) = worn();
        let small = body.at_size(0.8).expect("a size");
        let turn = quat_from_axis_angle(Vec3::Y, 40_f32.to_radians());
        let at = Vec3::new(3.0, 0.5, -2.0);
        let root = Mat4::from_scale_rotation_translation(Vec3::splat(0.8), turn, at);
        let place = small.placed(&root).expect("a root of its size");
        assert!(apart(place, Frame { translation: at, rotation: turn }) < 1e-6, "{place:?}");

        for seed in 1..20 {
            let joints = pose(parents.len(), seed);
            let segments = small.segments_from_joints(&joints);
            let (found, joint_at) = (Body::in_model(&segments), model(&parents, &joints));
            for &id in SegmentId::ALL {
                let (ride, whole) = (body.ride(id), body.ride(id).offset);
                let drawn = joint_at[usize::from(ride.joint)].then(whole);
                let (found, drawn) =
                    (place.then(found[id.index()]), root.transform_point3(drawn.translation));
                assert!((found.translation - drawn).length() < 1e-5, "{id:?}");
                assert_eq!(small.ride(id).offset, whole.at_size(0.8));
            }
            // And back onto the joints, which stay as large as they were.
            let mut back = joints.clone();
            small.joints_from_segments(&segments, &mut back);
            assert_eq!(back, joints);
            let mut other = segments;
            other[SegmentId::Pelvis.index()].translation += Vec3::X * 0.08;
            small.joints_from_segments(&other, &mut back);
            let pelvis = usize::from(small.ride(SegmentId::Pelvis).joint);
            let moved = model(&parents, &back)[pelvis].translation - joint_at[pelvis].translation;
            assert!((moved - Vec3::X * 0.1).length() < 1e-5, "{moved}");
        }
        let rest = pose(parents.len(), 0);
        for (small, large) in Body::in_model(&small.segments_from_joints(&rest)).iter().zip(small.rest()) {
            assert!(apart(*small, *large) < 1e-6);
        }
    }

    #[test]
    fn a_body_at_a_size_has_every_length_at_it_and_its_own_weight() {
        let (mut profile, parents) = body();
        profile.soft[0].center = [0.01, 0.02, 0.03];
        let hangs = JointRest { turn: [0.0, 0.0, 0.0, 1.0], stiffness: 6.0 };
        profile.segments[SegmentId::LeftFoot.index()].rest = Some(hangs);
        let rest = pose(parents.len(), 0);
        let joints = Joints { parents: &parents, rest: &rest };
        let body = Body::new(profile, RIG, joints).expect("its own skeleton").expect("a body");
        let small = body.at_size(0.5).expect("a size");
        assert_eq!((small.size(), body.size()), (0.5, 1.0));
        assert_eq!(small.at_size(1.0).expect("a size"), body, "a half is no rounding");
        let (near, far) = (small.measures(), body.measures());
        assert_eq!((near.stature, near.hip_height), (far.stature * 0.5, far.hip_height * 0.5));
        assert_eq!(near.mass, far.mass);
        assert!(far.hip_height > 0.0);
        for &id in ProxyId::ALL {
            let point = Vec3::new(0.3, -0.2, 0.1);
            let (near, far) = (small.proxy(id).distance(point * 0.5), body.proxy(id).distance(point));
            assert!((near - far * 0.5).abs() < 1e-6, "{id:?}");
        }
        for id in AnchorId::standard() {
            let (near, far) = (small.anchor(id).expect("there"), body.anchor(id).expect("there"));
            assert_eq!(near.point, far.point.map(|along| along * 0.5));
            assert_eq!(
                (near.normal, near.radius, near.offset),
                (far.normal, far.radius * 0.5, far.offset * 0.5)
            );
        }
        for &id in SegmentId::ALL {
            let (near, far) = (small.segment(id), body.segment(id));
            assert_eq!((near.mass, near.limit, near.strength), (far.mass, far.limit, far.strength));
            assert_eq!(near.inertia, far.inertia.map(|about| about * 0.25));
            assert_eq!(near.com_offset, far.com_offset.map(|along| along * 0.5));
            // What it weighs pulls at half the arm.
            assert_eq!(near.rest, far.rest.map(|rest| JointRest { stiffness: rest.stiffness * 0.5, ..rest }));
        }
        let (near, far) = (small.soft()[0], body.soft()[0]);
        assert_eq!((near.compression_m, near.falloff_m), (far.compression_m * 0.5, far.falloff_m * 0.5));
        assert_eq!((near.center, near.bulge), (far.center.map(|along| along * 0.5), far.bulge));
        for size in [0.0, -1.0, f32::NAN, f32::INFINITY, 1000.0] {
            assert!(body.at_size(size).is_none(), "{size}");
        }
    }

    #[test]
    fn a_root_that_draws_no_one_size_places_nobody() {
        let (body, _) = worn();
        let turned = Mat4::from_quat(quat_from_axis_angle(Vec3::Y, 0.7));
        assert!(body.placed(&turned).is_some());
        let leaned = Mat4::from_quat(quat_from_axis_angle(Vec3::Z, 0.6));
        let sheared = leaned * Mat4::from_scale(Vec3::new(1.0, 2.0, 1.0)) * turned;
        for root in [
            Mat4::from_scale(Vec3::splat(0.8)),
            Mat4::from_scale(Vec3::new(1.0, 0.9, 1.0)),
            Mat4::from_scale(Vec3::new(-1.0, 1.0, 1.0)),
            Mat4::from_translation(Vec3::splat(f32::NAN)),
            Mat4::ZERO,
            sheared,
        ] {
            assert_eq!(body.placed(&(turned * root)), None, "{root}");
        }
        assert!(Frame::and_size(&Mat4::from_scale(Vec3::splat(0.8))).is_some());
    }

    #[test]
    fn a_joint_that_its_segment_leaves_alone_keeps_its_bits() {
        let (body, parents) = worn();
        let before = pose(parents.len(), 4);
        let mut segments = body.segments_from_joints(&before);
        let mut joints = before.clone();
        body.joints_from_segments(&segments, &mut joints);
        assert_eq!(joints, before);
        let hand = &mut segments[SegmentId::LeftHand.index()];
        hand.rotation = quat_from_axis_angle(Vec3::X, 0.4);
        body.joints_from_segments(&segments, &mut joints);
        let moved: Vec<usize> = (0..joints.len()).filter(|&joint| joints[joint] != before[joint]).collect();
        assert_eq!(moved, [usize::from(body.ride(SegmentId::LeftHand).joint)]);
    }

    /// An arm's roll is one turn, whichever of its joints a skeleton puts it on: the elbow's, a helper's over the hand
    /// or the hand's own. The hand's limit reads all of it, and a body widened to it holds it.
    #[test]
    fn a_hands_limit_reads_the_whole_roll_of_its_arm() {
        let (profile, _) = body();
        let (body, parents) = worn();
        let hand = usize::from(body.ride(SegmentId::LeftHand).joint);
        let helper = usize::from(parents[hand].expect("a helper over the hand"));
        let forearm = usize::from(body.ride(SegmentId::LeftForearm).joint);
        let about = |axis: Vec3, angle: f32| quat_from_axis_angle(axis, angle);
        for (elbows, helpers, hands) in [
            (0.0, 0.0, 0.0),
            (0.9, 0.0, 0.2),
            (0.0, 1.1, 0.0),
            (0.3, 0.4, 0.4),
            (-1.2, 0.3, -1.6),
            (2.8, 0.9, -0.4),
        ] {
            let mut joints = vec![Transform::IDENTITY; parents.len()];
            // In the test's body a segment lies along y and an elbow bends about x.
            joints[forearm].rotation = quat_mul(about(Vec3::X, 1.2), about(Vec3::Y, elbows));
            joints[helper].rotation = about(Vec3::Y, helpers);
            joints[hand].rotation = quat_mul(about(Vec3::Y, hands), about(Vec3::X, -0.8));
            let segments = body.segments_from_joints(&joints);
            let readings = body.read_limits(&segments);
            assert_eq!(readings[SegmentId::Pelvis.index()], None);
            let reading = |id: SegmentId| readings[id.index()].expect("it has a limit");
            let (elbow, wrist) = (reading(SegmentId::LeftForearm), reading(SegmentId::LeftHand));
            let whole = elbows + helpers + hands;
            let whole = if whole > std::f32::consts::PI { whole - std::f32::consts::TAU } else { whole };
            assert!((elbow.swing[0] - 1.2).abs() < 1e-5 && (elbow.twist - elbows).abs() < 1e-5, "{elbow:?}");
            assert!((wrist.swing[0] + 0.8).abs() < 1e-5 && wrist.swing[1].abs() < 1e-5, "{wrist:?}");
            assert!((wrist.twist - whole).abs() < 1e-5, "{wrist:?}, not {whole}");

            let mut profile = profile.clone();
            for (segment, limit) in profile.segments.iter_mut().zip(body.limits_widened_to(&segments)) {
                segment.limit = limit;
            }
            let rest = pose(parents.len(), 0);
            let wider = Body::new(profile, RIG, Joints { parents: &parents, rest: &rest });
            let wider = wider.expect("the format takes a widened limit").expect("a body");
            for (id, reading) in SegmentId::ALL.iter().zip(wider.read_limits(&segments)) {
                assert!(reading.is_none_or(|reading| reading.past() < 1e-5), "{id:?}: {reading:?}");
            }
        }
    }

    #[test]
    fn what_a_frame_asks_allocates_nothing() {
        assert!(alloc::is_installed());
        if !PER_THREAD_COUNTS {
            return;
        }
        let (body, parents) = worn();
        let (from, mut to) = (pose(parents.len(), 1), pose(parents.len(), 2));
        let (past, counts) = alloc::count_in_scope(|| {
            let segments = body.segments_from_joints(&from);
            body.joints_from_segments(&segments, &mut to);
            let model = Body::in_model(&segments);
            let mut past = 0.0;
            for reading in body.read_limits(&segments).into_iter().flatten() {
                past += reading.past();
            }
            let widened = body.limits_widened_to(&segments);
            past += f32::from(u8::from(widened[0] == JointLimit::Free));
            let palm = AnchorId::named("palm_l").and_then(|palm| body.anchor(palm)).expect("a palm");
            let skin = body.proxy(palm.proxy).distance(model[palm.segment.index()].translation);
            past + skin
        });
        assert!(past.is_finite());
        assert_eq!(counts.allocations, 0);
    }

    #[test]
    fn a_frame_and_its_inverse_undo_each_other() {
        let frame = Frame::of(&pose(1, 3)[0]);
        assert!(apart(frame.then(frame.inverse()), Frame::IDENTITY) < 1e-6);
        let point = Vec3::new(0.3, -0.2, 1.0);
        assert!((frame.inverse().point(frame.point(point)) - point).length() < 1e-6);
        assert!(
            (quat_rotate(frame.rotation, point) + frame.translation - frame.point(point)).length() < 1e-6
        );
    }
}
