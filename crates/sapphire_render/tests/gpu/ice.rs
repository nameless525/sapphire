//! Ice's tests that need a GPU (M6 V6, `sapphire_render::ice_surfaces`): a frozen body draws once, through the ice
//! pipelines and never through the water's, opaque and pale from above and dark from below; a renderer without ice
//! builds no ice pipelines (and a zone of ice alone no water pipeline), one whose load declared ice builds nothing
//! when the body comes, and a tier that draws no ice draws and builds none; every shipped tier draws it with its
//! own layers, and the layers under the top change what's drawn; the scene prepass's depth over the ice is the
//! ice's plane, and the main pass draws it over that depth; and a frame that keeps its own depth on a renderer
//! that may take the prepass's still hides what lies under the ice; and the cracks vary in brightness and leave
//! some edges dark, never one closed net of equally faint lines. Run with
//! `cargo test -p sapphire_render --test gpu ice:: -- --ignored --test-threads=1`.
//!
//! The water family's harness (`water.rs`): its lake, cut into squares, is the frozen body's mesh.

use std::sync::Arc;

use glam::Vec3;
use sapphire_assets::material::{AlphaMode, EnvironmentMaterial};
use sapphire_render::quality::TierTable;
use sapphire_render::{
    CameraData, IceSurfaceSettings, MainDepth, Msaa, PipelineFamily, PipelineInventory, RenderSettings,
    WaterLook,
};
use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};

use crate::water::{AMBIENT, FOV, Frame, HALF, Harness, Lake, OPEN, SIDE, settings};

/// A frozen body's look: shown, the renderer's own water material, so the ice's tint is its middle band.
fn frozen() -> WaterLook {
    WaterLook { shown: true, frozen: true, ..WaterLook::default() }
}

/// The frame's mean light, linear, over the pixels with anything drawn.
fn mean_light(frame: &Frame) -> f32 {
    let linear = |value: u8| {
        let c = f32::from(value) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let drawn: Vec<f32> = frame
        .pixels
        .iter()
        .filter(|pixel| pixel[..3].iter().any(|&value| value > 2))
        .map(|pixel| pixel[..3].iter().map(|&value| linear(value)).sum::<f32>() / 3.0)
        .collect();
    drawn.iter().sum::<f32>() / drawn.len().max(1) as f32
}

/// A frozen body draws once a frame through the ice pipelines, opaque over the whole lake, its triangles and bound
/// counted, and the water draws nothing; the top, lit by the hemisphere alone, is light, and seen from under the
/// sheet it's dark. Thawed, the same body draws as water and not as ice, the water's pipelines built then; frozen
/// again, it's ice.
#[test]
#[ignore = "needs a GPU"]
fn a_frozen_body_draws_once_through_ice_never_through_water() {
    let lake = Lake::new(OPEN, 4);
    let mut harness = Harness::new(settings(), AMBIENT);
    let body = harness.body(&lake, frozen());
    let above = harness.settle(2);
    let ice = above.stats.ice_surfaces;
    assert_eq!((ice.frames, ice.draws, ice.pipelines), (1, 1, 1));
    assert_eq!(ice.triangles, lake.indices.len() as u64 / 3);
    assert!(ice.bound_pixels > 0);
    assert_eq!((above.stats.water.draws, above.stats.water.underside_draws), (0, 0), "never as water");
    assert!(above.covered() > 100, "the sheet drawn from above");
    let middle = above.at(Lake::strip(1));
    // Light, and cyan where it's clear (M6 W21's deeper ice): red the least of it, every channel well lit.
    assert!(middle.min_element() > 0.15, "the top light in the hemisphere's light: {middle}");
    assert!(middle.z >= middle.x && middle.y >= middle.x, "tinted as its water, toward cyan: {middle}");
    let top = mean_light(&above);

    // A metre under, looking up and out: the underside, dark.
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, -1.0, 0.0), Vec3::new(1.5, 0.0, 0.0), Vec3::Y, FOV, 1.0, 0.05);
    let below = harness.settle(1);
    assert_eq!(below.stats.ice_surfaces.draws, 1, "the same draw from below");
    assert!(below.covered() > 100, "the underside drawn from below: {} pixels", below.covered());
    let under = mean_light(&below);
    assert!(under < top * 0.5, "the underside darker than the top: {under} against {top}");

    harness.camera = CameraData::look_at(Vec3::new(0.0, 6.0, 0.0), Vec3::ZERO, Vec3::NEG_Z, FOV, 1.0, 0.05);
    harness.renderer.set_water_look(body, WaterLook { frozen: false, ..frozen() });
    let thawed = harness.settle(1);
    assert_eq!((thawed.stats.water.draws, thawed.stats.ice_surfaces.draws), (1, 0), "thawed, water");
    assert_eq!(thawed.stats.water.pipelines, 2, "the water's pipelines built as it thawed");
    harness.renderer.set_water_look(body, frozen());
    let frozen = harness.settle(1);
    assert_eq!((frozen.stats.water.draws, frozen.stats.ice_surfaces.draws), (0, 1), "frozen again, ice");
    assert!(harness.renderer.free_water(body));
    let freed = harness.settle(1);
    assert_eq!(freed.stats.ice_surfaces.draws, 0, "freed, nothing");
}

