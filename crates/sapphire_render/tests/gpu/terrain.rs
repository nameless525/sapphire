//! Terrain in the frame (M6 W13a): a renderer never given terrain builds nothing of it; given some, it draws
//! the ground in the main pass in each cell's layer colour and in the scene prepass, counts its patches, pages
//! and walk, and given none again draws none. Its look (M6 W13b): holes, the Mobile-Low remap, the blend held to
//! a CPU model of it, the slope rule's switch, and terrain in the debug views; the broader sample and terrain's edges
//! in the wireframe (M6 W13c); a lamp's light on the per-object path (M6 W13d); the nature walk lamp's soft warm
//! pool (M6 V10c). Run with
//! `cargo test -p sapphire_render --test gpu terrain:: -- --ignored --test-threads=1`.
//!
//! The scenes are `vfx`'s: linear values as they are, over a flat grey sky. The camera stands over the middle of
//! a gently rolling terrain of four by four cells, looking down at it.

use std::sync::Arc;

use glam::{Mat4, Quat, Vec3};
use sapphire_assets::material::{AnimeCharacterMaterial, CharacterRegion, LightSplit, Outline, Rim};
use sapphire_render::debug_view::{WIREFRAME_TONES, heat, overdraw_position, region_color};
use sapphire_render::precipitation::encode_height;
use sapphire_render::quality::{TierId, TierTable};
use sapphire_render::terrain::{TerrainLook, TerrainShape, TerrainTile, TerrainTiles};
use sapphire_render::{
    CameraData, CharacterBody, CharacterFace, CharacterInstance, CharacterLighting, DebugView,
    DirectionalLight, FramePacket, InstanceId, LightKind, LightPath, LocalLight, MainDepth, MaterialDrive,
    MeshInstance, Msaa, PipelineInventory, PrecipitationFrame, RenderSettings, RenderStats, ShaderFile,
    ShaderSources, ShadowSettings, ShelterMap, SnowPressSettings, StormDeck, StormSky, ViewData,
};

use super::vfx::{GREY, Harness, SIDE, flat_settings, temporal_settings, wall};

/// Four by four cells of 32 m at 1 m, from cell (−2, −2): the middle at the origin.
const SHAPE: TerrainShape = TerrainShape {
    first: [-2, -2],
    cells: [4, 4],
    cell_size: 32.0,
    spacing: 1.0,
    height_min: -16.0,
    height_max: 48.0,
};

/// [`SHAPE`]'s ground with its samples 2 m apart, as the phones' cook has them (M6 W21): two by two cells of 64 m.
const WIDE_SHAPE: TerrainShape =
    TerrainShape { first: [-1, -1], cells: [2, 2], cell_size: 64.0, spacing: 2.0, ..SHAPE };

/// Each cell's layer: its column's, so the ground reads in three bands of colour along X (one repeated). Each
/// layer's albedo is a texel of its colour, sRGB.
const LAYERS: [[u8; 3]; 3] = [[230, 90, 90], [90, 230, 90], [90, 90, 230]];

/// Rolling ground about 0 m, the samples' raw heights.
fn raw([i, j]: [u32; 2]) -> u16 {
    let [x, z] = [i, j].map(|value| value as f64);
    let metres = 1.5 * (x / 9.0).sin() * (z / 11.0).cos();
    ((metres + 16.0) / 64.0 * 65535.0).round() as u16
}

pub(super) fn terrain() -> TerrainTiles {
    let side = SHAPE.side();
    let mut tiles = Vec::new();
    for z in 0..SHAPE.cells[1] {
        for x in 0..SHAPE.cells[0] {
            let origin = [x, z].map(|cell| cell * (side - 1));
            let samples = (0..side).flat_map(|j| (0..side).map(move |i| [origin[0] + i, origin[1] + j]));
            let heights = samples.map(raw).collect::<Vec<_>>();
            let tint = vec![[255; 4]; heights.len()];
            tiles.push(TerrainTile { control: vec![x % 3; heights.len()], tint, heights });
        }
    }
    TerrainTiles { shape: SHAPE, tiles, look: TerrainLook::plain(&LAYERS) }
}

/// [`terrain`] with a hole 6 m square where [`camera`] looks, `x` −3 to 3 m and `z` −23 to −17 m: each
/// square's hole bit on its −X −Z sample, as the field keys it (M6 W13b).
fn holed() -> TerrainTiles {
    let mut tiles = terrain();
    let side = SHAPE.side();
    let corner = SHAPE.corner();
    for z in -23..-17 {
        for x in -3..3 {
            let sample = [x as f32 - corner[0], z as f32 - corner[1]].map(|at| at as u32);
            let cell = sample.map(|at| at / (side - 1));
            let local = [sample[0] - cell[0] * (side - 1), sample[1] - cell[1] * (side - 1)];
            let tile = &mut tiles.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize];
            tile.control[(local[1] * side + local[0]) as usize] |= 1 << 16;
        }
    }
    tiles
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
        assert_eq!(stats.terrain_pipelines, 2 * (2 + u32::from(settings.shadows.is_some())), "{path}");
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

#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_keeps_a_prefetched_terrains_pipelines_before_the_tiles_arrive() {
    let table = TierTable::shipped();
    for (from, to) in [
        (TierId::DesktopLow, TierId::DesktopHigh),
        (TierId::DesktopHigh, TierId::DesktopLow),
        (TierId::MobileLow, TierId::MobileHigh),
        (TierId::MobileHigh, TierId::MobileLow),
    ] {
        let mut harness = Harness::new(table.get(from).render_settings());
        harness.render(view);
        let next = table.get(to).render_settings();
        harness.renderer.count_hitches_from_now();
        let mut stale = harness.renderer.build_tier(&harness.gpu, next).expect("builds");
        let request =
            harness.renderer.warm(&PipelineInventory { terrain: true, ..PipelineInventory::default() });
        for _ in 0..30_000 {
            if harness.renderer.is_warm(request) && stale.is_ready() {
                break;
            }
            harness.renderer.take_in_warm_up();
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(matches!(harness.renderer.take_tier(stale, None), Err(sapphire_render::TierRefused::Stale)));
        harness.renderer.prewarm(&PipelineInventory {
            terrain: true,
            cover_surfaces: true,
            ..Default::default()
        });
        harness.change_tier(next);
        assert!(!harness.renderer.has_terrain());
        assert!(harness.renderer.is_warm(request));
        let before = harness.renderer.stats().pipelines;
        harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
        harness.render(snowed);
        let after = harness.renderer.stats().pipelines;
        assert_eq!(after.first_use_builds, before.first_use_builds, "{to:?}");
        assert_eq!(after.frame_thread_builds, before.frame_thread_builds, "{to:?}");
    }
}

/// Shaders edited and put back (a development build's reload), then a tier changed in place: the terrain goes over
/// on the pipelines the tier's build built from those same sources, and the next frame builds none.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_changed_after_a_reload_keeps_the_terrains_pipelines() {
    let table = TierTable::shipped();
    let mut harness = Harness::new(table.get(TierId::DesktopHigh).render_settings());
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    let compiled_in = ShaderSources::compiled_in();
    let mut edited = compiled_in.clone();
    let text = format!("{}\n// Edited.\n", compiled_in.get(ShaderFile::Terrain));
    edited.set(ShaderFile::Terrain, text);
    for sources in [&edited, &compiled_in] {
        let update = harness.renderer.set_shader_sources(sources).expect("valid sources");
        assert_eq!(update.pipelines, harness.renderer.stats().terrain_pipelines);
        let built = harness.renderer.stats().pipelines.first_use_builds;
        harness.render(view);
        assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built);
    }
    assert_eq!(harness.renderer.stats().shader_rebuilds, 2);

    harness.change_tier(table.get(TierId::MobileHigh).render_settings());
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(view);
    let stats = harness.renderer.stats();
    assert!(stats.terrain.patches_drawn() > 0, "{:?}", stats.terrain);
    assert_eq!(stats.pipelines.first_use_builds, built, "the tier's build built them from these sources");

    // The same terrain set again takes what's kept.
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built);
}

/// A valid WGSL module with a missing entry or incompatible binding must fail in the edit's
/// transaction, including the covered variants and the field and ice held by a prewarm.
#[test]
#[ignore = "needs a GPU"]
fn shader_edits_validate_the_held_terrain_field_and_ice_before_swapping() {
    use sapphire_assets::PipelineKey;
    use sapphire_assets::material::{MaterialFamily, MaterialFlags};
    use sapphire_assets::mesh::PositionFormat;

    let mut harness = Harness::new(flat_settings());
    let key = PipelineKey {
        family: MaterialFamily::Foliage,
        flags: MaterialFlags::empty(),
        format: PositionFormat::Float32,
        reflection: false,
    };
    harness.renderer.prewarm(&PipelineInventory {
        meshes: [key].into_iter().collect(),
        terrain: true,
        cover_surfaces: true,
        ice: true,
        foliage_field: true,
        ..Default::default()
    });
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let before = harness.render(snowed);
    let errors = harness.gpu.errors();
    let mut good = ShaderSources::compiled_in();
    let file = ShaderFile::TerrainDraw;
    good.set(
        file,
        good.get(file).replace("fogged_pixel(color, in.world_position, 1.0)", "vec3<f32>(0.0, 1.0, 0.0)"),
    );
    let update = harness.renderer.set_shader_sources(&good).expect("a visible edit");
    assert_eq!(update.pipelines, harness.renderer.stats().terrain_pipelines);
    harness.renderer.count_hitches_from_now();
    let builds = harness.renderer.stats().pipelines.frame_thread_builds;
    let drawn = harness.render(snowed);
    assert_ne!(drawn.pixels, before.pixels);

    for (file, from, to) in [
        (ShaderFile::TerrainDraw, "fn vs_terrain(", "fn lost_terrain("),
        (
            ShaderFile::TerrainFetch,
            "@binding(2) var<uniform> terrain_draw",
            "@binding(31) var<uniform> terrain_draw",
        ),
        (ShaderFile::Foliage, "fn vs_foliage_field(", "fn lost_field("),
        (ShaderFile::Foliage, "fn vs_foliage_impostor(", "fn lost_impostor("),
        (ShaderFile::Environment, "fn vs_ice(", "fn lost_ice("),
    ] {
        let mut bad = good.clone();
        bad.set(file, good.get(file).replace(from, to));
        assert!(harness.renderer.set_shader_sources(&bad).is_err(), "{file:?}");
        let request = harness.renderer.request_shader_sources(bad);
        let mut answered = false;
        for _ in 0..1_000 {
            assert_eq!(harness.render(snowed).pixels, drawn.pixels);
            if let Some(answer) = harness.renderer.shader_outcomes().next() {
                assert_eq!(answer.request, request);
                assert!(answer.result.is_err(), "{file:?}");
                answered = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(1));
        }
        assert!(answered);
        assert_eq!(harness.renderer.shader_sources(), &good);
        assert_eq!(harness.render(snowed).pixels, drawn.pixels);
        assert_eq!(harness.renderer.stats().pipelines.frame_thread_builds, builds);
        assert_eq!(harness.gpu.errors(), errors);
    }
}

#[test]
#[ignore = "needs a GPU"]
fn a_bad_edit_before_the_first_terrain_retries_the_pipeline_before_drawing() {
    let mut harness = Harness::new(flat_settings());
    let mut edited = ShaderSources::compiled_in();
    let file = ShaderFile::TerrainDraw;
    edited.set(file, edited.get(file).replace("fn vs_terrain(", "fn renamed("));
    harness.renderer.set_shader_sources(&edited).expect("no terrain yet");
    harness.renderer.set_terrain(Some(terrain())).expect("draws with compiled-in shaders");
    assert!(harness.renderer.shader_sources().is_compiled_in());
    harness.render(view);
    assert!(harness.renderer.stats().terrain.patches_drawn() > 0);
}

#[test]
#[ignore = "needs a GPU"]
fn a_bad_terrain_debug_entry_recovers_on_the_first_replay() {
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let mut edited = ShaderSources::compiled_in();
    for (file, entry) in
        [(ShaderFile::TerrainDraw, "fs_terrain_debug"), (ShaderFile::TerrainOpaque, "fs_opaque_debug")]
    {
        edited.set(file, edited.get(file).replace(entry, &format!("{entry}_missing")));
    }
    harness.renderer.set_shader_sources(&edited).expect("no debug pipelines yet");
    harness.renderer.set_debug_view(DebugView::MaterialIds);
    let errors = harness.gpu.errors();
    let first = harness.render(view);
    assert!(harness.renderer.shader_sources().is_compiled_in());
    assert_eq!(harness.gpu.errors(), errors);
    assert_eq!(first.pixels, harness.render(view).pixels);
}

/// A hole (M6 W13b): the quarters over it draw through the alpha-tested variants, so the sky shows through it in
/// the main pass on every path (its prepass and the `Equal` twin's too, which a frame keeping the prepass's depth
/// tests against), and the ground stands whole around it.
#[test]
#[ignore = "needs a GPU"]
fn the_sky_shows_through_a_hole_on_every_path() {
    for (path, settings) in [
        ("no MSAA", flat_settings()),
        ("4x MSAA", RenderSettings { msaa: Msaa::X4, bloom_levels: 5, ..RenderSettings::default() }),
        ("temporal AA, with the scene prepass", temporal_settings()),
        (
            "the main pass testing the prepass's depth",
            RenderSettings { main_depth: MainDepth::FromPrepass, ..temporal_settings() },
        ),
    ] {
        let mut harness = Harness::new(settings);
        harness.renderer.set_terrain(Some(holed())).expect("the test terrain draws");
        harness.render(view);
        let frame = harness.render(view);
        let stats = harness.renderer.stats();
        assert!(stats.terrain.patches_drawn() > 0, "{path}");
        // The middle of the view is the hole's middle: the sky through it, and the ground a quarter out.
        let middle = (SIDE / 2, SIDE / 2);
        assert!(frame.linear(middle).abs_diff_eq(Vec3::splat(GREY), 0.02), "{path}: sky through the hole");
        for at in [(SIDE / 4, SIDE / 2), (3 * SIDE / 4, SIDE / 2), (SIDE / 2, 3 * SIDE / 4)] {
            assert!(!frame.linear(at).abs_diff_eq(Vec3::splat(GREY), 0.01), "{path}: ground at {at:?}");
        }
    }
}

