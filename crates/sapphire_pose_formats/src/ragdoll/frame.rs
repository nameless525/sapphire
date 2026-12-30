//! A rigid frame in scalars: the quaternion steps glam would take on NEON or SSE2 (`sapphire_math::det`'s docs), so that
//! what is placed by it has the same bytes on every architecture.

use sapphire_math::det::{quat_conjugate, quat_mul, quat_normalize, quat_rotate};
use sapphire_math::{Quat, Transform, Vec3};

/// A place, a turn and a uniform scale: a joint's or a body's frame. Composed in scalars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Frame {
    pub position: Vec3,
    pub rotation: Quat,
    pub scale: f32,
}

impl Frame {
    /// Nothing moved, turned or scaled.
    pub const IDENTITY: Self = Self { position: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 };

    /// A frame with no scale.
    #[must_use]
    pub fn rigid(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation, scale: 1.0 }
    }

    /// `local` in this frame: a child's frame when this is its parent's. A local's scale is read as
    /// uniform, from its X.
    #[must_use]
    pub fn then(&self, local: &Transform) -> Self {
        Self {
            position: self.position + quat_rotate(self.rotation, local.translation * self.scale),
            rotation: quat_normalize(quat_mul(self.rotation, local.rotation)),
            scale: self.scale * local.scale.x,
        }
    }

    /// `other` in this frame, as [`Self::then`] does for a joint's local.
    #[must_use]
    pub fn compose(&self, other: &Self) -> Self {
        Self {
            position: self.position + quat_rotate(self.rotation, other.position * self.scale),
            rotation: quat_normalize(quat_mul(self.rotation, other.rotation)),
            scale: self.scale * other.scale,
        }
    }

    /// The frame that undoes this one.
    #[must_use]
    pub fn inverse(&self) -> Self {
        let rotation = quat_conjugate(self.rotation);
        let scale = 1.0 / self.scale;
        Self { position: quat_rotate(rotation, -self.position) * scale, rotation, scale }
    }

    /// `point`, in this frame's space, in its parent's.
    #[must_use]
    pub fn point(&self, point: Vec3) -> Vec3 {
        self.position + quat_rotate(self.rotation, point * self.scale)
    }
}

/// Whether the square of `turn`'s length is less than `within` from 1: whether it's a turn at all. Summed in one order on
/// every architecture.
#[must_use]
pub fn is_unit(turn: Quat, within: f32) -> bool {
    let [x, y, z, w] = turn.to_array();
    (x * x + y * y + z * z + w * w - 1.0).abs() < within
}

/// `v` at unit length, or `None` for one too short to have a direction.
#[must_use]
pub fn unit(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length > 1e-9).then(|| v / length)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_frame_and_its_inverse_compose_to_nothing() {
        let frame = Frame {
            position: Vec3::new(1.0, 2.0, -0.5),
            rotation: sapphire_math::det::quat_from_axis_angle(Vec3::new(0.6, 0.0, 0.8), 0.7),
            scale: 2.0,
        };
        let none = frame.compose(&frame.inverse());
        assert!(none.position.length() < 1e-5, "{none:?}");
        assert!((none.scale - 1.0).abs() < 1e-6);
        assert!(sapphire_math::det::quat_angle_between(none.rotation, Quat::IDENTITY) < 1e-3);
        let point = Vec3::new(0.3, -0.2, 0.1);
        assert!((frame.inverse().point(frame.point(point)) - point).length() < 1e-5);
    }
}
