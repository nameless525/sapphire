//! Banded light on strips (M6 N6b): a banded strip's key light in three hard steps across its width, read as a tube
//! facing the camera, against a CPU model of the bands and its cross-section; its rim only where the light is behind
//! it; an emissive strip beside it as it draws alone; a frame without one drawing to the byte as it does on a
//! renderer that never built the ribbon path; and a load that declares banded strips building it ahead. Run with
//! `cargo test -p sapphire_render --test gpu vfx_strip_bands:: -- --ignored --test-threads=1`.

use glam::Vec3;
use sapphire_render::{DirectionalLight, FramePacket, PipelineInventory, VfxLight, VfxRibbonPoint};

use crate::vfx::{GREY, Harness, SIDE, TOLERANCE, assert_near, dot, paths};

/// `vfx.wgsl`'s `VFX_BANDED_KEY`, `VFX_LIGHT_BANDS`, `VFX_RIM`, `VFX_RIM_EDGE` and `VFX_BASE_FADE`.
const KEY: f32 = 0.675;
const BANDS: f32 = 3.0;
const RIM: f32 = 1.5;
const RIM_EDGE: f32 = 0.4;
const BASE_FADE: f32 = 0.2;

/// An emitter's strip's cross-section (`sapphire_vfx`'s strips): its core in the middle, 0.18 of its width either
/// side, in a glow reaching its rails.
const CORE_HALF_WIDTH: f32 = 0.18;

/// The strip's albedo, its half-width (its rails at y ± this), its length either side of x 0 and its distance down -Z.
const ALBEDO: Vec3 = Vec3::new(0.6, 0.3, 0.1);
const HALF: f32 = 1.5;
const LENGTH: f32 = 3.0;
const DEPTH: f32 = 4.0;

/// A covering strip, its rails given across Y (its base below), `banded` or not, raised by `rise`.
fn strip(banded: bool, rise: f32) -> [VfxRibbonPoint; 2] {
    let point = |x: f32, ends| VfxRibbonPoint {
        base: Vec3::new(x, rise - HALF, -DEPTH),
        tip: Vec3::new(x, rise + HALF, -DEPTH),
        color: ALBEDO,
        alpha: 1.0,
        core: ALBEDO,
        core_position: 0.5,
        core_half_width: CORE_HALF_WIDTH,
        glow_reach: 0.5,
        additive: 0.0,
        soft: 1e-3,
        half_width: 0.0,
        ends,
        banded,
    };
    [point(-LENGTH, false), point(LENGTH, true)]
}

/// Through 90° at `DEPTH`, the frame is `DEPTH` meters each side of its middle: the world's y of row `y`.
fn height_of(y: u32) -> f32 {
    let half_frame = SIDE as f32 / 2.0;
    -(y as f32 + 0.5 - half_frame) / half_frame * DEPTH
}

/// The strip's coverage `t` of the way across it (0 at its base rail), as `vfx_ribbon_shape` draws it away from the
/// core's edge: the core whole, the glow falling away from it to each rail.
fn coverage(t: f32) -> f32 {
    let from_core = (t - 0.5).abs();
    if from_core < CORE_HALF_WIDTH {
        return 1.0;
    }
    let falloff = (1.0 - from_core / 0.5).clamp(0.0, 1.0);
    falloff * falloff * smoothstep(0.0, BASE_FADE, t)
}

fn smoothstep(start: f32, end: f32, x: f32) -> f32 {
    let t = ((x - start) / (end - start)).clamp(0.0, 1.0);
    t * t * (3.0 - 2.0 * t)
}

