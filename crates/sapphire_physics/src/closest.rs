//! Where a segment comes nearest to a triangle, in `f64`. A segment may be one point twice.

use glam::DVec3;

/// A point of a segment and one of what it's measured to.
#[derive(Clone, Copy, Debug)]
pub(crate) struct Closest {
    pub(crate) axis: DVec3,
    pub(crate) other: DVec3,
}

impl Closest {
    pub(crate) fn distance_squared(self) -> f64 {
        self.axis.distance_squared(self.other)
    }

    fn take(&mut self, axis: DVec3, other: DVec3) {
        let candidate = Self { axis, other };
        if candidate.distance_squared() < self.distance_squared() {
            *self = candidate;
        }
    }

    /// The nearest points inside both segments, if that's where they are. Near parallel the place along each is
    /// rough, but each is still on its segment, so it only ever loses to an end.
    fn take_crossing(&mut self, [p, q]: [DVec3; 2], [a, b]: [DVec3; 2]) {
        let (direction, edge_direction) = (q - p, b - a);
        let cross = direction.cross(edge_direction);
        let cross_squared = cross.length_squared();
        if cross_squared != 0.0 {
            let offset = a - p;
            let on_axis = offset.cross(edge_direction).dot(cross) / cross_squared;
            let on_edge = offset.cross(direction).dot(cross) / cross_squared;
            if (0.0..=1.0).contains(&on_axis) && (0.0..=1.0).contains(&on_edge) {
                self.take(p + direction * on_axis, a + edge_direction * on_edge);
            }
        }
    }
}

pub(crate) fn project_to_segment(point: DVec3, [a, b]: [DVec3; 2]) -> DVec3 {
    let direction = b - a;
    let length_squared = direction.length_squared();
    if length_squared == 0.0 {
        a
    } else {
        a + direction * ((point - a).dot(direction) / length_squared).clamp(0.0, 1.0)
    }
}

fn face_point(point: DVec3, [a, b, c]: [DVec3; 3], normal: DVec3) -> Option<DVec3> {
    let edges = [[b, c], [c, a], [a, b]];
    let weights = edges.map(|[a, b]| (b - a).cross(point - a).dot(normal));
    let sum = weights.iter().sum::<f64>();
    if weights.into_iter().any(|weight| weight < 0.0) || sum <= 0.0 {
        return None;
    }
    // Reconstruct an actual triangle point from nonnegative barycentric weights.
    Some(a + (b - a) * (weights[1] / sum) + (c - a) * (weights[2] / sum))
}

pub(crate) fn segment_to_triangle(axis: [DVec3; 2], triangle @ [a, b, c]: [DVec3; 3]) -> Closest {
    let edges = [[a, b], [b, c], [c, a]];
    let normal = (b - a).cross(c - a);
    let normal_squared = normal.length_squared();
    let [p, q] = axis;
    let direction = q - p;
    let signed = axis.map(|point| (point - a).dot(normal));
    let crossing = signed[0] - signed[1];
    if crossing != 0.0 {
        let fraction = signed[0] / crossing;
        if (0.0..=1.0).contains(&fraction) {
            let point = p + direction * fraction;
            if let Some(other) = face_point(point, triangle, normal) {
                return Closest { axis: point, other };
            }
        }
    }

    let mut result = Closest { axis: p, other: a };
    for (point, signed) in axis.into_iter().zip(signed) {
        let projected = point - normal * (signed / normal_squared);
        if let Some(other) = face_point(projected, triangle, normal) {
            result.take(point, other);
        }
    }
    for edge @ [a, b] in edges {
        result.take(p, project_to_segment(p, edge));
        result.take(q, project_to_segment(q, edge));
        result.take(project_to_segment(a, axis), a);
        result.take(project_to_segment(b, axis), b);
        result.take_crossing(axis, edge);
    }
    result
}

#[cfg(test)]
mod tests {
    use super::*;

    /// Against the least of many samples, which can only be a little longer.
    #[test]
    fn nothing_on_the_segment_is_nearer() {
        let mut state = 0x9e37_79b9_7f4a_7c15_u64;
        let mut point = |size: f64| {
            DVec3::from_array(std::array::from_fn(|_| {
                state ^= state << 13;
                state ^= state >> 7;
                state ^= state << 17;
                ((state >> 11) as f64 / (1_u64 << 53) as f64 - 0.5) * size
            }))
        };
        for case in 0..4_000 {
            let size = [0.5, 3.0, 40.0][case % 3];
            let axis = [point(size), point(size)];
            let axis = if case % 7 == 0 { [axis[0]; 2] } else { axis };
            let corners = [point(3.0), point(3.0), point(3.0)];
            let nearest = |to: &dyn Fn(DVec3) -> DVec3| {
                (0..=2_000)
                    .map(|step| axis[0].lerp(axis[1], f64::from(step) / 2_000.0))
                    .map(|on| on.distance(to(on)))
                    .fold(f64::MAX, f64::min)
            };
            let step = axis[0].distance(axis[1]) / 2_000.0;
            let check = |what: &str, found: Closest, sampled: f64| {
                let distance = found.distance_squared().sqrt();
                assert!(distance <= sampled + 1e-9, "case {case}, {what}: {distance} is over {sampled}");
                assert!(
                    distance >= sampled - step - 1e-9,
                    "case {case}, {what}: {distance} is under {sampled}"
                );
            };
            check(
                "a triangle",
                segment_to_triangle(axis, corners),
                nearest(&|on| segment_to_triangle([on; 2], corners).other),
            );
        }
    }
}
