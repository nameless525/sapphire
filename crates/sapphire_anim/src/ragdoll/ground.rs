//! What a ragdoll lands on: static shapes as plain data, in the world's space, which whoever knows the
//! ground gathers ([`RagdollGround`]), and the closest-point queries the contacts ask of them.

use sapphire_math::det::{max, min, quat_conjugate, quat_rotate};
use sapphire_math::{Quat, Vec3};

use super::BodyShape;
use super::maths::unit;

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
    /// A triangle, whose front is its winding's side (`(b - a) × (c - a)`): a point over its face and
    /// behind it by no more than a probe's radius, the contacts' reach and its travel over a sub-step is
    /// held out its front, as a height field's squares face up and ground meshes face out; deeper behind
    /// it, it isn't touched at all. So ground meshes face out and are open surfaces or thicker than that
    /// (a closed mesh thinner would push a body resting on its top through its bottom), a single-sided
    /// wall can be passed from behind, and a limb swung under a terrain's rim beside a hole isn't pushed
    /// up through it. `sapphire_ragdoll` holds a whole body so, by its middle: one no deeper behind than half
    /// its least thickness and 5 cm, and no travel counted.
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
                    && (rotation.length_squared() - 1.0).abs() < 1e-3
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
            min(least, self.distance(at, at, at, f32::INFINITY).0 - radius)
        })
    }

    /// The box round it, or `None` for a plane, which has none.
    pub(crate) fn bounds(&self) -> Option<(Vec3, Vec3)> {
        match *self {
            Self::Plane { .. } => None,
            Self::Sphere { center, radius } => {
                Some((center - Vec3::splat(radius), center + Vec3::splat(radius)))
            }
            Self::Capsule { a, b, radius } => {
                Some((lowest(a, b) - Vec3::splat(radius), highest(a, b) + Vec3::splat(radius)))
            }
            Self::Box { center, rotation, half_extents } => {
                // Each world axis's reach is the half extents along the box's turned axes.
                let axes = [
                    quat_rotate(rotation, Vec3::X * half_extents.x),
                    quat_rotate(rotation, Vec3::Y * half_extents.y),
                    quat_rotate(rotation, Vec3::Z * half_extents.z),
                ];
                let reach = axes[0].abs() + axes[1].abs() + axes[2].abs();
                Some((center - reach, center + reach))
            }
            Self::Triangle { a, b, c } => Some((lowest(lowest(a, b), c), highest(highest(a, b), c))),
        }
    }

    /// Whether it might reach into the box from `low` to `high`.
    #[must_use]
    pub fn may_touch(&self, low: Vec3, high: Vec3) -> bool {
        self.may_touch_by(self.bounds(), low, high)
    }

    /// The same, given its [`Self::bounds`].
    fn may_touch_by(&self, bounds: Option<(Vec3, Vec3)>, low: Vec3, high: Vec3) -> bool {
        match (bounds, self) {
            // A plane meets a box if the box's lowest corner along its normal is below it.
            (None, &Self::Plane { normal, offset }) => {
                let corner = Vec3::new(
                    if normal.x > 0.0 { low.x } else { high.x },
                    if normal.y > 0.0 { low.y } else { high.y },
                    if normal.z > 0.0 { low.z } else { high.z },
                );
                normal.dot(corner) <= offset
            }
            (None, _) => true,
            (Some((from, to)), _) => from.cmple(high).all() && low.cmple(to).all(),
        }
    }

    /// How far `point` is outside the shape (less than 0 inside it), and the way out from the nearest
    /// place on its surface. `came_from` is where the point was a sub-step ago: a box is left by the face
    /// it was entered through (one resting within 1 mm of a face came through it, unless `side`, its
    /// body's middle, lies beyond the face opposite), so a fast body is held where it came from rather
    /// than pushed on through; a point deeper inside all along by the nearest face, or the one opposite
    /// when `side` lies beyond that one; and one dragged from deep inside out of the face opposite `side`,
    /// out of that face alone, back through to `side`'s side, so a corner a joint drags through a thin
    /// slab leaves by the top its body is over (the module docs have the whole rule);
    /// a triangle is left by its front, by a point no deeper behind it than `held` (a probe's radius and
    /// the contacts' reach) and its travel from `came_from`, and is out of reach (an infinite distance)
    /// to one deeper.
    pub(crate) fn distance(&self, point: Vec3, came_from: Vec3, side: Vec3, held: f32) -> (f32, Vec3) {
        match *self {
            Self::Plane { normal, offset } => (normal.dot(point) - offset, normal),
            Self::Sphere { center, radius } => {
                let away = point - center;
                let length = away.length();
                (length - radius, if length > 1e-9 { away / length } else { Vec3::Y })
            }
            Self::Capsule { a, b, radius } => {
                let away = point - on_segment(a, b, point);
                let length = away.length();
                (length - radius, if length > 1e-9 { away / length } else { Vec3::Y })
            }
            Self::Box { center, rotation, half_extents } => {
                let undo = quat_conjugate(rotation);
                let local = quat_rotate(undo, point - center);
                let was = quat_rotate(undo, came_from - center);
                let side = quat_rotate(undo, side - center);
                let (distance, normal) = box_distance(local, was, side, half_extents);
                (distance, quat_rotate(rotation, normal))
            }
            Self::Triangle { a, b, c } => {
                let (distance, normal) = triangle_distance(a, b, c, point);
                if distance < -(held + (point - came_from).length()) {
                    return (f32::INFINITY, normal);
                }
                (distance, normal)
            }
        }
    }
}

