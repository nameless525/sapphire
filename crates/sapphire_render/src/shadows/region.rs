//! Where a frame's receivers read the cascades, in light space (M6 S1g, [`CasterCulling::View`]; the `shadows` module
//! docs' "Casters culled to the receivers in view"): what the cascades drawn fresh cull their casters to, beside
//! their fits.
//!
//! - **The view:** every surface the main view shades lies in its frustum, and a receiver past the cascades' reach
//!   reads none of them (`cascades_cast` returns 1 there before any read, `cascade_visibility_once` weighs its read
//!   out to exactly 1). So whatever the main view's receivers read lies over the pyramid from the eye to the four
//!   corners of the frustum at the reach's depth, its sides padded for temporal AA's jitter: seen along the light,
//!   the convex hull of those five points.
//! - **The other readers,** each a disc of its own where it isn't inside the hull already: every character's sphere
//!   (its body's capsule and its instances' bounds, which planar reflections mirror whole though part of it may lie
//!   out of the frame) and every character entry's head probe (the face pass's samples). Insets, whose instances
//!   stand far from the world but read its maps, turn the culling off for their frames.
//! - **A caster** matters to a cascade only where its disc, grown by how far past a receiver a lookup reads
//!   ([`READ_TEXELS`] of the cascade's texels: the normal offset and the tent's footprint), meets the hull or a
//!   disc: every texel a receiver's tent reads it writes as the fit's cull would have, and every other texel no
//!   receiver reads.
//! - **A map kept** while it was culled holds what a later frame's region needs only while that region lies within
//!   its own ([`ReceiverRegion::within`]): past it, the shadow plan draws it again from the eye its casters were
//!   chosen from (the `shadows` module docs' "Kept maps").
//!
//! [`CasterCulling::View`]: super::CasterCulling::View

use glam::{Vec2, Vec3};

use super::fit::{Frustum, LightSpace};
use crate::CameraData;
use crate::bounds::Sphere;

/// How far past a receiver a cascade lookup reads, in the cascade's texels: the normal offset (`SHADOW_NORMAL_OFFSET`
/// plus half the tent where the light grazes, at most 3 texels on the desktops' 5 × 5 tent) and the tent's footprint
/// (texels within 4 of its center either way, so 4.5 texels to their far edges and 6.4 across a corner), with
/// room to spare for the shader's rounding.
pub(crate) const READ_TEXELS: f32 = 12.0;
/// How far the view's sides are moved out, as a share of its tangents: temporal AA's jitter (half a pixel at most,
/// under 1% of the tangent on a scene of 100 pixels) and the unjittered frustum's rounding, many times over.
const SIDE_PAD: f32 = 0.05;
/// How far past a kept map's region a later frame's may reach and still be read from it, in metres: the culling
/// grows every test by it, so a region within this of the one a map was culled to needs nothing the map lacks.
pub(crate) const KEEP_SLACK: f32 = 0.01;
/// The hull's corners: the eye and the four far corners.
const MAX_CORNERS: usize = 5;

/// The receivers of a frame's cascades in light space (see the module docs): the main view's hull and the other
/// readers' discs. Its vectors are reused, so a warm frame allocates nothing: its `Clone` is written by hand, so
/// `clone_from` (a culled map's copy of the region, every frame a fresh cascade is drawn) reuses the copy's discs
/// where a derived one would build them anew.
#[derive(Debug, Default, PartialEq)]
pub(crate) struct ReceiverRegion {
    /// The light space's x and y axes, which the hull and discs lie in.
    x: Vec3,
    y: Vec3,
    /// The hull's corners in light space's x and y, counter-clockwise; `len` of them.
    corners: [Vec2; MAX_CORNERS],
    len: usize,
    /// The other readers outside the hull: light space's x and y, and the radius.
    discs: Vec<Vec3>,
}

impl Clone for ReceiverRegion {
    fn clone(&self) -> Self {
        Self { x: self.x, y: self.y, corners: self.corners, len: self.len, discs: self.discs.clone() }
    }

