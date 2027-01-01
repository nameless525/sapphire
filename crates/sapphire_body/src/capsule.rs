//! How far a point or another capsule is from a capsule with a radius at each end, and a point from the line in the middle of
//! one.

use sapphire_math::Vec3;
use sapphire_math::glam::DVec3;

use crate::profile::BodyProxy;

/// How often [`Capsule::nearest`] halves the first capsule. What's left of a limb is under a hundredth of a millimetre, and
/// the gap is off by no more.
const HALVINGS: usize = 16;

/// Where two capsules are nearest each other, or deepest in each other.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct Nearest {
    /// How far apart their surfaces are there, in metres, and below zero how deep they're in each other.
    pub gap: f64,
    /// How far along each it is: 0 at `a`, 1 at `b`.
    pub shares: [f64; 2],
}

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

    /// Where it's nearest `other`, or deepest in it. Both are every ball between their ends', so that's where two of these are.
    #[must_use]
    pub fn nearest(&self, other: &Self) -> Nearest {
        let (axis, widens) = (self.b - self.a, self.radius_b - self.radius_a);
        // How far apart they are, by where on this one, has one low and no other: so it's on the side to which it falls.
        let [mut low, mut high] = [0.0, 1.0];
        for _ in 0..HALVINGS {
            let middle = 0.5 * (low + high);
            let from = self.a + axis * middle;
            let way = from - (other.a + (other.b - other.a) * other.ball_at(from));
            if way.dot(axis) > widens * way.length() { high = middle } else { low = middle }
        }
        // An end is an end, and not next to it.
        let share = if low == 0.0 {
            0.0
        } else if high == 1.0 {
            1.0
        } else {
            0.5 * (low + high)
        };
        let from = self.a + axis * share;
        let there = other.ball_at(from);
        let apart = (from - (other.a + (other.b - other.a) * there)).length();
        Nearest { gap: apart - self.radius(share) - other.radius(there), shares: [share, there] }
    }

    /// How far along the ball is whose surface is nearest `point`.
    fn ball_at(&self, point: DVec3) -> f64 {
        let (axis, widens) = (self.b - self.a, self.radius_b - self.radius_a);
        let squared = axis.length_squared();
        // One end's ball holds the other's.
        let slant = squared - widens * widens;
        if slant <= 1e-12 {
            return if widens > 0.0 { 1.0 } else { 0.0 };
        }
        let from = point - self.a;
        let along = from.dot(axis);
        let off = (from * squared - axis * along).length() / squared;
        ((along + widens * off * (squared / slant).sqrt()) / squared).clamp(0.0, 1.0)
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

    /// Limbs that cross, lie along each other, meet with their ends or are balls: as near as any two balls of theirs, at the
    /// place it says, and the same from the other's side.
    #[test]
    fn two_capsules_are_as_near_as_their_nearest_balls() {
        let limb = |a: [f64; 3], b: [f64; 3], radius_a, radius_b| Capsule {
            a: a.into(),
            b: b.into(),
            radius_a,
            radius_b,
        };
        let one = limb([0.0, 0.0, 0.0], [0.0, 0.4, 0.0], 0.09, 0.05);
        let others = [
            ("across", limb([-0.2, 0.15, 0.1], [0.2, 0.25, 0.1], 0.04, 0.03)),
            ("through", limb([-0.2, 0.2, 0.0], [0.2, 0.2, 0.0], 0.04, 0.03)),
            ("along", limb([0.12, 0.0, 0.0], [0.12, 0.4, 0.0], 0.05, 0.05)),
            ("askew", limb([0.1, -0.3, 0.2], [0.3, 0.1, -0.1], 0.06, 0.08)),
            ("past an end", limb([0.0, 0.55, 0.0], [0.1, 0.9, 0.0], 0.07, 0.03)),
            ("a ball", limb([0.07, 0.3, 0.0], [0.07, 0.3, 0.0], 0.05, 0.05)),
            ("a ball in a ball", limb([0.1, 0.1, 0.1], [0.1, 0.12, 0.1], 0.02, 0.06)),
        ];
        const STEPS: u32 = 400;
        for (name, other) in others {
            let share = |step: u32| f64::from(step) / f64::from(STEPS);
            let balls = |s: f64, t: f64| {
                let [p, q] = [one.a.lerp(one.b, s), other.a.lerp(other.b, t)];
                (p - q).length() - one.radius(s) - other.radius(t)
            };
            let least = (0..=STEPS)
                .flat_map(|s| (0..=STEPS).map(move |t| balls(share(s), share(t))))
                .fold(f64::INFINITY, f64::min);
            let Nearest { gap, shares: [s, t] } = one.nearest(&other);
            assert!((gap - least).abs() < 1e-5, "{name}: {gap}, and {least} by trying");
            assert!((balls(s, t) - gap).abs() < 1e-12, "{name}: it isn't {gap} at {s} and {t}");
            assert!((other.nearest(&one).gap - gap).abs() < 1e-5, "{name}: from the other's side");
        }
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
