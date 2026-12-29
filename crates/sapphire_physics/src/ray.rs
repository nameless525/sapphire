//! A ray against one shape.
//!
//! A box's answer to a plain cast is Jolt's. A ball's and a capsule's are by formula here, in `f64`: Jolt's are in single
//! precision from where the ray starts, which from 15 m off puts the hit on a thin capsule up to 9 mm away. A triangle
//! keeps the engine's own test too, whose shared edges no ray slips through: Jolt's lets one by, so it only says which
//! triangles are worth asking.

use glam::{DVec3, Vec3};
use sapphire_math::det;

use crate::narrow::Place;
use crate::shape::{Pose, Shape};

#[derive(Clone, Copy, Debug)]
pub(crate) struct Ray {
    pub(crate) origin: Vec3,
    /// A unit vector.
    pub(crate) direction: Vec3,
}

/// Where a ray meets a solid.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Met {
    /// 0 if it starts inside.
    pub(crate) distance: f32,
    /// In the world, against the ray. `None` if it starts inside.
    pub(crate) normal: Option<Vec3>,
    /// If it starts inside, how far behind the start it went in through a flat face and how far ahead it comes out.
    /// Infinite for a round shape, which has none.
    pub(crate) inside: Option<(f64, f64)>,
}

/// A ray this near a triangle's own plane, by the sine of the angle between them, runs in it but for rounding.
const EDGE_ON: f32 = 1e-6;

impl Ray {
    pub(crate) fn new(origin: Vec3, direction: Vec3) -> Self {
        Self { origin, direction }
    }

    /// This ray in the space of a collider at `pose`.
    pub(crate) fn seen_from(&self, pose: &Pose) -> Self {
        let back = det::quat_conjugate(pose.rotation);
        Self::new(det::quat_rotate(back, self.origin - pose.position), det::quat_rotate(back, self.direction))
    }

    /// Against a solid shape. Touching counts.
    pub(crate) fn meet(&self, shape: &Shape, place: &Place) -> Option<Met> {
        let origin = place.point_inverse(self.origin.as_dvec3());
        let direction = place.direction_inverse(self.direction.as_dvec3());
        let (distance, normal) = match *shape {
            Shape::Box { half_extents } => {
                let (enter, leave, normal) = through_box(origin, direction, half_extents.as_dvec3())?;
                if enter < 0.0 {
                    return Some(Met { distance: 0.0, normal: None, inside: Some((-enter, leave)) });
                }
                (enter, normal)
            }
            Shape::Sphere { .. } | Shape::Capsule { .. } => {
                let (half, radius) = match *shape {
                    Shape::Capsule { half_height, radius } => (f64::from(half_height), radius),
                    Shape::Sphere { radius } => (0.0, radius),
                    Shape::Box { .. } => unreachable!("matched above"),
                };
                let radius = f64::from(radius);
                if from_segment(origin, half).length_squared() <= radius * radius {
                    let far = f64::INFINITY;
                    return Some(Met { distance: 0.0, normal: None, inside: Some((far, far)) });
                }
                let distance = to_round(origin, direction, half, radius)?;
                (distance, from_segment(origin + direction * distance, half).normalize_or(-direction))
            }
        };
        Some(Met { distance: distance as f32, normal: Some(place.direction(normal).as_vec3()), inside: None })
    }

    /// Against one triangle, both in one space: how far, the normal against the ray, and whether it was met from
    /// behind. Project along the ray onto the plane perpendicular to its largest component. A shared edge uses the
    /// same two products in either triangle, subtracted in reverse order. Independent barycentric sums can round
    /// both sides out. The plane's distance and facing stay in single precision, for the replay and ground tests.
    pub(crate) fn meet_triangle(&self, [a, b, c]: [Vec3; 3]) -> Option<(f32, Vec3, bool)> {
        let normal = (b - a).cross(c - a);
        let facing = normal.dot(self.direction);
        // Edge on, what's left of the facing is rounding, and dividing by it would put a hit anywhere along the ray.
        if facing * facing <= EDGE_ON * EDGE_ON * normal.length_squared() {
            return None;
        }
        let offset = (a - self.origin).dot(normal);
        let distance = offset * facing.recip();
        if !(distance >= 0.0 && distance.is_finite()) {
            return None;
        }

        // The common scale dir[k] avoids division. Widen before the translation so a
        // grazing ray can still distinguish either side without expanding the perimeter.
        let k = self.direction.abs().max_position();
        let (i, j) = ((k + 1) % 3, (k + 2) % 3);
        let dir = self.direction.as_dvec3();
        let project = |vertex: Vec3| {
            let v = vertex.as_dvec3() - self.origin.as_dvec3();
            [v[i] * dir[k] - v[k] * dir[i], v[j] * dir[k] - v[k] * dir[j]]
        };
        let [a, b, c] = [a, b, c].map(project);
        let edge = |p: [f64; 2], q: [f64; 2]| p[0] * q[1] - q[0] * p[1];
        let sides = [edge(a, b), edge(b, c), edge(c, a)];
        if sides.iter().any(|&s| s < 0.0) && sides.iter().any(|&s| s > 0.0) {
            return None;
        }
        let back = facing > 0.0;
        Some((distance, if back { -normal } else { normal }.normalize(), back))
    }
}