/// The four cells at the origin as a brush leaves them (M6 W14b): a mound 6 m high, 14 m across from (0, −8) under
/// [`camera`]'s look, over the corner the four share, so every shared edge it crosses changes in each tile holding
/// it; the second layer painted under it; and a hole of 2 m square at (6, −14), in cell (0, −1).
fn mounded() -> Vec<([i32; 2], TerrainTile)> {
    let side = SHAPE.side();
    let corner = SHAPE.corner();
    let whole = terrain();
    [[-1, -1], [0, -1], [-1, 0], [0, 0]]
        .into_iter()
        .map(|[x, z]| {
            let cell = [x - SHAPE.first[0], z - SHAPE.first[1]].map(|at| at as u32);
            let mut tile = whole.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize].clone();
            for j in 0..side {
                for i in 0..side {
                    let at = (j * side + i) as usize;
                    let world =
                        [0, 1].map(|axis| corner[axis] + (cell[axis] * (side - 1) + [i, j][axis]) as f32);
                    let distance = (world[0].powi(2) + (world[1] + 8.0).powi(2)).sqrt();
                    if distance < 14.0 {
                        let rise = (6.0 * (1.0 - distance / 14.0) / 64.0 * 65535.0) as u16;
                        tile.heights[at] = tile.heights[at].saturating_add(rise);
                        tile.control[at] = 1;
                    }
                    if (6.0..8.0).contains(&world[0]) && (-14.0..-12.0).contains(&world[1]) {
                        tile.control[at] |= 1 << 16;
                    }
                }
            }
            ([x, z], tile)
        })
        .collect()
}

/// A brush's tiles taken in place (M6 W14b, `Renderer::edit_terrain`) draw what the whole terrain given anew with
/// them draws, pixel for pixel, its seams and its new hole too; the frame after counts them, and taking them
/// builds nothing. A cell outside the terrain is refused whole, and a renderer with no terrain has none to edit.
#[test]
#[ignore = "needs a GPU"]
fn tiles_edited_in_place_draw_as_the_terrain_given_anew_with_them() {
    let edit = mounded();
    let mut fresh = Harness::new(flat_settings());
    let mut whole = terrain();
    for ([x, z], tile) in &edit {
        let cell = [x - SHAPE.first[0], z - SHAPE.first[1]].map(|at| at as u32);
        whole.tiles[(cell[1] * SHAPE.cells[0] + cell[0]) as usize] = tile.clone();
    }
    fresh.renderer.set_terrain(Some(whole)).expect("draws");
    fresh.render(view);
    let expected = fresh.render(view);

    let mut harness = Harness::new(flat_settings());
    let refused = harness.renderer.edit_terrain(edit.clone()).expect_err("no terrain");
    assert!(refused.to_string().contains("no terrain"), "{refused}");
    harness.renderer.set_terrain(Some(terrain())).expect("draws");
    harness.render(view);
    let before = harness.render(view);
    assert_eq!(harness.renderer.stats().terrain.tiles_edited, 0);
    let built = harness.renderer.stats().pipelines.first_use_builds;
    let mut outside = edit.clone();
    outside.push(([2, 0], edit[0].1.clone()));
    let refused = harness.renderer.edit_terrain(outside).expect_err("cell (2, 0) lies past the terrain");
    assert!(refused.to_string().contains("(2, 0)"), "{refused}");
    assert_eq!(harness.renderer.edit_terrain(edit.clone()).expect("the brush's tiles"), 4);
    let after = harness.render(view);
    let stats = harness.renderer.stats();
    assert_eq!(stats.terrain.tiles_edited, 4, "{:?}", stats.terrain);
    assert_eq!(stats.pipelines.first_use_builds, built, "an edit builds nothing");
    let moved = before.pixels.iter().zip(&after.pixels).filter(|(a, b)| a != b).count();
    assert!(moved > 1000, "the mound and the hole show: {moved} pixels");
    let differ = after.pixels.iter().zip(&expected.pixels).filter(|(a, b)| a != b).count();
    assert_eq!(differ, 0, "the frame a fresh terrain draws");
    harness.render(view);
    assert_eq!(harness.renderer.stats().terrain.tiles_edited, 0, "counted by one frame");
    let tile = harness.renderer.terrain_tile([0, -1]).expect("its tile");
    assert_eq!(tile, &edit[1].1, "the renderer's tile is the edit's");
}

/// Terrain given or edited is drawn again into the kept shadow cascades (M6 W14c's review): a still view's cached
/// cascades, kept as they were drawn, held the shadows of the tiles before, so an edit draws each again on its turn,
/// and so does a terrain given anew or taken away.
#[test]
#[ignore = "needs a GPU"]
fn an_edit_or_a_new_terrain_draws_the_kept_cascades_again() {
    let settings = TierTable::shipped().get(TierId::DesktopHigh).render_settings();
    let cascades = settings.shadows.expect("Desktop-High casts shadows").cascades;
    let mut harness = Harness::new(settings);
    harness.renderer.set_terrain(Some(terrain())).expect("draws");
    let drawn = |harness: &mut Harness, frames: usize| -> u32 {
        (0..frames)
            .map(|_| {
                harness.render(view);
                harness.renderer.stats().shadows.cascades_drawn
            })
            .sum()
    };
    drawn(&mut harness, 8);
    let still = drawn(&mut harness, 4);
    assert!(still < 4 * cascades, "a still view keeps its cached cascades: {still} in 4 frames");
    harness.renderer.edit_terrain(mounded()).expect("the brush's tiles");
    let edited = drawn(&mut harness, 4);
    assert!(
        edited >= still + cascades - 2,
        "an edit draws the kept cascades again: {edited} against {still}"
    );
    drawn(&mut harness, 8);
    harness.renderer.set_terrain(Some(terrain())).expect("draws");
    let given = drawn(&mut harness, 4);
    assert!(given >= still + cascades - 2, "a terrain given anew draws them again: {given} against {still}");
}

/// [`terrain`] in six layers, the first column's cells naming layer 5, red, whose stand-in is layer 1, green.
fn six_layers() -> TerrainTiles {
    let mut tiles = terrain();
    tiles.look =
        TerrainLook::plain(&[[90, 90, 230], [90, 230, 90], [90, 90, 230], [200; 3], [200; 3], [230, 90, 90]]);
    tiles.look.low[4] = 0;
    tiles.look.low[5] = 1;
    for (index, tile) in tiles.tiles.iter_mut().enumerate() {
        if (index as u32 % SHAPE.cells[0]).is_multiple_of(3) {
            tile.control.fill(5);
        }
    }
    tiles
}

/// The red pixels of the near half of `frame`: [`six_layers`]' layer 5 drawn as itself.
fn reds(frame: &super::vfx::Frame) -> u32 {
    let mut red = 0;
    for y in SIDE / 2..SIDE {
        for x in 0..SIDE {
            let [r, g, b] = frame.linear((x, y)).to_array();
            red += u32::from(r > g && r > b);
        }
    }
    red
}

/// Mobile-Low's remap (M6 W13b): a tier holding four layers draws a later layer as its stand-in: on a tier
/// holding eight [`six_layers`]' red shows, on one holding four none does.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_holding_four_layers_draws_a_later_one_as_its_stand_in() {
    let mut counted = Vec::new();
    for layers in [8, 4] {
        let mut settings = flat_settings();
        settings.terrain.layers = layers;
        let mut harness = Harness::new(settings);
        harness.renderer.set_terrain(Some(six_layers())).expect("the test terrain draws");
        counted.push(reds(&harness.render(view)));
    }
    assert!(counted[0] > 100 && counted[1] == 0, "red pixels holding eight layers, then four: {counted:?}");
}

/// A layer's stand-in colour (line 47's review): on a tier holding four, [`six_layers`]' layer 5 drawn as its green
/// stand-in takes its colour, here red over green, so the red shows again; on one holding eight it changes nothing.
#[test]
#[ignore = "needs a GPU"]
fn a_layer_drawn_through_its_stand_in_takes_its_stand_in_colour() {
    let mut tinted = six_layers();
    let linear = |code: f32| sapphire_math::color::srgb_to_linear(code / 255.0);
    let [r, g, b] = [230.0, 90.0, 90.0].map(linear);
    let [sr, sg, sb] = [90.0, 230.0, 90.0].map(linear);
    tinted.look.low_color[5] = [r / sr, g / sg, b / sb];
    let mut counted = Vec::new();
    for layers in [4, 8] {
        let mut settings = flat_settings();
        settings.terrain.layers = layers;
        let mut harness = Harness::new(settings);
        harness.renderer.set_terrain(Some(tinted.clone())).expect("the test terrain draws");
        let frame = harness.render(view);
        // Force the full layer search by painting the same ground as a full-strength overlay.
        let mut overlay = tinted.clone();
        for tile in &mut overlay.tiles {
            for control in &mut tile.control {
                *control = (*control << 4) | (255 << 8);
            }
        }
        harness.renderer.set_terrain(Some(overlay)).expect("the overlay draws");
        assert!(frame.pixels == harness.render(view).pixels, "base and overlay with {layers} layers");
        let mut plain = Harness::new(settings);
        plain.renderer.set_terrain(Some(six_layers())).expect("the test terrain draws");
        counted.push((reds(&frame), frame.pixels == plain.render(view).pixels));
    }
    assert!(counted[0].0 > 100 && !counted[0].1, "four layers: the stand-in in red, {counted:?}");
    assert!(counted[1].0 > 100 && counted[1].1, "eight layers: as without it, {counted:?}");
}

/// A tier changed in place from one holding four layers to one holding eight (M6 W13b's review): the renderer
/// kept the layers its arrays didn't hold, so the new tier's draws the sixth as itself.
#[test]
#[ignore = "needs a GPU"]
fn a_tier_change_from_four_layers_to_eight_draws_the_layers_the_first_didnt_hold() {
    let mut four = flat_settings();
    four.terrain.layers = 4;
    let mut harness = Harness::new(four);
    harness.renderer.set_terrain(Some(six_layers())).expect("the test terrain draws");
    assert_eq!(reds(&harness.render(view)), 0, "four layers: the stand-in");
    harness.change_tier(flat_settings());
    assert!(harness.renderer.has_terrain(), "the terrain went over");
    let red = reds(&harness.render(view));
    assert!(red > 100, "eight layers: the sixth as itself, {red} red pixels");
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
    assert_eq!(stats.terrain_pipelines, 2 * (2 + casts + u32::from(ties)));
    for y in SIDE / 2..SIDE {
        for x in (0..SIDE).step_by(7) {
            assert!(
                !frame.linear((x, y)).abs_diff_eq(Vec3::splat(GREY), 0.01),
                "sky at ({x}, {y}) under the ground"
            );
        }
    }
}

/// A terrain of [`SHAPE`] whose sample at world `[x, z]` (whole metres) stands at the height `height` gives,
/// in metres, with the control word `control` gives, under a look of plain `layers` that loses no colour with
/// distance.
fn painted(
    layers: &[[u8; 3]],
    height: impl Fn([i32; 2]) -> f32,
    control: impl Fn([i32; 2]) -> u32,
) -> TerrainTiles {
    painted_over(SHAPE, layers, height, control)
}

/// [`painted`] over `shape`, whose samples stand whole metres apart and whose heights' range is [`SHAPE`]'s.
fn painted_over(
    shape: TerrainShape,
    layers: &[[u8; 3]],
    height: impl Fn([i32; 2]) -> f32,
    control: impl Fn([i32; 2]) -> u32,
) -> TerrainTiles {
    let side = shape.side();
    let corner = shape.corner().map(|at| at as i32);
    let spacing = shape.spacing as i32;
    let mut tiles = Vec::new();
    for z in 0..shape.cells[1] {
        for x in 0..shape.cells[0] {
            let origin = [x, z].map(|cell| (cell * (side - 1)) as i32);
            let samples = (0..side as i32)
                .flat_map(|j| (0..side as i32).map(move |i| [origin[0] + i, origin[1] + j]))
                .map(|[i, j]| [corner[0] + i * spacing, corner[1] + j * spacing])
                .collect::<Vec<_>>();
            let heights = samples.iter().map(|&at| raw_height(height(at))).collect::<Vec<_>>();
            let tint = vec![[255; 4]; heights.len()];
            tiles.push(TerrainTile {
                control: samples.iter().map(|&at| control(at)).collect(),
                tint,
                heights,
            });
        }
    }
    let mut look = TerrainLook::plain(layers);
    look.params.distance[2] = 0.0;
    TerrainTiles { shape, tiles, look }
}

/// `metres`' raw height in [`SHAPE`]'s range.
fn raw_height(metres: f32) -> u16 {
    ((metres - SHAPE.height_min) / (SHAPE.height_max - SHAPE.height_min) * 65535.0).round() as u16
}

