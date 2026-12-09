//! Local fog volumes (M6 V2): mist a zone places in a valley, a cave's haze or a marsh's low fog, a density
//! inside a shape, added to the frame's fog along each view ray. The world places them by the zone's one shape
//! (m6-plan §3, "One volume shape") and chooses a frame's nearest; this is the plain value the renderer draws
//! and the CPU reference of how `fog_volume_depth` in its `frame.wgsl` integrates one ([`FogVolume::depth`]).
//!
//! A ray's path through a volume is found analytically in the volume's own frame, where it is the unit sphere
//! (an ellipsoid, a sphere among them) or the unit cube (a box): its entry and exit, clipped to the eye and the
//! surface. Along that path the density thins with height as the height layer's does,
//! `density × exp(−falloff × (y − centre.y))`, integrated in closed form. The edge softens by how deep the path
//! runs: the inset of its middle from the shape's surface in metres, over `edge`, so a ray grazing the shape takes
//! a share of its depth and a ray through its heart all of it. A box's inset is exact, its middle's least distance
//! to a face, each axis in its own metres; an ellipsoid's is its depth in the unit sphere times its least extent,
//! which is never more than its distance to the surface (exact for a sphere), so a flat ellipsoid's edge softens
//! a little deeper than `edge` toward its long ends. A zone refuses an edge wider than its shape's least extent,
//! so a volume's heart always takes its whole density. That is continuous as
//! the eye or the surface crosses the shape, so a volume never pops as the camera walks into it.

use std::cmp::Ordering;

use glam::Vec3;

use super::{MAX_EXPONENT, series_ratio};

/// A local fog volume: where it is, how dense, what colour, how it thins with height and how soft its edge is.
/// The default is a unit sphere at the origin with no density.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct FogVolume {
    /// Its centre in world space, metres.
    pub center: Vec3,
    pub shape: FogVolumeShape,
    /// Radians about +Y, counterclockwise seen from above (+X toward −Z), as a zone's placements turn.
    pub yaw: f32,
    /// Extinction per metre at the centre's height: 0 is clear. The world folds the weather's fog density and its
    /// own fade into it.
    pub density: f32,
    /// Linear RGB, or `None` for the height layer's colour ([`HeightFog::color`](super::HeightFog::color)).
    pub color: Option<Vec3>,
    /// How fast it thins with height above its centre, per metre (thickening below it): 0 keeps `density`
    /// throughout.
    pub falloff: f32,
    /// Metres over which its edge softens, inward from its surface (the module docs say how deep is measured): 0 is
    /// a hard edge.
    pub edge: f32,
}

/// A [`FogVolume`]'s shape about its centre, in its own frame (its yaw turns it).
#[derive(Clone, Copy, Debug, PartialEq)]
pub enum FogVolumeShape {
    /// Half-axes along its own X, Y and Z: a sphere has three equal.
    Ellipsoid {
        radii: Vec3,
    },
    Box {
        half_extents: Vec3,
    },
}

impl Default for FogVolume {
    fn default() -> Self {
        Self {
            center: Vec3::ZERO,
            shape: FogVolumeShape::Ellipsoid { radii: Vec3::ONE },
            yaw: 0.0,
            density: 0.0,
            color: None,
            falloff: 0.0,
            edge: 0.0,
        }
    }
}

/// The least extent a volume measures by, so its frame stays finite.
const MIN_EXTENT: f32 = 1e-3;

/// A ray's direction component under this, in the volume's frame, is this in the box's slab test, so a ray
/// along a face divides by no zero (`fog_volume_depth`'s too).
const LEAST_COMPONENT: f32 = 1e-30;

impl FogVolumeShape {
    /// Its extents: the radii or the half-extents.
    pub fn extents(&self) -> Vec3 {
        match *self {
            Self::Ellipsoid { radii } => radii,
            Self::Box { half_extents } => half_extents,
        }
    }

    /// Whether it's a box.
    pub fn is_box(&self) -> bool {
        matches!(self, Self::Box { .. })
    }
}