/// The CPU model: what row `y` shows of [`strip`] at the frame's middle column under a white key light of intensity
/// 1 from `toward` (the way from the strip to the light: across it, `+Y`, its base to its tip, and toward the camera,
/// `+Z`) and no ambient; its tone (1 to 3), whether it's far enough from a band's, the rim's, the core's and the
/// strip's edges for an 8-bit frame to hold it to the model; and whether it lies in a rim. `None` off the strip.
fn modelled(y: u32, toward: Vec3) -> Option<(Vec3, u32, bool, bool)> {
    let t = (height_of(y) + HALF) / (2.0 * HALF);
    if !(0.0..=1.0).contains(&t) {
        return None;
    }
    let covered = coverage(t);
    let across = 2.0 * t - 1.0;
    let normal = glam::Vec2::new(across, (1.0 - across * across).max(0.0).sqrt());
    // Each point's way to the eye is from its middle: from either end, `DEPTH` over its slant.
    let to_eye = toward.z * DEPTH / LENGTH.hypot(DEPTH);
    let facing = normal.dot(glam::Vec2::new(toward.y, to_eye)) * 0.5 + 0.5;
    let edges = [1.0 / BANDS, 2.0 / BANDS];
    let tone = 1 + edges.iter().filter(|&&edge| facing > edge).count() as u32;
    let behind = smoothstep(0.0, 0.5, -to_eye);
    let rim = if covered < RIM_EDGE { behind * RIM } else { 0.0 };
    let light = covered * ALBEDO * KEY * (tone as f32 / BANDS + rim);
    let clear = edges.iter().all(|edge| (facing - edge).abs() > 0.06)
        && (covered - RIM_EDGE).abs() > 0.06
        && ((t - 0.5).abs() - CORE_HALF_WIDTH).abs() > 0.05
        && covered > 0.05;
    Some((light + (1.0 - covered) * Vec3::splat(GREY), tone, clear, rim > 0.0))
}

/// A frame of a banded [`strip`] lit from `toward` alone, checked against the model at every row of its middle column
/// it holds clear of an edge: how many of those rows showed each tone, and how many lay in its rim.
fn holds_to_the_model(harness: &mut Harness, toward: Vec3, what: &str) -> ([usize; 3], usize) {
    let frame = harness.render(|packet| {
        packet.sun = DirectionalLight { direction: -toward, color: Vec3::ONE, intensity: 1.0 };
        packet.ambient.intensity = 0.0;
        packet.vfx.ribbon_points.extend(strip(true, 0.0));
    });
    let stats = harness.renderer.stats().vfx;
    assert_eq!((stats.banded_strips, stats.banded_sprites), (1, 0), "{what}");
    let (mut tones, mut rims) = ([0; 3], 0);
    for y in 0..SIDE {
        let Some((expected, tone, clear, rimmed)) = modelled(y, toward) else { continue };
        if !clear {
            continue;
        }
        for x in [SIDE / 2 - 20, SIDE / 2, SIDE / 2 + 20] {
            assert_near(frame.linear((x, y)), expected, &format!("{what}, pixel ({x}, {y})"));
        }
        tones[tone as usize - 1] += 1;
        rims += usize::from(rimmed);
    }
    (tones, rims)
}

/// Lit across its width, the strip takes the key light in three bands, each where the CPU model puts it, the same
/// along its length; from in front it takes no rim, and from behind its glow's edge is lit as one.
#[test]
#[ignore = "needs a GPU"]
fn a_banded_strip_steps_in_bands_across_its_width_and_takes_a_rim_only_from_behind() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let (tones, rims) = holds_to_the_model(&mut harness, Vec3::Y, &format!("{path}: across"));
        assert!(tones.iter().all(|&rows| rows >= 3), "{path}: across, every band shows: {tones:?}");
        assert_eq!(rims, 0, "{path}: no rim from the side");
        let (_, rims) = holds_to_the_model(&mut harness, Vec3::Z, &format!("{path}: from in front"));
        assert_eq!(rims, 0, "{path}: no rim from in front");
        let (_, rims) = holds_to_the_model(&mut harness, Vec3::NEG_Z, &format!("{path}: from behind"));
        assert!(rims >= 4, "{path}: from behind, its edges are a rim ({rims} rows)");
    }
}

/// An emissive strip draws as it did beside a banded one, through the ribbon path, as it does alone through the plain
/// pipelines: to within the 8-bit frame's step, at every pixel of its own.
#[test]
#[ignore = "needs a GPU"]
fn an_emissive_strip_beside_a_banded_one_draws_as_it_does_alone() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        let lit = |packet: &mut FramePacket| {
            packet.sun = DirectionalLight { direction: Vec3::NEG_Y, color: Vec3::ONE, intensity: 1.0 };
        };
        // The emissive strip above the middle, the banded one well below it.
        let emissive = strip(false, 2.0).map(|point| VfxRibbonPoint { additive: 1.0, ..point });
        let alone = harness.render(|packet| {
            lit(packet);
            packet.vfx.ribbon_points.extend(emissive);
        });
        assert_eq!(harness.renderer.stats().vfx.banded_strips, 0, "{path}");
        let beside = harness.render(|packet| {
            lit(packet);
            packet.vfx.ribbon_points.extend(emissive);
            packet.vfx.ribbon_points.extend(strip(true, -2.4));
        });
        assert_eq!(harness.renderer.stats().vfx.banded_strips, 1, "{path}");
        let mut compared = 0;
        for y in 0..SIDE {
            if height_of(y) < 0.6 {
                continue;
            }
            for x in (4..SIDE - 4).step_by(4) {
                let (a, b) = (alone.linear((x, y)), beside.linear((x, y)));
                assert!((a - b).abs().max_element() < TOLERANCE, "{path}: ({x}, {y}) {a} against {b}");
                compared += usize::from(a != Vec3::splat(GREY));
            }
        }
        assert!(compared > 100, "{path}: the emissive strip's pixels ({compared})");
    }
}