/// The frosted rim lies along the ice's bank alone (M6 H8a): the same sheet, its info texture telling of a bank at
/// its first strip's edge and then of none within reach, draws that strip paler with the bank and every strip two
/// metres and more out the same either way, to a code value.
#[test]
#[ignore = "needs a GPU"]
fn the_rim_lies_along_the_bank_alone() {
    let draw = |strips: [(u8, u8); 4]| {
        let mut harness = Harness::new(settings(), AMBIENT);
        harness.body(&Lake::new(strips, 4), frozen());
        let above = harness.settle(2);
        harness.camera = CameraData::look_at(Vec3::new(0.0, -6.0, 0.0), Vec3::ZERO, Vec3::Z, FOV, 1.0, 0.05);
        (above, harness.settle(2))
    };
    // G is the signed shore distance, 4 a metre past 128.
    let (banked, below_bank) = draw([(40, 128), (40, 138), (40, 146), (40, 154)]);
    let (open, below_open) = draw([(40, 160), (40, 160), (40, 160), (40, 160)]);
    assert!(below_bank.covered() > 100);
    assert_eq!(below_bank.at(Lake::strip(0)), below_open.at(Lake::strip(0)), "no rim below");
    let light = |frame: &Frame, index| frame.at(Lake::strip(index)).element_sum();
    assert!(
        light(&banked, 0) > 1.05 * light(&open, 0),
        "the bank's strip is paler: {} against {}",
        light(&banked, 0),
        light(&open, 0)
    );
    for index in [2, 3] {
        let (near, far) = (light(&banked, index), light(&open, index));
        assert!((near - far).abs() < 0.02, "strip {index} takes no rim: {near} against {far}");
    }
}