/// Each axis's least of two points.
fn lowest(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(min(a.x, b.x), min(a.y, b.y), min(a.z, b.z))
}

/// Each axis's greatest of two points.
fn highest(a: Vec3, b: Vec3) -> Vec3 {
    Vec3::new(max(a.x, b.x), max(a.y, b.y), max(a.z, b.z))
}

/// The point of the segment from `a` to `b` nearest `point`.
pub(crate) fn on_segment(a: Vec3, b: Vec3, point: Vec3) -> Vec3 {
    let along = b - a;
    let square = along.length_squared();
    if square < 1e-12 {
        return a;
    }
    a + along * ((point - a).dot(along) / square).clamp(0.0, 1.0)
}

/// How near a box's face a point counts as on it, in metres: a box corner solved to rest on a face ends
/// on it or a hair inside, and a sub-step later counts as having come through it, unless its body's
/// middle lies beyond the face opposite, where a joint drags a corner across a thin slab from.
const ON_FACE: f32 = 0.001;

/// [`RagdollShape::distance`] for a box at the origin with no turn, given `local`, where it `was` and
/// its body's middle, `side`.
fn box_distance(local: Vec3, was: Vec3, side: Vec3, half: Vec3) -> (f32, Vec3) {
    let held = Vec3::new(
        local.x.clamp(-half.x, half.x),
        local.y.clamp(-half.y, half.y),
        local.z.clamp(-half.z, half.z),
    );
    let out = local - held;
    let outside = out.length();
    // How far `was` lay out past each face's plane (less than 0 inside its slab), a point resting on a
    // face counted as past it, unless its body's middle lies beyond the face opposite.
    let past = std::array::from_fn::<f32, 3, _>(|axis| {
        let (at, middle, half) = (was.to_array()[axis], side.to_array()[axis], half.to_array()[axis]);
        let near = if at < 0.0 { -1.0 } else { 1.0 };
        let resting = if -middle * near > half { 0.0 } else { ON_FACE };
        at.abs() - half + resting
    });
    let crossed = |local: Vec3| {
        // The face it entered through: the one it lay furthest past, on the side it lay.
        let axis = (0..3).fold(0, |best, axis| if past[axis] > past[best] { axis } else { best });
        let sign = if was.to_array()[axis] < 0.0 { -1.0 } else { 1.0 };
        let mut normal = [0.0; 3];
        normal[axis] = sign;
        (local.to_array()[axis] * sign - half.to_array()[axis], Vec3::from_array(normal))
    };
    if outside > 1e-9 {
        // Outside now, but out of the face opposite one it was past or resting on (a corner on a thin
        // slab's top a joint drags through it in one sub-step): through it, so back the way it came.
        let went_through = (0..3).any(|axis| {
            let (now, reach) = (local.to_array()[axis], half.to_array()[axis]);
            let then = was.to_array()[axis];
            past[axis] > 0.0 && ((now > reach && then < 0.0) || (now < -reach && then > 0.0))
        });
        if went_through && segment_meets_box(was, local, half) {
            return crossed(local);
        }
        // Out of one face from deep inside, its body's middle beyond the face opposite: a joint dragged
        // it through (a corner past a thin slab's middle, out its bottom), so back out the side its body
        // is on. Not one out past an edge (beside the slab), nor one that rested on that face.
        if past.iter().all(|&past| past <= 0.0) {
            let (at, middle, half) = (local.to_array(), side.to_array(), half.to_array());
            let mut out_of = (0..3).filter(|&axis| at[axis].abs() > half[axis]);
            if let (Some(axis), None) = (out_of.next(), out_of.next()) {
                let sign = if at[axis] < 0.0 { 1.0 } else { -1.0 };
                if middle[axis] * sign > half[axis] {
                    let mut normal = [0.0; 3];
                    normal[axis] = sign;
                    return (at[axis] * sign - half[axis], Vec3::from_array(normal));
                }
            }
        }
        return (outside, out / outside);
    }
    if past.iter().any(|&past| past > 0.0) {
        return crossed(local);
    }
    // Deep inside before as well: out through the nearest face, or the one opposite it when its body's
    // middle lies beyond that one, the side its body is on (a slab's top, for a corner a joint dragged
    // past its middle).
    let (at, middle, half) = (local.to_array(), side.to_array(), half.to_array());
    let depth = std::array::from_fn::<f32, 3, _>(|axis| half[axis] - at[axis].abs());
    let axis = (0..3).fold(0, |best, axis| if depth[axis] < depth[best] { axis } else { best });
    let mut sign = if at[axis] < 0.0 { -1.0 } else { 1.0 };
    if -middle[axis] * sign > half[axis] {
        sign = -sign;
    }
    let mut normal = [0.0; 3];
    normal[axis] = sign;
    (at[axis] * sign - half[axis], Vec3::from_array(normal))
}

