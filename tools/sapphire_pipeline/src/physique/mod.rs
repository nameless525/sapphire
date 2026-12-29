//! Body profiles at cook (M7 I2): what each humanoid mesh's body is made of, for poses that touch.
//!
//! - [`rig`]: its 19 segments, from its skeleton and that skeleton's ragdoll.
//! - [`skin`]: what of its mesh is its body, as the skeleton rests.
//! - [`fit`]: the 18 capsules in that skin.
//! - [`anchors`]: the 67 places on it that a contact can name.
//!
//! All of it is scalar `f64` arithmetic in a fixed order, so every system cooks the same bytes.

pub mod anchors;
#[cfg(test)]
mod figure;
pub mod fit;
pub mod rig;
pub mod skin;