/// When a line is in a box around the origin, from the ray's start on, and the face it goes in through.
fn through_box(origin: DVec3, direction: DVec3, half: DVec3) -> Option<(f64, f64, DVec3)> {
    let (mut enter, mut leave, mut normal) = (f64::NEG_INFINITY, f64::INFINITY, DVec3::ZERO);
    for axis in 0..3 {
        let (from, along) = (origin[axis], direction[axis]);
        if along == 0.0 {
            if from.abs() > half[axis] {
                return None;
            }
            continue;
        }
        let side = -along.signum();
        let near = (side * half[axis] - from) / along;
        if near > enter {
            (enter, normal) = (near, DVec3::AXES[axis] * side);
        }
        leave = leave.min((-side * half[axis] - from) / along);
    }
    (enter <= leave && leave >= 0.0).then_some((enter, leave, normal))
}

/// From the nearest point of an upright segment to `point`.
fn from_segment(point: DVec3, half: f64) -> DVec3 {
    point - DVec3::Y * point.y.clamp(-half, half)
}

/// How far a ray that starts outside goes to an upright segment with a radius around it.
fn to_round(origin: DVec3, direction: DVec3, half: f64, radius: f64) -> Option<f64> {
    // When it first comes within the radius of the origin, by the least distance it comes to, which from far off is
    // a small number the distances themselves would lose.
    let reach = |from: DVec3, along: DVec3| {
        let speed = along.length_squared();
        if speed == 0.0 {
            return None;
        }
        let nearest = -from.dot(along) / speed;
        let left = radius * radius - (from + along * nearest).length_squared();
        let distance = nearest - (left / speed).sqrt();
        (left >= 0.0 && distance >= 0.0).then_some(distance)
    };
    let flat = |v: DVec3| DVec3::new(v.x, 0.0, v.z);
    let side = reach(flat(origin), flat(direction))
        .filter(|distance| (origin.y + direction.y * distance).abs() <= half);
    let caps = [-half, half].map(|end| reach(origin - DVec3::Y * end, direction));
    [side, caps[0], caps[1]].into_iter().flatten().min_by(f64::total_cmp)
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;

    const CAPSULE: Shape = Shape::Capsule { half_height: 1.0, radius: 0.5 };
    const CUBE: Shape = Shape::Box { half_extents: Vec3::ONE };

    fn meet(shape: &Shape, origin: [f32; 3], direction: Vec3) -> Option<Met> {
        Ray::new(Vec3::from(origin), direction).meet(shape, &Place::from(&Pose::IDENTITY))
    }

    #[test]
    fn a_ray_meets_each_part_of_a_capsule() {
        let hit = |origin, direction| {
            let met = meet(&CAPSULE, origin, direction).expect("a hit");
            (met.distance, met.normal.expect("from outside"))
        };
        assert_eq!(hit([-3.0, 0.5, 0.0], Vec3::X), (2.5, Vec3::NEG_X));
        assert_eq!(hit([0.0, 4.0, 0.0], Vec3::NEG_Y), (2.5, Vec3::Y));
        assert_eq!(hit([0.0, -4.0, 0.0], Vec3::Y), (2.5, Vec3::NEG_Y));
        // Over the side and onto the round of the top.
        let (distance, normal) = hit([-3.0, 1.3, 0.0], Vec3::X);
        assert!((distance - 2.6).abs() < 1e-6 && normal.abs_diff_eq(Vec3::new(-0.8, 0.6, 0.0), 1e-6));
        assert!(meet(&CAPSULE, [-3.0, 1.6, 0.0], Vec3::X).is_none());
        assert!(meet(&CAPSULE, [-3.0, 0.0, 0.0], Vec3::NEG_X).is_none(), "behind it");
    }

    #[test]
    fn a_ray_from_inside_meets_it_at_once() {
        for shape in [CAPSULE, CUBE, Shape::Sphere { radius: 0.6 }] {
            let met = meet(&shape, [0.1, 0.2, 0.0], Vec3::X).expect("a hit");
            assert_eq!((met.distance, met.normal), (0.0, None), "{shape:?}");
        }
        let met = meet(&CUBE, [0.5, 0.0, 0.0], Vec3::X).expect("a hit");
        assert_eq!(met.inside, Some((1.5, 0.5)));
        // On the face it goes in through.
        let met = meet(&CUBE, [-1.0, 0.0, 0.0], Vec3::X).expect("a hit");
        assert_eq!((met.distance, met.normal, met.inside), (0.0, Some(Vec3::NEG_X), None));
    }

    #[test]
    fn a_ray_along_a_face_touches_the_box() {
        assert_eq!(meet(&CUBE, [-3.0, 1.0, 0.0], Vec3::X).map(|met| met.distance), Some(2.0));
        assert!(meet(&CUBE, [-3.0, 1.0f32.next_up(), 0.0], Vec3::X).is_none());
    }

    #[test]
    fn a_small_ball_two_kilometres_off_is_met_where_it_is() {
        let direction = Vec3::new(0.6, 0.0, 0.8);
        let place = Place::from(&Pose::new(Vec3::new(1_200.0, 0.0, 1_600.0), Quat::IDENTITY));
        let met =
            Ray::new(Vec3::ZERO, direction).meet(&Shape::Sphere { radius: 0.02 }, &place).expect("a hit");
        assert!((f64::from(met.distance) - 1_999.98).abs() < 2e-4, "{met:?}");
    }
}
