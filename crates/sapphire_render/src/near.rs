//! Things near the eye fade out by their depth, so that what a camera passes close by doesn't flash.
//!
//! A camera has no collider: it backs into a tree's crown, past a gate's post and under a roof. A leaf or a post
//! within a pace or two of the eye sweeps over a quarter of a 10° field at once, a flash by WCAG 2.3.1 each time
//! one comes or goes. Whoever moves the camera says how each fades ([`ViewData`]): foliage by
//! [`ViewData::foliage_fade`], the environment's surfaces by [`ViewData::solid_fade`]. A view that doesn't ask
//! draws everything whole, and so does every view but the main one: shadows stay whole.
//!
//! **Solid surfaces.** An opaque pipeline never discards, so an opaque environment surface is cut elsewhere. While an
//! instance's box comes within the fade's [`Reach`], the draw list routes its opaque environment draws through
//! [`SurfaceVariant::NEAR`](crate::pipelines::SurfaceVariant::NEAR), as it routes a fading character's:
//!
//! - The scene prepass draws them through a pipeline that leaves pixels out by their depth and the fades' dither.
//! - A main pass that tests `Equal` against that prepass's depth keeps the opaque pipeline: a pixel the prepass left
//!   out holds another surface's depth, so the test drops it.
//! - A main pass with a depth of its own draws them through the alpha-tested surfaces' pipeline, which fades too.
//!
//! **What stays whole.** An instance the packet says never fades ([`InstanceDeltas::unfading`], a zone's backdrop),
//! and a floor: a pixel of a face that looks up, below the eye and at most [`FLOOR_ABOVE_FEET`] above the feet of
//! whom the camera follows ([`ViewData::feet`]), easing into the fade over the next half metre, so that none goes at
//! once as they fall. `solid_fade` in `frame.wgsl` asks that of each pixel, since one mesh holds a court's ground and
//! its posts.
//!
//! [`InstanceDeltas::unfading`]: crate::InstanceDeltas::unfading

use glam::{Mat4, Vec3};

use crate::frame::ViewData;

/// How high over the feet of whom the camera follows a floor still stays whole: a terrace or a flight of stairs
/// beside them does, and a roof or a floor over their head, which hides them, fades.
pub(crate) const FLOOR_ABOVE_FEET: f32 = 2.0;

/// How much farther than where it comes near an instance has to go to be near no more, in metres: an eye that trembles
/// on that line would have the draw list patched every frame.
const KEPT_NEAR: f32 = 0.1;

/// How a view fades what comes near its eye: whole from `whole` metres of depth out, gone by `gone`, easing between,
/// as a dither every pass that draws it shares (a fading character's).
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct DepthFade {
    pub whole: f32,
    pub gone: f32,
}

impl DepthFade {
    /// Whole however near: what a view has unless it says otherwise.
    pub const NONE: Self = Self { whole: 0.0, gone: 0.0 };

    /// The view uniforms' two lanes: where it's gone, and 1 over how much farther it's whole. 0 for none, and for a
    /// fade that isn't one.
    pub(crate) fn lanes(self) -> [f32; 2] {
        let across = self.whole - self.gone;
        let fades = self.whole.is_finite() && self.gone >= 0.0 && across > 0.0;
        if fades { [self.gone, across.recip()] } else { [0.0; 2] }
    }

    fn fades(self) -> bool {
        self.lanes()[1] > 0.0
    }
}

/// How far from the eye a pixel that a view's [`ViewData::solid_fade`] cuts may lie. The fade goes by depth, and a
/// pixel at the picture's corner lies farther than its depth, so this is the fade's `whole` over the cosine of the
/// angle out to the corner.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct Reach {
    eye: Vec3,
    distance: f32,
}

impl Reach {
    /// `view`'s, or none where its solids don't fade.
    pub(crate) fn of(view: &ViewData) -> Option<Self> {
        if !view.solid_fade.fades() {
            return None;
        }
        let proj = view.camera.proj;
        // How far out the picture's farther side goes at a depth of 1, each way.
        let across = (1.0 + proj.z_axis.x.abs()) / proj.x_axis.x.abs();
        let up = (1.0 + proj.z_axis.y.abs()) / proj.y_axis.y.abs();
        let distance = view.solid_fade.whole * (1.0 + across * across + up * up).sqrt();
        distance.is_finite().then_some(Self { eye: view.camera.position, distance })
    }

    /// It for an instance that's near already.
    pub(crate) fn kept(self) -> Self {
        Self { distance: self.distance + KEPT_NEAR, ..self }
    }

    /// Whether a sphere in the world comes within it.
    pub(crate) fn meets_sphere(&self, center: Vec3, radius: f32) -> bool {
        self.eye.distance_squared(center) <= (self.distance + radius).powi(2)
    }

    /// Whether the box `half` metres each way about `center`, placed by `transform`, comes within it: by how far the
    /// eye is out past each pair of its faces, which is never more than how far it is from the box. So it may say yes
    /// of a box just past it, at an edge or a corner, and never no of one within.
    pub(crate) fn meets_box(&self, transform: Mat4, center: Vec3, half: Vec3) -> bool {
        let to_eye = self.eye - transform.transform_point3(center);
        let axes = [transform.x_axis, transform.y_axis, transform.z_axis].map(|axis| axis.truncate());
        (0..3).all(|axis| {
            let (along, a, b) = (axes[axis], axes[(axis + 1) % 3], axes[(axis + 2) % 3]);
            // A transform that flattens the box gives some face no normal, and nothing to be out past.
            let normal = a.cross(b).normalize_or_zero();
            to_eye.dot(normal).abs() - half[axis] * along.dot(normal).abs() <= self.distance
        })
    }
}

