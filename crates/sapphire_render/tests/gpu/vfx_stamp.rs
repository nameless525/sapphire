//! Footprints' stamps (M6 V7): a print darkens the ground inside its shape toward its shade, by the atlas's depth,
//! and leaves the ground past its rim as it was; a frame with no stamp after one draws as before, byte for byte;
//! nothing of them is built until a stamp draws or footprints are declared, then one pipeline in the main pass; and
//! they count a call in the main pass, an instance a print. Run with
//! `cargo test -p sapphire_render --test gpu vfx_stamp:: -- --ignored --test-threads=1`.
//!
//! The scenes are `vfx`'s and `vfx_decal`'s: linear values as they are, the camera at the origin looking down -Z
//! over 90°, the ground a glowing square facing it 2 m away. There's no weather, so no cover lies, and the frame's
//! sun is behind the ground, so no wall's slope bends its light: a pixel reads the ground times the print's own
//! shade by the depth there, its rim lifted.

use glam::{Mat4, Quat, Vec2, Vec3};
use sapphire_look::{StampShape, stamp_at};
use sapphire_render::{DirectionalLight, FrameCounts, PassCounts, PipelineInventory, VfxStamp};

use super::vfx::{Harness, SIDE, assert_near, flat_settings, temporal_settings};

/// What the ground glows, linear.
const GROUND: f32 = 0.4;
/// How far down -Z the ground stands.
const DISTANCE: f32 = 2.0;
/// The print's shade.
const SHADE: Vec3 = Vec3::new(0.5, 0.6, 0.7);

/// A print of `shape`, `size` metres, in the middle of the ground, its toe down the frame.
fn print(shape: StampShape, size: Vec2) -> VfxStamp {
    VfxStamp {
        terrain: false,
        position: Vec3::new(0.0, 0.0, -DISTANCE),
        // Its +Y the ground's normal, toward the camera; its +Z (the toe) down the frame.
        rotation: Quat::from_rotation_x(std::f32::consts::FRAC_PI_2),
        size,
        shape: shape.layer(),
        shade: SHADE,
        depth: 1.0,
    }
}

/// The ground, a square facing the camera, glowing [`GROUND`].
fn ground(harness: &mut Harness) {
    let transform =
        Mat4::from_scale_rotation_translation(Vec3::splat(4.0), Quat::IDENTITY, Vec3::new(0.0, 0.0, -2.0));
    harness.add_surface(transform, Vec3::splat(GROUND));
}

/// Where in `stamp`'s shape (its half sizes 1) pixel `(x, y)`'s middle lands on the ground.
fn in_shape((x, y): (u32, u32), stamp: &VfxStamp) -> Vec2 {
    let side = SIDE as f32;
    let ndc = Vec2::new((x as f32 + 0.5) / side * 2.0 - 1.0, 1.0 - (y as f32 + 0.5) / side * 2.0);
    // 90° down -Z: a pixel's ray meets the plane at z = -DISTANCE at its NDC times the distance.
    let hit = Vec3::new(ndc.x * DISTANCE, ndc.y * DISTANCE, -DISTANCE);
    let local = stamp.rotation.inverse() * (hit - stamp.position);
    Vec2::new(local.x / (stamp.size.x * 0.5), local.z / (stamp.size.y * 0.5))
}

/// Whether the shape reads `(depth, rim)` everywhere within `reach` (in its units) of `p`, on a grid.
fn reads_within(shape: StampShape, p: Vec2, reach: f32, wanted: (f32, f32)) -> bool {
    let steps = 6;
    (-steps..=steps).all(|i| {
        (-steps..=steps).all(|j| {
            let at = p + Vec2::new(i as f32, j as f32) * (reach / steps as f32);
            stamp_at(shape, at) == wanted
        })
    })
}

fn pixels() -> impl Iterator<Item = (u32, u32)> {
    (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)))
}

