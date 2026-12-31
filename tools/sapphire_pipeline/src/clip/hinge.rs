//! Knees and elbows, the joints that bend one way: which way that is, and what a
//! [retarget](super::retarget) makes of one the source straightens.
//!
//! # Forward
//!
//! A knee's bend is signed by its thigh: the line across the hips at rest, carried by the thigh as it
//! turns, which follows a splayed leg and a hip turned out. A shin turned about that line to bring the
//! knee ahead of the line from hip to ankle is bent forward, by a positive angle (`Bend`).
//!
//! An elbow's is signed by its upper arm the same way: at rest, arms out and palms down, it bends the
//! hand toward the body's front (+Z), and the upper arm carries that. What follows says knee, thigh, shin
//! and ankle, and holds for the elbow, the upper arm, the forearm and the wrist.
//!
//! A body's hinge limits bend the same way from axes of their own (`physique::limits`):
//! `a_retarget_and_a_limit_bend_a_hinge_one_way` there holds the two together.
//!
//! # A limb the source straightens comes out straight
//!
//! A retarget carries each bone's turn from rest, so a knee the source bends by `s` comes out bent by
//! `s - d`, where `d` is how much more the source's rests bent than the target's. KayKit's rig rests
//! with its knees 5 to 10° more bent than its targets do, so a leg it straightens lands that far past
//! straight, and its elbows 6° more. So a knee is bent, on each tick, by
//!
//! ```text
//! s - d                    for s >= j, or a d under 0.3°: as the turns carry it, to the bit
//! (s - a)² / (4 (j - d))   for s from a to j
//! 0                        for s from 0 to a
//! s                        for s under 0: a source that bends one past straight means it
//! ```
//!
//! where `j` is `2d`, or the source's bend at rest if that's less, and `a` is `2d - j`. For a `j` of `2d`
//! the curve is `s² / (4d)`. One that joined the line past the source's rest would bend the target's rest,
//! and a rest has to come out as the target's own.
//!
//! The curve meets the line in value and in slope, is straight where the source is, and never turns
//! faster than the source does, so a leg that swings through straight doesn't bounce there. The less a
//! target rests bent the less room it has: on one that rests straight, `j` is `d`, there is no curve, and
//! the limb stops at straight and leaves it at the source's full pace. Every shipped elbow but the
//! warrior's does.
//!
//! **A [gain](super::retarget::RetargetSettings::gain) `g` on the shin** leaves `g` of its own motion, so the
//! turns bend the knee by `r + g (s - q)`, for rests `q` on the source and `r` on the target. That's the line
//! above for a source that bends by `g s` and rests at `g q`, so the rule takes those: a knee is straight where
//! the source's is, rests as the target does, and turns `g` times as fast as the source's at most. Where `g q`
//! is under `r` the turns never reach straight, and leave it bent by `r - g q` there.
//!
//! What changes is the difference from the turns' line, added to the bend the turns made, so an
//! [adjustment](super::retarget::RetargetSettings::adjust) still adds what it does.
//!
//! The shin turns about the thigh's forward axis by the change and the leg swings back so the line from
//! hip to ankle keeps its direction; the foot keeps its turn in model space. The ankle moves out along
//! that line, by what the straighter leg adds to its length. Grounding comes after, so it sees the leg
//! as it will be.
//!
//! A limb that rests bent backward on either rig (hips swapped in a map, a creature's leg) says nothing
//! about forward, so it's left as the turns carry it. [`foot_lock`](super::foot_lock) poses the target, so only
//! a target's leg that rests backward is bent in its own plane there. `Limb::rests_backward` is where both ask.
//! [`HingeReport`] says which were left, and how far the rest were changed.

use std::collections::BTreeMap;

use glam::{Quat, Vec3};
use sapphire_assets::rig::HumanBone;
use sapphire_assets::skeleton::{NO_PARENT, Skeleton};
use sapphire_math::det;

use super::rest_model;
use super::retarget::{Rig, rest_rotations};

/// How far past straight a limb may rest and still count as straight, and how much more bent than the
/// target's the source's may rest and still count as the same, in radians (0.3°): what a modeled rest
/// strays by. The character's left elbow rests 0.1° back.
const RESTS_STRAIGHT: f32 = 0.005;

