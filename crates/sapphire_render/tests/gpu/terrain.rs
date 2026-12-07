//! Terrain in the frame (M6 W13a): a renderer never given terrain builds nothing of it; given some, it draws
//! the ground in the main pass in each cell's layer colour and in the scene prepass, counts its patches, pages
//! and walk, and given none again draws none. Run with
//! `cargo test -p sapphire_render --test gpu terrain:: -- --ignored --test-threads=1`.
//!
//! The scenes are `vfx`'s: linear values as they are, over a flat grey sky. The camera stands over the middle of
//! a gently rolling terrain of four by four cells, looking down at it.

use glam::Vec3;
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::terrain::{TerrainShape, TerrainTile, TerrainTiles};
use sapphire_render::{
    CameraData, DirectionalLight, FramePacket, MainDepth, Msaa, PipelineInventory, RenderSettings, ViewData,
};

use super::vfx::{GREY, Harness, SIDE, flat_settings, temporal_settings};

/// Four by four cells of 32 m at 1 m, from cell (−2, −2): the middle at the origin.
const SHAPE: TerrainShape = TerrainShape {
    first: [-2, -2],
    cells: [4, 4],
    cell_size: 32.0,
    spacing: 1.0,
    height_min: -16.0,
    height_max: 48.0,
};

/// Each cell's layer: its column's, so the ground reads in three bands of colour along X (one repeated).
const LAYERS: [[f32; 3]; 3] = [[0.8, 0.1, 0.1], [0.1, 0.8, 0.1], [0.1, 0.1, 0.8]];

/// Rolling ground about 0 m, the samples' raw heights.
fn raw([i, j]: [u32; 2]) -> u16 {
    let [x, z] = [i, j].map(|value| value as f64);
    let metres = 1.5 * (x / 9.0).sin() * (z / 11.0).cos();
    ((metres + 16.0) / 64.0 * 65535.0).round() as u16
}

fn terrain() -> TerrainTiles {
    let side = SHAPE.side();
    let mut tiles = Vec::new();
    for z in 0..SHAPE.cells[1] {
        for x in 0..SHAPE.cells[0] {
            let origin = [x, z].map(|cell| cell * (side - 1));
            let samples = (0..side).flat_map(|j| (0..side).map(move |i| [origin[0] + i, origin[1] + j]));
            let heights = samples.map(raw).collect::<Vec<_>>();
            tiles.push(TerrainTile { control: vec![x % 3; heights.len()], heights });
        }
    }
    TerrainTiles { shape: SHAPE, tiles, layers: LAYERS.to_vec() }
}

/// Over the middle, 40 m up, looking down at the ground 30 m ahead along −Z.
fn camera() -> CameraData {
    CameraData::look_at(
        Vec3::new(0.0, 40.0, 10.0),
        Vec3::new(0.0, 0.0, -20.0),
        Vec3::Y,
        std::f32::consts::FRAC_PI_2,
        1.0,
        0.05,
    )
}

/// The frame: from [`camera`], under a white sun straight down.
fn view(packet: &mut FramePacket) {
    packet.views[0] = ViewData::new(camera());
    packet.sun = DirectionalLight::default();
}

#[test]
#[ignore = "needs a GPU"]
fn terrain_draws_each_cells_layer_in_the_main_pass_and_counts_its_patches() {
    for (path, settings) in [
        ("no MSAA", flat_settings()),
        ("4x MSAA", RenderSettings { msaa: Msaa::X4, bloom_levels: 5, ..RenderSettings::default() }),
        ("temporal AA, with the scene prepass", temporal_settings()),
    ] {
        let mut harness = Harness::new(settings);
        let frame = harness.render(view);
        let stats = harness.renderer.stats();
        assert_eq!(stats.terrain_pipelines, 0, "{path}: no terrain, no pipeline");
        assert_eq!(stats.terrain.patches_drawn(), 0, "{path}");
        assert!(frame.linear((SIDE / 2, SIDE - 4)).abs_diff_eq(Vec3::splat(GREY), 0.02), "{path}: sky alone");

        harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
        let built = harness.renderer.stats().pipelines.first_use_builds;
        // Lit by a white sun and the sky's grey hemisphere, a pixel's colour is its layer's, scaled.
        let mut frame = harness.render(view);
        if settings.temporal {
            // Temporal AA's first frame has no history; the second resolves the ground as it lies.
            frame = harness.render(view);
        }
        let stats = harness.renderer.stats();
        // The main pass's and the prepass's, and the cascades' caster with shadows on.
        assert_eq!(stats.terrain_pipelines, 2 + u32::from(settings.shadows.is_some()), "{path}");
        if settings.shadows.is_some() {
            assert!(stats.terrain.cast_patches > 0, "{path}: the cascades cast it");
        }
        assert_eq!(stats.pipelines.first_use_builds, built, "{path}: a frame of terrain builds nothing");
        assert!(
            stats.terrain.patches[0] > 0 && stats.terrain.patches_drawn() > stats.terrain.patches[0],
            "{path}"
        );
        assert!(stats.terrain.pages_resident > 0, "{path}: {:?}", stats.terrain);
        let mut dominant = [0u32; 3];
        for y in SIDE / 2..SIDE {
            for x in 0..SIDE {
                let colour = frame.linear((x, y));
                assert!(
                    !colour.abs_diff_eq(Vec3::splat(GREY), 0.01),
                    "{path}: sky at ({x}, {y}) under the ground"
                );
                let channels = colour.to_array();
                let most = (0..3).max_by(|&a, &b| channels[a].total_cmp(&channels[b])).expect("three");
                dominant[most] += 1;
            }
        }
        assert!(dominant.iter().all(|&count| count > 100), "{path}: every layer shows ({dominant:?})");

        harness.renderer.set_terrain(None).expect("none");
        let frame = harness.render(view);
        let frame = if settings.temporal { harness.render(view) } else { frame };
        let stats = harness.renderer.stats();
        assert_eq!((stats.terrain_pipelines, stats.terrain.patches_drawn()), (0, 0), "{path}");
        assert!(frame.linear((SIDE / 2, SIDE - 4)).abs_diff_eq(Vec3::splat(GREY), 0.02), "{path}: gone");
    }
}