/// What a raw height stands at, in metres.
fn metres(raw: u16) -> f32 {
    SHAPE.height_min + f32::from(raw) / 65535.0 * (SHAPE.height_max - SHAPE.height_min)
}

/// A camera `height` m over `[x, z]`, looking straight down, −Z up the frame, over 90°.
fn looking_down([x, z]: [f32; 2], height: f32) -> CameraData {
    let eye = Vec3::new(x, height, z);
    CameraData::look_at(eye, Vec3::new(x, 0.0, z), Vec3::NEG_Z, std::f32::consts::FRAC_PI_2, 1.0, 0.05)
}

/// The frame from `camera` under a white sun straight down.
fn seen_from(camera: CameraData) -> impl Fn(&mut FramePacket) + Copy {
    move |packet: &mut FramePacket| {
        packet.views[0] = ViewData::new(camera);
        packet.sun = DirectionalLight::default();
    }
}

/// Where the ray through the frame's point `(x, y)` (in pixels from the top left) meets the level `level` m.
fn ground_under(camera: &CameraData, (x, y): (f32, f32), level: f32) -> [f32; 2] {
    let ndc = [x / SIDE as f32 * 2.0 - 1.0, 1.0 - y / SIDE as f32 * 2.0];
    let inverse = (camera.proj * camera.view).inverse();
    let near = inverse.project_point3(Vec3::new(ndc[0], ndc[1], 1.0));
    let far = inverse.project_point3(Vec3::new(ndc[0], ndc[1], 0.5));
    let at = near + (far - near) * ((level - near.y) / (far.y - near.y));
    [at.x, at.z]
}

/// The pixel `point` projects into, seen from `camera`.
fn pixel_from(camera: &CameraData, point: Vec3) -> (u32, u32) {
    let ndc = (camera.proj * camera.view).project_point3(point);
    (((ndc.x + 1.0) * 0.5 * SIDE as f32) as u32, ((1.0 - ndc.y) * 0.5 * SIDE as f32) as u32)
}

fn srgb_linear(value: u8) -> f32 {
    let c = f32::from(value) / 255.0;
    if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
}

fn luminance(color: Vec3) -> f32 {
    color.dot(Vec3::new(0.2126, 0.7152, 0.0722))
}

/// The blend's lattice value (`terrain_hash` in terrain_draw.wgsl), 0 to 1.
fn hash([x, y]: [i32; 2]) -> f32 {
    let mut h = (x as u32).wrapping_mul(0x8da6_b343) ^ (y as u32).wrapping_mul(0xd816_3841);
    h = (h ^ (h >> 16)).wrapping_mul(0x7feb_352d);
    h = (h ^ (h >> 15)).wrapping_mul(0x846c_a68b);
    h ^= h >> 16;
    (h >> 8) as f32 * (1.0 / 16_777_216.0)
}

/// The blend's value noise (`terrain_noise`), 0 to 1.
fn noise_at([x, y]: [f32; 2]) -> f32 {
    let cell = [x.floor(), y.floor()];
    let t = [x - cell[0], y - cell[1]];
    let corner = cell.map(|at| at as i32);
    let u = t.map(|t| t * t * (3.0 - 2.0 * t));
    let lerp = |a: f32, b: f32, t: f32| a + (b - a) * t;
    let at = |i, j| hash([corner[0] + i, corner[1] + j]);
    lerp(lerp(at(0, 0), at(1, 0), u[0]), lerp(at(0, 1), at(1, 1), u[0]), u[1])
}

/// Which parts of the blend [`modelled`] models: the noise, and the height threshold.
#[derive(Clone, Copy, Debug)]
struct Model {
    noise: bool,
    threshold: bool,
}

/// How much each layer weighs at world `[x, z]` of the [`painted_over`] `tiles`, whose controls `control` gives,
/// before the heights, as `terrain_ground` weighs them (`terrain_weights`): the point moved by the noise in metres
/// if `noise`, then each corner of the square it lies in by its bilinear weight, its base and overlay by its blend.
fn modelled_weights(
    tiles: &TerrainTiles,
    control: &impl Fn([i32; 2]) -> u32,
    [x, z]: [f32; 2],
    noise: bool,
) -> [f32; 8] {
    let params = &tiles.look.params;
    let (corner, spacing) = (tiles.shape.corner(), tiles.shape.spacing);
    // The noise moves the point in metres before its square is picked (M6 Z3).
    let [x, z] = if noise {
        let p = [x * params.blend[2], z * params.blend[2]];
        let shift = [noise_at(p) - 0.5, noise_at([p[0] + 17.3, p[1] - 9.1]) - 0.5];
        [x + params.blend[1] * shift[0], z + params.blend[1] * shift[1]]
    } else {
        [x, z]
    };
    let local = [(x - corner[0]) / spacing, (z - corner[1]) / spacing];
    let first = local.map(f32::floor);
    let at = [local[0] - first[0], local[1] - first[1]];
    let sample = |i: f32, j: f32| {
        control(
            [corner[0] + (first[0] + i) * spacing, corner[1] + (first[1] + j) * spacing].map(|at| at as i32),
        )
    };
    let corners = [
        (sample(0.0, 0.0), (1.0 - at[0]) * (1.0 - at[1])),
        (sample(1.0, 0.0), at[0] * (1.0 - at[1])),
        (sample(0.0, 1.0), (1.0 - at[0]) * at[1]),
        (sample(1.0, 1.0), at[0] * at[1]),
    ];
    let mut weights = [0.0f32; 8];
    for (word, weight) in corners {
        let blend = ((word >> 8) & 0xff) as f32 / 255.0;
        weights[(word & 7) as usize] += weight * (1.0 - blend);
        weights[((word >> 4) & 7) as usize] += weight * blend;
    }
    weights
}

/// The albedo of level ground at world `[x, z]` of the [`painted`] `tiles`, whose controls `control` gives and
/// whose plain layers are `layers` (linear), as `terrain_ground` makes it: the layers' weights
/// ([`modelled_weights`]), then the two layers that weigh most met at the height threshold, by their weights,
/// their albedos' luminance and their bias. Without the threshold, the two by their weights.
fn modelled(
    tiles: &TerrainTiles,
    layers: &[Vec3],
    control: &impl Fn([i32; 2]) -> u32,
    [x, z]: [f32; 2],
    model: Model,
) -> Vec3 {
    let params = &tiles.look.params;
    let weights = modelled_weights(tiles, control, [x, z], model.noise);
    // The two that weigh most, ties to the least index, as the shader takes them.
    let (mut a, mut b, mut weight_a, mut weight_b) = (0, 0, -1.0f32, -1.0f32);
    for (slot, &weight) in weights.iter().enumerate() {
        if weight > weight_a {
            (b, weight_b, a, weight_a) = (a, weight_a, slot, weight);
        } else if weight > weight_b {
            (b, weight_b) = (slot, weight);
        }
    }
    let (share_a, share_b) = if model.threshold {
        let height =
            |slot: usize, weight: f32| weight + 0.5 * (luminance(layers[slot]) + params.layers[slot][3]);
        let height_a = height(a, weight_a);
        let height_b = if weight_b > 0.0 { height(b, weight_b) } else { -1e4 };
        let threshold = height_a.max(height_b) - params.blend[0];
        ((height_a - threshold).max(0.0), (height_b - threshold).max(0.0))
    } else {
        (weight_a, weight_b.max(0.0))
    };
    (layers[a] * share_a + layers[b] * share_b) / (share_a + share_b).max(1e-6)
}

/// The blend's weights are continuous across a square's edge, at the desktop cook's 1 m and the phones' 2 m (M6
/// Z3, from its review of the world's look): the noise moves the point the samples are weighed at in metres before its
/// square is picked, so the squares either side of an edge weigh the same point. Moved after the pick, inside each
/// square and clamped there, the weights jumped by up to a quarter at every sample line, the grid the noise was meant
/// to hide. Walked across every edge near the middle, along X and along Z, between samples painted three ways, a
/// millimetre either side: no weight changes by more than the model's slope allows (a corner's weight moves at most 1 a
/// square, the noise's shift at most `1.5 × noise ÷ noise_scale` a metre, two corners a layer), and the noise moves the
/// weights somewhere.
#[test]
fn the_blends_weights_are_continuous_across_a_squares_edge_at_both_spacings() {
    for shape in [SHAPE, WIDE_SHAPE] {
        let spacing = shape.spacing;
        let control = move |[x, z]: [i32; 2]| {
            let [i, j] = [x, z].map(|at| (at as f32 / spacing).round() as i32);
            (i + 2 * j).rem_euclid(3) as u32
        };
        let tiles = painted_over(shape, &BLEND_LAYERS, |_| 0.0, control);
        let params = &tiles.look.params;
        assert!(params.blend[1] > 0.0, "the noise is on");
        let step = 1e-3;
        let shift_slope = 1.5 * params.blend[1] * params.blend[2] * 2.0;
        let slope = 2.0 * (1.0 + shift_slope) / spacing;
        let (mut worst, mut moved) = (0.0f32, 0);
        for edge in -6..=6 {
            let edge = edge as f32 * spacing;
            for along in 0..200 {
                let along = -6.0 * spacing + along as f32 * 0.061 * spacing;
                for [before, after] in [
                    [[edge - step, along], [edge + step, along]],
                    [[along, edge - step], [along, edge + step]],
                ] {
                    let (a, b) = (
                        modelled_weights(&tiles, &control, before, true),
                        modelled_weights(&tiles, &control, after, true),
                    );
                    let change = a.iter().zip(&b).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
                    worst = worst.max(change);
                    assert!(
                        change <= slope * 2.0 * step,
                        "{spacing} m apart, across the edge at {before:?} to {after:?}: {a:?} to {b:?}"
                    );
                    let still = modelled_weights(&tiles, &control, before, false);
                    moved += u32::from(a.iter().zip(&still).any(|(a, b)| (a - b).abs() > 0.05));
                }
            }
        }
        assert!(moved > 100, "{spacing} m apart: the noise moved {moved} points (worst step {worst})");
    }
}

/// Two layers meeting along x = 0 south of the middle, and north of it the first under the third as an overlay
/// whose blend rises by 40 a metre from x = −3.
fn blend_control([x, z]: [i32; 2]) -> u32 {
    if z < 0 {
        u32::from(x >= 0)
    } else {
        let blend = ((x + 3) * 40).clamp(0, 255) as u32;
        (2 << 4) | (blend << 8)
    }
}

const BLEND_LAYERS: [[u8; 3]; 3] = [[170, 60, 60], [60, 150, 60], [60, 60, 170]];

/// The blend held to a CPU model of it (M6 W13b, owed by round 1): level ground under a sun straight down, seen
/// from 6 m above, so a pixel's colour is its ground's albedo times one light. South of the middle a painted
/// edge between two layers, which the noise moves by up to a quarter of a metre; north of it an overlay's blend
/// rising across six metres, which the height threshold meets in a band. Every pixel whose model holds within
/// half a pixel of its middle is its model's, lit, and among them are pixels the noise moved, pixels the
/// threshold sharpened and pixels of two layers mixed.
#[test]
#[ignore = "needs a GPU"]
fn the_blend_draws_as_its_cpu_model_of_corners_noise_and_heights() {
    let layers = BLEND_LAYERS.map(|color| Vec3::from_array(color.map(srgb_linear))).to_vec();
    let control = blend_control;
    let tiles = painted(&BLEND_LAYERS, |_| 0.0, control);
    let level = metres(raw_height(0.0));
    let camera = looking_down([0.0, 0.0], 6.0);
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(tiles.clone())).expect("the test terrain draws");
    // The second frame draws with every page resident.
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));

    let full = Model { noise: true, threshold: true };
    let at = |pixel: (f32, f32)| ground_under(&camera, pixel, level);
    let model = |pixel, model| modelled(&tiles, &layers, &control, at(pixel), model);
    // The light, from a pixel deep in the first layer.
    let deep = (SIDE as f32 * 0.2 + 0.5, SIDE as f32 * 0.8 + 0.5);
    assert_eq!(model(deep, full), layers[0], "deep in the first layer at {:?}", at(deep));
    let light = frame.linear((deep.0 as u32, deep.1 as u32)).x / layers[0].x;
    assert!(light > 0.5, "lit ({light})");

    let (mut checked, mut moved, mut sharpened, mut mixed) = (0, 0, 0, 0);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let middle = (x as f32 + 0.5, y as f32 + 0.5);
            let expected = model(middle, full);
            let steady = [(-0.5, 0.0), (0.5, 0.0), (0.0, -0.5), (0.0, 0.5)].into_iter().all(|(dx, dy)| {
                (model((middle.0 + dx, middle.1 + dy), full) - expected).abs().max_element() < 0.01
            });
            if !steady {
                continue;
            }
            let actual = frame.linear((x, y));
            assert!(
                (actual - expected * light).abs().max_element() < 0.025,
                "({x}, {y}) at {:?}: {actual} against the model's {}",
                at(middle),
                expected * light
            );
            checked += 1;
            let apart = |other| (model(middle, other) - expected).abs().max_element() > 0.05;
            moved += u32::from(apart(Model { noise: false, threshold: true }));
            sharpened += u32::from(apart(Model { noise: true, threshold: false }));
            mixed += u32::from(layers.iter().all(|layer| (*layer - expected).abs().max_element() > 0.005));
        }
    }
    assert!(checked > SIDE * SIDE / 2, "{checked} pixels held to the model");
    assert!(
        moved > 20 && sharpened > 20 && mixed > 20,
        "moved {moved}, sharpened {sharpened}, mixed {mixed}"
    );
}