/// A renderer that never saw a frozen body has no ice pipelines after its frames, a liquid body's among them; a
/// zone of ice alone builds the main pass's ice pipeline and no water pipeline; a renderer whose load declared ice
/// built them then, and the body builds nothing; and a tier that draws no ice builds none and draws the frozen body
/// not at all.
#[test]
#[ignore = "needs a GPU"]
fn a_renderer_without_ice_builds_no_ice_pipeline() {
    let lake = Lake::new(OPEN, 4);
    let mut liquid = Harness::new(settings(), AMBIENT);
    liquid.body(&lake, WaterLook { frozen: false, ..frozen() });
    let frame = liquid.settle(2);
    assert_eq!((frame.stats.ice_surfaces.pipelines, frame.stats.ice_surfaces.frames), (0, 0));
    let report = liquid.renderer.first_use_report();
    assert!(
        report.builds.iter().all(|build| build.family != PipelineFamily::Ice),
        "no ice pipelines: {report}"
    );

    let gpu = liquid.gpu.clone();
    let mut iced = Harness::on(gpu.clone(), settings(), AMBIENT);
    iced.body(&lake, frozen());
    let frame = iced.settle(1);
    assert_eq!(frame.stats.water.pipelines, 0, "no water pipeline for ice alone");
    assert_eq!(frame.stats.ice_surfaces.pipelines, 1);

    let mut declared = Harness::on(gpu.clone(), settings(), AMBIENT);
    let built = declared.renderer.prewarm(&PipelineInventory { ice: true, ..PipelineInventory::default() });
    assert!(built >= 1, "the ice pipelines prewarmed: {built}");
    let before = declared.renderer.stats().pipelines;
    declared.body(&lake, frozen());
    let frame = declared.settle(1);
    assert_eq!(
        frame.stats.pipelines.first_use_builds, before.first_use_builds,
        "a declared body builds nothing"
    );
    assert_eq!(frame.stats.ice_surfaces.draws, 1);

    let none = IceSurfaceSettings { ice: false, ..IceSurfaceSettings::default() };
    let mut off = Harness::on(gpu, RenderSettings { ice_surfaces: none, ..settings() }, AMBIENT);
    off.renderer.prewarm(&PipelineInventory { ice: true, ..PipelineInventory::default() });
    off.body(&lake, frozen());
    let frame = off.settle(2);
    let ice = frame.stats.ice_surfaces;
    assert_eq!((ice.pipelines, ice.draws), (0, 0), "a tier without ice");
    assert_eq!((frame.stats.water.draws, frame.covered()), (0, 0), "and never as water");
}

/// Every shipped tier draws the frozen body once through its ice pipelines, with its own constants and layers (3,
/// 3, 2 and 1), without a validation error; and, up close, three layers draw another picture than one (the
/// deeper layers' bubbles), and two another than three.
#[test]
#[ignore = "needs a GPU"]
fn every_tier_draws_the_ice_with_its_layers() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let lake = Lake::new(OPEN, 4);
    let mut layers = Vec::new();
    for tier in TierTable::shipped().tiers() {
        let settings = tier.render_settings();
        layers.push(settings.ice_surfaces.layers);
        let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
        harness.body(&lake, frozen());
        let frame = harness.settle(3);
        assert_eq!(frame.stats.ice_surfaces.draws, 1, "{:?}", tier.id);
        assert_eq!(frame.stats.water.draws, 0, "{:?}", tier.id);
        assert!(frame.covered() > 100, "{:?} draws the ice", tier.id);
    }
    assert_eq!(layers, [3, 3, 2, 1]);

    // A metre and a half over the ice, looking down at a slant: a pixel a centimetre or so, so the bubbles show.
    let pictures: Vec<Vec<[u8; 4]>> = [1, 2, 3]
        .into_iter()
        .map(|layers| {
            let ice = IceSurfaceSettings { layers, ..IceSurfaceSettings::default() };
            let mut harness =
                Harness::on(gpu.clone(), RenderSettings { ice_surfaces: ice, ..settings() }, AMBIENT);
            harness.camera = CameraData::look_at(
                Vec3::new(0.0, 1.5, 1.0),
                Vec3::new(0.0, 0.0, -0.5),
                Vec3::Y,
                FOV,
                1.0,
                0.05,
            );
            harness.body(&lake, frozen());
            harness.settle(2).pixels
        })
        .collect();
    let differ = |a: &[[u8; 4]], b: &[[u8; 4]]| a.iter().zip(b).filter(|(a, b)| a != b).count();
    let (one_three, two_three) = (differ(&pictures[0], &pictures[2]), differ(&pictures[1], &pictures[2]));
    assert!(one_three > 50, "three layers draw another picture than one: {one_three} pixels");
    assert!(two_three > 0, "three another than two: {two_three} pixels");
}

