//! The engine's shape and pose types.

use glam::{Quat, Vec3};
use sapphire_colliders::document::MIN_EXTENT;
use sapphire_math::det;

use crate::bounds::{Aabb, turned_half_extents};

/// A position and rotation: no scale, which collision shapes don't take.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Pose {
    pub position: Vec3,
    pub rotation: Quat,
}

impl Pose {
    pub const IDENTITY: Self = Self { position: Vec3::ZERO, rotation: Quat::IDENTITY };

    /// Unrotated, at `position`.
    pub const fn at(position: Vec3) -> Self {
        Self { position, rotation: Quat::IDENTITY }
    }

    pub const fn new(position: Vec3, rotation: Quat) -> Self {
        Self { position, rotation }
    }

    pub(crate) fn is_valid(self) -> bool {
        self.position.is_finite() && self.rotation.is_finite() && det::quat_is_normalized(self.rotation)
    }
}

/// A convex shape for a body or a query, in metres.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum Shape {
    Box {
        half_extents: Vec3,
    },
    Sphere {
        radius: f32,
    },
    /// Along local +Y: its cylinder's half height, then the radius of its caps.
    Capsule {
        half_height: f32,
        radius: f32,
    },
}

impl Shape {
    /// Whether every extent is finite and at least `sapphire_colliders`' minimum.
    pub fn is_valid(&self) -> bool {
        let extent = |v: f32| v.is_finite() && v >= MIN_EXTENT;
        match *self {
            Self::Box { half_extents } => half_extents.to_array().into_iter().all(extent),
            Self::Sphere { radius } => extent(radius),
            Self::Capsule { half_height, radius } => extent(half_height) && extent(radius),
        }
    }

    /// Its bounds at `pose`.
    pub(crate) fn aabb(&self, pose: &Pose) -> Aabb {
        let half = match *self {
            Self::Box { half_extents } => turned_half_extents(pose, half_extents),
            Self::Sphere { radius } => Vec3::splat(radius),
            Self::Capsule { half_height, radius } => {
                // Each end of its core, and then the radius: a sum of the two half extents would round otherwise.
                let end = det::quat_rotate(pose.rotation, Vec3::new(0.0, half_height, 0.0)).abs();
                let radius = Vec3::splat(radius);
                return Aabb::new(pose.position - end - radius, pose.position + end + radius);
            }
        };
        Aabb::around(pose.position, half)
    }

    /// The corners of the box it keeps to at `pose`, for a caller that tells what's near by boxes of its own. `None`
    /// where they aren't finite.
    pub fn bounds_at(&self, pose: &Pose) -> Option<(Vec3, Vec3)> {
        self.bounds(pose).map(|bounds| (bounds.mins, bounds.maxs))
    }

    /// The same, or `None` where they aren't finite: even valid components can overflow when combined.
    pub(crate) fn bounds(&self, pose: &Pose) -> Option<Aabb> {
        Some(self.aabb(pose)).filter(Aabb::is_finite)
    }
}