/// The broader sample (M6 W13c), against a layer's repeat: one layer over level ground, its albedo a 2 × 2 texture
/// of greys tiling every 4 m, seen straight down (the ground lies parallel to the frame, so a metre is the same
/// pixels everywhere). From 32 m, past the fade's far end (6 repeats, 24 m), where 4 m is a sixteenth of the frame:
/// without the broader sample every pixel matches the one 4 m along X; with it the pixels 4 m apart differ (the
/// broader sample's repeat is 14.8 m, turned). From 4 m, where 4 m is half the frame and every pixel is nearer
/// than the fade's near end (2 repeats, 8 m), the ground keeps its own texture alone and repeats again. Mobile-Low
/// draws without it.
#[test]
#[ignore = "needs a GPU"]
fn the_broader_sample_breaks_a_layers_repeat() {
    use sapphire_assets::texture::{Swizzle, TextureDesc, TextureFormat};
    use sapphire_render::terrain::LayerTextures;
    let mut tiles = painted(&[[128, 128, 128]], |_| 0.0, |_| 0);
    let greys = [40u8, 200, 120, 240];
    tiles.look.albedo = LayerTextures::from_layers(
        TextureDesc {
            format: TextureFormat::Rgba8UnormSrgb,
            width: 2,
            height: 2,
            mip_level_count: 1,
            swizzle: Swizzle::IDENTITY,
        },
        vec![greys.iter().flat_map(|&grey| [grey, grey, grey, 255]).collect()],
    );
    let lightest = srgb_linear(240);
    let mut apart = Vec::new();
    // (broad, height, the pixels 4 m spans).
    for (broad, height, repeat) in [(false, 32.0, SIDE / 16), (true, 32.0, SIDE / 16), (true, 4.0, SIDE / 2)]
    {
        let camera = looking_down([0.0, 0.0], height);
        let mut settings = flat_settings();
        settings.terrain.broad = broad;
        let mut harness = Harness::new(settings);
        harness.renderer.set_terrain(Some(tiles.clone())).expect("the test terrain draws");
        harness.render(seen_from(camera));
        let frame = harness.render(seen_from(camera));
        let light = |colour: Vec3| colour.x;
        let mut worst = 0.0f32;
        let mut differ = 0;
        for y in (8..SIDE - 8).step_by(5) {
            for x in (8..SIDE - 8 - repeat).step_by(3) {
                let (here, there) = (light(frame.linear((x, y))), light(frame.linear((x + repeat, y))));
                worst = worst.max((here - there).abs());
                differ += u32::from((here - there).abs() > 0.02);
            }
        }
        // Lit: the brightest pixel is the lightest grey's or a share of it.
        let brightest =
            (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y))).map(|at| light(frame.linear(at)));
        let brightest = brightest.fold(0.0f32, f32::max);
        assert!(
            brightest / lightest > 0.5,
            "broad {broad} from {height} m: lit ({brightest} for {lightest})"
        );
        apart.push((worst, differ));
    }
    assert!(apart[0].0 < 0.01, "without it the ground repeats every 4 m: {apart:?}");
    assert!(apart[1].0 > 0.05 && apart[1].1 > 50, "with it, far off, it doesn't: {apart:?}");
    assert!(apart[2].0 < 0.01, "with it, up close, the ground keeps its own texture: {apart:?}");

    let table = TierTable::shipped();
    let tier = |id| table.get(id).render_settings().terrain.broad;
    assert!(tier(TierId::DesktopHigh) && !tier(TierId::MobileLow));
}

/// Ground in four strips along Z, each a ramp up +X at its own angle: strip k's samples run z = −20 + 10k to
/// −11 + 10k, so its middle, −15 + 10k, is five samples from the next strip's, past the slope rule's reach of four
/// (M6 W21, `terrain_slope_y`), and the ramps run 10 m either side of x = 0, past the reach of a point 4 m from it.
const STRIPS: [f32; 4] = [30.0, 36.5, 38.0, 45.0];

fn strip_height([x, z]: [i32; 2]) -> f32 {
    let strip = (z + 20).div_euclid(10).clamp(0, 3) as usize;
    STRIPS[strip].to_radians().tan() * x.clamp(-10, 10) as f32
}

/// A point in the middle of strip `k`, `x` m along it, on its ramp.
fn on_strip(k: usize, x: f32) -> Vec3 {
    Vec3::new(x, STRIPS[k].to_radians().tan() * x, -15.0 + 10.0 * k as f32)
}

/// The strips seen from straight over the middle, high enough to see them all.
fn over_the_strips() -> CameraData {
    looking_down([0.0, 0.0], 24.0)
}

/// The strips' ground painted red, with the slope rule laying blue over it from 32° to 42° (`rule`), the two
/// layers' luminance and bias making equal heights, and no noise on the blend, so the rule's edge is its angle's.
fn strips(rule: bool) -> TerrainTiles {
    let colors = [[170, 60, 60], [60, 60, 170]];
    let mut tiles = painted(&colors, strip_height, |_| 0);
    tiles.look.params.blend[1] = 0.0;
    if rule {
        let cosine = |degrees: f32| degrees.to_radians().cos();
        tiles.look.params.slope = [cosine(32.0), cosine(42.0), 0.0, 0.0];
        tiles.look.params.modes[2] = 2;
    }
    let luminance = |color: [u8; 3]| luminance(Vec3::from_array(color.map(srgb_linear)));
    tiles.look.params.layers[0][3] = 0.0;
    tiles.look.params.layers[1][3] = luminance(colors[0]) - luminance(colors[1]);
    tiles
}

/// The slope rule's switch (M6 W13b, owed by round 1): with the layers' heights equal, the rule's layer takes
/// the ground where its share passes a half, at 37.3° (the middle of the rule's cosines), and the height
/// threshold's 0.15 keeps either side of it within a degree one layer: on the 30° and 36.5° strips the painted
/// layer (red), on the 38° and 45° the rock (blue). Without the rule all four are red.
#[test]
#[ignore = "needs a GPU"]
fn the_slope_rule_switches_to_its_layer_past_its_middle_angle() {
    let camera = over_the_strips();
    for rule in [true, false] {
        let mut harness = Harness::new(flat_settings());
        harness.renderer.set_terrain(Some(strips(rule))).expect("the test terrain draws");
        harness.render(seen_from(camera));
        let frame = harness.render(seen_from(camera));
        for (k, degrees) in STRIPS.into_iter().enumerate() {
            for x in [-2.5, 0.5, 2.5] {
                let [r, _, b] = frame.linear(pixel_from(&camera, on_strip(k, x))).to_array();
                let rock = rule && degrees > 37.3;
                assert!(
                    if rock { b > 2.0 * r } else { r > 2.0 * b },
                    "the {degrees}° strip at x {x}, the rule {rule}: red {r}, blue {b}, wanting {}",
                    if rock { "the rock" } else { "the layer" }
                );
            }
        }
    }
}

/// Ground in two halves along Z, each a ramp up +X, rough with facets: its samples each lifted or dropped by up to
/// `ROUGH` m by a hash, so its geometric normal turns by up to about 9° from its ramp's. South of
/// z = 0 at 32°, north of it at 41°: either side of the slope rule's middle, 37.3°, by less than a facet turns.
const ROUGH: f32 = 0.25;

fn rough_height([x, z]: [i32; 2]) -> f32 {
    let degrees = if z < 0 { 32.0 } else { 41.0 };
    let facet = ROUGH * (2.0 * hash([x * 7 + 3, z * 13 - 5]) - 1.0);
    f32::to_radians(degrees).tan() * x.clamp(-10, 10) as f32 + facet
}

/// The slope rule reads the ground's broad slope (M6 W21): over rough ramps whose facets turn the geometric normal
/// past the rule's middle from one metre to the next, every pixel of the 32° ramp is the painted layer and every
/// one of the 41° ramp the rule's, as the ramps' own angles have it: no facet, and no triangle's edge, shows the
/// other. At samples 1 m apart the geometric normals there do cross the middle, so the broad slope is what holds it;
/// at 2 m, the phones' cook, the same roughness turns a facet half as far, and the rule holds the same ground.
#[test]
#[ignore = "needs a GPU"]
fn the_slope_rule_follows_the_broad_slope_not_the_facets() {
    for shape in [SHAPE, WIDE_SHAPE] {
        follows_the_broad_slope(shape);
    }
}

fn follows_the_broad_slope(shape: TerrainShape) {
    let colors = [[170, 60, 60], [60, 60, 170]];
    let mut tiles = painted_over(shape, &colors, rough_height, |_| 0);
    tiles.look.params.blend[1] = 0.0;
    let cosine = |degrees: f32| degrees.to_radians().cos();
    tiles.look.params.slope = [cosine(32.0), cosine(42.0), 0.0, 0.0];
    tiles.look.params.modes[2] = 2;
    let luminance = |color: [u8; 3]| luminance(Vec3::from_array(color.map(srgb_linear)));
    tiles.look.params.layers[1][3] = luminance(colors[0]) - luminance(colors[1]);

    // The facets turn the geometric normal across the middle: a sample's own normal, from its neighbours a metre
    // either side, as the vertex stage's finest level reads it.
    let normal_y = |[x, z]: [i32; 2]| {
        let dx = rough_height([x + 1, z]) - rough_height([x - 1, z]);
        let dz = rough_height([x, z + 1]) - rough_height([x, z - 1]);
        2.0 / (dx * dx + dz * dz + 4.0).sqrt()
    };
    let middle = cosine(37.3);
    let crossing = |zs: std::ops::Range<i32>, steep_ramp: bool| {
        zs.flat_map(|z| (-5..=5).map(move |x| [x, z]))
            .filter(|&at| if steep_ramp { normal_y(at) > middle } else { normal_y(at) < middle })
            .count()
    };
    let crossed = (crossing(-10..-5, false), crossing(6..11, true));
    assert!(
        crossed.0 > 2 && crossed.1 > 2,
        "the facets cross the rule's middle: {crossed:?} of 55 samples a side"
    );

    let camera = looking_down([0.0, 0.0], 15.0);
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(tiles)).expect("the test terrain draws");
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let mut checked = 0;
    for (zs, rock) in [(-9.5..-6.5, false), (6.5..9.5, true)] {
        let degrees: f32 = if rock { 41.0 } else { 32.0 };
        for step in 0..=24 {
            let z = zs.start + (zs.end - zs.start) * step as f32 / 24.0;
            for x in (-16..=16).map(|x| x as f32 * 0.25) {
                let point = Vec3::new(x, degrees.to_radians().tan() * x, z);
                let [r, _, b] = frame.linear(pixel_from(&camera, point)).to_array();
                assert!(
                    if rock { b > 2.0 * r } else { r > 2.0 * b },
                    "{} m a sample, the {degrees}° ramp at ({x}, {z}): red {r}, blue {b}",
                    shape.spacing
                );
                checked += 1;
            }
        }
    }
    assert_eq!(checked, 2 * 25 * 33);
}

/// A ledge `drop` m high, one sample wide, across the grid's lines: the ground north and east of it that far over the
/// rest.
fn ledge_height(drop: f32, [x, z]: [i32; 2]) -> f32 {
    if 3 * x - 5 * z < 0 { 0.0 } else { drop }
}

/// The slope rule lays its layer over the whole of a ledge one sample wide and none of the level ground about it
/// (M6 W21), as the nature zone's fall stands: the ledge's own faces are the rule's, with no tooth of the painted
/// layer between them, though the ground at some of their corners is level; and every level square, above it and
/// below, within the broad slope's reach or past it, keeps the painted layer. At samples 1 m apart and at the phones'
/// 2 m; 3 m high as well as 4, which reads as 37° over the reach, so its own face is what makes it a cliff; and a
/// bank 2 m wide whose face is no cliff, under a rule that ends at 30°, which reads as 29° over the reach's 4 m and
/// would as 15° over four samples 2 m apart, and stay bare.
#[test]
#[ignore = "needs a GPU"]
fn the_slope_rule_covers_a_ledge_and_not_the_ground_about_it() {
    for shape in [SHAPE, WIDE_SHAPE] {
        for drop in [4.0, 3.0] {
            covers_a_ledge(shape, [28.0, 48.0], |at| ledge_height(drop, at));
        }
    }
    covers_a_ledge(WIDE_SHAPE, [15.0, 30.0], |[x, _]| if x < 0 { 0.0 } else { 2.2 });
}