/// A leg's or an arm's joints, and the line its hinge bends about.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Limb {
    pub upper: usize,
    pub lower: usize,
    pub end: usize,
    /// The line it bends about at rest, in the upper bone's frame: from the right hip to the left for a leg,
    /// and what plays that part for an arm.
    pub left: Vec3,
    /// How far it's bent at rest ([`Bend::angle`]).
    pub rest: f32,
}

impl Limb {
    /// `foot`'s leg on `rig`, if the map names all of it as a chain.
    pub fn leg(rig: Rig<'_>, foot: HumanBone) -> Option<Self> {
        use HumanBone::{LeftFoot, LeftLowerLeg, LeftUpperLeg, RightLowerLeg, RightUpperLeg};
        let (upper, lower) =
            if foot == LeftFoot { (LeftUpperLeg, LeftLowerLeg) } else { (RightUpperLeg, RightLowerLeg) };
        let joint = |bone| rig.map.joint(bone).map(usize::from);
        let (upper, left_hip, right_hip) = (joint(upper)?, joint(LeftUpperLeg)?, joint(RightUpperLeg)?);
        let skeleton = rig.skeleton;
        let rest = rest_model(skeleton);
        let across = rest[left_hip].translation - rest[right_hip].translation;
        let left = det::quat_rotate(det::quat_conjugate(rest_rotations(skeleton)[upper]), across);
        Self::resting([upper, joint(lower)?, joint(foot)?], left, skeleton)
    }

    /// `hand`'s arm on `rig`, if the map names all of it as a chain.
    pub fn arm(rig: Rig<'_>, hand: HumanBone) -> Option<Self> {
        use HumanBone::{LeftHand, LeftLowerArm, LeftUpperArm, RightLowerArm, RightUpperArm};
        let (upper, lower) =
            if hand == LeftHand { (LeftUpperArm, LeftLowerArm) } else { (RightUpperArm, RightLowerArm) };
        let joint = |bone| rig.map.joint(bone).map(usize::from);
        let (upper, lower, end) = (joint(upper)?, joint(lower)?, joint(hand)?);
        let skeleton = rig.skeleton;
        let rest = rest_model(skeleton);
        let along = (rest[lower].translation - rest[upper].translation).try_normalize()?;
        // About this line, a forearm turns its hand to the front.
        let left = det::quat_rotate(
            det::quat_conjugate(rest_rotations(skeleton)[upper]),
            along.cross(Vec3::Z).try_normalize()?,
        );
        Self::resting([upper, lower, end], left, skeleton)
    }

    /// The limb of `joints`, if they're a chain and its bones have lengths.
    fn resting([upper, lower, end]: [usize; 3], left: Vec3, skeleton: &Skeleton) -> Option<Self> {
        if !below(skeleton, lower, upper) || !below(skeleton, end, lower) {
            return None;
        }
        let rest = rest_model(skeleton);
        let limb = Self { upper, lower, end, left, rest: 0.0 };
        let bend = limb.bend(|joint| rest[joint].translation, rest_rotations(skeleton)[upper])?;
        Some(Self { rest: bend.angle(), ..limb })
    }

    /// Whether it rests bent backward, past what a modeled rest strays by: a rig's own build, or its map's
    /// fault, that says nothing about which way is forward.
    pub fn rests_backward(&self) -> bool {
        self.rest < -RESTS_STRAIGHT
    }

    /// Its bend with its joints `at` those places and its upper bone turned by `upper`, in model space.
    pub fn bend(&self, at: impl Fn(usize) -> Vec3, upper: Quat) -> Option<Bend> {
        Bend::of(at(self.upper), at(self.lower), at(self.end), det::quat_rotate(upper, self.left))
    }
}

/// Whether `joint` hangs somewhere below `above`.
pub(super) fn below(skeleton: &Skeleton, joint: usize, above: usize) -> bool {
    let mut at = joint;
    while skeleton.parents[at] != NO_PARENT {
        at = usize::from(skeleton.parents[at]);
        if at == above {
            return true;
        }
    }
    false
}

