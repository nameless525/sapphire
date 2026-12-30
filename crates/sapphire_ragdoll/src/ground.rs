//! What a ragdoll lands on: static shapes as plain data, in the world's space, which whoever knows the
//! ground gathers ([`RagdollGround`]), and how far a body is out of one.

use sapphire_math::det::{min, quat_conjugate, quat_rotate};
use sapphire_math::{Quat, Vec3};
use sapphire_pose_formats::ragdoll::{BodyShape, is_unit, unit};

/// The most shapes a [`RagdollGround`] holds: what lies near one ragdoll. A terrain's squares round a
/// ragdoll lying with its arms out across the grid, with a metre's room, come to about 72 triangles
/// (6 by 6 squares of 1 m) falling straight down and about 84 moving sideways at the solver's top speed
/// over a 1/15 s frame, with room left for the props beside them.
pub const MAX_GROUND_SHAPES: usize = 128;

/// A static piece of the ground, in the world's space.
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum RagdollShape {
    /// Solid below the plane of points `p` with `normal · p = offset`, `normal` a unit vector.
    Plane {
        normal: Vec3,
        offset: f32,
    },
    Sphere {
        center: Vec3,
        radius: f32,
    },
    /// A segment from `a` to `b`, rounded by `radius`.
    Capsule {
        a: Vec3,
        b: Vec3,
        radius: f32,
    },
    /// A box by its middle, its turn and its half extents along its own axes.
    Box {
        center: Vec3,
        rotation: Quat,
        half_extents: Vec3,
    },
    /// A triangle, whose front is its winding's side (`(b - a) × (c - a)`). A body is held out its front, as a
    /// height field's squares face up and ground meshes face out, while its middle is behind it by no more than half
    /// the body's least thickness and 5 cm; deeper behind it, it isn't touched at all. So ground meshes face out and
    /// are open surfaces or thicker than that (a closed mesh thinner would push a body resting on its top through its
    /// bottom), a single-sided wall can be passed from behind, and a limb swung under a terrain's rim beside a hole
    /// isn't pushed up through it.
    Triangle {
        a: Vec3,
        b: Vec3,
        c: Vec3,
    },
}

impl RagdollShape {
    /// The same shape in a frame translated by `origin`, with world axes.
    #[must_use]
    pub fn relative_to(self, origin: Vec3) -> Self {
        match self {
            Self::Plane { normal, offset } => Self::Plane { normal, offset: offset - normal.dot(origin) },
            Self::Sphere { center, radius } => Self::Sphere { center: center - origin, radius },
            Self::Capsule { a, b, radius } => Self::Capsule { a: a - origin, b: b - origin, radius },
            Self::Box { center, rotation, half_extents } => {
                Self::Box { center: center - origin, rotation, half_extents }
            }
            Self::Triangle { a, b, c } => Self::Triangle { a: a - origin, b: b - origin, c: c - origin },
        }
    }