fn covers_a_ledge(shape: TerrainShape, rule: [f32; 2], height: impl Fn([i32; 2]) -> f32) {
    let colors = [[170, 60, 60], [60, 60, 170]];
    let mut tiles = painted_over(shape, &colors, &height, |_| 0);
    tiles.look.params.blend[1] = 0.0;
    let cosine = |degrees: f32| degrees.to_radians().cos();
    tiles.look.params.slope = [cosine(rule[0]), cosine(rule[1]), 0.0, 0.0];
    tiles.look.params.modes[2] = 2;
    let luminance = |color: [u8; 3]| luminance(Vec3::from_array(color.map(srgb_linear)));
    tiles.look.params.layers[1][3] = luminance(colors[0]) - luminance(colors[1]);

    // From over the low ground, so the ledge's faces turn toward the eye and hide none of it.
    let camera = looking_down([-3.0, 5.0], 14.0);
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(tiles)).expect("the test terrain draws");
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let (mut faces, mut levels) = (0, 0);
    let spacing = shape.spacing as i32;
    for z in -5 / spacing..=5 / spacing {
        for x in -7 / spacing..=7 / spacing {
            // Each of the square's two triangles at its middle, cut as the renderer cuts them.
            for triangle in [[[0, 0], [0, 1], [1, 1]], [[0, 0], [1, 1], [1, 0]]] {
                let corners = triangle
                    .map(|[i, j]: [i32; 2]| [(x + i) * spacing, (z + j) * spacing])
                    .map(|[x, z]| Vec3::new(x as f32, height([x, z]), z as f32));
                let middle = (corners[0] + corners[1] + corners[2]) / 3.0;
                let level = corners.iter().all(|corner| corner.y == corners[0].y);
                let [r, _, b] = frame.linear(pixel_from(&camera, middle)).to_array();
                assert!(
                    if level { r > 2.0 * b } else { b > 2.0 * r },
                    "{spacing} m a sample, rule {rule:?}, {} at {middle}: red {r}, blue {b}",
                    if level { "level ground" } else { "the ledge" }
                );
                if level { levels += 1 } else { faces += 1 }
            }
        }
    }
    let expected = if spacing == 1 { (20, 200) } else { (8, 40) };
    assert!(faces > expected.0 && levels > expected.1, "{faces} of the ledge's triangles, {levels} level");
}

/// Two cliffs, about 64° each and 2 m of X wide, that meet in a straight fold through the level ground about them, a
/// ridge or a valley: along Z at x = 4, or along the squares' own diagonal (+X +Z) through the origin. They're low, so
/// over the slope rule's reach of 4 m they read as 48° at most.
#[derive(Debug, Clone, Copy)]
struct Fold {
    ridge: bool,
    diagonal: bool,
}

impl Fold {
    /// The height `across` metres of X from the fold.
    fn height(self, across: f32) -> f32 {
        let rise = if self.diagonal { 1.5 } else { 2.0 } * across.abs().min(2.0);
        if self.ridge { -rise } else { rise }
    }

    fn at(self, [x, z]: [i32; 2]) -> f32 {
        self.height(if self.diagonal { x - z } else { x - 4 } as f32)
    }

    /// The point `across` metres of X from the fold and `along` it.
    fn point(self, across: f32, along: f32) -> Vec3 {
        let y = self.height(across);
        if self.diagonal {
            Vec3::new(along + 0.5 * across, y, along - 0.5 * across)
        } else {
            Vec3::new(4.0 + across, y, along)
        }
    }
}

/// The slope rule on a fold (M6 W21): over two cliffs that meet, every pixel is the rule's, the fold's own with the
/// rest, at samples 1 m apart and 2, on a ridge and in a valley, between two squares and between one square's
/// triangles. The frame is turned against the fold, so pixel quads all along it span both faces: a face taken from a
/// quad's derivatives reads flatter there, and drew a line of the painted layer down the fold. The folds run on over
/// tiles' edges, so the faces from two tiles' pages agree too.
#[test]
#[ignore = "needs a GPU"]
fn the_slope_rule_leaves_no_line_along_a_fold() {
    let folds = [(true, false), (false, false), (true, true), (false, true)];
    let mut lines = Vec::new();
    for shape in [SHAPE, WIDE_SHAPE] {
        for fold in folds.map(|(ridge, diagonal)| Fold { ridge, diagonal }) {
            let over = fold.point(0.0, 0.0);
            let eye = Vec3::new(over.x, 10.0, over.z);
            let up = Vec3::new(0.5, 0.0, -0.8);
            let camera = CameraData::look_at(eye, over, up, std::f32::consts::FRAC_PI_2, 1.0, 0.05);
            // A rule from 50°, past the cliffs' broad slope, so their faces alone make them rock.
            let frame = ruled(shape, [50.0, 51.0], |at| fold.at(at), camera);
            let mut pixels = std::collections::BTreeSet::new();
            // To 0.4 m short of the cliffs' ends, past a pixel's width from the level ground.
            for across in -32..=32 {
                for along in -60..=60 {
                    let [across, along] = [across, along].map(|step| step as f32 * 0.05);
                    pixels.insert(pixel_from(&camera, fold.point(across, along)));
                }
            }
            assert!(pixels.len() > 500, "{} pixels of {fold:?}", pixels.len());
            let painted = pixels.iter().filter(|&&pixel| !is_rock(frame.linear(pixel))).count();
            if painted > 0 {
                lines.push((shape.spacing, fold, painted));
            }
        }
    }
    assert!(lines.is_empty(), "the painted layer on a fold (its samples' spacing, pixels): {lines:?}");
}

/// The slope rule on a ledge drawn coarser than its samples (M6 W21): a ledge one sample wide stands two wide at
/// level 1, where half the samples under its drawn face are level ground. The drawn face is the rule's whole all the
/// same, and the level ground about it stays painted, so no meadow climbs a cliff as it goes into the distance.
#[test]
#[ignore = "needs a GPU"]
fn the_slope_rule_covers_a_ledge_drawn_coarser_than_its_samples() {
    // 4 m up toward +X from x = 40 to 41 (a sample of level 1's grid and one that isn't), 100 m from the eye, past
    // level 0's 80 m.
    let ledge = |[x, _]: [i32; 2]| if x <= 40 { 0.0 } else { 4.0 };
    let eye = Vec3::new(-60.0, 45.0, 0.0);
    let camera = CameraData::look_at(eye, Vec3::new(41.0, 2.0, 0.0), Vec3::Y, 0.1, 1.0, 0.05);
    let frame = ruled(SHAPE, [28.0, 48.0], ledge, camera);
    for step in 0..=20 {
        let z = (step - 10) as f32 * 0.35;
        for part in 1..=9 {
            let part = part as f32 * 0.1;
            let point = Vec3::new(40.0 + 2.0 * part, 4.0 * part, z);
            let seen = frame.linear(pixel_from(&camera, point));
            assert!(is_rock(seen), "the drawn ledge at {point}: {seen}");
        }
        for point in [Vec3::new(38.5, 0.0, z), Vec3::new(43.5, 4.0, z)] {
            let seen = frame.linear(pixel_from(&camera, point));
            assert!(seen.x > 2.0 * seen.z, "the level ground at {point}: {seen}");
        }
    }
}

/// Level 1 draws a 4 m rise every 2 m. Both faces must be rock. The crest at x = 2 projects
/// between columns 64 and 65 of one pixel quad. A derivative across the fold cancels the rise.
#[test]
#[ignore = "needs a GPU"]
fn the_drawn_slope_stays_steep_across_a_coarse_fold() {
    let height = |[x, _]: [i32; 2]| 4.0 - 2.0 * (x.rem_euclid(4) - 2).abs() as f32;
    let eye = Vec3::new(1.8, 104.0, 100.0);
    let camera = CameraData::look_at(eye, Vec3::new(1.8, 4.0, 0.0), Vec3::Y, 0.18, 1.0, 0.05);
    let interior = || (32..96).flat_map(|y| (16..112).map(move |x| (x, y)));
    for msaa in [Msaa::Off, Msaa::X4] {
        let mut harness = ruled_ground(SHAPE, [50.0, 51.0], height, msaa);
        harness.render(seen_from(camera));
        let frame = harness.render(seen_from(camera));
        let painted = interior().filter(|&p| !is_rock(frame.linear(p))).count();
        assert_eq!(painted, 0, "painted pixels at {msaa:?}");

        // The slope rule covers the whole fold, so the layer view must show only grey stripes.
        harness.renderer.set_debug_view(DebugView::MaterialIds);
        let view = harness.render(seen_from(camera));
        let unstriped =
            interior().map(|p| view.linear(p)).filter(|c| c.min_element() != c.max_element()).count();
        assert_eq!(unstriped, 0, "unstriped pixels at {msaa:?}");
    }
}

/// The second frame of [`ruled_ground`] from `camera`.
fn ruled(
    shape: TerrainShape,
    rule: [f32; 2],
    height: impl Fn([i32; 2]) -> f32,
    camera: CameraData,
) -> super::vfx::Frame {
    let mut harness = ruled_ground(shape, rule, height, Msaa::Off);
    harness.render(seen_from(camera));
    harness.render(seen_from(camera))
}

/// Red ground with the slope rule laying blue over it between the two angles of `rule`
/// in degrees, with equal heights and no noise.
fn ruled_ground(
    shape: TerrainShape,
    rule: [f32; 2],
    height: impl Fn([i32; 2]) -> f32,
    msaa: Msaa,
) -> Harness {
    let colors = [[170, 60, 60], [60, 60, 170]];
    let mut tiles = painted_over(shape, &colors, height, |_| 0);
    tiles.look.params.blend[1] = 0.0;
    let cosine = |degrees: f32| degrees.to_radians().cos();
    tiles.look.params.slope = [cosine(rule[0]), cosine(rule[1]), 0.0, 0.0];
    tiles.look.params.modes[2] = 2;
    let luminance = |color: [u8; 3]| luminance(Vec3::from_array(color.map(srgb_linear)));
    tiles.look.params.layers[1][3] = luminance(colors[0]) - luminance(colors[1]);
    let mut harness = Harness::new(RenderSettings { msaa, ..flat_settings() });
    harness.renderer.set_terrain(Some(tiles)).expect("the test terrain draws");
    harness
}

/// Whether a pixel of [`ruled`]'s frame is the slope rule's blue.
fn is_rock(color: Vec3) -> bool {
    color.z > 2.0 * color.x
}

/// Terrain in the debug views (M6 W13b): the material IDs view shows each pixel's painted layer in its region's
/// colour, darker the steeper the ground, and striped over the slope rule's share (all of it past the rule's
/// end); overdraw counts each terrain pixel once.
#[test]
#[ignore = "needs a GPU"]
fn the_debug_views_show_terrains_layers_and_slope() {
    let display = |color: [f32; 3]| color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let near = |actual: [u8; 3], expected: [u8; 3]| (0..3).all(|c| actual[c].abs_diff(expected[c]) <= 2);
    let byte = |frame: &super::vfx::Frame, pixel: (u32, u32)| {
        frame.linear(pixel).to_array().map(|channel| {
            let encoded = if channel <= 0.003_130_8 {
                channel * 12.92
            } else {
                1.055 * channel.powf(1.0 / 2.4) - 0.055
            };
            (encoded * 255.0).round() as u8
        })
    };

    // The painted layers, on level ground.
    let camera = looking_down([0.0, 0.0], 6.0);
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(painted(&BLEND_LAYERS, |_| 0.0, blend_control))).expect("draws");
    harness.renderer.set_debug_view(DebugView::MaterialIds);
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let level = metres(raw_height(0.0));
    // South-west the first layer, south-east the second, north-west the first under a thin overlay.
    for (pixel, layer) in [((0.25, 0.25), 0), ((0.75, 0.25), 1), ((0.25, 0.7), 0)] {
        let at = (pixel.0 * SIDE as f32, pixel.1 * SIDE as f32);
        let actual = byte(&frame, (at.0 as u32, at.1 as u32));
        let expected = display(region_color(layer));
        assert!(
            near(actual, expected),
            "layer {layer} at {:?}: {actual:?}, not {expected:?}",
            ground_under(&camera, at, level)
        );
    }
    harness.renderer.set_debug_view(DebugView::Overdraw);
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let once = display(heat(overdraw_position(1)));
    for pixel in [(SIDE / 4, SIDE / 4), (SIDE / 2, SIDE / 2), (3 * SIDE / 4, SIDE / 4)] {
        assert!(near(byte(&frame, pixel), once), "{pixel:?}: {:?}, not one fragment", byte(&frame, pixel));
    }
    assert!(harness.renderer.stats().debug_view.pipelines > 0);

    // The slope: the strips under the rule.
    let camera = over_the_strips();
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(strips(true))).expect("draws");
    harness.renderer.set_debug_view(DebugView::MaterialIds);
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    // 30°: below the rule, the layer's colour a sixth darker.
    let thirty = region_color(0).map(|channel| channel * (1.0 - 0.5 * 30.0 / 90.0));
    let actual = byte(&frame, pixel_from(&camera, on_strip(0, 0.5)));
    assert!(near(actual, display(thirty)), "30°: {actual:?}, not {:?}", display(thirty));
    // 45°: past the rule's end, the stripes' tone throughout.
    let actual = byte(&frame, pixel_from(&camera, on_strip(3, 0.5)));
    assert!(near(actual, display([0.12; 3])), "45°: {actual:?}");
}

