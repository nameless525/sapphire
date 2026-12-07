//! Terrain in the frame (M6 W13a): a renderer never given terrain builds nothing of it; given some, it draws
//! the ground in the main pass in each cell's layer colour and in the scene prepass, counts its patches, pages
//! and walk, and given none again draws none. Run with
//! `cargo test -p sapphire_render --test gpu terrain:: -- --ignored --test-threads=1`.
//!
//! The scenes are `vfx`'s: linear values as they are, over a flat grey sky. The camera stands over the middle of
//! a gently rolling terrain of four by four cells, looking down at it.

use glam::Vec3;
use sapphire_render::terrain::{TerrainShape, TerrainTile, TerrainTiles};
use sapphire_render::{CameraData, DirectionalLight, FramePacket, Msaa, RenderSettings, ViewData};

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
        assert_eq!(stats.terrain_pipelines, 2, "{path}");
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