/// With the ribbon path built, a frame with no banded strip draws to the byte as it does on a renderer that never
/// built it: an emissive strip and a banded sprite take the banded variant without it, and an emissive strip alone
/// the plain pipelines, their programs unchanged.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_without_banded_strips_draws_to_the_byte_as_before() {
    for (path, settings) in paths() {
        let (mut built, mut twin) = (Harness::new(settings), Harness::new(settings));
        let bands = PipelineInventory { effects: true, effect_bands: true, ..PipelineInventory::default() };
        built.renderer.prewarm(&PipelineInventory { effect_strip_bands: true, ..bands.clone() });
        twin.renderer.prewarm(&bands);
        let puff = sapphire_render::VfxSprite {
            additive: 0.0,
            light: VfxLight::Banded,
            ..dot(Vec3::new(1.5, -1.0, -3.0), 1.0, ALBEDO)
        };
        for (frame, with_puff) in [(0, true), (1, false), (2, true)] {
            let fill = |packet: &mut FramePacket| {
                packet.sun = DirectionalLight { direction: Vec3::NEG_X, color: Vec3::ONE, intensity: 1.0 };
                packet.vfx.ribbon_points.extend(strip(false, 1.0));
                if with_puff {
                    packet.vfx.sprites.push(puff);
                }
            };
            let (shown, plain) = (built.render(fill), twin.render(fill));
            assert!(shown.pixels == plain.pixels, "{path}: frame {frame}");
            assert_eq!(built.renderer.stats().vfx.banded_strips, 0, "{path}");
        }
    }
}

/// A load that declares banded strips builds the ribbon path's colour pipeline ahead (and the textured one's with
/// sheets), so a banded strip's first frame builds nothing; one that declares only banded sprites builds none of it,
/// and its first banded strip builds it on that frame.
#[test]
#[ignore = "needs a GPU"]
fn a_load_with_banded_strips_builds_the_ribbon_path_ahead_and_no_other_does() {
    for (path, settings) in paths() {
        let mut declared = Harness::new(settings);
        let strips =
            PipelineInventory { effects: true, effect_strip_bands: true, ..PipelineInventory::default() };
        declared.renderer.prewarm(&strips);
        assert_eq!(declared.renderer.stats().vfx.pipelines, 3, "{path}: the plain two and the ribbon path's");
        let before = declared.renderer.stats().pipelines.first_use_builds;
        declared.render(|packet| packet.vfx.ribbon_points.extend(strip(true, 0.0)));
        assert_eq!(
            declared.renderer.stats().pipelines.first_use_builds,
            before,
            "{path}: nothing on the frame"
        );
        assert_eq!(declared.renderer.stats().vfx.banded_strips, 1, "{path}");

        let mut both = Harness::new(settings);
        both.renderer.prewarm(&PipelineInventory { effect_sheets: true, ..strips.clone() });
        assert_eq!(both.renderer.stats().vfx.pipelines, 6, "{path}: and the textured three");

        let mut sprites = Harness::new(settings);
        let bands = PipelineInventory { effects: true, effect_bands: true, ..PipelineInventory::default() };
        sprites.renderer.prewarm(&bands);
        assert_eq!(
            sprites.renderer.stats().vfx.pipelines,
            3,
            "{path}: no ribbon path for banded sprites alone"
        );
        let before = sprites.renderer.stats().pipelines.first_use_builds;
        sprites.render(|packet| packet.vfx.ribbon_points.extend(strip(false, 0.0)));
        assert_eq!(sprites.renderer.stats().pipelines.first_use_builds, before, "{path}: an emissive strip");
        sprites.render(|packet| packet.vfx.ribbon_points.extend(strip(true, 0.0)));
        assert_eq!(
            sprites.renderer.stats().pipelines.first_use_builds,
            before + 1,
            "{path}: undeclared, on the frame"
        );
    }
}
