//! WGSL sources: the renderer's shader files, embedded at build time ([`ShaderFile`]), and the
//! programs it builds from them (`Program`). Each scene pass's program is `frame.wgsl`, `clouds.wgsl`
//! (the storm deck's body, M6 V12, which the assembly joins right after `frame.wgsl` wherever a program lists
//! it, `ShaderFile::includes`, and post's program lists for light shafts' mask, M6 V16) and
//! `materials.wgsl` (the material families' blocks, which the passes' material bindings name)
//! followed by the files it uses, its own last, joined by newlines; WESL imports are to replace
//! the concatenation (spec §5.12, and the crate docs' later milestones). The post passes share
//! `post.wgsl`, and compute skinning has `skinning.wgsl`, temporal AA `temporal.wgsl`, debug draw
//! `debug_draw.wgsl` and the on-screen interface `ui.wgsl`; all five stand alone. The shadow passes' `shadows.wgsl` follows `frame.wgsl` and `materials.wgsl` like
//! a scene pass. The ambient passes (M1 W5) join `ambient.wgsl`, which the environment and
//! foliage shaders share, with their own `probes.wgsl` and `occlusion.wgsl` in one program. The
//! frame's effects (M2 E2) are `frame.wgsl`, `materials.wgsl` and their own `vfx.wgsl`, their meshes'
//! (M5 L5) the same two and `vfx_mesh.wgsl`, and their ground decals' (M5 L7) the same two and `vfx_decal.wgsl`.
//!
//! # Replacing sources (hot reload, M1 A8)
//!
//! [`ShaderSources`] holds every file's text: compiled in, or edited. Development builds read
//! edited files from disk (the desktop hot reload) and take them from live link (M1 A9); the
//! renderer only ever gets text, never a path (rule R5), and shipping builds use the compiled-in
//! files alone.
//! [`Renderer::request_shader_sources`](crate::Renderer::request_shader_sources) rebuilds the
//! programs whose files changed and every pipeline built from them on a worker, while frames go
//! on drawing with the old ones, and swaps the new set in once it is complete (the
//! `shader_builds` module, M1 A8 follow-up 2);
//! [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources) does the same on the
//! calling thread. Both check each program with naga ([`validate`]) for the selected shader
//! capabilities, so an error names the file and line it is in. A failed edit keeps the old pipelines.
//!
//! A new shader file joins [`ShaderFile`] (its name and its compiled-in text) and the programs
//! that use it (`Program::listed` or `Program::opaque_entry`, joined by `ShaderSources::files_for`).
//! A new program also needs its pipelines' owner to build it
//! from [`ShaderSources`], to hand a rebuild of what it has built to `Renderer::shader_job` as
//! an owned step a worker runs (`shader_builds::Step`), and to count what it has built in
//! `Renderer::built`, as the mesh pipelines, the sky, post, temporal AA, the light clusters,
//! skinning, the shadows, the ambient passes, the debug views, debug draw, the effects and the
//! interface do.

use std::borrow::Cow;
use std::fmt;
use std::panic::{AssertUnwindSafe, catch_unwind, resume_unwind};
use std::sync::{Mutex, PoisonError};

use sapphire_rhi::wgpu::{self, naga};

use crate::shader_builds::Cancel;

/// One of the renderer's WGSL files (`crates/sapphire_render/shaders/`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub enum ShaderFile {
    /// Declarations every scene pass shares: bindings, uniforms, vertex decoding, the sky.
    Frame,
    /// The material families' parameter blocks.
    Materials,
    /// Local lights and their lists.
    Lights,
    Sky,
    /// Surface materials and lighting shared by the anime character and its outlines.
    CharacterSurface,
    AnimeCharacter,
    /// The environment shader (M1 W4).
    Environment,
    /// Fog cards (M1 W3).
    FogCard,
    Outline,
    /// The light-cluster compute pass.
    Clusters,
    /// The character and scene prepasses.
    Prepass,
    /// Compute skinning, which binds its own group 0.
    Skinning,
    /// Every post pass: the bloom chain and the fused composite.
    Post,
    /// Depth of field's passes (M5 L8), after post's own in its program: the prepare, the gather, the
    /// composite and an inset's soft backdrop.
    Focus,
    /// The fused pass's distorted composites (M5 L6), after depth of field's in post's program.
    PostDistortion,
    /// The phone tiers' edge-adaptive upscale and sharpen (M5 L14), after the distorted composites in post's
    /// program.
    PostUpscale,
    /// Light shafts from a low sun (M5 L13): the sky's mask, the march and bloom's top level with the shafts, after the
    /// upscaler in post's program.
    PostShafts,
    /// Eye adaptation (M6 V4): the frame's log-mean luminance and the step of the adapted exposure, last in post's
    /// program.
    PostAdaptation,
    /// Temporal AA: the resolve (with the measurement arm's responsive mask pass), which binds its own
    /// groups.
    Temporal,
    /// The shadow passes: casters and the face pass (the receivers are `frame.wgsl`'s).
    Shadows,
    /// The foliage shader (M1 W6): its surfaces, scene prepass and shadow casters.
    Foliage,
    /// Ambient light and occlusion as surfaces read them: the probe grid's lookup, capsule AO,
    /// GTAO's upsample and the reflection cube (M1 W5).
    Ambient,
    /// The ambient passes: the sky's projection, the reflection cube's prefilter, the grid's
    /// relight and the characters' ambient.
    Probes,
    /// GTAO and its denoiser.
    Occlusion,
    /// The renderer's debug views' passes over the frame, their replays' stand-in fragment stage and
    /// the wireframe's line indices (M1 F5).
    DebugView,
    /// Debug draw's lines over the frame (M2 T1).
    DebugDraw,
    /// The frame's effects: instanced sprites and ribbons (M2 E2).
    Vfx,
    /// The frame's effect meshes (M5 L5).
    VfxMesh,
    /// The frame's ground decals (M5 L7).
    VfxDecal,
    /// The frame's bends' offsets (M5 L6), which stand alone.
    VfxDistortion,
    /// The on-screen interface's quads over the finished frame (M2 I2).
    Ui,
    /// Reflection probes' composed cubes read as a cube array, where the device has them (M5 L3).
    ProbeCubes,
    /// The same read from a 2D array of faces, the face picked by hand: devices without cube arrays.
    ProbeFaces,
    /// Reflection probes as surfaces read them: the environment's cell table, box parallax and fade, and
    /// a character's probe (M5 L3).
    Reflections,
    /// The character pixel's counters (M6 B6): dev builds' measurement alone, which stands alone.
    Measure,
    /// The wind field's one sampler (M6 Y1), which every reader of the air includes before its own
    /// file: foliage's today.
    Wind,
    /// Stateless particles' closed form (M6 N8a), the one include the effects' stateless draw (N8b) and
    /// falling weather (W6) read.
    ProceduralParticles,
    /// The half type, `h16`, as `f32` (M6 P7): first in every program that names it (`Precision::Full`).
    PrecisionFull,
    /// The half type as `f16`, with `enable f16`, in [`Self::PrecisionFull`]'s place in a program built in half
    /// (`Precision::Half`).
    PrecisionHalf,
    /// Falling rain and snow (M6 W6), after the wind's and the stateless particles' includes.
    Precipitation,
    /// Light beams (M6 V10), after frame.wgsl.
    Beams,
    /// Froxel fog (M6 V14a), after lights.wgsl.
    Froxels,
    /// Froxel fog's lookups (M6 V14b): the light the grid gathered in front of a point, which the draws after its
    /// composite read; joined right after each file that reads it (`vfx.wgsl`, `precipitation.wgsl`).
    FroxelLookup,
    /// Ring events on water and in puddles (M6 §5's ring include): W7 writes it, the environment's wet surfaces
    /// and the water surface loop over it.
    Rings,
    /// Weather cover (M6 V5): snow, sand and frost on surfaces and their glints, pure functions the environment's
    /// cover surfaces call (terrain's and foliage's too, M6 W13 and G4).
    Cover,
    /// Ice (M6 V6): a frozen body's sheet, its parallax layers of cracks and bubbles and its glints, pure functions the
    /// environment's ice pipelines call.
    Ice,
    /// Trenches in deep snow (M6 V8b): the press read where the cover lies, after `cover.wgsl`, in the environment's
    /// program, terrain's and the decals' (footprints' stamps); and the cover patches' lattice window in the same
    /// buffer (M6 V5e, `cover_window_level`), which foliage's program includes it for too.
    Trench,
    /// The waves on water (M6 H1a), the one wave model's sums, which the water surface reads after materials.wgsl.
    Waves,
    /// Grass's interaction buffer (M6 W15b): its refill and what the foliage field's vertex stages read, in
    /// foliage's program before foliage.wgsl.
    GrassTrail,
    /// The sea's ring grid (M6 H1b): where a ring's vertex stands and how far the waves move it, after waves.wgsl.
    OceanGrid,
    /// The sun's caustics (M6 H4), in the water's program before its own file: the surface's and the dive pass's.
    WaterCaustics,
    /// The water surface (M6 W3b).
    Water,
    /// Terrain's vertex stage (M6 W13a): where a patch's vertex stands and its height, which terrain's
    /// pipelines include.
    Terrain,
    /// What terrain's pipelines bind and a drawn patch's vertex from it (M6 W13a), which reads no frame.
    TerrainFetch,
    /// Terrain's pipelines (M6 W13a): the main pass's plain shading, the scene prepass and the casters.
    TerrainDraw,
    /// The frame's stateless particles' draw (M6 N8b), after the effects' file and the stateless include.
    VfxStateless,
    /// Screen-space reflections' march (M6 W10).
    ScreenReflections,
    /// Deep snow's press's refill (M6 V8a), which stands alone.
    SnowPress,
    /// The storm deck's body (M6 V12, V16): the one copy of its noise, its thresholds and `CLOUD_SHADOWS`, which
    /// every program `frame.wgsl` is in includes right after it (the receivers' `cloud_shadow`) and post's before
    /// the shafts' file (their mask's gaps).
    Clouds,
    /// Shared mesh normal packing and the tangent frame used for outlines.
    Normals,
    /// Opaque entry points on Metal with fragment barycentrics.
    EnvironmentOpaque,
    AnimeCharacterOpaque,
    FoliageOpaque,
    TerrainOpaque,
}

impl ShaderFile {
    pub const ALL: [Self; 64] = [
        Self::Frame,
        Self::Materials,
        Self::Lights,
        Self::Sky,
        Self::CharacterSurface,
        Self::AnimeCharacter,
        Self::Environment,
        Self::FogCard,
        Self::Outline,
        Self::Clusters,
        Self::Prepass,
        Self::Skinning,
        Self::Post,
        Self::Focus,
        Self::PostDistortion,
        Self::PostUpscale,
        Self::PostShafts,
        Self::PostAdaptation,
        Self::Temporal,
        Self::Shadows,
        Self::Foliage,
        Self::Ambient,
        Self::Probes,
        Self::Occlusion,
        Self::DebugView,
        Self::DebugDraw,
        Self::Vfx,
        Self::VfxMesh,
        Self::VfxDecal,
        Self::VfxDistortion,
        Self::Ui,
        Self::ProbeCubes,
        Self::ProbeFaces,
        Self::Reflections,
        Self::Measure,
        Self::Wind,
        Self::ProceduralParticles,
        Self::PrecisionFull,
        Self::PrecisionHalf,
        Self::Precipitation,
        Self::Beams,
        Self::Froxels,
        Self::FroxelLookup,
        Self::Rings,
        Self::Cover,
        Self::Ice,
        Self::Trench,
        Self::Waves,
        Self::GrassTrail,
        Self::OceanGrid,
        Self::WaterCaustics,
        Self::Water,
        Self::Terrain,
        Self::TerrainFetch,
        Self::TerrainDraw,
        Self::VfxStateless,
        Self::ScreenReflections,
        Self::SnowPress,
        Self::Clouds,
        Self::Normals,
        Self::EnvironmentOpaque,
        Self::AnimeCharacterOpaque,
        Self::FoliageOpaque,
        Self::TerrainOpaque,
    ];

    /// Its name in the renderer's shader directory, which errors name it by too.
    pub const fn file_name(self) -> &'static str {
        match self {
            Self::Frame => "frame.wgsl",
            Self::Materials => "materials.wgsl",
            Self::Lights => "lights.wgsl",
            Self::Sky => "sky.wgsl",
            Self::CharacterSurface => "character_surface.wgsl",
            Self::AnimeCharacter => "anime_character.wgsl",
            Self::Environment => "environment.wgsl",
            Self::FogCard => "fog_card.wgsl",
            Self::Outline => "outline.wgsl",
            Self::Clusters => "clusters.wgsl",
            Self::Prepass => "prepass.wgsl",
            Self::Skinning => "skinning.wgsl",
            Self::Post => "post.wgsl",
            Self::Focus => "focus.wgsl",
            Self::PostDistortion => "post_distortion.wgsl",
            Self::PostUpscale => "post_upscale.wgsl",
            Self::PostShafts => "post_shafts.wgsl",
            Self::PostAdaptation => "post_adaptation.wgsl",
            Self::Temporal => "temporal.wgsl",
            Self::Shadows => "shadows.wgsl",
            Self::Foliage => "foliage.wgsl",
            Self::Ambient => "ambient.wgsl",
            Self::Probes => "probes.wgsl",
            Self::Occlusion => "occlusion.wgsl",
            Self::DebugView => "debug_view.wgsl",
            Self::DebugDraw => "debug_draw.wgsl",
            Self::Vfx => "vfx.wgsl",
            Self::VfxMesh => "vfx_mesh.wgsl",
            Self::VfxDecal => "vfx_decal.wgsl",
            Self::VfxDistortion => "vfx_distortion.wgsl",
            Self::Ui => "ui.wgsl",
            Self::ProbeCubes => "probe_cubes.wgsl",
            Self::ProbeFaces => "probe_faces.wgsl",
            Self::Reflections => "reflections.wgsl",
            Self::Measure => "measure.wgsl",
            Self::Wind => "wind.wgsl",
            Self::ProceduralParticles => "procedural_particles.wgsl",
            Self::PrecisionFull => "precision_full.wgsl",
            Self::PrecisionHalf => "precision_half.wgsl",
            Self::Precipitation => "precipitation.wgsl",
            Self::Beams => "beams.wgsl",
            Self::Froxels => "froxels.wgsl",
            Self::FroxelLookup => "froxel_lookup.wgsl",
            Self::Rings => "rings.wgsl",
            Self::Cover => "cover.wgsl",
            Self::Ice => "ice.wgsl",
            Self::Trench => "trench.wgsl",
            Self::Waves => "waves.wgsl",
            Self::GrassTrail => "grass_trail.wgsl",
            Self::OceanGrid => "ocean_grid.wgsl",
            Self::WaterCaustics => "water_caustics.wgsl",
            Self::Water => "water.wgsl",
            Self::Terrain => "terrain.wgsl",
            Self::TerrainFetch => "terrain_fetch.wgsl",
            Self::TerrainDraw => "terrain_draw.wgsl",
            Self::VfxStateless => "vfx_stateless.wgsl",
            Self::ScreenReflections => "screen_reflections.wgsl",
            Self::SnowPress => "snow_press.wgsl",
            Self::Clouds => "clouds.wgsl",
            Self::Normals => "normals.wgsl",
            Self::EnvironmentOpaque => "environment_opaque.wgsl",
            Self::AnimeCharacterOpaque => "anime_character_opaque.wgsl",
            Self::FoliageOpaque => "foliage_opaque.wgsl",
            Self::TerrainOpaque => "terrain_opaque.wgsl",
        }
    }

    /// The file called `name`, if it is one of the renderer's.
    pub fn from_file_name(name: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|file| file.file_name() == name)
    }

    /// The files a program joins right after this one, which it reads (M6 V16): `frame.wgsl`'s receivers take
    /// the storm deck's shadow from `clouds.wgsl`, and the effects' and the precipitation's lookups read the froxel
    /// grid through `froxel_lookup.wgsl` (M6 V14b).
    pub const fn includes(self) -> &'static [ShaderFile] {
        match self {
            Self::Frame => &[Self::Clouds, Self::Normals],
            Self::Skinning => &[Self::Normals],
            Self::Vfx | Self::Precipitation => &[Self::FroxelLookup],
            _ => &[],
        }
    }

    /// `files` with each one's [`Self::includes`] right after it, as a program joins them.
    fn included(files: &[ShaderFile], read: ProbeRead) -> Vec<ShaderFile> {
        let mut joined = Vec::with_capacity(files.len() + 1);
        for &file in files {
            let file = match (file, read) {
                (Self::ProbeFaces, ProbeRead::CubeArray) => Self::ProbeCubes,
                _ => file,
            };
            joined.push(file);
            joined.extend_from_slice(file.includes());
        }
        joined
    }

    /// The compiled-in text of `files` joined by newlines as a program joins them, each one's
    /// [`Self::includes`] right after it: for a shader a test builds by hand from the renderer's files.
    pub fn join_compiled_in(files: &[ShaderFile]) -> String {
        Self::included(files, ProbeRead::Faces)
            .iter()
            .map(|file| file.compiled_in())
            .collect::<Vec<_>>()
            .join("\n")
    }

    /// Its text as compiled into the renderer.
    pub const fn compiled_in(self) -> &'static str {
        match self {
            Self::Frame => include_str!("../shaders/frame.wgsl"),
            Self::Materials => include_str!("../shaders/materials.wgsl"),
            Self::Lights => include_str!("../shaders/lights.wgsl"),
            Self::Sky => include_str!("../shaders/sky.wgsl"),
            Self::CharacterSurface => include_str!("../shaders/character_surface.wgsl"),
            Self::AnimeCharacter => include_str!("../shaders/anime_character.wgsl"),
            Self::Environment => include_str!("../shaders/environment.wgsl"),
            Self::FogCard => include_str!("../shaders/fog_card.wgsl"),
            Self::Outline => include_str!("../shaders/outline.wgsl"),
            Self::Clusters => include_str!("../shaders/clusters.wgsl"),
            Self::Prepass => include_str!("../shaders/prepass.wgsl"),
            Self::Skinning => include_str!("../shaders/skinning.wgsl"),
            Self::Post => include_str!("../shaders/post.wgsl"),
            Self::Focus => include_str!("../shaders/focus.wgsl"),
            Self::PostDistortion => include_str!("../shaders/post_distortion.wgsl"),
            Self::PostUpscale => include_str!("../shaders/post_upscale.wgsl"),
            Self::PostShafts => include_str!("../shaders/post_shafts.wgsl"),
            Self::PostAdaptation => include_str!("../shaders/post_adaptation.wgsl"),
            Self::Temporal => include_str!("../shaders/temporal.wgsl"),
            Self::Shadows => include_str!("../shaders/shadows.wgsl"),
            Self::Foliage => include_str!("../shaders/foliage.wgsl"),
            Self::Ambient => include_str!("../shaders/ambient.wgsl"),
            Self::Probes => include_str!("../shaders/probes.wgsl"),
            Self::Occlusion => include_str!("../shaders/occlusion.wgsl"),
            Self::DebugView => include_str!("../shaders/debug_view.wgsl"),
            Self::DebugDraw => include_str!("../shaders/debug_draw.wgsl"),
            Self::Vfx => include_str!("../shaders/vfx.wgsl"),
            Self::VfxMesh => include_str!("../shaders/vfx_mesh.wgsl"),
            Self::VfxDecal => include_str!("../shaders/vfx_decal.wgsl"),
            Self::VfxDistortion => include_str!("../shaders/vfx_distortion.wgsl"),
            Self::Ui => include_str!("../shaders/ui.wgsl"),
            Self::ProbeCubes => include_str!("../shaders/probe_cubes.wgsl"),
            Self::ProbeFaces => include_str!("../shaders/probe_faces.wgsl"),
            Self::Reflections => include_str!("../shaders/reflections.wgsl"),
            Self::Measure => include_str!("../shaders/measure.wgsl"),
            Self::Wind => include_str!("../shaders/wind.wgsl"),
            Self::ProceduralParticles => include_str!("../shaders/procedural_particles.wgsl"),
            Self::PrecisionFull => include_str!("../shaders/precision_full.wgsl"),
            Self::PrecisionHalf => include_str!("../shaders/precision_half.wgsl"),
            Self::Precipitation => include_str!("../shaders/precipitation.wgsl"),
            Self::Beams => include_str!("../shaders/beams.wgsl"),
            Self::Froxels => include_str!("../shaders/froxels.wgsl"),
            Self::FroxelLookup => include_str!("../shaders/froxel_lookup.wgsl"),
            Self::Rings => include_str!("../shaders/rings.wgsl"),
            Self::Cover => include_str!("../shaders/cover.wgsl"),
            Self::Ice => include_str!("../shaders/ice.wgsl"),
            Self::Trench => include_str!("../shaders/trench.wgsl"),
            Self::Waves => include_str!("../shaders/waves.wgsl"),
            Self::GrassTrail => include_str!("../shaders/grass_trail.wgsl"),
            Self::OceanGrid => include_str!("../shaders/ocean_grid.wgsl"),
            Self::WaterCaustics => include_str!("../shaders/water_caustics.wgsl"),
            Self::Water => include_str!("../shaders/water.wgsl"),
            Self::Terrain => include_str!("../shaders/terrain.wgsl"),
            Self::TerrainFetch => include_str!("../shaders/terrain_fetch.wgsl"),
            Self::TerrainDraw => include_str!("../shaders/terrain_draw.wgsl"),
            Self::VfxStateless => include_str!("../shaders/vfx_stateless.wgsl"),
            Self::ScreenReflections => include_str!("../shaders/screen_reflections.wgsl"),
            Self::SnowPress => include_str!("../shaders/snow_press.wgsl"),
            Self::Clouds => include_str!("../shaders/clouds.wgsl"),
            Self::Normals => include_str!("../shaders/normals.wgsl"),
            Self::EnvironmentOpaque => include_str!("../shaders/environment_opaque.wgsl"),
            Self::AnimeCharacterOpaque => include_str!("../shaders/anime_character_opaque.wgsl"),
            Self::FoliageOpaque => include_str!("../shaders/foliage_opaque.wgsl"),
            Self::TerrainOpaque => include_str!("../shaders/terrain_opaque.wgsl"),
        }
    }

    const fn index(self) -> usize {
        self as usize
    }
}

impl fmt::Display for ShaderFile {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.file_name())
    }
}

/// Declares [`Program`] and lists its programs, so that a new one can't miss the checks that go through them all.
macro_rules! programs {
    ($($(#[$doc:meta])* $program:ident,)+) => {
        /// A shader module the renderer builds: its files, concatenated.
        #[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
        pub(crate) enum Program {
            $($(#[$doc])* $program,)+
        }

        impl Program {
            pub(crate) const ALL: [Self; [$(Self::$program),+].len()] = [$(Self::$program),+];
        }
    };
}

programs! {
    Sky,
    AnimeCharacter,
    Environment,
    FogCard,
    Outline,
    Clusters,
    Prepass,
    Skinning,
    Post,
    Temporal,
    Shadows,
    Foliage,
    /// The ambient passes and GTAO (M1 W5).
    Ambient,
    /// The debug views' passes over the frame, their replays' stand-in fragment stage and the
    /// wireframe's line indices (M1 F5).
    DebugView,
    /// Debug draw's lines over the frame (M2 T1), which stand alone.
    DebugDraw,
    /// The frame's effects (M2 E2).
    Vfx,
    /// The frame's effect meshes (M5 L5).
    VfxMesh,
    /// The frame's ground decals (M5 L7).
    VfxDecal,
    /// The frame's bends' offsets (M5 L6), which stand alone.
    VfxDistortion,
    /// The on-screen interface (M2 I2).
    Ui,
    /// The character pixel's counters (M6 B6), built only where a dev sandbox counts them.
    Measure,
    /// Falling rain and snow (M6 W6).
    Precipitation,
    /// Light beams (M6 V10), built only where a zone has beams.
    Beams,
    /// Froxel fog (M6 V14a), built only where a zone opts in on a tier with it.
    Froxels,
    /// The water surface and its underside (M6 W3b).
    Water,
    /// Terrain's patches (M6 W13a), built only where a zone has terrain.
    Terrain,
    /// The frame's stateless particles (M6 N8b), shaded by the effects' fragment stages.
    VfxStateless,
    /// Screen-space reflections' march (M6 W10), built only on a renderer that traces them.
    ScreenReflections,
    /// Deep snow's press's refill (M6 V8a), built only where a load declares a cover.
    SnowPress,
}

impl Program {
    /// Its files as it lists them: [`Self::files_reading`] adds what `frame.wgsl` needs after it.
    const fn listed(self) -> &'static [ShaderFile] {
        use ShaderFile as F;
        match self {
            Self::Sky => &[F::Frame, F::Materials, F::Sky],
            Self::AnimeCharacter => &[
                F::PrecisionFull,
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::ProbeFaces,
                F::Reflections,
                F::CharacterSurface,
                F::AnimeCharacter,
            ],
            Self::Environment => &[
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::ProbeFaces,
                F::Reflections,
                F::Rings,
                F::Cover,
                F::Trench,
                F::Ice,
                F::Environment,
            ],
            Self::FogCard => &[F::Frame, F::Materials, F::FogCard],
            Self::Outline => &[
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::ProbeFaces,
                F::Reflections,
                F::CharacterSurface,
                F::Outline,
            ],
            Self::Clusters => &[F::Frame, F::Materials, F::Lights, F::Clusters],
            Self::Prepass => &[F::Frame, F::Materials, F::Prepass],
            Self::Skinning => &[F::Skinning],
            Self::Post => &[
                F::PrecisionFull,
                F::Post,
                F::Focus,
                F::PostDistortion,
                F::PostUpscale,
                F::Clouds,
                F::PostShafts,
                F::PostAdaptation,
            ],
            Self::Temporal => &[F::Temporal],
            Self::Shadows => &[F::Frame, F::Materials, F::Shadows],
            // trench.wgsl for the cover patches' lattice window, which the snow's patches read (M6 V5e).
            Self::Foliage => &[
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::Wind,
                F::GrassTrail,
                F::Cover,
                F::Trench,
                F::Foliage,
            ],
            Self::Ambient => &[F::Frame, F::Materials, F::Ambient, F::Probes, F::Occlusion],
            Self::DebugView => &[F::Frame, F::Materials, F::Lights, F::DebugView],
            Self::DebugDraw => &[F::DebugDraw],
            Self::Vfx => &[F::Frame, F::Materials, F::Vfx],
            Self::VfxMesh => &[F::Frame, F::Materials, F::VfxMesh],
            Self::VfxDecal => &[F::Frame, F::Materials, F::Cover, F::Trench, F::VfxDecal],
            Self::VfxDistortion => &[F::VfxDistortion],
            Self::Ui => &[F::Ui],
            Self::Measure => &[F::Measure],
            Self::Precipitation => {
                &[F::Frame, F::Materials, F::Wind, F::ProceduralParticles, F::Precipitation]
            }
            Self::Beams => &[F::Frame, F::Materials, F::Beams],
            Self::Froxels => &[F::Frame, F::Materials, F::Lights, F::Froxels],
            Self::Water => &[
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::ProbeFaces,
                F::Reflections,
                F::Rings,
                F::Waves,
                F::OceanGrid,
                F::WaterCaustics,
                F::Water,
            ],
            Self::Terrain => &[
                F::Frame,
                F::Materials,
                F::Lights,
                F::Ambient,
                F::Terrain,
                F::TerrainFetch,
                F::Cover,
                F::Trench,
                F::TerrainDraw,
            ],
            Self::VfxStateless => &[F::Frame, F::Materials, F::Vfx, F::ProceduralParticles, F::VfxStateless],
            Self::ScreenReflections => &[F::Frame, F::Materials, F::ScreenReflections],
            Self::SnowPress => &[F::SnowPress],
        }
    }

    /// Its files, in order, joined as [`ShaderFile::includes`] says: `clouds.wgsl` right after `frame.wgsl`
    /// wherever a program lists it (M6 V16), so no list can leave out the storm deck `frame.wgsl` reads. The
    /// renderer builds from [`ShaderSources::files_for`]. Tests read this.
    #[cfg(test)]
    pub(crate) fn files(self) -> Vec<ShaderFile> {
        self.files_reading(ProbeRead::Faces)
    }

    /// Its files, in order, when it reads reflection probes' cubes as `read` says (M5 L3): `Self::files`
    /// reads them as faces, which every device can.
    pub(crate) fn files_reading(self, read: ProbeRead) -> Vec<ShaderFile> {
        ShaderFile::included(self.listed(), read)
    }

    fn opaque_entry(self) -> Option<ShaderFile> {
        match self {
            Self::Environment => Some(ShaderFile::EnvironmentOpaque),
            Self::AnimeCharacter => Some(ShaderFile::AnimeCharacterOpaque),
            Self::Foliage => Some(ShaderFile::FoliageOpaque),
            Self::Terrain => Some(ShaderFile::TerrainOpaque),
            _ => None,
        }
    }

    /// Its module's label.
    pub(crate) const fn name(self) -> &'static str {
        match self {
            Self::Sky => "sky",
            Self::AnimeCharacter => "anime character",
            Self::Environment => "environment",
            Self::FogCard => "fog card",
            Self::Outline => "outline",
            Self::Clusters => "light clusters",
            Self::Prepass => "prepass",
            Self::Skinning => "skinning",
            Self::Post => "post",
            Self::Temporal => "temporal",
            Self::Shadows => "shadows",
            Self::Foliage => "foliage",
            Self::Ambient => "ambient",
            Self::DebugView => "debug view",
            Self::DebugDraw => "debug draw",
            Self::Vfx => "vfx",
            Self::VfxMesh => "vfx mesh",
            Self::VfxDecal => "vfx decal",
            Self::VfxDistortion => "vfx distortion",
            Self::Ui => "ui",
            Self::Measure => "measure",
            Self::Precipitation => "precipitation",
            Self::Beams => "beams",
            Self::Froxels => "froxels",
            Self::Water => "water",
            Self::Terrain => "terrain",
            Self::VfxStateless => "vfx stateless",
            Self::ScreenReflections => "screen reflections",
            Self::SnowPress => "snow press",
        }
    }

    /// The programs built in half precision where a renderer takes it (M6 P7, [`Precision::Half`]): the anime
    /// character's surfaces, whose colour assembly names `h16`, and post's, whose edge upscale does.
    pub(crate) const HALF: [Self; 2] = [Self::AnimeCharacter, Self::Post];

    /// Its module's label built in half (M6 P7).
    pub(crate) const fn half_name(self) -> &'static str {
        match self {
            Self::AnimeCharacter => "anime character in half",
            Self::Post => "post in half",
            _ => self.name(),
        }
    }

    /// Whether the mesh pipelines (`pipelines::Pipelines`) are built from it.
    pub(crate) const fn is_mesh(self) -> bool {
        matches!(
            self,
            Self::AnimeCharacter
                | Self::Environment
                | Self::FogCard
                | Self::Outline
                | Self::Prepass
                | Self::Foliage
        )
    }
}

/// The text of every [`ShaderFile`], which the renderer builds its programs from: the
/// compiled-in files ([`Self::compiled_in`], the default), or edited ones ([`Self::set`]), which
/// development builds read from disk or take from live link and hand to
/// [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources). Text, never a path
/// (rule R5).
#[derive(Clone, Debug)]
pub struct ShaderSources {
    files: [Cow<'static, str>; ShaderFile::ALL.len()],
    /// How the programs that read reflection probes read their cubes: the device's choice, which a renderer
    /// stamps on the sources it's given ([`Self::reading`]). Not compared: it's the device's, not the text's.
    read: ProbeRead,
    barycentrics: bool,
}

/// What a program's half type, `h16`, is (M6 P7): the file first in each program that names it, chosen when the
/// program is assembled, since naga refuses `enable f16` on a device without `shader_f16` (as it refuses a cube
/// array on a device without them, [`ProbeRead`]). One source, two programs: a program built [`Self::Full`] is the
/// program every device built before half precision, its conversions to and from `h16` converting nothing.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum Precision {
    /// `h16` is `f32` (`precision_full.wgsl`): every device's, and every program's unless a renderer takes half.
    #[default]
    Full,
    /// `h16` is `f16` (`precision_half.wgsl`): only [`Program::HALF`]'s, and only on a device with `shader_f16`
    /// whose settings ask for it ([`crate::HalfPrecision`]).
    Half,
}

impl Precision {
    /// `file` in a program of this precision: the half type's own file swapped, every other file itself.
    const fn file(self, file: ShaderFile) -> ShaderFile {
        match (self, file) {
            (Self::Half, ShaderFile::PrecisionFull) => ShaderFile::PrecisionHalf,
            _ => file,
        }
    }

    /// The precision of a program built in half where `half` says so.
    pub(crate) const fn of(half: bool) -> Self {
        if half { Self::Half } else { Self::Full }
    }
}

/// Sources are equal when their files are.
impl PartialEq for ShaderSources {
    fn eq(&self, other: &Self) -> bool {
        self.files == other.files
    }
}

impl Eq for ShaderSources {}

/// How shaders read reflection probes' composed cubes (M5 L3): six layers a probe, as a cube array where
/// the device has them ([`GpuCaps::cube_array_textures`](sapphire_rhi::GpuCaps)), else as a 2D array of
/// faces with the face picked by hand. wgpu refuses a module that declares a cube array on a device
/// without them, used or not, so the two are two files, and a program is assembled with one
/// ([`Program::files_reading`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub(crate) enum ProbeRead {
    /// Every device's read, and the compiled-in sources' until a renderer stamps its device's.
    #[default]
    Faces,
    CubeArray,
}