    /// Whether it is a shape anything can stand on: finite, with a unit normal, a radius or extents
    /// above zero, or a triangle with an area.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let finite = |v: Vec3| v.is_finite();
        match *self {
            Self::Plane { normal, offset } => {
                finite(normal) && offset.is_finite() && (normal.length_squared() - 1.0).abs() < 1e-3
            }
            Self::Sphere { center, radius } => finite(center) && radius.is_finite() && radius > 0.0,
            Self::Capsule { a, b, radius } => finite(a) && finite(b) && radius.is_finite() && radius > 0.0,
            Self::Box { center, rotation, half_extents } => {
                finite(center)
                    && rotation.is_finite()
                    && is_unit(rotation, 1e-3)
                    && finite(half_extents)
                    && half_extents.min_element() > 0.0
            }
            Self::Triangle { a, b, c } => {
                finite(a) && finite(b) && finite(c) && (b - a).cross(c - a).length_squared() > 1e-12
            }
        }
    }

    /// How far a body's probe points ([`BodyShape::probes`]) lie outside it at the least: less than 0 where one is
    /// inside, a triangle measured from its front however deep behind it a point lies. So a closed mesh's far faces
    /// read a body on its near side as deep in: check a closed mesh as the solid it bounds.
    #[must_use]
    pub fn clearance(&self, body: BodyShape, position: Vec3, rotation: Quat) -> f32 {
        body.probes().fold(f32::INFINITY, |least, (point, radius)| {
            let at = position + quat_rotate(rotation, point);
            min(least, self.distance(at) - radius)
        })
    }

    /// Whether it might reach into the box from `low` to `high`: its own box does, or a plane's solid side.
    pub(crate) fn may_touch(&self, low: Vec3, high: Vec3) -> bool {
        let (from, to) = match *self {
            Self::Plane { normal, offset } => {
                // The box's lowest corner along the normal is below it.
                let corner = Vec3::new(
                    if normal.x > 0.0 { low.x } else { high.x },
                    if normal.y > 0.0 { low.y } else { high.y },
                    if normal.z > 0.0 { low.z } else { high.z },
                );
                return normal.dot(corner) <= offset;
            }
            Self::Sphere { center, radius } => (center - radius, center + radius),
            Self::Capsule { a, b, radius } => (a.min(b) - radius, a.max(b) + radius),
            Self::Box { center, rotation, half_extents } => {
                // Each world axis's reach is the half extents along the box's turned axes.
                let along = |axis: Vec3| quat_rotate(rotation, axis * half_extents).abs();
                let reach = along(Vec3::X) + along(Vec3::Y) + along(Vec3::Z);
                (center - reach, center + reach)
            }
            Self::Triangle { a, b, c } => (a.min(b).min(c), a.max(b).max(c)),
        };
        from.cmple(high).all() && low.cmple(to).all()
    }

    /// How far `point` is outside the shape: less than 0 inside it, or behind a triangle it lies over.
    fn distance(&self, point: Vec3) -> f32 {
        match *self {
            Self::Plane { normal, offset } => normal.dot(point) - offset,
            Self::Sphere { center, radius } => (point - center).length() - radius,
            Self::Capsule { a, b, radius } => (point - on_segment(a, b, point)).length() - radius,
            Self::Box { center, rotation, half_extents } => {
                box_distance(quat_rotate(quat_conjugate(rotation), point - center), half_extents)
            }
            Self::Triangle { a, b, c } => triangle_distance(a, b, c, point),
        }
    }
}

/// The point of the segment from `a` to `b` nearest `point`.
fn on_segment(a: Vec3, b: Vec3, point: Vec3) -> Vec3 {
    let along = b - a;
    let square = along.length_squared();
    if square < 1e-12 {
        return a;
    }
    a + along * ((point - a).dot(along) / square).clamp(0.0, 1.0)
}

/// [`RagdollShape::distance`] for a box at the origin with no turn.
fn box_distance(point: Vec3, half: Vec3) -> f32 {
    let past = point.abs() - half;
    let outside = past.max(Vec3::ZERO).length();
    if outside > 0.0 { outside } else { past.max_element() }
}

/// [`RagdollShape::distance`] for a triangle: from its face, less than 0 behind it, while the point lies over the
/// face, and from its nearest edge or corner otherwise.
fn triangle_distance(a: Vec3, b: Vec3, c: Vec3, point: Vec3) -> f32 {
    let Some(face) = unit((b - a).cross(c - a)) else { return f32::INFINITY };
    let (nearest, over) = on_triangle(a, b, c, point);
    if over { (point - a).dot(face) } else { (point - nearest).length() }
}

/// The point of the triangle nearest `point`'s projection, and whether that projection lies inside it
/// (Ericson, Real-Time Collision Detection, 5.1.5).
fn on_triangle(a: Vec3, b: Vec3, c: Vec3, point: Vec3) -> (Vec3, bool) {
    let (ab, ac, ap) = (b - a, c - a, point - a);
    let (d1, d2) = (ab.dot(ap), ac.dot(ap));
    if d1 <= 0.0 && d2 <= 0.0 {
        return (a, false);
    }
    let bp = point - b;
    let (d3, d4) = (ab.dot(bp), ac.dot(bp));
    if d3 >= 0.0 && d4 <= d3 {
        return (b, false);
    }
    let vc = d1 * d4 - d3 * d2;
    if vc <= 0.0 && d1 >= 0.0 && d3 <= 0.0 {
        return (a + ab * (d1 / (d1 - d3)), false);
    }
    let cp = point - c;
    let (d5, d6) = (ab.dot(cp), ac.dot(cp));
    if d6 >= 0.0 && d5 <= d6 {
        return (c, false);
    }
    let vb = d5 * d2 - d1 * d6;
    if vb <= 0.0 && d2 >= 0.0 && d6 <= 0.0 {
        return (a + ac * (d2 / (d2 - d6)), false);
    }
    let va = d3 * d6 - d5 * d4;
    if va <= 0.0 && (d4 - d3) >= 0.0 && (d5 - d6) >= 0.0 {
        return (b + (c - b) * ((d4 - d3) / ((d4 - d3) + (d5 - d6))), false);
    }
    let denominator = 1.0 / (va + vb + vc);
    (a + ab * (vb * denominator) + ac * (vc * denominator), true)
}