/// How a limb's hinge bends, about axes square to its upper bone.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Bend {
    /// The axis it bends about, as long as the two bones and the sine of the bend multiplied.
    pub normal: Vec3,
    /// The axis it bends forward about, of unit length.
    pub forward: Vec3,
    /// The sine of its bend about `forward`: negative past straight.
    pub ahead: f32,
    /// The cosine of its bend.
    along: f32,
}

impl Bend {
    /// The bend of a leg at `hip`, `knee` and `ankle`, `left` pointing to the body's left as the thigh
    /// carries it, or of an arm with its own ([`Limb::left`]). `None` for a limb with no length.
    pub fn of(hip: Vec3, knee: Vec3, ankle: Vec3, left: Vec3) -> Option<Self> {
        let (to_hip, to_ankle) = (hip - knee, ankle - knee);
        let along = to_hip.try_normalize()?;
        let normal = to_hip.cross(to_ankle);
        // A thigh along the line across the hips leaves forward open, so any axis square to it does.
        let across = along.cross((-left).cross(along));
        let forward = if across.length() > 1e-4 * left.length() {
            across.normalize()
        } else {
            along.any_orthonormal_vector()
        };
        let lengths = to_hip.length() * to_ankle.length();
        let ahead = normal.dot(forward) / lengths;
        ahead.is_finite().then(|| Self { normal, forward, ahead, along: -to_hip.dot(to_ankle) / lengths })
    }

    /// Its angle forward, in radians: negative past straight. It's the forward part of the bend, so it knows
    /// nothing of the rest: a limb bent a quarter turn or more whose plane swings across sideways goes from a
    /// half turn forward to a half turn back at once. No shipped source does it.
    pub fn angle(&self) -> f32 {
        det::atan2(self.ahead, self.along)
    }
}

/// What the rule adds to a hinge's bend where the source bends by `source`, for rigs that rest bent by
/// `rests` (the source's, the target's), in radians; `None` where the turns stand. The source's two are what
/// a gain leaves of them. See the [module docs](self). Continuous in `source`, but where [`Bend::angle`]
/// jumps from a half turn forward to one back, this jumps by the whole difference of the rests.
pub(super) fn change(source: f32, rests: [f32; 2]) -> Option<f32> {
    let difference = rests[0] - rests[1];
    let join = det::min(2.0 * difference, rests[0]);
    if difference <= 0.0 || source >= join {
        return None;
    }
    if source < 0.0 {
        return Some(difference);
    }
    let short = join - source;
    let curve = 2.0 * (join - difference);
    // Under the curve's foot the leg is straight.
    Some(if short >= curve { difference - source } else { short * short / (2.0 * curve) })
}

/// The hinges a retarget from `source` to `target` leaves alone, as one that rests bent backward: the rigs'
/// own, whatever the clip.
pub fn left_alone(source: Rig<'_>, target: Rig<'_>) -> Vec<HingeReport> {
    Hinge::of(source, target, &BTreeMap::new()).1
}

/// What a retarget did to one hinge over a clip.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HingeReport {
    /// The bone below the hinge: a lower leg or a lower arm.
    pub bone: HumanBone,
    pub outcome: HingeOutcome,
}

/// See [`HingeReport`].
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum HingeOutcome {
    /// Bent otherwise than its turns alone would on `ticks` ticks, by `most` radians at `at`.
    Mended { ticks: usize, most: f32, at: usize },
    /// Left as its turns carry it: it rests bent backward by this many radians, on the source's rig or on
    /// the target's.
    RestsBackward(f32),
}

impl std::fmt::Display for HingeReport {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        let bone = self.bone.name();
        match self.outcome {
            HingeOutcome::Mended { ticks, most, at } => write!(
                f,
                "{bone} kept from bending past straight on {ticks} tick(s), by {:.1}\u{b0} at most, at tick {at}",
                most.to_degrees()
            ),
            HingeOutcome::RestsBackward(by) => write!(
                f,
                "{bone} may fold backward: it rests bent {:.1}\u{b0} backward on one of the rigs, so nothing \
                 keeps it from bending past straight",
                by.to_degrees()
            ),
        }
    }
}

