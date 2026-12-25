//! GPU integration tests share one executable so a renderer edit links the large renderer and
//! its dependencies once, instead of once per suite. Each test still owns its GPU context and
//! fixtures; no device or renderer is shared between tests.
//!
//! Run all suites with
//! `cargo test -p sapphire_render --test gpu -- --ignored --test-threads=1`, or select one with
//! `cargo test -p sapphire_render --test gpu ambient:: -- --ignored --test-threads=1`.

mod adaptation;
mod ambient;
mod beams;
mod capsule_bins;
mod character;
mod character_shading;
mod cutouts;
mod debug_draw;
mod debug_view;
mod environment;
mod eyes;
mod face;
mod fog;
mod foliage;
mod froxels;
mod graph;
mod held;
mod hot_reload;
mod ice;
mod inventory;
mod late_fog;
mod layers;
mod look_tiers;
mod merge;
mod mip_copies;
mod outline;
mod panics;
mod precipitation;
mod procedural_particles;
mod reflections;
mod render;
mod render_scale;
mod rim_hair;
mod scene_prepass;
mod shadows;
mod shafts;
mod stale;
mod temporal;
mod terrain;
mod texture;
mod texture_coverage;
mod ui;
mod upscale;
mod vfx;
mod vfx_bands;
mod vfx_decal;
mod vfx_distortion;
mod vfx_mesh;
mod vfx_sheets;
mod vfx_stamp;
mod vfx_stateless;
mod vfx_strip_bands;
mod view_culling;
mod water;
mod wet;
mod wind;

/// lavapipe, the software Vulkan rasterizer CI runs. Its compiler rounds a path that loads a value apart from one
/// that computes the same value in place, by a unit in the last place (M6 Y4c, line 77's CI run 51119003853), where
/// Metal and WARP hold the two bit for bit; so a rewrite's twin test (Y4c's deck, V5e's patches) holds lavapipe to a
/// bound, says what it read, and holds every other device to exactness.
fn is_lavapipe(gpu: &sapphire_rhi::GpuContext) -> bool {
    let info = gpu.adapter().get_info();
    info.backend == sapphire_rhi::wgpu::Backend::Vulkan
        && info.device_type == sapphire_rhi::wgpu::DeviceType::Cpu
}

/// The temporal upscaler the temporal AA tests run under (M6 W17a): TAAU unless `SAPPHIRE_TEMPORAL_UPSCALER`
/// names another (`taau` or `metal-fx`), so `temporal::` and `outline::` run again under MetalFX with
/// `SAPPHIRE_TEMPORAL_UPSCALER=metal-fx`. A device without MetalFX's temporal scaler runs TAAU whatever is asked
/// (`TemporalStats::fallback`), and [`upscaled`] says so. The bounds are temporal AA's, held as they are: under
/// MetalFX on an M5 Max six tests miss theirs (W17a's kill reading, m6-plan's W17 row):
/// `outlines_keep_their_place_and_darkness_in_motion` (trailing darkness 1.256 of 4× MSAA's, against 1.25),
/// `a_still_scene_converges_to_msaa_and_holds_still`, `camera_motion_reprojects_geometry_and_the_sky`,
/// `stars_and_the_moon_hold_still_and_follow_a_turning_camera` (the still stars 5.2% dim, against 5%), and
/// outline's `a_turning_body_keeps_its_lines_crisp_and_steady_under_temporal_aa` and
/// `upsampled_lines_keep_their_width_in_output_pixels` (a turning body's lines too dark and wide).
fn temporal_upscaler() -> sapphire_render::TemporalUpscaler {
    let asked = std::env::var("SAPPHIRE_TEMPORAL_UPSCALER").unwrap_or_default();
    sapphire_render::TemporalUpscaler::ALL
        .into_iter()
        .find(|upscaler| upscaler.name() == asked)
        .unwrap_or_default()
}

/// `settings` under [`temporal_upscaler`].
fn upscaled(settings: sapphire_render::RenderSettings) -> sapphire_render::RenderSettings {
    let temporal_upscaler = temporal_upscaler();
    if temporal_upscaler == sapphire_render::TemporalUpscaler::MetalFx {
        eprintln!("under MetalFX's temporal scaler where the device has one, else TAAU");
    }
    sapphire_render::RenderSettings { temporal_upscaler, ..settings }
}

/// Whether `renderer` upscales through MetalFX (M6 W17a): asked for by [`temporal_upscaler`] on a device with it.
fn metal_fx(renderer: &sapphire_render::Renderer) -> bool {
    renderer.stats().temporal.upscaler == sapphire_render::TemporalUpscaler::MetalFx
}

/// One channel read back from an eight-bit sRGB target.
fn srgb_to_linear(value: u8) -> f32 {
    sapphire_math::color::srgb_to_linear(f32::from(value) / 255.0)
}