    fn clone_from(&mut self, source: &Self) {
        // Every field by name, so a field added to the region breaks the build here as in `clone`, rather than leaving
        // a culled map's copy last frame's (`within` would then judge kept maps against it).
        let Self { x, y, corners, len, discs } = source;
        (self.x, self.y, self.corners, self.len) = (*x, *y, *corners, *len);
        self.discs.clone_from(discs);
    }
}

impl ReceiverRegion {
    /// The region of `camera`'s view out to `reach` metres, seen along `light`, with no other reader yet. False, and
    /// the region holds nothing, where the camera's frustum is degenerate, off its axis (a projection with a shear,
    /// which [`Frustum::of`] doesn't read and `CameraData` allows) or not a perspective one (an orthographic
    /// projection's frustum is a box, not the pyramid from the eye the hull is made of): such a frame culls by the
    /// fits alone.
    pub(crate) fn of_view(&mut self, camera: &CameraData, reach: f32, light: &LightSpace) -> bool {
        (self.x, self.y) = (light.x, light.y);
        self.len = 0;
        self.discs.clear();
        let proj = camera.proj;
        let perspective = proj.z_axis.w == -1.0 && proj.w_axis.w == 0.0;
        if proj.z_axis.x != 0.0 || proj.z_axis.y != 0.0 || !perspective {
            return false;
        }
        let frustum = Frustum::of(camera);
        let world_from_view = camera.view.inverse();
        let tangents = frustum.tangents * (1.0 + SIDE_PAD);
        let mut points = [Vec2::ZERO; MAX_CORNERS];
        points[0] = self.project(world_from_view.transform_point3(Vec3::ZERO));
        for (point, (sx, sy)) in
            points[1..].iter_mut().zip([(-1.0, -1.0), (1.0, -1.0), (1.0, 1.0), (-1.0, 1.0)])
        {
            let view = Vec3::new(sx * tangents.x * reach, sy * tangents.y * reach, -reach);
            *point = self.project(world_from_view.transform_point3(view));
        }
        if !reach.is_finite() || reach <= 0.0 || points.iter().any(|point| !point.is_finite()) {
            return false;
        }
        self.len = hull(&mut points, &mut self.corners);
        self.len >= 3
    }

    /// Adds a reader standing at `sphere` (world space) for receivers within `reach` metres of `eye`: none past it,
    /// whose lookups read nothing, nor inside the hull already.
    pub(crate) fn add_reader(&mut self, sphere: &Sphere, eye: Vec3, reach: f32) {
        // With a centimetre's room for the shader's rounding of its distances.
        let far = sphere.center.distance(eye) - sphere.radius - 0.01 >= reach;
        if far || !sphere.center.is_finite() || !sphere.radius.is_finite() {
            return;
        }
        let at = self.project(sphere.center);
        if self.depth_inside(at) >= sphere.radius {
            return;
        }
        self.discs.push(at.extend(sphere.radius));
    }

    /// Whether a caster's world-space `sphere`, grown by `margin` metres, meets the region: its disc in light space
    /// within `margin` of the hull or of a reader's disc. True for a sphere that isn't finite.
    pub(crate) fn meets(&self, sphere: &Sphere, margin: f32) -> bool {
        let at = self.project(sphere.center);
        let reach = sphere.radius + margin;
        if !(at.is_finite() && reach.is_finite()) {
            return true;
        }
        self.distance(at) <= reach
            || self.discs.iter().any(|disc| at.distance(disc.truncate()) <= reach + disc.z)
    }

    /// Whether every receiver of this region lies within [`KEEP_SLACK`] of `kept`'s, seen along the same light: a
    /// map culled to `kept` (with the slack) then holds every caster this region needs.
    pub(crate) fn within(&self, kept: &ReceiverRegion) -> bool {
        if (self.x, self.y) != (kept.x, kept.y) || kept.len < 3 {
            return false;
        }
        let corners = self.corners[..self.len].iter().all(|&corner| kept.distance(corner) <= KEEP_SLACK);
        corners
            && self.discs.iter().all(|disc| {
                let at = disc.truncate();
                kept.depth_inside(at) >= disc.z - KEEP_SLACK
                    || kept
                        .discs
                        .iter()
                        .any(|held| at.distance(held.truncate()) + disc.z <= held.z + KEEP_SLACK)
            })
    }

