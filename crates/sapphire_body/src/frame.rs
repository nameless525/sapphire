//! A rigid place, in scalars, so that a pose's bits are the same on every architecture.

use sapphire_math::det::{quat_conjugate, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Quat, Transform, Vec3};

/// A place and a turn, with no scale: metres and a unit quaternion.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub translation: Vec3,
    pub rotation: Quat,
}

impl Frame {
    pub const IDENTITY: Self = Self { translation: Vec3::ZERO, rotation: Quat::IDENTITY };

    /// A joint's, without its scale.
    #[must_use]
    pub fn of(joint: &Transform) -> Self {
        Self { translation: joint.translation, rotation: joint.rotation }
    }

    /// `local`, given in this frame, in the one this frame is given in.
    #[must_use]
    pub fn then(self, local: Self) -> Self {
        Self {
            translation: self.point(local.translation),
            rotation: quat_normalize(quat_mul(self.rotation, local.rotation)),
        }
    }

    /// The frame that undoes this one.
    #[must_use]
    pub fn inverse(self) -> Self {
        let rotation = quat_conjugate(self.rotation);
        Self { translation: quat_rotate(rotation, -self.translation), rotation }
    }

    /// `point`, given in this frame, in the one this frame is given in.
    #[must_use]
    pub fn point(self, point: Vec3) -> Vec3 {
        self.translation + quat_rotate(self.rotation, point)
    }
}