/// The static shapes near a ragdoll, which whoever knows the ground fills (spec §5.13: the stage, from
/// the physics world's statics, as foot IK's ground is), up to [`MAX_GROUND_SHAPES`]. Its room is made
/// once; clearing and filling it again allocates nothing.
#[derive(Clone, Debug, PartialEq)]
pub struct RagdollGround {
    shapes: Vec<RagdollShape>,
    /// Shapes offered past the room, or refused as invalid, since the last clear.
    dropped: u32,
}

impl Default for RagdollGround {
    fn default() -> Self {
        Self::new()
    }
}

impl RagdollGround {
    /// An empty ground with room for [`MAX_GROUND_SHAPES`]. Allocates.
    #[must_use]
    pub fn new() -> Self {
        Self { shapes: Vec::with_capacity(MAX_GROUND_SHAPES), dropped: 0 }
    }

    /// No shapes.
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.dropped = 0;
    }

    /// Adds `shape`, unless it is invalid or the ground is full: then it is counted in
    /// [`Self::dropped`] and false comes back.
    pub fn push(&mut self, shape: RagdollShape) -> bool {
        if self.shapes.len() >= MAX_GROUND_SHAPES || !shape.is_valid() {
            self.dropped += 1;
            return false;
        }
        self.shapes.push(shape);
        true
    }

    /// Puts `shape` in place of shape `index`, unless it is invalid or `index` is past the shapes: a
    /// full ground kept to the shapes nearest a ragdoll. Returns whether it did.
    pub fn replace(&mut self, index: usize, shape: RagdollShape) -> bool {
        if index >= self.shapes.len() || !shape.is_valid() {
            return false;
        }
        self.shapes[index] = shape;
        true
    }

    #[must_use]
    pub fn shapes(&self) -> &[RagdollShape] {
        &self.shapes
    }

    /// Shapes refused since the last clear: past the room, or invalid.
    #[must_use]
    pub fn dropped(&self) -> u32 {
        self.dropped
    }
}

#[cfg(test)]
mod tests {
    use std::f32::consts::{FRAC_PI_2, FRAC_PI_4, SQRT_2};

    use sapphire_math::det::quat_from_axis_angle;

    use super::*;