/// A bare foot and a disc, each over most of the frame: the ground times the shade on each one's floor, the
/// ground as it was past its rim, and the quad's corners untouched. (A boot's tread varies its floor every fifth of
/// its length, finer than a pixel is judged over.)
#[test]
#[ignore = "needs a GPU"]
fn a_print_darkens_its_floor_by_its_shade_and_nothing_past_its_rim() {
    for (path, settings) in [("no MSAA", flat_settings()), ("temporal AA", temporal_settings())] {
        let mut harness = Harness::new(settings);
        ground(&mut harness);
        let frames = if settings.temporal { 4 } else { 1 };
        for shape in [StampShape::Bare, StampShape::Disc] {
            let stamp = print(shape, Vec2::new(2.4, 3.2));
            let mut frame = harness.render(|packet| packet.stamps.push(stamp));
            for _ in 1..frames {
                frame = harness.render(|packet| packet.stamps.push(stamp));
            }
            // The atlas is sampled at a level of about 64 of its 512 texels across here, and a little more under
            // temporal AA's filter: a pixel is judged where the shape reads the same for a quarter of its half
            // size around it.
            let reach = 0.25;
            let (mut floor, mut clear) = (0, 0);
            for at in pixels() {
                let p = in_shape(at, &stamp);
                let what = format!("{path} {shape:?} at {at:?}, {p}");
                if reads_within(shape, p, reach, (1.0, 0.0)) {
                    assert_near(frame.linear(at), Vec3::splat(GROUND) * SHADE, &what);
                    floor += 1;
                } else if reads_within(shape, p, reach, (0.0, 0.0)) {
                    assert_near(frame.linear(at), Vec3::splat(GROUND), &what);
                    clear += 1;
                }
            }
            assert!(floor > 100 && clear > 100, "{path} {shape:?}: {floor} on the floor, {clear} clear");
        }
    }
}

/// The key light low over the ground, a few degrees up, bends over the print's walls alone: the ground past the rim
/// stays as it was and the level floor takes the plain shade, however low the light stands, while the walls toward it
/// read brighter than the walls away from it.
#[test]
#[ignore = "needs a GPU"]
fn a_low_light_leaves_the_ground_past_a_prints_rim_as_it_was() {
    let mut harness = Harness::new(flat_settings());
    ground(&mut harness);
    let stamp = print(StampShape::Disc, Vec2::new(2.4, 3.2));
    let reach = 0.25;
    for degrees in [0.5_f32, 2.0, 5.0, 8.0] {
        // The ground faces +Z: the light comes from +X, `degrees` over it.
        let (up, across) = degrees.to_radians().sin_cos();
        let direction = -Vec3::new(across, 0.0, up);
        let frame = harness.render(|packet| {
            packet.sun = DirectionalLight { direction, color: Vec3::ONE, intensity: 0.0 };
            packet.stamps.push(stamp);
        });
        let (mut floor, mut clear) = (0, 0);
        let (mut away, mut toward) = (f32::MAX, 0.0_f32);
        for at in pixels() {
            let p = in_shape(at, &stamp);
            let what = format!("{degrees} degrees at {at:?}, {p}");
            if reads_within(StampShape::Disc, p, reach, (1.0, 0.0)) {
                assert_near(frame.linear(at), Vec3::splat(GROUND) * SHADE, &what);
                floor += 1;
            } else if reads_within(StampShape::Disc, p, reach, (0.0, 0.0)) {
                assert_near(frame.linear(at), Vec3::splat(GROUND), &what);
                clear += 1;
            } else {
                away = away.min(frame.linear(at).x);
                toward = toward.max(frame.linear(at).x);
            }
        }
        assert!(floor > 100 && clear > 100, "{degrees} degrees: {floor} on the floor, {clear} clear");
        assert!(
            away < GROUND * SHADE.x * 0.9 && toward > GROUND * 1.05,
            "{degrees} degrees: the walls read {away} away from the light and {toward} toward it"
        );
    }
}

