//! The picture's slow wobble while the camera is under water (M6 H4): the light reaches the eye through moving
//! water, so what's seen sways a little. None at the waterline, the whole of it from [`WHOLE`] metres under, and the
//! player's camera motion setting scales it ([`SceneShow::filter_effects`](crate::show::SceneShow::filter_effects)
//! for the bend, [`SceneShow::camera_motion`](crate::show::SceneShow::camera_motion) for the sway).
//!
//! - **The desktops** bend the picture: [`bend`] lays one [`VfxBend::Shimmer`] over the view among the frame's
//!   effects, through the bends' buffer and the post variant any heat haze uses, so water brings no pipeline of its
//!   own; the renderer builds the bends with a load's water on a tier that dives. Characters never bend, and nothing
//!   within [`AHEAD`] metres of the eye does.
//! - **The phones** sway the drawn camera instead ([`sway`]): a slow roll, which costs no pass. Only the frame's view:
//!   the orbit camera, the sound and gameplay keep their own. A roll alone, never the field of view: the shadow
//!   cascades fit spheres on the view's axis whose size the field of view sets, so a roll leaves the far one held
//!   where a breath of the view would refit and redraw it a few times a second.
//!
//! Presentation only, from the world's clock alone, so a capture is the same picture every time.

use sapphire_math::{Mat4, Quat, Vec2, Vec3};
use sapphire_render::{CameraData, VfxBend, VfxDistortion, VfxMesh, VfxMeshShape, VfxPattern};

/// How far under the surface the wobble is whole, metres.
const WHOLE: f32 = 0.5;
/// How far ahead of the eye the bend's card stands, metres: past where the bends fade out near the camera
/// (`vfx_distortion.wgsl`'s `VFX_DISTORTION_NEAR_WHOLE`).
const AHEAD: f32 = 1.6;
/// Over how many metres behind the card the bend comes in: the far water sways, what's at hand stays still.
const SOFT: f32 = 1.5;
/// How far the bend moves the picture at most, a share of the frame's height: 4 px at 1440p.
const BEND: f32 = 0.0028;
/// The noise's repeats down the frame: its broadest waves are a quarter of a repeat.
const TILING: f32 = 0.7;
/// How fast the noise drifts across and up the frame, repeats a second.
const DRIFT: [f64; 2] = [0.021, 0.034];
/// How much wider and taller than the view the card is, so a roll or a shake never shows its edge.
const MARGIN: f32 = 1.15;
/// The phones' roll at most, radians (0.3°), and how long one sway takes, seconds.
const ROLL: f32 = 0.005_236;
const ROLL_PERIOD: f64 = 7.0;