/// Terrain in the overdraw view's order (M6 W22d): the view replays terrain in the slot the main pass on its own
/// depth draws it in, after the opaque characters and before the world's meshes, so it counts what that order
/// keeps: one fragment over a world square sunk under the ground, which terrain's depth rejects, and one over a
/// character's square standing on it, whose depth rejects terrain's (two where the replay drew terrain first). The
/// replay builds its own ground slot: [`terrain_wins_an_exact_depth_tie_on_the_main_passs_own_depth`] holds the
/// frame's. The frame itself shows the character's square and not the sunk one.
#[test]
#[ignore = "needs a GPU"]
fn terrain_draws_after_the_opaque_characters_and_before_the_worlds_meshes() {
    let camera = looking_down([0.0, 0.0], 6.0);
    let level = metres(raw_height(0.0));
    // Two metre squares lying level, facing up: the world's a metre under the ground, the character's a metre over it.
    let lying =
        |at: Vec3| Mat4::from_rotation_translation(Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2), at);
    let (sunk, standing) = (Vec3::new(-2.5, level - 1.0, 0.0), Vec3::new(2.5, level + 1.0, 0.0));
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(painted(&BLEND_LAYERS, |_| 0.0, |_| 0))).expect("draws");
    harness.add_surface(lying(sunk), Vec3::new(4.0, 0.0, 4.0));
    let material = harness.material(&AnimeCharacterMaterial {
        base_color: [0.9, 0.9, 0.1, 1.0],
        light_split: LightSplit { threshold: -1.0, softness: 0.02 },
        regions: vec![CharacterRegion { shade_color: [1.0; 3], ..CharacterRegion::default() }],
        rim: Rim { strength: 0.0, ..Rim::default() },
        outline: Outline { width: 0.0, ..Outline::default() },
        ..AnimeCharacterMaterial::default()
    });
    let mesh = harness.mesh(&wall(0.0, 1.0), material);
    let id = harness.add(mesh);
    harness.place(MeshInstance { id, mesh, transform: lying(standing) });

    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    assert_eq!(harness.renderer.stats().main_depth, MainDepth::Own);
    let (over_sunk, over_standing) = (pixel_from(&camera, sunk), pixel_from(&camera, standing));
    let ground = (SIDE / 2, SIDE / 2);
    let shown = frame.linear(over_standing);
    assert!(shown.x > 2.0 * shown.z && shown.y > 2.0 * shown.z, "the character's square shows: {shown}");
    let hidden = frame.linear(over_sunk);
    assert!(hidden.z < 2.0 * hidden.y + 0.01, "the sunk square's magenta glow is hidden: {hidden}");

    harness.renderer.set_debug_view(DebugView::Overdraw);
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let once = overdraw_display(1);
    for (pixel, what) in
        [(ground, "the ground"), (over_sunk, "the sunk square"), (over_standing, "the character")]
    {
        let actual = srgb_byte(&frame, pixel);
        assert!(
            (0..3).all(|c| actual[c].abs_diff(once[c]) <= 2),
            "{what}: {actual:?}, not one fragment ({once:?}; two: {:?})",
            overdraw_display(2)
        );
    }
}

/// Terrain first in the frame's main pass (M6 W22d): on its own depth, terrain draws before the world's meshes, so
/// where a world square lies exactly in its plane it wins the tie (`Greater` keeps the first drawn) and shows; drawn
/// after them, as before W22d, the square showed. The tie is exact: level ground at the shape's lowest height
/// (raw 0, decoded exactly), the square at the same height, seen straight down, so every vertex of both has the same
/// depth.
#[test]
#[ignore = "needs a GPU"]
fn terrain_wins_an_exact_depth_tie_on_the_main_passs_own_depth() {
    let level = SHAPE.height_min;
    let eye = Vec3::new(0.0, level + 6.0, 0.0);
    let camera = CameraData::look_at(
        eye,
        Vec3::new(0.0, level, 0.0),
        Vec3::NEG_Z,
        std::f32::consts::FRAC_PI_2,
        1.0,
        0.05,
    );
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(painted(&BLEND_LAYERS, |_| level, |_| 0))).expect("draws");
    // A glowing magenta square four metres a side lying in the ground's plane under the eye.
    let lying = Mat4::from_scale_rotation_translation(
        Vec3::splat(2.0),
        Quat::from_rotation_x(-std::f32::consts::FRAC_PI_2),
        Vec3::new(0.0, level, 0.0),
    );
    harness.add_surface(lying, Vec3::new(4.0, 0.0, 4.0));
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    assert_eq!(harness.renderer.stats().main_depth, MainDepth::Own);
    let middle = SIDE / 2;
    let mut square = 0;
    for y in (middle - 8..=middle + 8).step_by(4) {
        for x in (middle - 8..=middle + 8).step_by(4) {
            let color = frame.linear((x, y));
            if color.z > 2.0 * color.y + 0.05 {
                square += 1;
            }
        }
    }
    assert_eq!(square, 0, "the square shows at {square} of 25 pixels: terrain lost the tie");
}

/// The overdraw view's colour for `fragments` a pixel, in display bytes.
fn overdraw_display(fragments: u32) -> [u8; 3] {
    heat(overdraw_position(fragments)).map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8)
}

/// `frame`'s `pixel` in sRGB bytes.
fn srgb_byte(frame: &super::vfx::Frame, pixel: (u32, u32)) -> [u8; 3] {
    frame.linear(pixel).to_array().map(|channel| {
        let encoded =
            if channel <= 0.003_130_8 { channel * 12.92 } else { 1.055 * channel.powf(1.0 / 2.4) - 0.055 };
        (encoded * 255.0).round() as u8
    })
}

/// The frame of [`view`] with snow lying (M6 V5): the snow's share alone, no fall.
fn snowed(packet: &mut FramePacket) {
    view(packet);
    packet.weather = sapphire_render::Weather { snow: 1.0, ..sapphire_render::Weather::DRY };
}

/// The weather's cover on terrain (M6 V5): a covered frame draws the ground through the main pass's covered
/// pipelines, whitening it where it faces up (the rolling ground all does), built on that frame as first uses
/// where no load declared a cover, the covered pair alone, the bare ones kept, and kept after it; a bare frame
/// after it draws byte for byte as before. A warm-up declaring a cover builds them with the rest, so its first
/// covered frame builds nothing, and so does a later one declaring a cover alone over terrain built bare (a scene's
/// tool snow after its zone's load, M6 V7).
#[test]
#[ignore = "needs a GPU"]
fn snow_lies_on_terrain_through_its_covered_pipelines_and_a_bare_frame_draws_as_before() {
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let bare = harness.render(view);
    let plain = harness.renderer.stats().terrain_pipelines;
    let built = harness.renderer.stats().pipelines.first_use_builds;

    let snow = harness.render(snowed);
    let stats = harness.renderer.stats();
    assert_eq!(stats.terrain_pipelines, plain + 2, "the main pass's covered pair, kept with the rest");
    let covered = stats.pipelines.first_use_builds - built;
    assert_eq!(covered, 2, "an undeclared cover builds its covered pair as it comes, and nothing else");
    let (mut whiter, mut seen) = (0, 0);
    for y in (SIDE / 2..SIDE).step_by(3) {
        for x in (0..SIDE).step_by(3) {
            let (before, after) = (bare.linear((x, y)), snow.linear((x, y)));
            seen += 1;
            // Snow is near white: the layer's two dim channels rise.
            if after.min_element() > before.min_element() + 0.05 {
                whiter += 1;
            }
        }
    }
    assert!(whiter * 10 > seen * 9, "the snow lies on the ground: {whiter} of {seen}");

    let built = harness.renderer.stats().pipelines.first_use_builds;
    let again = harness.render(view);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built, "back to bare builds nothing");
    assert_eq!(again.pixels, bare.pixels, "a bare frame after the snow draws as before");
    harness.render(snowed);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built, "nor snow again");

    // Declared, the warm-up builds them.
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    let inventory = PipelineInventory { terrain: true, cover_surfaces: true, ..PipelineInventory::default() };
    assert!(harness.renderer.prewarm(&inventory) > 0);
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(snowed);
    harness.render(view);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built, "a declared cover builds nothing");
    assert_eq!(harness.renderer.stats().terrain_pipelines, plain + 2);

    // Terrain declared bare and drawn, then a cover declared alone: that warm-up builds terrain's covered set.
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    assert!(
        harness.renderer.prewarm(&PipelineInventory { terrain: true, ..PipelineInventory::default() }) > 0
    );
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    let built = harness.renderer.stats().pipelines.first_use_builds;
    let cover = PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() };
    assert!(harness.renderer.prewarm(&cover) > 0, "the cover's own and terrain's covered set");
    harness.render(snowed);
    assert_eq!(
        harness.renderer.stats().pipelines.first_use_builds,
        built,
        "a cover declared later builds nothing"
    );
    assert_eq!(harness.renderer.stats().terrain_pipelines, plain + 2);
}

/// The test's settings with the covered wet in place of the default's open one (M6 W24c): `wet` picks the covered
/// wet or none.
fn covered_wet(wet: bool) -> RenderSettings {
    let mut settings = flat_settings();
    (settings.terrain.wet, settings.terrain.wet_open) = (wet, false);
    settings
}

/// The test's view in full rain, wet and puddled.
fn rained(packet: &mut FramePacket) {
    view(packet);
    packet.weather = sapphire_render::Weather { wetness: 1.0, puddles: 1.0, ..sapphire_render::Weather::DRY };
}

/// The rain's wet on terrain (M6 W24): a wet frame draws the ground through the covered pipelines, darker wherever
/// the sky reaches it and to the byte as dry under a roof; a dry frame before and after it draws through the plain
/// ones, to the byte; a load that declares wet surfaces builds them with the rest, so its first rain builds nothing;
/// and Mobile-Low's ground, or a tier that draws no cover, stays dry in the plain ones.
#[test]
#[ignore = "needs a GPU"]
fn rain_darkens_terrain_where_the_sky_reaches_it_and_a_dry_frame_draws_as_before() {
    let mut harness = Harness::new(covered_wet(true));
    let declared = PipelineInventory { terrain: true, wet_surfaces: true, ..PipelineInventory::default() };
    harness.render(view);
    assert!(harness.renderer.prewarm(&declared) > 0);
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let dry = harness.render(view);
    let built = harness.renderer.stats().pipelines.first_use_builds;
    let wet = harness.render(rained);
    assert_eq!(harness.renderer.stats().pipelines.first_use_builds, built, "a declared rain builds nothing");
    let ground = |x: u32, y: u32| (x, SIDE / 2 + y / 2);
    let each = || (0..SIDE).step_by(3).flat_map(|x| (0..SIDE).step_by(3).map(move |y| ground(x, y)));
    let darker = |frame: &super::vfx::Frame, pixel| {
        let (before, after) = (dry.linear(pixel), frame.linear(pixel));
        after.max_element() < before.max_element() * 0.85
    };
    let (seen, dark) = (each().count(), each().filter(|&pixel| darker(&wet, pixel)).count());
    assert!(dark * 20 > seen * 19, "the rain darkens the ground: {dark} of {seen}");

    // A roof 8 m up over half of it, x under 0: to the byte as dry beneath, as wet beyond.
    let mut roof = ShelterMap::open([-128.0; 2], 0.5, 128);
    for row in roof.heights.as_chunks_mut::<128>().0 {
        row[..64].fill(encode_height(8.0));
    }
    let roof = Arc::new(roof);
    let sheltered = |packet: &mut FramePacket| {
        rained(packet);
        packet.precipitation =
            PrecipitationFrame { shelter: Some(Arc::clone(&roof)), ..PrecipitationFrame::default() };
    };
    let half = harness.render(sheltered);
    let (mut under, mut open) = (0, 0);
    for pixel in each() {
        under += usize::from(half.linear(pixel) == dry.linear(pixel));
        open += usize::from(half.linear(pixel) == wet.linear(pixel));
    }
    assert!(under * 10 > seen * 3, "dry under the roof: {under} of {seen}");
    assert!(open * 10 > seen * 3, "wet in the open: {open} of {seen}");
    assert_eq!(harness.render(view).pixels, dry.pixels, "a dry frame after the rain draws as before");

    // Built bare, and dry: the plain pipelines alone, which draw the same.
    let mut bare = Harness::new(covered_wet(true));
    bare.render(view);
    bare.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    assert_eq!(bare.render(view).pixels, dry.pixels, "declared or not, a dry frame is the plain pipelines'");
    let plain = bare.renderer.stats().terrain_pipelines;
    bare.render(rained);
    assert_eq!(
        bare.renderer.stats().terrain_pipelines,
        plain + 2,
        "the covered pair as the rain comes, no other"
    );

    // No tier's ground takes the covered wet since M6 W24b's step, nor does a tier that draws no cover.
    for tier in TierTable::shipped().tiers() {
        assert!(!tier.render_settings().terrain.wet, "{:?}", tier.id);
    }
    for wet in [false, true] {
        let mut settings = covered_wet(wet);
        settings.cover_surfaces.cover = !wet;
        let mut harness = Harness::new(settings);
        harness.render(view);
        harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
        assert_eq!(harness.render(view).pixels, dry.pixels);
        assert_eq!(harness.render(rained).pixels, dry.pixels, "dry ground in the rain");
        assert_eq!(harness.renderer.stats().terrain_pipelines, plain, "through the plain pipelines");
    }

    // The wet without shelter, every tier's since M6 W24b's step (Mobile-Low's from W24) and the default's since
    // W24c: as dark in the rain through the plain pipelines, under the roof too, and dry as before when it stops.
    for tier in TierTable::shipped().tiers() {
        assert!(tier.render_settings().terrain.wet_open, "{:?}", tier.id);
    }
    let settings = flat_settings();
    assert!(settings.terrain.wet_open && !settings.terrain.wet, "the default's wet is the tiers'");
    let mut open = Harness::new(settings);
    open.render(view);
    open.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    assert_eq!(open.render(view).pixels, dry.pixels, "a dry frame draws as before");
    let soaked = open.render(rained);
    assert_eq!(open.renderer.stats().terrain_pipelines, plain, "through the plain pipelines");
    let dark = each().filter(|&pixel| darker(&soaked, pixel)).count();
    assert!(dark * 20 > seen * 19, "the rain darkens the ground: {dark} of {seen}");
    let roofed = open.render(sheltered);
    assert!(each().all(|pixel| roofed.linear(pixel) == soaked.linear(pixel)), "no shelter read");
}

