//! Local fog volumes (M6 V2): mist a zone places in a valley, a cave's haze or a marsh's low fog, a density
//! inside a shape, added to the frame's fog along each view ray. The world places them by the zone's one shape
//! (m6-plan §3, "One volume shape") and chooses a frame's nearest; this is the plain value the renderer draws
//! and the CPU reference of how `fog_volume_path` in its `frame.wgsl` integrates one ([`FogVolume::depth`]).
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
//!
//! **Darkness** (M6 V3): a volume's [`FogVolume::darkness`], from 0 to 1, takes the light out of what its fog
//! shows. Its depth still hides what lies behind it, but it scatters that share less light toward the camera: at
//! 1 it is black fog, so a cave's air thickens to black with distance. Lights lift it ([`FogLift`]): each a sphere
//! of lit radius about a light, inside which the darkness eases away, by `1 − d²/r²` at `d` metres from the
//! light's centre, integrated along the ray's path through the volume in closed form ([`FogLift::along`]). The
//! path's lifted share is that integral summed over the lifts and over the path's length, held to 1, and its
//! darkness is `darkness × (1 − share)`: a ray through a lantern's circle out to a wall beyond it is lit near and
//! dark far. The share is the path's alone, not each point's, so the lit and the dark mix by their lengths along
//! it, as the layers' colours mix by their depths. **An approximation, on purpose:** lifts that overlap count the
//! stretch they share twice, and the share is held to 1 over the whole path rather than at each point, so two
//! torches side by side lift about twice one's share, including dark stretches neither reaches. It costs one
//! closed form a lift, with no sort or per-point clamp; anything that needs each point's own lift (a froxel's light,
//! V14a) takes the largest of the lifts' `1 − d²/r²` there, or their sum held to 1, never the nearest lift's.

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
    /// How much of the light its fog scatters is taken out, 0 to 1 (M6 V3, the module docs' "Darkness"): 0 is
    /// ordinary fog, 1 black fog that lights lift ([`FogLift`]).
    pub darkness: f32,
}

/// A light's lit circle as darkness sees it (M6 V3, the module docs' "Darkness"): a sphere about the light inside
/// which a dark volume's darkness eases away, all of it at the centre and none at `radius`. A presentation value,
/// not the light's range: the world sets it.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FogLift {
    /// Its centre in world space, metres.
    pub position: Vec3,
    /// Metres from its centre to where it lifts nothing.
    pub radius: f32,
}

impl FogLift {
    /// The values made safe as the renderer makes them for the GPU: a radius that's negative or not finite is 0, and
    /// a position that isn't finite lifts nothing.
    #[must_use]
    pub fn sanitized(&self) -> Self {
        let placed = self.position.is_finite() && self.radius.is_finite();
        Self {
            position: if placed { self.position } else { Vec3::ZERO },
            radius: if placed { self.radius.max(0.0) } else { 0.0 },
        }
    }

    /// `∫ (1 − d²/r²) dt` over the stretch from `from` to `to` metres along the ray from `eye` along the unit vector
    /// `direction`, `d` the distance from its centre and `r` its radius, where `d < r`: metres of the stretch it
    /// lifts, each by how near its centre it passes, as `fog_unlit` in the renderer's `frame.wgsl` takes it. These
    /// values should be [`Self::sanitized`].
    #[must_use]
    pub fn along(&self, eye: Vec3, direction: Vec3, (from, to): (f32, f32)) -> f32 {
        let r2 = self.radius * self.radius;
        let offset = eye - self.position;
        // The ray's nearest approach, `t₀` along it, and its distance squared from the centre there.
        let nearest = -offset.dot(direction);
        let across = (offset + direction * nearest).length_squared();
        let room = r2 - across;
        if room.partial_cmp(&0.0) != Some(Ordering::Greater) {
            return 0.0;
        }
        let half = room.sqrt();
        // The chord's ends, about the nearest approach, clipped to the stretch.
        let low = (from - nearest).max(-half);
        let high = (to - nearest).min(half);
        if high.partial_cmp(&low) != Some(Ordering::Greater) {
            return 0.0;
        }
        // ∫ (1 − (across + u²)/r²) du from low to high.
        (high - low) * (1.0 - across / r2) - (high * high * high - low * low * low) / (3.0 * r2)
    }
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
            darkness: 0.0,
        }
    }
}

/// The least extent a volume measures by, so its frame stays finite.
const MIN_EXTENT: f32 = 1e-3;