/// How much of the wobble an eye at `eye_y` takes under a surface at `surface_y`: 0 at the waterline and over it,
/// 1 from [`WHOLE`] under.
pub(super) fn share(surface_y: f32, eye_y: f32) -> f32 {
    let t = ((surface_y - eye_y) / WHOLE).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A slow wave of `period` seconds at `seconds`, −1 to 1: its phase taken in double precision, so it stays smooth
/// however long the world has run.
fn wave(seconds: f64, period: f64) -> f32 {
    (((seconds / period).fract() as f32) * std::f32::consts::TAU).sin()
}

/// The desktops' wobble: a card over `camera`'s view that bends what's behind it by `share` of the whole, its noise
/// drifted to `seconds`; `None` where there's none to see.
pub(super) fn bend(camera: &CameraData, share: f32, seconds: f64) -> Option<VfxDistortion> {
    if share <= 0.0 {
        return None;
    }
    let (across, up) = (camera.proj.x_axis.x, camera.proj.y_axis.y);
    let size = Vec2::new(2.0 / across, 2.0 / up) * AHEAD * MARGIN;
    let world_from_view = camera.view.inverse();
    let drift = DRIFT.map(|rate| (seconds * rate).fract() as f32);
    let mesh = VfxMesh {
        shape: VfxMeshShape::Card,
        position: world_from_view.transform_point3(Vec3::new(0.0, 0.0, -AHEAD)),
        rotation: Quat::from_mat4(&world_from_view).normalize(),
        scale: size.extend(1.0),
        color: Vec3::ZERO,
        alpha: 1.0,
        additive: 0.0,
        soft: SOFT,
        fog: 0.0,
        pattern: VfxPattern::Noise,
        tiling: Vec2::new(size.x / size.y, 1.0) * TILING,
        scroll: Vec2::from(drift),
        erosion: None,
        flipbook: None,
    };
    Some(VfxDistortion { mesh, bend: VfxBend::Shimmer, strength: BEND * share })
}

/// The phones' wobble: `camera` rolled about its own view axis by `share` of the whole at `seconds`.
pub(super) fn sway(camera: &mut CameraData, share: f32, seconds: f64) {
    if share <= 0.0 {
        return;
    }
    camera.view = Mat4::from_rotation_z(ROLL * share * wave(seconds, ROLL_PERIOD)) * camera.view;
}

#[cfg(test)]
mod tests {
    use super::*;

    fn camera() -> CameraData {
        CameraData::look_at(Vec3::new(1.0, -2.0, 3.0), Vec3::new(4.0, -2.5, 1.0), Vec3::Y, 1.0, 1.6, 0.05)
    }

    /// Nothing at the waterline or over it, the whole half a metre under, and never a step between.
    #[test]
    fn the_wobble_comes_in_under_the_waterline() {
        assert_eq!(
            (share(1.0, 1.4), share(1.0, 1.0), share(1.0, 0.5), share(1.0, -9.0)),
            (0.0, 0.0, 1.0, 1.0)
        );
        let steps = (0..=50).map(|step| share(0.0, -0.01 * step as f32)).collect::<Vec<_>>();
        assert!(steps.windows(2).all(|pair| pair[1] >= pair[0] && pair[1] - pair[0] < 0.04), "{steps:?}");
        assert!(bend(&camera(), 0.0, 5.0).is_none());
    }

    /// The card faces the eye from [`AHEAD`] and covers the whole view, whatever way the camera looks.
    #[test]
    fn the_bend_covers_the_view() {
        let camera = camera();
        let bend = bend(&camera, 1.0, 12.5).expect("under water");
        assert_eq!(bend.strength, BEND);
        let clip = camera.proj * camera.view;
        for (x, y) in [(-0.5, -0.5), (0.5, -0.5), (-0.5, 0.5), (0.5, 0.5)] {
            let local = Vec3::new(x, y, 0.0) * bend.mesh.scale;
            let corner = clip * (bend.mesh.position + bend.mesh.rotation * local).extend(1.0);
            assert!((corner.w - AHEAD).abs() < 1e-4, "{corner}");
            let ndc = Vec2::new(corner.x, corner.y) / corner.w;
            assert!((ndc.abs() - Vec2::splat(MARGIN)).length() < 1e-3, "{ndc}");
            assert_eq!((ndc.x > 0.0, ndc.y > 0.0), (x > 0.0, y > 0.0), "unmirrored");
        }
    }

    /// The sway stays within its bounds, moves neither the eye nor where it looks nor its field of view, so a still
    /// camera's shadow cascades keep their fit (the renderer's `a_rolling_camera_keeps_its_cascades`), and takes none
    /// of it at no share.
    #[test]
    fn the_sway_rolls_a_little_and_nothing_else() {
        let still = camera();
        for step in 0..400 {
            let mut swayed = still;
            sway(&mut swayed, 1.0, f64::from(step) * 0.1);
            let roll = swayed.view * still.view.inverse();
            let angle = roll.x_axis.y.atan2(roll.x_axis.x);
            assert!(angle.abs() <= ROLL * 1.001, "{angle}");
            assert_eq!((swayed.position, swayed.proj), (still.position, still.proj));
            let ahead = |camera: &CameraData| -camera.view.row(2).truncate();
            assert!(ahead(&swayed).distance(ahead(&still)) < 1e-6);
            assert!(swayed.view.transform_point3(still.position).length() < 1e-4);
        }
        let mut none = still;
        sway(&mut none, 0.0, 3.0);
        assert_eq!((none.view, none.proj), (still.view, still.proj));
    }
}
