//! The ragdoll's maths, in scalars: a rigid frame, and the quaternion steps glam would take on NEON or
//! SSE2 (`sapphire_math::det`'s docs), so a drop's bytes are the same on every architecture.

use sapphire_math::det::{quat_conjugate, quat_mul, quat_normalize, quat_rotate, sin_cos};
use sapphire_math::{Quat, Transform, Vec3};

/// A place, a turn and a uniform scale: a joint's or a body's frame. Composed in scalars.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Frame {
    pub(crate) position: Vec3,
    pub(crate) rotation: Quat,
    pub(crate) scale: f32,
}

impl Frame {
    pub(crate) const IDENTITY: Self = Self { position: Vec3::ZERO, rotation: Quat::IDENTITY, scale: 1.0 };

    /// A frame with no scale.
    pub(crate) fn rigid(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation, scale: 1.0 }
    }

    /// `local` in this frame: a child's frame when this is its parent's. A local's scale is read as
    /// uniform, from its X.
    pub(crate) fn then(&self, local: &Transform) -> Self {
        Self {
            position: self.position + quat_rotate(self.rotation, local.translation * self.scale),
            rotation: quat_normalize(quat_mul(self.rotation, local.rotation)),
            scale: self.scale * local.scale.x,
        }
    }

    /// `other` in this frame, as [`Self::then`] does for a joint's local.
    pub(crate) fn compose(&self, other: &Self) -> Self {
        Self {
            position: self.position + quat_rotate(self.rotation, other.position * self.scale),
            rotation: quat_normalize(quat_mul(self.rotation, other.rotation)),
            scale: self.scale * other.scale,
        }
    }

    /// The frame that undoes this one.
    pub(crate) fn inverse(&self) -> Self {
        let rotation = quat_conjugate(self.rotation);
        let scale = 1.0 / self.scale;
        Self { position: quat_rotate(rotation, -self.position) * scale, rotation, scale }
    }

    /// `point`, in this frame's space, in its parent's.
    pub(crate) fn point(&self, point: Vec3) -> Vec3 {
        self.position + quat_rotate(self.rotation, point * self.scale)
    }
}

/// `v` at unit length, or `None` for one too short to have a direction.
pub(crate) fn unit(v: Vec3) -> Option<Vec3> {
    let length = v.length();
    (length > 1e-9).then(|| v / length)
}

/// `q` turned by the small rotation `turn` (a rotation vector, radians about its axis): the first order
/// step XPBD takes, `q + ½ [turn, 0] q`, renormalized.
pub(crate) fn turned(q: Quat, turn: Vec3) -> Quat {
    let [x, y, z, w] = quat_mul(Quat::from_xyzw(turn.x, turn.y, turn.z, 0.0), q).to_array();
    let [qx, qy, qz, qw] = q.to_array();
    quat_normalize(Quat::from_xyzw(qx + 0.5 * x, qy + 0.5 * y, qz + 0.5 * z, qw + 0.5 * w))
}

/// The angular velocity that turns `from` into `to` over `seconds`, the short way round.
#[must_use]
pub fn spin(from: Quat, to: Quat, seconds: f32) -> Vec3 {
    let [x, y, z, w] = quat_mul(to, quat_conjugate(from)).to_array();
    let rate = 2.0 / seconds;
    let sign = if w < 0.0 { -rate } else { rate };
    Vec3::new(x * sign, y * sign, z * sign)
}

/// `v`, no longer than `most`, and nothing if it isn't finite.
#[must_use]
pub fn held(v: Vec3, most: f32) -> Vec3 {
    if !v.is_finite() {
        return Vec3::ZERO;
    }
    let square = v.length_squared();
    if square > most * most { v * (most / square.sqrt()) } else { v }
}

/// `v` turned `angle` radians about the unit `axis` (Rodrigues).
pub(crate) fn rotate_about(v: Vec3, axis: Vec3, angle: f32) -> Vec3 {
    let (sin, cos) = sin_cos(angle);
    v * cos + axis.cross(v) * sin + axis * (axis.dot(v) * (1.0 - cos))
}

/// The angle from `a` to `b` about the unit `axis`, both at right angles to it: −π to π.
pub(crate) fn angle_about(a: Vec3, b: Vec3, axis: Vec3) -> f32 {
    sapphire_math::det::atan2(a.cross(b).dot(axis), a.dot(b))
}

/// The angle between two unit vectors, 0 to π.
pub(crate) fn angle_between(a: Vec3, b: Vec3) -> f32 {
    sapphire_math::det::atan2(a.cross(b).length(), a.dot(b))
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

    #[test]
    fn a_spin_over_a_step_turns_as_far_as_the_turn() {
        let from = sapphire_math::det::quat_from_axis_angle(Vec3::Y, 0.3);
        let to = quat_mul(sapphire_math::det::quat_from_axis_angle(Vec3::X, 0.01), from);
        let spin = spin(from, to, 0.5);
        assert!((spin - Vec3::X * 0.02).length() < 1e-4, "{spin}");
        let again = turned(from, spin * 0.5).to_array();
        assert!(again.iter().zip(to.to_array()).all(|(a, b)| (a - b).abs() < 1e-5), "{again:?} {to}");
    }

    #[test]
    fn angles_about_an_axis_have_a_sign() {
        assert!((angle_about(Vec3::X, Vec3::Z, Vec3::NEG_Y) - std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        assert!((angle_about(Vec3::X, Vec3::Z, Vec3::Y) + std::f32::consts::FRAC_PI_2).abs() < 1e-6);
        let turned = rotate_about(Vec3::X, Vec3::Y, 0.4);
        assert!((angle_about(Vec3::X, turned, Vec3::Y) - 0.4).abs() < 1e-6);
    }
}
