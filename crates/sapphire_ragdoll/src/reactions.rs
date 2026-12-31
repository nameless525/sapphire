//! How a powered heavy-hit reaction holds a struck body (M6 A12): a `RagdollReactions` document, the drives
//! that pull a ragdoll back to its graph's pose, the blow that strikes it, how soon it must be back and how it
//! hands the pose back. Presentation's only, so no replay takes them.

use std::sync::OnceLock;

use bevy_reflect::TypePath;
use sapphire_body_pose::HitTaken;
use sapphire_math::det::exp;
use sapphire_math::{Mat4, Vec3};
use sapphire_reflect::Versioned;
use sapphire_serialize::DocumentError;
use serde::{Deserialize, Serialize};

use crate::fall::{RagdollThrow, blow_in_world};
use crate::rig::BodyGroup;

/// The shipped numbers (see [`RagdollReactions::shipped`]).
const SHIPPED: &str = include_str!("../default_ragdoll_reactions.ron");

/// How hard a powered ragdoll's joints pull a body group toward its target (M6 A12).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct RagdollDrive {
    /// How fast each joint turns its child back, in hertz: the drive's angular frequency over 2π, whatever
    /// the body's mass. 0.5 to 30.
    pub frequency: f32,
    /// Its damping ratio: 1 comes back with no overshoot, less swings past. 0 to 4.
    pub damping: f32,
}

impl RagdollDrive {
    /// The share of a driven body's speed and spin, less its target's, that the damping takes away over a
    /// sub-step of `step` seconds: the exact decay of 2ζω, so the speed a second keeps is e^(−2ζω) however many
    /// sub-steps cut it.
    #[must_use]
    pub fn damping_share(self, step: f32) -> f32 {
        1.0 - exp(-2.0 * self.damping * std::f32::consts::TAU * self.frequency * step)
    }
}

/// When a powered reaction must be back on its pose, in ticks of the move it plays (60 a second).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ReactionTiming {
    /// The least the drives hold it after the reaction's anchor (the blow, or the landing), even back on its
    /// pose: a reel shown, not cut short. Up to `count`.
    pub least: u32,
    /// The most after the anchor: back on its pose by then, or handed back late, counted. 1 to 120.
    pub count: u32,
}

/// The drives, the blow, the counts and the hand-back of a powered heavy-hit reaction: a `RagdollReactions`
/// document, version 1 (M6 A12). An enemy kind's `heavy` and `poise_break` reactions (by the names its move
/// set gives) are powered; a reaction's move with a `body_land` cue (a knockdown) is anchored at that landing,
/// any other at the blow.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::anim"]
#[serde(deny_unknown_fields)]
pub struct RagdollReactions {
    /// The drives by group: the torso (the hips, the spine, the chest and the head), the arms and the legs.
    pub torso: RagdollDrive,
    pub arms: RagdollDrive,
    pub legs: RagdollDrive,
    /// The blow's speed along its push across the ground, given the spine, the chest and the head, in metres
    /// a second, by its weight (light, medium, heavy). 0 to 12.
    pub strike: [f32; 3],
    /// Spin about up for a blow from the left or the right, turning the upper body away from it, in radians
    /// a second. 0 to 12.
    pub twist: f32,
    /// A reaction anchored at the blow (a stagger, a poise break) and at its move's landing (a knockdown).
    pub from_blow: ReactionTiming,
    pub from_landing: ReactionTiming,
    /// Over how many ticks the pose is handed back to the graph once back on it. 1 to 30.
    pub hand_back: u32,
    /// Near its pose: every body's middle within `near` metres of its target's (0.001 to 0.5) and turned
    /// within `near_degrees` of it (0.1 to 90). It's back once it is near and will still be ([`crate::Ragdoll::is_back`]).
    pub near: f32,
    pub near_degrees: f32,
}

impl Versioned for RagdollReactions {
    /// 1: M6 A12.
    const VERSION: u32 = 1;
}

/// A ragdoll reactions document that can't be used.
#[derive(Debug, thiserror::Error)]
#[non_exhaustive]
pub enum RagdollReactionsError {
    #[error(transparent)]
    Document(#[from] DocumentError),
    #[error("{field}: {value} is outside {least} to {most}")]
    OutOfRange { field: &'static str, value: f32, least: f32, most: f32 },
}

impl RagdollReactions {
    /// Sapphire's numbers (`default_ragdoll_reactions.ron` beside this crate's manifest), compiled in.
    #[must_use]
    pub fn shipped() -> &'static Self {
        static PARSED: OnceLock<RagdollReactions> = OnceLock::new();
        PARSED.get_or_init(|| Self::from_ron(SHIPPED).expect("this module's tests read the shipped numbers"))
    }

    /// Reads a ragdoll reactions document and checks it.
    pub fn from_ron(text: &str) -> Result<Self, RagdollReactionsError> {
        let reactions: Self = sapphire_serialize::from_ron(text)?;
        reactions.check()?;
        Ok(reactions)
    }

    /// Every number finite and in its range (the fields' docs).
    pub fn check(&self) -> Result<(), RagdollReactionsError> {
        let ranged = |field: &'static str, value: f32, least: f32, most: f32| {
            if (least..=most).contains(&value) {
                Ok(())
            } else {
                Err(RagdollReactionsError::OutOfRange { field, value, least, most })
            }
        };
        for (field, drive) in [("torso", self.torso), ("arms", self.arms), ("legs", self.legs)] {
            ranged(field, drive.frequency, 0.5, 30.0)?;
            ranged(field, drive.damping, 0.0, 4.0)?;
        }
        for value in self.strike {
            ranged("strike", value, 0.0, 12.0)?;
        }
        ranged("twist", self.twist, 0.0, 12.0)?;
        for (field, timing) in [("from_blow", self.from_blow), ("from_landing", self.from_landing)] {
            ranged(field, timing.count as f32, 1.0, 120.0)?;
            ranged(field, timing.least as f32, 0.0, timing.count as f32)?;
        }
        ranged("hand_back", self.hand_back as f32, 1.0, 30.0)?;
        ranged("near", self.near, 0.001, 0.5)?;
        ranged("near_degrees", self.near_degrees, 0.1, 90.0)?;
        Ok(())
    }