impl FogVolume {
    /// The values made safe as the renderer makes them for the GPU: a density, falloff or edge that's negative or
    /// not finite is 0, extents under a millimetre (`MIN_EXTENT`) or not finite are that, a colour's bad
    /// components 0, and a centre or yaw that isn't finite leaves the volume clear.
    pub fn sanitized(&self) -> Self {
        let amount = |value: f32| if value.is_finite() { value.max(0.0) } else { 0.0 };
        let extent = |value: f32| if value.is_finite() { value.max(MIN_EXTENT) } else { MIN_EXTENT };
        let extents = Vec3::from_array(self.shape.extents().to_array().map(extent));
        let shape = match self.shape {
            FogVolumeShape::Ellipsoid { .. } => FogVolumeShape::Ellipsoid { radii: extents },
            FogVolumeShape::Box { .. } => FogVolumeShape::Box { half_extents: extents },
        };
        let placed = self.center.is_finite() && self.yaw.is_finite();
        Self {
            center: if placed { self.center } else { Vec3::ZERO },
            shape,
            yaw: if placed { self.yaw } else { 0.0 },
            density: if placed { amount(self.density) } else { 0.0 },
            color: self.color.map(|color| Vec3::from_array(color.to_array().map(amount))),
            falloff: amount(self.falloff),
            edge: amount(self.edge),
        }
    }

    /// Its optical depth over the ray from `eye` along the unit vector `direction` to what lies `distance` metres
    /// along it, as `fog_volume_depth` in the renderer's `frame.wgsl` takes it.
    /// These values should be [`Self::sanitized`].
    pub fn depth(&self, eye: Vec3, direction: Vec3, distance: f32) -> f32 {
        let (sin, cos) = self.yaw.sin_cos();
        // Into the volume's own frame: turned back by its yaw, then scaled to the unit shape.
        let turn = |v: Vec3| Vec3::new(cos * v.x - sin * v.z, v.y, sin * v.x + cos * v.z);
        let extents = self.shape.extents();
        let origin = turn(eye - self.center) / extents;
        let step = turn(direction) / extents;
        let (enter, exit) =
            if self.shape.is_box() { through_cube(origin, step) } else { through_sphere(origin, step) };
        let (from, to) = (enter.max(0.0), exit.min(distance));
        if to.partial_cmp(&from) != Some(Ordering::Greater) {
            return 0.0;
        }
        let length = to - from;
        // How deep the path's middle lies, in metres (the module docs), over the edge's width.
        let middle = origin + step * (0.5 * (from + to));
        let inset = if self.shape.is_box() {
            ((Vec3::ONE - middle.abs()) * extents).min_element()
        } else {
            (1.0 - middle.length()) * extents.min_element()
        };
        let soft = if self.edge > 0.0 { (inset / self.edge).clamp(0.0, 1.0) } else { 1.0 };
        // density × ∫ exp(−k (y − centre.y)) over the path, from its entry's height.
        let entry = eye.y + direction.y * from - self.center.y;
        let start = (-self.falloff * entry).min(MAX_EXPONENT).exp();
        let ratio = series_ratio(self.falloff * direction.y * length);
        self.density * soft * start * length * ratio
    }
}

/// Where the ray `origin + t × step` enters and leaves the unit sphere, or an empty span.
fn through_sphere(origin: Vec3, step: Vec3) -> (f32, f32) {
    let a = step.dot(step);
    let b = origin.dot(step);
    let c = origin.dot(origin) - 1.0;
    let discriminant = b * b - a * c;
    if discriminant.partial_cmp(&0.0) != Some(Ordering::Greater)
        || a.partial_cmp(&0.0) != Some(Ordering::Greater)
    {
        return (0.0, 0.0);
    }
    let root = discriminant.sqrt();
    ((-b - root) / a, (-b + root) / a)
}