impl ProbeRead {
    /// The read of a device that has cube arrays or not.
    pub(crate) fn of(cube_arrays: bool) -> Self {
        if cube_arrays { Self::CubeArray } else { Self::Faces }
    }

    /// The view dimension the probes' texture binds as.
    pub(crate) fn dimension(self) -> wgpu::TextureViewDimension {
        match self {
            Self::Faces => wgpu::TextureViewDimension::D2Array,
            Self::CubeArray => wgpu::TextureViewDimension::CubeArray,
        }
    }
}

impl Default for ShaderSources {
    fn default() -> Self {
        Self::compiled_in()
    }
}

impl ShaderSources {
    /// The files compiled into the renderer.
    pub fn compiled_in() -> Self {
        Self {
            files: ShaderFile::ALL.map(|file| Cow::Borrowed(file.compiled_in())),
            read: ProbeRead::default(),
            barycentrics: false,
        }
    }

    /// Select the device's shader interfaces again on every live edit.
    pub(crate) fn for_device(mut self, read: ProbeRead, device: &wgpu::Device) -> Self {
        self.barycentrics = device.features().contains(wgpu::Features::SHADER_BARYCENTRICS);
        self.reading(read)
    }

    /// These sources, assembled for a device that reads reflection probes as `read` says.
    #[must_use]
    pub(crate) fn reading(mut self, read: ProbeRead) -> Self {
        self.read = read;
        self
    }

    /// How their programs read reflection probes.
    pub(crate) fn read(&self) -> ProbeRead {
        self.read
    }

    /// The text of `file`.
    pub fn get(&self, file: ShaderFile) -> &str {
        &self.files[file.index()]
    }

    /// Replaces the text of `file`.
    pub fn set(&mut self, file: ShaderFile, text: impl Into<Cow<'static, str>>) {
        self.files[file.index()] = text.into();
    }

    /// Whether every file is the compiled-in one.
    pub fn is_compiled_in(&self) -> bool {
        ShaderFile::ALL.into_iter().all(|file| self.get(file) == file.compiled_in())
    }

    fn files_for(&self, program: Program) -> Vec<ShaderFile> {
        let mut files = program.files_reading(self.read);
        if self.barycentrics {
            files.extend(program.opaque_entry());
        }
        files
    }

    /// The source of `program` in full precision: its files, joined by newlines.
    #[cfg(test)]
    pub(crate) fn program(&self, program: Program) -> String {
        self.program_at(program, Precision::Full)
    }

    /// The source of `program` built at `precision` (M6 P7): its files, the half type's as `precision` says,
    /// joined by newlines.
    pub(crate) fn program_at(&self, program: Program, precision: Precision) -> String {
        let files = self.files_for(program);
        let mut source = String::with_capacity(files.iter().map(|&file| self.get(file).len() + 1).sum());
        for (index, &file) in files.iter().enumerate() {
            if index > 0 {
                source.push('\n');
            }
            source.push_str(self.get(precision.file(file)));
        }
        source
    }

    /// Whether any file used by a supported precision of `program` differs from `other`.
    pub(crate) fn differs(&self, other: &Self, program: Program) -> bool {
        self.files_for(program).iter().any(|&file| {
            self.get(file) != other.get(file)
                || (file == ShaderFile::PrecisionFull
                    && Program::HALF.contains(&program)
                    && self.get(ShaderFile::PrecisionHalf) != other.get(ShaderFile::PrecisionHalf))
        })
    }

    /// The file and line (1-based) of line `line` of `program`'s source at `precision`, which joins its files.
    fn locate(&self, program: Program, precision: Precision, line: u32) -> (ShaderFile, u32) {
        let listed = self.files_for(program);
        let mut files = listed.iter().map(|&file| precision.file(file));
        let mut first = 1;
        for file in files.clone() {
            // Each file starts on a line of its own: the newline that joins it to the next adds
            // one line beyond those the file's own newlines end.
            let lines = self.get(file).matches('\n').count() as u32 + 1;
            if line < first + lines {
                return (file, line - first + 1);
            }
            first += lines;
        }
        let last = files.next_back().expect("every program has files");
        (last, line.saturating_sub(first) + 1)
    }
}

/// Why shader sources weren't applied. The renderer keeps the pipelines it has.
#[derive(Debug, thiserror::Error)]
pub enum ShaderError {
    /// A program's source doesn't parse or validate, at `file`, `line` and `column` (1-based).
    #[error("{file}:{line}:{column}: {message}")]
    Invalid {
        file: ShaderFile,
        line: u32,
        column: u32,
        message: String,
        /// naga's report, with the source lines it points at (lines numbered in the program,
        /// which joins its files).
        report: String,
    },
    /// wgpu refused a module or pipeline built from programs that validate (`programs`, the
    /// changed ones): entry points, bindings or vertex inputs that don't match what the renderer
    /// builds and binds.
    #[error("pipelines of the {programs} shaders: {message}")]
    Pipeline { programs: String, message: String },
}

/// Checks the assembled source with naga, enabling cube arrays and fragment barycentrics
/// only where the device's sources use them. Programs in [`Program::HALF`] must also validate
/// with `shader_f16`, so an edit refused in either precision fails whichever a renderer builds.
pub(crate) fn validate(program: Program, sources: &ShaderSources) -> Result<naga::Module, ShaderError> {
    let module = validate_at(program, sources, Precision::Full)?;
    if Program::HALF.contains(&program) {
        validate_at(program, sources, Precision::Half)?;
    }
    // A valid edit with smaller groups would leave part of the history unwritten.
    if program == Program::Temporal {
        let size = crate::temporal::RESOLVE_GROUP;
        for entry in &module.entry_points {
            if crate::temporal::RESOLVE_ENTRIES.contains(&entry.name.as_str())
                && (entry.workgroup_size != size || entry.workgroup_size_overrides.is_some())
            {
                return Err(ShaderError::Pipeline {
                    programs: program.name().to_owned(),
                    message: format!("{} requires a fixed workgroup size of {size:?}", entry.name),
                });
            }
        }
    }
    Ok(module)
}

/// [`validate`] of `program` built at `precision`: in half with naga's `SHADER_FLOAT16`, which a device with
/// `shader_f16` has.
pub(crate) fn validate_at(
    program: Program,
    sources: &ShaderSources,
    precision: Precision,
) -> Result<naga::Module, ShaderError> {
    analysed(program, sources, precision).map(|(module, _)| module)
}

/// [`validate_at`], with what naga's validation learned of the module.
fn analysed(
    program: Program,
    sources: &ShaderSources,
    precision: Precision,
) -> Result<(naga::Module, naga::valid::ModuleInfo), ShaderError> {
    let source = sources.program_at(program, precision);
    let invalid = |location: Option<naga::SourceLocation>, message: String, report: String| {
        let (line, column) = location.map_or((1, 1), |at| (at.line_number, at.line_position));
        let (file, line) = sources.locate(program, precision, line);
        ShaderError::Invalid { file, line, column, message, report }
    };
    let mut capabilities = match sources.read {
        ProbeRead::Faces => naga::valid::Capabilities::empty(),
        ProbeRead::CubeArray => naga::valid::Capabilities::CUBE_ARRAY_TEXTURES,
    };
    if sources.barycentrics {
        capabilities |= naga::valid::Capabilities::SHADER_BARYCENTRICS;
    }
    if precision == Precision::Half {
        capabilities |= naga::valid::Capabilities::SHADER_FLOAT16;
    }
    // naga checks `enable` as it parses, and by default takes every extension it knows. wgpu parses with what the
    // device has, so give it no more than this program's variant needs.
    let mut options = naga::front::wgsl::Options::new();
    options.capabilities = capabilities;
    let module = naga::front::wgsl::Frontend::new_with_options(options).parse(&source).map_err(|error| {
        let report = error.emit_to_string_with_path(&source, program.name());
        invalid(error.location(&source), error.message().to_owned(), report)
    })?;
    let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
        .validate(&module)
        .map_err(|error| {
            let report = error.emit_to_string_with_path(&source, program.name());
            invalid(error.location(&source), error.as_inner().to_string(), report)
        })?;
    Ok((module, info))
}

/// `program`'s shader module, from `sources`.
///
/// Compiled-in files build without wgpu's bound on every loop, a counter it adds so that no shader
/// can loop forever, which a backend's compiler may treat as undefined behavior. It's meant for
/// shaders nobody has read, and it keeps Metal from unrolling and more: the look-dev town's whole
/// GPU frame takes 9 to 13% less without it on an M5, on every shot and tier. Edited files keep it,
/// since a slip in one mustn't hang a device while its author is working, so a pushed shader's
/// timings read a little high. wgpu's bounds and integer division checks stay on everywhere; they
/// cost about 1%.
pub(crate) fn module(device: &wgpu::Device, program: Program, sources: &ShaderSources) -> wgpu::ShaderModule {
    module_at(device, program, sources, Precision::Full)
}

/// [`module`] of `program` built at `precision` (M6 P7): in half only on a device with `shader_f16`, which wgpu
/// refuses it without.
pub(crate) fn module_at(
    device: &wgpu::Device,
    program: Program,
    sources: &ShaderSources,
    precision: Precision,
) -> wgpu::ShaderModule {
    debug_assert!(
        precision == Precision::Full || device.features().contains(wgpu::Features::SHADER_F16),
        "a half program on a device without shader_f16"
    );
    debug_assert!(
        precision == Precision::Full || Program::HALF.contains(&program),
        "{program:?} isn't in Program::HALF, so nothing checks it in half"
    );
    let label = match precision {
        Precision::Full => program.name(),
        Precision::Half => program.half_name(),
    };
    let desc = wgpu::ShaderModuleDescriptor {
        label: Some(label),
        source: wgpu::ShaderSource::Wgsl(sources.program_at(program, precision).into()),
    };
    if !sources.is_compiled_in() {
        return device.create_shader_module(desc);
    }
    let mut checks = wgpu::ShaderRuntimeChecks::checked();
    checks.force_loop_bounding = false;
    // SAFETY: the one check turned off asks that no shader loops forever, and every loop in the
    // compiled-in files runs a counter to a bound or halves a range (`every_loop_ends` below
    // holds them to that).
    unsafe { device.create_shader_module_trusted(desc, checks) }
}

/// Where a batch of pipelines builds. With an empty shader cache, on an app's first launch, each
/// takes about a third of a second to compile on an M5, which is most of nine seconds one after
/// another and three on the job system's threads; backends that compile as they create pipelines
/// pay something like it in every process. The module docs of `shader_builds` say why building
/// from several threads is safe.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum BuildOn {
    /// All at once, on the job system's threads and this one. wgpu reports what it refuses to the
    /// error scopes of the thread that built it, none here, so this is for sources known to build:
    /// the compiled-in ones.
    Jobs,
    /// One after another on this thread, inside the error scopes it has pushed: edited sources.
    ThisThread,
}

impl BuildOn {
    /// Where a batch built from the renderer's sources builds, whether they are `edited` or not.
    pub(crate) fn sources(edited: bool) -> Self {
        if edited { Self::ThisThread } else { Self::Jobs }
    }

    /// Runs each of `builds`, and returns what they built in their order.
    pub(crate) fn run<T, F>(self, builds: Vec<F>) -> Vec<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send,
    {
        #[cfg(test)]
        let _batch = (!builds.is_empty()).then(Batch::begin);
        let spread = |builds: Vec<F>| -> Vec<T> {
            if builds.len() < 2 {
                return builds.into_iter().map(|build| build()).collect();
            }
            sapphire_jobs::scope(|scope| {
                for build in builds {
                    scope.spawn(build);
                }
            })
        };
        match (self, held()) {
            (Self::Jobs, None) => spread(builds),
            // Held: one after another, until the warm-up is cancelled; then the rest spread, the plan's builds
            // having stopped.
            (Self::Jobs, Some(cancel)) => {
                let (mut built, mut builds) = (Vec::with_capacity(builds.len()), builds.into_iter());
                for build in builds.by_ref() {
                    built.push(build());
                    if cancel.is_set() {
                        break;
                    }
                }
                built.extend(spread(builds.collect()));
                built
            }
            (Self::ThisThread, _) => builds.into_iter().map(|build| build()).collect(),
        }
    }

    /// [`Self::run`] for a batch that goes behind other work given to the pool while it builds (M6 Z1d): a warm-up's
    /// mesh plan, beside its other steps' batches, some of which build one after another. On the pool, as many
    /// relays as it has threads take the builds in their order, one each, and each queues the next relay behind
    /// whatever was queued meanwhile, so another step's next batch waits for a thread rather than for the rest of
    /// this one, and no thread idles while builds are left, unless they take turns at the driver. Returns what they built in their order.
    pub(crate) fn run_behind<T, F>(self, builds: Vec<F>) -> Vec<T>
    where
        T: Send + 'static,
        F: FnOnce() -> T + Send,
    {
        let threads = sapphire_jobs::threads_here();
        if self.here() == Self::ThisThread || builds.len() < 2 || threads < 2 {
            return self.run(builds);
        }
        #[cfg(test)]
        let _batch = Batch::begin();
        let relays = threads.min(builds.len());
        relayed(builds, relays, || ()).0
    }

    /// `self`, or [`Self::ThisThread`] on a thread a [`OneAfterAnother`] holds for a warm-up not cancelled.
    fn here(self) -> Self {
        if held().is_some_and(|cancel| !cancel.is_set()) { Self::ThisThread } else { self }
    }

    /// Runs `a` and `b`, at once where this is [`Self::Jobs`], and returns what they built: [`Self::run`] for two
    /// builds of different kinds.
    pub(crate) fn join<A, B, RA, RB>(self, a: A, b: B) -> (RA, RB)
    where
        A: FnOnce() -> RA,
        B: FnOnce() -> RB + Send,
        RB: Send,
    {
        #[cfg(test)]
        let _batch = Batch::begin();
        match self.here() {
            Self::Jobs => sapphire_jobs::join(a, b),
            Self::ThisThread => (a(), b()),
        }
    }
}

thread_local! {
    /// The warm-ups' cancels of the [`OneAfterAnother`]s holding this thread, the innermost last.
    static ONE_AFTER_ANOTHER: std::cell::RefCell<Vec<Cancel>> = const { std::cell::RefCell::new(Vec::new()) };
}

/// The cancel of the innermost [`OneAfterAnother`] holding this thread, if one does.
fn held() -> Option<Cancel> {
    ONE_AFTER_ANOTHER.with_borrow(|held| held.last().cloned())
}

/// While held, every batch [`BuildOn`] runs on this thread builds one after another on it, as [`BuildOn::ThisThread`]
/// (M6 Z1d): for a warm-up's step beside the mesh plan, whose builds fill the pool's threads, so the step's batches,
/// some one after another, never queue behind the plan's for a thread. Once its warm-up is cancelled, what's left
/// of a batch spreads on the pool again, the plan's builds having stopped: a renderer dropped mid-boot waits for
/// the build each held step is in, then for the rest of its batches built at once, as before the hold. A held step
/// must never wait on the pool itself (a `sapphire_jobs` scope or join of its own): its thread could take another
/// warm-up's work while it waits and build that one after another too. Once cancelled, though, a held step's
/// leftover batch does wait on the pool, so with two warm-ups at once a dropped renderer can wait for a step the
/// other holds.
pub(crate) struct OneAfterAnother(std::marker::PhantomData<*const ()>);

impl OneAfterAnother {
    /// Holds this thread for a step of the warm-up `cancel` stops.
    pub(crate) fn hold(cancel: &Cancel) -> Self {
        ONE_AFTER_ANOTHER.with_borrow_mut(|held| held.push(cancel.clone()));
        Self(std::marker::PhantomData)
    }
}

impl Drop for OneAfterAnother {
    fn drop(&mut self) {
        ONE_AFTER_ANOTHER.with_borrow_mut(|held| held.pop());
    }
}

/// Runs each of `tasks` on the pool by `relays` relays, which take them in their order, one each, and queue the
/// next relay behind whatever was queued meanwhile, and `here` on this thread once they're queued; returns what
/// they made, in their order, and what `here` made. A relay queued behind a busy thread holds no task of its own:
/// the others take what's left ([`BuildOn::run_behind`]; a warm-up's steps beside its mesh step).
pub(crate) fn relayed<T, F, U>(tasks: Vec<F>, relays: usize, here: impl FnOnce() -> U) -> (Vec<T>, U)
where
    T: Send + 'static,
    F: FnOnce() -> T + Send,
{
    let count = tasks.len();
    let left = Mutex::new(tasks.into_iter().enumerate());
    let built: Vec<Mutex<Option<T>>> = (0..count).map(|_| Mutex::new(None)).collect();
    let raised = Mutex::new(None);
    let relay = Relay { left: &left, built: &built, raised: &raised };
    let mut made = None;
    // A panic, a task's or `here`'s, is caught where it ran and hands out nothing more; once the scope has joined
    // every relay, a task's is re-raised, else `here`'s, so none outlives what it borrows here
    // (`sapphire_jobs::scope_each`).
    sapphire_jobs::scope_each(|scope| {
        for _ in 0..relays.max(1) {
            scope.spawn(move || relay.next(scope));
        }
        made = Some(catch_unwind(AssertUnwindSafe(here)).inspect_err(|_| relay.drain()));
    });
    if let Some(payload) = raised.into_inner().unwrap_or_else(PoisonError::into_inner) {
        resume_unwind(payload);
    }
    let made = made.expect("the scope ran `here`").unwrap_or_else(|payload| resume_unwind(payload));
    let built = built
        .into_iter()
        .map(|built| built.into_inner().unwrap_or_else(PoisonError::into_inner).expect("every task ran"))
        .collect();
    (built, made)
}

/// One of [`relayed`]'s relays: the builds left, in their order, where each one's result goes, and the first panic
/// one raised.
struct Relay<'a, T, F> {
    left: &'a Mutex<std::iter::Enumerate<std::vec::IntoIter<F>>>,
    built: &'a [Mutex<Option<T>>],
    raised: &'a Mutex<Option<Box<dyn std::any::Any + Send>>>,
}

impl<T, F> Clone for Relay<'_, T, F> {
    fn clone(&self) -> Self {
        *self
    }
}

impl<T, F> Copy for Relay<'_, T, F> {}

impl<'a, T: Send, F: FnOnce() -> T + Send> Relay<'a, T, F> {
    /// Builds the next build left, if one is, then queues the next relay if any is left still.
    fn next<'scope, 'env>(self, scope: sapphire_jobs::ScopeEach<'scope, 'env>)
    where
        'a: 'scope,
    {
        let next = self.left.lock().unwrap_or_else(PoisonError::into_inner).next();
        let Some((index, build)) = next else {
            return;
        };
        match catch_unwind(AssertUnwindSafe(build)) {
            Ok(result) => *self.built[index].lock().unwrap_or_else(PoisonError::into_inner) = Some(result),
            Err(payload) => {
                self.raised.lock().unwrap_or_else(PoisonError::into_inner).get_or_insert(payload);
                self.drain();
                return;
            }
        }
        if self.left.lock().unwrap_or_else(PoisonError::into_inner).len() > 0 {
            scope.spawn(move || self.next(scope));
        }
    }

    /// Hands out nothing more: what's left is dropped unbuilt.
    fn drain(self) {
        self.left.lock().unwrap_or_else(PoisonError::into_inner).by_ref().for_each(drop);
    }
}

#[cfg(test)]
thread_local! {
    /// The outermost batches [`BuildOn::run`], [`BuildOn::run_behind`] and [`BuildOn::join`] ran on this thread
    /// ([`batches_run`]).
    static BATCHES: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
    /// How many batches this thread is inside: a thread waiting on its batch's builds may run other work the pool
    /// holds, another test's batches among it, which it doesn't count.
    static INSIDE: std::cell::Cell<u32> = const { std::cell::Cell::new(0) };
}

/// A batch this thread runs, counted if it is the outermost (tests).
#[cfg(test)]
struct Batch;

#[cfg(test)]
impl Batch {
    fn begin() -> Self {
        if INSIDE.with(|inside| inside.replace(inside.get() + 1)) == 0 {
            BATCHES.with(|batches| batches.set(batches.get() + 1));
        }
        Self
    }
}

#[cfg(test)]
impl Drop for Batch {
    fn drop(&mut self) {
        INSIDE.with(|inside| inside.set(inside.get() - 1));
    }
}

/// How many batches with anything to build this thread has run, not counting those run inside another (tests): a
/// step run on the test's thread counts its own, whatever other tests' builds the thread ran while it waited.
#[cfg(test)]
pub(crate) fn batches_run() -> u32 {
    BATCHES.with(std::cell::Cell::get)
}

/// A test-local compute expression, with fixed input/uniform sizes and reusable buffers.
/// Bindings not reached by `expression` remain unbound. Inputs arrive through storage writes,
/// preventing the compiler from folding the values under test. The uniform bytes are bound at
/// group 0, binding 0, from a buffer that is both a uniform and a storage buffer, so a program may
/// declare them `var<storage, read>` for a table past a device's uniform binding size (a test's
/// table can't be literals in the source: D3D12's FXC refuses more than 4,096 of them).
#[cfg(test)]
pub(crate) struct GpuEvaluator {
    gpu: sapphire_rhi::GpuContext,
    pipeline: wgpu::ComputePipeline,
    input_buffer: wgpu::Buffer,
    result_buffer: wgpu::Buffer,
    read_buffer: wgpu::Buffer,
    bind_group: wgpu::BindGroup,
    uniforms: Option<(wgpu::Buffer, wgpu::BindGroup)>,
}

