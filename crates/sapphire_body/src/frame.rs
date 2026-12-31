//! A rigid place, in scalars, so that a pose's bits are the same on every architecture.

use sapphire_math::det::{quat_conjugate, quat_from_mat3, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Mat3, Mat4, Quat, Transform, Vec3};

/// How far apart two sizes may be, as a share of them, and still be one: some rounding, and 0.2 mm on a grown body.
const SAME_SIZE: f32 = 1e-4;

/// Whether two sizes are one, but for rounding. Nothing is the size of what isn't a number.
pub(crate) fn is_same_size(a: f32, b: f32) -> bool {
    (a - b).abs() <= SAME_SIZE * b
}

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

    /// Where a character's `root` puts it, and how many times as large as it was made. None if that isn't one size: the
    /// root stretches it, shears it, turns it inside out or makes nothing of it.
    #[must_use]
    pub fn and_size(root: &Mat4) -> Option<(Self, f32)> {
        let axes = Mat3::from_mat4(*root);
        let size = axes.x_axis.length();
        let is_even = [axes.y_axis, axes.z_axis].into_iter().all(|axis| is_same_size(axis.length(), size));
        // What a matrix has as its rotation isn't one until the size is out of it.
        let axes = Mat3::from_cols(axes.x_axis / size, axes.y_axis / size, axes.z_axis / size);
        // Three unit axes at right angles span a volume of 1, and less at any other. It's -1 inside out.
        let is_turned = is_same_size(axes.x_axis.cross(axes.y_axis).dot(axes.z_axis), 1.0);
        let at = Self { translation: root.w_axis.truncate(), rotation: quat_from_mat3(&axes) };
        (is_even && is_turned && at.translation.is_finite()).then_some((at, size))
    }

    /// The same place `size` times as far away.
    #[must_use]
    pub(crate) fn at_size(self, size: f32) -> Self {
        Self { translation: self.translation * size, ..self }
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