    /// The other readers outside the hull (M6 S1g's tests).
    #[cfg(test)]
    pub(crate) fn readers(&self) -> usize {
        self.discs.len()
    }

    fn project(&self, point: Vec3) -> Vec2 {
        Vec2::new(point.dot(self.x), point.dot(self.y))
    }

    /// How far `at` lies outside the hull, 0 inside it.
    fn distance(&self, at: Vec2) -> f32 {
        if self.depth_inside(at) >= 0.0 {
            return 0.0;
        }
        (0..self.len)
            .map(|index| {
                let (from, to) = (self.corners[index], self.corners[(index + 1) % self.len]);
                let edge = to - from;
                let along =
                    ((at - from).dot(edge) / edge.length_squared().max(f32::MIN_POSITIVE)).clamp(0.0, 1.0);
                at.distance(from + edge * along)
            })
            .fold(f32::INFINITY, f32::min)
    }

    /// How far inside the hull `at` lies, from its nearest edge's line: negative outside it.
    fn depth_inside(&self, at: Vec2) -> f32 {
        (0..self.len)
            .map(|index| {
                let (from, to) = (self.corners[index], self.corners[(index + 1) % self.len]);
                let edge = to - from;
                // Counter-clockwise: the inside lies to the edge's left.
                let inward = Vec2::new(-edge.y, edge.x) / edge.length().max(f32::MIN_POSITIVE);
                (at - from).dot(inward)
            })
            .fold(f32::INFINITY, f32::min)
    }
}

/// A cascade's test of its casters by the region (M6 S1g): the region and how far past a receiver its lookups
/// read, in metres, the slack a kept map is held to included.
#[derive(Clone, Copy, Debug)]
pub(crate) struct CasterRegion<'a> {
    pub region: &'a ReceiverRegion,
    pub margin: f32,
}

impl CasterRegion<'_> {
    /// Whether a caster's world-space `sphere` may write a texel a receiver of the cascade reads.
    pub(crate) fn meets(&self, sphere: &Sphere) -> bool {
        self.region.meets(sphere, self.margin)
    }
}

/// Each cascade's test of its casters by the region this frame, where it culls by one.
pub(crate) type CasterRegions<'a> = [Option<CasterRegion<'a>>; super::MAX_CASCADES];