/// Trenches on terrain (M6 V8b): a body's walk through the snow darkens the ground along its path and leaves the rest
/// as the snow without a press draws it, to the byte.
#[test]
#[ignore = "needs a GPU"]
fn a_walk_leaves_a_trench_in_terrains_snow_and_nothing_beside_it() {
    let camera = looking_down([0.0, 0.0], 3.0);
    let level = metres(raw_height(0.0));
    let walked = |settings: RenderSettings| {
        let mut harness = Harness::new(settings);
        let cover = PipelineInventory { terrain: true, cover_surfaces: true, ..PipelineInventory::default() };
        harness.renderer.prewarm(&cover);
        harness.renderer.set_terrain(Some(painted(&BLEND_LAYERS, |_| 0.0, |_| 0))).expect("draws");
        let built = harness.renderer.stats().pipelines.first_use_builds;
        let mut draw = |step: u32, walks: bool| {
            let frame = harness.render(|packet| {
                seen_from(camera)(packet);
                // Dim enough that the snow isn't white past the display's top.
                packet.sun.intensity = 0.5;
                packet.weather = sapphire_render::Weather { snow: 1.0, ..sapphire_render::Weather::DRY };
                packet.time_seconds = 1.0 + f64::from(step) / 30.0;
                if walks {
                    let radius = 0.3;
                    let base = Vec3::new(-1.5 + 0.15 * step as f32, level + radius, 0.0);
                    packet.characters.push(CharacterInstance {
                        id: InstanceId(1),
                        lighting: CharacterLighting::unstyled(packet.sun),
                        face: CharacterFace::default(),
                        body: CharacterBody::capsule(base, base + Vec3::Y * 1.4, radius),
                        opacity: 1.0,
                        drive: MaterialDrive::NONE,
                    });
                }
            });
            let press = harness.renderer.stats().grass_trail.press;
            assert_eq!(press.bodies, u32::from(walks && press.bytes > 0), "contact at step {step}");
            frame
        };
        for step in 0..=20 {
            draw(step, true);
        }
        let frame = draw(21, false);
        let stats = harness.renderer.stats();
        assert_eq!(stats.pipelines.first_use_builds, built, "declared, trenches build nothing as they come");
        (frame, stats.grass_trail.press)
    };
    let (trench, stats) = walked(flat_settings());
    assert!(stats.bytes > 0, "{stats:?}");
    let (smooth, none) = walked(RenderSettings { snow_press: SnowPressSettings::OFF, ..flat_settings() });
    assert_eq!(none.bytes, 0);
    let (mut darker, mut lane) = (0, 0);
    for y in 0..SIDE {
        for x in 0..SIDE {
            let [ground_x, ground_z] = ground_under(&camera, (x as f32 + 0.5, y as f32 + 0.5), level);
            let (after, before) = (trench.linear((x, y)), smooth.linear((x, y)));
            if ground_z.abs() > 0.5 || ground_x.abs() > 2.1 {
                assert_eq!(after, before, "untouched at ({ground_x}, {ground_z})");
            } else if ground_z.abs() < 0.12 && ground_x.abs() < 1.4 {
                lane += 1;
                darker += u32::from(after.element_sum() < 0.95 * before.element_sum());
            }
        }
    }
    assert!(lane > 50 && darker == lane, "{darker} of the lane's {lane} pixels are darker");
}

/// Terrain in the wireframe view (M6 W13c): its quarters' edges in the environment's tone, a line along every
/// square's sides and diagonal, where W13b's drew none (terrain only hid the edges behind it). Seen straight down
/// from 6 m over level ground, a square is 10.7 pixels a side: every run of the frame's middle row crosses a
/// line at least every 16 pixels, and with the terrain gone no pixel is the tone.
#[test]
#[ignore = "needs a GPU"]
fn the_wireframe_draws_terrains_edges() {
    let display = |color: [f32; 3]| color.map(|channel| (channel.clamp(0.0, 1.0) * 255.0).round() as u8);
    let byte = |frame: &super::vfx::Frame, pixel: (u32, u32)| {
        frame.linear(pixel).to_array().map(|channel| {
            let encoded = if channel <= 0.003_130_8 {
                channel * 12.92
            } else {
                1.055 * channel.powf(1.0 / 2.4) - 0.055
            };
            (encoded * 255.0).round() as u8
        })
    };
    let (family, tone) = WIREFRAME_TONES[0];
    assert_eq!(family, "environment");
    let tone = display(tone);
    let lined = |frame: &super::vfx::Frame, pixel| {
        let actual = byte(frame, pixel);
        (0..3).all(|c| actual[c].abs_diff(tone[c]) <= 3)
    };
    let camera = looking_down([0.0, 0.0], 6.0);
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(painted(&BLEND_LAYERS, |_| 0.0, |_| 0))).expect("draws");
    harness.renderer.set_debug_view(DebugView::Wireframe);
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    let every = (0..SIDE).flat_map(|y| (0..SIDE).map(move |x| (x, y)));
    let lines = every.clone().filter(|&pixel| lined(&frame, pixel)).count() as u32;
    assert!(lines > SIDE * SIDE / 10, "{lines} pixels of terrain's edges");
    let mut gap = 0;
    for x in 0..SIDE {
        gap = if lined(&frame, (x, SIDE / 2)) { 0 } else { gap + 1 };
        assert!(gap <= 16, "no line for {gap} pixels by ({x}, {})", SIDE / 2);
    }

    harness.renderer.set_terrain(None).expect("none");
    harness.render(seen_from(camera));
    let frame = harness.render(seen_from(camera));
    assert_eq!(every.filter(|&pixel| lined(&frame, pixel)).count(), 0, "no terrain, no edges");
}

/// A cover declared after the terrain's warm-up (M6 V5, the fix of line 42): a zone's warm-up builds terrain bare,
/// and a later inventory that declares a cover warms the live terrain covered, so its first covered frame builds
/// nothing. As a warm-up's step, and as the frame's thread takes one in whose job was made before the terrain came.
#[test]
#[ignore = "needs a GPU"]
fn a_cover_declared_after_the_terrain_warms_it_covered() {
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    let plain = harness.renderer.stats().terrain_pipelines;

    // The zone's warm-up, then the stage's own declaring a cover.
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    assert!(
        harness.renderer.prewarm(&PipelineInventory { terrain: true, ..PipelineInventory::default() }) > 0
    );
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    // From here a build on the frame's thread counts, a load's take-in's too: the warm-up's step builds the
    // covered terrain off it.
    harness.renderer.count_hitches_from_now();
    let hitches = harness.renderer.stats().pipelines.frame_thread_builds;
    harness.renderer.prewarm(&PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() });
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(snowed);
    harness.render(view);
    assert_eq!(
        harness.renderer.stats().pipelines.first_use_builds,
        built,
        "a cover declared later builds nothing"
    );
    assert_eq!(
        harness.renderer.stats().pipelines.frame_thread_builds,
        hitches,
        "the covered terrain is built off the frame's thread, in the warm-up's step"
    );
    assert_eq!(harness.renderer.stats().terrain_pipelines, plain + 2);

    // A warm-up whose job was made before the terrain came: taking it in builds the live terrain covered.
    let mut harness = Harness::new(flat_settings());
    harness.render(view);
    let request =
        harness.renderer.warm(&PipelineInventory { cover_surfaces: true, ..PipelineInventory::default() });
    assert!(!harness.renderer.is_warm(request), "the cover's warm-up builds off the frame");
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    for _ in 0..30_000 {
        if harness.renderer.is_warm(request) {
            break;
        }
        harness.renderer.take_in_warm_up();
        std::thread::sleep(std::time::Duration::from_millis(1));
    }
    assert!(harness.renderer.is_warm(request), "the warm-up is taken in");
    let built = harness.renderer.stats().pipelines.first_use_builds;
    harness.render(snowed);
    assert_eq!(
        harness.renderer.stats().pipelines.first_use_builds,
        built,
        "nor one taken in after the terrain came"
    );
    assert_eq!(harness.renderer.stats().terrain_pipelines, plain + 2);
}

/// The frame of [`view`] under a storm deck (M6 V12), its shadow on the ground.
fn decked(packet: &mut FramePacket) {
    view(packet);
    let deck = StormDeck { cover: 0.6, base: 650.0, darkness: 0.8, drift: 1.2 };
    packet.storm = StormSky { deck, ..StormSky::default() };
}

/// A cover and a storm deck both first drawn on one frame no load declared, as a blizzard's (M6 Z1c): terrain built
/// bare and unshadowed is built again whole, not given its covered pair alone, so that bare ground under a deck after
/// it is shadowed as a load that declared both draws it.
#[test]
#[ignore = "needs a GPU"]
fn a_blizzards_first_frame_leaves_bare_terrain_casting_the_decks_shadow() {
    let shadows = ShadowSettings { clouds: true, ..ShadowSettings::default() };
    let settings = RenderSettings { shadows: Some(shadows), ..flat_settings() };
    let ground = |declared: bool| {
        let mut harness = Harness::new(settings);
        harness.render(view);
        if declared {
            harness.renderer.prewarm(&PipelineInventory {
                terrain: true,
                cover_surfaces: true,
                storm_sky: true,
                ..PipelineInventory::default()
            });
        }
        harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
        harness.render(view);
        harness.render(|packet: &mut FramePacket| {
            snowed(packet);
            let weather = packet.weather;
            decked(packet);
            packet.weather = weather;
        });
        harness.render(decked)
    };
    let (undeclared, declared) = (ground(false), ground(true));
    assert!(undeclared.pixels == declared.pixels, "the deck's shadow lies on bare ground either way");
    let mut harness = Harness::new(flat_settings());
    harness.renderer.set_terrain(Some(terrain())).expect("the test terrain draws");
    harness.render(view);
    assert!(harness.render(decked).pixels != declared.pixels, "and it's seen there");
}

/// The lamp of [`ground_by_a_lamp`]: warm, 8 m of range, 2 m over the ground's middle.
const LAMP: LocalLight = LocalLight {
    position: Vec3::new(0.0, 2.0, 0.0),
    color: Vec3::new(1.0, 0.7, 0.4),
    intensity: 3.0,
    range: 8.0,
    kind: LightKind::Point,
};

/// Flat grey ground at night (no sun), seen from 24 m straight over its middle, on `path`, with the tier's
/// terrain lights by object `on`, by [`LAMP`] or with none: each frame and its stats, the second frame first.
fn ground_by_a_lamp(path: LightPath, on: bool, lamp: bool) -> [(super::vfx::Frame, RenderStats); 2] {
    ground_by(path, on, if lamp { vec![LAMP] } else { Vec::new() })
}

/// [`ground_by_a_lamp`]'s ground and view, lit by `lights`.
fn ground_by(path: LightPath, on: bool, lights: Vec<LocalLight>) -> [(super::vfx::Frame, RenderStats); 2] {
    ground_capped(path, on, 4, lights)
}

/// [`ground_by`], each quarter's list holding at most `cap` lights (M6 W13e).
fn ground_capped(
    path: LightPath,
    on: bool,
    cap: u32,
    lights: Vec<LocalLight>,
) -> [(super::vfx::Frame, RenderStats); 2] {
    let mut settings = flat_settings();
    settings.light_path = path;
    settings.terrain.object_lights = on;
    settings.terrain.object_light_cap = cap;
    let mut harness = Harness::new(settings);
    let tiles = painted(&[[160, 160, 160]], |_| 0.0, |_| 0);
    harness.renderer.set_terrain(Some(tiles)).expect("the test terrain draws");
    let camera = looking_down([0.0, 0.0], 24.0);
    let night = |packet: &mut FramePacket| {
        seen_from(camera)(packet);
        packet.sun.intensity = 0.0;
        packet.lights.extend_from_slice(&lights);
    };
    let first = harness.render(night);
    let first = (first, harness.renderer.stats());
    let second = harness.render(night);
    [(second, harness.renderer.stats()), first]
}

/// On the per-object light path (the phones') each quarter terrain draws takes a list of its own (M6 W13d): a lamp
/// over the ground lights it as the clustered path does, its pool ending at its range, where before the ground
/// took no local light; the quarters it reaches hold it, the rest none, and a second frame chooses none again. With
/// the tier's switch off it takes none, as before, through the pipelines as they were.
#[test]
#[ignore = "needs a GPU"]
fn a_lamp_lights_terrain_on_the_per_object_path_and_not_past_its_range() {
    let [(dark, _), _] = ground_by_a_lamp(LightPath::PerObject, true, false);
    let [(lit, stats), (_, first)] = ground_by_a_lamp(LightPath::PerObject, true, true);
    let [(clustered, _), _] = ground_by_a_lamp(LightPath::Clustered, true, true);
    let [(off, off_stats), _] = ground_by_a_lamp(LightPath::PerObject, false, true);
    let camera = looking_down([0.0, 0.0], 24.0);
    let foot = pixel_from(&camera, Vec3::ZERO);
    let red = |frame: &super::vfx::Frame, at| frame.linear(at).x;
    assert!(
        red(&lit, foot) > red(&dark, foot) + 0.1,
        "lit under the lamp: {} {}",
        red(&lit, foot),
        red(&dark, foot)
    );
    let (mut inside, mut outside) = (0, 0);
    for y in (2..SIDE - 2).step_by(3) {
        for x in (2..SIDE - 2).step_by(3) {
            let [gx, gz] = ground_under(&camera, (x as f32 + 0.5, y as f32 + 0.5), 0.0);
            let reach = Vec3::new(gx, 0.0, gz).distance(LAMP.position);
            let (here, at_night) = (lit.linear((x, y)), dark.linear((x, y)));
            assert!(
                here.abs_diff_eq(clustered.linear((x, y)), 0.01),
                "({x}, {y}), {reach} m from the lamp: {here} by object, {} by cluster",
                clustered.linear((x, y))
            );
            if reach > LAMP.range + 0.5 {
                assert!(here.abs_diff_eq(at_night, 0.004), "({x}, {y}) is past its range: {here} {at_night}");
                outside += 1;
            } else if reach < LAMP.range - 3.0 {
                assert!(
                    here.x > at_night.x + 0.02,
                    "({x}, {y}), {reach} m off, takes the lamp: {here} {at_night}"
                );
                inside += 1;
            }
        }
    }
    assert!(inside > 30 && outside > 1000, "{inside} inside, {outside} outside");

    // Its quarters' lists: those near the lamp hold it, the rest none; kept on the second frame.
    assert_eq!(stats.lights.drawn, 1, "{:?}", stats.lights);
    // The first frame chooses every quarter's (a patch draws one to four of them), the second none.
    let quarters = first.terrain.light_lists;
    assert!(
        quarters >= stats.terrain.patches_drawn() && stats.terrain.light_lists == 0,
        "{:?}",
        stats.terrain
    );
    assert!(stats.terrain.patches_lit > 0 && stats.terrain.patches_lit < quarters, "{:?}", stats.terrain);
    assert_eq!(stats.lights.room_over_limit, 0);
    // Off: the ground takes no local light, through the pipelines as they were, and no list is chosen.
    assert_eq!(off.pixels, dark.pixels, "the switch off draws the ground as before the lamp");
    assert_eq!((off_stats.terrain.light_lists, off_stats.terrain.patches_lit), (0, 0));
}