/// Where something reads the scene prepass (temporal AA here), the ice draws there too, last: straight down
/// from 6 m, every pixel the prepass covers holds the ice's plane's depth, and they are the pixels the frame shows
/// the ice in (within 5%, the temporal filter's edge ring), not the far plane under it, so temporal AA and depth of
/// field read the ice. Its pipelines are built: the main pass's and the prepass's, and the main pass's `Equal`
/// twin on the renderer that may load that depth. Each frame took the depth it asked for, and where the main pass
/// loads the prepass's (`MainDepth::FromPrepass`, M6 F5) the ice's twin draws over the same pixels, within 1%, as
/// where the main pass has its own. A device without 32-bit depth and a stencil keeps its own depth on both
/// frames, with no twin.
#[test]
#[ignore = "needs a GPU"]
fn the_prepass_depth_over_the_ice_is_the_ice_plane() {
    let lake = Lake::new(OPEN, 4);
    let taa = RenderSettings { temporal: true, msaa: Msaa::Off, ..RenderSettings::default() };
    let mut covered = Vec::new();
    for main_depth in [MainDepth::Own, MainDepth::FromPrepass] {
        let mut harness = Harness::new(RenderSettings { main_depth, ..taa }, AMBIENT);
        // The main pass tests `Equal` against the prepass's depth only on a device with 32-bit depth and a stencil.
        let ties = harness.gpu.caps().depth32float_stencil8;
        harness.body(&lake, frozen());
        harness.settle(2);
        let (frame, depth) = harness.settle_reading_depth();
        let taken = if ties { main_depth } else { MainDepth::Own };
        assert_eq!(frame.stats.main_depth, taken, "the frame's depth as it asked, where the device has it");
        let ice = frame.stats.ice_surfaces;
        // The main pass's and the prepass's, and the twin where the main pass may test `Equal`.
        let pipelines = 2 + u32::from(ties && main_depth == MainDepth::FromPrepass);
        assert_eq!((ice.draws, ice.pipelines), (1, pipelines), "{main_depth:?}: drawn, and its pipelines");
        let plane = (frame.camera.proj * frame.camera.view).project_point3(Vec3::ZERO).z;
        assert!(plane > 0.0, "{plane}");
        let held: Vec<f32> = depth.iter().copied().filter(|&depth| depth > 0.0).collect();
        let off = held.iter().filter(|&&depth| (depth - plane).abs() > plane * 1e-4).count();
        assert_eq!(off, 0, "{main_depth:?}: the prepass's depth over the ice is its plane's, {plane}");
        let shown = frame.covered();
        assert!(shown > 1000, "{main_depth:?}: {shown} pixels of ice");
        // The frame shows a little more than the sheet: the temporal filter's ring of blended pixels at its edge.
        assert!(
            held.len() <= shown && (shown - held.len()) * 20 <= shown,
            "{main_depth:?}: the prepass holds the ice where the frame shows it: {} against {shown}",
            held.len()
        );
        covered.push(shown);
    }
    assert!(
        covered[0].abs_diff(covered[1]) * 100 <= covered[0],
        "the same pixels drawn either way: {covered:?}"
    );
}