/// A ray's direction component under this, in the volume's frame, is this in the box's slab test, so a ray
/// along a face divides by no zero (`fog_volume_path`'s too).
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
    /// not finite is 0, a darkness held to 0..=1 (0 where it isn't finite), extents under a millimetre (`MIN_EXTENT`) or not finite are that, a colour's bad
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
            darkness: amount(self.darkness).min(1.0),
        }
    }

    /// Its optical depth over the ray from `eye` along the unit vector `direction` to what lies `distance` metres
    /// along it, as `fog_volume_path` in the renderer's `frame.wgsl` takes it.
    /// These values should be [`Self::sanitized`].
    pub fn depth(&self, eye: Vec3, direction: Vec3, distance: f32) -> f32 {
        self.path(eye, direction, distance).map_or(0.0, |path| path.depth)
    }

    /// The ray's path through it, as [`Self::depth`] takes it: where it enters and leaves, in metres along the ray,
    /// and its depth over that; `None` where the ray misses it.
    pub(super) fn path(&self, eye: Vec3, direction: Vec3, distance: f32) -> Option<Path> {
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
            return None;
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
        Some(Path { from, to, depth: self.density * soft * start * length * ratio })
    }

    /// The share of the light its fog scatters along the ray's path from `from` to `to` that darkness takes out:
    /// its darkness less what `lifts` lift of it (the module docs' "Darkness"). These values should be
    /// [`Self::sanitized`]; the lifts are made so.
    pub(super) fn unlit(&self, eye: Vec3, direction: Vec3, (from, to): (f32, f32), lifts: &[FogLift]) -> f32 {
        let lifted: f32 = lifts.iter().map(|lift| lift.sanitized().along(eye, direction, (from, to))).sum();
        let share = (lifted / (to - from).max(MIN_PATH)).clamp(0.0, 1.0);
        self.darkness * (1.0 - share)
    }
}

/// A ray's path through a volume ([`FogVolume::path`]).
#[derive(Clone, Copy, Debug, PartialEq)]
pub(super) struct Path {
    /// Metres along the ray where it enters, at least 0.
    pub from: f32,
    /// Where it leaves, at most the ray's distance.
    pub to: f32,
    /// Its optical depth over them.
    pub depth: f32,
}

/// The shortest path a lifted share is measured over, metres, so a grazing one divides by no zero
/// (`fog_unlit`'s too).
const MIN_PATH: f32 = 1e-6;

