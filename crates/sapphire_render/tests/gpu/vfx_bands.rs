//! Banded light (M6 N5): a banded sprite's key light in three hard steps by how far each point of it, read as a ball
//! facing the camera, faces the light, against a CPU model of the bands; its rim only where the light is behind it;
//! a frame without one drawing to the byte as it does on a renderer that never built the banded variant; and a load
//! that declares bands building the variant ahead. Run with
//! `cargo test -p sapphire_render --test gpu vfx_bands:: -- --ignored --test-threads=1`.

use glam::Vec3;
use sapphire_render::{DirectionalLight, PipelineInventory, VfxLight, VfxShape, VfxSprite};

use crate::vfx::{GREY, Harness, SIDE, assert_near, dot, paths};

/// `vfx.wgsl`'s `VFX_BANDED_KEY`, `VFX_LIGHT_BANDS`, `VFX_RIM` and `VFX_RIM_EDGE`.
const KEY: f32 = 0.675;
const BANDS: f32 = 3.0;
const RIM: f32 = 1.5;
const RIM_EDGE: f32 = 0.4;

/// The puff's albedo, its half-width and its distance down -Z: it fills the middle three quarters of the frame.
const ALBEDO: Vec3 = Vec3::new(0.6, 0.3, 0.1);
const HALF: f32 = 3.0;
const DEPTH: f32 = 4.0;

/// A covering banded puff, the camera's way.
fn puff() -> VfxSprite {
    VfxSprite { additive: 0.0, light: VfxLight::Banded, ..dot(Vec3::new(0.0, 0.0, -DEPTH), HALF, ALBEDO) }
}

/// The CPU model: what pixel `(x, y)` shows of [`puff`] under a white key light of intensity 1 from `toward` (the
/// way from the puff to the light) and no ambient; whether it's far enough from a band's edge, a rim's edge and the
/// shape's own edge for an 8-bit frame to hold it to the model; and whether it lies in a rim.
fn modelled((x, y): (u32, u32), toward: Vec3) -> (Vec3, bool, bool) {
    // Through 90° at `DEPTH`, the frame is `DEPTH` meters each side of its middle.
    let half_frame = SIDE as f32 / 2.0;
    let world = |pixel: u32| (pixel as f32 + 0.5 - half_frame) / half_frame * DEPTH;
    let p = glam::Vec2::new(world(x), -world(y)) / HALF;
    let coverage = VfxShape::SoftDot.coverage(p.x * 0.5 + 0.5, p.y * 0.5 + 0.5);
    let on_ball = p / p.length().max(1.0);
    let normal = on_ball.extend((1.0 - on_ball.length_squared()).max(0.0).sqrt());
    // The quad's frame here is the world's: across +X, along +Y, toward the camera +Z.
    let facing = normal.dot(toward) * 0.5 + 0.5;
    let edges = [1.0 / BANDS, 2.0 / BANDS];
    let tone = 1.0 + edges.iter().filter(|&&edge| facing > edge).count() as f32;
    let behind = smoothstep(0.0, 0.5, -toward.z);
    let rim = if coverage < RIM_EDGE { behind * RIM } else { 0.0 };
    let light = coverage * ALBEDO * KEY * (tone / BANDS + rim);
    let clear = edges.iter().all(|edge| (facing - edge).abs() > 0.06)
        && (coverage - RIM_EDGE).abs() > 0.06
        && coverage > 0.05;
    (light + (1.0 - coverage) * Vec3::splat(GREY), clear, rim > 0.0)
}

