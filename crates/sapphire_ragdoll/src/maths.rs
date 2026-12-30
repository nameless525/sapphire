//! Speeds and spins, and a matrix read as a frame, in scalars.

use sapphire_math::det::{quat_conjugate, quat_from_axis_angle, quat_from_mat3, quat_mul};
use sapphire_math::{Mat3, Mat4, Quat, Vec3};
use sapphire_pose_formats::ragdoll::Frame;

/// The angular velocity that turns `from` into `to` over `seconds`, the short way round.
pub(crate) fn spin(from: Quat, to: Quat, seconds: f32) -> Vec3 {
    let [x, y, z, w] = quat_mul(to, quat_conjugate(from)).to_array();
    let rate = 2.0 / seconds;
    let sign = if w < 0.0 { -rate } else { rate };
    Vec3::new(x * sign, y * sign, z * sign)
}

/// `rotation` turned by `by`, an axis as long as the angle in radians.
pub(crate) fn turned(rotation: Quat, by: Vec3) -> Quat {
    let angle = by.length();
    if angle > 1e-9 { quat_mul(quat_from_axis_angle(by / angle, angle), rotation) } else { rotation }
}

/// `v`, no longer than `most`, and nothing if it isn't finite.
pub(crate) fn held(v: Vec3, most: f32) -> Vec3 {
    if !v.is_finite() {
        return Vec3::ZERO;
    }
    let square = v.length_squared();
    if square > most * most { v * (most / square.sqrt()) } else { v }
}

/// A world-from-model matrix as a frame: its place, its turn and its scale (read from its first column,
/// as uniform).
pub(crate) fn frame_of(matrix: &Mat4) -> Frame {
    let (x, y, z) = (matrix.x_axis.truncate(), matrix.y_axis.truncate(), matrix.z_axis.truncate());
    let scale = x.length();
    let rotation = if scale > 1e-9 {
        quat_from_mat3(&Mat3::from_cols(x / scale, y / y.length(), z / z.length()))
    } else {
        Quat::IDENTITY
    };
    Frame { position: matrix.w_axis.truncate(), rotation, scale: if scale > 1e-9 { scale } else { 1.0 } }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_spin_over_a_step_turns_as_far_as_the_turn() {
        let from = quat_from_axis_angle(Vec3::Y, 0.3);
        let to = quat_mul(quat_from_axis_angle(Vec3::X, 0.01), from);
        let spin = spin(from, to, 0.5);
        assert!((spin - Vec3::X * 0.02).length() < 1e-4, "{spin}");
    }
}
