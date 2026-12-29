//! Axis-aligned boxes.

use glam::{Mat3, Vec3};
use sapphire_math::det;

use crate::shape::Pose;

/// A box from `mins` to `maxs`, both on it.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Aabb {
    pub(crate) mins: Vec3,
    pub(crate) maxs: Vec3,
}

impl Aabb {
    pub(crate) const fn new(mins: Vec3, maxs: Vec3) -> Self {
        Self { mins, maxs }
    }

    /// Around `center`, `half` to each side.
    pub(crate) fn around(center: Vec3, half: Vec3) -> Self {
        Self::new(center - half, center + half)
    }

    /// The least box holding `points`, which must be some.
    pub(crate) fn of(points: impl IntoIterator<Item = Vec3>) -> Self {
        points.into_iter().fold(Self::new(Vec3::INFINITY, Vec3::NEG_INFINITY), |held, point| {
            Self::new(held.mins.min(point), held.maxs.max(point))
        })
    }

    pub(crate) fn center(&self) -> Vec3 {
        (self.mins + self.maxs) * 0.5
    }

    pub(crate) fn merged(&self, other: &Self) -> Self {
        Self::new(self.mins.min(other.mins), self.maxs.max(other.maxs))
    }

    /// Whether they share a point: touching counts.
    pub(crate) fn intersects(&self, other: &Self) -> bool {
        self.mins.cmple(other.maxs).all() && self.maxs.cmpge(other.mins).all()
    }

    /// The box around this one once turned and moved by `pose`.
    pub(crate) fn transform_by(&self, pose: &Pose) -> Self {
        let half = (self.maxs - self.mins) * 0.5;
        let center = det::quat_rotate(pose.rotation, self.center()) + pose.position;
        Self::around(center, turned_half_extents(pose, half))
    }

    pub(crate) fn is_finite(&self) -> bool {
        self.mins.is_finite() && self.maxs.is_finite()
    }
}

/// How far a box of these half extents reaches along each axis once turned by `pose`.
pub(crate) fn turned_half_extents(pose: &Pose, half: Vec3) -> Vec3 {
    let turn = Mat3::from_quat(pose.rotation);
    Mat3::from_cols(turn.x_axis.abs(), turn.y_axis.abs(), turn.z_axis.abs()) * half
}