/// A quarter keeps its four most influential lights (M6 W13d): four bright lamps over the middle and a dim fifth
/// among them, which reaches no quarter they don't, light the ground on the per-object path as the four alone do,
/// while the clustered path takes the fifth too.
#[test]
#[ignore = "needs a GPU"]
fn a_quarter_keeps_its_four_most_influential_lights() {
    let bright = [[-1.0, -1.0], [1.0, -1.0], [-1.0, 1.0], [1.0, 1.0]].map(|[x, z]| LocalLight {
        position: Vec3::new(x, 2.0, z),
        intensity: 0.4,
        ..LAMP
    });
    let dim = LocalLight { intensity: 0.2, ..LAMP };
    let five: Vec<_> = bright.iter().copied().chain([dim]).collect();
    let [(four_only, _), _] = ground_by(LightPath::PerObject, true, bright.to_vec());
    let [(by_object, stats), _] = ground_by(LightPath::PerObject, true, five.clone());
    let [(by_cluster, _), _] = ground_by(LightPath::Clustered, true, five);
    assert_eq!(stats.lights.drawn, 5, "{:?}", stats.lights);
    assert_eq!(by_object.pixels, four_only.pixels, "the dim fifth lights no quarter the four reach");
    // The clustered path takes the fifth where it reaches.
    let mut brighter = 0;
    for y in (2..SIDE - 2).step_by(3) {
        for x in (2..SIDE - 2).step_by(3) {
            brighter += u32::from(by_cluster.linear((x, y)).x > by_object.linear((x, y)).x + 0.003);
        }
    }
    assert!(brighter > 30, "{brighter} pixels take the fifth by cluster");
}

/// Mobile-Low's cap (M6 W13e): a quarter takes its one most influential light. Four lamps over the middle each light
/// the ground under them, but where their pools overlap a pixel takes one alone, so the capped ground is nowhere
/// brighter than the four lists' and darker where the pools meet; the same quarters are lit.
#[test]
#[ignore = "needs a GPU"]
fn a_capped_quarter_takes_its_one_most_influential_light() {
    let lamps: Vec<_> = [[-3.0, -3.0], [3.0, -3.0], [-3.0, 3.0], [3.0, 3.0]]
        .map(|[x, z]| LocalLight { position: Vec3::new(x, 2.0, z), intensity: 0.4, ..LAMP })
        .to_vec();
    let [(four, four_stats), _] = ground_capped(LightPath::PerObject, true, 4, lamps.clone());
    let [(one, one_stats), _] = ground_capped(LightPath::PerObject, true, 1, lamps);
    let [(dark, _), _] = ground_by_a_lamp(LightPath::PerObject, true, false);
    assert_eq!(one_stats.terrain.patches_lit, four_stats.terrain.patches_lit, "{:?}", one_stats.terrain);
    let camera = looking_down([0.0, 0.0], 24.0);
    for lamp in [[-3.0, -3.0], [3.0, -3.0], [-3.0, 3.0], [3.0, 3.0]] {
        let foot = pixel_from(&camera, Vec3::new(lamp[0], 0.0, lamp[1]));
        assert!(
            one.linear(foot).x > dark.linear(foot).x + 0.05,
            "each lamp still lights the ground under it"
        );
    }
    let mut darker = 0;
    for y in (2..SIDE - 2).step_by(3) {
        for x in (2..SIDE - 2).step_by(3) {
            let (capped, whole) = (one.linear((x, y)), four.linear((x, y)));
            assert!(capped.x <= whole.x + 0.004, "({x}, {y}) brighter capped: {capped} {whole}");
            darker += u32::from(capped.x + 0.01 < whole.x);
        }
    }
    assert!(darker > 30, "{darker} pixels where the pools meet take one lamp alone");
}

/// A shadowed spot over the ground lights it on the per-object path as the clustered path does (M6 W13d).
#[test]
#[ignore = "needs a GPU"]
fn a_shadowed_spot_lights_terrain_on_the_per_object_path_as_by_cluster() {
    let spot = LocalLight {
        position: Vec3::new(0.0, 6.0, 0.0),
        intensity: 6.0,
        range: 12.0,
        kind: LightKind::Spot { direction: Vec3::NEG_Y, inner_angle: 0.4, outer_angle: 0.6, shadow: true },
        ..LAMP
    };
    let [(dark, _), _] = ground_by(LightPath::PerObject, true, Vec::new());
    let [(by_object, stats), _] = ground_by(LightPath::PerObject, true, vec![spot]);
    let [(by_cluster, _), _] = ground_by(LightPath::Clustered, true, vec![spot]);
    assert!(stats.terrain.patches_lit > 0, "{:?}", stats.terrain);
    let foot = pixel_from(&looking_down([0.0, 0.0], 24.0), Vec3::ZERO);
    assert!(by_object.linear(foot).x > dark.linear(foot).x + 0.1, "lit under the spot");
    for y in (2..SIDE - 2).step_by(3) {
        for x in (2..SIDE - 2).step_by(3) {
            let (here, there) = (by_object.linear((x, y)), by_cluster.linear((x, y)));
            assert!(here.abs_diff_eq(there, 0.01), "({x}, {y}): {here} by object, {there} by cluster");
        }
    }
}

/// The nature walk's lamp (M6 V10c): `sapphire_pipeline::bench::nature::walk_lamp`'s light, as the stage places a
/// zone's light, 4.5 m over the ground's middle.
fn walk_lamp() -> LocalLight {
    let light = sapphire_pipeline::bench::nature::walk_lamp([0.0, 4.5, 0.0], false);
    let sapphire_zone::document::LightShape::Spot { direction, inner_degrees, outer_degrees, shadow } =
        light.shape
    else {
        panic!("the walk lamp is a spot");
    };
    LocalLight {
        position: Vec3::from(light.position),
        color: Vec3::from(light.color),
        intensity: light.intensity,
        range: light.range,
        kind: LightKind::Spot {
            direction: Vec3::from(direction),
            inner_angle: inner_degrees.to_radians(),
            outer_angle: outer_degrees.to_radians(),
            shadow,
        },
    }
}

/// The meadow's turf, sRGB: the middle of `bench/nature/surfaces/meadow.ptex.ron`'s ramp, about twice as green as
/// red.
const MEADOW: [u8; 3] = [0x74, 0xa2, 0x4c];

/// What a lamp adds to flat meadow at night, seen from 8 m straight over its middle on `path`, along the row
/// through the point under it, outward to the right: each pixel's distance from that point on the ground, in
/// metres, and the light it adds, linear.
fn pool_profile(path: LightPath, lamp: LocalLight) -> Vec<(f32, Vec3)> {
    let mut settings = flat_settings();
    settings.light_path = path;
    settings.terrain.object_lights = true;
    let mut harness = Harness::new(settings);
    harness.renderer.set_terrain(Some(painted(&[MEADOW], |_| 0.0, |_| 0))).expect("the test terrain draws");
    let camera = looking_down([0.0, 0.0], 8.0);
    let mut frame = |lights: &[LocalLight]| {
        let lights = lights.to_vec();
        harness.render(move |packet: &mut FramePacket| {
            seen_from(camera)(packet);
            packet.sun.intensity = 0.0;
            packet.lights.extend_from_slice(&lights);
        })
    };
    let dark = frame(&[]);
    let lit = frame(&[lamp]);
    let (x0, y) = pixel_from(&camera, Vec3::ZERO);
    (x0..SIDE)
        .map(|x| {
            let [gx, gz] = ground_under(&camera, (x as f32 + 0.5, y as f32 + 0.5), 0.0);
            (Vec3::new(gx, 0.0, gz).length(), lit.linear((x, y)) - dark.linear((x, y)))
        })
        .collect()
}

/// How far apart on the ground [`pool_falloff`] reads a gradient, in metres: four pixels of [`pool_profile`]'s, so
/// one 8-bit step of the output doesn't read as an edge.
const GRADIENT_SPAN: f32 = 0.5;

/// How a pool falls, from [`pool_profile`]: its peak's luminance, the steepest fall of luminance a metre over
/// [`GRADIENT_SPAN`] as a share of the peak, how far out it falls from three quarters of its peak to a tenth, in
/// metres, and its share of the peak halfway to where it ends (where it falls under a hundredth).
fn pool_falloff(profile: &[(f32, Vec3)]) -> (f32, f32, f32, f32) {
    let peak = profile.iter().map(|&(_, light)| luminance(light)).fold(0.0, f32::max);
    let steepest = profile
        .iter()
        .enumerate()
        .filter_map(|(i, &(r, light))| {
            let &(further, beyond) = profile[i..].iter().find(|&&(out, _)| out >= r + GRADIENT_SPAN)?;
            Some((luminance(light) - luminance(beyond)) / (further - r) / peak)
        })
        .fold(0.0, f32::max);
    let out = |share: f32| {
        profile.iter().find(|&&(_, light)| luminance(light) < share * peak).map_or(f32::MAX, |p| p.0)
    };
    let (end, rim) = (out(0.01), out(0.1) - out(0.75));
    let halfway =
        profile.iter().find(|&&(r, _)| r >= 0.5 * end).map_or(1.0, |&(_, light)| luminance(light) / peak);
    (peak, steepest, rim, halfway)
}

/// The nature walk's lamp lays a soft warm pool (M6 V10c): on flat meadow its light falls from its middle to
/// nothing with no rim, by a gradient bound across the pool's edge (nowhere faster than 0.6 of the peak a metre over
/// half a metre, and from three quarters of the peak to a tenth over more than 1.25 m) and no flat top (under 0.8
/// of the peak halfway out), on both light paths alike; and what it adds to the green turf is gold, its red at
/// least its green, never lime. V10's lamp (`[1.0, 0.72, 0.42]` × 8 over 26° to 40°, 12 m of range) fails each: a
/// plateau, clipped in the output, that ends in under a metre. A lamp 4.5 m up with a 40° cone has a pool about
/// 3.8 m across its radius, so a profile falling from the middle to nothing over all of it runs at about 0.5 a
/// metre at its steepest: the bound is that with room for the output's steps.
#[test]
#[ignore = "needs a GPU"]
fn the_walk_lamps_pool_fades_into_the_ground_warm() {
    let lamp = walk_lamp();
    let clustered = pool_profile(LightPath::Clustered, lamp);
    let by_object = pool_profile(LightPath::PerObject, lamp);
    for ((r, a), (_, b)) in clustered.iter().zip(&by_object) {
        assert!(a.abs_diff_eq(*b, 0.01), "{r} m out: {a} by cluster, {b} by object");
    }
    let (peak, steepest, rim, halfway) = pool_falloff(&clustered);
    eprintln!("the walk lamp: peak {peak}, steepest {steepest} a metre, rim {rim} m, halfway {halfway}");
    assert!(peak > 0.03, "the pool lights the ground: {peak}");
    assert!(steepest < 0.6, "nowhere faster than 0.6 of the peak a metre: {steepest}");
    assert!(rim > 1.25, "from three quarters to a tenth over {rim} m");
    assert!(halfway < 0.8, "no flat top: {halfway} of the peak halfway out");
    let middle = clustered[0].1;
    assert!(
        middle.x > 1.15 * middle.y && middle.y > middle.z,
        "amber on the turf, not lime or olive: {middle}"
    );

    let v10 = LocalLight {
        color: Vec3::new(1.0, 0.72, 0.42),
        intensity: 8.0,
        range: 12.0,
        kind: LightKind::Spot {
            direction: Vec3::NEG_Y,
            inner_angle: 26f32.to_radians(),
            outer_angle: 40f32.to_radians(),
            shadow: false,
        },
        ..lamp
    };
    let old = pool_profile(LightPath::Clustered, v10);
    let (_, steepest, rim, halfway) = pool_falloff(&old);
    eprintln!("V10's lamp: steepest {steepest} a metre, rim {rim} m, halfway {halfway}");
    assert!(
        steepest > 0.6 && rim < 1.25 && halfway > 0.8,
        "V10's rim is hard: {steepest} a metre, {rim} m, {halfway}"
    );
}