/// One hinge both rigs have, and what a retarget has done to it so far.
pub(super) struct Hinge {
    bone: HumanBone,
    source: Limb,
    pub target: Limb,
    /// The share of the lower bone's own motion that stays.
    gain: f32,
    /// How far it rests bent on the source, as the gain leaves it, and on the target, in radians.
    rests: [f32; 2],
    ticks: usize,
    most: f32,
    at: usize,
}

/// The turns that give a hinge its bend, in model space: the lower bone turns by `bend` about the hinge,
/// then the whole limb by `swing` about its root.
pub(super) struct Mend {
    pub swing: Quat,
    pub bend: Quat,
}

impl Hinge {
    /// The hinges both rigs have, under a retarget's `gains`, and a report of each that rests bent backward.
    pub fn of(
        source: Rig<'_>,
        target: Rig<'_>,
        gains: &BTreeMap<HumanBone, f32>,
    ) -> (Vec<Self>, Vec<HingeReport>) {
        use HumanBone::{
            LeftFoot, LeftHand, LeftLowerArm, LeftLowerLeg, RightFoot, RightHand, RightLowerArm,
            RightLowerLeg,
        };
        let (mut hinges, mut left_alone) = (Vec::new(), Vec::new());
        let limbs = [
            (LeftLowerLeg, LeftFoot, Limb::leg as fn(Rig<'_>, HumanBone) -> Option<Limb>),
            (RightLowerLeg, RightFoot, Limb::leg),
            (LeftLowerArm, LeftHand, Limb::arm),
            (RightLowerArm, RightHand, Limb::arm),
        ];
        for (bone, end, limb) in limbs {
            let (Some(from), Some(to)) = (limb(source, end), limb(target, end)) else { continue };
            if from.rests_backward() || to.rests_backward() {
                let back = -det::min(from.rest, to.rest);
                left_alone.push(HingeReport { bone, outcome: HingeOutcome::RestsBackward(back) });
                continue;
            }
            let gain = gains.get(&bone).copied().unwrap_or(1.0);
            let rests = [gain * from.rest, to.rest];
            // Rests this near each other agree, so the turns stand.
            if rests[0] - rests[1] <= RESTS_STRAIGHT {
                continue;
            }
            hinges.push(Self { bone, source: from, target: to, gain, rests, ticks: 0, most: 0.0, at: 0 });
        }
        (hinges, left_alone)
    }

    /// What the rule turns at `tick`, for a source and a target posed as their joints' places and turns
    /// say; `None` where the turns stand.
    pub fn mend(
        &mut self,
        tick: usize,
        source: (impl Fn(usize) -> Vec3, &[Quat]),
        target: (impl Fn(usize) -> Vec3, &[Quat]),
    ) -> Option<Mend> {
        let bend = self.source.bend(source.0, source.1[self.source.upper])?.angle();
        let change = change(self.gain * bend, self.rests)?;
        let limb = self.target;
        let [root, hinge, end] = [limb.upper, limb.lower, limb.end].map(&target.0);
        let forward = limb.bend(&target.0, target.1[limb.upper])?.forward;
        let bend = det::quat_from_axis_angle(forward, -change);
        let bent = hinge + det::quat_rotate(bend, end - hinge);
        let swing = turn_onto((bent - root).try_normalize()?, (end - root).try_normalize()?);
        self.ticks += 1;
        if change > self.most {
            (self.most, self.at) = (change, tick);
        }
        Some(Mend { swing, bend })
    }

    /// What it did, if anything.
    pub fn report(&self) -> Option<HingeReport> {
        let outcome = HingeOutcome::Mended { ticks: self.ticks, most: self.most, at: self.at };
        (self.ticks > 0).then_some(HingeReport { bone: self.bone, outcome })
    }
}

/// The least turn from one direction to another: [`det::quat_from_rotation_arc`] without its floor, under
/// which a small turn is none.
pub(super) fn turn_onto(from: Vec3, to: Vec3) -> Quat {
    if from.dot(to) < 0.5 {
        return det::quat_from_rotation_arc(from, to);
    }
    let axis = from.cross(to);
    let angle = det::atan2(axis.length(), from.dot(to));
    axis.try_normalize().map_or(Quat::IDENTITY, |axis| det::quat_from_axis_angle(axis, angle))
}

#[cfg(test)]
mod tests;
