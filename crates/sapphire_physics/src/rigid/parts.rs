//! What a rigid body is made of.

use std::fmt;
use std::ops::Deref;

use glam::{DVec3, Quat};
use sapphire_math::det;

use crate::shape::{Pose, Shape};

/// The most parts of a rigid body.
pub const MAX_RIGID_PARTS: usize = 8;

/// A convex piece of a rigid body.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct RigidPart {
    pub shape: Shape,
    /// Where it sits in the body's own space.
    pub pose: Pose,
    /// How much of the body's mass it has, against the others' shares: 0 to 1,000,000, so its own kilograms will do. 0 for
    /// every part spreads the mass evenly through them all, by volume, and what two of them share counts twice. It's 0 for
    /// all of them or for none.
    pub share: f32,
}

impl RigidPart {
    /// One that has as much of the mass as it has volume.
    #[must_use]
    pub const fn new(shape: Shape, pose: Pose) -> Self {
        Self { shape, pose, share: 0.0 }
    }

    /// Where it is, of a body whose own place is at `position`, turned this way. One that sits there is where the body is,
    /// to the bit.
    #[must_use]
    pub fn place(&self, position: DVec3, rotation: Quat) -> Pose {
        if self.pose == Pose::IDENTITY {
            return Pose::new(position.as_vec3(), rotation);
        }
        let off = det::quat_rotate(rotation, self.pose.position);
        Pose::new(
            (position + DVec3::from(off)).as_vec3(),
            det::quat_normalize(det::quat_mul(rotation, self.pose.rotation)),
        )
    }

    const fn of(shape: Shape) -> Self {
        Self::new(shape, Pose::IDENTITY)
    }
}

/// A rigid body's parts, 1 to [`MAX_RIGID_PARTS`], in an order that's part of what they are: a hit says which one by its place in
/// it, and of two that are met at once the earlier is the one met.
#[derive(Clone, Copy)]
pub struct RigidParts {
    /// Past the count they say nothing.
    all: [RigidPart; MAX_RIGID_PARTS],
    count: usize,
}

impl RigidParts {
    /// A single shape, about the body's own place.
    #[must_use]
    pub const fn one(shape: Shape) -> Self {
        Self { all: [RigidPart::of(shape); MAX_RIGID_PARTS], count: 1 }
    }

    /// `None` for no parts, or for too many.
    #[must_use]
    pub fn new(parts: &[RigidPart]) -> Option<Self> {
        let first = *parts.first()?;
        let mut all = [first; MAX_RIGID_PARTS];
        all.get_mut(..parts.len())?.copy_from_slice(parts);
        Some(Self { all, count: parts.len() })
    }
}

impl From<Shape> for RigidParts {
    fn from(shape: Shape) -> Self {
        Self::one(shape)
    }
}

impl Deref for RigidParts {
    type Target = [RigidPart];

    fn deref(&self) -> &[RigidPart] {
        &self.all[..self.count]
    }
}

impl PartialEq for RigidParts {
    fn eq(&self, other: &Self) -> bool {
        **self == **other
    }
}

impl fmt::Debug for RigidParts {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.debug_list().entries(self.iter()).finish()
    }
}