/// The convex hull of `points`, counter-clockwise, into `out` (Andrew's monotone chain): how many corners it has,
/// fewer than 3 where the points lie on a line.
fn hull(points: &mut [Vec2; MAX_CORNERS], out: &mut [Vec2; MAX_CORNERS]) -> usize {
    points.sort_unstable_by(|a, b| a.x.total_cmp(&b.x).then(a.y.total_cmp(&b.y)));
    let cross = |o: Vec2, a: Vec2, b: Vec2| (a - o).perp_dot(b - o);
    let mut chain = [Vec2::ZERO; 2 * MAX_CORNERS];
    let mut len = 0;
    for &point in points.iter() {
        while len >= 2 && cross(chain[len - 2], chain[len - 1], point) <= 0.0 {
            len -= 1;
        }
        chain[len] = point;
        len += 1;
    }
    let lower = len + 1;
    for &point in points.iter().rev().skip(1) {
        while len >= lower && cross(chain[len - 2], chain[len - 1], point) <= 0.0 {
            len -= 1;
        }
        chain[len] = point;
        len += 1;
    }
    // The last point is the first again.
    let corners = (len - 1).min(MAX_CORNERS);
    out[..corners].copy_from_slice(&chain[..corners]);
    corners
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::shadows::fit::Slope;

    fn camera(eye: Vec3, target: Vec3) -> CameraData {
        CameraData::look_at(eye, target, Vec3::Y, 0.75, 16.0 / 9.0, 0.05)
    }

    fn light(toward: Vec3) -> LightSpace {
        LightSpace::new(Slope::of(toward).toward())
    }

    fn at(center: Vec3, radius: f32) -> Sphere {
        Sphere { center, radius }
    }

    #[test]
    fn the_hull_holds_every_point_of_the_view_to_its_reach_and_nothing_behind_the_eye() {
        let camera = camera(Vec3::new(3.0, 2.0, 5.0), Vec3::new(-4.0, 0.5, -20.0));
        let frustum = Frustum::of(&camera);
        let world_from_view = camera.view.inverse();
        for toward in [Vec3::new(0.3, 1.0, 0.2), Vec3::new(1.0, 0.1, 0.3), Vec3::new(-0.2, 0.4, -1.0)] {
            let light = light(toward);
            let mut region = ReceiverRegion::default();
            assert!(region.of_view(&camera, 40.0, &light));
            // Points of the frustum within the reach, its corners at the reach's depth and the near plane's among them.
            for depth in [0.05, 1.0, 7.5, 23.0, 40.0] {
                for (sx, sy) in [(-1.0, -1.0), (1.0, -1.0), (-1.0, 1.0), (1.0, 1.0), (0.0, 0.0), (0.7, -0.3)]
                {
                    let view =
                        Vec3::new(sx * frustum.tangents.x * depth, sy * frustum.tangents.y * depth, -depth);
                    let point = world_from_view.transform_point3(view);
                    assert!(region.meets(&at(point, 0.0), 0.0), "{toward}: {view} misses");
                }
            }
            // Far behind the eye, and far past either side of the view, nothing lies.
            let behind = world_from_view.transform_point3(Vec3::new(0.0, 0.0, 30.0));
            let beside = world_from_view.transform_point3(Vec3::new(60.0, 0.0, -5.0));
            let (behind, beside) = (region.meets(&at(behind, 1.0), 0.5), region.meets(&at(beside, 1.0), 0.5));
            if toward.y >= 1.0 {
                assert!(!behind && !beside, "{toward}: from above");
            } else {
                assert!(!behind || !beside, "{toward}");
            }
            // A caster's disc and the margin both reach.
            let edge =
                world_from_view.transform_point3(Vec3::new(frustum.tangents.x * 10.0 * 1.06, 0.0, -10.0));
            let out = 10.0;
            let away = edge + (edge - camera.position).cross(Vec3::Y).normalize() * out;
            if !region.meets(&at(away, 0.0), 0.0) {
                assert!(region.meets(&at(away, out + 0.01), 0.0) && region.meets(&at(away, 0.0), out + 0.01));
            }
        }
    }

    #[test]
    fn readers_outside_the_hull_and_within_the_reach_are_kept_as_discs() {
        let camera = camera(Vec3::ZERO, Vec3::NEG_Z);
        let light = light(Vec3::new(0.2, 1.0, 0.1));
        let mut region = ReceiverRegion::default();
        assert!(region.of_view(&camera, 30.0, &light));
        // In view: inside the hull already. Past the reach: reads nothing. Behind the eye: a disc.
        region.add_reader(&at(Vec3::new(0.0, 0.0, -10.0), 0.5), Vec3::ZERO, 30.0);
        region.add_reader(&at(Vec3::new(0.0, 0.0, 40.0), 0.5), Vec3::ZERO, 30.0);
        assert_eq!(region.readers(), 0);
        let behind = at(Vec3::new(0.0, 0.0, 12.0), 0.5);
        region.add_reader(&behind, Vec3::ZERO, 30.0);
        assert_eq!(region.readers(), 1);
        assert!(region.meets(&at(Vec3::new(1.0, 0.0, 12.0), 0.4), 0.15));
        assert!(!region.meets(&at(Vec3::new(1.0, 0.0, 12.0), 0.4), 0.05));
    }

    /// M6 S1g's line review (L1): a culled map's copy of the region, warm, allocates nothing, keeping its discs'
    /// vector, and copies the region whole.
    #[test]
    fn copying_a_region_into_a_warm_one_allocates_nothing() {
        let camera = camera(Vec3::ZERO, Vec3::NEG_Z);
        let light = light(Vec3::new(0.2, 1.0, 0.1));
        let mut region = ReceiverRegion::default();
        assert!(region.of_view(&camera, 30.0, &light));
        for z in [12.0, 14.0, 16.0] {
            region.add_reader(&at(Vec3::new(0.0, 0.0, z), 0.5), Vec3::ZERO, 30.0);
        }
        assert_eq!(region.readers(), 3);
        let mut kept = region.clone();
        assert_eq!(kept, region);
        let (pointer, capacity) = (kept.discs.as_ptr(), kept.discs.capacity());
        // The next frame's region: two readers behind the eye, fewer than the copy holds room for.
        assert!(region.of_view(&camera, 30.0, &light));
        region.add_reader(&at(Vec3::new(0.0, 0.0, 13.0), 0.5), Vec3::ZERO, 30.0);
        region.add_reader(&at(Vec3::new(1.0, 0.0, 15.0), 0.5), Vec3::ZERO, 30.0);
        assert_eq!(region.readers(), 2);
        let ((), allocated) = sapphire_core::alloc::count_in_scope(|| kept.clone_from(&region));
        if sapphire_core::alloc::PER_THREAD_COUNTS {
            assert_eq!(allocated.allocations, 0, "{allocated:?}");
        }
        assert_eq!(kept, region);
        assert_eq!((kept.discs.as_ptr(), kept.discs.capacity()), (pointer, capacity));
    }

    #[test]
    fn a_region_lies_within_another_only_where_its_receivers_do() {
        let light = light(Vec3::new(0.3, 0.8, 0.2));
        let region = |eye: Vec3, target: Vec3, readers: &[Sphere]| {
            let mut region = ReceiverRegion::default();
            assert!(region.of_view(&camera(eye, target), 30.0, &light));
            for reader in readers {
                region.add_reader(reader, eye, 30.0);
            }
            region
        };
        let eye = Vec3::new(1.0, 2.0, 3.0);
        let still = region(eye, Vec3::ZERO, &[]);
        assert!(still.within(&still), "the same view");
        assert!(
            region(eye, Vec3::new(0.0005, 0.0, 0.0), &[]).within(&still),
            "turned by a hair, within the slack"
        );
        assert!(!region(eye, Vec3::new(3.0, 0.0, 0.0), &[]).within(&still), "turned");
        assert!(!region(eye + Vec3::X, Vec3::X, &[]).within(&still), "moved");
        let behind = at(eye + Vec3::new(0.0, 0.0, 6.0), 0.4);
        let with = region(eye, Vec3::ZERO, &[behind]);
        assert!(still.within(&with), "a reader more");
        assert!(!with.within(&still), "a reader the kept one lacks");
        assert!(region(eye, Vec3::ZERO, &[at(behind.center, 0.2)]).within(&with), "inside the kept reader");
        let other = {
            let mut region = ReceiverRegion::default();
            assert!(region.of_view(&camera(eye, Vec3::ZERO), 30.0, &self::light(Vec3::Y)));
            region
        };
        assert!(!other.within(&still), "another light");
    }

    #[test]
    fn a_degenerate_view_culls_by_the_fits_alone() {
        let mut broken = camera(Vec3::ZERO, Vec3::NEG_Z);
        broken.view.x_axis.x = f32::NAN;
        let mut region = ReceiverRegion::default();
        assert!(!region.of_view(&broken, 30.0, &light(Vec3::Y)));
        assert!(!region.of_view(&camera(Vec3::ZERO, Vec3::NEG_Z), 0.0, &light(Vec3::Y)));
    }

    /// M6 S1g review R5, R14: a projection whose frustum isn't the pyramid from the eye, sheared off its axis or
    /// orthographic, culls by the fits alone; the camera's own perspective culls.
    #[test]
    fn a_view_off_its_axis_or_not_in_perspective_culls_by_the_fits_alone() {
        let mut region = ReceiverRegion::default();
        let upright = camera(Vec3::ZERO, Vec3::NEG_Z);
        assert!(region.of_view(&upright, 30.0, &light(Vec3::Y)));
        let mut sheared = upright;
        sheared.proj.z_axis.x = 0.1;
        assert!(!region.of_view(&sheared, 30.0, &light(Vec3::Y)), "sheared");
        let mut boxed = upright;
        boxed.proj = glam::camera::rh::proj::directx::orthographic(-10.0, 10.0, -10.0, 10.0, 100.0, 0.1);
        assert!(!region.of_view(&boxed, 30.0, &light(Vec3::Y)), "orthographic");
    }
}