/// Where the ray `origin + t × step` enters and leaves the unit sphere, or an empty span.
fn through_sphere(origin: Vec3, step: Vec3) -> (f32, f32) {
    let a = step.dot(step);
    if a.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return (0.0, 0.0);
    }
    // Project first: a distant origin's squared length can lose the entire unit radius.
    let nearest = -origin.dot(step) / a;
    let room = 1.0 - (origin + step * nearest).length_squared();
    if room.partial_cmp(&0.0) != Some(Ordering::Greater) {
        return (0.0, 0.0);
    }
    let half = (room / a).sqrt();
    (nearest - half, nearest + half)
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
        assert_eq!(fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), (&[], &[])), FogRay::CLEAR);
        let ray = fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), (&[tinted], &[]));
        let depth = tinted.depth(eye, Vec3::X, 50.0);
        assert!((ray.transmittance - (-depth).exp()).abs() < 1e-6 && depth > 1.0, "{depth}");
        // The volume's colour, leaning a little to the horizon's where the layers have none.
        assert!((ray.light - Vec3::new(0.2, 0.6, 0.3)).abs().max_element() < 1e-3, "{}", ray.light);
        // A volume with no colour of its own takes the height layer's.
        let plain = FogVolume { color: None, ..tinted };
        let ray = fog.ray_through(eye, Vec3::X, 50.0, 1.0, (HORIZON, key), (&[plain], &[]));
        assert!((ray.light - fog.height.color).abs().max_element() < 1e-3, "{}", ray.light);
        // Characters take their share of it, and none of it at 0.
        let half = fog.ray_through(eye, Vec3::X, 50.0, 0.5, (HORIZON, key), (&[tinted], &[]));
        assert!((half.transmittance - (-0.5 * depth).exp()).abs() < 1e-6);
        assert_eq!(fog.ray_through(eye, Vec3::X, 50.0, 0.0, (HORIZON, key), (&[tinted], &[])), FogRay::CLEAR);
        // A ray that misses it is as clear as the frame.
        let missed = fog.ray_through(eye, Vec3::Z, 50.0, 1.0, (HORIZON, key), (&[tinted], &[]));
        assert_eq!(missed.transmittance, 1.0);
    }

    #[test]
    fn distant_volumes_and_lifts_keep_their_lateral_offset() {
        let lift = FogLift { position: Vec3::ZERO, radius: 2.0 };
        for distance in [10.0, 10_000.0] {
            for (offset, chord, light) in
                [(0.0, 2.0, 8.0 / 3.0), (0.5, 3.0_f32.sqrt(), 3.0_f32.sqrt()), (1.01, 0.0, 0.0)]
            {
                let eye = Vec3::new(offset, 0.0, -distance);
                let (enter, leave) = through_sphere(eye, Vec3::Z);
                assert!((leave - enter - chord).abs() < 0.001);
                let raised =
                    lift.along(Vec3::new(2.0 * offset, 0.0, -distance), Vec3::Z, (0.0, distance + 4.0));
                assert!((raised - light).abs() < 1e-5);
            }
            let volume = FogVolume {
                center: Vec3::ZERO,
                density: 1.0,
                ..mist(FogVolumeShape::Ellipsoid { radii: Vec3::new(2.0, 1.0, 0.5) }, 0.7)
            };
            assert!((volume.depth(Vec3::Y * distance, Vec3::NEG_Y, distance + 4.0) - 2.0).abs() < 0.001);
        }
    }

    #[test]
    fn a_lift_is_its_exact_integral_along_any_stretch() {
        let lift = FogLift { position: Vec3::new(1.0, 2.0, -1.0), radius: 6.0 };
        let numeric = |eye: Vec3, direction: Vec3, (from, to): (f32, f32)| -> f64 {
            const STEPS: u32 = 100_000;
            let dt = f64::from(to - from) / f64::from(STEPS);
            (0..STEPS)
                .map(|step| {
                    let at = eye + direction * (from + ((f64::from(step) + 0.5) * dt) as f32);
                    let d2 = f64::from(at.distance_squared(lift.position));
                    let r2 = f64::from(lift.radius * lift.radius);
                    if d2 < r2 { (1.0 - d2 / r2) * dt } else { 0.0 }
                })
                .sum()
        };
        let cases = [
            // From its centre out, through it from outside, a stretch inside it, grazing it and missing it.
            (lift.position, Vec3::X, (0.0, 20.0)),
            (Vec3::new(-20.0, 2.5, -1.0), Vec3::X, (0.0, 60.0)),
            (Vec3::new(-20.0, 2.5, -1.0), Vec3::X, (19.0, 23.5)),
            (Vec3::new(-20.0, 7.5, -1.0), Vec3::X, (0.0, 60.0)),
            (Vec3::new(-20.0, 9.0, -1.0), Vec3::X, (0.0, 60.0)),
            (Vec3::new(4.0, -10.0, 3.0), Vec3::new(-0.2, 1.0, -0.3).normalize(), (2.0, 30.0)),
        ];
        for (eye, direction, stretch) in cases {
            let found = f64::from(lift.along(eye, direction, stretch));
            let exact = numeric(eye, direction, stretch);
            assert!(
                (found - exact).abs() <= 1e-4 * exact.max(1.0),
                "{eye} along {direction}: {found} against {exact}"
            );
        }
        // Behind the eye, nothing.
        assert_eq!(lift.along(lift.position + Vec3::X * 10.0, Vec3::X, (0.0, 50.0)), 0.0);
    }

    #[test]
    fn darkness_takes_the_light_out_of_a_volume_and_lifts_give_it_back() {
        let fog = Fog {
            height: HeightFog { color: Vec3::new(0.8, 0.8, 0.9), density: 0.002, ..HeightFog::default() },
            sun_inscatter: Vec3::splat(0.5),
            ..Fog::default()
        };
        let cave = FogVolume {
            center: Vec3::ZERO,
            color: Some(Vec3::new(0.4, 0.42, 0.5)),
            ..mist(FogVolumeShape::Box { half_extents: Vec3::new(20.0, 4.0, 8.0) }, 0.0)
        };
        let dark = FogVolume { darkness: 1.0, ..cave };
        let (eye, key) = (Vec3::new(-15.0, 0.0, 0.0), Vec3::X);
        let ray = |volume: FogVolume, lifts: &[FogLift]| {
            fog.ray_through(eye, Vec3::X, 30.0, 1.0, (HORIZON, key), (&[volume], lifts))
        };
        let (plain, black) = (ray(cave, &[]), ray(dark, &[]));
        // As deep, so what lies behind is as hidden; but black where the volume's depth outweighs the layers'.
        assert_eq!(plain.transmittance, black.transmittance);
        assert!(
            black.light.max_element() < 0.05 * plain.light.max_element(),
            "{} {}",
            black.light,
            plain.light
        );
        assert!(black.sun.max_element() < 0.05 * plain.sun.max_element(), "{}", black.sun);
        // No darkness is V2's ray to the bit, however many lifts.
        let lantern = FogLift { position: eye, radius: 8.0 };
        assert_eq!(ray(cave, &[lantern]), plain);
        // A lantern at the eye lights the near stretch: brighter than black, darker than none.
        let lit = ray(dark, &[lantern]);
        assert!(lit.light.x > 2.0 * black.light.x && lit.light.x < plain.light.x, "{}", lit.light);
        // One that covers the whole path with room to spare gives nearly all of it back; held to all of it.
        let wide = FogLift { position: Vec3::new(0.0, 0.0, 0.0), radius: 500.0 };
        let back = ray(dark, &[wide, wide, wide]);
        assert!((back.light - plain.light).abs().max_element() < 1e-5, "{} {}", back.light, plain.light);
        // A lift that misses the path, or one with no radius, lifts nothing.
        let far = FogLift { position: Vec3::new(0.0, 50.0, 0.0), radius: 8.0 };
        assert_eq!(ray(dark, &[far, FogLift { radius: 0.0, ..lantern }]), black);
        // Bad values are held: darkness to 0..=1, a lift's radius to 0 or more.
        assert_eq!(FogVolume { darkness: 3.0, ..cave }.sanitized().darkness, 1.0);
        assert_eq!(FogVolume { darkness: f32::NAN, ..cave }.sanitized().darkness, 0.0);
        assert_eq!(FogLift { radius: f32::INFINITY, ..lantern }.sanitized().radius, 0.0);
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