/// A frame with no stamp builds nothing of them; the first stamp builds their one pipeline and atlas, once, and
/// no pass of its own, and the atlas's bytes count from then on; a frame with none after it draws as the frame
/// before it did, byte for byte. Declared, the pipeline and atlas are built ahead, so the first stamp builds none.
#[test]
#[ignore = "needs a GPU"]
fn nothing_of_the_stamps_is_built_until_one_draws_or_is_declared() {
    let stamp = print(StampShape::Boot, Vec2::new(1.2, 1.6));
    let mut harness = Harness::new(flat_settings());
    ground(&mut harness);
    for _ in 0..2 {
        harness.render(|_| {});
    }
    let before = harness.render(|_| {});
    let pipelines = harness.render_pipelines();
    let passes = harness.graph.stats().passes;
    let resources = harness.resources();
    assert_eq!(harness.renderer.stats().vfx.stamps, 0);
    assert_eq!(harness.renderer.stats().vfx.stamp_atlas_bytes, 0, "no atlas yet");
    harness.render(|packet| packet.stamps.push(stamp));
    assert_eq!(harness.render_pipelines(), pipelines + 1, "the stamps' one at the first stamp");
    assert_eq!(harness.renderer.stats().vfx.stamp_atlas_bytes, 5_592_400, "every shape's levels");
    assert!(harness.resources().1 > resources.1, "the atlas comes with the first stamp");
    assert_eq!(harness.renderer.stats().vfx.stamps, 1);
    assert_eq!(harness.graph.stats().passes, passes, "in the main pass, no pass of their own");
    harness.render(|packet| packet.stamps.push(stamp));
    assert_eq!(harness.render_pipelines(), pipelines + 1, "none again");
    let after = harness.render(|_| {});
    assert!(before.pixels == after.pixels, "a frame with none draws as before");
    assert_eq!(harness.renderer.stats().vfx.stamps, 0);
    assert_eq!(harness.renderer.stats().vfx.stamp_atlas_bytes, 5_592_400, "the atlas stays");

    let mut declared = Harness::new(flat_settings());
    declared.render(|_| {});
    let before = declared.render_pipelines();
    declared.renderer.prewarm(&PipelineInventory { footprints: true, ..PipelineInventory::default() });
    assert_eq!(declared.render_pipelines(), before + 1, "the stamps' one");
    declared.render(|_| {});
    assert_eq!(declared.renderer.stats().vfx.stamp_atlas_bytes, 5_592_400, "made with the pipeline");
    let first_uses = declared.renderer.stats().pipelines.first_use_builds;
    declared.render(|packet| packet.stamps.push(stamp));
    assert_eq!(declared.render_pipelines(), before + 1, "none at the first stamp");
    assert_eq!(declared.renderer.stats().pipelines.first_use_builds, first_uses);
}

/// Stamps count in the main pass: one call for any number, each an instance of a quad's two triangles, and no
/// other pass moves.
#[test]
#[ignore = "needs a GPU"]
fn stamps_count_a_call_in_the_main_pass() {
    let stamp = print(StampShape::Boot, Vec2::new(0.14, 0.32));
    let mut harness = Harness::new(flat_settings());
    ground(&mut harness);
    for _ in 0..2 {
        harness.render(|_| {});
    }
    let without = harness.renderer.stats().passes;
    for count in [1_u32, 16, 64] {
        harness.render(|packet| packet.stamps.extend((0..count).map(|_| stamp)));
        let with = harness.renderer.stats().passes;
        let (before, after) = (without.main, with.main);
        assert_eq!(after.draws - before.draws, 1, "{count}: one call");
        assert_eq!(after.instances - before.instances, count, "{count}: an instance a print");
        assert_eq!(
            after.triangles - before.triangles,
            2 * u64::from(count),
            "{count}: two triangles a print"
        );
        let others = |counts: &FrameCounts| FrameCounts { main: PassCounts::default(), ..*counts };
        assert_eq!(others(&with), others(&without), "{count}: no other pass moves");
    }
}
