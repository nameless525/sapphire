//! How the body takes a blow (M6 A8): a graph's [`Impact`] bound to a character's rig, and the hits
//! presentation hands a player ([`HitTaken`]).
//!
//! **A pure function of the clock and the hits.** Each hit swings the impact's joints about the horizontal
//! axis across its blow, `A e^(−ζωt) cos(ω_d t)` from its instant, `t` ticks on the owner's clock: at its
//! widest at the hit's instant, ringing back through rest and dying away, and ending exactly at rest on the
//! first zero of the swing after its envelope has fallen under a hundredth. Nothing carries from frame to
//! frame, so a held clock holds it (hitstop holds the body bent by the blow), the same tick shows the same
//! bits however the frames fell, and a jump lands where it should. The latest [`MAX_HITS`] hits add, each
//! about its own axis, so a flurry stacks and the oldest drops out.
//!
//! **Presentation only.** The fixed step never swings it: a fixed body binds no impact
//! (`GraphProgram::for_fixed_step`), its player is pinned, and the hits come only through
//! [`GraphPlayer::set_hits`](super::GraphPlayer::set_hits), never a [`GraphInput`](super::GraphInput).

use sapphire_math::{Vec2, Vec3, det};
use sapphire_pose_formats::graph::Impact;
use sapphire_pose_formats::graph::v2::Side;
use sapphire_pose_formats::rig::ArchivedCharacterRig;

use super::GraphBindError;
use crate::character::CharacterPose;
use crate::pose_math::PoseMath;

/// The most hits a player holds, latest first: the ones whose swings add.
pub const MAX_HITS: usize = 3;

/// Where a swing's envelope has fallen far enough to end: a hundredth of its start.
const ENDS_BELOW: f32 = 0.01;

/// A hit a character took, as presentation reads it from the hit's cue (M6 A8): what side it came from,
/// for the move it started, and which way and how hard it pushed, for the impact. Never part of a
/// [`GraphInput`](super::GraphInput), whose bytes the fixed step hashes.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct HitTaken {
    /// Where the blow came from, relative to the character's facing.
    pub side: Side,
    /// The playing of the move the hit started ([`CombatInput::serial`](super::CombatInput::serial)),
    /// which plays its row's clip from [`Self::side`] if the row has one: `None` for a hit that started
    /// none, armour's.
    pub serial: Option<u32>,
    /// Which way the blow pushes, across the ground in the character's own space (+X its left, +Y ahead),
    /// unit length.
    pub push: Vec2,
    /// How hard, as [`Impact::degrees`] orders them: 0 light, 1 medium, 2 heavy.
    pub weight: u8,
    /// When it landed, in ticks on the clock the player evaluates by ([`GraphInput::ticks`](super::GraphInput)):
    /// the owner's, plus whatever a timeline's hold had put on it when the hit was heard, so a swing rings on
    /// through a hold.
    pub tick: f64,
}

impl HitTaken {
    /// A hit whose blow came from `from`, across the ground in the character's own space (+X its left, +Y
    /// ahead, any length). The side is by quarters: in front within 45° of the facing either way, behind
    /// within 45° of the back, and left or right between. `None` for no direction at all, or a tick that
    /// isn't a number.
    #[must_use]
    pub fn new(from: Vec2, serial: Option<u32>, weight: u8, tick: f64) -> Option<Self> {
        let length = from.length();
        if !(length > 0.0 && length.is_finite() && tick.is_finite()) {
            return None;
        }
        let side = if from.y >= from.x.abs() {
            Side::Front
        } else if -from.y >= from.x.abs() {
            Side::Behind
        } else if from.x > 0.0 {
            Side::Left
        } else {
            Side::Right
        };
        Some(Self { side, serial, push: -from / length, weight: weight.min(2), tick })
    }
}

