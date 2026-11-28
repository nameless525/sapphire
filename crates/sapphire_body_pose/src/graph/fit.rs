//! The feet fitted to the controller (M6 A7): a graph's [`Fit`] bound to a character's rig.
//!
//! A locomotion blend's rate plays its gaits at the controller's speed, but its feet don't travel at it:
//! below the walk the idle's share of the pose shrinks the stride and the lift into a shuffle, the rate's
//! clamp holds the slowest walk too fast, and a clip's feet carry it a little further, shorter or another way
//! than its sample's place says. A planted sole then skates. Each frame the player knows the controller's
//! velocity and the blend's, so after the layers and before foot IK it fits them:
//!
//! - **The idle's share:** moving, the blend's unsynced samples (the idle) give their weight to the synced
//!   gaits, in proportion, all of it from [`IDLE_SPEED`] of the blend's speed on.
//! - **Orientation:** where the feet travel another way than the controller, the hips turn toward the
//!   motion by up to [`Fit::orient`], and the spine turns back by as much, so the chest keeps its facing.
//! - **Stride:** each ankle's place along the motion, about the hips' place on the ground, is scaled by the
//!   ratio of the controller's ground speed along it to the feet's, held to [`Fit::stride`], and each leg's
//!   two-bone solve carries its ankle there with the foot kept as it was turned. Past the clamp the rest
//!   slides, as before.
//!
//! The feet's speed is each synced clip's travel a cycle on its planted ankle, measured as the graph binds
//! ([`travel_of`]), by the blend's weights at the cycles a second its rate plays. Foot IK then grounds what
//! this leaves, as it grounds a clip. It runs only over the ground's blend, with no move, reaction, gather or
//! footwork playing, and fades in and out over [`FADE_TICKS`] of the owner's clock, so hitstop holds it.
//!
//! **Presentation only.** The fixed step never fits the feet: a fixed body binds no fit
//! (`GraphProgram::for_fixed_step`) and a pinned player skips it. It reads the speed and heading that
//! [`GraphInput`](super::GraphInput) already has, never a field of its own, and samples no clip once bound.
//! Allocates nothing once bound.

use sapphire_assets::clip::ArchivedClip;
use sapphire_assets::graph::Fit;
use sapphire_assets::rig::{ArchivedCharacterRig, HumanBone};
use sapphire_assets::skeleton::ArchivedSkeleton;
use sapphire_math::{Affine3A, Vec2, Vec3, det};

use super::GraphBindError;
use crate::character::CharacterPose;
use crate::ik::{TwoBone, TwoBoneGoal, two_bone};
use crate::pose_math::PoseMath;

/// Ticks of the owner's clock the fit takes to come in or go out.
pub(super) const FADE_TICKS: f32 = 8.0;

/// Ticks of the owner's clock the fit's stride and turn take to ease most of the way to what a frame asks:
/// each tick closes this much of the gap, so neither jumps where the feet or the controller cross [`STILL`]
/// or the heading swings at a strafe's start.
pub(super) const EASE_TICKS: f32 = 4.0;

/// From this ground speed of the smoothed velocity's on, metres a second, the blend's unsynced samples (the idle)
/// give their whole share of its pose to its gaits; from standing to here, part of it.
pub(super) const IDLE_SPEED: f32 = 0.5;

/// Under this ground speed, metres a second, of the feet or the controller, there's no stride to fit.
const STILL: f32 = 0.05;

/// A graph's fit, resolved for one character's rig.
#[derive(Clone, Debug)]
pub(super) struct BoundFit {
    hips: usize,
    /// The spine, turned back as the hips turn: `None` for a rig without one, whose chest turns with them.
    spine: Option<usize>,
    /// Each leg, left then right: its thigh, shin and foot.
    legs: [TwoBone; 2],
    stride: [f32; 2],
    /// Radians.
    orient: f32,
    /// How far each of the binding's clips carries the body a cycle on its planted feet, metres across the
    /// ground in the model's space (+X its left, +Y ahead), measured from the clip as it binds
    /// ([`travel_of`]): `None` for a clip no velocity blend syncs, or one whose feet never plant.
    pub(super) travel: Vec<Option<Vec2>>,
}

/// What a frame's layers ask of the fit, or, as the player keeps it, what it fits by, eased toward that.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct FitFrame {
    /// How much of it shows, 0 to 1.
    pub(super) shown: f32,
    /// What the feet's travel along [`Self::along`] is scaled by.
    pub(super) ratio: f32,
    /// How far the hips turn toward the motion, radians about +Y.
    pub(super) turn: f32,
    /// The direction the feet travel once turned, in the model's space across the ground (+X its left,
    /// +Y ahead), unit length.
    pub(super) along: Vec2,
}