/// Where the ray `origin + t × step` enters and leaves the cube from −1 to 1, or an empty span.
fn through_cube(origin: Vec3, step: Vec3) -> (f32, f32) {
    let step = Vec3::from_array(
        step.to_array().map(|value| if value.abs() < LEAST_COMPONENT { LEAST_COMPONENT } else { value }),
    );
    let low = (Vec3::NEG_ONE - origin) / step;
    let high = (Vec3::ONE - origin) / step;
    (low.min(high).max_element(), low.max(high).min_element())
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::fog::{Fog, FogRay, HeightFog};

    const HORIZON: Vec3 = Vec3::new(0.6, 0.75, 0.95);

    fn mist(shape: FogVolumeShape, yaw: f32) -> FogVolume {
        FogVolume { center: Vec3::new(2.0, 1.0, -3.0), shape, yaw, density: 0.2, ..FogVolume::default() }
    }

    /// The volume's depth along a ray by the midpoint rule, from its density at each point inside.
    fn numeric_depth(volume: &FogVolume, eye: Vec3, direction: Vec3, distance: f32) -> f64 {
        const STEPS: u32 = 200_000;
        let dt = f64::from(distance) / f64::from(STEPS);
        let (sin, cos) = volume.yaw.sin_cos();
        let extents = volume.shape.extents();
        (0..STEPS)
            .map(|step| {
                let point = eye + direction * ((f64::from(step) + 0.5) * dt) as f32;
                let v = point - volume.center;
                let local = Vec3::new(cos * v.x - sin * v.z, v.y, sin * v.x + cos * v.z) / extents;
                let inside = if volume.shape.is_box() {
                    local.abs().max_element() <= 1.0
                } else {
                    local.length() <= 1.0
                };
                let density = f64::from(volume.density)
                    * (-f64::from(volume.falloff) * f64::from(point.y - volume.center.y)).exp();
                if inside { density * dt } else { 0.0 }
            })
            .sum()
    }

    #[test]
    fn a_hard_volume_is_its_exact_integral_inside_outside_and_across_it() {
        let shapes = [
            FogVolumeShape::Ellipsoid { radii: Vec3::splat(4.0) },
            FogVolumeShape::Ellipsoid { radii: Vec3::new(6.0, 2.0, 3.0) },
            FogVolumeShape::Box { half_extents: Vec3::new(5.0, 2.5, 3.0) },
        ];
        for shape in shapes {
            for (yaw, falloff) in [(0.0, 0.0), (0.6, 0.4), (-1.1, 0.15)] {
                let volume = FogVolume { falloff, ..mist(shape, yaw) };
                let cases = [
                    // From inside: out each way, and to a surface inside.
                    (volume.center, Vec3::X, 30.0),
                    (volume.center + Vec3::new(0.5, -0.4, 0.2), Vec3::new(0.3, 0.5, -0.8).normalize(), 1.5),
                    // From outside: straight through, to a surface inside, and missing it.
                    (Vec3::new(-20.0, 1.5, -2.0), Vec3::X, 60.0),
                    (Vec3::new(-20.0, 1.5, -2.0), Vec3::X, 21.0),
                    (Vec3::new(2.0, 12.0, -3.0), Vec3::new(0.1, -1.0, 0.05).normalize(), 30.0),
                    (Vec3::new(-20.0, 30.0, -2.0), Vec3::X, 60.0),
                ];
                for (eye, direction, distance) in cases {
                    let found = f64::from(volume.depth(eye, direction, distance));
                    let exact = numeric_depth(&volume, eye, direction, distance);
                    assert!(
                        (found - exact).abs() <= 2e-4 * exact.max(1.0),
                        "{shape:?} turned {yaw} with falloff {falloff}, eye {eye} along {direction} for \
                         {distance} m: {found} against {exact}"
                    );
                }
            }
        }
    }

    #[test]
    fn a_soft_edge_thins_a_grazing_ray_and_keeps_the_heart() {
        let shape = FogVolumeShape::Ellipsoid { radii: Vec3::splat(10.0) };
        let hard = FogVolume { center: Vec3::ZERO, ..mist(shape, 0.0) };
        let soft = FogVolume { edge: 4.0, ..hard };
        let eye = Vec3::new(-30.0, 0.0, 0.0);
        let through = |volume: &FogVolume, offset: f32| volume.depth(eye + Vec3::Z * offset, Vec3::X, 100.0);
        assert_eq!(through(&soft, 0.0), through(&hard, 0.0), "through the heart, all of it");
        assert_eq!(through(&soft, 5.0), through(&hard, 5.0), "past the edge's width, all of it");
        let grazing = through(&soft, 9.0);
        assert!(
            grazing > 0.0 && grazing < 0.5 * through(&hard, 9.0),
            "a grazing ray takes a share: {grazing}"
        );
        // Walking the eye into the volume changes its depth by little, from either side of its surface.
        let at = |x: f32| soft.depth(Vec3::new(x, 0.0, 0.0), Vec3::X, 100.0);
        assert!((at(-10.0 - 1e-3) - at(-10.0 + 1e-3)).abs() < 1e-3);
    }

    /// A box's edge is in metres along each axis: a ray along its long side, 2 m in from its end face, takes half of
    /// a 4 m edge, however thin the box is across; one 4 m or more in from every face takes it all.
    #[test]
    fn a_box_s_edge_is_metres_from_its_nearest_face() {
        let shape = FogVolumeShape::Box { half_extents: Vec3::new(20.0, 5.0, 10.0) };
        let hard = FogVolume { center: Vec3::ZERO, ..mist(shape, 0.0) };
        let soft = FogVolume { edge: 4.0, ..hard };
        let along = |volume: &FogVolume, x: f32| volume.depth(Vec3::new(x, 0.0, -30.0), Vec3::Z, 100.0);
        let ratio = along(&soft, 18.0) / along(&hard, 18.0);
        assert!((ratio - 0.5).abs() < 1e-5, "2 m in of 4: {ratio}");
        assert_eq!(
            along(&soft, 15.0),
            along(&hard, 15.0),
            "5 m in from the end, 5 m from the top: all of it"
        );
        // An ellipsoid's is no deeper than its surface: through a sphere's heart, all of it.
        let ball =
            FogVolume { edge: 4.0, ..mist(FogVolumeShape::Ellipsoid { radii: Vec3::splat(4.0) }, 0.0) };
        let through = ball.depth(ball.center - Vec3::X * 10.0, Vec3::X, 100.0);
        assert_eq!(
            through,
            FogVolume { edge: 0.0, ..ball }.depth(ball.center - Vec3::X * 10.0, Vec3::X, 100.0)
        );
    }

    #[test]
    fn rays_through_volumes_add_their_depth_and_mix_their_colour() {
        let fog = Fog {
            height: HeightFog { color: Vec3::new(0.8, 0.8, 0.9), ..HeightFog::default() },
            ..Fog::default()
        };
        let tinted = FogVolume {
            color: Some(Vec3::new(0.2, 0.6, 0.3)),
            ..mist(FogVolumeShape::Ellipsoid { radii: Vec3::splat(4.0) }, 0.0)
        };
        let eye = Vec3::new(-20.0, 1.0, -3.0);
        let key = Vec3::Y;
        // Without volumes it's the layers' ray, which without density is clear.
        assert_eq!(fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), &[]), FogRay::CLEAR);
        let ray = fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), &[tinted]);
        let depth = tinted.depth(eye, Vec3::X, 50.0);
        assert!((ray.transmittance - (-depth).exp()).abs() < 1e-6 && depth > 1.0, "{depth}");
        // The volume's colour, leaning a little to the horizon's where the layers have none.
        assert!((ray.light - Vec3::new(0.2, 0.6, 0.3)).abs().max_element() < 1e-3, "{}", ray.light);
        // A volume with no colour of its own takes the height layer's.
        let plain = FogVolume { color: None, ..tinted };
        let ray = fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), &[plain]);
        assert!((ray.light - fog.height.color).abs().max_element() < 1e-3, "{}", ray.light);
        // Characters take their share of it, and none of it at 0.
        let half = fog.ray_through(eye, Vec3::X, 50.0, 0.5, (HORIZON, key), &[tinted]);
        assert!((half.transmittance - (-0.5 * depth).exp()).abs() < 1e-6);
        assert_eq!(fog.ray_through(eye, Vec3::X, 50.0, 0.0, (HORIZON, key), &[tinted]), FogRay::CLEAR);
        // A ray that misses it is as clear as the frame.
        let missed = fog.ray_through(eye, Vec3::Z, 50.0, 1.0, (HORIZON, key), &[tinted]);
        assert_eq!(missed.transmittance, 1.0);
    }

    #[test]
    fn bad_values_leave_a_volume_clear_or_safe() {
        let volume =
            FogVolume { center: Vec3::new(f32::NAN, 0.0, 0.0), density: 1.0, ..FogVolume::default() };
        assert_eq!(volume.sanitized().depth(Vec3::new(-5.0, 0.0, 0.0), Vec3::X, 10.0), 0.0);
        let wild = FogVolume {
            shape: FogVolumeShape::Box { half_extents: Vec3::new(0.0, f32::INFINITY, -1.0) },
            density: f32::INFINITY,
            falloff: -3.0,
            edge: f32::NAN,
            color: Some(Vec3::new(-1.0, f32::NAN, 0.5)),
            ..FogVolume::default()
        }
        .sanitized();
        assert_eq!(wild.density, 0.0);
        assert_eq!((wild.falloff, wild.edge, wild.color), (0.0, 0.0, Some(Vec3::new(0.0, 0.0, 0.5))));
        assert!(wild.shape.extents().min_element() >= MIN_EXTENT);
        // Along a face of a box, and straight down through a sphere from far above, stays finite.
        let boxed = FogVolume { density: 1.0, ..mist(FogVolumeShape::Box { half_extents: Vec3::ONE }, 0.0) };
        let along = boxed.depth(Vec3::new(-5.0, 1.5, -3.0), Vec3::X, 20.0);
        assert!(along.is_finite() && along > 0.0, "{along}");
        let sphere = FogVolume {
            density: 1.0,
            falloff: 5.0,
            ..mist(FogVolumeShape::Ellipsoid { radii: Vec3::ONE }, 0.0)
        };
        let down = sphere.depth(Vec3::new(2.0, 1.0e6, -3.0), Vec3::NEG_Y, 2.0e6);
        assert!(down.is_finite(), "{down}");
    }
}