/// Whether the segment from `from` to `to` passes through the box of half extents `half` at the origin.
fn segment_meets_box(from: Vec3, to: Vec3, half: Vec3) -> bool {
    let (from, along, half) = (from.to_array(), (to - from).to_array(), half.to_array());
    let (mut enter, mut leave) = (0.0_f32, 1.0_f32);
    for axis in 0..3 {
        if along[axis].abs() < 1e-12 {
            if from[axis].abs() > half[axis] {
                return false;
            }
            continue;
        }
        let (a, b) = ((-half[axis] - from[axis]) / along[axis], (half[axis] - from[axis]) / along[axis]);
        enter = max(enter, min(a, b));
        leave = min(leave, max(a, b));
        if enter > leave {
            return false;
        }
    }
    true
}

/// [`RagdollShape::distance`] for a triangle, before the depth behind it is bounded: from its face, on
/// its front (its winding's side), while the point lies over the face; from its nearest edge or corner
/// otherwise.
fn triangle_distance(a: Vec3, b: Vec3, c: Vec3, point: Vec3) -> (f32, Vec3) {
    let Some(face) = unit((b - a).cross(c - a)) else { return (f32::INFINITY, Vec3::Y) };
    let (nearest, inside) = on_triangle(a, b, c, point);
    if inside {
        return ((point - a).dot(face), face);
    }
    let away = point - nearest;
    let length = away.length();
    (length, if length > 1e-9 { away / length } else { face })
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
    /// Each shape's box, or none for a plane.
    bounds: Vec<Option<(Vec3, Vec3)>>,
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
        Self {
            shapes: Vec::with_capacity(MAX_GROUND_SHAPES),
            bounds: Vec::with_capacity(MAX_GROUND_SHAPES),
            dropped: 0,
        }
    }

    /// No shapes.
    pub fn clear(&mut self) {
        self.shapes.clear();
        self.bounds.clear();
        self.dropped = 0;
    }

    /// Adds `shape`, unless it is invalid or the ground is full: then it is counted in
    /// [`Self::dropped`] and false comes back.
    pub fn push(&mut self, shape: RagdollShape) -> bool {
        if self.shapes.len() >= MAX_GROUND_SHAPES || !shape.is_valid() {
            self.dropped += 1;
            return false;
        }
        self.bounds.push(shape.bounds());
        self.shapes.push(shape);
        true
    }

    /// Puts `shape` in place of shape `index`, unless it is invalid or `index` is past the shapes: a
    /// full ground kept to the shapes nearest a ragdoll. Returns whether it did.
    pub fn replace(&mut self, index: usize, shape: RagdollShape) -> bool {
        if index >= self.shapes.len() || !shape.is_valid() {
            return false;
        }
        self.bounds[index] = shape.bounds();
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

    /// Whether shape `index` might reach into the box from `low` to `high`.
    pub(crate) fn may_touch(&self, index: usize, low: Vec3, high: Vec3) -> bool {
        self.shapes[index].may_touch_by(self.bounds[index], low, high)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_box_is_left_by_the_face_it_was_entered_through() {
        let half = Vec3::new(1.0, 0.1, 1.0);
        // Came down through the top, and is now nearer the bottom: still out through the top.
        let above = Vec3::new(0.0, 0.5, 0.0);
        let (distance, normal) =
            box_distance(Vec3::new(0.0, -0.08, 0.0), Vec3::new(0.0, 0.2, 0.0), above, half);
        assert_eq!(normal, Vec3::Y);
        assert!((distance + 0.18).abs() < 1e-6, "{distance}");
        // Went right through between two sub-steps: back out through the top.
        let (distance, normal) =
            box_distance(Vec3::new(0.0, -0.3, 0.0), Vec3::new(0.0, 0.2, 0.0), above, half);
        assert_eq!(normal, Vec3::Y);
        assert!(distance < 0.0);
        // Inside all along, its body over the top: out through the top, though past the middle.
        let (distance, normal) =
            box_distance(Vec3::new(0.0, -0.06, 0.0), Vec3::new(0.0, -0.05, 0.0), above, half);
        assert_eq!(normal, Vec3::Y);
        assert!((distance + 0.16).abs() < 1e-6, "{distance}");
        // Its body over the top and beyond the +X side: the nearest face.
        let over = Vec3::new(1.4, 0.3, 0.0);
        let (distance, normal) =
            box_distance(Vec3::new(0.95, 0.0, 0.0), Vec3::new(0.9, 0.0, 0.0), over, half);
        assert_eq!(normal, Vec3::X);
        assert!((distance + 0.05).abs() < 1e-6);
        // Dragged out of the bottom from inside, its body over the top: back out through the top.
        let (distance, normal) =
            box_distance(Vec3::new(0.0, -0.12, 0.0), Vec3::new(0.0, -0.05, 0.0), above, half);
        assert_eq!(normal, Vec3::Y);
        assert!((distance + 0.22).abs() < 1e-6, "{distance}");
        // Out of the bottom and past the +X edge, from inside: beside it, not dragged through.
        let (distance, _) =
            box_distance(Vec3::new(1.01, -0.11, 0.0), Vec3::new(0.99, -0.09, 0.0), above, half);
        assert!(distance > 0.0, "{distance}");
        // Its body inside as well: the nearest face.
        let (distance, normal) =
            box_distance(Vec3::new(0.95, 0.0, 0.0), Vec3::new(0.9, 0.0, 0.0), Vec3::ZERO, half);
        assert_eq!(normal, Vec3::X);
        assert!((distance + 0.05).abs() < 1e-6);
        // Outside: from the nearest point.
        let (distance, normal) =
            box_distance(Vec3::new(0.0, 0.5, 0.0), Vec3::new(0.0, 0.6, 0.0), above, half);
        assert_eq!(normal, Vec3::Y);
        assert!((distance - 0.4).abs() < 1e-6);
    }

    /// The cases M6 A10's fourth review traced, where a corner resting on a face was sent out of another.
    #[test]
    fn a_corner_resting_on_a_face_stays_on_it() {
        // A box body draped over a step's edge, its middle beside the step and below its top, a corner
        // resting on the top: still out the top, by the hair it lies in, not out the side.
        let step = Vec3::new(3.0, 0.09, 3.0);
        let draped = Vec3::new(-3.05, 0.06, 0.0);
        let (distance, normal) =
            box_distance(Vec3::new(-2.97, 0.09 - 1e-5, 0.0), Vec3::new(-2.97, 0.09, 0.0), draped, step);
        assert_eq!(normal, Vec3::Y);
        assert!(distance.abs() < 1e-4, "{distance}");
        // Deeper than a hair, still the nearest face, the top.
        let (distance, normal) =
            box_distance(Vec3::new(-2.97, 0.087, 0.0), Vec3::new(-2.97, 0.088, 0.0), draped, step);
        assert_eq!(normal, Vec3::Y);
        assert!((distance + 0.003).abs() < 1e-5, "{distance}");
        // A corner resting on the step's side, its body over the top: out the side, not up through it.
        let over = Vec3::new(-2.9, 0.3, 0.0);
        let (distance, normal) =
            box_distance(Vec3::new(-3.0 + 1e-5, 0.05, 0.0), Vec3::new(-3.0, 0.05, 0.0), over, step);
        assert_eq!(normal, -Vec3::X);
        assert!(distance.abs() < 1e-4, "{distance}");
        // A 4 cm slab's edge, a point leaving past its side and below its bottom, its body over the top:
        // beside the slab, not pushed up through it.
        let slab = Vec3::new(5.0, 0.02, 5.0);
        let (distance, _) = box_distance(
            Vec3::new(5.01, -0.03, 0.0),
            Vec3::new(4.99, -0.01, 0.0),
            Vec3::new(4.8, 0.1, 0.0),
            slab,
        );
        assert!(distance > 0.0, "{distance}");
    }

    /// A thin railing a box body straddles, a corner lifting off its far face, its body's middle beyond
    /// the near one: locally the state of a corner a joint dragged through a thin slab, so it goes back
    /// through to its body's side, a pop of the railing's thickness (the module's Limits). M6 A10's
    /// fifth round kept it so: counting the corner as resting on the far face sent the slab bed's drops
    /// under its bottom, 43 mm in settling and 52 mm in the soak. Leaving by the face that last held the
    /// probe would tell the two apart, and is owed.
    #[test]
    fn a_corner_lifting_off_a_thin_box_goes_back_through_to_its_body() {
        let railing = Vec3::new(1.0, 0.5, 0.02);
        let (distance, normal) = box_distance(
            Vec3::new(0.0, 0.0, -0.0205),
            Vec3::new(0.0, 0.0, -0.019_999),
            Vec3::new(0.0, 0.0, 0.1),
            railing,
        );
        assert_eq!(normal, Vec3::Z);
        assert!((distance + 0.0405).abs() < 1e-5, "{distance}");
    }

    #[test]
    fn a_triangle_holds_a_point_out_its_front_wherever_it_came_from() {
        // Wound counter-clockwise from above: its front faces up.
        let (a, b, c) = (Vec3::new(-1.0, 0.0, -1.0), Vec3::new(0.0, 0.0, 1.0), Vec3::new(1.0, 0.0, -1.0));
        let shape = RagdollShape::Triangle { a, b, c };
        for came_from in [Vec3::new(0.0, 0.1, 0.0), Vec3::new(0.0, -0.1, 0.0), Vec3::new(0.0, -0.05, 0.0)] {
            let (distance, normal) = shape.distance(Vec3::new(0.0, -0.05, 0.0), came_from, came_from, 0.1);
            assert!((distance + 0.05).abs() < 1e-6 && normal.y > 0.99, "{distance} {normal}");
        }
        // Deeper behind it than it may be held, as a limb swung under a terrain's rim beside a hole or
        // a body resting on the top of a closed mesh is behind its bottom: out of reach, not pushed up.
        let (distance, _) = shape.distance(
            Vec3::new(0.0, -0.3, 0.0),
            Vec3::new(0.0, -0.28, 0.0),
            Vec3::new(0.0, -0.28, 0.0),
            0.1,
        );
        assert_eq!(distance, f32::INFINITY);
        // Unless it travelled that far this sub-step, from in front.
        let (distance, normal) = shape.distance(
            Vec3::new(0.0, -0.3, 0.0),
            Vec3::new(0.0, 0.1, 0.0),
            Vec3::new(0.0, 0.1, 0.0),
            0.1,
        );
        assert!((distance + 0.3).abs() < 1e-6 && normal.y > 0.99, "{distance} {normal}");
        // Past an edge, the distance is from the edge.
        let (distance, _) = shape.distance(
            Vec3::new(0.0, 0.0, -2.0),
            Vec3::new(0.0, 0.1, -2.0),
            Vec3::new(0.0, 0.1, -2.0),
            0.1,
        );
        assert!((distance - 1.0).abs() < 1e-6);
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
    fn a_plane_reaches_a_box_below_it() {
        let mut ground = RagdollGround::new();
        ground.push(RagdollShape::Plane { normal: Vec3::Y, offset: 0.0 });
        assert!(ground.may_touch(0, Vec3::new(-1.0, -0.1, -1.0), Vec3::ONE));
        assert!(!ground.may_touch(0, Vec3::new(-1.0, 0.1, -1.0), Vec3::ONE));
    }
}