impl Default for FitFrame {
    /// Nothing shown, and nothing to fit by.
    fn default() -> Self {
        Self { shown: 0.0, ratio: 1.0, turn: 0.0, along: Vec2::Y }
    }
}

impl FitFrame {
    /// `self` eased `step` of the way (0 to 1) toward `target`'s stride and turn, showing `shown`; `target`
    /// `None` asks for no fit, and the stride's direction stays where it was.
    pub(super) fn ease(self, target: Option<Self>, step: f32, shown: f32) -> Self {
        let target = target.unwrap_or(Self { along: self.along, ..Self::default() });
        let toward = |from: f32, to: f32| from + (to - from) * step;
        Self {
            shown,
            ratio: toward(self.ratio, target.ratio),
            turn: toward(self.turn, target.turn),
            along: target.along,
        }
    }
}

pub(super) fn bind_fit(
    fit: &Fit,
    skeleton_len: usize,
    rig: Option<&ArchivedCharacterRig>,
) -> Result<BoundFit, GraphBindError> {
    let find = |bone: HumanBone| {
        rig.and_then(|rig| rig.humanoid.iter().find(|entry| entry.bone == bone))
            .map(|entry| usize::from(entry.joint.to_native()))
            .filter(|&joint| joint < skeleton_len)
    };
    let need = |bone: HumanBone| find(bone).ok_or(GraphBindError::NoFitBone(bone));
    let leg = |upper, lower, foot| -> Result<TwoBone, GraphBindError> {
        Ok(TwoBone { root: need(upper)?, mid: need(lower)?, end: need(foot)? })
    };
    Ok(BoundFit {
        hips: need(HumanBone::Hips)?,
        spine: find(HumanBone::Spine),
        legs: [
            leg(HumanBone::LeftUpperLeg, HumanBone::LeftLowerLeg, HumanBone::LeftFoot)?,
            leg(HumanBone::RightUpperLeg, HumanBone::RightLowerLeg, HumanBone::RightFoot)?,
        ],
        stride: fit.stride,
        orient: fit.orient.to_radians(),
        travel: Vec::new(),
    })
}

/// How far `clip` carries the body a cycle on its planted feet, metres across the ground in the model's space
/// (+X its left, +Y ahead): the mean step a tick of whichever ankle is lower while it's planted (within
/// [`PLANTED`] of the lowest it gets, at both ends of the step), scaled to the cycle, the other way. What a
/// blend's feet travel, rather than what its sample's place says they do. `None` for a clip of fewer than two
/// ticks, or one whose feet never plant. Allocates, at bind only.
pub(super) fn travel_of(clip: &ArchivedClip, skeleton: &ArchivedSkeleton, feet: [usize; 2]) -> Option<Vec2> {
    let ticks = clip.ticks.to_native();
    if ticks < 2 || feet.iter().any(|&foot| foot >= skeleton.len()) {
        return None;
    }
    let rest = crate::sample::rest_pose(skeleton);
    let (mut locals, mut model) = (rest.clone(), vec![Affine3A::IDENTITY; rest.len()]);
    let ankles: Vec<[Vec3; 2]> = (0..=ticks)
        .map(|tick| {
            crate::sample::sample(clip, f32::from(tick), &rest, &mut locals);
            crate::model::local_to_model(skeleton, &locals, &mut model);
            feet.map(|foot| Vec3::from(model[foot].translation))
        })
        .collect();
    let lowest = [0, 1].map(|foot| ankles.iter().map(|pair| pair[foot].y).fold(f32::INFINITY, f32::min));
    let (mut stepped, mut steps) = (Vec2::ZERO, 0_u32);
    for pair in ankles.windows(2) {
        let foot = usize::from(pair[0][1].y < pair[0][0].y);
        if pair.iter().all(|ankles| ankles[foot].y <= lowest[foot] + PLANTED) {
            let (then, now) = (pair[0][foot], pair[1][foot]);
            stepped += Vec2::new(now.x - then.x, now.z - then.z);
            steps += 1;
        }
    }
    (steps > 0).then(|| -stepped * (f32::from(ticks) / steps as f32))
}

/// How far above the lowest it gets an ankle still counts as planted, metres.
const PLANTED: f32 = 0.01;

