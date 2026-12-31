//! A matrix read as a frame, in scalars.

use sapphire_math::det::quat_from_mat3;
use sapphire_math::{Mat3, Mat4, Quat};
use sapphire_pose_formats::ragdoll::Frame;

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
