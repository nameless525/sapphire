//! GPU integration tests share one executable so a renderer edit links the large renderer and
//! its dependencies once, instead of once per suite. Each test still owns its GPU context and
//! fixtures; no device or renderer is shared between tests.
//!
//! Run all suites with
//! `cargo test -p sapphire_render --test gpu -- --ignored --test-threads=1`, or select one with
//! `cargo test -p sapphire_render --test gpu ambient:: -- --ignored --test-threads=1`.

mod ambient;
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
mod graph;
mod held;
mod hot_reload;
mod inventory;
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
mod vfx_stateless;
mod view_culling;
mod water;
mod wet;
mod wind;
