//! The test humanoid, and IK for the tests that time and count it.

use sapphire_anim::{CharacterIk, CharacterPose, FootSettings, IkRig, LookSettings};
use sapphire_assets::rig::HumanBone;
use sapphire_math::Vec3;

#[path = "../../../sapphire_pose_formats/tests/humanoid/mod.rs"]
mod bones;
pub use bones::humanoid;

/// IK for `pose`, a pose of [`humanoid`]'s skeleton.
pub fn ik(pose: &CharacterPose, bones: &[(HumanBone, usize)]) -> CharacterIk {
    let rig = IkRig::new(pose, bones, Vec3::new(0.0, 0.06, 0.06), None, 0.0);
    CharacterIk::new(rig, FootSettings::default(), LookSettings::default())
}
