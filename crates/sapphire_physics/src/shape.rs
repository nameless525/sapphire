//! The engine's shape and pose types, and their `parry3d` counterparts, which stay in this crate.

use glam::{Quat, Vec3};
use parry3d::bounding_volume::Aabb;
use parry3d::math::Pose as ParryPose;
use parry3d::shape::{Ball, Capsule, Cuboid, Shape as ParryShape};
use sapphire_colliders::document::MIN_EXTENT;

use crate::narrow::Core;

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

    pub(crate) fn to_parry(self) -> ParryPose {
        ParryPose::from_parts(self.position, self.rotation)
    }

    pub(crate) fn is_valid(self) -> bool {
        self.position.is_finite() && self.rotation.is_finite() && self.rotation.is_normalized()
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

    pub(crate) fn to_convex(self) -> Convex {
        match self {
            Self::Box { half_extents } => Convex::Box(Cuboid::new(half_extents)),
            Self::Sphere { radius } => Convex::Sphere(Ball::new(radius)),
            Self::Capsule { half_height, radius } => Convex::Capsule(Capsule::new_y(half_height, radius)),
        }
    }
}

/// A [`Shape`] as `parry3d` knows it.
#[derive(Clone, Copy, Debug)]
pub(crate) enum Convex {
    Box(Cuboid),
    Sphere(Ball),
    Capsule(Capsule),
}

impl Convex {
    pub(crate) fn shape(&self) -> &dyn ParryShape {
        match self {
            Self::Box(shape) => shape,
            Self::Sphere(shape) => shape,
            Self::Capsule(shape) => shape,
        }
    }

    #[inline]
    pub(crate) fn aabb(&self, pose: &ParryPose) -> Aabb {
        match self {
            Self::Box(shape) => shape.aabb(pose),
            Self::Sphere(shape) => shape.aabb(pose),
            Self::Capsule(shape) => shape.aabb(pose),
        }
    }

    /// Even valid components can overflow when combined.
    #[inline]
    pub(crate) fn checked_bounds(&self, pose: &ParryPose) -> Option<Aabb> {
        let bounds = if let Self::Capsule(shape) = self {
            // World poses are finite and our capsules are centred. Rotate one endpoint,
            // translate both, then expand by the radius in the same order as Parry.
            debug_assert_eq!(shape.segment.a, -shape.segment.b);
            let half = (pose.rotation * shape.segment.b).abs();
            let radius = Vec3::splat(shape.radius);
            let p = pose.translation;
            Aabb::new(p - half - radius, p + half + radius)
        } else {
            self.aabb(pose)
        };
        (bounds.mins.is_finite() && bounds.maxs.is_finite()).then_some(bounds)
    }

    /// This shape as a thin core and a radius around it.
    pub(crate) fn core(&self) -> Core {
        match self {
            Self::Box(cuboid) => Core::cuboid(*cuboid),
            Self::Sphere(ball) => Core::point(ball.radius),
            Self::Capsule(capsule) => Core::segment(capsule.segment, capsule.radius),
        }
    }

    pub(crate) fn is_round(&self) -> bool {
        !matches!(self, Self::Box(_))
    }
}

#[test]
fn centred_capsule_bounds_match_both_rotated_caps() {
    use sapphire_math::det;

    let shape = Shape::Capsule { half_height: 1.125, radius: 0.375 }.to_convex();
    for i in -32..=32 {
        let angle = i as f32 * 0.125;
        let turn = det::quat_from_rotation_z(angle) * det::quat_from_rotation_x(angle * 0.75);
        for centre in [Vec3::ZERO, Vec3::new(-1.0, 0.375, angle), Vec3::splat(4096.0)] {
            let pose = ParryPose::from_parts(centre, turn);
            let expected = shape.aabb(&pose);
            let actual = shape.checked_bounds(&pose).unwrap();
            assert_eq!(actual.mins.to_array().map(f32::to_bits), expected.mins.to_array().map(f32::to_bits));
            assert_eq!(actual.maxs.to_array().map(f32::to_bits), expected.maxs.to_array().map(f32::to_bits));
        }
    }
}