#[cfg(test)]
impl GpuEvaluator {
    pub(crate) fn new(
        wgsl: &str,
        uniform_bytes: Option<usize>,
        expression: &str,
        input_count: usize,
    ) -> Self {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
        assert!(input_count > 0);
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let device = gpu.device();
        let group = u32::from(uniform_bytes.is_some());
        let source = format!(
            "{wgsl}
@group({group}) @binding(14) var<storage, read> evaluate_inputs: array<vec4<f32>>;
@group({group}) @binding(15) var<storage, read_write> evaluate_results: array<vec4<f32>>;
@compute @workgroup_size(1)
fn cs_evaluate(@builtin(global_invocation_id) id: vec3<u32>) {{
    let input = evaluate_inputs[id.x];
    evaluate_results[id.x] = {expression};
}}
"
        );
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let pipeline = device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
            label: None,
            layout: None,
            module: &module,
            entry_point: Some("cs_evaluate"),
            compilation_options: Default::default(),
            cache: None,
        });
        let size = (input_count * size_of::<[f32; 4]>()) as u64;
        let buffer = |size, usage| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: None,
                size,
                usage,
                mapped_at_creation: false,
            })
        };
        let input_buffer = buffer(size, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST);
        let result_buffer = buffer(size, wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC);
        let read_buffer = buffer(size, wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST);
        let bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: None,
            layout: &pipeline.get_bind_group_layout(group),
            entries: &[
                wgpu::BindGroupEntry { binding: 14, resource: input_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 15, resource: result_buffer.as_entire_binding() },
            ],
        });
        let uniforms = uniform_bytes.map(|size| {
            let usage =
                wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST;
            let buffer = buffer(size as u64, usage);
            let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: None,
                layout: &pipeline.get_bind_group_layout(0),
                entries: &[wgpu::BindGroupEntry { binding: 0, resource: buffer.as_entire_binding() }],
            });
            (buffer, group)
        });
        Self { gpu, pipeline, input_buffer, result_buffer, read_buffer, bind_group, uniforms }
    }

    /// lavapipe, the software Vulkan rasterizer CI runs, whose compiler rounds a path that loads a value apart from
    /// one that computes it in place by a unit in the last place (M6 Y4c), where Metal and WARP hold them bit for
    /// bit: a rewrite's twin test holds lavapipe to a bound and every other device to exactness.
    pub(crate) fn is_lavapipe(&self) -> bool {
        let info = self.gpu.adapter().get_info();
        info.backend == wgpu::Backend::Vulkan && info.device_type == wgpu::DeviceType::Cpu
    }

    pub(crate) fn evaluate(&self, uniforms: Option<&[u8]>, inputs: &[[f32; 4]]) -> Vec<[f32; 4]> {
        let gpu = &self.gpu;
        let device = gpu.device();
        let bytes = bytemuck::cast_slice(inputs);
        assert_eq!(bytes.len() as u64, self.input_buffer.size());
        assert_eq!(uniforms.is_some(), self.uniforms.is_some());
        if let (Some(bytes), Some((buffer, _))) = (uniforms, &self.uniforms) {
            assert_eq!(bytes.len() as u64, buffer.size());
            gpu.queue().write_buffer(buffer, 0, bytes);
        }
        gpu.queue().write_buffer(&self.input_buffer, 0, bytes);
        let mut encoder = device.create_command_encoder(&Default::default());
        {
            let mut pass = encoder.begin_compute_pass(&Default::default());
            pass.set_pipeline(&self.pipeline);
            if let Some((_, group)) = &self.uniforms {
                pass.set_bind_group(0, group, &[]);
            }
            pass.set_bind_group(u32::from(self.uniforms.is_some()), &self.bind_group, &[]);
            pass.dispatch_workgroups(inputs.len() as u32, 1, 1);
        }
        encoder.copy_buffer_to_buffer(&self.result_buffer, 0, &self.read_buffer, 0, bytes.len() as u64);
        gpu.queue().submit([encoder.finish()]);
        self.read_buffer.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
        device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
        let results = {
            let mapped = self.read_buffer.get_mapped_range(..).expect("mapped");
            bytemuck::pod_collect_to_vec(&mapped[..])
        };
        self.read_buffer.unmap();
        results
    }
}

/// One-shot convenience for tests with a single expression/input case.
#[cfg(test)]
pub(crate) fn evaluate_on_gpu(
    wgsl: &str,
    uniforms: Option<&[u8]>,
    expression: &str,
    inputs: &[[f32; 4]],
) -> Vec<[f32; 4]> {
    GpuEvaluator::new(wgsl, uniforms.map(<[u8]>::len), expression, inputs.len()).evaluate(uniforms, inputs)
}

#[cfg(test)]
mod rules;

#[cfg(test)]
mod tests {
    //! Headless shader checks: CI catches WGSL errors without a GPU. naga comes through the
    //! wgpu re-export, so it is always the exact version wgpu translates with at runtime.

    use std::collections::BTreeMap;

    use sapphire_assets::material::{
        AnimeCharacterMaterial, AnimeCharacterParams, AnimeCharacterRegion, CharacterLayerRegion,
        EnvironmentParams, FogCardParams, FoliageParams, SkyParams, WaterParams,
    };
    use sapphire_assets::mesh::PositionFormat;
    use sapphire_rhi::wgpu::{self, naga};

    use super::*;
    use crate::ambient::reflection_probes::{ComposeUniforms, GpuProbe, ProbeUniforms};
    use crate::ambient::{
        AmbientUniforms, GpuAmbientCapsule, GtaoUniforms, PrefilterUniforms, RelightUniforms,
    };
    use crate::characters::{
        GpuCharacter, GpuCharacterAmbient, GpuCharacterBind, GpuCharacterDrive, GpuCharacterFade,
        GpuCharacterReflection, GpuCharacterShadow, GpuCharacterStyle, GpuFace, GpuReceived, GpuRig,
    };
    use crate::fog::{GpuFog, GpuFogVolume, GpuFogVolumes, GpuUnderwater};
    use crate::gpu_types::{FrameUniforms, InstanceData, ViewUniforms};
    use crate::lights::GpuLight;
    use crate::pipelines::{
        DRAW_ATTRIBUTES, FOLIAGE_ATTRIBUTES, MeshPass, SHADING_ATTRIBUTES, SURFACE_ATTRIBUTES,
        position_attributes, previous_position_attributes,
    };
    use crate::post::PostUniforms;
    use crate::shadows::{GpuCapsule, GpuCascade, GpuCharacterMap, GpuSpotShadow, ShadowUniforms};
    use crate::temporal::TemporalUniforms;
    use crate::vfx::{GpuVfxRibbonPoint, GpuVfxSprite, GpuVfxUniforms};
    use crate::wind::{WindBuffer, WindSettings};

    const PASSES: [(Program, &[&str]); 29] = [
        (Program::Sky, &["vs_sky", "fs_sky"]),
        (
            Program::AnimeCharacter,
            &[
                "vs_anime_character",
                "fs_anime_character",
                "fs_anime_character_covered",
                "vs_through_hair",
                "fs_through_hair",
                "fs_through_hair_covered",
                "fs_anime_character_debug",
                "fs_through_hair_debug",
            ],
        ),
        (
            Program::Environment,
            &[
                "vs_environment",
                "fs_environment",
                "fs_environment_covered",
                "vs_environment_prepass",
                "fs_environment_prepass",
                "vs_ice",
                "vs_ice_equal",
                "vs_ice_prepass",
                "fs_ice_prepass",
            ],
        ),
        (Program::FogCard, &["vs_fog_card", "fs_fog_card"]),
        (
            Program::Outline,
            &[
                "vs_outline",
                "fs_outline",
                "fs_outline_covered",
                "vs_outline_prepass",
                "fs_outline_prepass",
                "vs_outline_prepass_masked",
                "fs_outline_prepass_masked",
                "vs_outline_debug",
                "fs_outline_debug",
            ],
        ),
        (Program::Clusters, &["cs_cluster_lights", "cs_clusters"]),
        (
            Program::Prepass,
            &[
                "vs_character_prepass",
                "fs_character_prepass",
                "vs_scene_prepass",
                "fs_scene_prepass",
                "vs_near_scene_prepass",
                "fs_near_scene_prepass",
                "vs_character_prepass_masked",
                "fs_character_prepass_masked",
                "vs_scene_prepass_masked",
                "fs_scene_prepass_masked",
                "vs_shadow_caster_masked",
                "fs_shadow_caster_masked",
                "vs_character_scene_prepass",
                "fs_character_scene_prepass",
                "vs_character_scene_prepass_masked",
                "fs_character_scene_prepass_masked",
                "vs_character_depth",
                "fs_character_depth",
            ],
        ),
        (Program::Skinning, &["cs_skinning"]),
        (
            Program::Post,
            &[
                "vs_fullscreen",
                "fs_bloom_prefilter",
                "fs_bloom_down",
                "fs_bloom_up",
                "fs_post",
                "fs_composite",
                "fs_color_vision",
                "fs_post_distorted",
                "fs_composite_distorted",
                "cs_eye_adaptation",
                "cs_lens_flare",
                "fs_bloom_up_glare",
                "fs_inset",
                "fs_focus_prepare",
                "fs_focus_gather",
                "fs_focus_composite",
                "fs_soft_backdrop",
                "fs_upscale_edge",
                "fs_upscale_sharpen",
                "fs_upscale_sharpen_display",
                "fs_shaft_mask",
                "fs_shaft_march",
                "fs_bloom_up_shafts",
            ],
        ),
        (
            Program::Temporal,
            &[
                "vs_fullscreen",
                "fs_responsive_mask",
                "cs_temporal_resolve",
                "cs_temporal_resolve_display",
                "cs_temporal_resolve_masked",
                "fs_upscaler_inputs",
            ],
        ),
        (
            Program::Shadows,
            &[
                "vs_shadow_caster",
                "cs_face_shadow",
                "vs_clear_tile",
                "fs_cascade_squares",
                "fs_cascade_bounds",
            ],
        ),
        (
            Program::Foliage,
            &[
                "vs_foliage",
                "fs_foliage",
                "fs_foliage_coverage",
                "vs_foliage_prepass",
                "fs_foliage_prepass",
                "vs_foliage_caster",
                "fs_foliage_caster",
                "vs_grass_trail",
                "fs_grass_trail",
                "vs_foliage_field",
                "vs_foliage_field_prepass",
                "vs_foliage_field_caster",
                "vs_foliage_impostor",
                "fs_foliage_impostor",
                "vs_foliage_impostor_prepass",
                "fs_foliage_impostor_prepass",
            ],
        ),
        (
            Program::Ambient,
            &[
                "cs_sky_projection",
                "cs_sky_projection_faces",
                "cs_sky_light",
                "cs_prefilter",
                "cs_relight",
                "cs_character_ambient",
                "cs_gtao_depths",
                "cs_gtao",
                "cs_gtao_denoise",
                "cs_compose",
            ],
        ),
        (
            Program::DebugView,
            &[
                "vs_debug_view",
                "fs_debug_stand_in",
                "fs_debug_overdraw",
                "fs_debug_cluster_lights",
                "fs_debug_object_lights",
                "fs_debug_wireframe",
                "cs_debug_lines",
                "fs_debug_material_ids",
                "fs_debug_ramp_rows",
                "fs_debug_outline_widths",
                "fs_debug_water_depth",
                "fs_debug_water_shore",
                "fs_debug_water_flow",
                "fs_debug_levels",
                "fs_debug_textures",
                "fs_debug_culling",
                "fs_debug_runs",
            ],
        ),
        (Program::DebugDraw, &["vs_debug_line", "fs_debug_line"]),
        (
            Program::Vfx,
            &[
                "vs_vfx",
                "fs_vfx",
                "fs_vfx_mask",
                "vs_vfx_froxels",
                "fs_vfx_sheet",
                "fs_vfx_banded",
                "fs_vfx_sheet_banded",
                "fs_vfx_sheet_mask",
            ],
        ),
        (
            Program::VfxMesh,
            &["vs_vfx_mesh", "fs_vfx_mesh", "fs_vfx_mesh_mask", "vs_vfx_mesh_banded", "fs_vfx_mesh_banded"],
        ),
        (Program::VfxDecal, &["vs_vfx_decal", "fs_vfx_decal", "vs_vfx_stamp", "fs_vfx_stamp"]),
        (
            Program::VfxDistortion,
            &["vs_vfx_distortion", "fs_vfx_distortion", "vs_vfx_sprite_bend", "fs_vfx_sprite_bend"],
        ),
        (Program::Ui, &["vs_ui", "fs_ui", "vs_held", "fs_held"]),
        (Program::Measure, &["cs_measure_pixels", "cs_measure_upscale"]),
        (
            Program::Precipitation,
            &[
                "vs_precipitation",
                "fs_precipitation",
                "fs_precipitation_resolved",
                "fs_precipitation_froxels",
                "vs_precipitation_sheets",
                "fs_precipitation_sheets",
                "fs_precipitation_sheets_froxels",
            ],
        ),
        (Program::Beams, &["vs_beam", "fs_beam", "fs_beam_resolved"]),
        (
            Program::Froxels,
            &["cs_froxel_light", "cs_froxel_integrate", "vs_froxel_composite", "fs_froxel_composite"],
        ),
        (
            Program::Water,
            &[
                "vs_water",
                "fs_water",
                "fs_water_flat",
                "fs_water_underside",
                "vs_water_dive",
                "fs_water_dive",
                "fs_water_dive_flat",
                "vs_water_rest",
                "vs_ocean",
                "vs_refraction_copy",
                "fs_refraction_copy",
                "fs_water_debug",
            ],
        ),
        (
            Program::Terrain,
            &[
                "vs_terrain",
                "fs_terrain",
                "vs_terrain_prepass",
                "fs_terrain_prepass",
                "vs_terrain_caster",
                "vs_terrain_prepass_holes",
                "fs_terrain_prepass_holes",
                "vs_terrain_caster_holes",
                "fs_terrain_caster_holes",
                "fs_terrain_debug",
            ],
        ),
        (
            Program::VfxStateless,
            &[
                "vs_vfx_stateless",
                "fs_vfx",
                "fs_vfx_sheet",
                "vs_vfx",
                "vs_vfx_froxels",
                "fs_vfx_banded",
                "fs_vfx_sheet_banded",
                "fs_vfx_sheet_mask",
                "fs_vfx_mask",
            ],
        ),
        (Program::ScreenReflections, &["cs_screen_reflections", "cs_screen_reflections_counted"]),
        (Program::SnowPress, &["cs_snow_press"]),
    ];

    /// Every mesh pass's vertex entry point and the pipeline layout it is built with.
    const MESH_ENTRY_POINTS: [(Program, &str, MeshPass); 23] = [
        (Program::AnimeCharacter, "vs_anime_character", MeshPass::Main),
        (Program::AnimeCharacter, "vs_through_hair", MeshPass::Main),
        (Program::Environment, "vs_environment", MeshPass::Main),
        (Program::Environment, "vs_environment_prepass", MeshPass::MaskedScenePrepass),
        (Program::FogCard, "vs_fog_card", MeshPass::Main),
        (Program::Outline, "vs_outline", MeshPass::Main),
        (Program::Outline, "vs_outline_prepass", MeshPass::OutlinePrepass),
        (Program::Outline, "vs_outline_prepass_masked", MeshPass::MaskedOutlinePrepass),
        (Program::Prepass, "vs_character_prepass", MeshPass::CharacterPrepass),
        (Program::Prepass, "vs_character_prepass_masked", MeshPass::MaskedCharacterPrepass),
        (Program::Prepass, "vs_scene_prepass", MeshPass::ScenePrepass),
        (Program::Prepass, "vs_near_scene_prepass", MeshPass::ScenePrepass),
        (Program::Prepass, "vs_scene_prepass_masked", MeshPass::MaskedScenePrepass),
        (Program::Prepass, "vs_character_scene_prepass", MeshPass::ScenePrepass),
        (Program::Prepass, "vs_character_scene_prepass_masked", MeshPass::MaskedScenePrepass),
        (Program::Prepass, "vs_shadow_caster_masked", MeshPass::MaskedShadow),
        (Program::Shadows, "vs_shadow_caster", MeshPass::Shadow),
        (Program::Foliage, "vs_foliage", MeshPass::Foliage),
        (Program::Foliage, "vs_foliage_prepass", MeshPass::FoliagePrepass),
        (Program::Foliage, "vs_foliage_caster", MeshPass::FoliageShadow),
        (Program::Foliage, "vs_foliage_field", MeshPass::Field),
        (Program::Foliage, "vs_foliage_field_prepass", MeshPass::FieldPrepass),
        (Program::Foliage, "vs_foliage_field_caster", MeshPass::FieldShadow),
    ];