/// Gives `share` (0 to 1) of the unsynced samples' weight in `weights` to the synced ones, each in
/// proportion to its own, keeping the sum; nothing where no synced sample has any.
pub(super) fn take_the_idles_share(samples: &[super::Sample], weights: &mut [f32], share: f32) {
    let weights = &mut weights[..samples.len()];
    let (mut synced, mut unsynced) = (0.0, 0.0);
    for (sample, &weight) in samples.iter().zip(weights.iter()) {
        if sample.sync { synced += weight } else { unsynced += weight }
    }
    if share <= 0.0 || synced <= 0.0 || unsynced <= 0.0 {
        return;
    }
    let given = unsynced * share.min(1.0);
    for (sample, weight) in samples.iter().zip(weights.iter_mut()) {
        *weight =
            if sample.sync { *weight * (1.0 + given / synced) } else { *weight * (1.0 - share.min(1.0)) };
    }
}

impl BoundFit {
    /// Each clip's [`travel_of`], for the clips `synced` names, in the binding's clip order of `clips`.
    pub(super) fn measure<'a>(
        &mut self,
        clips: usize,
        synced: impl Iterator<Item = (u16, &'a ArchivedClip)>,
        skeleton: &ArchivedSkeleton,
    ) {
        self.travel = vec![None; clips];
        let feet = self.legs.map(|leg| leg.end);
        for (index, clip) in synced {
            if let Some(slot) = self.travel.get_mut(usize::from(index)).filter(|slot| slot.is_none()) {
                *slot = travel_of(clip, skeleton, feet);
            }
        }
    }

    /// The fit for feet travelling at `feet` while the controller moves at `moving`, both in metres a second
    /// across the ground in the character's own space (+X its left, +Y ahead): `None` where either is still,
    /// with no stride to fit.
    pub(super) fn frame(&self, feet: Vec2, moving: Vec2) -> Option<FitFrame> {
        let (pace, speed) = (feet.length(), moving.length());
        if pace < STILL || speed < STILL {
            return None;
        }
        // The turn from the feet's heading to the motion's, the short way round, as far as it may.
        let heading = |v: Vec2| det::atan2(v.x, v.y);
        let mut turn = heading(moving) - heading(feet);
        if turn > std::f32::consts::PI {
            turn -= std::f32::consts::TAU;
        } else if turn < -std::f32::consts::PI {
            turn += std::f32::consts::TAU;
        }
        let turn = turn.clamp(-self.orient, self.orient);
        let (sin, cos) = det::sin_cos(turn);
        let along = feet / pace;
        let along = Vec2::new(along.x * cos + along.y * sin, along.y * cos - along.x * sin);
        let [least, most] = self.stride;
        let ratio = (moving.dot(along) / pace).clamp(least, most);
        // From still to the idle's speed the fit comes in by the slower of the two, so the stride and the
        // turn grow from none as she starts and shrink to none as she stops, rather than jumping at still.
        let near = ((pace.min(speed) - STILL) / (IDLE_SPEED - STILL)).clamp(0.0, 1.0);
        Some(FitFrame { shown: 1.0, ratio: 1.0 + (ratio - 1.0) * near, turn: turn * near, along })
    }

    /// Fits `pose`'s legs by `frame`, over whatever the layers left. Whether it moved anything.
    pub(super) fn apply(&self, frame: FitFrame, pose: &mut CharacterPose, math: PoseMath) -> bool {
        let turn = frame.turn * frame.shown;
        let ratio = 1.0 + (frame.ratio - 1.0) * frame.shown;
        if turn == 0.0 && ratio == 1.0 {
            return false;
        }
        let mut solving = pose.solving();
        for leg in &self.legs {
            solving.refresh_chain(leg.end);
        }
        if turn != 0.0 {
            let toward = det::quat_from_rotation_y(turn);
            solving.turn(self.hips, toward);
            if let Some(spine) = self.spine {
                solving.refresh_chain(spine);
                solving.turn(spine, math.normalize(toward.inverse()));
            }
            for leg in &self.legs {
                solving.refresh_chain(leg.end);
            }
        }
        if ratio != 1.0 {
            let hips = solving.position(self.hips);
            let along = Vec3::new(frame.along.x, 0.0, frame.along.y);
            for &leg in &self.legs {
                let ankle = solving.position(leg.end);
                let reach = (ankle - hips).dot(along);
                let foot = solving.rotation(leg.end);
                let goal = TwoBoneGoal {
                    target: ankle + along * (reach * (ratio - 1.0)),
                    pole: None,
                    hint: Vec3::Z,
                    soften: 1.0,
                    weight: 1.0,
                };
                two_bone(&mut solving, leg, &goal);
                solving.set_rotation(leg.end, foot);
            }
        }
        true
    }
}