/// On a renderer whose main pass may take the scene prepass's depth (`equal_depth`, M6 F5), a frame that keeps its
/// own depth (an alpha-tested surface in view, which has no `Equal` twin) draws the ice through its main
/// pipeline, writing depth: the sky, which draws where the depth is clear, leaves it shown, and a liquid body half a
/// metre under the sheet, drawn after the ice, stays hidden, the frame within 1% of the one without it. Its three
/// pipelines are built: the main pass's, its twin and the prepass's. (Writing no depth there, the frame showed 628
/// pixels, most of them the masked wall's, about 580, and the sky over the ice.) A device without 32-bit depth and
/// a stencil never may take the prepass's depth, so the case doesn't arise there: the test says so and passes.
#[test]
#[ignore = "needs a GPU"]
fn a_frame_keeping_its_own_depth_hides_what_lies_under_the_ice() {
    let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
    let gpu = Arc::new(GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device"));
    let caps = gpu.caps();
    if !caps.depth32float_stencil8 {
        eprintln!(
            "ice: {} ({:?}) has no 32-bit depth with a stencil, so every renderer keeps its own depth",
            caps.adapter.name,
            caps.backend()
        );
        return;
    }
    let settings = RenderSettings {
        temporal: true,
        msaa: Msaa::Off,
        main_depth: MainDepth::FromPrepass,
        ..RenderSettings::default()
    };
    let masked =
        EnvironmentMaterial { alpha: AlphaMode::Mask { cutoff: 0.5 }, ..EnvironmentMaterial::default() };
    let frames: Vec<Frame> = [false, true]
        .into_iter()
        .map(|under| {
            let mut harness = Harness::on(gpu.clone(), settings, AMBIENT);
            // Beyond the sheet's far edge, facing the camera's side (about 580 lit pixels, the same in both
            // frames): listed, so the frame keeps its own depth.
            harness.wall_of(&masked, -2.6, 1.0, (-1.0, 0.5));
            harness.body(&Lake::new(OPEN, 4), frozen());
            if under {
                let below = Lake::new(OPEN, 4).at_height(-0.5);
                harness.body(&below, WaterLook { frozen: false, ..frozen() });
            }
            harness.settle(3)
        })
        .collect();
    for frame in &frames {
        assert_eq!(
            frame.stats.main_depth,
            MainDepth::Own,
            "a surface without a twin keeps the frame's own depth"
        );
        let ice = frame.stats.ice_surfaces;
        assert_eq!(
            (ice.draws, ice.pipelines),
            (1, 3),
            "drawn, with its main pipeline, its twin and its prepass's"
        );
    }
    assert_eq!(frames[1].stats.water.draws, 1, "the body under the ice drawn");
    let shown = frames[0].covered();
    // The sheet alone is about 7,800 pixels at this framing, the wall about 580.
    assert!(shown > 5000, "the ice shown, not the sky: {shown} pixels");
    let moved = frames[0].pixels.iter().zip(&frames[1].pixels).filter(|(a, b)| a != b).count();
    assert!(moved * 100 <= shown, "the body under the ice hidden: {moved} pixels moved of {shown}");
}

/// A sea never freezes (M6 V6): its look's `frozen` is ignored, so a grid sea marked frozen still draws as water,
/// and no ice material or pipeline is made for it. A liquid sea's look set again (as the stage sets it each update)
/// builds nothing either: the grid's two pipelines are the water's all, never the bodies' pair beside them.
#[test]
#[ignore = "needs a GPU"]
fn a_sea_never_freezes() {
    let mut harness = Harness::new(settings(), AMBIENT);
    harness.camera =
        CameraData::look_at(Vec3::new(0.0, 4.0, 0.0), Vec3::new(0.0, -1.0, -12.0), Vec3::Y, FOV, 1.0, 0.05);
    let liquid = WaterLook { frozen: false, ..frozen() };
    let sea = harness.renderer.upload_sea(-1.0, None, liquid).expect("a sea");
    harness.renderer.set_water_look(sea, liquid);
    let frame = harness.settle(2);
    assert_eq!(frame.stats.water.pipelines, 2, "the grid's two alone, not the bodies' pair");
    assert!(frame.stats.water.grid_draws > 0, "the sea drawn");
    harness.renderer.set_water_look(sea, frozen());
    let frame = harness.settle(2);
    let ice = frame.stats.ice_surfaces;
    assert_eq!((ice.draws, ice.pipelines), (0, 0), "no ice for a sea");
    assert_eq!(frame.stats.water.pipelines, 2, "still the grid's two alone");
    assert!(frame.stats.water.grid_draws > 0, "a sea marked frozen draws as water");
}

/// The cracks vary and leave some edges dark (M6 Z3, line 47's WARP image): sixteen frozen lakes side by side, 16 m
/// a side, the cracks' layer alone, seen straight down from 15.5 m under the hemisphere alone, a pixel about 12 cm.
/// The frame is cut into tiles of 8 pixels, about a metre, smaller than a crack cell (1.6 m); a tile's crack is its
/// brightest pixel over its median, linear, and a tile cracks where that is over `CRACKED`. Among the cracked tiles
/// the brighter quarter's crack is more than `SPREAD` times the fainter quarter's, since each edge is as bright as
/// its hash says; and more than `DARK` of the tiles hold no crack, since some edges never crack. Line 47's WARP drew
/// one regular net of equally faint lines where Metal and lavapipe drew broken lines. A cell hash that gives one
/// value everywhere draws that, and on Metal reads 1.38 times and 4% dark, where the shipped hash reads about 2 and
/// 13%. It prints what it measured, so a backend's log shows it.
#[test]
#[ignore = "needs a GPU"]
fn the_cracks_vary_and_leave_some_edges_dark() {
    const TILE: usize = 8;
    const CRACKED: f32 = 0.004;
    const SPREAD: f32 = 1.6;
    const DARK: f32 = 0.08;
    let ice = IceSurfaceSettings { layers: 1, ..IceSurfaceSettings::default() };
    let mut harness = Harness::new(RenderSettings { ice_surfaces: ice, ..settings() }, AMBIENT);
    for j in 0..4 {
        for i in 0..4 {
            let middle = Vec3::new((2 * i - 3) as f32 * HALF, 0.0, (2 * j - 3) as f32 * HALF);
            harness.body(&Lake::new(OPEN, 4).moved(middle), frozen());
        }
    }
    harness.camera = CameraData::look_at(Vec3::new(0.0, 15.5, 0.0), Vec3::ZERO, Vec3::NEG_Z, FOV, 1.0, 0.05);
    let frame = harness.settle(2);
    assert_eq!(frame.stats.ice_surfaces.draws, 16, "every lake drawn as ice");
    let linear = |value: u8| {
        let c = f32::from(value) / 255.0;
        if c <= 0.04045 { c / 12.92 } else { ((c + 0.055) / 1.055).powf(2.4) }
    };
    let side = SIDE as usize;
    let (mut cracks, mut tiles) = (Vec::new(), 0usize);
    for ty in 0..side / TILE {
        for tx in 0..side / TILE {
            let mut light: Vec<f32> = (0..TILE * TILE)
                .map(|k| frame.pixels[(ty * TILE + k / TILE) * side + tx * TILE + k % TILE])
                .map(|pixel| pixel[..3].iter().map(|&value| linear(value)).sum::<f32>() / 3.0)
                .collect();
            light.sort_by(f32::total_cmp);
            assert!(light[0] > 0.01, "tile ({tx}, {ty}) is all ice: {}", light[0]);
            tiles += 1;
            let crack = light[TILE * TILE - 1] - light[TILE * TILE / 2];
            if crack > CRACKED {
                cracks.push(crack);
            }
        }
    }
    assert!(cracks.len() > tiles / 4, "the cracks drawn: {} of {tiles} tiles", cracks.len());
    cracks.sort_by(f32::total_cmp);
    let quarter = |at: f32| cracks[((cracks.len() - 1) as f32 * at).round() as usize];
    let (faint, bright) = (quarter(0.25), quarter(0.75));
    let spread = bright / faint;
    let dark = 1.0 - cracks.len() as f32 / tiles as f32;
    eprintln!(
        "ice cracks on {}: {} of {tiles} tiles cracked, {:.1}% dark (over {:.0}%); the fainter quarter's crack \
         {faint:.4}, the brighter's {bright:.4}, {spread:.2} times (over {SPREAD})",
        harness.gpu.adapter().get_info().name,
        cracks.len(),
        dark * 100.0,
        DARK * 100.0,
    );
    assert!(spread > SPREAD, "the cracks' brightness varies: {spread} times");
    assert!(dark > DARK, "some edges stay dark: {dark} of the tiles");
}