    /// The drives by [`BodyGroup`], as [`crate::Ragdoll::start_powered`] takes them.
    #[must_use]
    pub fn drives(&self) -> [RagdollDrive; 3] {
        let mut drives = [self.torso; 3];
        drives[BodyGroup::Arms.index()] = self.arms;
        drives[BodyGroup::Legs.index()] = self.legs;
        drives
    }

    /// When a reaction must be back on its pose: [`Self::from_landing`] for a move that lands, else
    /// [`Self::from_blow`].
    #[must_use]
    pub fn timing(&self, lands: bool) -> ReactionTiming {
        if lands { self.from_landing } else { self.from_blow }
    }

    /// The blow `hit` gives a body standing at `world_from_model` (facing its +Z, its left +X), as
    /// [`crate::Ragdoll::strike`] takes it: along the blow's push, turned into the world, by its weight, and
    /// turning away from a blow from either side. Allocates nothing.
    #[must_use]
    pub fn strike(&self, hit: &HitTaken, world_from_model: &Mat4) -> RagdollThrow {
        let push = Vec3::new(hit.push.x, 0.0, hit.push.y);
        let (along, twist) = blow_in_world(push, hit.side, world_from_model, self.twist);
        RagdollThrow { velocity: along * self.strike[usize::from(hit.weight.min(2))], spin: Vec3::Y * twist }
    }
}

#[cfg(test)]
mod tests {
    use sapphire_math::Vec2;
    use sapphire_math::det::quat_from_rotation_y;

    use super::*;

    #[test]
    fn the_shipped_numbers_read_and_check() {
        let reactions = RagdollReactions::shipped();
        assert!(reactions.check().is_ok());
        assert!(reactions.strike[0] < reactions.strike[1] && reactions.strike[1] < reactions.strike[2]);
        let fast = SHIPPED.replacen("hand_back: ", "hand_back: 9", 1);
        assert!(matches!(
            RagdollReactions::from_ron(&fast),
            Err(RagdollReactionsError::OutOfRange { field: "hand_back", .. })
        ));
        let unknown = SHIPPED.replacen("twist:", "spin: 1.0,\n        twist:", 1);
        assert!(RagdollReactions::from_ron(&unknown).is_err(), "an unknown field is refused");
        let late = SHIPPED.replacen("least: ", "least: 9", 1);
        assert!(RagdollReactions::from_ron(&late).is_err(), "the least past the count is refused");
    }

    /// A heavy blow from in front of a body turned a quarter about up strikes it back along its own −Z in the
    /// world; one from its left turns it away, to its right.
    #[test]
    fn a_strike_follows_the_blow_into_the_world() {
        let reactions = RagdollReactions::shipped();
        let facing_x =
            Mat4::from_rotation_translation(quat_from_rotation_y(std::f32::consts::FRAC_PI_2), Vec3::ONE);
        let front = HitTaken::new(Vec2::new(0.0, 1.0), None, 2, 0.0).expect("a hit");
        let strike = reactions.strike(&front, &facing_x);
        assert!((strike.velocity - Vec3::new(-reactions.strike[2], 0.0, 0.0)).length() < 1e-5, "{strike:?}");
        assert_eq!(strike.spin, Vec3::ZERO);
        let left = HitTaken::new(Vec2::new(1.0, 0.0), None, 0, 0.0).expect("a hit");
        assert_eq!(reactions.strike(&left, &Mat4::IDENTITY).spin.y, -reactions.twist);
        let drives = reactions.drives();
        assert_eq!(drives[BodyGroup::Legs.index()], reactions.legs);
        assert_eq!(reactions.timing(true), reactions.from_landing);
    }

    /// A driven body's speed and spin, less its target's, decay by e^(−2ζω) a second whatever the sub-steps cut
    /// it into (M6 A12): over a phone's 30 Hz frame and a desktop's 60 Hz one, in one sub-step or eight, each
    /// shipped drive keeps what the continuous decay keeps, within 1%.
    #[test]
    fn the_drives_damping_is_the_same_each_second_however_the_frame_is_cut() {
        let reactions = RagdollReactions::shipped();
        for (group, drive) in reactions.drives().into_iter().enumerate() {
            for frame in [1.0 / 30.0, 1.0 / 60.0_f32] {
                let continuous = exp(-2.0 * drive.damping * std::f32::consts::TAU * drive.frequency * frame);
                for substeps in [1_u8, 2, 4, 8] {
                    let step = frame / f32::from(substeps);
                    let kept =
                        (0..substeps).fold(1.0_f32, |kept, _| kept * (1.0 - drive.damping_share(step)));
                    assert!(
                        (kept - continuous).abs() <= 0.01 * continuous,
                        "group {group}, a {frame} s frame in {substeps}: kept {kept}, not {continuous}"
                    );
                }
            }
        }
    }
}