/// The height under which `view`'s floors stay whole, for its uniforms: none, and so by the eye alone, where the
/// camera follows nobody.
pub(crate) fn floor_height(view: &ViewData) -> f32 {
    view.feet.filter(|feet| feet.is_finite()).map_or(f32::MAX, |feet| feet + FLOOR_ABOVE_FEET)
}

#[cfg(test)]
mod tests {
    use glam::Quat;

    use super::*;
    use crate::frame::CameraData;

    /// No fade, and one that isn't one, reach the shader as 0, where it draws everything as before it had any.
    #[test]
    fn only_a_fade_that_is_one_reaches_the_view() {
        assert_eq!(DepthFade { whole: 4.0, gone: 1.5 }.lanes(), [1.5, 0.4]);
        for (whole, gone) in
            [(0.0, 0.0), (1.5, 4.0), (2.0, 2.0), (4.0, -1.0), (f32::INFINITY, 1.0), (f32::NAN, 1.0)]
        {
            assert_eq!(DepthFade { whole, gone }.lanes(), [0.0; 2], "{whole} to {gone}");
        }
    }

    fn view(fade: DepthFade) -> ViewData {
        let camera = CameraData::look_at(Vec3::ZERO, Vec3::NEG_Z, Vec3::Y, 1.2, 16.0 / 9.0, 0.05);
        ViewData { solid_fade: fade, ..ViewData::new(camera) }
    }

    /// The point `depth` metres deep at `ndc` of the picture of a camera at the origin looking down −Z.
    fn at(view: &ViewData, ndc: [f32; 2], depth: f32) -> Vec3 {
        let proj = view.camera.proj;
        Vec3::new(ndc[0] / proj.x_axis.x, ndc[1] / proj.y_axis.y, -1.0) * depth
    }

    /// A small thing anywhere in the picture, its corners too, is within reach while any of it is nearer than where
    /// the fade ends, however it's turned; and past the corner's distance nothing is.
    #[test]
    fn everything_the_fade_cuts_is_within_its_reach() {
        let fade = DepthFade { whole: 1.6, gone: 0.4 };
        let view = view(fade);
        let reach = Reach::of(&view).expect("it fades");
        let half = Vec3::new(0.02, 0.05, 0.01);
        for x in [-1.0, -0.5, 0.0, 0.5, 1.0] {
            for y in [-1.0, 0.0, 1.0] {
                for turn in 0..8 {
                    let turn = Quat::from_rotation_y(turn as f32) * Quat::from_rotation_x(turn as f32 * 0.7);
                    let place = at(&view, [x, y], fade.whole - 0.001);
                    let transform = Mat4::from_rotation_translation(turn, place);
                    assert!(reach.meets_box(transform, Vec3::ZERO, half), "at {x}, {y}");
                    assert!(reach.meets_sphere(place, half.length()), "at {x}, {y}");
                }
            }
        }
        let corner = at(&view, [1.0, 1.0], fade.whole);
        assert!((reach.distance - corner.length()).abs() < 1e-4, "{} and {corner}", reach.distance);
        let past = Mat4::from_translation(Vec3::new(0.0, 0.0, -(reach.distance + 0.1)));
        assert!(!reach.meets_box(past, Vec3::ZERO, half) && reach.meets_sphere(past.w_axis.truncate(), 0.2));
        assert_eq!(Reach::of(&self::view(DepthFade::NONE)), None, "a view that doesn't ask reaches nothing");
    }

    /// A wall is near by its face, however far off its middle is, and a stretched or flattened box by what it fills.
    #[test]
    fn a_box_is_near_by_its_faces() {
        let reach = Reach { eye: Vec3::ZERO, distance: 2.0 };
        let wall = |x: f32| Mat4::from_translation(Vec3::new(x, 0.0, 30.0));
        let half = Vec3::new(0.2, 3.0, 40.0);
        assert!(
            reach.meets_box(wall(2.1), Vec3::ZERO, half) && !reach.meets_box(wall(2.3), Vec3::ZERO, half)
        );
        let stretched = wall(3.5) * Mat4::from_scale(Vec3::new(10.0, 1.0, 1.0));
        assert!(reach.meets_box(stretched, Vec3::ZERO, half), "2 m each way");
        let flat = wall(0.0) * Mat4::from_scale(Vec3::new(1.0, 0.0, 1.0));
        assert!(reach.meets_box(flat, Vec3::ZERO, half), "a flattened box is near while it may be");
    }

    #[test]
    fn floors_go_by_the_eye_alone_where_nobody_is_followed() {
        let mut view = view(DepthFade::NONE);
        assert_eq!(floor_height(&view), f32::MAX);
        view.feet = Some(3.0);
        assert_eq!(floor_height(&view), 5.0);
        view.feet = Some(f32::NAN);
        assert_eq!(floor_height(&view), f32::MAX);
    }
}