    #[test]
    fn a_distance_is_from_the_nearest_face_edge_or_corner_and_negative_inside() {
        let near = |shape: RagdollShape, point: Vec3, expected: f32| {
            let distance = shape.distance(point);
            assert!((distance - expected).abs() < 1e-6, "{shape:?} from {point}: {distance}, not {expected}");
        };
        let slab = RagdollShape::Box {
            center: Vec3::ZERO,
            rotation: Quat::IDENTITY,
            half_extents: Vec3::new(1.0, 0.1, 1.0),
        };
        near(slab, Vec3::new(0.0, 0.5, 0.0), 0.4);
        near(slab, Vec3::new(1.3, 0.5, 0.0), 0.5);
        near(slab, Vec3::new(0.0, 0.08, 0.0), -0.02);
        near(slab, Vec3::new(0.95, 0.0, 0.0), -0.05);
        // Wound counter-clockwise from above: its front faces up.
        let (a, b, c) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, -1.0));
        let triangle = RagdollShape::Triangle { a, b, c };
        near(triangle, Vec3::new(0.0, 0.3, 0.0), 0.3);
        near(triangle, Vec3::new(0.0, -0.3, 0.0), -0.3);
        near(triangle, Vec3::new(0.0, 0.0, -2.0), 1.0);
    }

    /// Whether a shape may touch a box says that it does on every side it reaches, and no longer a centimetre past that. A
    /// plane is solid all the way down.
    #[test]
    fn a_shape_may_touch_the_boxes_it_reaches() {
        let turned = quat_from_axis_angle(Vec3::Y, FRAC_PI_4);
        let half_extents = Vec3::new(1.0, 0.1, 1.0);
        let [a, b, c] = [Vec3::new(-1.0, 0.0, -1.0), Vec3::new(0.0, 0.5, 1.0), Vec3::new(1.0, 0.0, -1.0)];
        let ends = [Vec3::NEG_X, Vec3::X];
        // Each about the origin, and how far it reaches along the world's axes.
        for (shape, low, high) in [
            (RagdollShape::Sphere { center: Vec3::ZERO, radius: 0.5 }, Vec3::splat(-0.5), Vec3::splat(0.5)),
            (
                RagdollShape::Capsule { a: ends[0], b: ends[1], radius: 0.2 },
                Vec3::new(-1.2, -0.2, -0.2),
                Vec3::new(1.2, 0.2, 0.2),
            ),
            (
                RagdollShape::Box { center: Vec3::ZERO, rotation: turned, half_extents },
                Vec3::new(-SQRT_2, -0.1, -SQRT_2),
                Vec3::new(SQRT_2, 0.1, SQRT_2),
            ),
            (RagdollShape::Triangle { a, b, c }, Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.5, 1.0)),
        ] {
            let small = Vec3::splat(0.05);
            for axis in [Vec3::X, Vec3::Y, Vec3::Z] {
                let middle = (low + high) * 0.5;
                for (end, out) in [(high, axis), (low, -axis)] {
                    let edge = middle * (Vec3::ONE - axis) + end * axis;
                    let touches = |gap: f32| {
                        let at = edge + out * (0.05 + gap);
                        shape.may_touch(at - small, at + small)
                    };
                    assert!(touches(-0.01), "{shape:?} along {out}");
                    assert!(!touches(0.01), "{shape:?} along {out}");
                }
            }
        }
        let slope = RagdollShape::Plane { normal: Vec3::new(0.6, 0.8, 0.0), offset: 1.0 };
        let around = |at: Vec3| slope.may_touch(at - 0.1, at + 0.1);
        // A box of 20 cm reaches 14 cm down this slope.
        assert!(around(Vec3::new(0.6, 0.8, 5.0) + Vec3::new(0.6, 0.8, 0.0) * 0.13));
        assert!(!around(Vec3::new(0.6, 0.8, 5.0) + Vec3::new(0.6, 0.8, 0.0) * 0.15));
        assert!(around(Vec3::new(0.0, -100.0, 0.0)), "it's solid below");
    }

    #[test]
    fn a_full_ground_counts_what_it_drops() {
        let mut ground = RagdollGround::new();
        for _ in 0..MAX_GROUND_SHAPES + 3 {
            ground.push(RagdollShape::Sphere { center: Vec3::ZERO, radius: 1.0 });
        }
        assert!(!ground.push(RagdollShape::Sphere { center: Vec3::ZERO, radius: -1.0 }));
        assert_eq!((ground.shapes().len(), ground.dropped()), (MAX_GROUND_SHAPES, 4));
        ground.clear();
        assert_eq!((ground.shapes().len(), ground.dropped()), (0, 0));
    }

    #[test]
    fn only_unit_box_rotations_preserve_ground_distances() {
        let mut ground = RagdollGround::new();
        let turn = quat_from_axis_angle(Vec3::Z, FRAC_PI_2);
        let half_extents = Vec3::new(2.0, 1.0, 1.0);
        let shape = |rotation| RagdollShape::Box { center: Vec3::ZERO, rotation, half_extents };
        assert!(ground.push(shape(turn)));
        for invalid in [shape(turn * 2.0), shape(turn * 0.0)] {
            assert!(!ground.push(invalid));
            assert!(!ground.replace(0, invalid));
        }
        assert_eq!(ground.shapes(), &[shape(turn)]);
        assert!((ground.shapes()[0].distance(Vec3::Y * 3.0) - 1.0).abs() < 1e-5);
    }
}