/// A graph's impact, resolved for one character's rig.
#[derive(Clone, Debug)]
pub(super) struct BoundImpact {
    /// Each joint, by index, and its share.
    joints: Vec<(u16, f32)>,
    /// Radians at the hit's instant, by weight.
    radians: [f32; 3],
    /// How fast the envelope dies, per tick: ζω.
    decay: f32,
    /// The swing's own rate, radians a tick: ω√(1 − ζ²).
    rate: f32,
    /// Ticks from a hit to its swing's end.
    pub(super) lasts: f32,
}

pub(super) fn bind_impact(
    impact: &Impact,
    skeleton_len: usize,
    rig: Option<&ArchivedCharacterRig>,
) -> Result<BoundImpact, GraphBindError> {
    let joints = impact
        .joints
        .iter()
        .map(|joint| {
            rig.and_then(|rig| rig.humanoid.iter().find(|entry| entry.bone == joint.bone))
                .map(|entry| usize::from(entry.joint.to_native()))
                .filter(|&index| index < skeleton_len)
                .map(|index| (index as u16, joint.share))
                .ok_or(GraphBindError::NoImpactBone(joint.bone))
        })
        .collect::<Result<_, _>>()?;
    let omega = std::f32::consts::TAU * impact.frequency / super::CLOCK_RATE as f32;
    let decay = impact.damping * omega;
    let rate = omega * (1.0 - impact.damping * impact.damping).sqrt();
    // The first zero of the swing, a quarter turn of it on from each half, once the envelope is under its
    // floor: e^(−decay·t) < ENDS_BELOW past −ln(ENDS_BELOW) / decay.
    let faded = -det::ln(ENDS_BELOW) / decay;
    let half_turns = (faded * rate / std::f32::consts::PI - 0.5).ceil().max(0.0);
    let lasts = (half_turns + 0.5) * std::f32::consts::PI / rate;
    Ok(BoundImpact { joints, radians: impact.degrees.map(f32::to_radians), decay, rate, lasts })
}

impl BoundImpact {
    /// The swing `t` ticks after a hit of `weight`, in radians: 0 before it and from its end on.
    pub(super) fn swing(&self, weight: u8, t: f32) -> f32 {
        if !(0.0..self.lasts).contains(&t) {
            return 0.0;
        }
        let (_, cos) = det::sin_cos(self.rate * t);
        self.radians[usize::from(weight.min(2))] * det::exp(-self.decay * t) * cos
    }

    /// Whether any of `hits` is still swinging at `ticks`.
    pub(super) fn swinging(&self, hits: &[Option<HitTaken>; MAX_HITS], ticks: f64) -> bool {
        hits.iter().flatten().any(|hit| (0.0..f64::from(self.lasts)).contains(&(ticks - hit.tick)))
    }

    /// Swings the joints in `pose` by `hits` at `ticks`, on whatever the layers left: about the horizontal
    /// axis across each blow, in rest model space, each joint by its share. Whether it moved anything.
    pub(super) fn apply(
        &self,
        hits: &[Option<HitTaken>; MAX_HITS],
        ticks: f64,
        pose: &mut CharacterPose,
        math: PoseMath,
    ) -> bool {
        // A rotation vector in the model's space: each blow tips the body's top along its push, about
        // up × push, and the blows add.
        let mut turn = Vec3::ZERO;
        for hit in hits.iter().flatten() {
            let swing = self.swing(hit.weight, (ticks - hit.tick) as f32);
            turn += Vec3::new(hit.push.y, 0.0, -hit.push.x) * swing;
        }
        let angle = turn.length();
        if angle == 0.0 {
            return false;
        }
        let axis = turn / angle;
        for &(joint, share) in &self.joints {
            let joint = usize::from(joint);
            let parent =
                pose.parent(joint).map_or(sapphire_math::Quat::IDENTITY, |parent| pose.rest_rotation(parent));
            // By the deterministic trigonometry, so a swing poses alike on every platform's goldens.
            let turn = math.multiply(
                math.multiply(parent.inverse(), det::quat_from_axis_angle(axis, angle * share)),
                parent,
            );
            let local = &mut pose.locals_mut()[joint];
            local.rotation = math.normalize(math.multiply(turn, local.rotation));
        }
        true
    }
}