fn smoothstep(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// A frame of [`puff`] lit from `toward` alone, checked against the model at every pixel it holds clear of an edge:
/// how many tones those pixels showed, and how many lay in its rim.
fn holds_to_the_model(harness: &mut Harness, toward: Vec3, what: &str) -> (usize, usize) {
    let frame = harness.render(|packet| {
        packet.sun = DirectionalLight { direction: -toward, color: Vec3::ONE, intensity: 1.0 };
        packet.ambient.intensity = 0.0;
        packet.vfx.sprites.push(puff());
    });
    assert_eq!(harness.renderer.stats().vfx.banded_sprites, 1, "{what}");
    let (mut tones, mut rims) = (Vec::new(), 0);
    for y in (2..SIDE - 2).step_by(3) {
        for x in (2..SIDE - 2).step_by(3) {
            let (expected, clear, rimmed) = modelled((x, y), toward);
            if !clear {
                continue;
            }
            assert_near(frame.linear((x, y)), expected, &format!("{what}, pixel ({x}, {y})"));
            rims += usize::from(rimmed);
            let tone = (expected.x * 100.0).round() as i32;
            if !tones.contains(&tone) {
                tones.push(tone);
            }
        }
    }
    (tones.len(), rims)
}

/// Lit from the side, the puff takes the key light in three bands across it, each where the CPU model puts it; from
/// in front it takes no rim, and from behind its coverage's edge is lit as one.
#[test]
#[ignore = "needs a GPU"]
fn banded_light_falls_in_its_steps_and_the_rim_only_from_behind() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let (tones, rims) = holds_to_the_model(&mut harness, Vec3::X, &format!("{path}: from the side"));
        assert!(tones >= 3, "{path}: from the side, every band shows ({tones} values)");
        assert_eq!(rims, 0, "{path}: no rim from the side");
        let (_, rims) = holds_to_the_model(&mut harness, Vec3::Z, &format!("{path}: from in front"));
        assert_eq!(rims, 0, "{path}: no rim from in front");
        let (_, rims) = holds_to_the_model(&mut harness, Vec3::NEG_Z, &format!("{path}: from behind"));
        assert!(rims > 10, "{path}: from behind, its edge is a rim ({rims} pixels)");
    }
}

/// With the banded variant built, a frame with no banded sprite draws to the byte as it does on a renderer that
/// never built it: the plain pipelines draw it, their program unchanged. A lit sprite stays lit, smoothly.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_without_bands_draws_to_the_byte_through_the_plain_pipelines() {
    for (path, settings) in paths() {
        let (mut banded, mut twin) = (Harness::new(settings), Harness::new(settings));
        let declared =
            PipelineInventory { effects: true, effect_bands: true, ..PipelineInventory::default() };
        banded.renderer.prewarm(&declared);
        twin.renderer.prewarm(&PipelineInventory { effects: true, ..PipelineInventory::default() });
        let lit = VfxSprite { light: VfxLight::Lit, ..puff() };
        let spark = dot(Vec3::new(1.0, 0.5, -3.0), 0.5, Vec3::new(2.0, 1.0, 0.3));
        for frame in 0..3 {
            let fill = |packet: &mut sapphire_render::FramePacket| {
                packet.sun = DirectionalLight { direction: Vec3::NEG_X, color: Vec3::ONE, intensity: 1.0 };
                packet.vfx.sprites.extend([lit, spark]);
            };
            let (shown, plain) = (banded.render(fill), twin.render(fill));
            assert!(shown.pixels == plain.pixels, "{path}: frame {frame}");
            assert_eq!(banded.renderer.stats().vfx.banded_sprites, 0, "{path}");
        }
    }
}

/// A load that declares bands builds the banded variant's colour pipeline ahead (and the textured one's with
/// sheets), so a banded sprite's first frame builds nothing; one that doesn't builds it on that frame.
#[test]
#[ignore = "needs a GPU"]
fn a_load_with_bands_builds_the_banded_variant_ahead() {
    for (path, settings) in paths() {
        let mut declared = Harness::new(settings);
        let bands = PipelineInventory { effects: true, effect_bands: true, ..PipelineInventory::default() };
        declared.renderer.prewarm(&bands);
        assert_eq!(declared.renderer.stats().vfx.pipelines, 3, "{path}: the plain two and the banded colour");
        let before = declared.renderer.stats().pipelines.first_use_builds;
        declared.render(|packet| packet.vfx.sprites.push(puff()));
        assert_eq!(
            declared.renderer.stats().pipelines.first_use_builds,
            before,
            "{path}: nothing on the frame"
        );
        assert_eq!(declared.renderer.stats().vfx.banded_sprites, 1, "{path}");

        let mut both = Harness::new(settings);
        both.renderer.prewarm(&PipelineInventory { effect_sheets: true, ..bands.clone() });
        assert_eq!(both.renderer.stats().vfx.pipelines, 6, "{path}: and the textured three");

        let mut bare = Harness::new(settings);
        bare.renderer.prewarm(&PipelineInventory { effects: true, ..PipelineInventory::default() });
        let before = bare.renderer.stats().pipelines.first_use_builds;
        bare.render(|packet| packet.vfx.sprites.push(puff()));
        assert_eq!(
            bare.renderer.stats().pipelines.first_use_builds,
            before + 1,
            "{path}: undeclared, on the frame"
        );
    }
}
