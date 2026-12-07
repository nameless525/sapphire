//! Falling rain and snow (M6 W6): a declared pipeline means the first rainy frame builds nothing; a dry frame
//! adds no pass and draws nothing; under temporal AA rain draws after the resolve, never into the history, so
//! the frame after it stops is byte for byte a frame that never saw it; and a tier change in place draws it as
//! the new tier does. Run with
//! `cargo test -p sapphire_render --test gpu precipitation:: -- --ignored --test-threads=1`.
//!
//! Over [`vfx`](super::vfx)'s harness: a flat grey sky, the camera at the origin looking down -Z.

use glam::Vec3;
use sapphire_look::{Precipitation, PrecipitationKind};
use sapphire_render::{FramePacket, PipelineInventory};

use super::vfx::{Harness, flat_settings, paths, temporal_settings};

/// Rain at its heaviest, as the kind's authored look.
const RAIN: Precipitation =
    Precipitation { kind: PrecipitationKind::Rain, density: 1.0, size: 1.0, speed: 1.0 };

fn rain(packet: &mut FramePacket) {
    packet.precipitation.layers[0] = Some(RAIN);
}

/// The pixels two frames differ in.
fn differing(a: &[[u8; 4]], b: &[[u8; 4]]) -> usize {
    a.iter().zip(b).filter(|(a, b)| a != b).count()
}

#[test]
#[ignore = "needs a GPU"]
fn a_declared_pipeline_builds_nothing_at_the_first_rain() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        harness.render(|_| {});
        let before = harness.render_pipelines();
        assert_eq!(harness.renderer.stats().precipitation.pipelines, 0, "{path}: nothing until declared");
        let built = harness
            .renderer
            .prewarm(&PipelineInventory { precipitation: true, ..PipelineInventory::default() });
        assert!(built > 0, "{path}: the declaration builds the pipeline");
        let declared = harness.render_pipelines();
        assert!(declared > before, "{path}");
        let builds = harness.renderer.stats().pipelines.first_use_builds;
        harness.render(rain);
        let stats = harness.renderer.stats();
        assert_eq!(stats.precipitation.pipelines, 1, "{path}: the declared one");
        assert_eq!(harness.render_pipelines(), declared, "{path}: none at the first rainy frame");
        assert_eq!(stats.pipelines.first_use_builds, builds, "{path}: and no first use");
        assert!(stats.precipitation.drops > 0 && stats.precipitation.layers == 1, "{path}: {stats:?}");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_dry_frame_adds_no_pass_and_draws_nothing() {
    for (path, settings) in paths() {
        let mut harness = Harness::new(settings);
        harness.add_wall(-5.0, Vec3::new(0.05, 0.1, 0.05));
        for _ in 0..2 {
            harness.render(|_| {});
        }
        let (pipelines, passes) = (harness.render_pipelines(), harness.graph.stats().passes);
        let dry = harness.render(|_| {});
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass");
        assert_eq!(harness.render_pipelines(), pipelines, "{path}: no pipeline");
        let stats = harness.renderer.stats().precipitation;
        assert_eq!((stats.layers, stats.drops, stats.passes, stats.pipelines), (0, 0, 0, 0), "{path}");

        let wet = harness.render(rain);
        // A pass of its own only after the resolve; without temporal AA it draws at the main pass's end.
        let stats = harness.renderer.stats().precipitation;
        assert!(stats.drops > 0, "{path}: rain draws");
        assert_eq!(stats.passes, u32::from(settings.temporal), "{path}: its passes");
        assert!(differing(&wet.pixels, &dry.pixels) > 0, "{path}: and shows");
        // Dry again: no pass. Without temporal AA, the frame as it was; with it, the history keeps settling
        // frame to frame, so that it never held the rain is the next test's, beside a renderer that saw none.
        let again = harness.render(|_| {});
        assert_eq!(harness.renderer.stats().precipitation.passes, 0, "{path}");
        assert_eq!(harness.graph.stats().passes, passes, "{path}: no pass again");
        if !settings.temporal {
            assert_eq!(differing(&again.pixels, &dry.pixels), 0, "{path}");
        }
    }
}

/// Rain under temporal AA draws after the resolve, so the history never holds a drop: once it stops, the frame
/// is byte for byte what a renderer that never saw rain shows.
#[test]
#[ignore = "needs a GPU"]
fn rain_under_temporal_aa_leaves_the_history_untouched() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let mut clean = Harness::new(temporal_settings());
    let mut rained = Harness::new(temporal_settings());
    clean.add_wall(-5.0, wall);
    rained.add_wall(-5.0, wall);
    let mut shown = 0;
    for _ in 0..6 {
        let a = clean.render(|_| {});
        let b = rained.render(rain);
        shown = shown.max(differing(&a.pixels, &b.pixels));
    }
    assert!(shown > 0, "the rain showed");
    for _ in 0..3 {
        let (a, b) = (clean.render(|_| {}), rained.render(|_| {}));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "the frames after the rain");
    }
}

/// A tier change in place builds the rain's pass for the new tier (M6 W6), off the frame: from one with temporal
/// AA to one without, it draws at the main pass's end, byte for byte as a renderer made at that tier does, where
/// the pass it had drew after a resolve the new tier hasn't got; and back, after the resolve again. No frame after
/// either change builds a pipeline.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_in_place_draws_the_rain_as_the_new_tier_does() {
    let wall = Vec3::new(0.05, 0.1, 0.05);
    let declared = PipelineInventory { precipitation: true, ..PipelineInventory::default() };
    let mut changed = Harness::new(temporal_settings());
    let mut made = Harness::new(flat_settings());
    for harness in [&mut changed, &mut made] {
        harness.add_wall(-5.0, wall);
        harness.renderer.prewarm(&declared);
        harness.render(rain);
    }
    changed.change_tier(flat_settings());
    let builds = changed.renderer.stats().pipelines.first_use_builds;
    for _ in 0..2 {
        let (a, b) = (changed.render(rain), made.render(rain));
        assert_eq!(differing(&a.pixels, &b.pixels), 0, "drawn as the tier without temporal AA draws it");
    }
    let stats = changed.renderer.stats();
    assert_eq!(stats.precipitation.passes, 0, "at the main pass's end");
    assert!(stats.precipitation.drops > 0, "{stats:?}");
    assert_eq!(stats.pipelines.first_use_builds, builds, "nothing built on a frame");

    changed.change_tier(temporal_settings());
    changed.render(rain);
    let stats = changed.renderer.stats();
    assert_eq!(stats.precipitation.passes, 1, "after the resolve again");
    assert_eq!(stats.pipelines.first_use_builds, builds, "nothing built on a frame");
}
