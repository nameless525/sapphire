//! How far a point is from a capsule with a radius at each end, and from the line in the middle of one.

use sapphire_math::Vec3;
use sapphire_math::glam::DVec3;

use crate::profile::BodyProxy;

/// A capsule with a radius at each end: the hull of its two spheres.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct Capsule {
    pub a: DVec3,
    pub b: DVec3,
    pub radius_a: f64,
    pub radius_b: f64,
}

impl Capsule {
    /// How far `point` is outside, below zero inside.
    #[inline]
    #[must_use]
    pub fn distance(&self, point: DVec3) -> f64 {
        let axis = self.b - self.a;
        let length = axis.length_squared();
        let taper = self.radius_a - self.radius_b;
        let slant = length - taper * taper;
        // One end's sphere holds the other's.
        if slant <= 1e-12 {
            let from = |end: DVec3, radius: f64| (point - end).length() - radius;
            return from(self.a, self.radius_a).min(from(self.b, self.radius_b));
        }
        let from = point - self.a;
        let y = from.dot(axis);
        let z = y - length;
        let x2 = (from * length - axis * y).length_squared();
        let (y2, z2) = (y * y * length, z * z * length);
        let k = taper.signum() * taper * taper * x2;
        if z.signum() * slant * z2 > k {
            (x2 + z2).sqrt() / length - self.radius_b
        } else if y.signum() * slant * y2 < k {
            (x2 + y2).sqrt() / length - self.radius_a
        } else {
            ((x2 * slant / length).sqrt() + y * taper) / length - self.radius_a
        }
    }

    /// How thick it is `share` of the way along.
    #[inline]
    #[must_use]
    pub fn radius(&self, share: f64) -> f64 {
        self.radius_a + (self.radius_b - self.radius_a) * share
    }
}

impl BodyProxy {
    /// Its capsule, in its segment's frame.
    #[must_use]
    pub fn capsule(&self) -> Capsule {
        Capsule {
            a: Vec3::from(self.a).as_dvec3(),
            b: Vec3::from(self.b).as_dvec3(),
            radius_a: self.radius_a.into(),
            radius_b: self.radius_b.into(),
        }
    }

    /// How far `point`, in its segment's frame, is outside it, below zero inside.
    #[must_use]
    pub fn distance(&self, point: Vec3) -> f32 {
        self.capsule().distance(point.as_dvec3()) as f32
    }
}

/// How far `point` is from the line between `a` and `b`, which ends at both.
#[inline]
#[must_use]
pub fn line_distance(point: DVec3, a: DVec3, b: DVec3) -> f64 {
    (point - (a + (b - a) * line_share(point, a, b))).length()
}

/// Where on the line between `a` and `b` the point nearest `point` is: 0 at `a`, 1 at `b`.
#[inline]
#[must_use]
pub fn line_share(point: DVec3, a: DVec3, b: DVec3) -> f64 {
    let axis = b - a;
    let length = axis.length_squared();
    if length > 0.0 { ((point - a).dot(axis) / length).clamp(0.0, 1.0) } else { 0.0 }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::id::ProxyId;

    #[test]
    fn a_capsules_distance_is_to_the_hull_of_its_balls() {
        let capsule = Capsule { a: DVec3::ZERO, b: DVec3::new(0.0, 0.3, 0.0), radius_a: 0.1, radius_b: 0.05 };
        // The hull is every ball between the two, so the distance is the least of theirs.
        for x in -4..=4 {
            for y in -4..=8 {
                let point = DVec3::new(f64::from(x) * 0.05, f64::from(y) * 0.05, 0.02);
                let least = (0..=20_000)
                    .map(|step| {
                        let share = f64::from(step) / 20_000.0;
                        (point - capsule.a.lerp(capsule.b, share)).length() - capsule.radius(share)
                    })
                    .fold(f64::INFINITY, f64::min);
                assert!((capsule.distance(point) - least).abs() < 1e-6, "{point}");
            }
        }
        let swallowed = Capsule { b: DVec3::new(0.0, 0.02, 0.0), ..capsule };
        assert!((swallowed.distance(DVec3::new(0.0, 0.5, 0.0)) - 0.4).abs() < 1e-12);
    }

    #[test]
    fn a_proxys_distance_is_its_capsules() {
        let id = ProxyId::LeftShin;
        let (a, b) = ([0.0; 3], [0.0, -0.4, 0.0]);
        let proxy = BodyProxy { id, segment: id.segment(), a, b, radius_a: 0.06, radius_b: 0.04 };
        // In front of the ankle's ball, inside the knee's and past the foot's end.
        for (point, away) in [([0.0, -0.42, 0.2], 0.161), ([0.0, 0.01, 0.0], -0.05), ([0.0, -0.5, 0.0], 0.06)]
        {
            let found = proxy.distance(point.into());
            assert!((found - away).abs() < 1e-3, "{point:?}: {found}");
        }
    }
}