#[test]
#[ignore = "needs a GPU"]
fn terrain_the_tier_cant_hold_is_refused_and_the_renderer_keeps_none() {
    let mut harness = Harness::new(flat_settings());
    let mut settings = flat_settings();
    settings.terrain.pages = 2;
    let mut small = Harness::new(settings);
    assert!(small.renderer.set_terrain(Some(terrain())).is_err(), "two pages can't hold an eye's reach");
    assert_eq!(small.renderer.stats().terrain_pipelines, 0);
    let mut torn = terrain();
    torn.tiles[3].heights.pop();
    assert!(harness.renderer.set_terrain(Some(torn)).is_err());
    let frame = harness.render(view);
    assert_eq!(harness.renderer.stats().terrain_pipelines, 0);
    assert!(frame.linear((SIDE / 2, SIDE - 4)).abs_diff_eq(Vec3::splat(GREY), 0.02));
}

/// A tier changed in place (M4 T3) keeps the terrain: laid out again on the new tier's levels and pages and
/// drawn through pipelines the tier's build built for its target. From Desktop-High (no MSAA) to Mobile-High
/// (4x MSAA, half the pages, a level fewer), with no device error and nothing built on the frame.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_in_place_keeps_the_terrain_on_the_new_tiers_target() {
    let table = TierTable::shipped();
    let mut harness = Harness::new(table.get(TierId::DesktopHigh).render_settings());
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    let errors = harness.gpu.errors();
    let mobile = table.get(TierId::MobileHigh).render_settings();
    assert_eq!(mobile.msaa, Msaa::X4, "a tier of another sample count");
    harness.change_tier(mobile);
    assert!(harness.renderer.has_terrain(), "the terrain went over");
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(view);
    let stats = harness.renderer.stats();
    assert_eq!(harness.gpu.errors(), errors, "drawn through pipelines of the new target");
    assert_eq!(stats.pipelines.first_use_builds, built, "the tier's build built terrain's pipelines");
    assert!(stats.terrain.patches_drawn() > 0, "{:?}", stats.terrain);
    assert!(stats.terrain.pages_resident <= mobile.terrain.pages, "{:?}", stats.terrain);

    // A tier whose pages can't hold the terrain is refused, and the live renderer goes on as it was.
    let mut small = table.get(TierId::DesktopHigh).render_settings();
    small.terrain.pages = 2;
    let mut build = harness.renderer.build_tier(&harness.gpu, small).expect("builds");
    while !build.is_ready() {
        std::thread::sleep(std::time::Duration::from_millis(20));
    }
    let refused = harness.renderer.take_tier(build, None).expect_err("two pages can't hold it");
    assert!(matches!(refused, sapphire_render::TierRefused::Terrain(_)), "{refused}");
    assert!(harness.renderer.has_terrain());
    assert_eq!(harness.renderer.settings().msaa, Msaa::X4, "the live tier stays");
    harness.render(view);
    assert_eq!(harness.gpu.errors(), errors);
}

/// Every pipeline family's debts (M6 W13a): a warm-up that declares terrain builds all of it, so setting the
/// terrain and drawing it builds nothing; and where the main pass tests `Equal` against the prepass's depth (M6
/// F5), terrain keeps it so, drawing through its `Equal` twin.
#[test]
#[ignore = "needs a GPU"]
fn a_warm_up_declaring_terrain_builds_it_and_its_twin_keeps_the_prepasss_depth() {
    let settings = RenderSettings { main_depth: MainDepth::FromPrepass, ..temporal_settings() };
    let mut harness = Harness::new(settings);
    harness.render(view);
    let built =
        harness.renderer.prewarm(&PipelineInventory { terrain: true, ..PipelineInventory::default() });
    assert!(built > 0, "the warm-up built terrain's pipelines");
    let before = harness.renderer.stats().pipelines.first_use_builds;
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    let frame = harness.render(view);
    let stats = harness.renderer.stats();
    assert_eq!(stats.pipelines.first_use_builds, before, "set and drawn with nothing built");
    // The main pass tests `Equal` against the prepass's depth only on a device with 32-bit depth and a stencil.
    let ties = harness.gpu.caps().depth32float_stencil8;
    assert_eq!(stats.main_depth, if ties { MainDepth::FromPrepass } else { MainDepth::Own });
    // The main pass's, the prepass's, the caster with shadows on and, where the main pass may test `Equal`, the
    // twin.
    let casts = u32::from(harness.renderer.settings().shadows.is_some());
    assert_eq!(stats.terrain_pipelines, 2 + casts + u32::from(ties));
    for y in SIDE / 2..SIDE {
        for x in (0..SIDE).step_by(7) {
            assert!(
                !frame.linear((x, y)).abs_diff_eq(Vec3::splat(GREY), 0.01),
                "sky at ({x}, {y}) under the ground"
            );
        }
    }
}