    /// The compiled-in `program`, checked as the renderer checks sources.
    fn validate(program: Program) -> naga::Module {
        super::validate(program, &ShaderSources::compiled_in()).unwrap_or_else(|error| match error {
            ShaderError::Invalid { ref report, .. } => panic!("{error}\n{report}"),
            ShaderError::Pipeline { .. } => unreachable!("validation builds no pipelines"),
        })
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn temporal_history_has_finite_highlights_and_rejects_the_opposite_sky() {
        let mut uniforms =
            TemporalUniforms { history: [0.085377514, 0.0, 0.0, 0.0], ..TemporalUniforms::default() };
        let shader = GpuEvaluator::new(
            ShaderFile::Temporal.compiled_in(),
            Some(size_of::<TemporalUniforms>()),
            "vec4<f32>(camera_motion(vec2<f32>(0.5), 0.0), expand(compress(input.xyz)).g, input.w)",
            2,
        );
        for w in [1.0, -1.0, 0.0, 1e-8] {
            uniforms.previous_clip_from_clip[3][3] = w;
            let values = shader.evaluate(
                Some(bytemuck::bytes_of(&uniforms)),
                &[[0.0, 65504.0, 0.0, 0.0], [0.0, 10.0, 0.0, 0.0]],
            );
            assert!((65000.0..=65504.0).contains(&values[0][2]));
            assert!((values[1][2] - 10.0).abs() < 0.001);
            assert_eq!(&values[0][..2], if w == 1.0 { &[0.0; 2] } else { &[2.0; 2] });
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_reused_evaluator_reads_new_uniforms_and_inputs() {
        let source = "struct Uniforms { scale: vec4<f32>, }\n\
            @group(0) @binding(0) var<uniform> uniforms: Uniforms;";
        let evaluator = GpuEvaluator::new(source, Some(16), "input * uniforms.scale", 1);
        for (input, scale) in [([1.0, 2.0, 3.0, 4.0], 2.0f32), ([-5.0, 6.0, -7.0, 8.0], -3.0)] {
            let uniform = [scale; 4];
            let actual = evaluator.evaluate(Some(bytemuck::bytes_of(&uniform)), &[input]);
            assert_eq!(actual, [input.map(|value| value * scale)]);
        }
    }

    /// A material texture's level is the shader's to compute: `textureSampleGrad` leaves it to the
    /// GPU, whose approximation the APIs let stray, and an Apple M5's took a figure's control map
    /// half a level coarser, onto the next region's cell (game-hud-party-three-en).
    #[test]
    fn material_textures_are_read_at_a_level_the_shader_computes() {
        for file in ShaderFile::ALL {
            for call in file.compiled_in().split("textureSampleGrad(").skip(1) {
                let arguments = &call[..call.find(';').unwrap_or(call.len())];
                assert!(
                    !arguments.contains("material_sampler"),
                    "{} reads a material texture through textureSampleGrad({arguments}",
                    file.file_name(),
                );
            }
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn material_level_is_log2_of_the_longer_derivative_in_texels() {
        let text = ShaderFile::Materials.compiled_in();
        let start = text.find("struct MaterialUv {").expect("MaterialUv");
        let end = text[start..].find("fn material_level").expect("material_level") + start;
        let end = text[end..].find("\n}\n").expect("its end") + end + 3;
        let expression = "vec4<f32>(material_level(vec2<u32>(256u, 128u), \
            MaterialUv(vec2<f32>(0.0), input.xy, input.zw)), 0.0, 0.0, 0.0)";
        let (w, h) = (1.0 / 256.0, 1.0 / 128.0);
        let cases = [
            // One texel along each axis: level 0.
            ([w, 0.0, 0.0, h], 0.0),
            // A 3-4-5 footprint along x, one texel along y: log2 5, not log2 of the axes' sum.
            ([3.0 * w, 4.0 * h, 0.0, h], 5f32.log2()),
            // The longer derivative wins, whichever it is: eight texels along y.
            ([w, 0.0, 0.0, 8.0 * h], 3.0),
            ([0.0, 2.0 * h, 0.0, 0.0], 1.0),
        ];
        let inputs = cases.map(|(input, _)| input);
        let actual = evaluate_on_gpu(&text[start..end], None, expression, &inputs);
        for ((input, expected), [level, ..]) in cases.iter().zip(actual) {
            assert!((level - expected).abs() < 1e-4, "{input:?}: {level} against {expected}");
        }
        // No derivative at all reads level 0: the level is far below it, and the sampler clamps.
        let level = evaluate_on_gpu(&text[start..end], None, expression, &[[0.0; 4]])[0][0];
        assert!(level < -20.0, "{level}");
    }

    #[test]
    fn programs_join_their_files_as_they_always_have() {
        let sources = ShaderSources::compiled_in();
        let character = concat!(
            include_str!("../shaders/precision_full.wgsl"),
            "\n",
            include_str!("../shaders/frame.wgsl"),
            "\n",
            include_str!("../shaders/clouds.wgsl"),
            "\n",
            include_str!("../shaders/normals.wgsl"),
            "\n",
            include_str!("../shaders/materials.wgsl"),
            "\n",
            include_str!("../shaders/lights.wgsl"),
            "\n",
            include_str!("../shaders/ambient.wgsl"),
            "\n",
            include_str!("../shaders/probe_faces.wgsl"),
            "\n",
            include_str!("../shaders/reflections.wgsl"),
            "\n",
            include_str!("../shaders/character_surface.wgsl"),
            "\n",
            include_str!("../shaders/anime_character.wgsl")
        );
        assert_eq!(sources.program(Program::AnimeCharacter), character);
        // A device with cube arrays reads the probes through them, in the same place.
        let cubes = sources.clone().reading(ProbeRead::CubeArray).program(Program::AnimeCharacter);
        assert_eq!(
            cubes,
            character.replace(
                include_str!("../shaders/probe_faces.wgsl"),
                include_str!("../shaders/probe_cubes.wgsl")
            )
        );
        let post = concat!(
            include_str!("../shaders/precision_full.wgsl"),
            "\n",
            include_str!("../shaders/post.wgsl"),
            "\n",
            include_str!("../shaders/focus.wgsl"),
            "\n",
            include_str!("../shaders/post_distortion.wgsl"),
            "\n",
            include_str!("../shaders/post_upscale.wgsl"),
            "\n",
            include_str!("../shaders/clouds.wgsl"),
            "\n",
            include_str!("../shaders/post_shafts.wgsl"),
            "\n",
            include_str!("../shaders/post_adaptation.wgsl")
        );
        assert_eq!(sources.program(Program::Post), post);
        // Every file is in a program, and found by its name.
        for file in ShaderFile::ALL {
            let reads = [ProbeRead::Faces, ProbeRead::CubeArray];
            let at = [Precision::Full, Precision::Half];
            let used = |program: &Program| {
                program.opaque_entry() == Some(file)
                    || reads.iter().any(|&read| {
                        program.files_reading(read).iter().any(|&f| at.map(|at| at.file(f)).contains(&file))
                    })
            };
            assert!(Program::ALL.iter().any(used), "{file}");
            assert_eq!(ShaderFile::from_file_name(file.file_name()), Some(file));
        }
        assert_eq!(ShaderFile::from_file_name("missing.wgsl"), None);
    }

    #[test]
    fn cube_array_reads_replace_only_the_probe_file() {
        for program in Program::ALL {
            let mut expected = program.files_reading(ProbeRead::Faces);
            for file in &mut expected {
                if *file == ShaderFile::ProbeFaces {
                    *file = ShaderFile::ProbeCubes;
                }
            }
            assert_eq!(program.files_reading(ProbeRead::CubeArray), expected, "{program:?}");
        }
    }

    #[test]
    fn opaque_entry_edits_rebuild_only_the_program_that_uses_them() {
        for barycentrics in [false, true] {
            let original = ShaderSources { barycentrics, ..ShaderSources::compiled_in() };
            for owner in Program::ALL {
                let Some(file) = owner.opaque_entry() else { continue };
                let mut edited = original.clone();
                edited.set(file, "// changed");
                for program in Program::ALL {
                    let changed = barycentrics && program == owner;
                    assert_eq!(edited.differs(&original, program), changed, "{file:?} in {program:?}");
                }
            }
        }
    }

    #[test]
    fn half_only_edits_spare_full_precision_programs() {
        let original = ShaderSources::compiled_in();
        let mut edited = original.clone();
        edited.set(ShaderFile::PrecisionHalf, "// changed");
        for program in Program::ALL {
            assert_eq!(edited.differs(&original, program), Program::HALF.contains(&program), "{program:?}");
        }
    }

    /// M6 V16: every program that joins `frame.wgsl` joins `clouds.wgsl` right after it, once, whatever its list
    /// names, so a program added with `F::Frame` alone (or a list rewritten without the deck) still builds.
    #[test]
    fn every_program_with_the_frame_joins_the_deck_right_after_it() {
        for read in [ProbeRead::Faces, ProbeRead::CubeArray] {
            for program in Program::ALL {
                let files = program.files_reading(read);
                let clouds = files.iter().filter(|&&file| file == ShaderFile::Clouds).count();
                match files.iter().position(|&file| file == ShaderFile::Frame) {
                    Some(frame) => {
                        assert_eq!(files.get(frame + 1), Some(&ShaderFile::Clouds), "{}", program.name());
                        assert_eq!(clouds, 1, "{} joins the deck once", program.name());
                        let listed = program.listed();
                        assert!(
                            !listed.contains(&ShaderFile::Clouds),
                            "{} lists only the frame",
                            program.name()
                        );
                    }
                    None => assert!(clouds <= 1, "{}", program.name()),
                }
            }
        }
        let joined = ShaderFile::join_compiled_in(&[ShaderFile::Frame, ShaderFile::Materials]);
        let expected = [ShaderFile::Frame, ShaderFile::Clouds, ShaderFile::Normals, ShaderFile::Materials]
            .map(ShaderFile::compiled_in);
        assert_eq!(joined, expected.join("\n"));
    }

    /// M6 P7: a program built in half is the program built in full with the half type's file swapped, and nothing
    /// else; it validates with `shader_f16` alone, and names `f16` where the full one names `f32` and no `f16`.
    #[test]
    fn a_half_program_is_the_full_one_with_its_half_type_swapped() {
        let (full_type, half_type) =
            (ShaderFile::PrecisionFull.compiled_in(), ShaderFile::PrecisionHalf.compiled_in());
        let names_f16 = |module: &naga::Module| {
            module.types.iter().any(|(_, ty)| match ty.inner {
                naga::TypeInner::Scalar(scalar) | naga::TypeInner::Vector { scalar, .. } => {
                    scalar == naga::Scalar::F16
                }
                _ => false,
            })
        };
        for read in [ProbeRead::Faces, ProbeRead::CubeArray] {
            let sources = ShaderSources::compiled_in().reading(read);
            for program in Program::ALL {
                let full = sources.program_at(program, Precision::Full);
                assert_eq!(full, sources.program(program), "{}", program.name());
                let half = sources.program_at(program, Precision::Half);
                let names_h16 = program.files().contains(&ShaderFile::PrecisionFull);
                assert_eq!(full.starts_with(full_type), names_h16, "{}", program.name());
                if !names_h16 {
                    assert_eq!(half, full, "{} names no half type", program.name());
                    continue;
                }
                assert_eq!(half, full.replacen(full_type, half_type, 1), "{}", program.name());
                let module = validate_at(program, &sources, Precision::Full).expect("full validates");
                assert!(!names_f16(&module), "{} in full names f16", program.name());
                if Program::HALF.contains(&program) {
                    let module = validate_at(program, &sources, Precision::Half).expect("half validates");
                    assert!(names_f16(&module), "{} in half names no f16", program.name());
                    // Without the capability naga refuses it, as wgpu does on a device without `shader_f16`.
                    let parsed = naga::front::wgsl::parse_str(&half).expect("parses");
                    let plain = naga::valid::Capabilities::CUBE_ARRAY_TEXTURES;
                    let refused = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), plain)
                        .validate(&parsed)
                        .is_err();
                    assert!(refused, "{} in half validated without shader_f16", program.name());
                }
            }
        }
        // An error in the half type's file is found in it, in the precision whose program has it.
        let mut sources = ShaderSources::compiled_in();
        sources.set(ShaderFile::PrecisionHalf, half_type.replace("alias h16 = f16;", "alias h16 = f16"));
        match super::validate(Program::Post, &sources) {
            Err(ShaderError::Invalid { file, .. }) => assert_eq!(file, ShaderFile::PrecisionHalf),
            other => panic!("expected an error in precision_half.wgsl, got {other:?}"),
        }
        assert!(
            validate_at(Program::Post, &sources, Precision::Full).is_ok(),
            "the full program has no half file"
        );
        assert!(sources.differs(&ShaderSources::compiled_in(), Program::AnimeCharacter));
        assert!(!sources.differs(&ShaderSources::compiled_in(), Program::Sky));
    }

    /// M6 P7: a device without `shader_f16` takes every arm as off, so every program it builds is the one built in
    /// full, byte for byte, and no half program is ever assembled for it.
    #[test]
    fn a_device_without_half_floats_builds_every_program_in_full() {
        use crate::HalfPrecision;
        let sources = ShaderSources::compiled_in();
        for arm in HalfPrecision::ALL {
            let taken = arm.on(false);
            assert_eq!(taken, HalfPrecision::Off, "{arm:?}");
            assert!(!taken.character() && !taken.upscaler());
            for (program, half) in
                [(Program::AnimeCharacter, taken.character()), (Program::Post, taken.upscaler())]
            {
                let built = sources.program_at(program, Precision::of(half));
                assert_eq!(built, sources.program(program), "{arm:?}: {}", program.name());
                assert!(!built.contains("enable f16"), "{arm:?}: {}", program.name());
            }
            // A device with them takes the arm as asked.
            assert_eq!(arm.on(true), arm);
        }
        assert_eq!(
            HalfPrecision::ALL.map(|arm| (arm.upscaler(), arm.character())),
            [(false, false), (true, false), (false, true), (true, true)]
        );
    }

    #[test]
    fn errors_name_the_file_and_line_they_are_in() {
        let compiled_in = ShaderSources::compiled_in();
        let at = |file: ShaderFile, after: &str, inserted: &str| {
            let mut sources = compiled_in.clone();
            let text = file.compiled_in();
            let end = text.find(after).expect("present") + after.len();
            sources.set(file, format!("{}\n{inserted}{}", &text[..end], &text[end..]));
            let line = text[..end].matches('\n').count() as u32 + 2;
            (sources, line)
        };
        // A parse error in the last file of a program, and one in the first file of another.
        let anchor = concat!(
            "fn fs_anime_character(in: CharacterVaryings, @builtin(front_facing) front: bool)",
            " -> @location(0) vec4<f32> {",
        );
        let (sources, line) = at(ShaderFile::AnimeCharacter, anchor, "    let broken = ;");
        assert!(sources.differs(&compiled_in, Program::AnimeCharacter));
        assert!(!sources.differs(&compiled_in, Program::Outline));
        validate_at(Program::Outline, &sources, Precision::Full).expect("outlines use only shared helpers");
        assert!(!sources.differs(&compiled_in, Program::Sky));
        match validate_sources(Program::AnimeCharacter, &sources) {
            ShaderError::Invalid { file, line: found, column, .. } => {
                assert_eq!((file, found, column), (ShaderFile::AnimeCharacter, line, 18));
            }
            other => panic!("{other}"),
        }
        let (sources, line) =
            at(ShaderFile::Normals, "fn oct_decode(e: vec2<f32>) -> vec3<f32> {", "    let bad = ;");
        for program in [Program::Prepass, Program::Skinning] {
            assert!(sources.differs(&compiled_in, program));
            match validate_sources(program, &sources) {
                ShaderError::Invalid { file, line: found, .. } => {
                    assert_eq!((file, found), (ShaderFile::Normals, line))
                }
                other => panic!("{other}"),
            }
        }
        let (sources, line) = at(ShaderFile::Frame, "struct FrameUniforms {", "    broken,");
        match validate_sources(Program::Sky, &sources) {
            ShaderError::Invalid { file, line: found, .. } => {
                assert_eq!((file, found), (ShaderFile::Frame, line))
            }
            other => panic!("{other}"),
        }
    }

    fn validate_sources(program: Program, sources: &ShaderSources) -> ShaderError {
        super::validate(program, sources).expect_err("a broken source")
    }

    /// Whether `body` changes the variable `name`, other than reading it.
    fn assigns(body: &str, name: &str) -> bool {
        let is_word = |c: char| c.is_alphanumeric() || c == '_';
        body.match_indices(name).any(|(at, _)| {
            let after = body[at + name.len()..].trim_start();
            !body[..at].ends_with(is_word)
                && !after.starts_with(is_word)
                && ["=", "+=", "-=", "*=", "/=", "<<=", ">>=", "++", "--"]
                    .iter()
                    .any(|operator| after.starts_with(operator) && !after.starts_with("=="))
        })
    }

    /// [`module`] turns off wgpu's loop bound on the compiled-in files, which asks that none of
    /// them can loop forever. So every `for` must move one counter toward its bound, in its header
    /// alone, and any other loop is listed here with why it ends.
    #[test]
    fn every_loop_ends() {
        // `cs_skinning`'s binary search for a workgroup's job: `high - low` halves each time.
        const OTHER_LOOPS: [(ShaderFile, usize); 1] = [(ShaderFile::Skinning, 1)];
        for file in ShaderFile::ALL {
            let name = file.file_name();
            let code: String = file
                .compiled_in()
                .lines()
                .map(|line| line.split("//").next().unwrap_or_default())
                .collect::<Vec<_>>()
                .join("\n");
            let others = OTHER_LOOPS.iter().find(|(other, _)| *other == file).map_or(0, |(_, count)| *count);
            assert_eq!(code.matches("loop {").count(), others, "{name}'s other loops");
            assert!(!code.contains("while "), "{name} has a `while` loop");
            for (at, _) in code.match_indices("for (") {
                let header = &code[at + "for (".len()..];
                let end = header.find(") {").expect("a `for` header ends in `) {`");
                let clauses: Vec<&str> = header[..end].split(';').map(str::trim).collect();
                let [init, condition, update] = clauses[..] else {
                    panic!("{name}: `for ({})`", &header[..end]);
                };
                let counter = init
                    .strip_prefix("var ")
                    .and_then(|init| init.split(' ').next())
                    .unwrap_or_else(|| panic!("{name}: `{init}` declares no counter"));
                let upward =
                    update == format!("{counter}++") || update.starts_with(&format!("{counter} += "));
                let downward = update == format!("{counter} >>= 1u");
                // `<=` never ends at the type's largest value, so its bound must be a small literal.
                let inclusive = condition.strip_prefix(&format!("{counter} <= "));
                let small =
                    inclusive.is_none_or(|bound| bound.trim_end_matches(['u', 'i']).parse::<i16>().is_ok());
                let bounded = (upward && small && condition.starts_with(&format!("{counter} <")))
                    || (downward && condition.starts_with(&format!("{counter} > 0u")));
                assert!(bounded, "{name}: `for ({init}; {condition}; {update})` may not end");
                // The body runs to the brace that closes the one the header opens.
                let body = &header[end + ") {".len()..];
                let mut depth = 1;
                let close = body
                    .find(|c| {
                        depth += match c {
                            '{' => 1,
                            '}' => -1,
                            _ => 0,
                        };
                        depth == 0
                    })
                    .expect("a body ends");
                assert!(
                    !assigns(&body[..close], counter),
                    "{name}: the body of `for ({init}; ...)` moves its counter"
                );
            }
        }
    }

    fn shipped_modules() -> impl Iterator<Item = (Program, naga::Module)> {
        rules::shipped().map(|shipped| (shipped.program, shipped.checked.module))
    }

    /// A matrix a function takes is read from memory, built or returned right where it is passed: `instances[i].m`,
    /// never `instance.m` of a loaded `instance`, nor the caller's own matrix parameter handed on. Qualcomm's compiler
    /// on the Adreno 640 (Android 12, driver of October 2021) follows a null pointer on either, inside
    /// `vkCreateGraphicsPipelines`, which takes the whole app down. A struct that holds matrices is another matter: see
    /// [`structs_out_of_lists_are_copied_before_a_call`].
    #[test]
    fn matrix_arguments_come_from_memory() {
        for (program, module) in shipped_modules() {
            let refused = refused_matrix_arguments(&module);
            assert!(refused.is_empty(), "{} passes on matrices: {refused:?}", program.name());
        }
        let refused = |body: &str| {
            let source = format!(
                "struct Held {{ m: mat4x4<f32> }}
                @group(0) @binding(0) var<storage, read> held: array<Held>;
                fn used(m: mat4x4<f32>, v: vec4<f32>) -> vec4<f32> {{ return m * v; }}
                fn whole(h: Held, v: vec4<f32>) -> vec4<f32> {{ return h.m * v; }}
                {body}"
            );
            refused_matrix_arguments(&naga::front::wgsl::parse_str(&source).unwrap()).len()
        };
        let entry =
            |statements: &str| refused(&format!("@compute @workgroup_size(1) fn cs() {{ {statements} }}"));
        assert_eq!(entry("_ = used(held[1].m, vec4<f32>(1.0));"), 0);
        assert_eq!(entry("let m = held[1].m; _ = used(m, vec4<f32>(1.0));"), 0);
        assert_eq!(entry("let h = held[1]; _ = whole(h, vec4<f32>(1.0));"), 0);
        assert_eq!(entry("let h = held[1]; _ = used(h.m, vec4<f32>(1.0));"), 1);
        assert_eq!(
            entry("loop { if held[1].m[0].x > 0.0 { let m = held[1]; _ = used(m.m, m.m[0]); } break; }"),
            1
        );
        assert_eq!(refused("fn on(m: mat4x4<f32>) -> vec4<f32> { return used(m, m[0]); }"), 1);
        assert_eq!(refused("fn on(h: Held) -> vec4<f32> { return used(h.m, h.m[0]); }"), 1);
        assert_eq!(refused("fn on(h: Held) -> vec4<f32> { return whole(h, h.m[0]); }"), 0);
    }

    /// A component chosen at run time is read from a plain vector: neither straight out of a uniform buffer (`let v =
    /// u.a[i]; v[c]`, not `u.a[i][c]`), nor from one whose swizzle moves components held in a `let` (`var v = w.wzxy;`,
    /// which `v[c]` then reads in memory). The same driver reads both wrong and reports nothing. From an array in a
    /// uniform it gives `.x` whichever component is asked for, so a storm's clouds cast no shadow on the ground. From a
    /// swizzled vector it gives the component before the swizzle, so GTAO's upsampling weighed each of its four texels
    /// by another's place. It reads a uniform vector outside an array right; the test refuses that too, to keep the rule
    /// simple.
    #[test]
    fn components_chosen_at_run_time_come_from_plain_vectors() {
        for (program, module) in shipped_modules() {
            let refused = refused_components(&module);
            assert!(refused.is_empty(), "{} chooses components in: {refused:?}", program.name());
        }
        let refused = |read: &str| {
            let source = format!(
                "struct Held {{ one: vec4<f32>, many: array<vec4<f32>, 8>, turn: mat4x4<f32> }}
                @group(0) @binding(0) var<uniform> held: Held;
                @group(0) @binding(1) var<storage, read> kept: Held;
                fn chosen(i: u32, c: u32) -> f32 {{ {read} }}"
            );
            let module = naga::front::wgsl::parse_str(&source).unwrap();
            refused_components(&module).len()
        };
        assert_eq!(refused("let four = held.many[i]; return four[c];"), 0);
        assert_eq!(refused("return held.many[i].y;"), 0);
        assert_eq!(refused("return kept.many[i][c];"), 0);
        assert_eq!(refused("return held.many[i][c];"), 1);
        assert_eq!(refused("return held.many[2][c];"), 1);
        assert_eq!(refused("return held.one[c];"), 1);
        assert_eq!(refused("return held.turn[2][c];"), 1);
        assert_eq!(refused("return held.turn[i][c];"), 1);
        assert_eq!(refused("return held.turn[i].y;"), 0);
        assert_eq!(refused("let four = kept.one; return four[c];"), 0);
        assert_eq!(refused("var four = kept.one.wzxy; return four[c];"), 0);
        assert_eq!(refused("let four = kept.one.wzxy; return four.y;"), 0);
        assert_eq!(refused("let three = kept.one.rgb; return three[c % 3u];"), 0);
        assert_eq!(refused("let four = kept.one.wzxy; return four[c];"), 1);
        assert_eq!(refused("return kept.one.wzxy.xyz[c % 3u];"), 1);
        assert_eq!(
            refused("var sum = 0.0; for (var k = 0u; k < 2u; k++) { sum += kept.one.wz[k]; } return sum;"),
            1
        );
    }

    /// A struct chosen at run time out of a buffer's list goes to a function through a `var` (`var light =
    /// lights[index]; light_cone(light, …)`), never as it was read (`let light = …`, nor `lights[index]` in the call);
    /// and a function that looks one up returns it through a `var` too. The same driver hands some calls garbage
    /// otherwise, and which ones follows from nothing in the source: most came out right, but every plant a wind volume
    /// reached vanished, a far mesh particle shrank to nothing, and banded effects lost their light. So the rule holds
    /// for all of them. It does not look inside a struct built around one.
    #[test]
    fn structs_out_of_lists_are_copied_before_a_call() {
        for (program, module) in shipped_modules() {
            let refused = refused_struct_arguments(&module);
            assert!(refused.is_empty(), "{} passes on structs out of lists: {refused:?}", program.name());
        }
        let refused = |body: &str| {
            let source = format!(
                "struct Held {{ one: vec4<f32>, two: vec4<f32> }}
                struct List {{ lone: Held, held: array<Held, 4> }}
                @group(0) @binding(0) var<uniform> list: List;
                struct Pair {{ first: Held, second: Held }}
                @group(0) @binding(1) var<storage, read> kept: array<Held>;
                @group(0) @binding(2) var<storage, read> pairs: array<Pair>;
                fn used(h: Held) -> vec4<f32> {{ return h.one + h.two; }}
                fn chosen(i: u32) -> vec4<f32> {{ {body} }}"
            );
            refused_struct_arguments(&naga::front::wgsl::parse_str(&source).unwrap()).len()
        };
        assert_eq!(refused("var held = kept[i]; return used(held);"), 0);
        assert_eq!(refused("return used(list.lone);"), 0);
        assert_eq!(refused("return used(Held(kept[i].one, kept[i].two));"), 0);
        assert_eq!(refused("return used(kept[i]);"), 1);
        assert_eq!(refused("return used(list.held[i]);"), 1);
        assert_eq!(refused("let held = kept[i]; return held.one + used(held);"), 1);
        assert_eq!(
            refused("if i > 1u { let held = list.held[i]; return used(held); } return vec4<f32>();"),
            1
        );
        assert_eq!(refused("let all = list.held; return used(all[i]);"), 1);
        assert_eq!(
            refused("return used(found(i)); } fn found(i: u32) -> Held { var h = kept[i]; return h;"),
            0
        );
        assert_eq!(refused("return used(found(i)); } fn found(i: u32) -> Held { return kept[i];"), 1);
        assert_eq!(refused("let pair = pairs[i]; return used(pair.first);"), 1);
    }

    /// The function of each read [`components_chosen_at_run_time_come_from_plain_vectors`] refuses.
    fn refused_components(module: &naga::Module) -> Vec<String> {
        use naga::{AddressSpace, Expression, TypeInner};
        let functions = module.functions.iter().map(|(_, function)| (function.name.as_deref(), function));
        let entries = module.entry_points.iter().map(|entry| (Some(entry.name.as_str()), &entry.function));
        let mut refused = Vec::new();
        for (name, function) in functions.chain(entries) {
            // Whether an expression is a vector in a uniform, reached from its variable through members and elements.
            let reached = |mut at: naga::Handle<Expression>| {
                let mut steps = Vec::new();
                let mut ty = loop {
                    match function.expressions[at] {
                        Expression::Access { base, .. } => {
                            steps.push(None);
                            at = base;
                        }
                        Expression::AccessIndex { base, index } => {
                            steps.push(Some(index));
                            at = base;
                        }
                        Expression::GlobalVariable(global) => {
                            let global = &module.global_variables[global];
                            if global.space != AddressSpace::Uniform {
                                return None;
                            }
                            break global.ty;
                        }
                        _ => return None,
                    }
                };
                while let Some(step) = steps.pop() {
                    ty = match module.types[ty].inner {
                        TypeInner::Struct { ref members, .. } => members[step? as usize].ty,
                        TypeInner::Array { base, .. } => base,
                        // A column, unless the read stops at the matrix itself.
                        TypeInner::Matrix { .. } => return Some(steps.is_empty()),
                        _ => return None,
                    };
                }
                Some(matches!(module.types[ty].inner, TypeInner::Vector { .. }))
            };
            // `.xyz` keeps every component's place, so it is read right.
            let reordered = |mut base| {
                while let Expression::Swizzle { size, vector, pattern } = function.expressions[base] {
                    if (0..size as usize).any(|at| pattern[at] as usize != at) {
                        return true;
                    }
                    base = vector;
                }
                false
            };
            for (_, expression) in function.expressions.iter() {
                if let Expression::Access { base, .. } = *expression
                    && (reached(base) == Some(true) || reordered(base))
                {
                    refused.push(name.unwrap_or("?").to_owned());
                }
            }
        }
        refused
    }

    /// Of each call in `module`, `caller -> callee` where `refused` says no to one of its arguments: given the caller,
    /// the argument and the parameter's type.
    fn refused_arguments(
        module: &naga::Module,
        refused: impl Fn(&naga::Function, naga::Handle<naga::Expression>, &naga::TypeInner) -> bool,
    ) -> Vec<String> {
        use naga::{Expression, Statement};
        fn calls<'a>(
            block: &'a naga::Block,
            found: &mut Vec<(naga::Handle<naga::Function>, &'a [naga::Handle<Expression>])>,
        ) {
            for statement in block {
                match statement {
                    Statement::Call { function, arguments, .. } => found.push((*function, arguments)),
                    Statement::Block(block) => calls(block, found),
                    Statement::If { accept, reject, .. } => {
                        [accept, reject].into_iter().for_each(|block| calls(block, found))
                    }
                    Statement::Switch { cases, .. } => cases.iter().for_each(|case| calls(&case.body, found)),
                    Statement::Loop { body, continuing, .. } => {
                        [body, continuing].into_iter().for_each(|block| calls(block, found));
                    }
                    _ => {}
                }
            }
        }
        let functions = module.functions.iter().map(|(_, function)| (function.name.as_deref(), function));
        let entries = module.entry_points.iter().map(|entry| (Some(entry.name.as_str()), &entry.function));
        let mut names = Vec::new();
        for (name, caller) in functions.chain(entries) {
            let mut found = Vec::new();
            calls(&caller.body, &mut found);
            for (callee, arguments) in found {
                let callee = &module.functions[callee];
                for (parameter, &argument) in callee.arguments.iter().zip(arguments) {
                    if refused(caller, argument, &module.types[parameter.ty].inner) {
                        names.push(format!(
                            "{} -> {}",
                            name.unwrap_or("?"),
                            callee.name.as_deref().unwrap_or("?")
                        ));
                    }
                }
            }
        }
        names
    }

    /// `caller -> callee` of each matrix argument [`matrix_arguments_come_from_memory`] refuses.
    fn refused_matrix_arguments(module: &naga::Module) -> Vec<String> {
        use naga::{Expression, TypeInner};
        refused_arguments(module, |caller, argument, ty| {
            // A member read through a pointer arrives as the `Load` of it.
            matches!(ty, TypeInner::Matrix { .. })
                && matches!(
                    caller.expressions[argument],
                    Expression::FunctionArgument(_)
                        | Expression::Access { .. }
                        | Expression::AccessIndex { .. }
                )
        })
    }

    /// Whether `value`, read in `function`, is a struct or a part of one as it lies in a buffer's list, at a place
    /// chosen at run time.
    fn out_of_a_list(function: &naga::Function, mut value: naga::Handle<naga::Expression>) -> bool {
        use naga::Expression;
        let mut chosen = false;
        loop {
            value = match function.expressions[value] {
                Expression::Access { base, .. } => {
                    chosen = true;
                    base
                }
                Expression::AccessIndex { base, .. } => base,
                Expression::Load { pointer } => pointer,
                Expression::GlobalVariable(_) => return chosen,
                _ => return false,
            };
        }
    }

    /// `caller -> callee` of each struct argument [`structs_out_of_lists_are_copied_before_a_call`] refuses, and the
    /// name of each function that returns one.
    fn refused_struct_arguments(module: &naga::Module) -> Vec<String> {
        use naga::{Statement, TypeInner};
        fn returned(block: &naga::Block, found: &mut Vec<naga::Handle<naga::Expression>>) {
            for statement in block {
                match statement {
                    Statement::Return { value: Some(value) } => found.push(*value),
                    Statement::Block(block) => returned(block, found),
                    Statement::If { accept, reject, .. } => {
                        [accept, reject].into_iter().for_each(|block| returned(block, found))
                    }
                    Statement::Switch { cases, .. } => {
                        cases.iter().for_each(|case| returned(&case.body, found))
                    }
                    Statement::Loop { body, continuing, .. } => {
                        [body, continuing].into_iter().for_each(|block| returned(block, found));
                    }
                    _ => {}
                }
            }
        }
        let mut refused = refused_arguments(module, |caller, argument, ty| {
            matches!(ty, TypeInner::Struct { .. }) && out_of_a_list(caller, argument)
        });
        for (_, function) in module.functions.iter() {
            let is_struct = |result: &naga::FunctionResult| {
                matches!(module.types[result.ty].inner, TypeInner::Struct { .. })
            };
            let mut found = Vec::new();
            if function.result.as_ref().is_some_and(is_struct) {
                returned(&function.body, &mut found);
            }
            if found.into_iter().any(|value| out_of_a_list(function, value)) {
                refused.push(function.name.clone().unwrap_or_default());
            }
        }
        refused
    }

    /// Check the complete interface, including entries inherited from shared files. A new entry needs a
    /// place in the inventory too, so the check cannot silently lose coverage as pipelines are added.
    fn check_entries(program: Program, module: &naga::Module, required: &[&str]) -> Result<(), String> {
        for &name in required {
            let stage = match &name[..2] {
                "vs" => naga::ShaderStage::Vertex,
                "fs" => naga::ShaderStage::Fragment,
                "cs" => naga::ShaderStage::Compute,
                _ => panic!("unknown stage of {name}"),
            };
            if !module.entry_points.iter().any(|ep| ep.stage == stage && ep.name == name) {
                return Err(format!("{} has no {stage:?} entry {name}", program.name()));
            }
        }
        for ep in &module.entry_points {
            if !required.contains(&ep.name.as_str()) {
                return Err(format!("{} has an unlisted {:?} entry {}", program.name(), ep.stage, ep.name));
            }
        }
        Ok(())
    }

    #[test]
    fn every_pass_parses_and_validates() {
        assert_eq!(PASSES.map(|(program, _)| program), Program::ALL);
        for read in [ProbeRead::Faces, ProbeRead::CubeArray] {
            let sources = ShaderSources::compiled_in().reading(read);
            for (program, entries) in PASSES {
                for precision in [Precision::Full, Precision::Half] {
                    if precision == Precision::Half && !Program::HALF.contains(&program) {
                        continue;
                    }
                    let module = validate_at(program, &sources, precision).unwrap();
                    check_entries(program, &module, entries).unwrap();
                    if program.opaque_entry().is_some() {
                        let mut metal = sources.clone();
                        metal.barycentrics = true;
                        let module = validate_at(program, &metal, precision).unwrap();
                        let extra: &[&str] = match program {
                            Program::Terrain => &["fs_opaque", "fs_opaque_debug"],
                            _ => &["fs_opaque"],
                        };
                        check_entries(program, &module, &[entries, extra].concat()).unwrap();
                    }
                }
            }
        }
    }

    #[test]
    fn a_valid_rename_still_breaks_the_pipeline_interface() {
        for (program, file, name, stage) in [
            (
                Program::ScreenReflections,
                ShaderFile::ScreenReflections,
                "cs_screen_reflections_counted",
                "Compute",
            ),
            (Program::Ui, ShaderFile::Ui, "vs_held", "Vertex"),
            (Program::Post, ShaderFile::Focus, "fs_focus_gather", "Fragment"),
        ] {
            let mut sources = ShaderSources::compiled_in();
            sources.set(file, file.compiled_in().replace(name, "renamed_entry"));
            let module = super::validate(program, &sources).unwrap();
            let (_, entries) = PASSES.into_iter().find(|(p, _)| *p == program).unwrap();
            assert_eq!(
                check_entries(program, &module, entries),
                Err(format!("{} has no {stage} entry {name}", program.name()))
            );
        }
    }

    /// What naga's parse and validation of a program may take of the stack. wgpu runs both on the thread that
    /// creates the module, which at boot is the app's: iOS's main thread or Android's SDL thread, 1 MiB each,
    /// with the app's start above it (held small by the size tests of `Stage`, `Renderer` and `Scene`). naga
    /// recurses as an expression nests, and on an M5 the post program took 24 KiB, the same at v0.2.0.
    const PARSE_STACK: usize = 128 * 1024;

    /// Every program, as each device reads reflection probes, parses and validates on a thread of
    /// [`PARSE_STACK`], and the sky's and post's every variant specializes there: a shader that nests deeper than
    /// this allows overflows that thread, which aborts this test binary ("thread 'shader parse' has overflowed its
    /// stack"). The backend's writer (SPIR-V on Android, MSL on Apple) runs there too, but which one a host has
    /// depends on wgpu's backends for its platform, so it isn't held here.
    #[test]
    fn every_program_parses_within_its_share_of_a_phone_thread() {
        let parse = std::thread::Builder::new().name("shader parse".to_owned()).stack_size(PARSE_STACK);
        let parsed = parse
            .spawn(|| {
                for read in [ProbeRead::Faces, ProbeRead::CubeArray] {
                    let sources = ShaderSources::compiled_in().reading(read);
                    let capabilities = match read {
                        ProbeRead::Faces => naga::valid::Capabilities::empty(),
                        ProbeRead::CubeArray => naga::valid::Capabilities::CUBE_ARRAY_TEXTURES,
                    };
                    for program in Program::ALL {
                        match super::validate(program, &sources) {
                            Ok(module) => specialize(program, &module, capabilities),
                            Err(error) => panic!("{} reading probes as {read:?}: {error}", program.name()),
                        }
                    }
                    // The programs built in half (M6 P7), with `shader_f16`.
                    for program in Program::HALF {
                        match validate_at(program, &sources, Precision::Half) {
                            Ok(module) => {
                                let half = capabilities | naga::valid::Capabilities::SHADER_FLOAT16;
                                specialize(program, &module, half);
                            }
                            Err(error) => {
                                panic!("{} in half reading probes as {read:?}: {error}", program.name())
                            }
                        }
                    }
                }
            })
            .expect("the thread starts")
            .join();
        assert!(parsed.is_ok(), "a program didn't validate");
    }

    /// The stateless include (M6 N8a) validates alone, as N8b's draw and W6's weather include it: with a compute
    /// entry point evaluating a particle, it validates with no optional capability, its structs are the size of
    /// `sapphire_look`'s, and its constants are the CPU's.
    #[test]
    fn the_stateless_include_validates_alone() {
        use sapphire_look::vfx::stateless::{
            MAX_STATELESS_SLOTS, STATELESS_CYCLES, STATELESS_NEVER, StatelessEmitter, StatelessInstance,
        };
        let include = ShaderFile::ProceduralParticles.compiled_in();
        let source = format!(
            "{include}
@group(0) @binding(0) var<storage, read> emitters: array<StatelessEmitter>;
@group(0) @binding(1) var<storage, read> instances: array<StatelessInstance>;
@group(0) @binding(2) var<storage, read_write> results: array<vec4<f32>>;
@compute @workgroup_size(1)
fn cs_particle(@builtin(global_invocation_id) id: vec3<u32>) {{
    let particle = stateless_particle(emitters[0], instances[0], id.x);
    let wrapped = particles_wrap(particle.position, vec3<f32>(0.0), vec3<f32>(1.0));
    results[id.x] = vec4<f32>(wrapped, f32(particle.alive));
}}
"
        );
        let module = naga::front::wgsl::parse_str(&source).unwrap_or_else(|error| {
            panic!("{}", error.emit_to_string_with_path(&source, "procedural_particles.wgsl"))
        });
        naga::valid::Validator::new(naga::valid::ValidationFlags::all(), naga::valid::Capabilities::empty())
            .validate(&module)
            .unwrap_or_else(|error| panic!("{}", error.emit_to_string(&source)));
        // Naga accepts arrays passed by value, but the Android emulator's host GPU
        // compiler rejects those calls when the arguments come from the emitter.
        for (_, function) in module.functions.iter() {
            for argument in &function.arguments {
                assert!(
                    !matches!(module.types[argument.ty].inner, naga::TypeInner::Array { .. }),
                    "{:?} takes an array by value",
                    function.name
                );
            }
        }
        let mut layouter = naga::proc::Layouter::default();
        layouter.update(module.to_ctx()).expect("layout");
        for (name, rust_size) in [
            ("StatelessEmitter", size_of::<StatelessEmitter>()),
            ("StatelessInstance", size_of::<StatelessInstance>()),
        ] {
            let (handle, _) = module
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            assert_eq!(layouter[handle].size as usize, rust_size, "{name}: WGSL vs Rust size");
        }
        assert!(include.contains(&format!("const MAX_STATELESS_SLOTS: u32 = {MAX_STATELESS_SLOTS}u;")));
        assert!(include.contains(&format!("const STATELESS_CYCLES: f32 = {STATELESS_CYCLES}.0;")));
        assert_eq!(STATELESS_NEVER, 1e30);
        assert!(include.contains("const STATELESS_NEVER: f32 = 1e30;"));
    }

    /// The shader type a vertex attribute of `format` arrives as.
    fn shader_input_type(format: wgpu::VertexFormat) -> naga::TypeInner {
        use naga::{Scalar, TypeInner, VectorSize};
        let float = |size| TypeInner::Vector { size, scalar: Scalar::F32 };
        match format {
            wgpu::VertexFormat::Float32x2 | wgpu::VertexFormat::Snorm16x2 | wgpu::VertexFormat::Unorm16x2 => {
                float(VectorSize::Bi)
            }
            wgpu::VertexFormat::Float32x3 => float(VectorSize::Tri),
            wgpu::VertexFormat::Float32x4 | wgpu::VertexFormat::Unorm8x4 | wgpu::VertexFormat::Unorm16x4 => {
                float(VectorSize::Quad)
            }
            wgpu::VertexFormat::Uint32 => TypeInner::Scalar(Scalar::U32),
            other => panic!("add {other:?} to shader_input_type"),
        }
    }

    /// Whether a shader input of type `shader` can take an attribute of type `attribute`: the
    /// same scalar, and at least as many components, since the vertex fetch fills missing ones
    /// with (0, 0, 0, 1).
    fn accepts(shader: &naga::TypeInner, attribute: &naga::TypeInner) -> bool {
        use naga::TypeInner;
        match (shader, attribute) {
            (TypeInner::Scalar(a), TypeInner::Scalar(b)) => a == b,
            (TypeInner::Vector { size: a, scalar: sa }, TypeInner::Vector { size: b, scalar: sb }) => {
                sa == sb && (*a as u8) >= (*b as u8)
            }
            _ => false,
        }
    }

    /// Collects `@location` inputs, looking through struct arguments.
    fn collect_locations(
        module: &naga::Module,
        ty: naga::Handle<naga::Type>,
        binding: Option<&naga::Binding>,
        out: &mut BTreeMap<u32, naga::TypeInner>,
    ) {
        match (binding, &module.types[ty].inner) {
            (Some(naga::Binding::Location { location, .. }), inner) => {
                out.insert(*location, inner.clone());
            }
            (None, naga::TypeInner::Struct { members, .. }) => {
                for member in members {
                    collect_locations(module, member.ty, member.binding.as_ref(), out);
                }
            }
            _ => {}
        }
    }

    #[test]
    fn vertex_inputs_match_rust_vertex_layouts() {
        let mut modules = std::collections::HashMap::new();
        for format in PositionFormat::ALL {
            for (program, vertex_entry, pass) in MESH_ENTRY_POINTS {
                let attributes: BTreeMap<u32, naga::TypeInner> = pass
                    .buffers(format)
                    .iter()
                    .flatten()
                    .flat_map(|buffer| buffer.attributes)
                    .map(|attribute| (attribute.shader_location, shader_input_type(attribute.format)))
                    .collect();
                let module = modules.entry(program).or_insert_with(|| validate(program));
                let entry_point =
                    module.entry_points.iter().find(|ep| ep.name == vertex_entry).expect("entry point");
                let mut inputs = BTreeMap::new();
                for argument in &entry_point.function.arguments {
                    collect_locations(module, argument.ty, argument.binding.as_ref(), &mut inputs);
                }
                for (location, shader) in &inputs {
                    let attribute = attributes.get(location).unwrap_or_else(|| {
                        panic!("{vertex_entry} location {location} has no vertex attribute ({format:?})")
                    });
                    assert!(
                        accepts(shader, attribute),
                        "{vertex_entry} location {location}: {shader:?} can't take {attribute:?} ({format:?})"
                    );
                }
                // The main pass's shaders read every stream they bind, as the hull's prepass and
                // foliage's do; a prepass or caster may bind a stream for one of its attributes
                // (the scene prepass ignores outline normals, foliage's casters vertex colors).
                let exact = [
                    MeshPass::Main,
                    MeshPass::OutlinePrepass,
                    MeshPass::Foliage,
                    MeshPass::FoliagePrepass,
                    MeshPass::Field,
                    MeshPass::FieldPrepass,
                ];
                if exact.contains(&pass) {
                    assert_eq!(
                        inputs.keys().collect::<Vec<_>>(),
                        attributes.keys().collect::<Vec<_>>(),
                        "{vertex_entry} vertex input locations vs pipelines.rs layouts ({format:?})"
                    );
                }
            }
        }
    }

    #[test]
    fn vertex_layouts_match_the_packed_streams() {
        use sapphire_assets::mesh::{VertexFoliage, VertexShading, VertexSurface};

        use crate::gpu_types::DrawData;
        let end = |attributes: &[wgpu::VertexAttribute]| {
            attributes.iter().map(|a| a.offset + a.format.size()).max().unwrap_or(0)
        };
        for format in PositionFormat::ALL {
            assert_eq!(end(position_attributes(format)), format.stride() as u64, "{format:?}");
            assert_eq!(end(previous_position_attributes(format)), format.stride() as u64, "{format:?}");
        }
        assert_eq!(end(&SHADING_ATTRIBUTES), size_of::<VertexShading>() as u64);
        assert_eq!(end(&SURFACE_ATTRIBUTES), size_of::<VertexSurface>() as u64);
        assert_eq!(end(&FOLIAGE_ATTRIBUTES), size_of::<VertexFoliage>() as u64);
        assert_eq!(end(&DRAW_ATTRIBUTES), size_of::<DrawData>() as u64);
        assert_eq!(size_of::<DrawData>(), 48);
    }

    #[test]
    fn rust_structs_match_wgsl_layouts() {
        let expected = [
            (Program::AnimeCharacter, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Terrain, "TerrainDraw", size_of::<crate::terrain::GpuTerrainDraw>()),
            (Program::Terrain, "TerrainParams", size_of::<sapphire_assets::material::TerrainParams>()),
            (Program::Terrain, "TerrainUniforms", size_of::<crate::terrain::GpuTerrain>()),
            (Program::AnimeCharacter, "FogUniforms", size_of::<GpuFog>()),
            (Program::AnimeCharacter, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::AnimeCharacter, "InstanceData", size_of::<InstanceData>()),
            (Program::AnimeCharacter, "AnimeCharacterParams", size_of::<AnimeCharacterParams>()),
            (Program::AnimeCharacter, "AnimeCharacterRegion", size_of::<AnimeCharacterRegion>()),
            (Program::Sky, "EnvironmentParams", size_of::<EnvironmentParams>()),
            (Program::Sky, "FoliageParams", size_of::<FoliageParams>()),
            (Program::Sky, "SkyParams", size_of::<SkyParams>()),
            (Program::Sky, "FogCardParams", size_of::<FogCardParams>()),
            (Program::Sky, "SkyUniforms", size_of::<crate::sky::SkyUniforms>()),
            (Program::Sky, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Sky, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Post, "PostUniforms", size_of::<PostUniforms>()),
            (Program::Post, "UpscaleUniforms", size_of::<crate::post::UpscaleUniforms>()),
            (Program::Post, "ShaftUniforms", size_of::<crate::post::ShaftUniforms>()),
            (Program::Post, "AdaptationUniforms", size_of::<crate::post::AdaptationUniforms>()),
            (Program::Post, "AdaptationState", size_of::<crate::post::AdaptationState>()),
            (Program::Post, "FlareUniforms", size_of::<crate::post::FlareUniforms>()),
            (Program::Post, "FlareState", size_of::<crate::post::FlareState>()),
            (Program::AnimeCharacter, "LocalLight", size_of::<GpuLight>()),
            (Program::AnimeCharacter, "CharacterData", size_of::<GpuCharacter>()),
            (Program::AnimeCharacter, "CharacterRig", size_of::<GpuRig>()),
            (Program::AnimeCharacter, "CharacterFace", size_of::<GpuFace>()),
            (Program::AnimeCharacter, "CharacterShadow", size_of::<GpuCharacterShadow>()),
            (Program::AnimeCharacter, "CharacterReceived", size_of::<GpuReceived>()),
            (Program::AnimeCharacter, "CharacterFade", size_of::<GpuCharacterFade>()),
            (Program::AnimeCharacter, "CharacterDrive", size_of::<GpuCharacterDrive>()),
            (Program::AnimeCharacter, "CharacterBind", size_of::<GpuCharacterBind>()),
            (Program::AnimeCharacter, "CharacterStyle", size_of::<GpuCharacterStyle>()),
            (Program::AnimeCharacter, "CharacterReflection", size_of::<GpuCharacterReflection>()),
            (Program::AnimeCharacter, "ReflectionUniforms", size_of::<ProbeUniforms>()),
            (Program::Environment, "ReflectionUniforms", size_of::<ProbeUniforms>()),
            (Program::Environment, "ReflectionProbe", size_of::<GpuProbe>()),
            (Program::AnimeCharacter, "CharacterLayerRegion", size_of::<CharacterLayerRegion>()),
            (Program::AnimeCharacter, "ShadowUniforms", size_of::<ShadowUniforms>()),
            (Program::AnimeCharacter, "ShadowCascade", size_of::<GpuCascade>()),
            (Program::AnimeCharacter, "CharacterShadowMap", size_of::<GpuCharacterMap>()),
            (Program::AnimeCharacter, "ShadowCapsule", size_of::<GpuCapsule>()),
            (Program::AnimeCharacter, "SpotShadow", size_of::<GpuSpotShadow>()),
            (Program::Shadows, "CharacterData", size_of::<GpuCharacter>()),
            (Program::Shadows, "ShadowUniforms", size_of::<ShadowUniforms>()),
            (Program::Shadows, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Clusters, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Clusters, "ClusterLight", crate::lights::clusters::VIEW_LIGHT_BYTES as usize),
            (Program::Environment, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Environment, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Environment, "InstanceData", size_of::<InstanceData>()),
            (Program::Environment, "EnvironmentParams", size_of::<EnvironmentParams>()),
            (Program::Environment, "LocalLight", size_of::<GpuLight>()),
            (Program::FogCard, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::FogCard, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::FogCard, "InstanceData", size_of::<InstanceData>()),
            (Program::FogCard, "FogCardParams", size_of::<FogCardParams>()),
            (Program::Water, "WaterParams", size_of::<WaterParams>()),
            (Program::Water, "Waves", size_of::<sapphire_look::water::ResolvedWaves>()),
            (Program::Water, "WaterBody", size_of::<crate::water::GpuWaterBody>()),
            (Program::Water, "ReflectionUniforms", size_of::<ProbeUniforms>()),
            (Program::Water, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Water, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Prepass, "InstanceData", size_of::<InstanceData>()),
            (Program::Prepass, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Temporal, "TemporalUniforms", size_of::<TemporalUniforms>()),
            (Program::Foliage, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Foliage, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Foliage, "InstanceData", size_of::<InstanceData>()),
            (Program::Foliage, "FoliageParams", size_of::<FoliageParams>()),
            (Program::Foliage, "FieldDraw", size_of::<crate::foliage_field::FieldDrawBlock>()),
            (Program::Foliage, "LocalLight", size_of::<GpuLight>()),
            (Program::Foliage, "WindState", size_of::<sapphire_look::WindState>()),
            (Program::Foliage, "WindVolume", size_of::<sapphire_look::WindVolumeState>()),
            (Program::Foliage, "WindUniforms", size_of::<WindBuffer>()),
            (Program::Foliage, "TrailBody", size_of::<crate::grass_trail::TrailBody>()),
            (Program::Foliage, "GrassTrailUniforms", size_of::<crate::grass_trail::TrailUniforms>()),
            (Program::AnimeCharacter, "CharacterAmbient", size_of::<GpuCharacterAmbient>()),
            (Program::Environment, "AmbientUniforms", size_of::<AmbientUniforms>()),
            (Program::Environment, "AmbientCapsule", size_of::<GpuAmbientCapsule>()),
            (Program::Ambient, "AmbientUniforms", size_of::<AmbientUniforms>()),
            (Program::Ambient, "CharacterData", size_of::<GpuCharacter>()),
            (Program::Ambient, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Ambient, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Ambient, "RelightUniforms", size_of::<RelightUniforms>()),
            (Program::Ambient, "PrefilterUniforms", size_of::<PrefilterUniforms>()),
            (Program::Ambient, "ComposeUniforms", size_of::<ComposeUniforms>()),
            (Program::Ambient, "GtaoUniforms", size_of::<GtaoUniforms>()),
            (Program::Ambient, "SkyLight", crate::ambient::SKY_LIGHT_BYTES as usize),
            (Program::DebugView, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::DebugView, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::DebugDraw, "DebugDrawUniforms", size_of::<crate::debug_draw::DebugDrawUniforms>()),
            (Program::Vfx, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Vfx, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Vfx, "VfxSprite", size_of::<GpuVfxSprite>()),
            (Program::Vfx, "VfxRibbonPoint", size_of::<GpuVfxRibbonPoint>()),
            (Program::Vfx, "VfxUniforms", size_of::<GpuVfxUniforms>()),
            (Program::VfxMesh, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::VfxMesh, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::VfxMesh, "VfxMesh", size_of::<crate::vfx::mesh::GpuVfxMesh>()),
            (Program::VfxMesh, "VfxMeshUniforms", size_of::<crate::vfx::mesh::GpuVfxMeshUniforms>()),
            (Program::VfxDecal, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::VfxDecal, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::VfxDecal, "VfxDecal", size_of::<crate::vfx::decal::GpuVfxDecal>()),
            (Program::VfxDecal, "VfxDecalUniforms", size_of::<crate::vfx::decal::GpuVfxDecalUniforms>()),
            (Program::VfxDecal, "VfxStamp", size_of::<crate::vfx::stamp::GpuVfxStamp>()),
            (Program::VfxDistortion, "VfxDistortion", size_of::<crate::vfx::distortion::GpuVfxDistortion>()),
            (
                Program::VfxDistortion,
                "VfxDistortionUniforms",
                size_of::<crate::vfx::distortion::GpuVfxDistortionUniforms>(),
            ),
            (Program::Ui, "UiUniforms", size_of::<crate::ui::UiUniforms>()),
            (Program::Ui, "UiQuad", size_of::<crate::ui::GpuUiQuad>()),
            (Program::Measure, "MeasureUniforms", size_of::<crate::measure::MeasureUniforms>()),
            (Program::Precipitation, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Precipitation, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Precipitation, "WindUniforms", size_of::<WindBuffer>()),
            (Program::Precipitation, "PrecipitationLayer", size_of::<crate::precipitation::GpuLayer>()),
            (
                Program::Precipitation,
                "PrecipitationStreaks",
                crate::precipitation::STREAK_TABLE_BYTES as usize,
            ),
            (Program::VfxStateless, "VfxUniforms", size_of::<GpuVfxUniforms>()),
            (
                Program::VfxStateless,
                "StatelessEmitter",
                size_of::<sapphire_look::vfx::stateless::StatelessEmitter>(),
            ),
            (
                Program::VfxStateless,
                "StatelessInstance",
                size_of::<sapphire_look::vfx::stateless::StatelessInstance>(),
            ),
            (Program::VfxStateless, "StatelessLook", size_of::<crate::vfx::stateless::GpuStatelessLook>()),
            (
                Program::VfxStateless,
                "StatelessUniforms",
                size_of::<crate::vfx::stateless::GpuStatelessUniforms>(),
            ),
            (Program::Beams, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Beams, "ViewUniforms", size_of::<ViewUniforms>()),
            (Program::Beams, "GpuBeam", size_of::<crate::beams::GpuBeam>()),
            (
                Program::ScreenReflections,
                "ScreenReflectionUniforms",
                size_of::<crate::screen_reflections::ScreenReflectionUniforms>(),
            ),
            (Program::Environment, "SnowTrench", crate::trenches::MIN_BYTES as usize),
            (Program::SnowPress, "PressBody", size_of::<crate::grass_trail::TrailBody>()),
            (Program::SnowPress, "SnowPressUniforms", size_of::<crate::snow_press::PressUniforms>()),
            (Program::Froxels, "FrameUniforms", size_of::<FrameUniforms>()),
            (Program::Froxels, "FroxelUniforms", size_of::<crate::froxels::GpuFroxels>()),
        ];
        let mut layouts = std::collections::HashMap::new();
        for (program, name, rust_size) in expected {
            let (module, layouter) = layouts.entry(program).or_insert_with(|| {
                let module = validate(program);
                let mut layouter = naga::proc::Layouter::default();
                layouter.update(module.to_ctx()).expect("layout");
                (module, layouter)
            });
            let (handle, _) = module
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            assert_eq!(layouter[handle].size as usize, rust_size, "{name}: WGSL vs Rust size");
        }
    }

    /// `(field, offset)` for each listed field of a Rust struct.
    macro_rules! offsets {
        ($ty:ty { $($field:ident),+ $(,)? }) => {
            vec![$((stringify!($field), std::mem::offset_of!($ty, $field))),+]
        };
    }

    /// Check the records reached from the actual bindings, including the header and array stride.
    #[test]
    fn uploaded_arrays_match_wgsl_field_by_field() {
        use crate::beams::{DRAWN_ROOM, GpuBeam};
        use crate::foliage_field::FieldInstance;
        use crate::vfx::distortion::GpuVfxSpriteBend;
        use crate::water::{GpuRingEvents, MAX_RING_EVENTS};
        use naga::{ArraySize, Type, TypeInner};

        fn binding<'a>(module: &'a naga::Module, name: &str) -> &'a Type {
            let (_, global) = module
                .global_variables
                .iter()
                .find(|(_, g)| g.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL binding {name}"));
            &module.types[global.ty]
        }

        fn record<'a, T>(ty: &'a Type, name: &str, fields: Vec<(&str, usize)>) -> &'a [naga::StructMember] {
            assert_eq!(ty.name.as_deref(), Some(name));
            let TypeInner::Struct { members, span } = &ty.inner else { panic!("{name} is a struct") };
            assert_eq!(*span as usize, size_of::<T>(), "{name} size");
            let wgsl: Vec<_> = members
                .iter()
                .map(|member| (member.name.as_deref().unwrap_or_default(), member.offset as usize))
                .collect();
            assert_eq!(wgsl, fields, "{name} offsets");
            members
        }

        fn element<'a, T>(module: &'a naga::Module, ty: &Type, count: Option<usize>) -> &'a Type {
            let TypeInner::Array { base, stride, size } = ty.inner else { panic!("expected an array") };
            assert_eq!(stride as usize, size_of::<T>());
            if let Some(n) = count {
                assert!(matches!(size, ArraySize::Constant(len) if len.get() as usize == n));
            } else {
                assert_eq!(size, ArraySize::Dynamic);
            }
            &module.types[base]
        }

        let bends = validate(Program::VfxDistortion);
        record::<GpuVfxSpriteBend>(
            element::<GpuVfxSpriteBend>(&bends, binding(&bends, "vfx_sprite_bends"), None),
            "VfxSpriteBend",
            offsets!(GpuVfxSpriteBend {
                position,
                half_width,
                scroll,
                rotation,
                alpha,
                soft,
                strength,
                flags,
                padding
            }),
        );

        let foliage = validate(Program::Foliage);
        record::<FieldInstance>(
            element::<FieldInstance>(&foliage, binding(&foliage, "field_plants"), None),
            "FieldPlant",
            offsets!(FieldInstance { position, packed }),
        );

        let beams = validate(Program::Beams);
        let list =
            record::<[GpuBeam; DRAWN_ROOM]>(binding(&beams, "beam_list"), "BeamList", vec![("beams", 0)]);
        record::<GpuBeam>(
            element::<GpuBeam>(&beams, &beams.types[list[0].ty], Some(DRAWN_ROOM)),
            "GpuBeam",
            offsets!(GpuBeam { apex, axis, cone, color }),
        );

        let water = validate(Program::Water);
        let rings = record::<GpuRingEvents>(
            binding(&water, "water_ring_events"),
            "WaterRingEvents",
            offsets!(GpuRingEvents { count, reach, events }),
        );
        // RingEvent::gpu packs two vec4s into eight consecutive floats.
        record::<[f32; 8]>(
            element::<[f32; 8]>(&water, &water.types[rings[2].ty], Some(MAX_RING_EVENTS)),
            "WaterRingEvent",
            vec![("place", 0), ("motion", size_of::<[f32; 4]>())],
        );
    }

    /// Material blocks are copied into their buffers byte for byte, so beyond their sizes, every
    /// field must sit where the WGSL struct reads it.
    #[test]
    fn material_blocks_match_wgsl_field_by_field() {
        let blocks = [
            (
                "AnimeCharacterParams",
                offsets!(AnimeCharacterParams {
                    base_color,
                    split,
                    edges,
                    terms,
                    surface,
                    surface_color,
                    modes,
                    swizzles,
                    regions,
                    outline_curve,
                    outline_shape,
                    outline_color,
                    rim,
                    hair_shadow,
                    through_hair,
                    rim_regions,
                    layers,
                    stocking_color,
                    stocking_shape,
                    stocking_sheen,
                    stocking_weave,
                    layer_regions,
                    dissolve,
                    dissolve_edge,
                    control_regions,
                }),
            ),
            (
                "AnimeCharacterRegion",
                offsets!(AnimeCharacterRegion { shade, deep_shade, subsurface, specular, rim, outline }),
            ),
            (
                "CharacterLayerRegion",
                offsets!(CharacterLayerRegion { matcap, surface, emission, see_through }),
            ),
            (
                "EnvironmentParams",
                offsets!(EnvironmentParams {
                    base_color,
                    surface,
                    shaping,
                    terminator,
                    shadow_tint,
                    distance,
                    emission,
                    modes,
                    swizzles,
                }),
            ),
            (
                "FoliageParams",
                offsets!(FoliageParams {
                    base_color,
                    shading,
                    shadow_tint,
                    translucency,
                    gradient_root,
                    gradient_tip,
                    wind,
                    distance,
                    modes,
                    swizzles,
                    tints,
                }),
            ),
            ("SkyParams", offsets!(SkyParams { discs, stars, clouds, cirrus, modes, swizzles })),
            ("FogCardParams", offsets!(FogCardParams { color, fade, scroll, modes, swizzles })),
            (
                "WaterParams",
                offsets!(WaterParams {
                    bed,
                    middle,
                    deep,
                    depths,
                    foam,
                    surface,
                    ripple_sizes,
                    ripple_scroll,
                    sparkles,
                    modes,
                    swizzles,
                    waves,
                    flow,
                }),
            ),
        ];
        let module = validate(Program::AnimeCharacter);
        for (name, rust) in blocks {
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("{name} is a struct") };
            let wgsl: Vec<(&str, usize)> = members
                .iter()
                .map(|member| (member.name.as_deref().unwrap_or_default(), member.offset as usize))
                .collect();
            assert_eq!(wgsl, rust, "{name}: WGSL vs Rust fields");
        }
    }

    /// The per-frame structs are uploaded byte for byte too: every field where the WGSL struct
    /// reads it.
    #[test]
    fn frame_structs_match_wgsl_field_by_field() {
        let structs = [
            (
                "FrameUniforms",
                offsets!(FrameUniforms {
                    sun_direction,
                    sun_radiance,
                    sky_zenith,
                    sky_horizon,
                    sky_ground,
                    time,
                    lights,
                    clusters,
                    day_night,
                    outline_distance,
                    emission_scale,
                    capsule_bins,
                    ambient_sky,
                    ambient_ground,
                    shadow_tint,
                    weather,
                    fog,
                    capsules,
                    fog_volumes,
                    rain,
                    shelter,
                    cover,
                    under_water,
                    caustics,
                }),
            ),
            ("FogUniforms", offsets!(GpuFog { near, far, height, shape, light })),
            ("UnderwaterUniforms", offsets!(GpuUnderwater { color, forward, surface })),
            ("FogVolumes", offsets!(GpuFogVolumes { count, volumes, lifts })),
            ("FogVolumeUniforms", offsets!(GpuFogVolume { center, extents, color, turn })),
            (
                "ViewUniforms",
                offsets!(ViewUniforms {
                    view_from_world,
                    clip_from_view,
                    clip_from_world,
                    world_from_clip,
                    previous_clip_from_world,
                    position,
                    viewport,
                    unjittered_clip_from_world,
                    jitter,
                    dither,
                    lines,
                    fog_volumes,
                    solids,
                }),
            ),
            (
                "InstanceData",
                offsets!(InstanceData {
                    world_from_object,
                    normal_from_object,
                    previous_world_from_object,
                    character,
                    fade,
                    dissolve,
                    unfading,
                }),
            ),
            (
                "CharacterData",
                offsets!(GpuCharacter { rig, face, shadow, ambient, fade, style, drive, reflection }),
            ),
            ("CharacterReflection", offsets!(GpuCharacterReflection { probe, weight, _padding })),
            ("ReflectionUniforms", offsets!(ProbeUniforms { cells_origin, cells, probes })),
            ("ReflectionProbe", offsets!(GpuProbe { box_min, box_max, position })),
            ("CharacterStyle", offsets!(GpuCharacterStyle { shade, camera_rim })),
            ("CharacterAmbient", offsets!(GpuCharacterAmbient { sky, ground, axis, probe })),
            ("CharacterFade", offsets!(GpuCharacterFade { amount })),
            ("CharacterDrive", offsets!(GpuCharacterDrive { levels, flash, binds, weather })),
            (
                "CharacterBind",
                offsets!(GpuCharacterBind { material, uv, weights, base, shade, emission, rim, outline }),
            ),
            ("CharacterRig", offsets!(GpuRig { key_direction, key_radiance, head, gi, skin_tint })),
            ("CharacterFace", offsets!(GpuFace { forward, up, expression, light })),
            ("CharacterShadow", offsets!(GpuCharacterShadow { probe, visibility, received })),
            ("CharacterReceived", offsets!(GpuReceived { casters, weights })),
            (
                "ShadowUniforms",
                offsets!(ShadowUniforms {
                    light_x,
                    light_y,
                    light_z,
                    counts,
                    camera,
                    atlas,
                    cascades,
                    characters,
                    capsules,
                    spots,
                    clouds,
                    deck_window,
                    deck_body,
                    deck_lattice
                }),
            ),
            ("SpotShadow", offsets!(GpuSpotShadow { clip_from_world, tile, lens })),
            ("ShadowCascade", offsets!(GpuCascade { area, depth })),
            ("CharacterShadowMap", offsets!(GpuCharacterMap { area, depth, tile })),
            ("ShadowCapsule", offsets!(GpuCapsule { base, top })),
        ];
        let character = validate(Program::AnimeCharacter);
        let ambient = validate(Program::Ambient);
        let ambient_structs = [
            (
                "AmbientUniforms",
                offsets!(AmbientUniforms {
                    grid_origin,
                    grid_cells,
                    grid_bricks,
                    atlas,
                    atlas_texel,
                    occlusion_size,
                    counts,
                    capsules
                }),
            ),
            ("AmbientCapsule", offsets!(GpuAmbientCapsule { base, top })),
            ("RelightUniforms", offsets!(RelightUniforms { keys, weights, counts, offsets, atlas, slice })),
            ("PrefilterUniforms", offsets!(PrefilterUniforms { mip, faces })),
            ("ComposeUniforms", offsets!(ComposeUniforms { keys, weights, size, scene })),
            ("GtaoUniforms", offsets!(GtaoUniforms { size, params })),
        ];
        // Each quad of the interface's storage buffer.
        let ui = validate(Program::Ui);
        let ui_structs = [(
            "UiQuad",
            offsets!(crate::ui::GpuUiQuad {
                origin,
                axis_x,
                axis_y,
                clip,
                uv,
                color,
                color_end,
                outline_color,
                shape,
                gradient,
                slice,
                flags,
                padding,
                edges,
            }),
        )];
        let modules = structs
            .into_iter()
            .map(|s| (&character, s))
            .chain(ambient_structs.into_iter().map(|s| (&ambient, s)))
            .chain(ui_structs.into_iter().map(|s| (&ui, s)));
        for (module, (name, rust)) in modules {
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("{name} is a struct") };
            let wgsl: Vec<(&str, usize)> = members
                .iter()
                .map(|member| (member.name.as_deref().unwrap_or_default(), member.offset as usize))
                .collect();
            assert_eq!(wgsl, rust, "{name}: WGSL vs Rust fields");
        }
    }

    /// The value of the WGSL `const` called `name`, a `u32` literal.
    fn wgsl_u32(module: &naga::Module, name: &str) -> u32 {
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no WGSL const {name}"));
        match module.global_expressions[constant.init] {
            naga::Expression::Literal(naga::Literal::U32(value)) => value,
            ref other => panic!("{name} is {other:?}, not a u32 literal"),
        }
    }

    #[test]
    fn storm_cell_ceiling_includes_the_highest_billow() {
        let sky = validate(Program::Sky);
        let height = crate::sky::storm::MAX_CELL_HEIGHT;
        assert_eq!(wgsl_f32(&sky, "CELL_MAX_HEIGHT"), height);
        let top = height * (1.0 + 0.5 * wgsl_f32(&sky, "CELL_LIFT"));
        assert!(top > height);
        assert_eq!(wgsl_f32(&sky, "CELL_CEILING"), top);
    }

    /// The sky's optics (M6 V11) stand at the CPU model's angles: `sky.wgsl` keeps them in radians.
    #[test]
    fn wgsl_sky_optics_angles_match_rust() {
        use sapphire_look::{HALO_RING, PRIMARY_BOW, SECONDARY_BOW};
        let sky = validate(Program::Sky);
        for (name, degrees) in
            [("BOW_PRIMARY", PRIMARY_BOW), ("BOW_SECONDARY", SECONDARY_BOW), ("HALO_RADIUS", HALO_RING)]
        {
            let wgsl = wgsl_f32(&sky, name);
            assert!((wgsl - degrees.to_radians()).abs() < 1e-6, "{name}: {wgsl} against {degrees}°");
        }
    }

    /// The ice cracks' integer hash (M6 Z3) is the CPU twin's, constant for constant.
    #[test]
    fn wgsl_ice_crack_hash_matches_rust() {
        let environment = validate(Program::Environment);
        let names = ["ICE_PCG_MULTIPLIER", "ICE_PCG_INCREMENT", "ICE_PCG_OUTPUT"];
        let wgsl = names.map(|name| wgsl_u32(&environment, name));
        assert_eq!(wgsl, crate::ice_surfaces::CRACK_PCG);
    }

    #[test]
    fn wgsl_ui_flags_match_rust() {
        use crate::ui::{
            UI_COVERAGE_TEXELS, UI_CUT, UI_GRADIENT, UI_MULTI_TEXELS, UI_OUTLINED, UI_PICTURE_TEXELS,
            UI_SLICED, UI_SOLID, UI_SWEPT,
        };
        let ui = validate(Program::Ui);
        for (name, flag) in [
            ("UI_SOLID", UI_SOLID),
            ("UI_SLICED", UI_SLICED),
            ("UI_OUTLINED", UI_OUTLINED),
            ("UI_GRADIENT", UI_GRADIENT),
            ("UI_CUT", UI_CUT),
            ("UI_SWEPT", UI_SWEPT),
            ("UI_COVERAGE_TEXELS", UI_COVERAGE_TEXELS),
            ("UI_MULTI_TEXELS", UI_MULTI_TEXELS),
            ("UI_PICTURE_TEXELS", UI_PICTURE_TEXELS),
        ] {
            assert_eq!(wgsl_u32(&ui, name), flag, "{name}");
        }
    }

    #[test]
    fn wgsl_light_constants_match_rust() {
        use crate::lights::ListMode;
        use crate::lights::clusters::{
            CLUSTER_COUNT, LIGHT_WORKGROUP_SIZE, SLICES, TILES_X, TILES_Y, WORKGROUP_SIZE,
        };
        let character = validate(Program::AnimeCharacter);
        let clusters = validate(Program::Clusters);
        for module in [&character, &clusters] {
            assert_eq!(wgsl_u32(module, "CLUSTER_TILES_X"), TILES_X);
            assert_eq!(wgsl_u32(module, "CLUSTER_TILES_Y"), TILES_Y);
            assert_eq!(wgsl_u32(module, "CLUSTER_SLICES"), SLICES);
            assert_eq!(wgsl_u32(module, "CLUSTER_COUNT"), CLUSTER_COUNT);
            assert_eq!(wgsl_u32(module, "LIGHT_LISTS_NONE"), ListMode::None as u32);
            assert_eq!(wgsl_u32(module, "LIGHT_LISTS_CLUSTERS"), ListMode::Clusters as u32);
            assert_eq!(wgsl_u32(module, "LIGHT_LISTS_OBJECTS"), ListMode::Objects as u32);
        }
        assert_eq!(wgsl_u32(&clusters, "CLUSTER_WORKGROUP"), WORKGROUP_SIZE);
        assert_eq!(wgsl_u32(&clusters, "CLUSTER_LIGHT_WORKGROUP"), LIGHT_WORKGROUP_SIZE);
    }

    #[test]
    fn wgsl_skinning_constants_match_rust() {
        use crate::skinning::{JOB_ROWS, WORKGROUP_SIZE, flags};
        let skinning = validate(Program::Skinning);
        assert_eq!(wgsl_u32(&skinning, "SKINNING_WORKGROUP"), WORKGROUP_SIZE);
        assert_eq!(wgsl_u32(&skinning, "JOB_ROWS"), JOB_ROWS);
        assert_eq!(wgsl_u32(&skinning, "FLAG_FLOAT_POSITIONS"), flags::FLOAT_POSITIONS);
        assert_eq!(wgsl_u32(&skinning, "FLAG_SKIN"), flags::SKIN);
        assert_eq!(wgsl_u32(&skinning, "FLAG_WIDE_INFLUENCES"), flags::WIDE_INFLUENCES);
        assert_eq!(wgsl_u32(&skinning, "FLAG_MORPHS"), flags::MORPHS);
        assert_eq!(wgsl_u32(&skinning, "FLAG_POSITIONS_ONLY"), flags::POSITIONS_ONLY);
    }

    #[test]
    fn wgsl_material_constants_match_rust() {
        use sapphire_assets::material::swizzle_code;
        use sapphire_assets::texture::Swizzle;

        use crate::pipelines::material_binding;
        type M = AnimeCharacterMaterial;
        type P = AnimeCharacterParams;
        let character = validate(Program::AnimeCharacter);
        assert_eq!(wgsl_u32(&character, "SWIZZLE_IDENTITY"), swizzle_code(Swizzle::IDENTITY));
        let slots = [
            ("CHARACTER_BASE_COLOR", M::BASE_COLOR),
            ("CHARACTER_CONTROL", M::CONTROL),
            ("CHARACTER_NORMAL", M::NORMAL),
            ("CHARACTER_RAMP", M::RAMP),
            ("CHARACTER_FACE_SHADOW", M::FACE_SHADOW),
            ("CHARACTER_SURFACE_MASK", M::SURFACE_MASK),
            ("CHARACTER_MATCAP", M::MATCAP),
            ("CHARACTER_EXPRESSION", M::EXPRESSION),
        ];
        assert_eq!(slots.len(), M::TEXTURE_SLOTS.len());
        for (name, slot) in slots {
            assert_eq!(wgsl_u32(&character, name) as usize, slot, "{name}");
        }
        let values = [
            ("CHARACTER_FLAG_RAMP", P::FLAG_RAMP),
            ("CHARACTER_FLAG_DEEP_SHADE", P::FLAG_DEEP_SHADE),
            ("CHARACTER_FLAG_ALPHA_TEST", P::FLAG_ALPHA_TEST),
            ("CHARACTER_FLAG_TRANSPARENT", P::FLAG_TRANSPARENT),
            ("CHARACTER_FLAG_SPECULAR", P::FLAG_SPECULAR),
            ("CHARACTER_FLAG_MATCAP", P::FLAG_MATCAP),
            ("CHARACTER_FLAG_REFLECTION", P::FLAG_REFLECTION),
            ("CHARACTER_FLAG_STOCKINGS", P::FLAG_STOCKINGS),
            ("CHARACTER_FLAG_EMISSION", P::FLAG_EMISSION),
            ("CHARACTER_FLAG_LAYERS", P::FLAG_LAYERS),
            ("CHARACTER_SPECULAR_BLINN", P::SPECULAR_BLINN),
            ("CHARACTER_SPECULAR_GGX", P::SPECULAR_GGX),
            ("CHARACTER_SURFACE_BODY", P::SURFACE_BODY),
            ("CHARACTER_SURFACE_FACE", P::SURFACE_FACE),
            ("CHARACTER_SURFACE_HAIR", P::SURFACE_HAIR),
            ("CHARACTER_SURFACE_EYE", P::SURFACE_EYE),
        ];
        for (name, value) in values {
            assert_eq!(wgsl_u32(&character, name), value, "{name}");
        }
        // Group 3: the texture slots at their own indices, then the two samplers.
        let bindings: BTreeMap<u32, String> = character
            .global_variables
            .iter()
            .filter_map(|(_, global)| {
                let binding = global.binding.as_ref().filter(|binding| binding.group == 3)?;
                Some((binding.binding, global.name.clone().unwrap_or_default()))
            })
            .collect();
        let mut expected: BTreeMap<u32, String> = M::TEXTURE_SLOTS
            .iter()
            .zip(0..)
            .map(|(slot, binding)| (binding, format!("{}_map", slot.name)))
            .collect();
        expected.insert(material_binding::SAMPLER, "material_sampler".into());
        expected.insert(material_binding::RAMP_SAMPLER, "ramp_sampler".into());
        expected.insert(material_binding::ID_SAMPLER, "material_id_sampler".into());
        assert_eq!(bindings, expected);
    }

    /// The environment shader's numbers, as `sapphire_assets` and the renderer state them: texture
    /// slots, flags and group 3 bindings, its material binding, and the specular models' values.
    #[test]
    fn wgsl_environment_matches_rust() {
        use sapphire_assets::material::EnvironmentMaterial;

        use crate::EnvironmentSpecular;
        use crate::pipelines::material_binding;
        type M = EnvironmentMaterial;
        let environment = validate(Program::Environment);
        let slots = [
            ("ENVIRONMENT_BASE_COLOR", M::BASE_COLOR),
            ("ENVIRONMENT_NORMAL", M::NORMAL),
            ("ENVIRONMENT_MASK", M::MASK),
            ("ENVIRONMENT_TERMINATOR_BAND", M::TERMINATOR_BAND),
            ("ENVIRONMENT_EMISSION", M::EMISSION),
        ];
        assert_eq!(slots.len(), M::TEXTURE_SLOTS.len());
        for (name, slot) in slots {
            assert_eq!(wgsl_u32(&environment, name) as usize, slot, "{name}");
        }
        assert_eq!(wgsl_u32(&environment, "ENVIRONMENT_FLAG_ALPHA_TEST"), EnvironmentParams::FLAG_ALPHA_TEST);
        assert_eq!(
            wgsl_u32(&environment, "ENVIRONMENT_FLAG_TRANSPARENT"),
            EnvironmentParams::FLAG_TRANSPARENT
        );
        let models = [
            ("ENVIRONMENT_SPECULAR_OFF", EnvironmentSpecular::Off),
            ("ENVIRONMENT_SPECULAR_APPROXIMATE", EnvironmentSpecular::Approximate),
            ("ENVIRONMENT_SPECULAR_FULL", EnvironmentSpecular::Full),
        ];
        for (name, model) in models {
            assert_eq!(f64::from(wgsl_u32(&environment, name)), model.constant(), "{name}");
        }
        let overrides: Vec<&str> =
            environment.overrides.iter().filter_map(|(_, o)| o.name.as_deref()).collect();
        // `frame.wgsl`'s scene prepass (OPT-021) and shadow constants (M1 R4), which its receivers
        // read, then its own: the permutation, the tier's specular model, wet surfaces (M5 L4) and the
        // ambient terms (M1 W5).
        use crate::ambient::override_constant as ambient;
        use crate::shadows::override_constant as shadows;
        assert_eq!(
            overrides,
            [
                crate::pipelines::override_constant::VELOCITY,
                // The fog volumes' (M6 V2), in `frame.wgsl`'s fog.
                crate::fog::override_constant::VOLUMES,
                crate::fog::override_constant::VOLUME_FALLOFF,
                crate::fog::override_constant::UNDER_WATER,
                // Whether a ray skips the volumes it can't reach (M6 W28b).
                crate::fog::override_constant::VOLUME_SKIP,
                shadows::SHADOWS,
                shadows::TENT,
                shadows::CHARACTER_MAPS,
                shadows::SPOTS,
                // The classified receiver and the shadow switches (M6 S3).
                shadows::CLASSIFY,
                crate::measure::shadow_constant::NO_RECEIVING,
                crate::measure::shadow_constant::ONE_TAP,
                crate::measure::shadow_constant::PATHS,
                // The cloud shadows' (M6 V12), in `clouds.wgsl`, which joins right after `frame.wgsl` (M6 V16).
                shadows::CLOUDS,
                shadows::DECK_MAP,
                shadows::DECK_TABLE,
                // The shelter's filter, one gather or four loads (M6 V5d), in `frame.wgsl`.
                crate::precipitation::GATHER_CONSTANT,
                // `ambient.wgsl`'s: the lookup through the cell classes and its counter (M6 E3).
                ambient::CELL_CLASSES,
                ambient::MEASURE_PATHS,
                // `reflections.wgsl`'s (M5 L3), included before the environment's own.
                ambient::REFLECTION_PROBES,
                // `rings.wgsl`'s (M6 W7), included before the environment's own.
                crate::rain_surfaces::RAIN_RINGS,
                // `trench.wgsl`'s, included before the environment's own: the lattice window's (M6 V5e) first, as
                // naga takes a declaration where it's first needed and `cover.wgsl`'s patch level, earlier, needs it
                // before trench.wgsl declares the trenches' (M6 V8b).
                crate::cover_surfaces::lattice::CONSTANT,
                crate::trenches::CONSTANT,
                "PERMUTATION_ALPHA_TEST",
                "PERMUTATION_TRANSPARENT",
                crate::environment::SPECULAR_CONSTANT,
                crate::environment::WET_CONSTANT,
                // The weather's cover and its glints (M6 V5).
                crate::cover_surfaces::COVER_CONSTANT,
                crate::cover_surfaces::GLINTS_CONSTANT,
                // Ice and its layers (M6 V6).
                crate::ice_surfaces::ICE_CONSTANT,
                crate::ice_surfaces::LAYERS_CONSTANT,
                ambient::PROBES,
                ambient::PROBES_PER_VERTEX,
                ambient::CAPSULE_AO,
                ambient::GTAO,
                // The traced reflections' read (M6 W10), in the wet surfaces.
                crate::screen_reflections::override_constant::READ,
                // The cut scene prepass's reflection ask (M6 Z3), the plain one's constant.
                crate::screen_reflections::override_constant::ASK,
            ]
        );
        // Group 3: the texture slots at their own indices, then the samplers it reads; group 2
        // binding 1 is the environment family's buffer.
        let bindings: BTreeMap<u32, String> = environment
            .global_variables
            .iter()
            .filter_map(|(_, global)| {
                let binding = global.binding.as_ref().filter(|binding| binding.group == 3)?;
                Some((binding.binding, global.name.clone().unwrap_or_default()))
            })
            .collect();
        let mut expected: BTreeMap<u32, String> = M::TEXTURE_SLOTS
            .iter()
            .zip(0..)
            .map(|(slot, binding)| (binding, format!("{}_map", slot.name)))
            .collect();
        expected.insert(material_binding::SAMPLER, "material_sampler".into());
        expected.insert(material_binding::RAMP_SAMPLER, "ramp_sampler".into());
        assert_eq!(bindings, expected);
        // frame.wgsl declares the anime character family's at the same binding; the environment's
        // entry points read only their own.
        let (_, buffer) = environment
            .global_variables
            .iter()
            .find(|(_, global)| global.name.as_deref() == Some("environment_materials"))
            .expect("declared");
        let binding = buffer.binding.as_ref().expect("bound");
        assert_eq!((binding.group, binding.binding), (2, 1));
        let naga::TypeInner::Array { base, .. } = environment.types[buffer.ty].inner else {
            panic!("an array of blocks")
        };
        assert_eq!(environment.types[base].name.as_deref(), Some("EnvironmentParams"));
    }

    /// The foliage shader's numbers, as `sapphire_assets` and the `foliage` module state them:
    /// texture slots and group 3 bindings, its scene group's buffers, the wind's uniforms field
    /// by field and the constants its CPU mirror shares, and its overrides.
    #[test]
    fn wgsl_foliage_matches_rust() {
        use sapphire_assets::material::FoliageMaterial;

        use crate::foliage::{self, override_constant};
        use crate::pipelines::material_binding;
        type M = FoliageMaterial;
        let module = validate(Program::Foliage);
        assert_eq!(wgsl_u32(&module, "FOLIAGE_BASE_COLOR") as usize, M::BASE_COLOR);
        assert_eq!(wgsl_u32(&module, "FOLIAGE_MASK") as usize, M::MASK);
        assert_eq!(M::TEXTURE_SLOTS.len(), 2);
        let bindings = |group: u32| -> BTreeMap<u32, String> {
            module
                .global_variables
                .iter()
                .filter_map(|(_, global)| {
                    let binding = global.binding.as_ref().filter(|binding| binding.group == group)?;
                    Some((binding.binding, global.name.clone().unwrap_or_default()))
                })
                .collect()
        };
        let mut expected: BTreeMap<u32, String> = M::TEXTURE_SLOTS
            .iter()
            .zip(0..)
            .map(|(slot, binding)| (binding, format!("{}_map", slot.name)))
            .collect();
        expected.insert(material_binding::SAMPLER, "material_sampler".into());
        assert_eq!(bindings(3), expected);
        // Group 2: frame.wgsl's instances and anime character blocks (which foliage's entry points
        // never read), foliage's blocks at the same binding, and the wind.
        let scene = bindings(2);
        assert_eq!(scene.get(&2).map(String::as_str), Some("wind"));
        let (_, buffer) = module
            .global_variables
            .iter()
            .find(|(_, global)| global.name.as_deref() == Some("foliage_materials"))
            .expect("declared");
        let binding = buffer.binding.as_ref().expect("bound");
        assert_eq!((binding.group, binding.binding), (2, 1));
        let fields = |name: &str| -> Vec<(String, usize)> {
            let (_, ty) = module
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("{name} is a struct") };
            members
                .iter()
                .map(|member| (member.name.clone().unwrap_or_default(), member.offset as usize))
                .collect()
        };
        let owned = |fields: Vec<(&str, usize)>| -> Vec<(String, usize)> {
            fields.into_iter().map(|(name, offset)| (name.to_owned(), offset)).collect()
        };
        use sapphire_look::wind::{self, WindState, WindVolumeState};
        assert_eq!(fields("WindState"), owned(offsets!(WindState { direction, time })));
        assert_eq!(fields("WindVolume"), owned(offsets!(WindVolumeState { center, velocity, swirl })));
        assert_eq!(fields("WindUniforms"), owned(offsets!(WindBuffer { current, previous, volumes })));
        // The wind's numbers, which `foliage::wind_offset` and the field's sampler mirror.
        assert_eq!(f64::from(wgsl_f32(&module, "WIND_PERIOD")), wind::WIND_PERIOD);
        assert_eq!(wgsl_u32(&module, "MAX_WIND_VOLUMES") as usize, wind::MAX_WIND_VOLUMES);
        let numbers = [
            ("WIND_SWAY_HZ", foliage::SWAY_HZ),
            ("WIND_BEND_HZ", foliage::BEND_HZ),
            ("WIND_BOB_HZ", foliage::BOB_HZ),
            ("WIND_GUST_HZ", wind::GUST_HZ),
            ("WIND_GUST_WAVELENGTH", wind::GUST_WAVELENGTH),
            ("WIND_AXIS_FLOOR", wind::AXIS_FLOOR),
            ("WIND_LEAN", foliage::LEAN),
            ("WIND_SWING", foliage::SWING),
            ("HANG_SPAN", sapphire_assets::mesh::HANG_SPAN),
            ("TAU", std::f32::consts::TAU),
        ];
        for (name, value) in numbers {
            assert_eq!(wgsl_f32(&module, name), value, "{name}");
        }
        assert_eq!(wgsl_vec3(&module, "WIND_FLUTTER_SPREAD"), foliage::FLUTTER_SPREAD.to_array());
        assert_eq!(wgsl_vec4(&module, "WIND_TURBULENCE_HZ"), wind::TURBULENCE_HZ);
        assert_eq!(wgsl_vec4_array(&module, "WIND_TURBULENCE"), wind::TURBULENCE_WAVES);
        let overrides: Vec<&str> = module.overrides.iter().filter_map(|(_, o)| o.name.as_deref()).collect();
        use crate::shadows::override_constant as shadows;
        assert_eq!(
            overrides,
            [
                crate::pipelines::override_constant::VELOCITY,
                // The fog volumes' (M6 V2), in `frame.wgsl`'s fog.
                crate::fog::override_constant::VOLUMES,
                crate::fog::override_constant::VOLUME_FALLOFF,
                crate::fog::override_constant::UNDER_WATER,
                // Whether a ray skips the volumes it can't reach (M6 W28b).
                crate::fog::override_constant::VOLUME_SKIP,
                shadows::SHADOWS,
                shadows::TENT,
                shadows::CHARACTER_MAPS,
                shadows::SPOTS,
                // The classified receiver and the shadow switches (M6 S3).
                shadows::CLASSIFY,
                crate::measure::shadow_constant::NO_RECEIVING,
                crate::measure::shadow_constant::ONE_TAP,
                crate::measure::shadow_constant::PATHS,
                // The cloud shadows' (M6 V12), in `clouds.wgsl`, which joins right after `frame.wgsl` (M6 V16).
                shadows::CLOUDS,
                shadows::DECK_MAP,
                shadows::DECK_TABLE,
                // The shelter's filter, one gather or four loads (M6 V5d), in `frame.wgsl`.
                crate::precipitation::GATHER_CONSTANT,
                // `ambient.wgsl`'s: the lookup through the cell classes and its counter (M6 E3).
                crate::ambient::override_constant::CELL_CLASSES,
                crate::ambient::override_constant::MEASURE_PATHS,
                // wind.wgsl's, before foliage's own (M6 Y1).
                crate::wind::VOLUMES_CONSTANT,
                // trench.wgsl's, which foliage includes for the cover patches' window its snow reads (M6 V5e): the
                // window's first, as `cover.wgsl`'s patch level needs it first (the environment's list says why).
                crate::cover_surfaces::lattice::CONSTANT,
                crate::trenches::CONSTANT,
                "PERMUTATION_ALPHA_TEST",
                override_constant::SAMPLES,
                override_constant::WIND_LEVELS,
                override_constant::LOCAL_AIR,
                override_constant::TRANSLUCENCY,
                // The foliage field's own pipelines, which alone read a draw's crossfade word (M6 G2c).
                override_constant::FIELD,
                // Grass's interaction buffer's read (M6 W15b): foliage's, an entity's and the field's.
                crate::grass_trail::TRAIL_CONSTANT,
                // The grass ring's edge, the field's main pass's (M6 G4b).
                override_constant::GRASS_EDGE,
                // The ambient terms, by the names the environment shader's take (M1 W5).
                crate::ambient::override_constant::PROBES,
                crate::ambient::override_constant::PROBES_PER_VERTEX,
                crate::ambient::override_constant::CAPSULE_AO,
                crate::ambient::override_constant::GTAO,
                // The weather on foliage (M6 G4).
                override_constant::WEATHER,
            ]
        );
    }

    /// Terrain's pipelines (M6 W13a) set the receivers' shadow constants, the environment's ambient ones but the
    /// reflection probes', the scene prepass's velocity and the tier's look (M6 W13b): its program declares each of
    /// them, the cell classes' lookup and its counter (M6 E3) among them, and no reflection probes.
    #[test]
    fn terrain_declares_the_constants_its_pipelines_set() {
        use crate::ambient::override_constant as ambient;
        use crate::shadows::override_constant as shadows;
        let module = validate(Program::Terrain);
        let overrides: Vec<&str> = module.overrides.iter().filter_map(|(_, o)| o.name.as_deref()).collect();
        let set = [
            crate::pipelines::override_constant::VELOCITY,
            shadows::SHADOWS,
            shadows::TENT,
            shadows::SPOTS,
            ambient::CELL_CLASSES,
            ambient::MEASURE_PATHS,
            ambient::PROBES,
            ambient::PROBES_PER_VERTEX,
            ambient::CAPSULE_AO,
            ambient::GTAO,
            crate::terrain::override_constant::NOISE,
            crate::terrain::override_constant::NORMAL_MAPS,
            crate::terrain::override_constant::SIDE,
            crate::terrain::override_constant::HOLES,
            // The cover's trenches and its patches' window (M6 V8b, V5e).
            crate::trenches::CONSTANT,
            crate::cover_surfaces::lattice::CONSTANT,
        ];
        for name in set {
            assert!(overrides.contains(&name), "{name} in {overrides:?}");
        }
        assert!(!overrides.contains(&ambient::REFLECTION_PROBES), "{overrides:?}");
    }

    /// The sky's uniform block is written by the CPU every frame, so every field must sit where
    /// the WGSL struct reads it; its texture slots and group 3 bindings are the sky family's.
    #[test]
    fn wgsl_sky_matches_rust() {
        use sapphire_assets::material::SkyMaterial;

        use crate::pipelines::material_binding;
        use crate::sky::{
            CLOUDS_CONSTANT, DISCS_CONSTANT, LIT_CLOUDS_CONSTANT, NEBULA_CONSTANT, OPTICS_CONSTANT,
            STARS_CONSTANT, STORM_CONSTANT, SkyUniforms,
        };
        let sky = validate(Program::Sky);
        let rust = offsets!(SkyUniforms {
            sun,
            sun_disc,
            sun_glow,
            moon,
            moon_disc,
            moon_glow,
            moon_right,
            moon_up,
            celestial,
            stars,
            cloud_lit,
            cloud_shade,
            cloud_rim,
            clouds,
            cirrus,
            modes,
            swizzles,
            glow_shape,
            nebula_clouds,
            nebula_wisps,
            nebula_accents,
            storm,
            storm_drift,
            storm_flash,
            storm_cells,
            rainbow,
            halo,
            halo_color,
            aurora,
            moon_phase,
        });
        let (_, ty) = sky
            .types
            .iter()
            .find(|(_, ty)| ty.name.as_deref() == Some("SkyUniforms"))
            .expect("no WGSL struct SkyUniforms");
        let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("SkyUniforms is a struct") };
        let wgsl: Vec<(&str, usize)> = members
            .iter()
            .map(|member| (member.name.as_deref().unwrap_or_default(), member.offset as usize))
            .collect();
        assert_eq!(wgsl, rust, "SkyUniforms: WGSL vs Rust fields");
        let slots = [
            ("SKY_SLOT_MOON", SkyMaterial::MOON),
            ("SKY_SLOT_STARS", SkyMaterial::STARS),
            ("SKY_SLOT_MILKY_WAY", SkyMaterial::MILKY_WAY),
            ("SKY_SLOT_CLOUDS", SkyMaterial::CLOUDS),
            ("SKY_SLOT_CIRRUS", SkyMaterial::CIRRUS),
            ("SKY_SLOT_NEBULA", SkyMaterial::NEBULA),
        ];
        assert_eq!(slots.len(), SkyMaterial::TEXTURE_SLOTS.len());
        for (name, slot) in slots {
            assert_eq!(wgsl_u32(&sky, name) as usize, slot, "{name}");
        }
        let bindings: BTreeMap<u32, String> = sky
            .global_variables
            .iter()
            .filter_map(|(_, global)| {
                let binding = global.binding.as_ref().filter(|binding| binding.group == 3)?;
                Some((binding.binding, global.name.clone().unwrap_or_default()))
            })
            .collect();
        let mut expected: BTreeMap<u32, String> = SkyMaterial::TEXTURE_SLOTS
            .iter()
            .zip(0..)
            .map(|(slot, binding)| (binding, format!("{}_map", slot.name)))
            .collect();
        expected.insert(material_binding::SAMPLER, "sky_sampler".into());
        assert_eq!(bindings, expected);
        let names = [
            DISCS_CONSTANT,
            STARS_CONSTANT,
            CLOUDS_CONSTANT,
            NEBULA_CONSTANT,
            LIT_CLOUDS_CONSTANT,
            STORM_CONSTANT,
            OPTICS_CONSTANT,
        ];
        for name in names {
            assert!(sky.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(name)), "{name}");
        }
        // Every variant specializes: discs on and off, and each set of layers.
        specialize(Program::Sky, &sky, naga::valid::Capabilities::empty());
    }

    /// Post's constants are written by the CPU every frame, so every field must sit where the
    /// WGSL struct reads it, the compositing layers' and the effects' structs included; their
    /// enumerations are the WGSL constants', and every variant of the five switches specializes,
    /// with every tap count the radial blur takes.
    #[test]
    fn wgsl_post_matches_rust() {
        use crate::post::layers::{BlendKind, FLARE_ELEMENTS, FlareKind, GpuFlareElement, GpuGradient};
        use crate::post::{
            CHARACTERS_CONSTANT, COLOR_EFFECTS_CONSTANT, GpuEffects, LAYERS_CONSTANT, LENS_EFFECTS_CONSTANT,
            MAX_GRADIENT_LAYERS, RADIAL_TAPS_CONSTANT, SHARPEN_CONSTANT,
        };
        let post = validate(Program::Post);
        let fields = |name: &str| -> Vec<(String, usize)> {
            let (_, ty) = post
                .types
                .iter()
                .find(|(_, ty)| ty.name.as_deref() == Some(name))
                .unwrap_or_else(|| panic!("no WGSL struct {name}"));
            let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("{name} is a struct") };
            members
                .iter()
                .map(|member| (member.name.clone().unwrap_or_default(), member.offset as usize))
                .collect()
        };
        let owned = |fields: Vec<(&str, usize)>| -> Vec<(String, usize)> {
            fields.into_iter().map(|(name, offset)| (name.to_owned(), offset)).collect()
        };
        let uniforms = offsets!(PostUniforms {
            composite,
            bloom,
            lut,
            vignette,
            vignette_color,
            character_bloom,
            diffusion,
            diffusion_threshold,
            frame,
            flare_sun,
            flare,
            counts,
            gradients,
            flare_elements,
            effects,
            focus,
            focus_blur,
            cutin,
            flare_moon,
            flare_moon_light,
        });
        assert_eq!(fields("PostUniforms"), owned(uniforms), "PostUniforms: WGSL vs Rust fields");
        let effects = offsets!(GpuEffects {
            lens,
            chromatic,
            inversion,
            duotone,
            duotone_dark,
            duotone_light,
            lines,
            lines_shape,
            lines_color,
            flags,
            desaturation,
            desaturation_tint,
            halftone,
            halftone_ink,
            halftone_turn,
            flash,
            flash_color,
            glitch,
            glitch_split,
            crt,
            crt_corner,
        });
        assert_eq!(fields("PostEffects"), owned(effects), "PostEffects: WGSL vs Rust fields");
        let upscale = offsets!(crate::post::UpscaleUniforms { easu, sharpen, texel });
        assert_eq!(fields("UpscaleUniforms"), owned(upscale), "UpscaleUniforms: WGSL vs Rust fields");
        // Eye adaptation's (M6 V4): its constants, its state and its grid.
        use crate::post::{AdaptationState, AdaptationUniforms, adaptation_grid};
        let adaptation = offsets!(AdaptationUniforms { exposure, rates, key, words });
        assert_eq!(
            fields("AdaptationUniforms"),
            owned(adaptation),
            "AdaptationUniforms: WGSL vs Rust fields"
        );
        let state = offsets!(AdaptationState { offset, exposed, wanted, steps, dropped, resets, owed, pad1 });
        assert_eq!(fields("AdaptationState"), owned(state), "AdaptationState: WGSL vs Rust fields");
        assert_eq!(wgsl_u32(&post, "ADAPTATION_GRID"), adaptation_grid::GRID);
        assert_eq!(wgsl_f32(&post, "ADAPTATION_FLOOR"), adaptation_grid::FLOOR);
        // The flares' step's (M6 V10b).
        use crate::post::{FlareState, FlareUniforms};
        let flare_step = offsets!(FlareUniforms { step, reads, writes });
        assert_eq!(fields("FlareUniforms"), owned(flare_step), "FlareUniforms: WGSL vs Rust fields");
        let flare_state = offsets!(FlareState { sun, moon, sun_measured, moon_measured });
        assert_eq!(fields("FlareState"), owned(flare_state), "FlareState: WGSL vs Rust fields");
        assert_eq!(
            fields("GradientLayer"),
            owned(offsets!(GpuGradient { color, geometry, mode, scale, offset }))
        );
        assert_eq!(fields("FlareElement"), owned(offsets!(GpuFlareElement { shape, color, reach })));
        assert_eq!(wgsl_u32(&post, "MAX_GRADIENT_LAYERS") as usize, MAX_GRADIENT_LAYERS);
        assert_eq!(wgsl_u32(&post, "FLARE_ELEMENTS") as usize, FLARE_ELEMENTS);
        let kinds = [
            ("FLARE_DISC", FlareKind::Disc),
            ("FLARE_RING", FlareKind::Ring),
            ("FLARE_HEXAGON", FlareKind::Hexagon),
            ("FLARE_STREAK", FlareKind::Streak),
        ];
        for (name, kind) in kinds {
            assert_eq!(wgsl_u32(&post, name), kind as u32, "{name}");
        }
        let blends = [
            ("BLEND_AFFINE", BlendKind::Affine),
            ("BLEND_OVERLAY", BlendKind::Overlay),
            ("BLEND_SOFT_LIGHT", BlendKind::SoftLight),
        ];
        for (name, kind) in blends {
            assert_eq!(wgsl_u32(&post, name), kind as u32, "{name}");
        }
        assert_eq!((wgsl_u32(&post, "GRADIENT_LINEAR"), wgsl_u32(&post, "GRADIENT_RADIAL")), (0, 1));
        let names = [
            LAYERS_CONSTANT,
            SHARPEN_CONSTANT,
            CHARACTERS_CONSTANT,
            LENS_EFFECTS_CONSTANT,
            COLOR_EFFECTS_CONSTANT,
        ];
        for name in names.into_iter().chain([RADIAL_TAPS_CONSTANT]) {
            assert!(post.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(name)), "{name}");
        }
        specialize(Program::Post, &post, naga::valid::Capabilities::empty());
    }

    /// Every set of override constants `program`'s pipelines are made with, whatever the tier: for the sky, discs
    /// on and off and each set of layers; for post, each of its five switches with every tap count the radial
    /// blur takes, and the shafts' mask with the deck's gaps. Other programs have none that vary.
    fn variants(program: Program) -> Vec<naga::back::PipelineConstants> {
        use crate::post::{
            CHARACTERS_CONSTANT, COLOR_EFFECTS_CONSTANT, LAYERS_CONSTANT, LENS_EFFECTS_CONSTANT,
            RADIAL_TAPS_CONSTANT, SHARPEN_CONSTANT,
        };
        use crate::sky::{
            CLOUDS_CONSTANT, DISCS_CONSTANT, LIT_CLOUDS_CONSTANT, NEBULA_CONSTANT, STARS_CONSTANT,
        };
        let switches = |names: &[&str], bits: u32| -> naga::back::PipelineConstants {
            names
                .iter()
                .zip(0..)
                .map(|(name, bit)| ((*name).to_owned(), f64::from(bits >> bit & 1)))
                .collect()
        };
        match program {
            Program::Sky => {
                let names =
                    [DISCS_CONSTANT, STARS_CONSTANT, CLOUDS_CONSTANT, NEBULA_CONSTANT, LIT_CLOUDS_CONSTANT];
                (0..1u32 << names.len()).map(|bits| switches(&names, bits)).collect()
            }
            Program::Post => {
                let names = [
                    LAYERS_CONSTANT,
                    SHARPEN_CONSTANT,
                    CHARACTERS_CONSTANT,
                    LENS_EFFECTS_CONSTANT,
                    COLOR_EFFECTS_CONSTANT,
                ];
                // Light shafts' mask with the storm deck's gaps (M6 V16) on a tier whose world takes its shadow.
                let clouds =
                    [(crate::shadows::override_constant::CLOUDS.to_owned(), 1.0)].into_iter().collect();
                (0..1u32 << names.len())
                    .flat_map(|bits| [4, 8, 12, 16].map(|taps| (bits, taps)))
                    .map(|(bits, taps)| {
                        let mut constants = switches(&names, bits);
                        constants.insert(RADIAL_TAPS_CONSTANT.to_owned(), f64::from(taps));
                        constants
                    })
                    .chain([clouds])
                    .collect()
            }
            _ => Vec::new(),
        }
    }

    /// Specializes each of `module`'s entry points with each of [`variants`], as making a pipeline does: naga's
    /// `process_overrides` runs on the thread that makes it, the app's own at boot.
    fn specialize(program: Program, module: &naga::Module, capabilities: naga::valid::Capabilities) {
        let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
            .validate(module)
            .expect("validated before");
        for constants in variants(program) {
            for entry_point in &module.entry_points {
                let stage = Some((entry_point.stage, entry_point.name.as_str()));
                naga::back::pipeline_constants::process_overrides(module, &info, stage, &constants)
                    .unwrap_or_else(|error| {
                        panic!("{} {constants:?} {}: {error}", program.name(), entry_point.name)
                    });
            }
        }
    }

    /// The scene prepass's reflection asks agree with what reads the trace (M6 W10): the mask keeps two channels;
    /// a puddle's and a film's ask is the roughness they take the trace at, under the read's full share; a
    /// character asks from the reflection add's own gate (`layer_mask::REFLECTS`) and under the roughness past
    /// which the read takes none (`screen_reflections::ROUGHNESS`, the WGSL's `SCREEN_REFLECTION_ROUGHNESS`); the
    /// least ask is one step of the mask; and water's rest surface starts a ray from a puddle's facing. `ssr::the_masks_asks_are_the_flooded_floors_pixels_alone` reads the
    /// mask back on a GPU.
    #[test]
    fn the_reflection_asks_agree_with_the_read() {
        use crate::screen_reflections::ROUGHNESS;
        use sapphire_assets::character_maps::layer_mask;
        assert_eq!(crate::screen_reflections::mask_format(true), wgpu::TextureFormat::Rg8Unorm);
        let prepass = validate(Program::Prepass);
        for name in ["REFLECTION_ASK_PUDDLE", "REFLECTION_ASK_FILM"] {
            let asked = wgsl_f32(&prepass, name);
            assert!(asked > 0.0 && asked <= ROUGHNESS[0], "{name}: {asked}");
        }
        assert_eq!(wgsl_f32(&prepass, "REFLECTION_ASK_FACING"), 0.95);
        // Water's rest surface starts a ray where a puddle would ask.
        let march = validate(Program::ScreenReflections);
        assert_eq!(wgsl_f32(&march, "REFLECTION_START_FACING"), wgsl_f32(&prepass, "REFLECTION_ASK_FACING"));
        assert_eq!(wgsl_f32(&prepass, "REFLECTION_ASK_METALLIC"), layer_mask::REFLECTS);
        assert_eq!(wgsl_f32(&prepass, "REFLECTION_ASK_ROUGHEST"), ROUGHNESS[1]);
        assert_eq!(wgsl_f32(&prepass, "REFLECTION_ASK_LEAST"), 1.0 / 255.0);
        let character = validate(Program::AnimeCharacter);
        assert_eq!(wgsl_f32(&character, "REFLECTS"), layer_mask::REFLECTS);
        assert_eq!(wgsl_vec2(&character, "SCREEN_REFLECTION_ROUGHNESS"), ROUGHNESS);
    }

    /// The value of the WGSL `const` called `name`, a `vec2<f32>` of two literals.
    fn wgsl_vec2(module: &naga::Module, name: &str) -> [f32; 2] {
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no WGSL const {name}"));
        let literal = |handle: naga::Handle<naga::Expression>| match module.global_expressions[handle] {
            naga::Expression::Literal(naga::Literal::F32(value)) => value,
            ref other => panic!("{name}'s component is {other:?}"),
        };
        match module.global_expressions[constant.init] {
            naga::Expression::Compose { ref components, .. } if components.len() == 2 => {
                [literal(components[0]), literal(components[1])]
            }
            ref other => panic!("{name} is {other:?}, not a vec2 of literals"),
        }
    }

    /// The value of the WGSL `const` called `name`, an `f32` (const-evaluated by naga).
    fn wgsl_f32(module: &naga::Module, name: &str) -> f32 {
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no WGSL const {name}"));
        match module.global_expressions[constant.init] {
            naga::Expression::Literal(naga::Literal::F32(value)) => value,
            ref other => panic!("{name} is {other:?}, not an f32 literal"),
        }
    }

    /// The anime character contract's numbers, as the shaders and `sapphire_assets` both state
    /// them: the vertex flags, the control map's encodings, the ramp rows and the eye layers.
    #[test]
    fn wgsl_character_contract_matches_rust() {
        use sapphire_assets::character_maps::{MATERIAL_IDS, eye_mask, face_sdf, hair_mask, ilm, ramp};
        use sapphire_assets::material::AnimeCharacterParams;

        use crate::character_prepass;
        use sapphire_assets::mesh::VertexFlags;
        let character = validate(Program::AnimeCharacter);
        let outline = validate(Program::Outline);
        for module in [&character, &outline] {
            assert_eq!(wgsl_u32(module, "VERTEX_MATERIAL_ID_MASK"), u32::from(VertexFlags::MATERIAL_ID_MASK));
        }
        assert_eq!(wgsl_f32(&character, "SHADOW_BIAS_NEUTRAL"), ilm::NEUTRAL[ilm::SHADOW_BIAS]);
        assert_eq!(wgsl_f32(&character, "SHADOW_BIAS_LIT"), ilm::SHADOW_BIAS_LIT);
        assert_eq!(wgsl_f32(&character, "SHADOW_BIAS_SHADOWED"), ilm::SHADOW_BIAS_SHADOWED);
        assert_eq!(wgsl_f32(&character, "RAMP_ROWS"), ramp::ROWS as f32);
        assert_eq!(wgsl_f32(&character, "MATERIAL_ID_LEVELS"), f32::from(MATERIAL_IDS));
        assert_eq!(wgsl_f32(&character, "FACE_MIRROR_BLEND"), face_sdf::MIRROR_BLEND);
        assert_eq!(wgsl_f32(&character, "PI"), std::f32::consts::PI);
        // The hair mask (M1 C5).
        assert_eq!(wgsl_f32(&character, "HAIR_MASK_NO_SHIFT"), hair_mask::NO_SHIFT);
        assert_eq!(
            (
                wgsl_u32(&character, "CHARACTER_HIGHLIGHT_ANGEL_RING"),
                wgsl_u32(&character, "CHARACTER_HIGHLIGHT_KAJIYA_KAY")
            ),
            (AnimeCharacterParams::HIGHLIGHT_ANGEL_RING, AnimeCharacterParams::HIGHLIGHT_KAJIYA_KAY)
        );
        assert_eq!(
            wgsl_u32(&character, "CHARACTER_HIGHLIGHT_PAINTED_BAND"),
            AnimeCharacterParams::HIGHLIGHT_PAINTED_BAND
        );
        // The eye layers and their motion (M1 C6).
        let layers = ["EYE", "SHADOW", "IRIS", "HIGHLIGHT", "SHIFT"]
            .map(|name| wgsl_u32(&character, &format!("CHARACTER_EYE_LAYER_{name}")));
        assert_eq!(
            layers,
            [
                AnimeCharacterParams::EYE_LAYER_EYE,
                AnimeCharacterParams::EYE_LAYER_SHADOW,
                AnimeCharacterParams::EYE_LAYER_IRIS,
                AnimeCharacterParams::EYE_LAYER_HIGHLIGHT,
                AnimeCharacterParams::EYE_LAYER_SHIFT,
            ]
        );
        assert_eq!(wgsl_f32(&character, "EYE_DRIFT_RATIO"), eye_mask::DRIFT_RATIO);
        assert_eq!(wgsl_f32(&character, "EYE_PHASE_STEP"), eye_mask::PHASE_STEP);
        assert_eq!(eye_mask::SPARKLE_SHARPNESS, 6, "`highlight_sparkle` cubes the wave's square");
        // The character prepass's IDs (M1 C5), which the prepass writes and the surface reads.
        let prepass = validate(Program::Prepass);
        for module in [&character, &prepass] {
            assert_eq!(wgsl_u32(module, "CHARACTER_ID_ENTRY_BITS"), character_prepass::ID_ENTRY_BITS);
            assert_eq!(wgsl_u32(module, "CHARACTER_ID_ENTRY_MASK"), character_prepass::ID_ENTRY_MASK);
        }
        // Its parts are the material's surfaces, in `pipelines::Part`'s order.
        use crate::pipelines::Part;
        let surfaces = [
            AnimeCharacterParams::SURFACE_BODY,
            AnimeCharacterParams::SURFACE_FACE,
            AnimeCharacterParams::SURFACE_HAIR,
            AnimeCharacterParams::SURFACE_EYE,
        ];
        assert_eq!(Part::ALL.map(|part| part.index() as u32), surfaces);
        assert_eq!(character_prepass::encode_id(5, AnimeCharacterParams::SURFACE_HAIR), 5 | 2 << 14);
        assert_eq!(character_prepass::encode_id(16384 + 3, 1), 3 | 1 << 14, "entries wrap at 14 bits");
    }

    /// The value of the WGSL `const` called `name`, a `vec3<f32>` of literals.
    fn wgsl_vec3(module: &naga::Module, name: &str) -> [f32; 3] {
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no WGSL const {name}"));
        let naga::Expression::Compose { ref components, .. } = module.global_expressions[constant.init]
        else {
            panic!("{name} is not a vector");
        };
        let value = |&handle: &naga::Handle<naga::Expression>| match module.global_expressions[handle] {
            naga::Expression::Literal(naga::Literal::F32(value)) => value,
            ref other => panic!("{name}: {other:?} is not an f32 literal"),
        };
        let values: Vec<f32> = components.iter().map(value).collect();
        values.try_into().unwrap_or_else(|values| panic!("{name}: {values:?}"))
    }

    /// The f32 components of `module`'s composed global expression `handle`, by its constant's `name`.
    fn wgsl_floats(module: &naga::Module, name: &str, handle: naga::Handle<naga::Expression>) -> Vec<f32> {
        match module.global_expressions[handle] {
            naga::Expression::Compose { ref components, .. } => {
                components.iter().flat_map(|&component| wgsl_floats(module, name, component)).collect()
            }
            naga::Expression::Literal(naga::Literal::F32(value)) => vec![value],
            ref other => panic!("{name}: {other:?} is not an f32 literal"),
        }
    }

    fn wgsl_constant(module: &naga::Module, name: &str) -> naga::Handle<naga::Expression> {
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some(name))
            .unwrap_or_else(|| panic!("no WGSL const {name}"));
        constant.init
    }

    fn wgsl_vec4(module: &naga::Module, name: &str) -> [f32; 4] {
        let values = wgsl_floats(module, name, wgsl_constant(module, name));
        values.try_into().unwrap_or_else(|values| panic!("{name}: {values:?}"))
    }

    fn wgsl_vec4_array<const N: usize>(module: &naga::Module, name: &str) -> [[f32; 4]; N] {
        let values = wgsl_floats(module, name, wgsl_constant(module, name));
        assert_eq!(values.len(), 4 * N, "{name}: {values:?}");
        std::array::from_fn(|row| std::array::from_fn(|lane| values[4 * row + lane]))
    }

    /// Outlines v2's numbers (M1 C4): the outline frame that frame.wgsl and skinning.wgsl build
    /// as `sapphire_assets::mesh` does, and the outline curve's fade.
    #[test]
    fn wgsl_outline_constants_match_rust() {
        use sapphire_assets::material::OutlineCurve;
        use sapphire_assets::mesh::{OUTLINE_FRAME_AXIS, OUTLINE_FRAME_FALLBACK, OUTLINE_FRAME_MIN_CROSS};
        for program in [Program::Outline, Program::AnimeCharacter, Program::Skinning] {
            let module = validate(program);
            assert_eq!(wgsl_vec3(&module, "OUTLINE_FRAME_AXIS"), OUTLINE_FRAME_AXIS, "{program:?}");
            assert_eq!(wgsl_vec3(&module, "OUTLINE_FRAME_FALLBACK"), OUTLINE_FRAME_FALLBACK, "{program:?}");
            assert_eq!(wgsl_f32(&module, "OUTLINE_FRAME_MIN_CROSS"), OUTLINE_FRAME_MIN_CROSS, "{program:?}");
        }
        let outline = validate(Program::Outline);
        assert_eq!(wgsl_f32(&outline, "OUTLINE_CUTOFF_FADE"), OutlineCurve::FADE);
        let tan = wgsl_f32(&outline, "OUTLINE_REFERENCE_TAN_HALF_FOV");
        assert!((tan - 22.5f32.to_radians().tan()).abs() < 1e-7, "{tan}");
    }

    /// The outline mask's codes (M1 C4, C7) agree across the passes that write and read them, and
    /// fall on the right side of each reader's thresholds as the R8Unorm target stores them.
    #[test]
    fn wgsl_outline_mask_codes_match_rust() {
        use crate::pipelines::outline_mask;
        for program in [Program::Prepass, Program::Outline] {
            let module = validate(program);
            assert_eq!(wgsl_f32(&module, "OUTLINE_MASK_LINE"), outline_mask::LINE, "{program:?}");
            assert_eq!(wgsl_f32(&module, "OUTLINE_MASK_FADING"), outline_mask::FADING, "{program:?}");
            assert_eq!(
                wgsl_f32(&module, "OUTLINE_MASK_FADING_LINE"),
                outline_mask::FADING_LINE,
                "{program:?}"
            );
        }
        let temporal = validate(Program::Temporal);
        let (lines, fades) =
            (wgsl_f32(&temporal, "OUTLINE_MASK_LINES"), wgsl_f32(&temporal, "OUTLINE_MASK_FADES"));
        let stored = |value: f32| (value * 255.0).round() / 255.0;
        assert!(stored(outline_mask::LINE) > lines, "lines are lines to temporal AA");
        for fading in [outline_mask::FADING, outline_mask::FADING_LINE] {
            assert!(stored(fading) > fades && stored(fading) <= lines, "{fading} fades");
        }
        // GTAO leaves out hulls above 0.5 (occlusion.wgsl).
        assert!(stored(outline_mask::FADING) < 0.5 && stored(outline_mask::FADING_LINE) > 0.5);
    }

    /// The proximity fade's dither order (M1 C7, `FADE_ORDER` in frame.wgsl) holds each of its
    /// sixteen values once, and every 3 × 3 block of its 4 × 4 tiling holds one of any three
    /// values in a row (cyclically): temporal AA's neighborhood sees both the character and what
    /// lies behind it whenever each takes at least 3 of the 16 thresholds.
    #[test]
    fn the_fades_dither_order_leaves_no_3_by_3_block_one_sided() {
        let module = validate(Program::Environment);
        let (_, constant) = module
            .constants
            .iter()
            .find(|(_, constant)| constant.name.as_deref() == Some("FADE_ORDER"))
            .expect("FADE_ORDER");
        let naga::Expression::Compose { ref components, .. } = module.global_expressions[constant.init]
        else {
            panic!("FADE_ORDER is a vec4<u32>");
        };
        let rows: Vec<u32> = components
            .iter()
            .map(|&component| match module.global_expressions[component] {
                naga::Expression::Literal(naga::Literal::U32(row)) => row,
                ref other => panic!("{other:?}"),
            })
            .collect();
        let order = |x: usize, y: usize| (rows[y % 4] >> ((x % 4) * 4)) & 15;
        let mut values: Vec<u32> = (0..16).map(|i| order(i % 4, i / 4)).collect();
        values.sort_unstable();
        assert_eq!(values, (0..16).collect::<Vec<_>>(), "{rows:x?}");
        for first in 0..16 {
            let run = [first, (first + 1) % 16, (first + 2) % 16];
            for (x, y) in (0..4).flat_map(|y| (0..4).map(move |x| (x, y))) {
                let held = (0..9).any(|i| run.contains(&order(x + i % 3, y + i / 3)));
                assert!(held, "the block at ({x}, {y}) misses {run:?}");
            }
        }
    }

    /// Every static permutation of every mesh pass specializes and validates: what each variant's
    /// pipeline compiles (the GPU tests build them on the device too).
    #[test]
    fn every_permutation_specializes_and_validates() {
        use crate::foliage::FoliageSettings;
        use crate::measure::ShadowSwitches;
        use crate::pipelines::{Coverage, Shading, SurfaceVariant, override_constant};
        use crate::shadows::{ShadowFilter, ShadowSettings};
        use crate::{EnvironmentSpecular, foliage};
        type Constants = Vec<(&'static str, f64)>;
        // Every surface variant without shadows, and with them under either filter (M1 R4), classified (M6 S3)
        // or not, and under every shadow switch at once.
        let shipping = ShadowSwitches::SHIPPING;
        let every = ShadowSwitches { no_receiving: true, one_tap: true, paths: true };
        let shadows = [
            None,
            Some((ShadowFilter::Tent3, false, shipping)),
            Some((ShadowFilter::Tent5, false, shipping)),
            Some((ShadowFilter::Tent3, true, shipping)),
            Some((ShadowFilter::Tent5, true, shipping)),
            Some((ShadowFilter::Tent5, true, every)),
        ]
        .map(|shadows| {
            shadows.map(|(filter, classify, switches)| {
                // The phones' tent goes with no character maps, as in their tiers.
                let character_shadow = filter == ShadowFilter::Tent5;
                ShadowSettings { filter, classify, character_shadow, ..ShadowSettings::default() }
                    .constants(&switches)
            })
        });
        let surfaces = |shading: fn(Shading) -> bool| -> Vec<(String, Constants)> {
            SurfaceVariant::ALL
                .iter()
                .filter(move |variant| shading(variant.shading))
                // Foliage is never transparent, and the near surfaces opaque alone: the others never build.
                .filter(|variant| !variant.never_draws())
                .flat_map(|variant| {
                    shadows.iter().map(move |shadows| {
                        let constants =
                            variant.constants().iter().chain(shadows.iter().flatten()).copied().collect();
                        (format!("{variant:?} {shadows:?}"), constants)
                    })
                })
                .collect()
        };
        // The environment's variants under every tier's specular model.
        let specular =
            [EnvironmentSpecular::Off, EnvironmentSpecular::Approximate, EnvironmentSpecular::Full];
        let environment: Vec<(String, Constants)> = surfaces(|shading| shading == Shading::Environment)
            .into_iter()
            .flat_map(|(name, constants)| {
                specular.map(|model| {
                    let mut constants = constants.clone();
                    constants.push((crate::environment::SPECULAR_CONSTANT, model.constant()));
                    (format!("{name} {model:?}"), constants)
                })
            })
            .collect();
        // Lit lines receive shadows too: each coverage without them and under either filter.
        let outlines: Vec<(String, Constants)> = Coverage::DEPTH_WRITING
            .iter()
            .flat_map(|coverage| {
                shadows.iter().map(move |shadows| {
                    let constants =
                        coverage.constants().iter().chain(shadows.iter().flatten()).copied().collect();
                    (format!("{coverage:?} {shadows:?}"), constants)
                })
            })
            .collect();
        // Foliage's surfaces under every tier's settings and sample count, and its prepasses and
        // casters (whose constants are their coverage's and the wind levels) alike.
        let tiers = [
            (FoliageSettings::default(), WindSettings::default()),
            (
                FoliageSettings {
                    wind_levels: 2,
                    translucency: false,
                    local_air: foliage::LocalAir::Root,
                    ..FoliageSettings::default()
                },
                WindSettings { volumes: 4, cpu_volumes: 4 },
            ),
            (
                FoliageSettings {
                    wind_levels: 0,
                    alpha_to_coverage: false,
                    translucency: false,
                    local_air: foliage::LocalAir::Off,
                    weather: foliage::FoliageWeather::Snow,
                },
                WindSettings { volumes: 0, cpu_volumes: 4 },
            ),
        ];
        let mut foliage = Vec::new();
        for (name, constants) in surfaces(|shading| shading == Shading::Foliage) {
            for (settings, wind) in &tiers {
                for samples in [1u32, 4] {
                    let mut constants = constants.clone();
                    constants.extend(settings.constants(wind));
                    constants.push((foliage::override_constant::SAMPLES, f64::from(samples)));
                    // And its weathered twins (M6 G4): with the tier's cover on (masks 1 and 3), and off where the
                    // tier takes the wet too (2, the wet alone).
                    let covers: &[bool] = if settings.weather == foliage::FoliageWeather::SnowAndWet {
                        &[true, false]
                    } else {
                        &[true]
                    };
                    for &cover in covers {
                        let mut weathered = constants.clone();
                        weathered
                            .push((foliage::override_constant::WEATHER, settings.weather.constant(cover)));
                        let label =
                            format!("{name} {settings:?} {wind:?} {samples}x weathered, cover {cover}");
                        foliage.push((label, weathered));
                    }
                    foliage.push((format!("{name} {settings:?} {wind:?} {samples}x"), constants));
                }
            }
        }
        let character = |shading: Shading| matches!(shading, Shading::Character(_));
        // The character's surfaces in half too (M6 P7), with `shader_f16`.
        let half = validate_at(Program::AnimeCharacter, &ShaderSources::compiled_in(), Precision::Half)
            .expect("the character's program validates in half");
        let passes = [
            (Program::AnimeCharacter, Precision::Full, surfaces(character)),
            (Program::AnimeCharacter, Precision::Half, surfaces(character)),
            (Program::Environment, Precision::Full, environment),
            (Program::Outline, Precision::Full, outlines),
            (Program::Foliage, Precision::Full, foliage),
        ];
        for (program, precision, variants) in passes {
            let name = program.name();
            let (module, capabilities) = match precision {
                Precision::Full => (validate(program), naga::valid::Capabilities::empty()),
                Precision::Half => (half.clone(), naga::valid::Capabilities::SHADER_FLOAT16),
            };
            let info = naga::valid::Validator::new(naga::valid::ValidationFlags::all(), capabilities)
                .validate(&module)
                .expect("validated above");
            // Every permutation constant the module declares, by name.
            let overrides: Vec<&str> =
                module.overrides.iter().filter_map(|(_, o)| o.name.as_deref()).collect();
            for (variant, variant_constants) in variants {
                let constants: naga::back::PipelineConstants =
                    variant_constants.iter().map(|&(key, value)| (key.to_owned(), value)).collect();
                for key in constants.keys() {
                    assert!(overrides.contains(&key.as_str()), "the {name} program has no override {key}");
                }
                for entry_point in &module.entry_points {
                    let stage = Some((entry_point.stage, entry_point.name.as_str()));
                    naga::back::pipeline_constants::process_overrides(&module, &info, stage, &constants)
                        .unwrap_or_else(|error| {
                            panic!("the {name} program, {variant:?} {}: {error}", entry_point.name)
                        });
                }
            }
            assert!(overrides.contains(&override_constant::ALPHA_TEST), "{name}");
        }
        let character = validate(Program::AnimeCharacter);
        let constants = [
            override_constant::TRANSPARENT,
            override_constant::FACE,
            override_constant::HAIR,
            override_constant::EYE,
            override_constant::TWO_SIDED,
        ];
        for constant in constants {
            assert!(
                character.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(constant)),
                "{constant}"
            );
        }
        // Fog cards with and without their depth fade.
        let cards = validate(Program::FogCard);
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&cards)
        .expect("validated above");
        for depth_fade in [false, true] {
            let constants: naga::back::PipelineConstants = crate::fog::card_constants(depth_fade)
                .iter()
                .map(|&(key, value)| (key.to_owned(), value))
                .collect();
            for entry_point in &cards.entry_points {
                let stage = Some((entry_point.stage, entry_point.name.as_str()));
                naga::back::pipeline_constants::process_overrides(&cards, &info, stage, &constants)
                    .unwrap_or_else(|error| {
                        panic!("fog_card.wgsl {} ({depth_fade}): {error}", entry_point.name)
                    });
            }
        }
        // The masked prepasses, under MSAA or not (M1 C7), on one side or both (M1 C8).
        let prepass = validate(Program::Prepass);
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&prepass)
        .expect("validated above");
        for (samples, two_sided) in [(1.0, 0.0), (4.0, 0.0), (1.0, 1.0), (4.0, 1.0)] {
            let constants: naga::back::PipelineConstants = [
                (override_constant::FADE_SAMPLES.to_owned(), samples),
                (override_constant::TWO_SIDED.to_owned(), two_sided),
            ]
            .into_iter()
            .collect();
            for entry_point in &prepass.entry_points {
                let stage = Some((entry_point.stage, entry_point.name.as_str()));
                naga::back::pipeline_constants::process_overrides(&prepass, &info, stage, &constants)
                    .unwrap_or_else(|error| {
                        panic!(
                            "prepass.wgsl {} ({samples}x, two-sided {two_sided}): {error}",
                            entry_point.name
                        )
                    });
            }
        }
    }

    /// The sea's coast's numbers (M6 H2) as `waves.wgsl` and `sapphire_look::water` both state them, and the info
    /// texture's reach as the zone crate's.
    #[test]
    fn wgsl_shore_constants_match_rust() {
        use sapphire_look::water as look;
        use sapphire_zone::water::drawn;
        let water = validate(Program::Water);
        for (name, value) in [
            ("SHORE_DEPTH", look::SHORE_DEPTH),
            ("SHORE_FAR", look::SHORE_FAR),
            ("SHORE_FAR_FADE", look::SHORE_FAR_FADE),
            ("SHORE_BREAK", look::BREAK_RATIO),
            ("SHORE_SHALLOWEST", look::SHORE_SHALLOWEST),
            ("SHORE_STEEPNESS", look::SHORE_STEEPNESS),
            ("SHORE_RUN_UP", look::RUN_UP),
            ("SHORE_SWASH_SEAWARD", look::SWASH_SEAWARD),
            ("SHORE_SWASH_LANDWARD", look::SWASH_LANDWARD),
            ("SHORE_SWASH_DEPTH", look::SWASH_DEPTH),
            ("SHORE_SWASH_RISE", look::SWASH_RISE),
            ("SHORE_GRAVITY", look::GRAVITY),
            ("WATER_INFO_REACH", drawn::REACH),
        ] {
            assert_eq!(wgsl_f32(&water, name), value, "{name}");
        }
        assert_eq!(look::SHORE_DEPTH, drawn::SEA_BAND_DEPTH, "the band reaches as deep as the breakers");
        assert_eq!(crate::water::OPEN_SEA, drawn::OPEN_SEA);
        assert!(water.overrides.iter().any(|(_, o)| o.name.as_deref() == Some("OCEAN_SHORE")));
    }

    /// The fog's numbers as `frame.wgsl` and the `fog` module both state them, and the fog card
    /// shader's facing codes and slot as the asset crate's.
    #[test]
    fn wgsl_fog_constants_match_rust() {
        use sapphire_assets::material::{CardFacing, FogCardMaterial};
        let cards = validate(Program::FogCard);
        assert_eq!(wgsl_f32(&cards, "FOG_CEILING"), crate::fog::CEILING);
        assert_eq!(wgsl_f32(&cards, "FOG_SKY_DISTANCE"), crate::fog::SKY_DISTANCE);
        assert_eq!(wgsl_f32(&cards, "FOG_MAX_EXPONENT"), crate::fog::MAX_EXPONENT);
        assert_eq!(wgsl_f32(&cards, "FOG_MIX_DEPTH"), crate::fog::MIX_DEPTH);
        assert_eq!(wgsl_f32(&cards, "FOG_MIN_DENSITY"), crate::fog::MIN_DENSITY);
        assert_eq!(wgsl_f32(&cards, "FOG_HORIZON_WEIGHT"), crate::fog::HORIZON_WEIGHT);
        assert_eq!(wgsl_f32(&cards, "FOG_SERIES_BELOW"), crate::fog::SERIES_BELOW);
        // The fog volumes' reach (M6 W28b): the CPU's view test grows a volume's sphere as the shader's does.
        assert_eq!(wgsl_f32(&cards, "FOG_VOLUME_REACH_RADIUS"), crate::fog::REACH_RADIUS);
        assert_eq!(wgsl_f32(&cards, "FOG_VOLUME_REACH_DISTANCE"), crate::fog::REACH_DISTANCE);
        assert_eq!(wgsl_f32(&cards, "FOG_VOLUME_REACH_SCALED"), crate::fog::REACH_SCALED);
        assert_eq!(wgsl_u32(&cards, "FOG_EVERY_VOLUME"), crate::gpu_types::ALL_FOG_VOLUMES);
        assert!(
            cards
                .overrides
                .iter()
                .any(|(_, o)| o.name.as_deref() == Some(crate::fog::override_constant::VOLUME_SKIP))
        );
        assert_eq!(wgsl_u32(&cards, "CARD_FACING_WORLD"), CardFacing::World.code());
        assert_eq!(wgsl_u32(&cards, "CARD_FACING_UPRIGHT"), CardFacing::Upright.code());
        assert_eq!(wgsl_u32(&cards, "FOG_CARD_MAP") as usize, FogCardMaterial::MAP);
        assert_eq!(
            f64::from(wgsl_f32(&cards, "FOG_CARD_TIME_PERIOD")),
            sapphire_assets::material::SHADER_TIME_PERIOD
        );
        assert!(
            cards.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(crate::fog::DEPTH_FADE_CONSTANT))
        );
    }

    /// The shadow passes' numbers as the shaders and the `shadows` module both state them, and
    /// the shadow program's entry points specialized as their pipelines are.
    #[test]
    fn wgsl_shadow_constants_match_rust() {
        use crate::shadows::{
            CAPSULE_ENTRIES, FACE_WORKGROUP, MAX_CAPSULES, MAX_CASCADES, MAX_CHARACTER_MAPS,
            MAX_SPOT_SHADOWS, ShadowUniforms, override_constant,
        };
        // 3,040 bytes before M6 P1's tail, 3,296 with it, 3,312 with M6 V12's clouds, 11,520 with M6 Y4b's baked
        // deck and 11,840 with M6 Y4c's lattice table: under the 16 KiB uniform binding the phones' limits allow.
        assert_eq!(size_of::<ShadowUniforms>(), 11_840);
        let character = validate(Program::AnimeCharacter);
        let shadows = validate(Program::Shadows);
        for module in [&character, &shadows] {
            assert_eq!(wgsl_u32(module, "MAX_SHADOW_CASCADES") as usize, MAX_CASCADES);
            assert_eq!(wgsl_u32(module, "MAX_CHARACTER_SHADOW_MAPS") as usize, MAX_CHARACTER_MAPS);
            assert_eq!(wgsl_u32(module, "MAX_SHADOW_CAPSULES") as usize, MAX_CAPSULES);
            assert_eq!(wgsl_u32(module, "SHADOW_CAPSULE_ENTRIES") as usize, CAPSULE_ENTRIES);
            assert_eq!(wgsl_u32(module, "CAPSULE_BIN_WORDS") as usize, crate::lights::capsule_bins::WORDS);
            assert_eq!(wgsl_u32(module, "MAX_SPOT_SHADOWS") as usize, MAX_SPOT_SHADOWS);
            assert_eq!(wgsl_u32(module, "SHADOW_BOUND_SQUARE"), crate::shadows::BOUND_SQUARE);
            let constants = [
                override_constant::SHADOWS,
                override_constant::TENT,
                override_constant::CHARACTER_MAPS,
                override_constant::SPOTS,
                override_constant::CLOUDS,
                override_constant::DECK_MAP,
                override_constant::DECK_TABLE,
                override_constant::CLASSIFY,
            ];
            for constant in constants {
                assert!(
                    module.overrides.iter().any(|(_, o)| o.name.as_deref() == Some(constant)),
                    "{constant}"
                );
            }
        }
        assert_eq!(wgsl_u32(&shadows, "FACE_SHADOW_WORKGROUP"), FACE_WORKGROUP);
        let info = naga::valid::Validator::new(
            naga::valid::ValidationFlags::all(),
            naga::valid::Capabilities::empty(),
        )
        .validate(&shadows)
        .expect("validated above");
        // With the deck hashed, baked (M6 Y4b) and read from its table (M6 Y4c).
        for (deck_map, deck_table) in [(0.0, 0.0), (1.0, 0.0), (0.0, 1.0)] {
            let on: naga::back::PipelineConstants = [
                (override_constant::SHADOWS.to_owned(), 1.0),
                (override_constant::CLOUDS.to_owned(), 1.0),
                (override_constant::DECK_MAP.to_owned(), deck_map),
                (override_constant::DECK_TABLE.to_owned(), deck_table),
            ]
            .into_iter()
            .collect();
            for entry_point in &shadows.entry_points {
                let stage = Some((entry_point.stage, entry_point.name.as_str()));
                naga::back::pipeline_constants::process_overrides(&shadows, &info, stage, &on)
                    .unwrap_or_else(|error| panic!("shadows.wgsl {}: {error}", entry_point.name));
            }
        }
    }

    /// The cloud shadows' numbers (M6 V12) as `frame.wgsl` and the `shadows::clouds` module both state them,
    /// and the deck's tile as the sky's noise is made: the GPU twin test holds the arithmetic.
    #[test]
    fn wgsl_cloud_shadows_match_rust() {
        use crate::shadows::clouds;
        let module = validate(Program::Environment);
        assert_eq!(wgsl_u32(&module, "CLOUD_SEED"), clouds::SEED);
        for (name, value) in [
            ("CLOUD_TILES_PER_METER", crate::sky::storm::TILES_PER_METRE),
            ("CLOUD_STRETCH", clouds::STRETCH),
            ("CLOUD_SOFTNESS", clouds::SOFTNESS),
            ("CLOUD_THIN", clouds::THIN),
            ("CLOUD_LEAST_HEIGHT", clouds::LEAST_HEIGHT),
            ("CLOUD_LIFT", clouds::LIFT),
        ] {
            assert_eq!(wgsl_f32(&module, name), value, "{name}");
        }
        // The baked window's lattice and size (M6 Y4b).
        assert_eq!(wgsl_u32(&module, "CLOUD_MAP_LATTICE"), clouds::MAP_LATTICE);
        assert_eq!(wgsl_u32(&module, "CLOUD_MAP_SIDE"), clouds::MAP_SIDE);
        assert_eq!(wgsl_u32(&module, "CLOUD_MAP_WORDS") as usize, clouds::MAP_WORDS);
        // The lattice's table (M6 Y4c).
        assert_eq!(wgsl_u32(&module, "CLOUD_LATTICE_WORDS") as usize, clouds::LATTICE_WORDS);
    }

    /// The ambient passes' numbers as the shaders and the `ambient` module both state them, and
    /// the environment shader with every ambient term on: what a grid and the tiers' occlusion
    /// build.
    #[test]
    fn wgsl_ambient_matches_rust() {
        use crate::ambient::{
            ATLAS_SUB_VOLUMES, GTAO_DEPTH_MIPS, GTAO_WORKGROUP, MAX_CAPSULES, PREFILTER_WORKGROUP,
            PROBE_EDGE_BIT, WORKGROUP, override_constant,
        };
        use sapphire_assets::probes::ProbeData;
        use sapphire_assets::probes::{BRICK_CELLS, BRICK_SIDE, EMPTY_BRICK};
        let ambient = validate(Program::Ambient);
        let environment = validate(Program::Environment);
        for module in [&ambient, &environment] {
            assert_eq!(wgsl_u32(module, "MAX_AMBIENT_CAPSULES") as usize, MAX_CAPSULES);
            assert_eq!(wgsl_u32(module, "ATLAS_SUB_VOLUMES"), ATLAS_SUB_VOLUMES);
            assert_eq!(wgsl_u32(module, "BRICK_CELLS"), BRICK_CELLS);
            assert_eq!(wgsl_u32(module, "BRICK_SIDE"), BRICK_SIDE);
            assert_eq!(wgsl_u32(module, "EMPTY_BRICK"), EMPTY_BRICK);
        }
        assert_eq!(wgsl_u32(&ambient, "AMBIENT_WORKGROUP"), WORKGROUP);
        assert_eq!(wgsl_u32(&ambient, "PREFILTER_WORKGROUP"), PREFILTER_WORKGROUP);
        assert_eq!(wgsl_u32(&ambient, "GTAO_WORKGROUP"), GTAO_WORKGROUP);
        assert_eq!(wgsl_u32(&ambient, "GTAO_DEPTH_MIPS"), GTAO_DEPTH_MIPS);
        // The probe data's bits: the cooked valid bit, and the edge bit the upload sets in the
        // bit cooked grids leave clear.
        assert_eq!(wgsl_u32(&ambient, "PROBE_EDGE_BIT"), PROBE_EDGE_BIT);
        assert_eq!(ProbeData::UNUSED_BITS, PROBE_EDGE_BIT);
        let valid = ProbeData { free: [0; 6], valid: true }.to_bits();
        assert_eq!(wgsl_u32(&ambient, "PROBE_VALID_BIT"), valid);
        assert_eq!(
            1 << (GTAO_DEPTH_MIPS - 1),
            GTAO_WORKGROUP,
            "one workgroup reduces to a texel of the last mip"
        );
        // Every ambient term on, the grid read per pixel and per vertex, in both shaders that
        // read them: the environment's and foliage's (M1 W6).
        let foliage = validate(Program::Foliage);
        for (module, file) in [(&environment, "environment.wgsl"), (&foliage, "foliage.wgsl")] {
            let info = naga::valid::Validator::new(
                naga::valid::ValidationFlags::all(),
                naga::valid::Capabilities::empty(),
            )
            .validate(module)
            .expect("validated above");
            for per_vertex in [false, true] {
                let on: naga::back::PipelineConstants =
                    [override_constant::PROBES, override_constant::CAPSULE_AO, override_constant::GTAO]
                        .into_iter()
                        .chain(per_vertex.then_some(override_constant::PROBES_PER_VERTEX))
                        .map(|name| (name.to_owned(), 1.0))
                        .collect();
                for entry_point in &module.entry_points {
                    let stage = Some((entry_point.stage, entry_point.name.as_str()));
                    naga::back::pipeline_constants::process_overrides(module, &info, stage, &on)
                        .unwrap_or_else(|error| panic!("{file} {}: {error}", entry_point.name));
                }
            }
        }
    }

    #[test]
    fn fog_card_storage_word_view_matches_the_material_block() {
        use naga::{Scalar, TypeInner, VectorSize};

        let module = validate(Program::FogCard);
        let (storage_handle, storage) = module
            .global_variables
            .iter()
            .find(|(_, global)| global.name.as_deref() == Some("fog_card_materials"))
            .expect("fog card material storage binding");
        let binding = storage.binding.as_ref().expect("fog card storage has a binding");
        assert_eq!((binding.group, binding.binding), (2, 1));
        for name in ["vs_fog_card", "fs_fog_card"] {
            let entry =
                module.entry_points.iter().find(|entry| entry.name == name).expect("card entry point");
            assert!(entry.function.expressions.iter().any(|(_, expression)| {
                matches!(expression, naga::Expression::GlobalVariable(handle) if *handle == storage_handle)
            }), "{name} reads the card storage view");
        }
        assert_eq!(storage.space, naga::AddressSpace::Storage { access: naga::StorageAccess::LOAD });
        let TypeInner::Array { base, stride, size } = module.types[storage.ty].inner else {
            panic!("fog card material binding is an array");
        };
        assert!(matches!(size, naga::ArraySize::Dynamic));
        assert_eq!(stride as usize, size_of::<FogCardParams>());
        let block = &module.types[base];
        assert_eq!(block.name.as_deref(), Some("FogCardWords"));
        let TypeInner::Struct { members, span } = &block.inner else {
            panic!("fog card word view is a struct");
        };
        assert_eq!(*span as usize, size_of::<FogCardParams>());
        let fields: Vec<_> = members
            .iter()
            .map(|member| (member.name.as_deref().unwrap_or_default(), member.offset as usize))
            .collect();
        assert_eq!(fields, offsets!(FogCardParams { color, fade, scroll, modes, swizzles }));
        for (member, scalar) in
            members.iter().zip([Scalar::U32, Scalar::F32, Scalar::F32, Scalar::U32, Scalar::U32])
        {
            assert_eq!(module.types[member.ty].inner, TypeInner::Vector { size: VectorSize::Quad, scalar });
        }
    }

    /// M6 W28e: the field's vertex work as `foliage.wgsl` and `grass_trail.wgsl` state it: a draw block's run table
    /// where the CPU writes it, its bucket and its none, and the trail's numbers the field's listing boxes bound its
    /// push by.
    #[test]
    fn wgsl_field_vertex_matches_rust() {
        use crate::foliage_field::{BUCKET, FieldDrawBlock, NO_TABLE};
        use crate::grass_trail::{
            REST_BEND, TRAIL_BEND_UNITS, TRAIL_HEIGHT, TRAIL_LEAN, TRAIL_LIE, TRAIL_REACH,
        };
        let module = validate(Program::Foliage);
        assert_eq!(1 << wgsl_u32(&module, "FIELD_BUCKET_SHIFT"), BUCKET);
        assert_eq!(wgsl_u32(&module, "FIELD_NO_TABLE"), NO_TABLE);
        let (_, ty) =
            module.types.iter().find(|(_, ty)| ty.name.as_deref() == Some("FieldDraw")).expect("FieldDraw");
        let naga::TypeInner::Struct { members, .. } = &ty.inner else { panic!("FieldDraw is a struct") };
        let buckets =
            members.iter().find(|member| member.name.as_deref() == Some("buckets")).expect("buckets");
        assert_eq!(buckets.offset as usize, std::mem::offset_of!(FieldDrawBlock, buckets));
        assert_eq!(wgsl_f32(&module, "TRAIL_BEND_UNITS"), TRAIL_BEND_UNITS);
        assert_eq!(wgsl_f32(&module, "TRAIL_REACH"), TRAIL_REACH);
        assert_eq!(wgsl_f32(&module, "TRAIL_LEAN"), TRAIL_LEAN);
        assert_eq!(wgsl_f32(&module, "TRAIL_LIE"), TRAIL_LIE);
        assert_eq!(
            wgsl_floats(&module, "TRAIL_HEIGHT", wgsl_constant(&module, "TRAIL_HEIGHT")),
            TRAIL_HEIGHT
        );
        let rest = match module.global_expressions[wgsl_constant(&module, "TRAIL_REST")] {
            naga::Expression::Literal(naga::Literal::I32(value)) => value,
            ref other => panic!("TRAIL_REST is {other:?}, not an i32 literal"),
        };
        assert_eq!(rest, i32::from(REST_BEND));
    }

    /// A batch behind other work (M6 Z1d): with the pool's threads busy with slow tasks queued first, it builds each
    /// of its builds once and returns them in their order, as one batch, and finishes; relayed steps run `here` on
    /// the calling thread, and a step a [`OneAfterAnother`] holds builds its batch on its own thread; edited sources
    /// build on this thread.
    #[test]
    fn a_batch_behind_other_work_builds_each_once_in_its_order() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::time::Duration;
        let threads = sapphire_jobs::threads_here();
        if threads == 0 {
            eprintln!("no worker: the relays would run only once this thread waits, after `here`");
            return;
        }
        let ran = AtomicU32::new(0);
        let builds = || {
            (0..64_u32)
                .map(|index| {
                    let ran = &ran;
                    move || {
                        ran.fetch_add(1, Ordering::Relaxed);
                        index * 3
                    }
                })
                .collect::<Vec<_>>()
        };
        let (before, slow) = (batches_run(), AtomicU32::new(0));
        let built = sapphire_jobs::scope(|scope| {
            for _ in 0..threads {
                scope.spawn(|| {
                    std::thread::sleep(Duration::from_millis(20));
                    slow.fetch_add(1, Ordering::Relaxed);
                });
            }
            let expected: Vec<_> = (0..64).map(|index| index * 3).collect();
            assert_eq!(BuildOn::Jobs.run_behind(builds()), expected);
            // The relays themselves, two at least: on a pool of one worker `run_behind` is `run`.
            assert_eq!(relayed(builds(), threads.max(2), || ()).0, expected);
        });
        assert_eq!(built.len(), threads);
        assert_eq!(slow.load(Ordering::Relaxed), threads as u32);
        assert_eq!(ran.load(Ordering::Relaxed), 128, "each once");
        assert_eq!(batches_run() - before, 1, "one batch, its relays not counted");
        // Steps by relays, each held one after another on its own thread, beside `here` on this one.
        let this_thread = std::thread::current().id();
        let steps: Vec<_> = (0..4)
            .map(|step| {
                move || {
                    let _held = OneAfterAnother::hold(&Cancel::default());
                    let relay = std::thread::current().id();
                    let threads = BuildOn::Jobs.run((0..4).map(|_| || std::thread::current().id()).collect());
                    assert!(threads.iter().all(|&thread| thread == relay), "held, on the step's own thread");
                    step
                }
            })
            .collect();
        let (made, here) = relayed(steps, threads, || std::thread::current().id());
        assert_eq!((made, here), (vec![0, 1, 2, 3], this_thread));
        let threads: Vec<_> = BuildOn::ThisThread
            .run_behind((0..4).map(|_| || std::thread::current().id()).collect::<Vec<_>>());
        assert!(threads.iter().all(|&thread| thread == this_thread), "edited sources on this thread");
        // Held for a warm-up cancelled part way through a batch: the rest of it spreads again, each built once.
        let cancel = Cancel::default();
        let held = OneAfterAnother::hold(&cancel);
        assert_eq!(BuildOn::Jobs.here(), BuildOn::ThisThread);
        let built = BuildOn::Jobs.run(
            (0..8_u32)
                .map(|index| {
                    let cancel = &cancel;
                    move || {
                        if index == 1 {
                            cancel.set();
                        }
                        index
                    }
                })
                .collect::<Vec<_>>(),
        );
        assert_eq!(built, (0..8).collect::<Vec<_>>());
        assert_eq!(BuildOn::Jobs.here(), BuildOn::Jobs, "cancelled, spread again");
        drop(held);
    }

    /// A relayed task's panic, or `here`'s, surfaces only once every task that started has finished, and stops
    /// what's left from starting (M6 Z1d): none outlives what it borrows, which the counters beside it show.
    #[test]
    fn a_relayed_panic_surfaces_once_every_started_task_has_finished() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::time::Duration;
        if sapphire_jobs::threads_here() == 0 {
            eprintln!("no worker: the relays run only as this thread waits, after `here`");
            return;
        }
        let message =
            |payload: Box<dyn std::any::Any + Send>| *payload.downcast::<&str>().expect("a message");
        for here_panics in [false, true] {
            let (started, finished) = (AtomicU32::new(0), AtomicU32::new(0));
            let tasks: Vec<_> = (0..32_u32)
                .map(|index| {
                    let (started, finished) = (&started, &finished);
                    move || {
                        started.fetch_add(1, Ordering::SeqCst);
                        assert!(here_panics || index != 3, "a task's");
                        std::thread::sleep(Duration::from_millis(10));
                        finished.fetch_add(1, Ordering::SeqCst);
                    }
                })
                .collect();
            let raised = catch_unwind(AssertUnwindSafe(|| {
                relayed(tasks, 4, || {
                    // A task under way first, however late this thread comes to it.
                    while started.load(Ordering::SeqCst) == 0 {
                        std::thread::yield_now();
                    }
                    assert!(!here_panics, "here's");
                })
            }));
            let started = started.load(Ordering::SeqCst);
            let finished = finished.load(Ordering::SeqCst);
            assert_eq!(finished, started - u32::from(!here_panics), "every task that started finished");
            assert!(started < 32, "a panic stops what's left");
            let expected = if here_panics { "here's" } else { "a task's" };
            assert_eq!(message(raised.expect_err("re-raised")), expected);
        }
    }
}
