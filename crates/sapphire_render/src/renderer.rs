//! The renderer: compute skinning, the prepasses, the sky cube's face, the shadow maps, the
//! ambient pass (the probe grid's relight and GTAO), a main pass into HDR scene color (anime
//! character, environment and foliage surfaces per surface variant, the characters' outlines,
//! their eyes through hair, the sky, then transparent surfaces and fog cards), lit by each
//! character's light rig (or, for the world, the sun) under the frame's shadows, ambient light,
//! local lights and fog, then post-processing into the target, and the on-screen interface over it.

use std::collections::{BTreeSet, HashMap};
use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy_reflect::Reflect;
use glam::Mat4;
use sapphire_assets::material::{
    ArchivedMaterial, EnvironmentMaterial, Material, MaterialError, MaterialFamily, MaterialFlags,
};
use sapphire_assets::mesh::{ArchivedMesh, ArchivedSlotMaterial, MeshError, PositionFormat};
use sapphire_assets::probes::ArchivedProbeGrid;
use sapphire_assets::reflections::ArchivedReflectionProbes;
use sapphire_assets::texture::TextureTail;
use sapphire_assets::texture_level::{ArchivedTextureLevel, TextureLevel};
use sapphire_assets::{AssetId, CpuResident, PipelineKey};
use sapphire_core::debug_draw::DebugLine;
use sapphire_rhi::{GpuContext, TransientDesc, wgpu};
use serde::{Deserialize, Serialize};

use crate::after_resolve::{self, AfterResolvePasses};
use crate::ambient::reflection_probes::ProbeMode;
use crate::ambient::{
    Ambient, AmbientOcclusion, AmbientStats, GtaoInputs, ReflectionProbesHandle, ReflectionSettings,
};
use crate::beams::{BeamDraw, BeamSettings, BeamStats, PipelineKey as BeamKey};
use crate::bounds::Sphere;
use crate::buffer;
use crate::character_prepass::{CharacterPrepassStats, CharacterPrepassTargets};
use crate::characters::Characters;
use crate::color_vision::{ColorVision, ColorVisionDraw};
use crate::counts::{Counted, FrameCounts, PassCounters, PassCounts, StateChanges};
use crate::cover_surfaces::{CoverSurfaceSettings, CoverSurfaceStats};
use crate::coverage::{CoverageEstimate, CoverageInputs, CoverageViews, Footprint, TextureCoverageFrame};
use crate::debug_draw::{self, DebugDraw, DebugDrawPassStats, DebugDrawUniforms};
use crate::debug_view::{
    CullPose, DebugFrame, DebugView, DebugViewStats, DebugViews, ScaleInputs, StreamedTops, TerrainSource,
};
use crate::draw::{
    DrawRef, DrawRuns, DrawSet, MeshDraws, Pick, RunRecords, RunStats, Source, ViewLists, ViewTests, Walk,
};
use crate::environment::EnvironmentSettings;
use crate::fog::{
    FogAdmission, FogCards, FogStats, FogVolumeSettings, FogVolumeSkip, GpuFog, GpuUnderwater,
    beam_constants, late_constants,
};
use crate::foliage::{self, FoliageSettings, FoliageWeatherStats, WindPush};
use crate::foliage_field::{
    FieldChunk, FieldError, FieldFrameInputs, FieldImpostor, FieldKind, FieldPreview, FieldSettings,
    FieldStats, FieldView, FoliageField, TrailFrameInputs,
};
use crate::froxels::{FroxelConstants, FroxelDraw, FroxelStats};
use crate::gpu_types::{ALL_FOG_VOLUMES, FrameUniforms, ViewUniforms};
use crate::graph::{FrameGraph, GraphExecutor, PassContext, TextureId};
use crate::grass_trail::{GrassTrailSettings, GrassTrailStats};
use crate::held::{HELD_CLEAR_PASS, Hold, HoldStats};
use crate::ice_surfaces::{IceSurfaceSettings, IceSurfaceStats, cooked_ice};
use crate::inset::{
    INSET_CHARACTER_PASS, INSET_MAIN_PASS, InsetBindings, InsetDraw, InsetFrame, InsetSettings, InsetStats,
    Insets, MAX_INSETS,
};
use crate::levels::{LevelSettings, LevelStats, RungBias};
use crate::lights::capsule_bins::{self, CapsuleBinStats};
use crate::lights::{LightPath, LightStats, Lights};
use crate::materials::{MaterialHandle, MaterialRecord, Materials};
use crate::measure::{CharacterSwitches, MeasuredPixels, PixelCounter, ShadowSwitches};
use crate::mesh_pool::{
    MeshPool, MeshPoolStats, MeshRecord, PoolMoves, SlotChoice, SubmeshMaterial, VariantSlot,
};
use crate::mip_streaming::{MipStreaming, MipStreamingStats, Replaced};
use crate::near::DepthFade;
use crate::outlines::OutlineCull;
use crate::overlays::Overlays;
use crate::pipeline_builds::{
    FirstUseReport, PipelineBuilds, PipelineInventory, PipelineStats, PipelineWarmup,
};
use crate::pipelines::{
    Coverage, DEPTH_FORMAT, Drawn, FOG_CARD_DEPTH_BINDING, FOLIAGE_WIND_BINDING, FieldWarm, FrameGroup,
    Layouts, MESH_FAMILIES, MeshPass, MeshPipelines, MeshWarm, NORMALS_FORMAT, Part, Pipelines, PrepassDraws,
    SCENE_COLOR_FORMAT, Shading, SurfaceVariant, SurfaceWeather, TerrainPipelines, VELOCITY_FORMAT,
    frame_binding, scene_depth_format, tie_stencil_ops,
};
use crate::planar_reflection::{PlanarReflection, PlanarReflectionStats};
use crate::post::{
    AdaptationStats, BodyDisc, DepthOfFieldSettings, DiscOnScreen, GlareSettings, InsetResolve,
    PostEffectSettings, PostInputs, PostProcess, PostStats, PostVariants, Upscaler,
};
use crate::precipitation::{
    DrawInputs, FrameLayers, PipelineKey as PrecipitationKey, PrecipitationDraw, PrecipitationSettings,
    PrecipitationStats, ShelterRead, ShelterTexture,
};
use crate::quality::{OptionalPass, OptionalPasses};
use crate::rain_surfaces::{RainSurfaceSettings, RainSurfaceStats};
use crate::raise_staging::{RaiseLanding, Taken};
use crate::retire::FrameFence;
use crate::scene::{DrawList, GpuScene};
use crate::screen_reflections::{
    Asks, ScreenReflectionPass, ScreenReflectionStats, ScreenReflections, TraceInputs,
};
use crate::shader_builds::{
    Built, Cancel, Job, Rebuilt, Request, ShaderBuildStats, ShaderBuilds, ShaderOutcome, ShaderRequest, Step,
    scope_error,
};
use crate::shaders::{BuildOn, ProbeRead, Program, ShaderError, ShaderSources};
use crate::shadows::plan::CasterCull;
use crate::shadows::{CasterBindings, MAX_SPOT_SHADOWS, ShadowSettings, ShadowStats, ShadowTexels, Shadows};
use crate::skinning::{Skinning, SkinningStats};
use crate::sky::{self, Sky, SkySettings, SkyStats, cube_face_camera};
use crate::snow_press::{PressInputs, SnowPressSettings, SnowPressStats};
use crate::temporal::{
    self, ResolveFrame, ResolveOutputs, Temporal, TemporalInputs, TemporalStats, TemporalUpscaler,
    UpscalerFallback,
};
use crate::terrain::{
    TerrainDraw, TerrainError, TerrainFrame, TerrainGpu, TerrainSettings, TerrainShape, TerrainStats,
    TerrainTile, TerrainTiles,
};
use crate::texture::{GpuTexture, TextureError};
use crate::ui::{Ui, UiHeld, UiPicture, UiStats};
use crate::unseen::{UnseenCounter, UnseenDraws};
use crate::vfx::atlas::{EffectAtlas, EffectAtlasError};
use crate::vfx::distortion::{self, DistortionResolution};
use crate::vfx::{self, AfterResolveTargets, Vfx, VfxParts, VfxRenderStats};
use crate::view_cull::{
    self, CullInputs, CullView, CullingMode, CullingThresholds, DrawnBy, ViewCull, ViewCullingStats,
};
use crate::warm_up::{
    Done as WarmUpDone, IceStamp, Job as WarmUpJob, TerrainStamp, WarmUpProgress, WarmUpRequest, WarmUpStats,
    WarmUps, Warmed as WarmedParts, WarmedIce, WarmedTerrain,
};
use crate::water::{
    Water, WaterHandle, WaterInfo, WaterLook, WaterMaker, WaterParts, WaterSettings, WaterStats, WaterSurface,
};
use crate::wind::{GpuWind, WindSettings};
use crate::{CameraData, FramePacket, InstanceId, LOG_TARGET, MeshHandle};

/// The first shadow view in the view buffer: after the main view and the sky cube's faces.
const FIRST_SHADOW_VIEW: u32 = 1 + sky::CUBE_FACES;

/// Size of each staging buffer the per-frame uploads are written through. The belt keeps a
/// few (one per frame in flight) and reuses them, so it should hold a frame's uploads:
/// constants plus the changed instances, and the draw records after a rebuild, a few hundred
/// bytes in M0. Bigger frames fall back to a dedicated buffer per upload.
const UPLOAD_CHUNK_SIZE: u64 = 256 * 1024;

/// Multisampling of the main pass. Hull outlines are only a few pixels wide, so they need it,
/// or temporal AA ([`RenderSettings::temporal`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum Msaa {
    Off,
    /// Needs device support ([`GpuContext::format_support`]); common on mobile GPUs.
    X2,
    /// The one count WebGPU guarantees for every renderable format.
    #[default]
    X4,
    /// Needs device support.
    X8,
}

impl Msaa {
    pub fn sample_count(self) -> u32 {
        match self {
            Self::Off => 1,
            Self::X2 => 2,
            Self::X4 => 4,
            Self::X8 => 8,
        }
    }
}

/// Where the main pass's depth comes from (M5 D10, [`RenderSettings::main_depth`]).
///
/// The scene prepass already writes the depth of every surface the main pass draws that writes
/// depth, bit for bit as the main pass would (each pass's clip position is invariant and built by
/// the same expression). Under [`Self::FromPrepass`] the main pass loads that depth, read-only,
/// instead of clearing its own: each such surface and outline hull tests `Equal` and writes
/// nothing, so it shades only the pixels it owns, and everything else tests as before against
/// the same values. A stencil bit beside the depth keeps exact ties for the first fragment drawn, as
/// [`Self::Own`] kept them (M6 F5); the Metal goldens still move with it (the crate docs' "A
/// depth-equal main pass").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum MainDepth {
    /// The main pass clears its own depth and resolves visibility itself, keeping the first-drawn
    /// surface where two tie exactly: the pass as it was before M5 D10, pipeline for pipeline.
    /// The default, and every tier's.
    #[default]
    Own,
    /// The main pass loads the scene prepass's depth and tests `Equal` against it, with the stencil's tie
    /// bit, where the frame can: on a renderer with temporal AA and one sample (the desktop tiers) on a
    /// device with 32-bit depth and a stencil, on every frame whose main view draws no surface without an
    /// `Equal` twin (an environment surface that alpha-tests, which the prepass cuts through a pipeline of its
    /// own since M6 Z3, or the foliage field). Any other frame draws as [`Self::Own`] does
    /// ([`RenderStats::main_depth`] says which a frame took). A tier's or its GPU family's choice
    /// (`tiers.ron`), or the sandbox's `--main-depth prepass`.
    FromPrepass,
}

/// Which programs a renderer builds in half precision (M6 P7, [`RenderSettings::half_precision`]): their half type,
/// `h16`, as `f16` rather than `f32`, where the shaders say what is colour and what weighs it. Positions, depths,
/// texture coordinates and their derivatives stay `f32` in every arm. Only a device with `shader_f16` builds a half
/// program ([`Self::on`]); elsewhere every arm builds what [`Self::Off`] builds, byte for byte.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum HalfPrecision {
    /// Every program in `f32`, as before M6 P7: the default, and every tier's until the timed sitting reads the
    /// kill lines (m6-plan P7).
    #[default]
    Off,
    /// The phones' edge upscale (M5 L14's EASU pass) in half: the spike.
    Upscaler,
    /// The anime character's colour assembly in half: the prototype.
    Character,
    /// Both.
    Both,
}

impl HalfPrecision {
    /// Every arm, in the order the sandbox's `--half-precision` names them.
    pub const ALL: [Self; 4] = [Self::Off, Self::Upscaler, Self::Character, Self::Both];

    /// Whether the edge upscale is built in half.
    pub const fn upscaler(self) -> bool {
        matches!(self, Self::Upscaler | Self::Both)
    }

    /// Whether the anime character's surfaces are built in half.
    pub const fn character(self) -> bool {
        matches!(self, Self::Character | Self::Both)
    }

    /// The arm that builds the edge upscale in half where `upscaler` says, and the character where `character`.
    pub const fn of(upscaler: bool, character: bool) -> Self {
        match (upscaler, character) {
            (false, false) => Self::Off,
            (true, false) => Self::Upscaler,
            (false, true) => Self::Character,
            (true, true) => Self::Both,
        }
    }

    /// What a device takes of this: itself where it has `shader_f16`, else [`Self::Off`], since wgpu refuses a
    /// program that enables `f16` on a device without it (WARP and lavapipe may lack it; every Metal device has it).
    pub const fn on(self, shader_f16: bool) -> Self {
        if shader_f16 { self } else { Self::Off }
    }

    /// Its name, as the sandbox's `--half-precision` and the logs give it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Off => "off",
            Self::Upscaler => "upscaler",
            Self::Character => "character",
            Self::Both => "both",
        }
    }
}

/// What a renderer is created with, fixed for its lifetime: the parts of a quality tier that
/// build pipelines and buffers. Apps take them from the active tier
/// ([`QualityTier::render_settings`](crate::quality::QualityTier::render_settings)) and make a new
/// renderer when the tier changes. The render scale is not among them: it can change every frame
/// ([`Renderer::set_render_scale`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct RenderSettings {
    pub msaa: Msaa,
    /// Writes the scene prepass's velocity without temporal AA, which writes it anyway, for
    /// whatever reads [`PrepassTargets::velocity`] instead. Off by default: nothing else does.
    pub scene_velocity: bool,
    /// Temporal AA and upsampling (M1 R7, the [`temporal`] module): the
    /// projection jitters, and a resolve accumulates the frames at the target's size, which
    /// also upsamples a scene drawn below render scale 1. The desktop tiers turn it on with MSAA
    /// off; it composes with MSAA, which then resolves first.
    pub temporal: bool,
    /// Bloom's half-size levels: 5 runs from ½ to 1/32 of the scene (spec §5.12), and quality
    /// tiers cut it on Mobile-Low. 0 turns bloom off; more than
    /// [`MAX_BLOOM_LEVELS`](crate::MAX_BLOOM_LEVELS) is clamped.
    pub bloom_levels: u32,
    /// How local lights reach the shading: clustered on desktop tiers, per-object lists on
    /// mobile ones. Either runs on every backend.
    pub light_path: LightPath,
    /// The most local lights a frame draws once culled to the view; the nearest are kept
    /// (spec §3.4 budgets 64 on desktop and 8 on mobile). 0 turns local lights off; more than
    /// [`MAX_LIGHTS`](crate::MAX_LIGHTS) is clamped.
    pub max_lights: u32,
    /// The sky cube's size and update rate, and the cirrus layer (see the `sky` module).
    pub sky: SkySettings,
    /// The environment shader's specular model (see the `environment` module).
    pub environment: EnvironmentSettings,
    /// The key light's shadows (M1 R4, the [`shadows`](crate::shadows) module): its cascades
    /// and each character's own shadow. `None` draws none: no maps, no passes, and shaders
    /// compiled as they were without shadows.
    pub shadows: Option<ShadowSettings>,
    /// What the screen effects spend (M1 P3, the [`post`](crate::post) module): the radial
    /// blur's taps per pixel.
    pub post_effects: PostEffectSettings,
    /// Post's variants built with the renderer, ahead of the frames that draw them (the
    /// [`post`](crate::post) module's "Building the variants"): by default
    /// [`PostVariants::COMPOSITING`], the compositing layers, sharpening and characters' bloom,
    /// which time of day and the player turn on at any time. The screen effects' variants wait
    /// for [`Renderer::prewarm_post`]. [`PostVariants::NONE`] builds the plain variants alone, for
    /// an app whose frames never draw a layer (the sandbox's `--plain-post`).
    pub post_variants: PostVariants,
    /// Foliage's wind levels, alpha-to-coverage under MSAA and translucency (M1 W6, the
    /// [`foliage`] module).
    pub foliage: FoliageSettings,
    /// The foliage field's levels and draw cap, and whether it draws (M6 G2a, the
    /// [`foliage_field`](crate::foliage_field) module).
    pub foliage_field: FieldSettings,
    /// Grass's interaction buffer (M6 W15b, the [`grass_trail`](crate::grass_trail) module): its texels and
    /// extent, or on a tier without one the nearest bodies the field's vertex stages push plants from. Nothing of
    /// it is built without a zone whose field has grass.
    pub grass_trail: GrassTrailSettings,
    /// Deep snow's press in that buffer (M6 V8a, the [`snow_press`](crate::snow_press) module): its texels over
    /// the trail's extent. Nothing of it is made without a load that declares a cover.
    pub snow_press: SnowPressSettings,
    /// How many of the wind field's volumes the tier's readers take (M6 Y1, the [`wind`](crate::wind)
    /// module): the GPU's loop is a pipeline constant every reader of the air takes.
    pub wind: WindSettings,
    /// How much rain, snow, hail and dust fall (M6 W6 and Y5, the [`precipitation`](crate::precipitation)
    /// module): drops a layer draws at its full density, whether rain splashes and hail hops, far sheets a
    /// layer, whether drops curl, and which kinds draw.
    pub precipitation: PrecipitationSettings,
    /// The light beams' slots of view (M6 V10, the [`beams`](crate::beams) module): see [`BeamSettings::cap`].
    /// Nothing of them is built without a beam or a load that declares them.
    pub beams: BeamSettings,
    /// Froxel fog (M6 V14a, the [`froxels`](crate::froxels) module): the air lit through the shadow cascades and by
    /// the local lights over the analytic fog, on a frame that asks ([`FramePacket::froxels`]), with fog, under
    /// [`Self::temporal`], whose scene prepass gives its composite the depth. The tier's `volumetric_fog`: the
    /// desktops'. Off by default; nothing of it is built until a load declares it or a frame lights it.
    pub froxels: bool,
    /// The water's surface (M6 W3b, the [`water`](crate::water) module): whether it reads the scene's depth,
    /// what it reflects, its ripple layers, sparkles and bed band. Nothing of it is built without a body.
    pub water: WaterSettings,
    /// How terrain draws (M6 W13a, the [`terrain`](crate::terrain) module): its patches, levels, morph and
    /// pages.
    pub terrain: TerrainSettings,
    /// How many local fog volumes a frame draws, and whether they thin with height (M6 V2, the [`fog`](crate::fog)
    /// module's "Fog volumes"): pipeline constants every fogged pipeline takes once a frame draws volumes.
    pub fog_volumes: FogVolumeSettings,
    /// What rain does to surfaces (M6 W7, the [`rain_surfaces`](crate::rain_surfaces) module): the ring
    /// layers a puddle walks and whether walls streak, inside the wet surfaces.
    pub rain_surfaces: RainSurfaceSettings,
    /// What the weather's cover draws (M6 V5, the [`cover_surfaces`](crate::cover_surfaces) module): whether snow,
    /// sand and frost lie on the environment's surfaces, and how strongly snow and frost glint.
    pub cover_surfaces: CoverSurfaceSettings,
    /// What ice draws (M6 V6, the [`ice_surfaces`](crate::ice_surfaces) module): whether a frozen water body draws
    /// as ice, and the parallax layers under its top.
    pub ice_surfaces: IceSurfaceSettings,
    /// Screen-space reflections (M6 W10, the [`screen_reflections`](crate::screen_reflections) module): half the
    /// scene's size on Desktop-High, a quarter on Desktop-Low, off on the phones and by default. They trace only
    /// under temporal AA's own resolve, whose history they read; off, nothing is built and every pipeline is as it
    /// was without them.
    pub screen_reflections: ScreenReflections,
    /// The characters mirrored in water (M6 W11, the [`planar_reflection`](crate::planar_reflection) module): on
    /// Mobile-High, which traces no reflections, the frame's characters drawn again through the water's plane at
    /// half the scene's size, which the water reads over its probe. Mirrors require per-object lights
    /// and no screen-space tracing. Off by default.
    pub planar_reflection: bool,
    /// Ambient occlusion (M1 W5, the [`ambient`](crate::ambient) module): capsule AO from the
    /// characters' bodies, and GTAO. Off draws none: no passes, and shaders compiled as they were
    /// without it.
    pub ambient_occlusion: AmbientOcclusion,
    /// The reflection cube a probe grid's environment specular reads (M1 W5): the sky cube's
    /// prefiltered mips. Made only with environment specular on.
    pub reflections: ReflectionSettings,
    /// How large 3D insets' pictures and scenes are (M3 U6, the [`inset`](crate::inset) module).
    pub inset: InsetSettings,
    /// What of depth of field it has (M5 L8, `post`'s `focus` module): the main view's focus, drawn only with
    /// [`Self::temporal`] ([`DepthOfFieldSettings::with_temporal`]), and insets' soft backdrops. Off by default.
    pub depth_of_field: DepthOfFieldSettings,
    /// How large effects' bends' offsets are (M5 L6, the `vfx` module's `distortion`): half post's input on the
    /// desktop tiers, a quarter on Mobile-High. Off by default, and on Mobile-Low: no pipeline, target or pass,
    /// whatever a frame's effects ask.
    pub distortion: DistortionResolution,
    /// How a scene drawn smaller than the target reaches it without temporal AA (M5 L14, `post`'s `upscale`
    /// module): bilinear in post's fused pass, the default, or the edge-adaptive upscale and sharpen after it,
    /// the phone tiers'. A renderer with [`Self::temporal`] ignores it, as its resolve upsamples.
    pub upscaler: Upscaler,
    /// Light shafts from a low sun (M5 L13, `post`'s `shafts` module): where a day's key asks for them, bloom's
    /// top up level adds a screen-space march over the sky toward the sun. They read the scene prepass's depth,
    /// which runs for them on the frames that draw them where nothing else reads it (Mobile-High since M6 F3):
    /// their three pipelines, and the prepass's, build with the renderer where this is on, and none otherwise.
    /// Off by default.
    pub shafts: bool,
    /// Eye adaptation (M6 V4, `post`'s `adaptation` module): post measures each frame it reads and steps an offset
    /// from the authored exposure toward it, within ±0.75 EV, by the presentation clock; its one compute pipeline
    /// builds with the renderer where this is on, and none otherwise. Off by default, as the goldens and most GPU
    /// tests draw: the authored exposure alone.
    pub adaptation: bool,
    /// Glare (M6 V15, `post`'s `glare` module): a star of the tier's arms about the frame's brightest points, made
    /// in bloom's up pass at the level of 90 to 180 rows (`glare::level`); its one pipeline, that pass's twin,
    /// builds with the renderer where this is on, and none otherwise. Off by default, as the goldens before it draw.
    pub glare: GlareSettings,
    /// Whether the shafts take the moon as their source while the sun is down and the moon up (M6 V10, the
    /// `shafts` module's "Where the light is"): no new pass or pipeline, the same march from the moon's disc.
    /// Off by default, and with [`Self::shafts`] off it changes nothing.
    pub moon_shafts: bool,
    /// What view culling does (review RA-O01, M5 D3, the `view_cull` module): every view culls the
    /// instances it draws by their bounds, which changes no pixel, and by the tier's distance and
    /// size ([`Self::culling`]). On by default; only tests and the bench set
    /// [`CullingMode::FrustumOnly`] or [`CullingMode::Off`], for comparisons and triage.
    /// [`RenderStats::view_culling`] counts what it culled.
    pub view_culling: CullingMode,
    /// The tier's distance and size culling (M5 D3): none by default, as the goldens draw.
    pub culling: CullingThresholds,
    /// Levels of detail (M5 D4, the `levels` module): each view draws an instance at the coarsest of
    /// its mesh's cooked levels whose error covers at most 2^bias output pixels (a cascade, a quarter
    /// of its texel × 2^bias). On with no bias by default; the tiers give their `lod_bias`, the
    /// thermal ladder adds to it ([`Renderer::set_rung_lod_bias`]), and
    /// [`LevelsMode::Off`](crate::LevelsMode::Off) draws level 0 alone, for older scenes.
    /// [`RenderStats::levels`] counts the main view's switches.
    pub levels: LevelSettings,
    /// Instanced runs (M5 D2, the `draw::runs` module): equal neighbours in a view's draw list draw
    /// as one call of several instances. By default every view forms them in the groups it sorts
    /// (the shadow views, the main view, the scene prepass and the insets; the main view and the
    /// insets draw opaque surfaces a call a draw, a Metal finding), which draws what a call a
    /// draw draws, byte for byte, and whose runs don't depend on the order instances were placed in;
    /// none, or the shadow views' alone, are for the test that compares them and for the bench.
    /// [`RenderStats::runs`] says what they made.
    pub draw_runs: DrawRuns,
    /// The characters' capsules by cluster (M5 L18, the `lights` module's `capsule_bins`): each
    /// pixel walks only the shadow and AO capsules that can reach its cluster, and each list holds
    /// 64 capsules instead of 16. It draws the same bytes as the lists taken whole with the same capsules.
    /// On by default; only tests and the bench turn it off, for comparisons.
    pub capsule_bins: bool,
    /// Where the main pass's depth comes from (M5 D10): [`MainDepth::Own`], every tier's own, keeps the pass as
    /// it was (the desktops give Metal's integrated GPUs the other through `by_gpu`, M6 F5b); [`MainDepth::FromPrepass`], which a renderer takes only with temporal AA and
    /// one sample ([`Self::main_depth_from_prepass`]) on a device with 32-bit depth and a stencil, and a
    /// frame only where it can, tests `Equal` against the scene prepass's, keeping ties by the stencil
    /// (M6 F5).
    pub main_depth: MainDepth,
    /// The measurement switches for the anime character pixel (M6 B6, the `measure` module): set only by
    /// a dev sandbox's flags, to price a term of the pixel, never by a tier. The default, every switch off,
    /// builds the shipping pipelines exactly.
    #[doc(hidden)]
    pub character_switches: CharacterSwitches,
    /// The measurement switches for the sun's shadow receiving (M6 S3, `measure::ShadowSwitches`): set only by
    /// a dev sandbox's flags, to split receiving's cost or count its lookups by path, never by a tier. The
    /// default, every switch off, builds the shipping pipelines exactly; `paths` builds the measurement
    /// counters, as [`Self::measure_probe_paths`] does.
    #[doc(hidden)]
    pub shadow_switches: ShadowSwitches,
    /// The measurement counters (M6 B6): the character and hull pixels the main view shows, and the phones'
    /// edge upscaler's wholly flat 32-pixel groups, counted on the GPU and read back a few frames late
    /// ([`RenderStats::measured`]). Off by default and on every tier: on, it builds two compute pipelines
    /// and adds their passes, which keep scene colour and the character IDs alive until they run, so a
    /// timed run leaves it off.
    #[doc(hidden)]
    pub measure_pixels: bool,
    /// The unseen draws' counter (M6 J7, the `unseen` module): of the main view's depth-writing surface
    /// draws, those no sample of which survives the frame's finished depth, tested with an occlusion query
    /// each in a depth-only pass after the main pass and read back a few frames late
    /// ([`RenderStats::unseen`]). A measurement switch in B6's style, set only by a dev sandbox's
    /// `--measure-occlusion`: off by default and on every tier; on, it builds a pipeline per vertex layout,
    /// adds the pass and stores the main pass's depth, so a timed run leaves it off.
    #[doc(hidden)]
    pub measure_occlusion: bool,
    /// The interface and debug draw in passes of their own on a frame that upscales along edges, rather than in
    /// the sharpen's (M6 F1, the `overlays` module): a measurement switch in B6's style, set only by a dev
    /// sandbox's `--measure-unfolded-overlays`, so the phones' `gpu ui` row reads again and the upscaler's time
    /// leaves them out. Off by default and on every tier; the frame is the same to the byte either way.
    #[doc(hidden)]
    pub measure_unfolded_overlays: bool,
    /// How temporal AA's resolve lays out its frame (M6 F6, the `temporal` module): a measurement switch in B6's
    /// style, set only by a dev sandbox's `--resolve-outputs`. [`ResolveOutputs::Inline`], every tier's, works the
    /// responsive mask out inside the resolve and draws the effects after it with no whole-frame copy;
    /// [`ResolveOutputs::Separate`] keeps the frame before F6, the mask's pass and the copy, to price them. The
    /// frame is the same to the byte either way, and each builds two pipelines.
    #[doc(hidden)]
    pub resolve_outputs: ResolveOutputs,
    /// How the draws after temporal AA's resolve lay out their render passes (M6 Y5c, the `after_resolve` module): a
    /// measurement switch in B6's style, set only by a dev sandbox's `--after-resolve-passes`.
    /// [`AfterResolvePasses::One`], every tier's, draws froxel fog's composite, the effects, the rain and the beams in
    /// one render pass; [`AfterResolvePasses::Split`] keeps a pass a family, as before Y5c, to price the merge and
    /// read each family's GPU row. The frame is the same to the byte either way.
    #[doc(hidden)]
    pub after_resolve_passes: AfterResolvePasses,
    /// Which temporal upscaler runs in the resolve's place under [`Self::temporal`] (M6 W17a, [`TemporalUpscaler`]):
    /// temporal AA's own resolve, every tier's, or MetalFX's temporal scaler, a tier's or its GPU family's choice
    /// that the quality settings resolve to TAAU while dynamic resolution is on. A device without MetalFX's
    /// temporal scaler ([`GpuCaps::metal_fx`](sapphire_rhi::GpuCaps::metal_fx)) runs TAAU whatever this asks,
    /// with a warning, and [`TemporalStats::fallback`] says why. Without [`Self::temporal`] nothing runs.
    pub temporal_upscaler: TemporalUpscaler,
    /// Why a MetalFX scaler these settings asked for gave way, if the quality settings resolved it away
    /// ([`Quality::fixed_size`](crate::quality::Quality::fixed_size), M6 W17a): carried so the renderer made with
    /// them says what it was asked for. `None` from a tier.
    pub upscaler_fallback: Option<UpscalerFallback>,
    /// The characters draw in a character prepass of their own as well as in the scene prepass, as before M6 F4,
    /// rather than once, first in the scene prepass (`shares_characters`): a measurement switch in B6's style,
    /// set only by a dev sandbox's `--character-prepass separate`, so a timed run prices F4's pass against the
    /// two before it. Off by default and on every tier. The frame is the same either way but where a listed
    /// character's surface ties exactly in depth: there the character section's order decides the scene
    /// prepass's targets (against another instance the character, drawn first; among the listed characters'
    /// own surfaces, that section's order), where apart the scene prepass's own order decided (spec §5.12,
    /// "As built (M6 F4)").
    #[doc(hidden)]
    pub measure_separate_prepasses: bool,
    /// The effects' view test (M6 E1, `Vfx::test_view`): a live effect whose bound misses the main view draws
    /// nothing, and a frame whose effects all miss it draws as one with none, with no pass after temporal AA's
    /// resolve and no display frame. On by default and on every tier; off, set only by a dev sandbox's
    /// `--effects-view-test off`, restores the path before it, every effect drawn, to price the test. The frame
    /// is the same to the byte either way: the bound holds everything an effect draws.
    #[doc(hidden)]
    pub effects_view_test: bool,
    /// Which fog volumes a ray skips where it can't reach them (M6 W28b, [`FogVolumeSkip`], the
    /// [`fog`](crate::fog) module's "Fog volumes"): [`FogVolumeSkip::View`] by default and on every tier; the others,
    /// set only by a dev sandbox's `--fog-volume-skip off|rays`, price each test. The frame is the same to the byte
    /// under all three. Off is a pipeline constant, so fixed for a renderer's life.
    #[doc(hidden)]
    pub fog_volume_skip: FogVolumeSkip,
    /// Holding the scene under modal screens (M6 F7, the `held` module): a frame whose packet asks
    /// ([`FramePacket::hold_scene`]) puts the last frame post drew back under its interface and records no pass
    /// of the world's, and the held frame's pipeline is built with the interface's. On by default and on every
    /// tier; off, set only by a dev sandbox's `--hold-under-menus off`, no packet holds and nothing of it is
    /// built: every frame is drawn as before F7, to price the hold. A held frame is the frame it holds to the
    /// bit, under this frame's interface.
    #[doc(hidden)]
    pub hold_scene: bool,
    /// Which programs build in half precision (M6 P7, [`HalfPrecision`]): the phones' edge upscale, the anime
    /// character's colour assembly, both or neither. Off by default and on every tier until the timed sitting
    /// reads the kill lines; a device without `shader_f16` takes it off whatever it asks, with a warning, and
    /// [`RenderStats::half_precision`] says what was taken.
    pub half_precision: HalfPrecision,
    /// The probe grid's lookup through the relight's cell classes (M6 E3, the [`ambient`](crate::ambient)
    /// module): on by default and on every tier. Off is that package's arm, set only by a dev sandbox's
    /// `--probe-cell-classes off`: the lookup and the relight as they were before it, to the byte, for its
    /// probe's before. Fixed for a renderer's life.
    #[doc(hidden)]
    pub probe_cell_classes: bool,
    /// How the readers of the shelter map take the four texels its filter reads (M6 V5d, [`ShelterRead`], the
    /// [`precipitation`](crate::precipitation) module's "The surfaces' filtered read in one gather"):
    /// [`ShelterRead::Gather`] by default and on every tier. [`ShelterRead::Loads`] is that package's arm, set only by
    /// a dev sandbox's `--shelter-read loads`: four loads as before it, to price the gather. The frame is the same to
    /// the byte under both. Its constant rides the receivers' constants, so it takes shadows to act, and it is fixed
    /// for a renderer's life.
    #[doc(hidden)]
    pub shelter_read: ShelterRead,
    /// Reflection probes shown under a cover composed over frames (M6 E4,
    /// [`Renderer::set_reflection_probes_covered`]): on by default and on every tier. Off is that package's arm, set
    /// only by a dev sandbox's `--probe-show all`: every set composed whole on the frame it's shown, as compositions
    /// were before it, to the byte, for the timed unit's before.
    #[doc(hidden)]
    pub spread_probe_shows: bool,
    /// The probe grid's lookups by path (M6 E3): the environment's and foliage's pipelines take
    /// `MEASURE_PROBE_PATHS`, so each opaque pixel that reads the grid per pixel writes its lookup's path into
    /// scene colour's alpha, and the measurement counters ([`Self::measure_pixels`]'s, built for either) count
    /// it into [`RenderStats::measured`]. Set only by a dev sandbox's `--measure-probe-paths`, never by a tier.
    /// Apart from `measure_pixels` because the path in the alpha moves what reads scene colour's alpha as the
    /// character mask where MSAA resolves an edge: the character pixel's counters and post's mask, so a run
    /// with it on reads its probe rows alone.
    #[doc(hidden)]
    pub measure_probe_paths: bool,
    /// The sky's pixels under a whole storm deck (M6 W4c): the sky's main-pass pipelines take `MEASURE_SKY_DECK`, so
    /// each sky pixel writes 16 into scene colour's alpha, 17 in a 2 × 2 quad the deck covers whole, and the
    /// measurement counters (built for it) count them into [`RenderStats::measured`]'s `sky_pixels` and
    /// `sky_pixels_whole_deck`. Set only by a dev sandbox's `--measure-sky-deck`, never by a tier; a counted run's,
    /// never a timed or captured one's. Under MSAA (Mobile-High) the resolve averages the marks at the sky's edges into
    /// other paths' bands, so its counts there are off at those edges; the probe's tiers draw without it.
    #[doc(hidden)]
    pub measure_sky_deck: bool,
    /// The kept draw list (M6 J6b, the `scene` module's `patch`): an instance added, removed or given another mesh
    /// patches the scene's draw list in place, and only the records that changed are uploaded. On by default and on
    /// every tier; off, set only by a dev sandbox's `--draw-list rebuild`, restores the path before it, every change
    /// rebuilding the list whole and uploading all its records, a mesh upload too, to price the patch. The frame is
    /// the same to the byte either way: a patched list is the list a rebuild makes, record for record.
    #[doc(hidden)]
    pub patch_draw_list: bool,
    /// Stateless particles drawn at most (M6 N8b, `QualityTier::stateless_particles`): the frame's stateless
    /// instances take their slots nearest first, and past it the farthest are left out, counted
    /// ([`VfxRenderStats::stateless_particles_left_out`]). Fixed for a renderer's life.
    pub stateless_particles: u32,
}

impl RenderSettings {
    /// Whether the scene prepass draws the characters' depth and IDs too (M6 F4): where the frame reads it
    /// ([`Self::reads_scene_prepass`]: the desktop tiers and Mobile-High), the listed characters draw once, first in
    /// that pass, rather than again in a character prepass of their own, unless a measurement asks for the two
    /// ([`Self::measure_separate_prepasses`]). Mobile-Low, which draws no scene prepass, keeps its character prepass,
    /// and so does a frame whose scene prepass nothing reads (Mobile-High's frames without light shafts, M6 F3).
    pub(crate) fn shares_characters(&self) -> bool {
        self.reads_scene_prepass() && !self.measure_separate_prepasses
    }

    /// Whether the main pass may load the scene prepass's depth (M5 D10): asked for, and the prepass
    /// is single-sampled at the scene's size as the main pass is, and runs on every frame, which
    /// temporal AA reads. A renderer that may, on a device with 32-bit depth and a stencil (M6 F5), builds
    /// each depth-writing surface's and hull's main pass pipeline twice, the second testing `Equal`, the
    /// stencil's tie bit and writing no depth, and gives the scene's depth that stencil; one that may not
    /// builds what it did before.
    pub fn main_depth_from_prepass(&self) -> bool {
        self.main_depth == MainDepth::FromPrepass && self.temporal && self.msaa.sample_count() == 1
    }

    /// Whether terrain's quarters take light lists (M6 W13d): on the per-object path, with the tier's
    /// [`TerrainSettings::object_lights`]. Its main-pass pipelines are built a second time with the walk
    /// (`terrain::override_constant::OBJECT_LIGHTS`) only then, so the clustered path's are as before.
    pub(crate) fn terrain_object_lights(&self) -> bool {
        self.light_path == LightPath::PerObject && self.terrain.object_lights
    }

    /// The receivers' constants (`ShadowSettings::constants`, with the shadow switches'), and the shelter read's
    /// (M6 V5d, [`Self::shelter_read`]), which rides them because every pipeline that reads the shelter is a
    /// receiver: none while shadows are off.
    pub(crate) fn receiver_constants(&self) -> Option<crate::shadows::ReceiverConstants> {
        self.shadows.map(|shadows| {
            let mut constants = shadows.constants(&self.shadow_switches);
            constants.extend(self.shelter_read.constants());
            constants
        })
    }

    /// Whether the scene prepass writes velocity: temporal AA reads it, and nothing else in the
    /// frame does, so Mobile-High's light shafts go without.
    pub(crate) fn writes_velocity(&self) -> bool {
        self.temporal || self.scene_velocity
    }

    /// Whether the frame reads the scene prepass, so its pipelines are worth building: temporal AA and
    /// what draws after its resolve do, and so do GTAO, light shafts (M6 F3: on Mobile-High, where nothing else
    /// does, it runs on the frames that draw them alone) and whatever asked for its velocity. A pass that
    /// comes and goes has it built when it comes ([`Renderer::keep_scene_prepass`]).
    pub(crate) fn reads_scene_prepass(&self) -> bool {
        self.writes_velocity() || self.ambient_occlusion.gtao.is_some() || self.shafts
    }

    /// How the environment reads a probe grid (M6 E3): through the cell classes unless the arm asks
    /// otherwise, its paths marked where the counters count them.
    pub(crate) fn grid_reading(&self) -> crate::ambient::GridReading {
        crate::ambient::GridReading {
            classes: self.probe_cell_classes,
            count_paths: self.measure_probe_paths,
        }
    }
}

impl Default for RenderSettings {
    /// The desktop tiers' settings with 4× MSAA instead of temporal AA, and without shadows or
    /// ambient occlusion: what the golden scenes from before M1 R7 pin (`--aa msaa`, `--shadows
    /// off` since M1 R4 and `--ao off` since W5) and most GPU tests draw with, since a single
    /// frame shows them completely.
    fn default() -> Self {
        Self {
            msaa: Msaa::default(),
            scene_velocity: false,
            temporal: false,
            bloom_levels: 5,
            light_path: LightPath::Clustered,
            max_lights: 64,
            sky: SkySettings::default(),
            environment: EnvironmentSettings::default(),
            shadows: None,
            post_effects: PostEffectSettings::default(),
            post_variants: PostVariants::COMPOSITING,
            foliage: FoliageSettings::default(),
            foliage_field: FieldSettings::default(),
            grass_trail: GrassTrailSettings::default(),
            snow_press: SnowPressSettings::default(),
            wind: WindSettings::default(),
            precipitation: PrecipitationSettings::default(),
            beams: BeamSettings::default(),
            froxels: false,
            water: WaterSettings::default(),
            terrain: TerrainSettings::default(),
            fog_volumes: FogVolumeSettings::default(),
            rain_surfaces: RainSurfaceSettings::default(),
            cover_surfaces: CoverSurfaceSettings::default(),
            ice_surfaces: IceSurfaceSettings::default(),
            screen_reflections: ScreenReflections::Off,
            planar_reflection: false,
            ambient_occlusion: AmbientOcclusion::OFF,
            reflections: ReflectionSettings::default(),
            inset: InsetSettings::default(),
            depth_of_field: DepthOfFieldSettings::OFF,
            distortion: DistortionResolution::Off,
            upscaler: Upscaler::Bilinear,
            shafts: false,
            adaptation: false,
            glare: GlareSettings::OFF,
            moon_shafts: false,
            view_culling: CullingMode::On,
            culling: CullingThresholds::NONE,
            levels: LevelSettings::ON,
            draw_runs: DrawRuns::default(),
            capsule_bins: true,
            main_depth: MainDepth::default(),
            character_switches: CharacterSwitches::SHIPPING,
            shadow_switches: ShadowSwitches::SHIPPING,
            measure_pixels: false,
            measure_occlusion: false,
            measure_unfolded_overlays: false,
            resolve_outputs: ResolveOutputs::Inline,
            after_resolve_passes: AfterResolvePasses::One,
            temporal_upscaler: TemporalUpscaler::Taau,
            upscaler_fallback: None,
            measure_separate_prepasses: false,
            effects_view_test: true,
            fog_volume_skip: FogVolumeSkip::View,
            hold_scene: true,
            half_precision: HalfPrecision::Off,
            probe_cell_classes: true,
            shelter_read: ShelterRead::Gather,
            spread_probe_shows: true,
            measure_probe_paths: false,
            measure_sky_deck: false,
            patch_draw_list: true,
            stateless_particles: 24_000,
        }
    }
}

/// Why a setting that builds the edge upscale in half is refused where the frame doesn't upscale along edges.
pub(crate) const HALF_UPSCALE_NEEDS_EDGE: &str =
    "builds the edge upscale in half only where the upscaler is `Edge`";

impl RenderSettings {
    /// Checks every setting with a range, returning the field and what is wrong. A tier's table runs these
    /// too, so this is what reaches a renderer made with no table.
    fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        self.sky.validate()?;
        self.culling.validate()?;
        self.levels.validate()?;
        if let Some(shadows) = &self.shadows {
            shadows.validate()?;
        }
        self.post_effects.validate()?;
        self.foliage.validate()?;
        self.water.validate()?;
        self.foliage_field.validate()?;
        self.grass_trail.validate()?;
        self.snow_press.validate()?;
        self.fog_volumes.validate()?;
        self.ambient_occlusion.validate()?;
        self.reflections.validate()?;
        self.inset.validate()?;
        self.upscaler.validate()?;
        // M6 P7: the half upscale is the edge upscale's, so a frame that upscales otherwise would build nothing.
        if self.half_precision.upscaler() && !self.upscaler.edge() {
            return Err(("half_precision", HALF_UPSCALE_NEEDS_EDGE));
        }
        Ok(())
    }
}

/// What recording the passes that draw meshes costs against one that draws a triangle
/// ([`crate::graph::PassBuilder::weight`]), in a fight's and the town's frames on an M5: the main
/// pass and the scene prepass 30–45 µs, a shadow cascade and the uploads 10–20, the characters' 7,
/// the others up to 5.
pub(crate) mod pass_weight {
    pub const SCENE: u32 = 8;
    /// A shadow cascade's, and the uploads'.
    pub const MAP: u32 = 4;
    pub const CHARACTERS: u32 = 2;
}

/// The smallest render scale: a quarter of the target's width and height.
pub const MIN_RENDER_SCALE: f32 = 0.25;

/// The size the scene renders at for a target of `size` at render `scale`: each side rounded to
/// the nearest pixel, at least 1 and at most the target's. `scale` is clamped to
/// [`MIN_RENDER_SCALE`]..=1 (1 when it isn't finite), so 1 is exactly the target's size.
pub fn scaled_size((width, height): (u32, u32), scale: f32) -> (u32, u32) {
    let scale = clamp_render_scale(scale);
    let side = |pixels: u32| ((pixels as f32 * scale).round() as u32).clamp(1, pixels.max(1));
    (side(width), side(height))
}

fn clamp_render_scale(scale: f32) -> f32 {
    if scale.is_finite() { scale.clamp(MIN_RENDER_SCALE, 1.0) } else { 1.0 }
}

/// Errors from renderer setup and mesh uploads.
#[derive(Debug, thiserror::Error)]
pub enum RenderError {
    #[error("invalid mesh: {0}")]
    InvalidMesh(#[from] MeshError),
    #[error("mesh has {vertices} vertices; at most 2^24 are portable")]
    MeshTooLarge { vertices: usize },
    #[error("mesh pool is out of room for {0}")]
    MeshPoolFull(&'static str),
    #[error("{0:?} can't be rendered to on this device")]
    NotRenderable(wgpu::TextureFormat),
    #[error("{0:?} can't be sampled with linear filtering on this device")]
    NotFilterable(wgpu::TextureFormat),
    #[error("{format:?} does not support {samples}x MSAA on this device")]
    UnsupportedMsaa { format: wgpu::TextureFormat, samples: u32 },
    #[error("invalid material: {0}")]
    InvalidMaterial(#[from] MaterialError),
    #[error("texture slot `{slot}` binds {id}, which the material's textures don't include")]
    MissingTexture { slot: &'static str, id: AssetId },
    #[error(
        "texture slot `{slot}` was cooked against a texture with swizzle `{expected}`, but the texture \
         bound has `{found}`; recook the material with its textures' cook"
    )]
    TextureSwizzle { slot: &'static str, expected: String, found: String },
    #[error("texture slot `{slot}` holds linear data, but the texture bound is sRGB ({format:?})")]
    SrgbData { slot: &'static str, format: wgpu::TextureFormat },
    #[error("{0:?} was not uploaded to this renderer")]
    UnknownMaterial(MaterialHandle),
    #[error("{0:?} was not uploaded to this renderer")]
    UnknownMesh(MeshHandle),
    #[error("a mesh adoption names one handle more than once")]
    RepeatedMeshAdoption,
    /// A variant draws its base's mesh (M6 W19, [`Renderer::upload_mesh_variant`]): replace the base, and the
    /// variant follows it, or upload another variant.
    #[error("{0:?} is a variant, which draws its base's mesh: replace its base instead")]
    VariantReplaced(MeshHandle),
    /// A mesh variants draw over can't be replaced by one with another number of material slots, which their
    /// slots are by.
    #[error("variants draw over this mesh's {slots} material slots, and its replacement has {found}")]
    VariantSlots { slots: usize, found: usize },
    /// A variant names a slot its base hasn't, or one twice.
    #[error("a variant names slot {slot} of a mesh with {slots}, or names it twice")]
    VariantSlot { slot: u32, slots: usize },
    #[error("a material adoption names one handle more than once")]
    RepeatedMaterialAdoption,
    #[error("a {from} material can't be updated into a {to} one")]
    MaterialFamilyChanged { from: MaterialFamily, to: MaterialFamily },
    #[error("the {0} family's material buffer is full")]
    MaterialPoolFull(MaterialFamily),
    #[error("the mesh has {slots} material slots, but {handles} materials were given")]
    MaterialCount { slots: usize, handles: usize },
    #[error("meshes don't draw with {0} materials")]
    NotDrawable(MaterialFamily),
    #[error(
        "the mesh has foliage materials but no foliage stream; cook it with foliage import settings \
         (`sapphire_pipeline::bake::foliage`)"
    )]
    NoFoliageStream,
    #[error("foliage materials draw on static meshes only, and this mesh is skinned or morphed")]
    DeformedFoliage,
    #[error(
        "material slot {slot:?} names material asset {id}, which wasn't uploaded; the asset server \
         loads it before the mesh, for `upload_material` and then `upload_slot_materials`"
    )]
    UnresolvedMaterial { slot: String, id: AssetId },
    /// A raise, a lower or a rewrite of a texture's level asked for what the texture can't take
    /// ([`Renderer::raise_texture`]).
    #[error("texture: {0}")]
    Texture(#[from] TextureError),
    /// A raise staged off the frame's thread didn't land ([`Renderer::land_raise`]): none was staged for the
    /// texture, its staging outlasted a capture's wait, or the texture's top moved since it was staged.
    #[error("texture {0}'s staged raise was dropped")]
    RaiseDropped(AssetId),
    #[error("the probe grid's {bricks} bricks don't fit this device's atlas, buffers or dispatches")]
    ProbeGridTooLarge { bricks: u32 },
    #[error(
        "{probes} reflection probes of {keys} keys, {size} texels a side, don't fit this device's textures"
    )]
    ReflectionProbesTooLarge { probes: u32, keys: u32, size: u32 },
    #[error("{0:?} were not uploaded to this renderer")]
    UnknownReflectionProbes(ReflectionProbesHandle),
    /// A [`RenderSettings`] field holds a value out of its range ([`ShadowSettings::validate`] and its
    /// fellows; a tier's table refuses the same values, with the tier's name).
    #[error("{field} {problem}")]
    InvalidSettings { field: &'static str, problem: &'static str },
    /// [`RenderSettings::shadows`] is in range and asks for a map past this device's limit, which
    /// only the device can say. Nothing shrinks it behind the caller's back: asking again for less
    /// is the caller's choice.
    #[error("the shadow {map} would be {width} × {height} texels, past this device's {limit} a side")]
    ShadowMapTooLarge { map: &'static str, width: u32, height: u32, limit: u32 },
    /// A water surface given to [`Renderer::upload_water`] whose parts don't agree.
    #[error("invalid water surface: {0}")]
    InvalidWater(&'static str),
    /// A renderer draws at most [`water::MAX_BODIES`](crate::water::MAX_BODIES) water bodies at once.
    #[error("the renderer draws at most {0} water bodies")]
    WaterBodies(usize),
    /// The GPU device was lost before or while the renderer was made
    /// ([`GpuContext::is_lost`]): what it built is dead. Recover as `GpuContext`'s docs say.
    #[error("the GPU device was lost")]
    DeviceLost,
}

/// The character prepass's name in the frame graph (M1 C5): the characters' depth and IDs, on
/// every tier.
pub const CHARACTER_PREPASS: &str = "character prepass";
/// The scene prepass's name in the frame graph (M1 R2): every opaque instance's depth, normals
/// and velocity, where something reads them (temporal AA).
pub const SCENE_PREPASS: &str = "scene prepass";
/// The prepasses, which spec §3.3's "Culling + prepass" row budgets.
pub const PREPASSES: [&str; 2] = [CHARACTER_PREPASS, SCENE_PREPASS];

/// What a scene prepass that runs without its pipelines says.
const SCENE_PREPASS_READ: &str =
    "a pass that reads the scene prepass needs Renderer::keep_scene_prepass first";
/// The main pass's name in the frame graph: every family's opaque, alpha-tested and transparent
/// surfaces, their outlines and the sky, forward lit. The overlay and the bench time it against
/// spec §3.3's "Forward opaque" row (3.5 ms on Desktop-Low, 8 ms on Mobile-Low).
pub const MAIN_PASS: &str = "main";

/// The frame graph pass that writes a held frame's uploads (M6 F7): the interface's alone.
pub const HELD_UPLOADS_PASS: &str = "held uploads";

/// What the renderer's own CPU work took last frame, by span: readings for the bench's CPU table, kept apart from
/// [`RenderStats`]' counters, which compare exactly (M6 E1, J6). Each is two clock reads around its work, and
/// changes nothing drawn or recorded: the view test and the graph's compile every frame, the draw list only on a
/// frame that builds it, patched or whole.
#[derive(Clone, Copy, Debug, Default)]
pub struct RenderTimings {
    /// The effects' view test (`Vfx::test_view`), the copy of what it kept included.
    pub effects_view_test: std::time::Duration,
    /// The scene's draw list built in `prepare`, patched or rebuilt whole, and room made for its records
    /// (`GpuScene::build_draws`, M6 J6): zero on a frame that kept the list, as most do
    /// ([`RenderStats::draw_list_builds`] counts the builds).
    pub draw_list: std::time::Duration,
    /// How that frame left the list (M6 J6b): kept, patched or rebuilt, so a reading of [`Self::draw_list`] can say
    /// which.
    pub draw_list_change: crate::DrawListChange,
    /// The frame graph's compile in [`GraphExecutor::execute`] (`Plan::compile`, M6 J6): its passes culled, their
    /// reads checked and its transients packed into slots, every frame. Its size is the executor's
    /// [`GraphStats`](crate::graph::GraphStats): passes run and culled, transients and slots.
    pub graph_compile: std::time::Duration,
}

/// Renderer counters for the stats overlay and Tracy (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct RenderStats {
    /// Surface draws in the last prepared frame, of every material family and surface variant
    /// (the prepasses draw the opaque and alpha-tested ones again; the sky adds one).
    pub draws: u32,
    /// Of [`Self::draws`], those of alpha-tested materials.
    pub alpha_tested_draws: u32,
    /// Of [`Self::draws`], those of transparent materials, blended after the sky.
    pub transparent_draws: u32,
    /// Of [`Self::draws`], those of face materials (M1 C3), through the face variants.
    pub face_draws: u32,
    /// Of [`Self::draws`], those of hair materials (M1 C5), through the hair variants.
    pub hair_draws: u32,
    /// Of [`Self::draws`], those of eye materials (M1 C5), through the eye variants.
    pub eye_draws: u32,
    /// Of [`Self::draws`], those of environment materials (M1 W4), through the environment
    /// shader.
    pub environment_draws: u32,
    /// Of [`Self::draws`], those of foliage materials (M1 W6), through the foliage shader.
    pub foliage_draws: u32,
    /// Instances with at least one foliage draw in the last prepared frame.
    pub foliage_instances: u32,
    /// Outline hulls drawn in the last prepared frame (in the main pass, and in the scene
    /// prepass when it runs).
    pub outline_draws: u32,
    /// Outline hulls the last prepared frame didn't draw: their instances were past their
    /// materials' LOD cutoff (M1 C4, `OutlineCurve::cutoff`).
    pub outlines_culled: u32,
    /// Anime character pipelines built (surface and outline variants, eyes through hair and the
    /// prepasses' masked pipelines, across position formats): each static permutation's are
    /// built when the first draw needs them.
    pub character_pipelines: u32,
    /// Environment pipelines built (surface variants across position formats), likewise.
    pub environment_pipelines: u32,
    /// Foliage pipelines built (surface variants, and their scene prepass and shadow casters,
    /// across position formats), likewise.
    pub foliage_pipelines: u32,
    /// The foliage field's (M6 G2a): what it holds, culls and draws, and its pipelines.
    pub foliage_field: FieldStats,
    /// Grass's interaction buffer's (M6 W15b): its writes, refills and bytes.
    pub grass_trail: GrassTrailStats,
    /// Instances in the persistent scene after the last prepared frame.
    pub instances: u32,
    /// Of [`Self::instances`], those in slots past the instance buffer's limit (a storage
    /// binding: 699 050 instances on the device floor), which don't draw (review RA-004). An
    /// instance keeps its slot while it lives; new ones take freed slots first.
    pub instances_over_limit: u32,
    /// Draws past the draw records' limit (5.6 million on the device floor) that the last
    /// rebuilt draw list left out (review RA-004): whole instances, in slot order, from the first
    /// that doesn't fit, which don't draw.
    pub draws_over_limit: u32,
    /// Instances the last prepared packet added or changed; each is uploaded.
    pub changed_instances: u32,
    /// Times the draw list was built since the renderer was created, patched or rebuilt whole: only when
    /// instances are added or removed or change mesh, a material edit changes its static permutation, meshes move
    /// in the pool, or a character starts or stops fading (M1 C7); with `RenderSettings::patch_draw_list` off, when
    /// meshes are uploaded too.
    pub draw_list_builds: u32,
    /// Of [`Self::draw_list_builds`], those that patched the list in place (M6 J6b): an instance added, removed or
    /// given another mesh, the list within its limits and the change within a quarter of its records.
    pub draw_list_patches: u32,
    /// Draw records the last prepared frame's build wrote for upload (M6 J6b): the whole list after a rebuild, from
    /// the first change to the last (or to the list's end, where records moved) after a patch, none when it kept the
    /// list.
    pub draw_records_written: u32,
    /// Mesh pool bytes in use: vertices (with skin and morph data) and indices.
    pub mesh_pool_bytes: u64,
    /// Bytes the mesh pool's buffers hold, in use or not. They shrink only when a compaction is asked
    /// for ([`Renderer::compact_meshes`]).
    pub mesh_pool_capacity: u64,
    /// The mesh pool's floor, growths and compactions (M5 D9).
    pub mesh_pool: MeshPoolStats,
    /// Meshes uploaded and not freed.
    pub meshes: u32,
    /// Meshes given back since the renderer was created.
    pub meshes_freed: u64,
    /// Freed meshes, replaced meshes' old ranges and freed materials still waiting for an instance to
    /// go, a mesh to go or a frame to finish (the `retire` module).
    pub retiring: u32,
    /// Materials uploaded and not given back, across every family.
    pub materials: u32,
    /// Bytes of every family's material slots.
    pub material_bytes: u64,
    /// Material slots the last prepared frame uploads: those uploaded or updated since the
    /// frame before. A material edit uploads one.
    pub material_uploads: u32,
    /// GPU buffers reallocated to grow, since the renderer was created. Growth copies data and
    /// rebuilds bind groups, so it should settle after loading.
    pub buffer_growths: u32,
    /// Of these growths, copies preserving populated ranges. Each submits one command buffer
    /// outside the frame graph so later writes to that buffer land after the copy.
    pub growth_submissions: u32,
    /// Grading LUTs baked since the renderer was created. Bakes happen only when the grade or
    /// tone curve changes, so this should grow at time-of-day keys and settings changes only.
    pub lut_bakes: u32,
    /// Local lights and their lists in the last prepared frame.
    pub lights: LightStats,
    /// Instances the last prepared frame with a view lit with their own light rigs
    /// ([`FramePacket::characters`]); one listed twice counts once.
    pub characters: u32,
    /// Entries of [`FramePacket::characters`] that frame ignored: for instances it doesn't draw,
    /// or with lighting or a face that isn't valid.
    pub ignored_characters: u32,
    /// Of [`Self::characters`], those that frame drew faded (M1 C7,
    /// [`CharacterInstance::opacity`](crate::CharacterInstance::opacity) below 1) or dissolving
    /// (M5 L11, [`MaterialDrive::dissolve`](crate::MaterialDrive::dissolve) above 0).
    pub faded_characters: u32,
    /// Their anime character draws, their opaque ones moved to the alpha-tested variants, which
    /// the prepasses draw through their masked pipelines.
    pub faded_draws: u32,
    /// Of [`Self::characters`], those that frame drew under weather (M6 W9,
    /// [`MaterialDrive::weather`](crate::MaterialDrive::weather)): wet, dusted with snow or by a
    /// waterline.
    pub wet_characters: u32,
    /// The character prepass's draws, and what reads it: faces with the bangs' shadow, eyes
    /// through hair (M1 C5).
    pub character_prepass: CharacterPrepassStats,
    /// The size the last recorded frame's scene rendered at: its target's size at the render
    /// scale ([`scaled_size`]).
    pub scene_size: (u32, u32),
    /// Where the last recorded frame's main pass took its depth from (M5 D10,
    /// [`RenderSettings::main_depth`]): [`MainDepth::FromPrepass`] where it tested `Equal` against the
    /// scene prepass's, else [`MainDepth::Own`].
    pub main_depth: MainDepth,
    /// Which programs the renderer built in half precision (M6 P7, [`RenderSettings::half_precision`]): what its
    /// settings asked for where the device has `shader_f16`, else [`HalfPrecision::Off`]. Read from the pipelines
    /// it holds, so it follows a tier change in place.
    pub half_precision: HalfPrecision,
    /// The static instances the last recorded frame's main view tested and culled, and the
    /// surface draws its main pass drew ([`RenderSettings::view_culling`]).
    pub view_culling: ViewCullingStats,
    /// The levels of detail the last recorded frame's main view switched (M5 D4,
    /// [`RenderSettings::levels`]); [`PassCounts::levels`](crate::PassCounts::levels) counts the
    /// levels each pass drew.
    pub levels: LevelStats,
    /// The characters' capsules by cluster in the last recorded frame (M5 L18,
    /// [`RenderSettings::capsule_bins`]).
    pub capsule_bins: CapsuleBinStats,
    /// Skinned and morphed instances and the skinning they need.
    pub skinning: SkinningStats,
    /// The sky's layers and its cube.
    pub sky: SkyStats,
    /// The water surface's bodies, draws, pixels and bytes (M6 W3b).
    pub water: WaterStats,
    /// What terrain drew in the last recorded frame (M6 W13a): its patches by level, its pages resident and
    /// uploaded, and its quadtree's walk on the CPU. Zero without terrain.
    pub terrain: TerrainStats,
    /// Terrain's pipelines: with terrain, the main pass's and the prepass's, the caster's where shadows are on and
    /// the `Equal` twin where it may test, each with its alpha-tested variant (M6 W13b); else none.
    pub terrain_pipelines: u32,
    /// Times new shader sources rebuilt pipelines since the renderer was created
    /// ([`Renderer::request_shader_sources`], [`Renderer::set_shader_sources`]).
    pub shader_rebuilds: u32,
    /// Shader builds off the frame thread (M1 A8 follow-up 2): whether one is in flight, and how
    /// many were started, started again, superseded and failed.
    pub shader_builds: ShaderBuildStats,
    /// Every pipeline built so far, by why (M3 K1). [`PipelineStats::first_use_builds`] is what exit test 7
    /// holds at 0 after a load, and [`Renderer::first_use_report`] names them; [`PipelineStats::hitches`], exit
    /// test 1, after the first frame (M4 H1).
    pub pipelines: PipelineStats,
    /// The warm-up off the frame (M4 H1): requests, answers and restarts.
    pub warm_up: WarmUpStats,
    /// Temporal AA's jitter, sizes and history resets; all zero when it is off.
    pub temporal: TemporalStats,
    /// The compositing layers post drew (M1 P2).
    pub post: PostStats,
    /// What eye adaptation did (M6 V4, [`RenderSettings::adaptation`]): its offset from the authored exposure, the
    /// frame's exposed log-mean and what it stepped toward, the newest frame read back, a few frames late. All zero
    /// where it isn't built; whether its pass ran is [`PostStats::adaptation`].
    pub adaptation: AdaptationStats,
    /// The fog's layers and the fog cards drawn (M1 W3).
    pub fog: FogStats,
    /// Textures raised and lowered a level at a time since the frame before the last prepared one, and
    /// what they replaced and still hold (M5 M4).
    pub mip_streaming: MipStreamingStats,
    /// The shadows' cascades, character maps, capsules and caster draws; all zero when they are
    /// off.
    pub shadows: ShadowStats,
    /// The ambient probe grid, the reflection cube and ambient occlusion (M1 W5).
    pub ambient: AmbientStats,
    /// The debug view shown and what the views built (M1 F5, [`Renderer::set_debug_view`]).
    pub debug_view: DebugViewStats,
    /// The frame's debug draws (M2 T1, [`FramePacket::debug`]).
    pub debug_draw: DebugDrawPassStats,
    /// The frame's rain and snow and the shelter's map (M6 W6, [`FramePacket::precipitation`]).
    pub precipitation: PrecipitationStats,
    /// The render passes the frame draws over temporal AA's resolved frame (M6 Y5c, the `after_resolve` module): 1 on
    /// a frame where froxel fog's composite, the effects, the rain or the beams draw there, however many of them; one a
    /// family under [`AfterResolvePasses::Split`]; 0 without temporal AA, where they draw in the main pass.
    pub after_resolve_passes: u32,
    /// Rain on the frame's surfaces (M6 W7, the [`rain_surfaces`](crate::rain_surfaces) module): its ring layers,
    /// streaks and whether the wet frame read a shelter map.
    pub rain_surfaces: RainSurfaceStats,
    /// The frame's light beams (M6 V10, [`FramePacket::beams`]).
    pub beams: BeamStats,
    /// Froxel fog (M6 V14a, the [`froxels`](crate::froxels) module): the froxels lit, the frame's drawn lights its
    /// light pass bins, its passes, pipelines and the grid's bytes.
    pub froxels: FroxelStats,
    /// The weather's cover on the frame's surfaces (M6 V5, the [`cover_surfaces`](crate::cover_surfaces) module):
    /// whether the frame drew through the cover pipelines, whether they glint, and its shares.
    pub cover_surfaces: CoverSurfaceStats,
    /// Ice on the frame (M6 V6, the [`ice_surfaces`](crate::ice_surfaces) module): whether it drew any, the frozen
    /// bodies drawn, their triangles and bound pixels, and its pipeline.
    pub ice_surfaces: IceSurfaceStats,
    /// The frame's traced reflections (M6 W10, the [`screen_reflections`](crate::screen_reflections) module):
    /// whether the renderer traces and the pass ran, and its pixels.
    pub screen_reflections: ScreenReflectionStats,
    /// The frame's characters mirrored in water (M6 W11, the [`planar_reflection`](crate::planar_reflection)
    /// module): whether the renderer mirrors and the frame did, the instances mirrored, and its target's bytes.
    pub planar_reflection: PlanarReflectionStats,
    /// The weather on foliage (M6 G4, [`FoliageWeather`](crate::FoliageWeather)): whether the frame drew it
    /// weathered, and the foliage pipelines built with the weather's constant.
    pub foliage_weather: FoliageWeatherStats,
    /// The frame's effects (M2 E2), and what the simulation that made them reported.
    pub vfx: VfxRenderStats,
    /// The on-screen interface's quads and what it built (M2 I2).
    pub ui: UiStats,
    /// The 3D insets it shows and draws (M3 U6).
    pub insets: InsetStats,
    /// What each pass of the last frame that ran submitted: draw calls, instances, triangles, the
    /// mesh draws it looked at and culled, by what, and the levels of detail drawn (M5 B4, the
    /// [`counts`](crate::counts) module). Zero for a pass the graph culled.
    pub passes: FrameCounts,
    /// The pipelines, materials and mesh streams the last frame's mesh passes set (M5 D1): what the
    /// order of each view's draw list decides.
    pub state_changes: StateChanges,
    /// Runs across all views of the last frame that recorded the world (M5 D2,
    /// [`RenderSettings::draw_runs`]), including record bytes scheduled for upload.
    /// A held frame keeps the previous reading.
    pub runs: RunStats,
    /// What the character pixel's counters counted (M6 B6, [`RenderSettings::measure_pixels`]): the newest frame
    /// read back, a few frames late. All zero where they aren't built.
    #[doc(hidden)]
    pub measured: MeasuredPixels,
    /// What the unseen draws' counter counted (M6 J7, [`RenderSettings::measure_occlusion`]): the newest
    /// frame read back, a few frames late. All zero where it isn't built.
    #[doc(hidden)]
    pub unseen: UnseenDraws,
    /// What holding the scene under a modal screen did on the last recorded frame (M6 F7, the `held` module):
    /// whether it held or took the held picture, frames held in a row, the passes a held frame recorded and the
    /// picture's bytes.
    pub hold: HoldStats,
}

/// What new shader sources rebuilt ([`Renderer::request_shader_sources`],
/// [`Renderer::set_shader_sources`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct ShaderUpdate {
    /// Shader modules built from changed files.
    pub programs: u32,
    /// Pipelines built from them: every one the renderer had built from their old versions.
    pub pipelines: u32,
}

/// The prepasses' outputs in a frame's graph, which [`Renderer::record`] returns for passes
/// added after the renderer's to read. Each is the scene's size (the target's at the render
/// scale), single-sampled, and can be sampled and copied.
///
/// The scene prepass runs only if a later pass reads one of its outputs; the frame graph culls
/// it otherwise, at no GPU cost. Temporal AA (M1 R7) and GTAO read it, debug lines while there are
/// any, and a pass of yours may, after [`Renderer::keep_scene_prepass`]. The character prepass (M1 C5)
/// runs every frame: the main pass reads it for the rim, the bangs' shadow and eyes through hair.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct PrepassTargets {
    /// The character prepass: depth of the characters the frame lists alone, opaque and
    /// alpha-tested surfaces, every tier (`Depth32Float`, reverse-Z, cleared to 0). Persistent:
    /// the renderer's own, imported.
    pub character_depth: TextureId,
    /// The character prepass: each pixel's character IDs (`Rg16Uint`, cleared to 0), each its
    /// entry in the frame's character buffer in bits 0 to 13 and its part in bits 14 and 15 (0
    /// body, 1 face, 2 hair, 3 eye or brow; `AnimeCharacterParams::SURFACE_*`): R the nearest
    /// surface's, G the nearest but for hair, the eye depth mask (M1 C6).
    pub character_ids: TextureId,
    /// The scene prepass: depth of opaque/alpha-tested instances and their outline hulls
    /// (`Depth32Float`). Character and foliage cutouts match the main pass; environment
    /// alpha-tested surfaces still contribute their whole geometry (the documented prepass
    /// limitation). Under temporal AA it is one of a pair of persistent
    /// textures, since the next frame reads it as its last.
    pub depth: TextureId,
    /// The scene prepass: world-space unit normals, octahedral (`Rg16Float`, cleared to 0); a
    /// hull's are its outline normals.
    pub normals: TextureId,
    /// The scene prepass: each pixel's motion since the last drawn frame, in texture
    /// coordinates (x right, y down; it was at `uv - velocity`), from the camera's motion, the
    /// instance's transform and, for skinned and morphed instances, their skinned positions
    /// (`Rg16Float`). Pixels no geometry covers stay 0; TAA reprojects those from depth. It
    /// ignores the jitter, so geometry that holds still has exactly 0. Outline hulls write their
    /// own (M1 C4). Only with temporal AA or [`RenderSettings::scene_velocity`], since nothing
    /// else reads it.
    pub velocity: Option<TextureId>,
    /// The scene prepass: 1 where an outline hull is the nearest surface, else 0 (`R8Unorm`, M1
    /// C4). Temporal AA's responsive mask takes it in, so lines in motion are drawn from the
    /// current frame (M1 P1).
    pub outlines: TextureId,
    /// With temporal AA and [`ResolveOutputs::Separate`], the measurement arm's alone (M6 F6), the
    /// responsive mask (`R8Unorm`): each pixel's reactivity, the share of the moving history cap
    /// it gives up: characters' where a character is the nearest surface, from the two prepasses'
    /// depths, and lines' (all of it) where an outline hull is, from [`Self::outlines`]; 0
    /// elsewhere. The resolve keeps less history there and clips it tighter, and reprojects lines
    /// by the silhouette (M1 P1); an external upscaler would take it as its reactive mask. The
    /// shipping resolve works the same values out inline, from the same textures, and keeps none.
    pub responsive: Option<TextureId>,
    /// The main pass's depth, stored for the tests that compare it with the prepasses'.
    #[cfg(test)]
    pub(crate) main_depth: TextureId,
}

/// Draws [`FramePacket`]s.
///
/// Each frame's packet is [`prepare`](Self::prepare)d (its instance deltas applied to the
/// persistent scene and any changed grading LUT baked, CPU only) and then
/// [`record`](Self::record)ed as passes in the app's [`FrameGraph`], which the app can add its
/// own passes to (UI, debug, readback) before executing it.
///
/// Per-frame data reaches the GPU through a [`StagingBelt`](wgpu::util::StagingBelt): mapped
/// staging buffers that are reused across frames, copied from at the start of the frame's
/// encoder. `Queue::write_buffer` would instead create a new staging buffer for every call,
/// which dominated the frame's CPU time on Apple GPUs. Instances upload only when they change.
#[derive(Debug)]
pub struct Renderer {
    /// Shader builds off the frame thread (`shader_builds`). First, so dropping the renderer stops
    /// a build in flight before anything else goes.
    builds: ShaderBuilds,
    /// The warm-up off the frame (`warm_up`), stopped as early.
    warm_ups: WarmUps,
    device: wgpu::Device,
    queue: wgpu::Queue,
    settings: RenderSettings,
    /// The target's format, given to [`Self::new`].
    color_format: wgpu::TextureFormat,
    /// The scene's size as a fraction of the target's, clamped as [`scaled_size`] does.
    render_scale: f32,
    /// The scale on materials' outline LOD cutoffs ([`Self::set_outline_distance`]).
    outline_distance: f32,
    /// The debug view asked for ([`Self::set_debug_view`]).
    debug_view: DebugView,
    /// The pose the scale views cull from, if not the camera ([`Self::set_cull_pose`], M5 X1).
    cull_pose: Option<CullPose>,
    /// The streamed textures' tops the app last sent for the texture view
    /// ([`Self::set_texture_tops`], M5 X1): empty unless it shows.
    texture_tops: HashMap<AssetId, StreamedTops>,
    /// Optional passes shed in place ([`Self::set_shed`]).
    shed: OptionalPasses,
    /// What the thermal ladder's rung adds to the levels of detail's bias ([`Self::set_rung_lod_bias`]):
    /// its target, and what the frame applies on the way to it.
    rung_lod_bias: RungBias,
    /// The debug views' pipelines and passes, made by the first frame that shows one: `None` until
    /// then, so a renderer that never shows one builds nothing for them.
    debug_views: Option<Box<DebugViews>>,
    /// The colour-vision view asked for ([`Self::set_color_vision`]).
    color_vision: ColorVision,
    /// What this frame draws the colour-vision view with, taken from post as it's prepared: `None`
    /// while it's off.
    color_vision_draw: Option<ColorVisionDraw>,
    /// Debug draw's pipeline and buffers, made by the first frame with lines: `None` until then,
    /// so a renderer that never draws any builds nothing for them.
    debug_draw: Option<Box<DebugDraw>>,
    /// Falling rain and snow's pipeline and the frame's layers (M6 W6), made when a load declares them or by the
    /// first frame with drops: `None` until then, so a renderer whose weather never falls builds nothing for them.
    precipitation: Option<Box<PrecipitationDraw>>,
    /// Light beams' pipeline and the frame's beams (M6 V10), made when a load declares them or by the first frame
    /// with one: `None` until then, so a renderer whose zones have no beams builds nothing for them.
    beams: Option<Box<BeamDraw>>,
    /// Froxel fog's grid, pipelines and groups (M6 V14a), made when a load declares them or by the first frame that
    /// lights the grid, on a tier with it: `None` until then, so a renderer whose zones never opt in builds and holds
    /// nothing for them.
    froxels: Option<Box<FroxelDraw>>,
    /// The shelter's exposure map, which every reader of it binds (M6 W6): 2 bytes until a stage hands it a map.
    shelter: ShelterTexture,
    /// The water's rest surface about the camera, which falling weather alone reads (M6 H6b), in the shelter's
    /// encoding: 2 bytes until a stage hands it a map, which only a zone with water does.
    water_heights: ShelterTexture,
    /// Screen-space reflections' march and target (M6 W10): made with the renderer where it traces them, `None`
    /// elsewhere.
    screen_reflections: Option<Box<ScreenReflectionPass>>,
    /// What group 0 binds for the traced reflections where nothing traces: a renderer that doesn't, and every
    /// inset, whose views the main view's trace doesn't fit.
    no_screen_reflections: wgpu::TextureView,
    /// The characters mirrored in water (M6 W11): made with the renderer where it mirrors them, `None` elsewhere.
    planar_reflection: Option<Box<PlanarReflection>>,
    labels: bool,
    layouts: Layouts,
    pipelines: Pipelines,
    frame_uniforms: wgpu::Buffer,
    frame_bind_groups: FrameBindGroups,
    /// Every view's uniforms, one per [`Self::view_stride`]: the main view first, then the sky
    /// cube's six faces (written once, at creation), the shadow views, then the insets'.
    view_uniforms: wgpu::Buffer,
    view_bind_group: wgpu::BindGroup,
    /// Bytes between views in [`Self::view_uniforms`]: a view's size, aligned for dynamic offsets.
    view_stride: u32,
    /// The sky's pipelines, uniforms, default material and cube, boxed for the renderer's size (M6 H4).
    sky: Box<Sky>,
    /// The frame's local lights, their lists and the cluster pass.
    lights: Lights,
    /// The frame's characters and their light rigs.
    characters: Characters,
    /// The character prepass's depth and IDs, which group 0 binds (M1 C5).
    character_prepass: CharacterPrepassTargets,
    /// The unpacking triangle's group of the scene prepass's `character values` (M6 F4), kept while the
    /// pool hands the same texture, so steady frames create none, and let go on a frame that doesn't
    /// share (or has no view), so it never keeps a texture the pool let go.
    character_values_group: crate::bind_cache::CachedBindGroup<1>,
    /// The dive pass's group of the scene prepass's depth and normals (M6 H4), kept and let go as the one above.
    water_dive_group: crate::bind_cache::CachedBindGroup<2>,
    /// Scratch for counting the characters with the bangs' shadow.
    character_scratch: Vec<u32>,
    /// The key light's shadow maps, their passes and each frame's plan. Boxed: with the spot tiles it
    /// is the largest thing a renderer holds.
    shadows: Box<Shadows>,
    /// The wind foliage sways in, this frame's and the last drawn one's.
    wind: GpuWind,
    /// A zone's scattered plants (M6 G2a). Boxed: its lists and buffers are a renderer's to move.
    field: Box<FoliageField>,
    /// An editor's preview of the field (M6 G2c), and whether it changed since the last frame.
    field_preview: FieldPreview,
    field_preview_cut: bool,
    /// The ambient probe grid, the reflection cube, GTAO and their passes (M1 W5).
    ambient: Box<Ambient>,
    meshes: MeshPool,
    /// Every family's parameter buffer and each material's group 3.
    materials: Materials,
    /// Which frames the GPU has finished, which what's freed waits on.
    fence: FrameFence,
    /// Raised and lowered textures' copies, the textures they replaced, and their counters (M5 M4).
    mip_streaming: MipStreaming,
    /// A packet named a mesh that isn't current, which is logged once.
    warned_stale_mesh: bool,
    /// Instances, draw records and the draw list, persistent across frames.
    scene: Box<GpuScene>,
    /// Which draws' outline hulls the frame draws, by their LOD cutoff.
    outlines: OutlineCull,
    /// Which instances the main view culls, from each recorded frame's frustum (review RA-O01). Boxed since its far
    /// cells (M6 J7b), as the counters are: the two took the renderer past what the main thread moves.
    view_cull: Box<ViewCull>,
    /// Fog cards' depth and their order each frame.
    fog_cards: FogCards,
    /// The frame's effects: nothing until a frame has some.
    vfx: Vfx,
    /// The water surface (M6 W3b): its bodies, and its pipelines once a body or a load asked for them.
    water: Box<Water>,
    /// A zone's terrain (M6 W13a, [`Self::set_terrain`]): nothing, and no pipeline, without one.
    terrain: Option<Box<TerrainDraw>>,
    /// The terrain's turn (M6 G4d): moved whenever it is given terrain or tiles again, or a tier change lays it out
    /// again, so the field's ring grass takes its chunks' ground again ([`FieldFrameInputs::ground`]). Never 0, which a
    /// chunk not yet taken holds.
    ground_turn: u32,
    /// Group 2 of every terrain pipeline (`TerrainGpu::group_layout`), made once, which a warm-up builds with.
    terrain_layout: wgpu::BindGroupLayout,
    /// Terrain's pipelines as last built, by a warm-up that declared terrain or by [`Self::set_terrain`], and what
    /// from: a terrain set later takes them if they're still what it would build.
    terrain_built: Option<WarmedTerrain>,
    /// The ice's pipelines as last built (M6 V6, the [`ice_surfaces`](crate::ice_surfaces) module), by a warm-up that
    /// declared ice or for the first frozen body, and what from: none until either.
    ice_built: Option<WarmedIce>,
    /// Group 2 per [`MESH_FAMILIES`] entry: the instances and that family's materials; a set for each of grass's
    /// interaction buffer's two textures holding the frame's trail, which foliage's binds (M6 V8c).
    scene_bind_groups: [[wgpu::BindGroup; MESH_FAMILIES.len()]; 2],
    /// Skinned and morphed instances' outputs and the pass that writes them.
    skinning: Skinning,
    post: PostProcess,
    /// The on-screen interface over the finished frame (M2 I2).
    ui: Ui,
    /// 3D insets the interface shows (M3 U6). Boxed: most frames have none.
    insets: Box<Insets>,
    /// The first of the insets' views in [`Self::view_uniforms`], after the shadow views.
    first_inset_view: u32,
    /// Temporal AA's history and passes, with [`RenderSettings::temporal`].
    temporal: Option<Box<Temporal>>,
    uploads: wgpu::util::StagingBelt,
    /// What the last `prepare` computed for `record` to upload and draw.
    prepared: Option<PreparedFrame>,
    /// The main view's unjittered `proj × view` in the last frame recorded, for velocity.
    previous_clip_from_world: Option<Mat4>,
    /// A camera cut that no frame that ran has applied yet. Prepared frames can be lost in many
    /// ways before their passes run, and the cut applies to the next frame that runs.
    pending_cut: bool,
    /// How the main view fades foliage near its eye ([`ViewData::foliage_fade`](crate::ViewData::foliage_fade)).
    foliage_fade: DepthFade,
    /// How it fades the environment's surfaces there ([`ViewData::solid_fade`](crate::ViewData::solid_fade)), and the
    /// height under which a floor stays whole.
    solid_fade: (DepthFade, f32),
    /// Eye adaptation settles at once on the next frame that runs, as on a cut but with nothing else reset: asked
    /// by [`Self::settle_eye`] before a prepare, and pending from that prepare until a frame runs, as a cut is.
    settle_asked: bool,
    pending_settle: bool,
    /// Whether the last prepared frame ran. Passes record only while their graph executes, so its
    /// uploads pass sets this, and a frame never recorded, or recorded into a graph that was
    /// dropped, rejected, sized to nothing or skipped on a lost device, leaves it unset for the
    /// next [`Self::prepare`] to find (own review RC-4, after M1 review RA-001). Atomic, since
    /// graphs record their passes on several threads.
    frame_ran: AtomicBool,
    /// Whether foliage reads grass's interaction buffer (M6 W15b, [`Self::read_trail`]): from a load that
    /// declares it or kinds of the field that hold grass on, for the renderer's life.
    trail_wanted: bool,
    /// Whether deep snow's press's refill is wanted (M6 V8a, [`Self::make_press`]): from a load that declares a
    /// cover on, for the renderer's life, on every tier, so a tier with the press builds it at a tier change and no
    /// later zone waits on a build.
    press_wanted: bool,
    /// Whether the zone on stage may lay a cover, so the press has textures and draws (M6 V8a): a load's
    /// declaration ([`Self::make_press`]), then each zone's own ([`Self::reset_interaction_buffer`],
    /// [`Self::declare_cover`]). A zone without one holds no press, though the pipeline stays built.
    press_declared: bool,
    /// The generation of the trail's textures foliage's scene group binds (M6 W15b).
    scene_trail: u64,
    /// The character pixel's counters (M6 B6), where [`RenderSettings::measure_pixels`] asks.
    measure: Option<Box<PixelCounter>>,
    /// The unseen draws' counter (M6 J7), where [`RenderSettings::measure_occlusion`] asks.
    unseen: Option<Box<UnseenCounter>>,
    /// The scene held under modal screens (M6 F7). Boxed: most frames hold nothing.
    hold: Box<Hold>,
    /// What each pass of the frame recorded last submits, added as its passes record
    /// ([`RenderStats::passes`]): zeroed at each [`Self::record`]. Boxed since its far cells' counts (M6 J7b).
    counts: Box<PassCounters>,
    /// Draw lists for the views (M5 D1). [`Self::record`] can reuse the world's lists.
    view_lists: Box<ViewLists>,
    /// The frame's run records (M5 D2): each run of more than one draw's records, side by side.
    run_records: RunRecords,
    /// Whether indexed draws can select their records by first instance.
    first_instance: bool,
    /// How finely the last recorded frame read each streamed texture (M5 M5, the `coverage` module):
    /// estimated from the view lists when the stage asks ([`Self::estimate_texture_coverage`]).
    texture_coverage: CoverageEstimate,
    /// The views the last [`Self::record`] drew, until they're estimated.
    coverage_views: Option<CoverageViews>,
    /// What the last [`Self::record`] took, if it built a graph, until the next [`Self::prepare`]
    /// knows whether that graph ran.
    recorded: Option<RecordedFrame>,
    /// The route to a pipeline, with its cache and its count (`pipeline_builds`).
    pipeline_builds: PipelineBuilds,
    /// The mesh keys prewarmed so far, to name those an upload's first-use builds were for.
    prewarmed_keys: BTreeSet<PipelineKey>,
    /// The shader sources every pipeline in use is built from, and those built later.
    shaders: ShaderSources,
    /// `shaders` aren't the compiled-in ones, so pipelines built later are checked
    /// (`Renderer::checked_build`).
    edited_shaders: bool,
    /// A tier swap replaces pipeline owners even if their counts and settings agree.
    tier_generation: u64,
    /// The last [`Self::prepare`] found the device lost: frames record nothing (QA-001).
    device_lost: bool,
    /// Boxed with the water's counters (M6 W3b), to keep the renderer small enough to move.
    stats: Box<RenderStats>,
    /// Stores the main pass's depth so a test can read it back.
    #[cfg(test)]
    pub(crate) readable_depth: bool,
}

/// What a renderer is made with that another tier's shares with it ([`Renderer::create`]).
struct Shared {
    layouts: Layouts,
    pipeline_builds: PipelineBuilds,
    shaders: ShaderSources,
    edited_shaders: bool,
    /// The face pass casts the storm deck's shadow from the start (M6 V12): a tier change's renderer for one
    /// whose receivers cast it, so it is built once.
    clouds: bool,
}

/// The fog's constants each family of draws after the resolve with a pass of its own takes (M6 V17,
/// [`Renderer::late_fog_of`]).
struct LateFog {
    rain: Vec<(&'static str, f64)>,
    beams: Vec<(&'static str, f64)>,
}

#[derive(Debug)]
struct PreparedFrame {
    camera: CameraData,
    /// The camera is under water, not under ice (M6 Z3), while the sun gathers into caustics (M6 H4): the frame may
    /// take the dive pass.
    dives: bool,
    constants: FrameUniforms,
    /// How hard the packet's wind field pushes foliage, which grows its bounds for culling.
    wind: WindPush,
}

/// The renderer's own share of what [`Renderer::record`] changes, to take back if the frame never
/// runs (each of its owners keeps its own: see [`Renderer::settle_last_frame`]).
#[derive(Debug)]
struct RecordedFrame {
    previous_clip_from_world: Option<Mat4>,
}

impl Renderer {
    /// Creates pipelines for `color_format`, the target's: the surface's sRGB view format, or
    /// another format that encodes on write. Fails if the device can't render to it, or can't
    /// render, filter and resolve HDR scene color (`Rgba16Float`) and depth at the requested
    /// sample count, or make the shadow maps `settings` asks for, and with
    /// [`RenderError::DeviceLost`] if the device is lost before or while it builds: a renderer is
    /// never handed back holding objects made on a dead device.
    pub fn new(
        gpu: &GpuContext,
        color_format: wgpu::TextureFormat,
        settings: RenderSettings,
    ) -> Result<Self, RenderError> {
        // Reflection probes' cubes read as a cube array where the device has them (M5 L3).
        let read = ProbeRead::of(gpu.caps().cube_array_textures);
        let shared = Shared {
            layouts: Layouts::new(gpu.device(), read),
            pipeline_builds: PipelineBuilds::of(gpu),
            shaders: ShaderSources::compiled_in().for_device(read, gpu.device()),
            edited_shaders: false,
            clouds: false,
        };
        Self::create(gpu, color_format, settings, shared)
    }

    /// [`Self::new`], with what `shared` holds: a renderer's own, or, for another tier's (M4 T3), the live one's,
    /// so that what's bound with its layouts binds with the new one's pipelines, and its builds count where
    /// the live one's do.
    fn create(
        gpu: &GpuContext,
        color_format: wgpu::TextureFormat,
        settings: RenderSettings,
        shared: Shared,
    ) -> Result<Self, RenderError> {
        let Shared { layouts, pipeline_builds, shaders, edited_shaders, clouds } = shared;
        if gpu.is_lost() {
            return Err(RenderError::DeviceLost);
        }
        let samples = settings.msaa.sample_count();
        if !gpu.format_support(color_format).renderable {
            return Err(RenderError::NotRenderable(color_format));
        }
        let scene = gpu.format_support(SCENE_COLOR_FORMAT);
        if !scene.renderable {
            return Err(RenderError::NotRenderable(SCENE_COLOR_FORMAT));
        }
        if !scene.filterable {
            return Err(RenderError::NotFilterable(SCENE_COLOR_FORMAT));
        }
        if !scene.supports_samples(samples) || (samples > 1 && !scene.multisample_resolve) {
            return Err(RenderError::UnsupportedMsaa { format: SCENE_COLOR_FORMAT, samples });
        }
        let depth = gpu.format_support(DEPTH_FORMAT);
        if !depth.renderable || !depth.supports_samples(samples) {
            return Err(RenderError::UnsupportedMsaa { format: DEPTH_FORMAT, samples });
        }
        settings.validate().map_err(|(field, problem)| RenderError::InvalidSettings { field, problem })?;
        // The main pass tests `Equal` against the scene prepass's depth only where a stencil beside that depth keeps
        // exact ties for the first fragment drawn (M6 F5): without `Depth32FloatStencil8` it keeps its own.
        let equal_depth = settings.main_depth_from_prepass() && gpu.caps().depth32float_stencil8;
        // Once a process: the device's caps don't change, and a tier change in place makes a renderer again.
        static WARNED: AtomicBool = AtomicBool::new(false);
        if settings.main_depth_from_prepass() && !equal_depth && !WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                target: LOG_TARGET,
                adapter = %gpu.caps().adapter.name,
                "the main pass keeps its own depth: the device has no 32-bit depth with a stencil to keep ties by"
            );
        }
        let depth_format = scene_depth_format(equal_depth);
        // Half precision (M6 P7) only where the device has `shader_f16`: elsewhere every program is built as with
        // it off, and the stats say so. Warned once a process, as above.
        let half = settings.half_precision.on(gpu.caps().shader_f16);
        static HALF_WARNED: AtomicBool = AtomicBool::new(false);
        if half != settings.half_precision && !HALF_WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                target: LOG_TARGET,
                asked = settings.half_precision.name(),
                "the device has no shader_f16: every program builds in 32-bit precision"
            );
        }
        // MetalFX's temporal scaler (M6 W17a) only where the device runs it: elsewhere TAAU, and the stats say why.
        // Warned once a process, as above.
        let upscaler = settings.temporal_upscaler.on(gpu.caps().metal_fx.temporal);
        static UPSCALER_WARNED: AtomicBool = AtomicBool::new(false);
        if settings.temporal && upscaler.1.is_some() && !UPSCALER_WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(
                target: LOG_TARGET,
                adapter = %gpu.caps().adapter.name,
                "the device has no MetalFX temporal scaler with a reactive mask: temporal AA resolves with TAAU"
            );
        }
        // Screen-space reflections (M6 W10) read temporal AA's own resolve: none without it or under MetalFX.
        let traces = crate::screen_reflections::traces(
            settings.screen_reflections,
            settings.temporal && upscaler.0 == TemporalUpscaler::Taau,
        );
        // The characters mirrored in water (M6 W11), where nothing traces: the trace holds binding 25.
        let mirrors =
            crate::planar_reflection::mirrors(settings.planar_reflection, traces, settings.light_path);
        if let Some(shadows) = &settings.shadows {
            shadows.check_limit(gpu.device().limits().max_texture_dimension_2d)?;
        }
        let device = gpu.device().clone();
        let uniform = |label, size: usize| {
            device.create_buffer(&wgpu::BufferDescriptor {
                label: Some(label),
                size: size as u64,
                usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
                mapped_at_creation: false,
            })
        };
        let frame_uniforms = uniform("frame uniforms", size_of::<FrameUniforms>());
        // What builds pipelines builds at once: cold, they took most of nine seconds one after
        // another on an M5 (`BuildOn`). The sky comes before the ambient passes, which read its cube.
        let (device_ref, layouts_ref, shaders_ref, frame_ref) =
            (&device, &layouts, &shaders, &frame_uniforms);
        let builds = &pipeline_builds;
        // What a renderer builds to start with is the load's, not a first use. The warm-up's threads count
        // theirs so already, and a hold on a ledger the frames share would count the frames' too.
        let _warming = (!sapphire_jobs::on_warm_up_thread()).then(|| builds.warming());
        let ((post, pipelines), ((mut shadows, screen_reflections), (lights, (temporal, sky_and_ambient)))) =
            sapphire_jobs::join(
                || {
                    sapphire_jobs::join(
                        || {
                            PostProcess::new(
                                gpu,
                                color_format,
                                settings.bloom_levels,
                                settings.post_effects,
                                settings.depth_of_field.with_temporal(settings.temporal),
                                settings.distortion.any(),
                                settings.upscaler.without_temporal(settings.temporal),
                                settings.shafts,
                                settings.shadows.is_some_and(|shadows| shadows.clouds),
                                settings.adaptation,
                                settings.glare,
                                settings.post_variants,
                                half.upscaler(),
                                builds,
                                shaders_ref,
                            )
                        },
                        || {
                            Pipelines::new(
                                device_ref,
                                layouts_ref,
                                SCENE_COLOR_FORMAT,
                                samples,
                                (settings.environment, settings.cover_surfaces, settings.snow_press),
                                (settings.foliage, settings.wind),
                                builds,
                                shaders_ref,
                                (
                                    settings.receiver_constants(),
                                    settings.shadows.is_some_and(|shadows| shadows.clouds),
                                ),
                                (
                                    settings.temporal,
                                    settings.writes_velocity(),
                                    settings.reads_scene_prepass(),
                                    equal_depth,
                                    settings.shares_characters(),
                                    traces,
                                ),
                                crate::ambient::constants(&settings.ambient_occlusion, None, None),
                                &settings.character_switches,
                                (half.character(), settings.terrain_object_lights()),
                            )
                        },
                    )
                },
                || {
                    sapphire_jobs::join(
                        || {
                            sapphire_jobs::join(
                                || {
                                    Shadows::new(
                                        device_ref,
                                        layouts_ref,
                                        settings.shadows,
                                        clouds,
                                        builds,
                                        shaders_ref,
                                    )
                                },
                                // Screen-space reflections (M6 W10) where the renderer traces them: with the rest, not
                                // after (M6 Z1d).
                                || {
                                    traces.then(|| {
                                        Box::new(ScreenReflectionPass::new(
                                            device_ref,
                                            layouts_ref,
                                            builds,
                                            shaders_ref,
                                            (settings.screen_reflections, settings.measure_pixels),
                                        ))
                                    })
                                },
                            )
                        },
                        || {
                            sapphire_jobs::join(
                                || {
                                    Lights::new(
                                        device_ref,
                                        &settings,
                                        frame_ref,
                                        &layouts_ref.view,
                                        builds,
                                        shaders_ref,
                                    )
                                },
                                || {
                                    sapphire_jobs::join(
                                        || {
                                            settings.temporal.then(|| {
                                                Box::new(Temporal::new(
                                                    device_ref,
                                                    builds,
                                                    shaders_ref,
                                                    (settings.resolve_outputs, depth_format),
                                                    upscaler,
                                                ))
                                            })
                                        },
                                        || -> Result<_, RenderError> {
                                            let mut materials = Materials::new(device_ref, gpu.queue());
                                            let mut sky = Sky::new(
                                                gpu,
                                                layouts_ref,
                                                &mut materials,
                                                settings.sky,
                                                (samples, depth_format),
                                                builds,
                                                shaders_ref,
                                            )?;
                                            if settings.measure_sky_deck {
                                                sky.mark_deck_pixels();
                                            }
                                            // The environment reads the reflection cube only with specular
                                            // on; characters' reflection add on every tier (M1 C7).
                                            let environment_reflects = settings.environment.specular
                                                != crate::EnvironmentSpecular::Off;
                                            let ambient = Ambient::new(
                                                device_ref,
                                                gpu.queue(),
                                                layouts_ref,
                                                frame_ref,
                                                sky.cube_view(),
                                                settings.ambient_occlusion,
                                                (settings.environment.probes, settings.grid_reading()),
                                                settings.temporal,
                                                settings.reflections,
                                                environment_reflects,
                                                ProbeMode::of(settings.environment.specular),
                                                builds,
                                                shaders_ref,
                                            );
                                            Ok((materials, sky, Box::new(ambient)))
                                        },
                                    )
                                },
                            )
                        },
                    )
                },
            );
        let post = post?;
        let (materials, sky, mut ambient) = sky_and_ambient?;
        let fog_cards = FogCards::new(&device, settings.temporal);
        let mut vfx = Vfx::new(
            gpu,
            [layouts.frame(FrameGroup::World), &layouts.view],
            (settings.msaa.sample_count(), depth_format),
            settings.temporal,
            (settings.distortion, settings.snow_press.trench_constant()),
            settings.fog_volumes,
            builds,
        );
        let water = Water::new(WaterMaker {
            device: &device,
            frame_layout: layouts.frame(FrameGroup::World),
            view_layout: &layouts.view,
            material_layout: &layouts.materials[MaterialFamily::Water.index()],
            samples: settings.msaa.sample_count(),
            depth_format,
            builds,
            settings: settings.water,
            prepass: settings.temporal,
            shadows: settings.receiver_constants(),
            traces,
            mirrors,
        });
        vfx.set_stateless_particles(settings.stateless_particles);
        // Every view at a stride of `min_uniform_buffer_offset_alignment`, each bound by offset:
        // the main camera, then the sky cube's faces, then the shadow cascades and character
        // maps (M1 R4), then the insets (M3 U6), then the characters mirrored in water where the renderer mirrors
        // them (M6 W11).
        let view_stride = (size_of::<ViewUniforms>() as u32)
            .next_multiple_of(device.limits().min_uniform_buffer_offset_alignment);
        let first_inset_view = FIRST_SHADOW_VIEW + shadows.views();
        let views = first_inset_view + MAX_INSETS as u32 + u32::from(mirrors);
        let view_uniforms = uniform("view uniforms", (view_stride * views) as usize);
        for face in 0..sky::CUBE_FACES {
            let camera = cube_face_camera(face as usize);
            let size = (settings.sky.cube_size, settings.sky.cube_size);
            // Never jittered: the cube is sampled by direction, and only the main view's samples
            // are accumulated by temporal AA.
            let view = ViewUniforms::new(&camera, size, camera.proj * camera.view, [0.0; 2]);
            let offset = u64::from(view_stride * (1 + face));
            gpu.queue().write_buffer(&view_uniforms, offset, bytemuck::bytes_of(&view));
        }
        let characters = Characters::new(&device, settings.ambient_occlusion.capsules);
        shadows.set_character_buffer(&device, characters.buffer());
        let character_prepass = CharacterPrepassTargets::new(&device);
        let view_bind_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("view"),
            layout: &layouts.view,
            entries: &[wgpu::BindGroupEntry {
                binding: 0,
                resource: wgpu::BindingResource::Buffer(wgpu::BufferBinding {
                    buffer: &view_uniforms,
                    offset: 0,
                    size: NonZeroU64::new(size_of::<ViewUniforms>() as u64),
                }),
            }],
        });
        let meshes = MeshPool::new(&device, gpu.lost_flag());
        ambient.set_character_buffer(characters.buffer());
        let shelter = ShelterTexture::new(&device, gpu.queue());
        let water_heights = ShelterTexture::new(&device, gpu.queue());
        let no_screen_reflections = crate::screen_reflections::stand_in(&device);
        let field = Box::new(FoliageField::new(&device, gpu.queue(), &layouts));
        let frame_bind_groups = create_frame_bind_groups(
            &device,
            &layouts,
            FrameBindings {
                uniforms: &frame_uniforms,
                lights: &lights,
                characters: &characters,
                shadows: &shadows,
                character_prepass: &character_prepass,
                ambient: &ambient,
                shelter: shelter.view(),
                snow_trenches: field.trail().press().trenches(),
                inset: false,
                screen_reflections: &no_screen_reflections,
            },
        );
        let planar_reflection = mirrors.then(|| {
            let world = FrameBindings {
                uniforms: &frame_uniforms,
                lights: &lights,
                characters: &characters,
                shadows: &shadows,
                character_prepass: &character_prepass,
                ambient: &ambient,
                shelter: shelter.view(),
                snow_trenches: field.trail().press().trenches(),
                inset: false,
                screen_reflections: &no_screen_reflections,
            };
            Box::new(PlanarReflection::new(&device, gpu.queue(), &layouts, world))
        });
        let scene = Box::new(GpuScene::new(&device));
        let wind = GpuWind::new(&device);
        let scene_bind_groups =
            create_scene_bind_groups(&device, &layouts, &scene, &materials, &fog_cards, &wind, field.trail());
        let skinning = Skinning::new(&device);
        let uploads = wgpu::util::StagingBelt::new(device.clone(), UPLOAD_CHUNK_SIZE);
        let run_records = RunRecords::new(&device);
        let mip_streaming = MipStreaming::new(&device, gpu.lost_flag());
        // A device lost while the pipelines were built (the Android emulator's, building GTAO's
        // on Mobile-High, QA-001) left everything made since invalid.
        if gpu.is_lost() {
            tracing::error!(
                target: LOG_TARGET,
                ambient_occlusion = ?settings.ambient_occlusion,
                "GPU device lost while the renderer was created"
            );
            return Err(RenderError::DeviceLost);
        }
        tracing::info!(
            target: LOG_TARGET,
            ?color_format,
            msaa = samples,
            temporal = settings.temporal,
            light_path = ?settings.light_path,
            max_lights = settings.max_lights,
            environment_specular = ?settings.environment.specular,
            shadows = ?settings.shadows,
            foliage = ?settings.foliage,
            ambient_occlusion = ?settings.ambient_occlusion,
            post_variants = ?settings.post_variants,
            half_precision = half.name(),
            main_depth = if equal_depth { "prepass" } else { "own" },
            "renderer created"
        );
        let labels = gpu.label("").is_some();
        let ui = Ui::new(&device, color_format, settings.hold_scene, pipeline_builds.clone(), labels);
        let measure = (settings.measure_pixels
            || settings.measure_probe_paths
            || settings.shadow_switches.paths
            || settings.measure_sky_deck)
            .then(|| Box::new(PixelCounter::new(&device, &pipeline_builds, &shaders)));
        // Tested against the main pass's depth, so built for its format and samples (M6 J7): the scene's depth
        // format, its own or the prepass's alike, with F5's tie stencil where the main pass tests `Equal`.
        let unseen = settings.measure_occlusion.then(|| {
            let depth = (depth_format, samples);
            Box::new(UnseenCounter::new(&device, &layouts, depth, &pipeline_builds, &shaders))
        });
        let terrain_layout = TerrainGpu::group_layout(&device);
        let mut renderer = Self {
            builds: ShaderBuilds::default(),
            warm_ups: WarmUps::default(),
            device,
            queue: gpu.queue().clone(),
            settings,
            color_format,
            render_scale: 1.0,
            outline_distance: 1.0,
            debug_view: DebugView::Off,
            cull_pose: None,
            texture_tops: HashMap::new(),
            shed: OptionalPasses::NONE,
            rung_lod_bias: RungBias::default(),
            debug_views: None,
            color_vision: ColorVision::Off,
            color_vision_draw: None,
            debug_draw: None,
            precipitation: None,
            beams: None,
            froxels: None,
            shelter,
            water_heights,
            screen_reflections,
            no_screen_reflections,
            planar_reflection,
            labels: gpu.label("").is_some(),
            layouts,
            pipelines,
            frame_uniforms,
            frame_bind_groups,
            view_uniforms,
            view_bind_group,
            view_stride,
            sky: Box::new(sky),
            lights,
            characters,
            character_prepass,
            character_values_group: Default::default(),
            water_dive_group: Default::default(),
            character_scratch: Vec::new(),
            shadows: Box::new(shadows),
            wind,
            field,
            field_preview: FieldPreview::default(),
            field_preview_cut: false,
            ambient,
            meshes,
            materials,
            scene,
            outlines: OutlineCull::default(),
            view_cull: Box::default(),
            fog_cards,
            vfx,
            water: Box::new(water),
            terrain: None,
            ground_turn: 1,
            terrain_layout,
            terrain_built: None,
            ice_built: None,
            scene_bind_groups,
            skinning,
            post,
            ui,
            insets: Box::new(Insets::new(settings.inset)),
            first_inset_view,
            temporal,
            uploads,
            prepared: None,
            previous_clip_from_world: None,
            pending_cut: false,
            foliage_fade: DepthFade::NONE,
            solid_fade: (DepthFade::NONE, f32::MAX),
            settle_asked: false,
            pending_settle: false,
            frame_ran: AtomicBool::new(false),
            trail_wanted: false,
            press_wanted: false,
            press_declared: false,
            scene_trail: 0,
            measure,
            unseen,
            hold: Box::default(),
            counts: Box::default(),
            view_lists: Box::default(),
            run_records,
            first_instance: gpu.caps().base_vertex_first_instance,
            texture_coverage: CoverageEstimate::default(),
            coverage_views: None,
            recorded: None,
            pipeline_builds,
            prewarmed_keys: BTreeSet::new(),
            shaders,
            edited_shaders,
            tier_generation: 0,
            device_lost: false,
            fence: FrameFence::default(),
            mip_streaming,
            warned_stale_mesh: false,
            stats: Box::new(RenderStats {
                temporal: TemporalStats { enabled: settings.temporal, ..TemporalStats::default() },
                ..RenderStats::default()
            }),
            #[cfg(test)]
            readable_depth: false,
        };
        // The pools' counters from the start: the sky's default material is uploaded already.
        renderer.update_pool_stats();
        Ok(renderer)
    }

    /// Validates and uploads a cooked material ([`sapphire_assets::material::Material::read`])
    /// into the next slot of its family's parameter buffer, and binds its textures (group 3),
    /// which `textures` resolves by ID. Each must have the swizzle the material was cooked with.
    /// The slot is the material's until it's [freed](Self::free_material); its block reaches the GPU
    /// with the next recorded frame.
    ///
    /// Every family uploads. Anime character, environment, foliage and fog card materials draw on
    /// meshes, and a sky material draws the sky when a packet names it
    /// ([`FramePacket::sky_material`]).
    pub fn upload_material<'t>(
        &mut self,
        material: &ArchivedMaterial,
        textures: impl Fn(AssetId) -> Option<&'t GpuTexture>,
    ) -> Result<MaterialHandle, RenderError> {
        let (handle, replaced) =
            self.materials.upload(&self.device, &self.queue, &self.layouts.materials, material, textures)?;
        // A reflective character material makes the ambient pass prefilter the reflection cube on the first frame
        // that draws it (`prepare_drawn_pipelines`): its pipelines build with the upload, as a mesh's do, unless a
        // prewarmed key that reads the reflection (`PipelineKey::reflection`) built them (M3 K1).
        if self.materials.record(handle).is_some_and(|record| record.reflects) {
            self.checked_build(|renderer| renderer.ambient.build_reflection_pipelines(&renderer.shaders));
        }
        if replaced && MESH_FAMILIES.contains(&material.family) {
            self.scene_bind_groups = create_scene_bind_groups(
                &self.device,
                &self.layouts,
                &self.scene,
                &self.materials,
                &self.fog_cards,
                &self.wind,
                self.field.trail(),
            );
        }
        self.update_pool_stats();
        Ok(handle)
    }

    /// Replaces material `handle` in place with `material`, of the same family: its one slot is
    /// rewritten and uploaded with the next recorded frame, and its textures rebound. Nothing
    /// else is uploaded or rebuilt, so this is how hot reload (A8) and live link (A9) apply a
    /// material edit.
    pub fn update_material<'t>(
        &mut self,
        handle: MaterialHandle,
        material: &ArchivedMaterial,
        textures: impl Fn(AssetId) -> Option<&'t GpuTexture>,
    ) -> Result<(), RenderError> {
        let before = self
            .materials
            .record(handle)
            .map(|record| (record.flags, record.layer, [record.reflects, record.traced]));
        self.materials.update(&self.device, &self.layouts.materials, handle, material, textures)?;
        self.material_changed(handle, before);
        Ok(())
    }

    /// Publishes prepared material payloads under existing handles, all or nothing. Families
    /// must match, as with `update_material`, and each handle may occur only once. The target's
    /// parameter slot and mesh references stay fixed; temporary handles own the displaced
    /// texture bindings until their ordinary deferred retirement.
    ///
    /// Call between frames before `prepare`. Prepared handles must not have been published to
    /// meshes or packets. A failed preparatory upload can free its temporaries without changing
    /// existing materials. All validation precedes mutation.
    pub fn adopt_materials(
        &mut self,
        replacements: &[(MaterialHandle, MaterialHandle)],
    ) -> Result<(), RenderError> {
        let handles = || replacements.iter().flat_map(|&(existing, prepared)| [existing, prepared]);
        for (index, handle) in handles().enumerate() {
            if self.materials.record(handle).is_none() {
                return Err(RenderError::UnknownMaterial(handle));
            }
            if handles().take(index).any(|previous| previous == handle) {
                return Err(RenderError::RepeatedMaterialAdoption);
            }
        }
        for &(existing, prepared) in replacements {
            let from = self.materials.record(existing).expect("checked above").family;
            let to = self.materials.record(prepared).expect("checked above").family;
            if from != to {
                return Err(RenderError::MaterialFamilyChanged { from, to });
            }
        }
        for &(existing, prepared) in replacements {
            let before = self.materials.record(existing).map(|r| (r.flags, r.layer, [r.reflects, r.traced]));
            self.materials.swap_payloads(existing, prepared);
            self.material_changed(existing, before);
            self.materials.free(prepared);
        }
        self.update_pool_stats();
        Ok(())
    }

    /// Refreshes draw order and pipelines after changing a current material's payload.
    fn material_changed(&mut self, handle: MaterialHandle, before: Option<(MaterialFlags, u32, [bool; 2])>) {
        let record = self.materials.record(handle).expect("updated material is current");
        let (family, flags, layer) = (record.family, record.flags, record.layer);
        let reflects = [record.reflects, record.traced];
        // A held inset picture showing it shows the old payload, and a spot tile its old cutout.
        self.insets.redraw();
        self.shadows.forget_maps();
        // The main list tests through-hair flags at record time, even for a late edit.
        self.view_lists.forget_world();
        if family == MaterialFamily::Foliage {
            // A new sway, bend or flutter changes the reach even in the same wind.
            self.lights.bounds_changed();
        }
        // An eye that moves to another layer keeps its pipelines, but its draws move among the
        // variant's (M1 C6). A material that starts or stops reflecting changes whether the
        // ambient pass prefilters the reflection cube, which the draw list's rebuild decides
        // (M1 C7), and one that starts or stops asking for the trace which instances trace (M6 W10).
        if before.is_some_and(|(before, old_layer, reflected)| {
            before == flags && (old_layer != layer || reflected != reflects)
        }) {
            self.scene.materials_changed();
        }
        // Only the families meshes draw with pick pipelines by their flags.
        if before.map(|(flags, ..)| flags) != Some(flags)
            && let Some(variant) = SurfaceVariant::of_material(family, flags)
        {
            // A new static permutation: its draws move to other pipelines, built for every
            // format already drawn (meshes in another format build theirs when uploaded); and
            // eyes through hair, if it draws through now.
            let through_hair = flags.contains(MaterialFlags::THROUGH_HAIR);
            self.checked_build(|renderer| {
                for format in PositionFormat::ALL {
                    if renderer.pipelines.mesh(format).is_some() {
                        renderer.pipelines.prepare_variant(&renderer.device, format, variant);
                        if through_hair {
                            renderer.pipelines.prepare_through_hair(&renderer.device, format, variant);
                        }
                    }
                }
            });
            self.scene.materials_changed();
        }
    }

    /// Uploads the materials `mesh` embeds, one handle per material slot, for
    /// [`Self::upload_mesh`]. Embedded materials reference no textures (importers make no texture
    /// assets). A slot bound to a material asset fails with [`RenderError::UnresolvedMaterial`]:
    /// [`Self::upload_slot_materials`] resolves those.
    pub fn upload_embedded_materials(
        &mut self,
        mesh: &ArchivedMesh,
    ) -> Result<Vec<MaterialHandle>, RenderError> {
        self.upload_slot_materials(mesh, |_| None)
    }

    /// One material handle per slot of `mesh`, for [`Self::upload_mesh`]: the materials it embeds
    /// are uploaded, and slots bound to material assets take the handles `assets` gives for their
    /// IDs (the asset runtime uploads a mesh's materials before the mesh, M1 A4). All or nothing:
    /// a slot `assets` can't resolve ([`RenderError::UnresolvedMaterial`]), or an embedded
    /// material that is invalid, of a family meshes don't draw with or names a texture, fails
    /// before anything is uploaded, and a failure partway (a family's buffer full) takes back the
    /// materials uploaded before it. [`Self::upload_mesh_with_slots`] also takes them back if the
    /// mesh then fails.
    pub fn upload_slot_materials(
        &mut self,
        mesh: &ArchivedMesh,
        assets: impl Fn(AssetId) -> Option<MaterialHandle>,
    ) -> Result<Vec<MaterialHandle>, RenderError> {
        let mut resolved = Vec::with_capacity(mesh.materials.len());
        for slot in mesh.materials.iter() {
            resolved.push(match &slot.material {
                ArchivedSlotMaterial::Embedded(material) => {
                    check_embedded(material)?;
                    None
                }
                ArchivedSlotMaterial::Asset(id) => Some(assets(*id).ok_or_else(|| {
                    RenderError::UnresolvedMaterial { slot: slot.name.to_string(), id: *id }
                })?),
            });
        }
        self.all_or_nothing(|renderer| {
            mesh.materials
                .iter()
                .zip(resolved)
                .map(|(slot, resolved)| match &slot.material {
                    ArchivedSlotMaterial::Embedded(material) => renderer.upload_material(material, |_| None),
                    ArchivedSlotMaterial::Asset(_) => Ok(resolved.expect("asset slot resolved above")),
                })
                .collect()
        })
    }

    /// Uploads `mesh` with its slots' materials, as [`Self::upload_slot_materials`] and then
    /// [`Self::upload_mesh`] would, but all or nothing: if the mesh fails (an invalid mesh,
    /// foliage materials on a mesh that can't draw them, a full mesh pool), the materials just
    /// uploaded for it are taken back too, so content the renderer rejects uses up no material
    /// slots however often it is retried (RA-005). How the asset runtime uploads a mesh.
    pub fn upload_mesh_with_slots(
        &mut self,
        mesh: &ArchivedMesh,
        assets: impl Fn(AssetId) -> Option<MaterialHandle>,
    ) -> Result<MeshHandle, RenderError> {
        self.all_or_nothing(|renderer| {
            let materials = renderer.upload_slot_materials(mesh, assets)?;
            renderer.upload_mesh(mesh, &materials)
        })
    }

    /// Runs `upload`, taking back every material it uploaded if it fails. `upload` must give out no handle of a material
    /// it uploads unless it succeeds, and the mesh pool must be unchanged when it fails (its
    /// uploads and replacements change nothing when they fail).
    fn all_or_nothing<T>(
        &mut self,
        upload: impl FnOnce(&mut Self) -> Result<T, RenderError>,
    ) -> Result<T, RenderError> {
        let mark = self.materials.mark();
        let result = upload(self);
        if result.is_err() {
            self.materials.roll_back(mark);
            self.update_pool_stats();
        }
        result
    }

    /// Whether a zone may use this mesh in a field kind. A trip can check the incoming
    /// zone's meshes without replacing the field still on screen.
    pub fn is_field_mesh(&self, mesh: MeshHandle) -> bool {
        FoliageField::draws_mesh(mesh, &self.meshes, self.materials.records())
    }

    /// Sets the kinds of the foliage field (M6 G2a, the [`foliage_field`](crate::foliage_field)
    /// module): the plants a zone's cells place, each a static foliage mesh uploaded already, in
    /// the order its scatter sets number them. Takes every cell out, and builds the field's pipelines
    /// for the kinds' meshes, on this thread (the zone's load): a zone without scatter sets none and
    /// builds none. An empty list clears the field.
    pub fn set_field_kinds(&mut self, kinds: &[FieldKind]) -> Result<(), FieldError> {
        self.field.set_kinds(kinds, &self.meshes, self.materials.records())?;
        self.shadows.forget_maps();
        // Grass reads its interaction buffer (M6 W15b): kinds holding grass that no load declared build foliage's
        // pipelines with it here, on the load's thread; kinds without grass leave a declared read as it is, and
        // the grass ring's edge with it (M6 G4b).
        if self.field.has_grass() {
            let on = BuildOn::sources(self.edited_shaders);
            self.checked_build(|renderer| {
                renderer.read_trail(on);
            });
        }
        if self.settings.foliage_field.enabled && self.field.has_kinds() {
            self.build_field_pipelines();
        }
        Ok(())
    }

    /// Whether the field's main-pass surfaces are built with the grass ring's edge (M6 G4b,
    /// `FOLIAGE_GRASS_EDGE`): from the first load declaring grass, or kinds holding it, where the tier draws the
    /// edge, as the trail's read is.
    #[must_use]
    pub fn field_draws_grass_edge(&self) -> bool {
        self.pipelines.grass_edge()
    }

    /// Sets an editor's preview of the foliage field (M6 G2c, G7's foliage pane): every chunk at a
    /// forced level, or the main view drawn with the canopy proxies the cascades cast; `None` for
    /// none, as a game and a capture have. Not a tier setting. A change chooses every chunk's level
    /// afresh on the next frame, as a camera cut does. A preview stands still
    /// ([`FieldPreview::still`]): an editor's viewport doesn't step its clock, so it never crossfades.
    pub fn set_field_preview(&mut self, preview: Option<FieldPreview>) {
        let preview =
            preview.map_or_else(FieldPreview::default, |preview| FieldPreview { still: true, ..preview });
        self.field_preview_cut |= preview != self.field_preview;
        self.field_preview = preview;
    }

    /// Puts `atlases` in the foliage field's kinds' impostor atlases' places, kind by kind (M6 W16b): the kinds
    /// set's atlases from another top, after a tier change raised or lowered their textures, or their textures
    /// again. Their plants stay and nothing is built. Refused unless each kind with an atlas gets one and each
    /// without gets none: a kind that gains or loses one is a new kind set ([`Self::set_field_kinds`]).
    pub fn set_field_atlases(&mut self, atlases: &[Option<FieldImpostor>]) -> Result<(), FieldError> {
        self.field.set_atlases(atlases)
    }

    /// Makes foliage, an entity's and the field's, read grass's interaction buffer (M6 W15b) as the tier reads it,
    /// building every foliage pipeline built so far again with it, where `on` says. Never turned off again: a
    /// zone without grass after one with it keeps the read, at the refill's cost, rather than build every
    /// foliage pipeline again at its load. Returns the pipelines built.
    pub(crate) fn read_trail(&mut self, on: BuildOn) -> u32 {
        self.trail_wanted = true;
        // And the field's surfaces draw the grass ring's edge (M6 G4b) where the tier does: the field's alone, built
        // again when it next builds.
        self.pipelines.set_grass_edge(self.settings.foliage_field.grass_edge);
        self.pipelines.set_trail(&self.device, self.settings.grass_trail.read(), on)
    }

    /// Foliage's read of grass's interaction buffer that a load declaring it builds (M6 W15b,
    /// [`PipelineInventory::grass_trail`]), if it changes what's built.
    fn expected_trail(&self, inventory: &PipelineInventory) -> Option<crate::grass_trail::TrailRead> {
        inventory.grass_trail.then(|| self.settings.grass_trail.read())
    }

    /// Places a cell's plants in the foliage field (M6 G2a): `chunks`, each one kind's plants in one
    /// chunk square, replacing what `cell` held. What a zone's cell activation calls with its cooked
    /// scatter set's chunks (G2b's `place_scatter`). The plants are laid out and the buffer written
    /// once on the next frame, however many cells change before it; the cascades are drawn again on
    /// their turns only if plants of a kind that casts changed (grass casts none).
    pub fn place_field_cell(&mut self, cell: [i32; 2], chunks: &[FieldChunk<'_>]) -> Result<(), FieldError> {
        self.place_field_chunks(cell, chunks.iter().copied())
    }

    /// [`Self::place_field_cell`] for chunks built on demand from a cell's plant ranges.
    pub fn place_field_chunks<'a>(
        &mut self,
        cell: [i32; 2],
        chunks: impl Iterator<Item = FieldChunk<'a>>,
    ) -> Result<(), FieldError> {
        if self.field.place(cell, chunks)? {
            self.shadows.forget_maps();
        }
        Ok(())
    }

    /// Takes a cell's plants out of the foliage field (M6 G2a); whether it held any.
    pub fn remove_field_cell(&mut self, cell: [i32; 2]) -> bool {
        let removed = self.field.remove(cell);
        if removed == Some(true) {
            self.shadows.forget_maps();
        }
        removed.is_some()
    }

    /// Validates and uploads a cooked mesh, read in place ([`sapphire_assets::mesh::Mesh::read`]),
    /// into the mesh pool, drawing material slot `i` with `materials[i]`: anime character,
    /// environment or foliage materials, mixed freely within a mesh and across them (each submesh
    /// draws through its family's shader). Its streams are copied as they are; all its LODs'
    /// indices are uploaded and LOD0 is drawn. A skinned or morphed mesh also uploads its skin and
    /// morph targets, and each of its instances is drawn from its own skinning outputs, in its
    /// bind pose until a packet poses it ([`SkinnedInstance`](crate::SkinnedInstance)). Foliage
    /// materials need a static mesh cooked with its foliage stream
    /// ([`RenderError::NoFoliageStream`], [`RenderError::DeformedFoliage`]; see the [`foliage`]
    /// module).
    ///
    /// The first mesh with f32 positions, or skinned or morphed, also builds the f32 pipelines;
    /// the first skinned or morphed one the skinning and character prepass pipelines.
    pub fn upload_mesh(
        &mut self,
        mesh: &ArchivedMesh,
        materials: &[MaterialHandle],
    ) -> Result<MeshHandle, RenderError> {
        let materials = self.submesh_materials(materials)?;
        let families = materials.iter().filter_map(|material| self.materials.record(material.handle));
        check_foliage(mesh, families.map(|record| record.family))?;
        let (handle, moves) = self.meshes.upload(&self.device, &self.queue, mesh, &materials)?;
        for material in &materials {
            self.materials.add_use(material.handle);
        }
        self.prepare_mesh(handle, &materials, moves);
        self.scene.mesh_uploaded();
        self.update_pool_stats();
        Ok(handle)
    }

    /// Gives mesh `handle` back: its room in the mesh pool goes to later uploads, and the materials it
    /// embeds with it, once no instance draws it and no frame can be reading it (the `retire` module).
    /// Until then it draws as it did. A handle that's already freed, or isn't this renderer's, frees
    /// nothing. Instances a later packet gives this handle draw nothing.
    pub fn free_mesh(&mut self, handle: MeshHandle) {
        if self.meshes.free(handle) {
            self.update_pool_stats();
        }
    }

    /// Asks the mesh pool to give the device back what it holds past its floor (M5 D9): from the next
    /// [`Self::prepare`], after what that frame retires, its parts move to buffers at their floor, a few a
    /// frame, until it's there ([`Self::compacting_meshes`]). The floor is the room the meshes uploaded
    /// and not given back need, at the pool's growth step. Nothing draws differently, and frames already
    /// submitted keep reading the old buffers until the fence lets them go. Ask under a wipe, as a zone
    /// trip's arrival does: a frame that compacts allocates and copies.
    pub fn compact_meshes(&mut self) {
        self.meshes.ask_compaction();
        self.update_pool_stats();
    }

    /// Sends mesh uploads through the mesh pool's staging ring (`true`, the default) or by
    /// `Queue::write_buffer` alone, which the ring was measured against (M5 D9). For measurements.
    #[doc(hidden)]
    pub fn stage_mesh_uploads(&mut self, ring: bool) {
        if !self.device_lost {
            self.meshes.stage_uploads(&self.queue, ring);
        }
    }

    /// Leaves the characters' capsule masks empty (M5 L18) while the main view still reads them, so
    /// no pixel walks a capsule; `false` bins them again. Only a view that reads the masks loses its
    /// capsules' shadows and occlusion, which the GPU test `the_main_view_reads_the_masks` holds.
    /// Debug builds only, so a shipping build has no knob to pay for.
    #[cfg(debug_assertions)]
    #[doc(hidden)]
    pub fn blank_capsule_masks(&mut self, blank: bool) {
        self.lights.capsule_bins_mut().blank(blank);
    }

    /// The receivers' constants `Pipelines` built its surfaces with, by name (water's pipelines take their own copy and
    /// the footprints' stamps none): the tier's shadow constants and any arm's riding them (M6 V5d's `SHELTER_GATHER`
    /// off under [`ShelterRead::Loads`]); none with shadows off. For tests that prove an arm reaches the pipelines when
    /// the frames it draws are the same bytes.
    #[doc(hidden)]
    pub fn receiver_constants(&self) -> Option<Vec<(&'static str, f64)>> {
        self.pipelines.receiver_constants().map(<[_]>::to_vec)
    }

    /// Each shadow cascade as the last frame left it (M5 D8): what its receivers read of its fit
    /// (its square in light space and its depth range, as `area` then `depth` of WGSL's
    /// `ShadowCascade`) and its map's depth, texel by texel, read back once the GPU is done with
    /// the work submitted. For tests that compare kept cascades with cascades drawn in turns.
    #[doc(hidden)]
    pub fn shadow_cascades(&self) -> Vec<([f32; 8], Vec<f32>)> {
        let cascades = self.shadows.read_cascades(&self.device, &self.queue);
        let fit = |cascade: &crate::shadows::GpuCascade| bytemuck::cast([cascade.area, cascade.depth]);
        cascades.into_iter().map(|(cascade, depth)| (fit(&cascade), depth)).collect()
    }

    /// The light space the last frame's shadow cascades were fitted in (M6 S1g): its x, y and z axes, z toward the
    /// light, as their receivers take a world position into it. For tests that find the texels a view's receivers
    /// read.
    #[doc(hidden)]
    pub fn shadow_light_space(&self) -> [[f32; 3]; 3] {
        self.shadows.light_axes()
    }

    /// The eyes the renderer handed terrain on the last frame prepared (M6 S1g, `TerrainFrame::prepare_casts`), one
    /// per shadow cascade that frame replayed (drew again only because the receivers in view left the region its map
    /// was culled to), each the eye its terrain patches were chosen from; `None` for a cascade that frame cast from its
    /// own eye or didn't cast, and everywhere without terrain. For tests that hold the hand-over.
    #[doc(hidden)]
    pub fn terrain_replay_eyes(&self) -> [Option<[f32; 3]>; crate::shadows::MAX_CASCADES] {
        let frame = self.terrain.as_ref().map(|terrain| &terrain.frame);
        std::array::from_fn(|index| frame.and_then(|frame| frame.replay(index)))
    }

    /// As [`Self::terrain_replay_eyes`], the eyes the renderer handed the foliage field on the last frame prepared, to
    /// rank each cascade that frame replayed's chunks from (M6 S1g, `FieldFrameInputs::replay_eyes`); `None` for the
    /// rest. For tests that hold the hand-over.
    #[doc(hidden)]
    pub fn field_replay_eyes(&self) -> [Option<[f32; 3]>; crate::shadows::MAX_CASCADES] {
        self.field.replay_eyes().map(|eye| eye.map(|eye| eye.to_array()))
    }

    /// Starts grass's interaction buffer over from the next frame (M6 V8a): the trail and deep snow's press at
    /// rest, every body read as standing. A zone's change calls it, whatever foliage the zones hold, so no zone
    /// shows the last one's lanes or trenches; setting a field's kinds ([`Self::set_field_kinds`]) does too.
    /// `covers` is the arriving zone's [`Self::declare_cover`]: whether it may lay a cover (false on a close).
    pub fn reset_interaction_buffer(&mut self, covers: bool) {
        self.field.trail_mut().reset();
        self.declare_cover(covers);
    }

    /// Whether the zone on stage may lay a cover (M6 V8a; the stage's `may_cover`, its plan's or a tool's
    /// weather): deep snow's press has textures and draws only while it may. The refill's pipeline stays built
    /// once a load declared a cover (`make_press`, from the load's warm-up), so a zone that may cover after one that may not never
    /// waits on a build; its textures come with the zone's first frame and go with the zone.
    pub fn declare_cover(&mut self, covers: bool) {
        self.press_declared = covers;
    }

    /// Deep snow's press as the work submitted left it (M6 V8a): its side and its texels, row by row, read
    /// back once the GPU is done from the trenches' buffer the cover reads (M6 V8b, V8c); none without a press. For
    /// tests that compare it with the CPU's twin ([`snow_press::press_texel`](crate::snow_press::press_texel)).
    #[doc(hidden)]
    pub fn snow_press_texels(&self) -> Option<(u32, Vec<crate::snow_press::PressTexel>)> {
        self.field.trail().press().read(&self.device, &self.queue)
    }

    /// Each shadow cascade's bounds as the last frame left them (M6 S3), where the shadows classify: per
    /// square of 8 × 8 texels, row by row, the nearest caster's depth over it and its next across, down and
    /// both, then the farthest's, read back once the GPU is done with the work submitted. For tests that
    /// hold the bounds to the maps ([`Self::shadow_cascades`]).
    #[doc(hidden)]
    pub fn shadow_cascade_bounds(&self) -> Vec<(Vec<f32>, Vec<f32>)> {
        self.shadows.read_bounds(&self.device, &self.queue)
    }

    /// How finely the last estimated frame's views read each streamed texture (M5 M5, the `coverage`
    /// module): what the stage's streamer wants of each texture's levels. Its `frame` counts the
    /// estimates ([`Self::estimate_texture_coverage`]).
    pub fn texture_coverage(&self) -> TextureCoverageFrame<'_> {
        self.texture_coverage.frame()
    }

    /// Estimates how finely the last recorded frame's views read each streamed texture, from their lists
    /// ([`Self::texture_coverage`]), once a recorded frame; nothing if no frame was recorded since. Call it
    /// before the next [`Self::prepare`] changes what the frame drew and before uploads change what its
    /// draws refer to: the stage does at the top of its loading, while it streams textures, and times it
    /// there, so a frame that doesn't stream pays nothing.
    pub fn estimate_texture_coverage(&mut self) {
        let Some(views) = self.coverage_views.take() else { return };
        self.texture_coverage.estimate(&CoverageInputs {
            list: self.scene.draw_list(),
            characters: self.characters.table(),
            slots: self.scene.slots(),
            meshes: self.meshes.records(),
            materials: self.materials.records(),
            lists: &self.view_lists,
            views,
            kept: self.shadows.kept(),
            field: self.field.reads(),
        });
    }

    /// Whether a compaction asked for isn't over: the last frame prepared left the pool above its floor.
    pub fn compacting_meshes(&self) -> bool {
        self.meshes.compacting()
    }

    /// Whether the mesh pool is at its floor for the meshes it holds now, those freed and still drawn
    /// among them.
    pub fn meshes_at_floor(&self) -> bool {
        self.meshes.at_floor()
    }

    /// Gives material `handle` back: its slot goes to later uploads and its group 3 lets go of its
    /// textures, once no mesh draws with it and no frame can be reading it (the `retire` module). Until
    /// then it draws as it did. A handle that's already freed, or isn't this renderer's, frees nothing.
    /// A sky naming this handle later draws the default sky.
    pub fn free_material(&mut self, handle: MaterialHandle) {
        if self.materials.free(handle) {
            self.update_pool_stats();
        }
    }

    /// Raises `texture`, asset `id`, by `levels`, the levels just above its top, from the new top down
    /// (M5 M4): a new texture holding them and the levels it kept, which every material binding `id`
    /// binds from now on ([`GpuTexture::raised`], the `mip_streaming` module). The new levels' writes and
    /// the kept ones' copies reach the GPU ahead of the next frame's work, outside its passes, and the old
    /// texture is let go of once no frame can be reading it. Several levels at once make one new texture.
    ///
    /// Ask [`Self::may_raise`] first to keep to the frame's budget: the renderer counts the bytes and
    /// doesn't refuse a raise past it. Fails, changing nothing, if `levels` aren't
    /// the texture's levels just above its top.
    pub fn raise_texture(
        &mut self,
        id: AssetId,
        texture: &mut GpuTexture,
        levels: &[&ArchivedTextureLevel],
    ) -> Result<(), RenderError> {
        profiling::scope!("Renderer::raise_texture");
        // The live flag: a device lost since `prepare` can't map the belt's buffers.
        if self.mip_streaming.lost() {
            return Err(RenderError::DeviceLost);
        }
        let label = self.labels.then_some("raised texture");
        let (staging, encoder) = self.mip_streaming.writes(&self.device);
        let raised = texture.raised(&self.device, staging, encoder, levels, label)?;
        let written = levels.iter().map(|level| level.data().len() as u64).sum();
        let staged = levels.iter().map(|level| raised.staged_bytes(level.level())).sum();
        self.replace_texture(id, texture, raised, written, Replaced::Raised { written, staged });
        Ok(())
    }

    /// Starts raising `texture`, asset `id`, by `levels`, the levels just above its top from the new top down, off
    /// the frame's thread (M6 J4, the `raise_staging` module): an IO worker writes them into staging over the next
    /// frame or few, and [`Self::land_raise`] raises the texture on the first update that finds them written, as
    /// [`Self::raise_texture`] does at once. Their bytes count against this frame's budget now
    /// ([`Self::may_raise`]), but for `charged` of them, which an earlier frame's counted: a raise staged again, its
    /// first staging dropped (by a lower under it) or overtaken (by levels come since). One raise of a texture at a
    /// time: a second cancels the first. Fails, changing nothing, if `levels` aren't the texture's levels just above
    /// its top, or on a lost device.
    pub fn stage_raise(
        &mut self,
        id: AssetId,
        texture: &GpuTexture,
        levels: &[CpuResident<TextureLevel>],
        charged: u64,
    ) -> Result<(), RenderError> {
        profiling::scope!("Renderer::stage_raise");
        if self.mip_streaming.lost() {
            return Err(RenderError::DeviceLost);
        }
        let views: Vec<&ArchivedTextureLevel> = levels.iter().map(CpuResident::view).collect();
        let top = texture.raise_top(&views)?;
        let (staged, _) = texture.staged_layout(top);
        let frame = self.fence.frame();
        self.mip_streaming.stage(id, texture.top(), staged, levels.to_vec(), charged, frame);
        Ok(())
    }

    /// Raises `texture`, asset `id`, by the raise [`Self::stage_raise`] staged for it once its worker has written its
    /// levels, or reports that it's still writing; with `wait` (a capture's finishing), it waits for the worker
    /// first. Landed, the texture is raised as [`Self::raise_texture`] raises one. A raise dropped since it was
    /// staged (its device lost, or the texture's top no longer the one it was staged from) fails with the texture
    /// as it was; so does a texture with none staged.
    pub fn land_raise(
        &mut self,
        id: AssetId,
        texture: &mut GpuTexture,
        wait: bool,
    ) -> Result<RaiseLanding, RenderError> {
        profiling::scope!("Renderer::land_raise");
        let (raise, buffer) = match self.mip_streaming.take_staged(id, wait) {
            Taken::Writing => return Ok(RaiseLanding::Writing),
            Taken::Written(raise, buffer) => (raise, buffer),
            // Its worker wrote nothing: on a lost device, or a staging that failed (a map refused, a panic caught).
            Taken::Dropped if self.mip_streaming.lost() => return Err(RenderError::DeviceLost),
            Taken::Dropped => return Err(RenderError::RaiseDropped(id)),
            Taken::Nothing => return Err(RenderError::RaiseDropped(id)),
        };
        // The live flag: nothing unmaps or copies from a buffer once the device is lost; the raise goes whole.
        if self.mip_streaming.lost() {
            return Err(RenderError::DeviceLost);
        }
        if texture.top() != raise.from_top {
            self.mip_streaming.give_back(buffer);
            return Err(RenderError::RaiseDropped(id));
        }
        buffer.unmap();
        let label = self.labels.then_some("raised texture");
        let encoder = self.mip_streaming.encoder(&self.device);
        let raised = texture.raised_from(&self.device, encoder, &buffer, &raise.levels, label);
        self.mip_streaming.copies_from(buffer);
        let frames = self.fence.frame().saturating_sub(raise.frame);
        let how = Replaced::Landed { frames };
        self.replace_texture(id, texture, raised, raise.written, how);
        Ok(RaiseLanding::Landed)
    }

    /// Drops the raise [`Self::stage_raise`] staged for texture `id`, if any: its levels are never written to the
    /// texture.
    pub fn cancel_raise(&mut self, id: AssetId) {
        self.mip_streaming.cancel_staged(id);
    }

    /// Hold this renderer's next staging write with its buffer mapped, until the guard opens or drops.
    #[doc(hidden)]
    #[must_use = "the latch opens when the guard drops"]
    pub fn pause_next_staging(&mut self) -> crate::staging_gate::Closed {
        self.mip_streaming.pause_next_staging()
    }

    /// The staging buffers raises staged off the frame's thread have made since the renderer was: a raise that
    /// reuses a free one makes none (M6 J4's tests).
    #[doc(hidden)]
    pub fn staging_buffers_made(&self) -> u64 {
        self.mip_streaming.staging_made()
    }

    /// The raises staged off the frame's thread and not yet landed, a cancelled one whose worker hasn't answered
    /// among them (M6 J4's tests).
    #[doc(hidden)]
    pub fn staging_in_flight(&mut self) -> u32 {
        self.mip_streaming.staging_in_flight()
    }

    /// Lowers `texture`, asset `id`, to level `top`, under its top and no deeper than its tail's: a new
    /// texture of the levels from `top` down, which every material binding `id` binds from now on, as
    /// [`Self::raise_texture`] makes and binds one. The levels it dropped are the caller's to give back.
    pub fn lower_texture(
        &mut self,
        id: AssetId,
        texture: &mut GpuTexture,
        top: u32,
    ) -> Result<(), RenderError> {
        profiling::scope!("Renderer::lower_texture");
        let label = self.labels.then_some("lowered texture");
        let encoder = self.mip_streaming.encoder(&self.device);
        let lowered = texture.lowered(&self.device, encoder, top, label)?;
        self.replace_texture(id, texture, lowered, 0, Replaced::Lowered);
        Ok(())
    }

    /// Swaps `new` in for `texture`, rebinds the materials binding `id` to it and retires the old one
    /// until the frame that submits the copies out of it is finished. `written` are the bytes of levels
    /// written into `new` rather than copied from `texture`.
    fn replace_texture(
        &mut self,
        id: AssetId,
        texture: &mut GpuTexture,
        new: GpuTexture,
        written: u64,
        how: Replaced,
    ) {
        let copied = new.bytes() - written;
        let old = std::mem::replace(texture, new);
        // A caster reading it casts through other levels now (M5 D8): the cascades and spot tiles
        // it's in are drawn again.
        let (shadows, field) = (&mut self.shadows, &mut self.field);
        let rebinds = self.materials.rebind(&self.device, &self.layouts.materials, id, texture, |material| {
            shadows.texture_changed(material);
            field.texture_changed(material);
            self.insets.texture_changed(material);
        });
        // Frames up to the one being prepared or recorded may draw the old texture, and the copies out of
        // it are submitted by the next at the latest.
        let last_read = self.fence.frame() + 1;
        self.mip_streaming.replaced(old, last_read, how, copied, rebinds);
    }

    /// Notes that texture `id` changed in place (hot reload): the shadows of what casts reading it, and the sky
    /// cube's faces if the sky draws with it (M6 line 51).
    fn texture_rewritten(&mut self, id: AssetId) {
        let (shadows, field, sky) = (&mut self.shadows, &mut self.field, &mut self.sky);
        self.materials.binding(id, |material| {
            shadows.texture_changed(material);
            field.texture_changed(material);
            self.insets.texture_changed(material);
            sky.texture_rewritten(material);
        });
    }

    /// Writes `level` over `texture`'s, as hot reload hands a changed level: one of the levels it holds
    /// above its tail, of the same size and format. The texture stays the same object, so nothing
    /// rebinds; copies into it from a raise not yet submitted go first.
    pub fn rewrite_texture_level(
        &mut self,
        texture: &GpuTexture,
        level: &ArchivedTextureLevel,
    ) -> Result<(), RenderError> {
        self.mip_streaming.submit(&self.queue);
        texture.write_level(&self.queue, level)?;
        self.texture_rewritten(level.texture());
        Ok(())
    }

    /// Writes `tail`'s levels over `texture`'s tail, as hot reload hands a new version of the same shape:
    /// the levels above stay as they are, and nothing rebinds. A tail of another shape makes a new
    /// texture ([`GpuTexture::upload_tail`]) that the materials binding it are uploaded again with.
    /// `id` is the texture's, which the materials bind it by.
    pub fn rewrite_texture_tail(
        &mut self,
        id: AssetId,
        texture: &GpuTexture,
        tail: &TextureTail<'_>,
    ) -> Result<(), RenderError> {
        self.mip_streaming.submit(&self.queue);
        texture.write_tail(&self.queue, tail)?;
        self.texture_rewritten(id);
        Ok(())
    }

    /// Submits the copies of the textures raised and lowered since the last frame was prepared, which
    /// the next [`Self::prepare`] or [`Self::record`] does anyway: for an app that reads a raised texture
    /// outside the renderer's frames, as a test does.
    pub fn submit_texture_copies(&mut self) {
        self.mip_streaming.submit(&self.queue);
    }

    /// Whether a raise writing `bytes` of levels fits what's left of the frame's budget for raising
    /// textures ([`Self::set_mip_budget`]) before the next [`Self::prepare`]: the first raise of a frame
    /// always does, however large, as the asset server lets one upload through.
    pub fn may_raise(&self, bytes: u64) -> bool {
        self.mip_streaming.may_write(bytes)
    }

    /// Sets the bytes each frame may write by raising textures ([`crate::DEFAULT_MIP_BUDGET`] until
    /// then): a tier's and a device's choice, as the asset server's upload budget is.
    pub fn set_mip_budget(&mut self, bytes: u64) {
        self.mip_streaming.set_budget(bytes);
    }

    /// Counts no frame past `frame` as finished, or with `None` goes back to the queue's word, for tests
    /// of what a slow GPU would do.
    #[cfg(test)]
    pub(crate) fn hold_frames_at(&mut self, frame: Option<u64>) {
        self.fence.hold_at(frame);
    }

    /// Where mesh `handle` is in the pool, for tests of what's given to whom.
    #[cfg(test)]
    pub(crate) fn mesh_placement(&self, handle: MeshHandle) -> crate::mesh_pool::Placement {
        self.meshes.records()[handle.index()].placement
    }

    /// Works out which instances each view draws this frame (M5 D3, the `view_cull` module): the
    /// main view of `camera`, drawn at `size` onto `output` with temporal AA's `jitter`, and each
    /// inset the frame shows; then which views drew each instance, its shadows' included, for
    /// skinning and [`Self::drawn_by`]. With the verdicts, the level of detail the main view's
    /// family draws each instance at (M5 D4), afresh for every one after a camera `cut`.
    fn cull_views(
        &mut self,
        camera: &CameraData,
        size: (u32, u32),
        output: (u32, u32),
        jitter: [f32; 2],
        (wind, cut): (&WindPush, bool),
    ) {
        let pad = view_cull::PAD_PIXELS + jitter[0].abs().max(jitter[1].abs());
        let hull = self.outlines.widest();
        let mut views = [None; view_cull::CULL_VIEWS];
        views[0] = Some(CullView::new(camera, size, output, pad, hull));
        let mut drawn = [false; view_cull::CULL_VIEWS];
        drawn[0] = true;
        for (index, inset) in self.insets.cull_views().into_iter().enumerate() {
            if let Some(inset) = inset {
                views[index + 1] = Some(CullView::new(&inset.camera, inset.scene, inset.scene, pad, hull));
                drawn[index + 1] = inset.draws;
            }
        }
        let materials = &self.materials;
        let stands = self.insets.stands().stands;
        let inputs = CullInputs {
            list: self.scene.draw_list(),
            slots: self.scene.slots(),
            meshes: self.meshes.records(),
            margin: |record: &MeshRecord, region: &Sphere| wind_margin(materials, record, wind, region),
            trail: Some(self.field.trail().stirred()),
            reach: self.outlines.reach(),
            stands,
            views,
            levels: self.level_settings(),
            cut,
        };
        self.view_cull.record(&inputs);
        let shadows = &self.shadows;
        self.view_cull.publish(stands, &drawn, |slot| shadows.cast_level(slot));
        self.stats.view_culling = self.view_cull.stats();
        self.stats.levels = self.view_cull.level_stats();
    }

    /// Bins the frame's shadow and AO capsules into the clusters of the main view of `camera`, drawn
    /// at `size` with temporal AA's `jitter` (M5 L18): whether its pixels read the masks.
    fn bin_capsules(&mut self, camera: &CameraData, size: (u32, u32), jitter: [f32; 2]) -> bool {
        let (shadows, toward_light) = self.shadows.capsules();
        let shadows = capsule_bins::gather(shadows);
        let occlusion = capsule_bins::gather(self.ambient.capsules());
        let bins = self.lights.capsule_bins_mut();
        let read = bins.bin(camera, size, jitter, (shadows.as_slice(), toward_light), occlusion.as_slice());
        self.stats.capsule_bins = bins.stats();
        read
    }

    /// Which views drew the instance `id` in the last recorded frame (M5 D3): the main view, a
    /// shadow (a cascade or a character map), its inset. What animates instances reads it in the
    /// next frame, to spend less on what nothing drew; a character's parts are instances each,
    /// drawn if any is. It is a frame late: it holds no margin for the camera's turn or a
    /// character's move since, so a reader that holds poses by it must add its own (and cut over
    /// at a camera cut). `None` for an instance the renderer doesn't hold.
    pub fn drawn_by(&self, id: InstanceId) -> Option<DrawnBy> {
        let slot = self.scene.slots().slot(id)?;
        Some(self.view_cull.drawn_by(slot))
    }

    /// Moves what's been freed along, after a packet's deltas: what nothing in this frame draws is
    /// retired, and what no unfinished frame can read goes back to the free lists. Then the mesh pool
    /// takes its part of a compaction asked for ([`Self::compact_meshes`]), before anything this frame
    /// reads a mesh's record. Only a frame with something retired pays for asking the queue.
    fn settle_freed(&mut self) {
        let finished = self.fence.finished();
        self.mip_streaming.release_finished(finished);
        if self.mip_streaming.retiring() > 0 {
            self.fence.ask(&self.queue);
        }
        if self.meshes.retiring() + self.materials.retiring() == 0 && !self.meshes.compacting() {
            return;
        }
        let last_read = self.fence.last_frame();
        let Self { meshes, materials, scene, .. } = self;
        meshes.retire_unused(scene.slots().live().map(|(_, mesh)| mesh), last_read, |slots| {
            for slot in slots {
                materials.drop_use(slot.material.handle);
                if slot.embedded {
                    materials.free(slot.material.handle);
                }
            }
        });
        materials.retire_unused(last_read);
        let finished = self.fence.finished();
        self.meshes.release_finished(finished);
        self.materials.release_finished(finished);
        // On a lost device nothing draws, and a new renderer starts its pool over.
        let compacted =
            (!self.device_lost).then(|| self.meshes.compact(&self.device, &self.queue, last_read)).flatten();
        if let Some(moves) = compacted {
            // Every range a frame reads is read from the records from here on: the draw list (and so
            // shadows, outlines, fog cards, view culling, insets and the debug views, which read it)
            // rebuilds, skinning's jobs read their sources at record, and the draws bind the pool's
            // buffers as they record.
            self.scene.meshes_moved();
            if moves.deformable {
                self.skinning.sources_moved();
            }
        }
        if self.meshes.retiring() + self.materials.retiring() > 0 {
            self.fence.ask(&self.queue);
        }
        self.update_pool_stats();
    }

    /// Replaces mesh `handle` in place with `mesh`, as [`Self::upload_slot_materials`] and
    /// [`Self::upload_mesh`] would upload it, under the same handle: instances draw the new mesh
    /// from the next frame, skinned ones from their bind pose until posed again. This is how hot
    /// reload (A8) and live link (A9) apply a changed mesh. The materials the new mesh embeds
    /// rewrite, slot by slot, the material slots the old mesh's embedded ones had where the family
    /// matches, rather than taking new ones; slots bound to material assets take `assets`'
    /// handles, as in [`Self::upload_slot_materials`]. The old streams' room in the mesh pool is
    /// given back. Fails, changing nothing, if the mesh or a material it embeds is invalid, a
    /// slot can't be resolved, or the mesh pool or a material buffer is too full: materials it
    /// uploaded for slots that needed new ones are taken back.
    ///
    /// Call it between frames, before [`Self::prepare`]. A frame prepared before the call still
    /// holds the old mesh's draws: recorded after it, that frame leaves unskinned the instances
    /// the new mesh no longer fits, which start over on it from the next frame.
    pub fn update_mesh(
        &mut self,
        handle: MeshHandle,
        mesh: &ArchivedMesh,
        assets: impl Fn(AssetId) -> Option<MaterialHandle>,
    ) -> Result<(), RenderError> {
        /// What a slot draws with: a material asset's handle, one of the old mesh's embedded
        /// materials rewritten, or a new one.
        enum Plan<'m> {
            Asset(MaterialHandle),
            Rewrite(MaterialHandle, &'m ArchivedMaterial),
            Upload(&'m ArchivedMaterial),
        }
        if !self.meshes.is_current(handle) {
            return Err(RenderError::UnknownMesh(handle));
        }
        if self.meshes.is_variant(handle) {
            return Err(RenderError::VariantReplaced(handle));
        }
        let old_slots = &self.meshes.records()[handle.index()].slots;
        if old_slots.len() != mesh.materials.len() && !self.meshes.variants_of(handle).is_empty() {
            return Err(RenderError::VariantSlots { slots: old_slots.len(), found: mesh.materials.len() });
        }
        mesh.validate()?;
        // Every slot is resolved and checked before anything is uploaded or rewritten.
        let mut plans = Vec::with_capacity(mesh.materials.len());
        let mut families = Vec::with_capacity(mesh.materials.len());
        for (index, slot) in mesh.materials.iter().enumerate() {
            plans.push(match &slot.material {
                ArchivedSlotMaterial::Asset(id) => {
                    let handle = assets(*id).ok_or_else(|| RenderError::UnresolvedMaterial {
                        slot: slot.name.to_string(),
                        id: *id,
                    })?;
                    self.submesh_materials(&[handle])?;
                    families.extend(self.materials.record(handle).map(|record| record.family));
                    Plan::Asset(handle)
                }
                ArchivedSlotMaterial::Embedded(material) => {
                    // Checked to name no textures, so rewriting one after the pool has the new
                    // mesh can't fail.
                    check_embedded(material)?;
                    families.push(material.family);
                    let reusable =
                        old_slots.get(index).filter(|old| old.embedded).map(|old| old.material.handle);
                    match reusable {
                        Some(old)
                            if self.materials.record(old).is_some_and(|r| r.family == material.family) =>
                        {
                            Plan::Rewrite(old, material)
                        }
                        _ => Plan::Upload(material),
                    }
                }
            });
        }
        check_foliage(mesh, families.into_iter().chain(self.variant_families(handle)))?;
        let frame = self.fence.frame();
        let (materials, moves, old) = self.all_or_nothing(|renderer| {
            let mut handles = Vec::with_capacity(plans.len());
            for plan in &plans {
                handles.push(match *plan {
                    Plan::Asset(handle) | Plan::Rewrite(handle, _) => handle,
                    Plan::Upload(material) => renderer.upload_material(material, |_| None)?,
                });
            }
            let materials = renderer.submesh_materials(&handles)?;
            let (moves, old) = renderer.meshes.replace(
                &renderer.device,
                &renderer.queue,
                handle,
                mesh,
                &materials,
                frame,
            )?;
            Ok((materials, moves, old))
        })?;
        for material in &materials {
            self.materials.add_use(material.handle);
        }
        for slot in &old.slots {
            self.materials.drop_use(slot.material.handle);
            // A slot the new mesh has no use for, which was this mesh's alone.
            if slot.embedded && !materials.iter().any(|new| new.handle == slot.material.handle) {
                self.materials.free(slot.material.handle);
            }
        }
        for plan in plans {
            if let Plan::Rewrite(handle, material) = plan {
                self.update_material(handle, material, |_| None)?;
            }
        }
        self.prepare_mesh(handle, &materials, moves);
        self.rederive_variants(handle);
        self.lights.bounds_changed();
        self.shadows.forget_maps();
        self.scene.mesh_replaced(handle);
        self.insets.redraw();
        self.update_pool_stats();
        Ok(())
    }

    /// Publishes already uploaded meshes under existing handles, all or nothing. Upload every
    /// replacement first; a preparation failure can then free those temporary handles while
    /// leaving all existing meshes intact. Each handle may occur only once in the batch.
    ///
    /// Call between frames, before `prepare`. The temporary `prepared` handles must not have
    /// been given to instances. On success they own the displaced records and are freed through
    /// the usual deferred retirement, preserving their material uses and unfinished GPU readers.
    /// Existing handles keep their identity; pipelines were built by the preparatory uploads.
    pub fn adopt_meshes(&mut self, replacements: &[(MeshHandle, MeshHandle)]) -> Result<(), RenderError> {
        let handles = || replacements.iter().flat_map(|&(existing, prepared)| [existing, prepared]);
        for (index, handle) in handles().enumerate() {
            if !self.meshes.is_current(handle) {
                return Err(RenderError::UnknownMesh(handle));
            }
            if handles().take(index).any(|previous| previous == handle) {
                return Err(RenderError::RepeatedMeshAdoption);
            }
            if self.meshes.is_variant(handle) {
                return Err(RenderError::VariantReplaced(handle));
            }
        }
        for &(existing, prepared) in replacements {
            let slots = |handle: MeshHandle| self.meshes.records()[handle.index()].slots.len();
            if slots(existing) != slots(prepared) && !self.meshes.variants_of(existing).is_empty() {
                return Err(RenderError::VariantSlots { slots: slots(existing), found: slots(prepared) });
            }
            if self.variant_families(existing).any(|family| family == MaterialFamily::Foliage) {
                let record = &self.meshes.records()[prepared.index()];
                check_foliage_stream(record.deform().is_some(), record.foliage.is_some())?;
            }
        }
        for &(existing, prepared) in replacements {
            self.meshes.swap_records(existing, prepared);
            self.scene.mesh_replaced(existing);
            self.meshes.free(prepared);
            self.rederive_variants(existing);
        }
        if !replacements.is_empty() {
            self.lights.bounds_changed();
            self.shadows.forget_maps();
            self.insets.redraw();
            self.update_pool_stats();
        }
        Ok(())
    }

    /// Uploads a costume or skin variant of mesh `base` (M6 W19: C9's cooked `Variant`, which names the base's
    /// slots by index): each of `slots` says what one slot of `base`, by its index, draws instead, another
    /// material or nothing; a slot it doesn't name draws the base's. The variant shares the base's ranges of the
    /// mesh pool: its streams, indices, skin and morphs are the base's, with no second copy, and each of its
    /// instances is skinned from them as the base's are. A variant of a variant is one of its base, its slots
    /// laid over the first's.
    ///
    /// **What it costs over its base:** no byte of the mesh pool's buffers; a record on the CPU (a copy of the
    /// base's: its levels' draws, its bounds and its skin's reach, a few kilobytes for a character) and a use
    /// of each material it draws with, whose parameter slot and textures are the material's own. An instance
    /// draws the base's draws less one for each hidden slot (and its outline, prepass and shadow draws with
    /// them). A static part on a joint (a variant's attachment) is a mesh of its own, drawn by an instance of
    /// its own the caller places: its bytes and draws are that mesh's.
    ///
    /// Its materials' pipelines are built with it, as an upload's are, unless they were prewarmed (a load
    /// declares every look its packs hold, `sapphire_assets::PipelineKey::of_variant`, so that switching builds
    /// nothing). The base outlives it: freed while a variant is current, the base's ranges wait for the variant
    /// to go too. Replacing the base ([`Self::update_mesh`], [`Self::adopt_meshes`]) makes each variant again
    /// over the new one, which must have as many slots; a variant itself can't be replaced. Fails, changing
    /// nothing, if `base` isn't current, a slot is past its base's or named twice, a material isn't this
    /// renderer's or of a family meshes draw with, a foliage material is asked of a base that can't draw one, or
    /// the pool has no room for a record.
    pub fn upload_mesh_variant(
        &mut self,
        base: MeshHandle,
        slots: &[(u32, VariantSlot)],
    ) -> Result<MeshHandle, RenderError> {
        if !self.meshes.is_current(base) {
            return Err(RenderError::UnknownMesh(base));
        }
        let count = self.meshes.records()[base.index()].slots.len();
        let mut choices = vec![SlotChoice::Base; count];
        for (index, &(slot, choice)) in slots.iter().enumerate() {
            let named_before = slots[..index].iter().any(|&(earlier, _)| earlier == slot);
            let Some(entry) = choices.get_mut(slot as usize).filter(|_| !named_before) else {
                return Err(RenderError::VariantSlot { slot, slots: count });
            };
            *entry = match choice {
                VariantSlot::Hidden => SlotChoice::Hidden,
                VariantSlot::Material(handle) => {
                    let material = self.submesh_materials(&[handle])?[0];
                    if self
                        .materials
                        .record(handle)
                        .is_some_and(|record| record.family == MaterialFamily::Foliage)
                    {
                        let record = &self.meshes.records()[base.index()];
                        check_foliage_stream(record.deform().is_some(), record.foliage.is_some())?;
                    }
                    SlotChoice::Material(material)
                }
            };
        }
        let handle = self.meshes.share(base, &choices)?;
        let record = &self.meshes.records()[handle.index()];
        let used: Vec<MaterialHandle> = record.slots.iter().map(|slot| slot.material.handle).collect();
        let drawn: Vec<SubmeshMaterial> = record.lods[0].iter().map(|submesh| submesh.material).collect();
        for material in used {
            self.materials.add_use(material);
        }
        self.prepare_mesh(handle, &drawn, PoolMoves::default());
        self.scene.mesh_uploaded();
        self.update_pool_stats();
        Ok(handle)
    }

    /// Replacement must also suit every material override that will survive it. Inherited slots
    /// have already been checked with the base.
    fn variant_families(&self, owner: MeshHandle) -> impl Iterator<Item = MaterialFamily> {
        self.meshes
            .variant_materials(owner)
            .filter_map(|handle| self.materials.record(handle).map(|r| r.family))
    }

    /// Makes each variant over mesh `owner` again from its record as it is now, after the base was replaced:
    /// their material uses move to the new records' and their pipelines are built.
    fn rederive_variants(&mut self, owner: MeshHandle) {
        for variant in self.meshes.variants_of(owner) {
            let old = self.meshes.rederive(variant);
            let record = &self.meshes.records()[variant.index()];
            let used: Vec<MaterialHandle> = record.slots.iter().map(|slot| slot.material.handle).collect();
            let drawn: Vec<SubmeshMaterial> = record.lods[0].iter().map(|submesh| submesh.material).collect();
            for material in used {
                self.materials.add_use(material);
            }
            for slot in &old.slots {
                self.materials.drop_use(slot.material.handle);
            }
            self.prepare_mesh(variant, &drawn, PoolMoves::default());
            self.scene.mesh_replaced(variant);
        }
    }

    /// The draw-side record of each of `materials`, which must be this renderer's and of a family
    /// meshes draw with.
    fn submesh_materials(&self, materials: &[MaterialHandle]) -> Result<Vec<SubmeshMaterial>, RenderError> {
        materials
            .iter()
            .map(|&handle| {
                let record = self.materials.record(handle).ok_or(RenderError::UnknownMaterial(handle))?;
                if !MESH_FAMILIES.contains(&record.family) {
                    return Err(RenderError::NotDrawable(record.family));
                }
                Ok(SubmeshMaterial { handle, slot: record.slot })
            })
            .collect()
    }

    /// Builds what mesh `handle`, just placed in the pool with `materials`, draws with: the
    /// pipelines of its position format (the prepasses' among them) and its materials'
    /// permutations and eyes through hair, its format's shadow caster, and for a skinned or
    /// morphed mesh the skinning pipeline.
    fn prepare_mesh(&mut self, handle: MeshHandle, materials: &[SubmeshMaterial], moves: PoolMoves) {
        self.checked_build(|renderer| renderer.build_mesh_pipelines(handle, materials, moves));
    }

    /// [`Self::prepare_mesh`]'s pipelines, built from the current shader sources.
    fn build_mesh_pipelines(&mut self, handle: MeshHandle, materials: &[SubmeshMaterial], moves: PoolMoves) {
        let record = &self.meshes.records()[handle.index()];
        let format = record.draw_format();
        let deforms = record.deform().is_some();
        let keys: Vec<PipelineKey> = materials
            .iter()
            .filter_map(|material| {
                let record = self.materials.record(material.handle)?;
                Some(PipelineKey {
                    family: record.family,
                    flags: record.flags,
                    format,
                    reflection: record.reflects,
                })
            })
            .collect();
        let before = self.pipeline_builds.stats().first_use_builds;
        self.prepare_keys(format, &keys);
        if deforms {
            self.skinning.enable(&self.device, &self.pipeline_builds, &self.shaders);
        }
        // Only a key something built for: the key another key's draws cover wasn't a miss.
        if self.pipeline_builds.stats().first_use_builds != before {
            let listed = &self.prewarmed_keys;
            self.pipeline_builds.unlisted(keys.iter().copied().filter(|key| !listed.contains(key)));
        }
        if moves.deformable {
            self.skinning.sources_moved();
        }
    }

    /// Builds post's variants of `variants`, with those of every earlier call and of
    /// [`RenderSettings::post_variants`], ahead of the frames that draw them: every combination
    /// of their switches ([`PostVariants`]), so the first frame drawing one doesn't stall to
    /// compile it. Apps call it at load with what their frames may draw beyond the settings':
    /// the variants of every screen effect preset gameplay may push (`sapphire_world`'s
    /// `EffectLibrary::post_variants`), so an effect shows on the frame it fires. Says how many
    /// pipelines it built; a [`Self::prewarm`], so it waits for the warm-up.
    pub fn prewarm_post(&mut self, variants: PostVariants) -> u32 {
        profiling::scope!("Renderer::prewarm_post");
        self.prewarm(&PipelineInventory { post: variants, ..PipelineInventory::default() })
    }

    /// Starts building the renderer's shaders from `sources` off the frame thread (hot reload,
    /// live link; see the `shader_builds` module): every program with a changed file is checked
    /// with naga, then its module and every pipeline built from its old version are built again
    /// on a worker, each on the layout it had, so every bind group stays valid, while frames go on
    /// drawing with the pipelines in use. The [`prepare`](Self::prepare) after the build is
    /// complete swaps the whole new set in (a rebuilt sky also draws its whole cube again that
    /// frame), and the sources become those pipelines built later use (new permutations,
    /// formats, skinning). Unchanged programs keep what they have.
    ///
    /// Nothing waits on the build: [`Self::shader_outcomes`] answers the request once it is
    /// swapped in, or with the error that kept it out (the file and line, or which pipelines wgpu
    /// refused), the renderer drawing on with the shaders it has. A request made while a build
    /// runs supersedes it; base a request on [`Self::requested_shader_sources`] to keep what the
    /// requests before it changed. Sources equal to those in use are answered at once, building
    /// nothing.
    pub fn request_shader_sources(&mut self, sources: ShaderSources) -> ShaderRequest {
        profiling::scope!("Renderer::request_shader_sources");
        // Assembled as this device reads reflection probes, whatever the sources say.
        let request = self.builds.request(sources.for_device(self.shaders.read(), &self.device));
        let id = request.id;
        if let Some(request) = self.builds.supersede(request) {
            self.start_shader_build(request);
        }
        id
    }

    /// Holds every build's worker before it builds until `gate` opens (tests).
    #[cfg(test)]
    pub(crate) fn hold_shader_builds(&mut self, gate: std::sync::Arc<crate::shader_builds::Gate>) {
        self.builds.hold = Some(gate);
    }

    /// The answers to [`Self::request_shader_sources`] given since they were last taken, oldest
    /// first: each answers its request and every earlier one still waiting.
    pub fn shader_outcomes(&mut self) -> impl Iterator<Item = ShaderOutcome> + '_ {
        self.builds.outcomes()
    }

    /// The newest shader sources asked for: those of a request building or waiting to build, or
    /// else those in use ([`Self::shader_sources`]). What a new request builds on to keep the
    /// changes of those before it.
    pub fn requested_shader_sources(&self) -> &ShaderSources {
        self.builds.requested().unwrap_or(&self.shaders)
    }

    /// Builds the renderer's shaders from `sources` now, on this thread, and swaps them in from
    /// the next recorded frame: what [`Self::request_shader_sources`] does on a worker, for tests
    /// and tools that want the new pipelines before going on. If any program fails, nothing
    /// changes and the error says which file and line, or which pipelines wgpu refused. A request
    /// still building starts again on top of these sources once it finishes.
    pub fn set_shader_sources(&mut self, sources: &ShaderSources) -> Result<ShaderUpdate, ShaderError> {
        profiling::scope!("Renderer::set_shader_sources");
        // Assembled as this device reads reflection probes, whatever the sources say.
        let sources = &sources.clone().for_device(self.shaders.read(), &self.device);
        let changed = self.changed_programs(sources);
        if changed.is_empty() {
            self.take_shader_text(sources.clone());
            return Ok(ShaderUpdate::default());
        }
        let job = self.shader_job(sources, changed);
        let rebuilt = job.run(&Cancel::default()).expect("nothing cancels a build on its own thread")?;
        Ok(self.swap_pipelines(rebuilt, sources.clone()))
    }

    /// Retain the entire source set, even when only a reader unused on this device changed.
    fn take_shader_text(&mut self, sources: ShaderSources) {
        self.edited_shaders = !sources.is_compiled_in();
        self.shaders = sources;
    }

    /// The programs whose files differ between the sources in use and `sources`.
    fn changed_programs(&self, sources: &ShaderSources) -> Vec<Program> {
        Program::ALL.into_iter().filter(|&program| self.shaders.differs(sources, program)).collect()
    }

    /// A build of `changed`'s programs from `sources`: each owner's step, from what it has built
    /// so far.
    fn shader_job(&self, sources: &ShaderSources, changed: Vec<Program>) -> Job {
        let device = &self.device;
        let has = |program| changed.contains(&program);
        let mesh = changed.iter().any(|program| program.is_mesh());
        Job {
            sources: sources.clone(),
            device: device.clone(),
            mesh: mesh.then(|| self.pipelines.rebuild(device, &changed)),
            terrain: self
                .terrain_built
                .as_ref()
                .filter(|_| has(Program::Terrain))
                .map(|_| self.terrain_step(self.terrain_stamp())),
            ice: self
                .ice_built
                .as_ref()
                .filter(|_| has(Program::Environment))
                .map(|_| self.ice_step(self.ice_stamp())),
            field: has(Program::Foliage).then(|| self.field.rebuild(device)).flatten(),
            // Only those built so far: the plainest sky's, and the variants of materials drawn
            // since.
            sky: has(Program::Sky).then(|| self.sky.rebuild()),
            // None before the first body or a load with water.
            water: has(Program::Water).then(|| self.water.rebuild()).flatten(),
            // Only those built so far: the variants built ahead and those frames drew.
            post: has(Program::Post).then(|| self.post.rebuild()),
            temporal: has(Program::Temporal)
                .then(|| self.temporal.as_deref().map(Temporal::rebuild))
                .flatten(),
            clusters: has(Program::Clusters).then(|| self.lights.rebuild_clusters(device)).flatten(),
            skinning: has(Program::Skinning)
                .then(|| self.skinning.rebuild(device, &self.pipeline_builds))
                .flatten(),
            shadows: has(Program::Shadows).then(|| self.shadows.rebuild(device)).flatten(),
            // Only those built so far: none without a grid or GTAO.
            ambient: has(Program::Ambient).then(|| self.ambient.rebuild()),
            // The debug views' own (their copies of the mesh pipelines follow those at the next
            // frame).
            debug_views: has(Program::DebugView)
                .then(|| self.debug_views.as_ref().map(|views| views.rebuild()))
                .flatten(),
            // None until a frame had lines.
            debug_draw: has(Program::DebugDraw)
                .then(|| self.debug_draw.as_ref().map(|draw| draw.rebuild()))
                .flatten(),
            // None until declared or a frame had drops.
            precipitation: has(Program::Precipitation)
                .then(|| self.precipitation.as_ref().map(|draw| draw.rebuild()))
                .flatten(),
            // None until declared or a frame had a beam.
            beams: has(Program::Beams).then(|| self.beams.as_ref().map(|draw| draw.rebuild())).flatten(),
            // None until a load declared a cover.
            snow_press: (has(Program::SnowPress) && self.field.trail().press().has_pipeline())
                .then(|| self.press_step()),
            // None until declared or a frame lit the grid.
            froxels: has(Program::Froxels)
                .then(|| self.froxels.as_ref().map(|draw| draw.rebuild()))
                .flatten(),
            // Only those built so far: none before the first effect, and the meshes' none before the first
            // effect mesh.
            vfx: self.vfx.rebuild(
                has(Program::Vfx),
                has(Program::VfxMesh),
                has(Program::VfxDecal),
                has(Program::VfxDistortion),
                has(Program::VfxStateless),
            ),
            ui: has(Program::Ui).then(|| self.ui.rebuild()).flatten(),
            measure: has(Program::Measure)
                .then(|| self.measure.as_deref().map(|measure| measure.rebuild(device)))
                .flatten(),
            unseen: has(Program::Shadows)
                .then(|| self.unseen.as_deref().map(|unseen| unseen.rebuild(device)))
                .flatten(),
            screen_reflections: has(Program::ScreenReflections)
                .then(|| self.screen_reflections.as_deref().map(ScreenReflectionPass::rebuild))
                .flatten(),
            changed,
        }
    }

    /// What the renderer has built: a build off the frame thread swaps in only if this is what it
    /// was when its snapshot was taken.
    fn built(&self) -> Built {
        Built {
            sources: self.stats.shader_rebuilds,
            tier_generation: self.tier_generation,
            terrain: self.terrain_built.as_ref().map(|_| self.terrain_stamp()),
            ice: self.ice_built.as_ref().map(|_| self.ice_stamp()),
            field: self.field.pipelines_built(),
            mesh: self.pipelines.fingerprint(),
            sky: self.sky.pipelines_built(),
            water: self.water.pipelines_built(),
            post: self.post.pipelines_built(),
            skinning: self.skinning.built(),
            shadows: self.shadows.pipelines_built(),
            ambient: self.ambient.pipelines_built(),
            debug_views: self.debug_views.as_ref().map(|views| views.pipelines_built()),
            debug_draw: self.debug_draw.is_some(),
            precipitation: self.precipitation.as_ref().map_or(0, |draw| 1 + u32::from(draw.has_lookups())),
            beams: self.beams.is_some(),
            snow_press: self.field.trail().press().has_pipeline(),
            froxels: self.froxels.is_some(),
            vfx: self.vfx.pipelines_built(),
            ui: self.ui.pipeline_built(),
        }
    }

    /// Starts building `request` on a worker, or answers it if its sources change nothing.
    fn start_shader_build(&mut self, request: Request) {
        let changed = self.changed_programs(&request.sources);
        if changed.is_empty() {
            self.take_shader_text(request.sources.clone());
            self.builds.answer(request, Ok(ShaderUpdate::default()));
            return;
        }
        let job = self.shader_job(&request.sources, changed);
        let built = self.built();
        self.builds.spawn(request, job, built);
    }

    /// At a frame boundary, before anything reads a pipeline: swaps a finished build in, answers
    /// one that failed, starts one again whose snapshot the renderer has built past, and starts
    /// a request that superseded the build that just stopped. Never waits on a build. On a lost
    /// device (`device_lost`) a finished build is answered with the loss instead: wgpu drops the
    /// loss's errors, so its error scopes caught nothing, but what it built is dead.
    fn poll_shader_builds(&mut self, device_lost: bool) {
        let Some((request, built, finished)) = self.builds.poll() else { return };
        match finished {
            // Never swapped in: a newer request superseded it.
            _ if self.builds.superseded() => {}
            // Only a supersession cancels a running build, but should one end so anyway, it
            // builds again rather than go unanswered.
            None => self.start_shader_build(request),
            Some(_) if device_lost => {
                let changed = self.changed_programs(&request.sources);
                let programs = changed.iter().map(|program| program.name()).collect::<Vec<_>>().join(", ");
                let message = "the GPU device was lost; nothing built on it is kept".to_owned();
                self.builds.answer(request, Err(ShaderError::Pipeline { programs, message }));
            }
            // Pipelines were built (or sources set) since its snapshot, which it lacks.
            Some(_) if built != self.built() => {
                tracing::debug!(
                    target: LOG_TARGET,
                    ?built,
                    now = ?self.built(),
                    "shaders built again: pipelines were built meanwhile"
                );
                self.builds.restarted();
                self.start_shader_build(request);
            }
            Some(Err(error)) => self.builds.answer(request, Err(error)),
            Some(Ok(rebuilt)) => {
                let update = self.swap_pipelines(rebuilt, request.sources.clone());
                self.builds.answer(request, Ok(update));
            }
        }
        if let Some(waiting) = self.builds.take_waiting() {
            self.start_shader_build(waiting);
        }
    }

    /// Replaces every rebuilt owner's pipelines, all at once, and builds from `sources` from now
    /// on.
    fn swap_pipelines(&mut self, rebuilt: Rebuilt, sources: ShaderSources) -> ShaderUpdate {
        let Rebuilt {
            mesh,
            terrain,
            ice,
            field,
            sky,
            water,
            post,
            temporal,
            clusters,
            skinning,
            shadows,
            ambient,
            debug_views,
            debug_draw,
            precipitation,
            beams,
            snow_press,
            froxels,
            vfx,
            ui,
            measure,
            unseen,
            screen_reflections,
            update,
        } = rebuilt;
        if let Some(pipeline) = snow_press {
            self.field.trail_mut().press_mut().set_pipeline(Some(pipeline));
        }
        if let Some(water) = water {
            self.water.set_pipelines(water);
        }
        if let Some(mesh) = mesh {
            self.pipelines = mesh;
        }
        if let Some(field) = field {
            self.field.adopt(field, &self.pipelines);
        }
        if let Some((pipelines, stamp)) = terrain {
            if let Some(active) = &mut self.terrain {
                active.pipelines = pipelines.clone();
                active.built = stamp.clone();
                self.stats.terrain_pipelines = pipelines.count();
            }
            self.terrain_built = Some((pipelines, stamp));
        }
        if let Some(ice) = ice {
            self.ice_built = Some(ice);
        }
        if let Some(sky) = sky {
            self.sky.set_pipelines(sky);
        }
        if let Some(post) = post {
            self.post.set_pipelines(post);
        }
        if let (Some(pipelines), Some(temporal)) = (temporal, self.temporal.as_mut()) {
            temporal.set_pipelines(pipelines);
        }
        if let Some(clusters) = clusters {
            self.lights.set_cluster_pipelines(clusters);
        }
        if let Some(skinning) = skinning {
            self.skinning.set_pipeline(skinning);
        }
        if let Some(shadows) = shadows {
            self.shadows.set_pipelines(shadows);
        }
        if let Some(ambient) = ambient {
            self.ambient.set_pipelines(ambient);
        }
        if let (Some(debug), Some(views)) = (debug_views, self.debug_views.as_mut()) {
            views.set_pipelines(debug);
        }
        if let (Some(pipeline), Some(draw)) = (debug_draw, self.debug_draw.as_mut()) {
            draw.set_pipeline(pipeline);
        }
        if let (Some(pipelines), Some(draw)) = (precipitation, self.precipitation.as_mut()) {
            draw.set_pipelines(pipelines);
        }
        if let (Some(pipeline), Some(draw)) = (beams, self.beams.as_mut()) {
            draw.set_pipeline(pipeline);
        }
        if let (Some(pipelines), Some(draw)) = (froxels, self.froxels.as_mut()) {
            draw.set_pipelines(pipelines);
        }
        if let Some(vfx) = vfx {
            self.vfx.set_pipelines(vfx);
        }
        if let Some(ui) = ui {
            self.ui.set_pipelines(ui);
        }
        if let (Some(pipelines), Some(counter)) = (measure, self.measure.as_mut()) {
            counter.set_pipelines(pipelines);
        }
        if let (Some(pipelines), Some(counter)) = (unseen, self.unseen.as_mut()) {
            counter.set_pipelines(pipelines);
        }
        if let (Some(pipeline), Some(pass)) = (screen_reflections, self.screen_reflections.as_mut()) {
            pass.set_pipeline(pipeline);
        }
        self.take_shader_text(sources);
        self.stats.shader_rebuilds += 1;
        // Every changed program was replaced above. Unaffected pipelines still match these sources.
        self.stamp_surface_sources();
        // Held inset pictures and spot tiles were drawn by the pipelines just replaced.
        self.insets.redraw();
        self.shadows.forget_maps();
        tracing::info!(target: LOG_TARGET, programs = update.programs, pipelines = update.pipelines, "shaders rebuilt");
        update
    }

    /// After a shader or tier swap the held terrain and ice were built with the current sources.
    fn stamp_surface_sources(&mut self) {
        let sources = self.stats.shader_rebuilds;
        if let Some(terrain) = &mut self.terrain {
            terrain.built.0 = sources;
        }
        if let Some((_, stamp)) = &mut self.terrain_built {
            stamp.0 = sources;
        }
        if let Some((_, stamp)) = &mut self.ice_built {
            stamp.0 = sources;
        }
    }

    /// Makes the environment's surfaces the frame's weather's (M5 L4, M6 V5, [`Pipelines::set_weather`]): a wet
    /// frame draws through surfaces built with the wet surfaces, a covered one through those built with the cover,
    /// a bare dry one through those built without either, which are the shader as it was before weather. The swap
    /// is the whole frame's, so draw lists don't change. A load that declared [`PipelineInventory::wet_surfaces`]
    /// or [`PipelineInventory::cover_surfaces`] has those weathers' built, and the swap builds nothing; one that
    /// didn't builds them here, on the frame's thread, as first uses.
    fn follow_weather(&mut self, weather: SurfaceWeather) {
        if self.pipelines.weather() == weather {
            return;
        }
        let built = self.checked_build(|renderer| renderer.pipelines.set_weather(&renderer.device, weather));
        // Held inset pictures were drawn through the surfaces just swapped out.
        self.insets.redraw();
        let SurfaceWeather { wet, covered } = weather;
        tracing::debug!(target: LOG_TARGET, wet, covered, built, "the environment's surfaces follow the weather");
    }

    /// Takes the constants `packet` is the first to need, where no load declared them, and builds every pipeline
    /// built so far that takes one again, as first uses: the fog volumes' (M6 V2), the water's fog on the first frame
    /// under water (M6 W4) and the storm deck's shadow (M6 V12). Before the frame builds anything else, so that what
    /// it's also the first to draw (light beams, rain, a wet surface) is built once, with them (M6 Z1c). Builds
    /// nothing once the pipelines take them.
    fn take_look_constants(&mut self, packet: &FramePacket) {
        let Some(view) = packet.main_view() else { return };
        let volumes = !packet.fog_volumes.is_empty() && !self.pipelines.fog_volumes();
        let under_water = !self.pipelines.under_water()
            && GpuUnderwater::new(packet.underwater.as_ref(), &view.camera).on();
        let clouds = packet.storm.deck.cover > 0.0 && !self.shadows.casts_clouds();
        if !volumes && !under_water && !clouds {
            return;
        }
        self.checked_build(|renderer| {
            let on = BuildOn::sources(renderer.edited_shaders);
            let fog = (volumes || under_water).then(|| renderer.fog_constants(volumes, under_water));
            let clouds = clouds && renderer.settings.shadows.is_some_and(|shadows| shadows.clouds);
            // The mesh families' at once, as a warm-up takes them.
            renderer.pipelines.set_look_constants(&renderer.device, None, fog.clone(), clouds, on);
            if let Some(constants) = fog {
                renderer.fog_volumes_past_the_meshes(constants, on);
            }
            if clouds {
                renderer.clouds_past_the_meshes(on);
            }
        });
    }

    /// Runs `build`, which may build pipelines from the current shader sources. Edited sources
    /// were checked against the pipelines built when they were applied, not against those built
    /// later (another permutation, f32 positions, the skinning pass): if wgpu refuses one of
    /// those, the renderer goes back to the compiled-in shaders, rebuilding every pipeline from
    /// them, rather than draw with an invalid one, and logs why.
    fn checked_build<R>(&mut self, build: impl FnOnce(&mut Self) -> R) -> R {
        if !self.edited_shaders {
            return build(self);
        }
        let validation = self.device.push_error_scope(wgpu::ErrorFilter::Validation);
        let internal = self.device.push_error_scope(wgpu::ErrorFilter::Internal);
        let result = build(self);
        if let Some(error) = scope_error(internal.pop()).or(scope_error(validation.pop())) {
            tracing::error!(
                target: LOG_TARGET,
                %error,
                "a pipeline built from the edited shaders failed; going back to the compiled-in shaders"
            );
            if let Err(error) = self.set_shader_sources(&ShaderSources::compiled_in()) {
                tracing::error!(target: LOG_TARGET, %error, "the compiled-in shaders didn't build");
            }
        }
        result
    }

    /// Builds what the first effect draws through, ahead: its pipelines, its map and its buffers. A
    /// game calls it at load when it has effects to play, so its first hit doesn't compile a
    /// pipeline on the frame it lands. A frame with effects that wasn't prewarmed builds them
    /// itself; a renderer that's never given any makes none of this (see the [`vfx`] module). A
    /// [`Self::prewarm`], so it waits for the warm-up. With an effects atlas resident
    /// ([`Self::load_effect_atlas`], M6 N4b) it builds the textured pair too, as a prewarm of an inventory with
    /// [`PipelineInventory::effect_sheets`] does: a game loads its libraries' atlases first, then calls it. Where
    /// froxel fog's grid is made, the colour pipelines' twins over it too (M6 V14b).
    pub fn prewarm_vfx(&mut self) {
        let (effect_sheets, froxels) = (self.vfx.has_atlases(), self.froxels.is_some());
        self.prewarm(&PipelineInventory {
            effects: true,
            effect_sheets,
            froxels,
            ..PipelineInventory::default()
        });
    }

    /// Uploads an effects library's painted sheets, in the order its simulation lists them, as the library's
    /// atlas (M6 N4b, [`EffectAtlas`]): every frame a layer, from `top`'s level down (Mobile-Low's from 128²), the
    /// whole of it resident until [`Self::release_effect_atlas`]. What it returns is what the library's effects
    /// world plays the sheets by. Builds no pipeline: a load whose effects name sheets declares
    /// [`PipelineInventory::effect_sheets`], or calls [`Self::prewarm_vfx`] after this.
    pub fn load_effect_atlas(
        &mut self,
        gpu: &GpuContext,
        sheets: &[&sapphire_assets::effect_sheet::ArchivedEffectSheet],
        top: sapphire_assets::texture::AtlasTop,
    ) -> Result<EffectAtlas, EffectAtlasError> {
        self.vfx.load_atlas(gpu, sheets, top)
    }

    /// Lets an effects atlas go with its library (M6 N4b): its sprites show their shapes from then on. Says whether
    /// it was held.
    pub fn release_effect_atlas(&mut self, id: sapphire_look::VfxAtlasId) -> bool {
        self.vfx.release_atlas(id)
    }

    /// Starts building everything `inventory` lists that isn't built on the warm-up's threads, which no frame
    /// waits on (M4 H1, the `warm_up` module), while frames go on drawing: so no frame after a load stalls on it
    /// (exit tests 1 and 7). The [`Self::prepare`] after it's built takes it in, and [`Self::is_warm`] then says
    /// so; [`Self::warm_up`] says how far it has got meanwhile. Uploads it's for wait until then, because what an
    /// upload finds unbuilt it builds as a first use, on its frame. Ask as often as a load has more to declare:
    /// it only adds, and a request made while one builds waits for it.
    pub fn warm(&mut self, inventory: &PipelineInventory) -> WarmUpRequest {
        profiling::scope!("Renderer::warm");
        let (request, start) = self.warm_ups.request(inventory);
        if let Some(inventory) = start {
            self.start_warm_up(request, inventory);
        }
        request
    }

    /// Whether what `request` asked for is built and taken in, with every request before it. Never for another
    /// renderer's request ([`Self::owns_warm_up`]).
    pub fn is_warm(&self, request: WarmUpRequest) -> bool {
        self.warm_ups.is_warm(request)
    }

    /// Whether `request` was made of this renderer, and not of one it replaced: a caller holding one across a
    /// renderer made anew (a tier's) asks again.
    pub fn owns_warm_up(&self, request: WarmUpRequest) -> bool {
        self.warm_ups.owns(request)
    }

    /// Whether a warm-up is building or waiting to ([`Self::warm`]): a tier change waits for it (M4 T3).
    pub fn is_warming(&self) -> bool {
        self.warm_ups.stats().warming
    }

    /// After a successful presentation, confirm this device's cache and persist newly completed
    /// warm-ups on the same pool that builds them. A later load may add pipelines to the cache.
    pub fn confirm_pipeline_cache(&self, gpu: &GpuContext) {
        if gpu.pipeline_cache().is_none() || gpu.is_lost() {
            return;
        }
        gpu.confirm_pipeline_cache();
        // Nor while another tier's renderer is made, whose every pipeline would ask for a save of the whole cache.
        if !self.is_warming()
            && !self.pipeline_builds.is_making_a_tier()
            && let Some(save) = gpu.save_warm_up(self.pipeline_builds.stats().prewarmed)
        {
            sapphire_jobs::spawn_warm_up(save);
        }
    }

    /// How far the warm-up has got: what a screen that keeps drawing while it builds shows.
    pub fn warm_up(&self) -> WarmUpProgress {
        self.warm_ups.progress(self.pipeline_builds.stats().warmed_off_frame)
    }

    /// Takes in a warm-up that finished, as [`Self::prepare`] does, for a renderer that draws no frames yet: one
    /// made behind a screen drawn apart ([`InterfaceScreen`](crate::InterfaceScreen), M4 H2's boot). Never waits.
    pub fn take_in_warm_up(&mut self) {
        self.poll_warm_ups();
    }

    /// Counts what this thread builds or waits for from now on as a hitch ([`PipelineStats::frame_thread_builds`],
    /// [`PipelineStats::frame_waits`]), as it would after the renderer's first frame: for a renderer made behind a
    /// screen drawn apart (M4 H2's boot), whose first frame isn't the player's. Exit test 1 counts from the boot
    /// screen's first frame.
    pub fn count_hitches_from_now(&mut self) {
        self.pipeline_builds.frame_started();
        self.pipeline_builds.frame_started();
    }

    /// [`Self::warm`], and waits for it, taking it in: for a load that blocks anyway (a capture, a tool, a test,
    /// and until M4 H2's screens a boot and a zone's load), before the uploads it's for. Its wait after the first
    /// frame, if anything was built, is a hitch ([`PipelineStats::frame_waits`]). Says how many pipelines it
    /// built.
    pub fn prewarm(&mut self, inventory: &PipelineInventory) -> u32 {
        profiling::scope!("Renderer::prewarm");
        let before = self.pipeline_builds.stats();
        let request = self.warm(inventory);
        while !self.is_warm(request) {
            match self.warm_ups.wait() {
                Some(done) => self.take_in(done),
                None => {
                    let (newest, waiting) = self.warm_ups.take_waiting().expect("a request not warm waits");
                    self.start_warm_up(newest, waiting);
                }
            }
        }
        let after = self.pipeline_builds.stats();
        // A wait for a warm-up that found everything built isn't one.
        if after.warmed_off_frame > before.warmed_off_frame {
            self.pipeline_builds.frame_waits();
        }
        after.prewarmed - before.prewarmed
    }

    /// Its mesh pipelines (tests).
    #[cfg(test)]
    pub(crate) fn mesh_pipelines(&self) -> &Pipelines {
        &self.pipelines
    }

    /// Holds every warm-up's task before it builds until `gate` opens (tests).
    #[cfg(test)]
    pub(crate) fn hold_warm_ups(&mut self, gate: std::sync::Arc<crate::shader_builds::Gate>) {
        self.warm_ups.hold = Some(gate);
    }

    /// Starts warming `inventory` for `request` on the warm-up pool, or, if every owner has it, takes it in at
    /// once.
    fn start_warm_up(&mut self, request: WarmUpRequest, inventory: PipelineInventory) {
        let job = self.warm_job(&inventory);
        if job.steps() == 0 {
            self.warm_in(&inventory);
            self.warm_ups.answer(request);
            if let Some((newest, waiting)) = self.warm_ups.take_waiting() {
                self.start_warm_up(newest, waiting);
            }
            return;
        }
        let snapshot = (self.stats.shader_rebuilds, self.pipelines.fingerprint());
        self.warm_ups.spawn(request, inventory, job, snapshot);
    }

    /// Each owner's step for what of `inventory` it lacks (the `warm_up` module).
    fn warm_job(&self, inventory: &PipelineInventory) -> WarmUpJob {
        let device = &self.device;
        let on = BuildOn::sources(self.edited_shaders);
        let keys: Vec<PipelineKey> = inventory.meshes.iter().copied().collect();
        let formats: Vec<PositionFormat> = PositionFormat::ALL
            .into_iter()
            .filter(|&format| keys.iter().any(|key| key.format == format))
            .collect();
        let reflection = keys.iter().any(|key| key.reflection);
        let (grid, probes) = (inventory.probe_grid, inventory.reflection_probes);
        let ambient = (grid || probes).then(|| self.ambient.constants_expecting(grid, probes));
        // The weathers the mesh step keeps (M5 L4, M6 V5).
        let kept = SurfaceWeather {
            wet: inventory.wet_surfaces,
            covered: inventory.cover_surfaces && self.settings.cover_surfaces.cover,
        };
        // The field's, for the formats its foliage keys draw in (M6 G2b), with the constants the mesh step sets. A
        // load that changes these constants moves the field's generation. Include the formats the field holds
        // even when the load declares no new kinds. The field checks which pieces it actually needs to rebuild.
        let clouds = self.expected_clouds(inventory);
        let fog_volumes = self.expected_fog_volumes(inventory);
        let flips = ambient.is_some()
            || fog_volumes.is_some()
            || inventory.grass_trail
            || (clouds && !self.pipelines.casts_clouds());
        // So does one that keeps a weather foliage takes that the live pipelines don't keep (M6 G4), for the field's
        // weathered twins: a scene's own prewarm, after its zone's, may declare a tool's snow.
        let live = self.pipelines.kept_weather();
        let cover = self.settings.cover_surfaces.cover;
        let takes = |wet, covered| self.settings.foliage.weather.takes(cover, wet, covered);
        let weathers = (kept.wet && !live.wet && takes(true, false))
            || (kept.covered && !live.covered && takes(false, true));
        // Either only where the field holds something: a renderer with no field builds none for a later load. Deep
        // snow's press, which a covering load builds with no field, is not the field's (`pipelines_built`).
        let holds = self.field.has_kinds() || self.field.pipelines_built() > 0;
        let rewarms = (flips || weathers) && holds;
        // So does a load that declares V5's cover over terrain built bare: a later inventory than the one that built
        // the ground (a zone's warm-up builds terrain, and a stage's covering weather, or a tool's snow, comes after
        // it).
        let covers = self.weathers_terrain(kept) && !self.terrain_covers();
        let field = (self.settings.foliage_field.enabled && (inventory.foliage_field || rewarms))
            .then(|| {
                let foliage = |format| {
                    inventory.foliage_field
                        && keys
                            .iter()
                            .any(|key| key.format == format && key.family == MaterialFamily::Foliage)
                };
                let mut formats: Vec<PositionFormat> =
                    formats.iter().copied().filter(|&format| foliage(format)).collect();
                // And those it holds, with its kinds' (a load's warm-up's, before its kinds are set).
                if rewarms {
                    for format in self.field.held_formats(&self.pipelines, &self.meshes) {
                        if !formats.contains(&format) {
                            formats.push(format);
                        }
                    }
                }
                self.field.warm(
                    device,
                    &self.pipelines,
                    FieldWarm {
                        ambient: ambient.as_deref(),
                        fog_volumes: fog_volumes.as_deref(),
                        clouds,
                        trail: self.expected_trail(inventory),
                        kept,
                        // The impostor pair for a declared field (M6 W16's decision: the inventory can't see
                        // atlases), else only where its impostor is built or a kind has an atlas.
                        impostors: inventory.foliage_field
                            || self.field.impostor_built()
                            || self.field.has_impostors(),
                        grass_edge: inventory.grass_trail && self.settings.foliage_field.grass_edge,
                    },
                    &formats,
                )
            })
            .flatten();
        let mesh = MeshWarm {
            ambient,
            fades: inventory.fades,
            solid_fades: inventory.solid_fades,
            scene_prepass: inventory.debug_draw,
            wet_surfaces: inventory.wet_surfaces,
            cover_surfaces: kept.covered,
            fog_volumes,
            clouds,
            trail: self.expected_trail(inventory),
            keys,
        };
        let debug_draw = (inventory.debug_draw && self.debug_draw.is_none()).then(|| {
            let (device, builds, color_format) =
                (device.clone(), self.pipeline_builds.clone(), self.color_format);
            let step: Step<DebugDraw> =
                Box::new(move |sources, _| DebugDraw::new(&device, color_format, sources, &builds));
            step
        });
        // With its pipeline over froxel fog's grid where the load declares that too (M6 V14b); and the pass made already
        // made again where the load brings fog constants (M6 V17).
        let late_fog = self.late_fog(inventory);
        let refog = |held: Option<&[(&'static str, f64)]>, fog: &[(&'static str, f64)]| {
            held.is_some_and(|held| held != fog)
        };
        let rain = self.precipitation.as_deref();
        let held_lookups = rain.is_some_and(PrecipitationDraw::has_lookups);
        let precipitation = ((inventory.precipitation && rain.is_none())
            || refog(rain.map(PrecipitationDraw::fog), &late_fog.rain))
        .then(|| self.precipitation_step(inventory.froxels || held_lookups, late_fog.rain));
        // Or just that pipeline, where the pass is made already without it (a rainy zone without the grid before).
        let precipitation_lookups = self
            .precipitation
            .as_deref()
            .filter(|_| inventory.precipitation && inventory.froxels && self.froxels_drawn())
            .filter(|_| precipitation.is_none())
            .and_then(|draw| draw.lookups_step((self.layouts.frame(FrameGroup::World), &self.layouts.view)));
        let beams = ((inventory.beams && self.beams.is_none())
            || refog(self.beams.as_deref().map(BeamDraw::fog), &late_fog.beams))
        .then(|| self.beams_step(late_fog.beams));
        // Deep snow's press (M6 V8a), where the load may lay a cover.
        let press_lacking = !self.field.trail().press().has_pipeline();
        let snow_press =
            (inventory.cover_surfaces && self.makes_press() && press_lacking).then(|| self.press_step());
        let froxels = (inventory.froxels && self.froxels.is_none()).then(|| self.froxels_step()).flatten();
        WarmUpJob {
            sources: self.shaders.clone(),
            device: device.clone(),
            edited: self.edited_shaders,
            mesh: self.pipelines.warm(device, mesh, on),
            shadows: self.shadows.warm(device, &formats, clouds),
            ambient: self.ambient.warm(inventory.probe_grid, reflection, inventory.reflection_probes),
            skinning: inventory.skinning.then(|| self.skinning.warm(device, &self.pipeline_builds)).flatten(),
            post: self.post.warm(
                inventory.post,
                inventory.insets,
                &inventory.color_vision,
                inventory.focus,
                self.declares_bends(inventory),
                on,
            ),
            vfx: self.vfx.warm(
                VfxParts {
                    sprites: inventory.effects,
                    meshes: inventory.effect_meshes,
                    decals: inventory.decals,
                    stamps: inventory.footprints,
                    distortion: self.declares_bends(inventory),
                    mask: true,
                    sheets: inventory.effect_sheets,
                    banded: inventory.effect_bands,
                    mesh_bands: inventory.effect_mesh_bands,
                    strip_bands: inventory.effect_strip_bands,
                    stateless: inventory.stateless_effects,
                    stateless_sheets: inventory.stateless_effects && inventory.effect_sheets,
                    // Over froxel fog's grid (M6 V14b), where the load declares it and the renderer draws it.
                    lookups: inventory.froxels && self.froxels_drawn(),
                },
                self.expected_fog_volumes(inventory).as_deref(),
                on,
            ),
            ui: inventory.ui.then(|| self.ui.warm()).flatten(),
            sky: self.sky.warm(
                &inventory.sky,
                (inventory.storm_sky, inventory.sky_optics),
                &self.materials,
                self.expected_fog_volumes(inventory),
                on,
            ),
            water: self.water.warm(
                WaterParts::declared(inventory),
                self.expected_fog_volumes(inventory),
                self.expected_clouds(inventory),
                on,
            ),
            debug_draw,
            precipitation,
            precipitation_lookups,
            beams,
            froxels,
            // Live terrain too where the load turns the cloud shadows or a cover on (M6 V12, V5), though it may
            // declare none.
            terrain: (inventory.terrain || ((flips || covers) && self.terrain.is_some()))
                .then(|| {
                    let ambient = if grid || probes {
                        self.ambient.constants_expecting(grid, probes)
                    } else {
                        self.pipelines.ambient_constants().to_vec()
                    };
                    let fog_volumes = self.expected_fog_volumes(inventory);
                    let fog_volumes =
                        fog_volumes.unwrap_or_else(|| self.pipelines.fog_volume_constants().to_vec());
                    // With the covered pipelines where the load may draw a cover (M6 V5) or rain (M6 W24).
                    let covered = self.weathers_terrain(kept) || self.terrain_covers();
                    let clouds = self.expected_clouds(inventory) || self.pipelines.casts_clouds();
                    self.warm_terrain(ambient, fog_volumes, covered, clouds)
                })
                .flatten(),
            field,
            // The ice's pipelines where the load has a frozen body and the tier draws ice (M6 V6), with the
            // constants terrain's take; and the ice built so far where the load turns the cloud shadows on (M6 V12),
            // though it may declare none.
            ice: ((inventory.ice || (flips && self.ice_built.is_some())) && self.settings.ice_surfaces.ice)
                .then(|| {
                    let ambient = if grid || probes {
                        self.ambient.constants_expecting(grid, probes)
                    } else {
                        self.pipelines.ambient_constants().to_vec()
                    };
                    let fog_volumes = self.expected_fog_volumes(inventory);
                    let fog_volumes =
                        fog_volumes.unwrap_or_else(|| self.pipelines.fog_volume_constants().to_vec());
                    // With the scene prepass's where the load turns that pass on (debug lines) or it's on.
                    let prepass = inventory.debug_draw || self.pipelines.reads_scene_prepass();
                    // Casting the storm deck's shadow where the load may storm or the receivers cast it (M6 V12).
                    let clouds = self.expected_clouds(inventory) || self.pipelines.casts_clouds();
                    self.warm_ice(ambient, fog_volumes, prepass, clouds)
                })
                .flatten(),
            snow_press,
        }
    }

    /// The fog's constants a load that declares fog volumes (`PipelineInventory::fog_volumes`, M6 V2) or water
    /// (`water` or `ocean`, M6 W4: the water's fog under a surface) builds its fogged pipelines with, with any they
    /// already take: what a warm-up builds the mesh families', the sky's, the water's and terrain's with, and what
    /// taking it in finds they were built with. `None` for one that declares neither.
    fn expected_fog_volumes(&self, inventory: &PipelineInventory) -> Option<Vec<(&'static str, f64)>> {
        let under_water = inventory.water || inventory.ocean;
        (inventory.fog_volumes || under_water).then(|| self.fog_constants(inventory.fog_volumes, under_water))
    }

    /// The fogged pipelines' fog constants with the fog volumes' (the tier's) where `volumes` and the water's fog
    /// compiled in where `under_water`, each also where they already take it: they keep both from then on.
    fn fog_constants(&self, volumes: bool, under_water: bool) -> Vec<(&'static str, f64)> {
        let mut constants = Vec::new();
        if volumes || self.pipelines.fog_volumes() {
            constants = self.settings.fog_volumes.constants();
            // Only the arm that prices the skip sets it (M6 W28b): the shipping pipelines take its default.
            if self.settings.fog_volume_skip == FogVolumeSkip::Off && !constants.is_empty() {
                constants.push((crate::fog::override_constant::VOLUME_SKIP, 0.0));
            }
        }
        if under_water || self.pipelines.under_water() {
            constants.push((crate::fog::override_constant::UNDER_WATER, 1.0));
        }
        constants
    }

    /// Whether a load that declares `inventory` declares the bends (M5 L6): its effects bend the picture, or it has
    /// water on a tier that dives, whose picture wobbles while the camera is under (M6 H4).
    fn declares_bends(&self, inventory: &PipelineInventory) -> bool {
        inventory.distortion || ((inventory.water || inventory.ocean) && self.water.has_dive())
    }

    /// The fog's constants falling weather and light beams take (M6 V17): what the fogged pipelines do once a load
    /// that declares `inventory` is in, as [`Self::late_fog_of`] gives them.
    fn late_fog(&self, inventory: &PipelineInventory) -> LateFog {
        self.late_fog_of(&self.fog_constants(inventory.fog_volumes, inventory.water || inventory.ocean))
    }

    /// The fogged pipelines' `constants` as falling weather and light beams take them (M6 V17), each without the fog
    /// volumes' where the tier leaves it out ([`FogVolumeSettings::after_resolve`]).
    fn late_fog_of(&self, constants: &[(&'static str, f64)]) -> LateFog {
        let take = self.settings.fog_volumes.after_resolve;
        LateFog {
            rain: late_constants(constants, take.precipitation),
            beams: beam_constants(constants, take.beams),
        }
    }

    /// The fog's constants the fogged pipelines, falling weather, its pipeline over froxel fog's grid and light beams
    /// take, those that are made.
    #[cfg(test)]
    pub(crate) fn fogs_taken(&self) -> [Option<Vec<(&'static str, f64)>>; 4] {
        let rain = self.precipitation.as_deref();
        [
            Some(self.pipelines.fog_volume_constants()),
            rain.map(PrecipitationDraw::fog),
            rain.and_then(PrecipitationDraw::lookups_fog),
            self.beams.as_deref().map(BeamDraw::fog),
        ]
        .map(|fog| fog.map(<[_]>::to_vec))
    }

    /// Has falling weather and light beams take every fog constant the fogged pipelines have (M6 V17), building
    /// those that lack one again on this thread: a warm-up made before the first frame with a volume, or under water,
    /// builds theirs without, and no later frame would, since the fogged pipelines have them by then. Builds nothing
    /// where the load declared what its frames show.
    fn refog_late_draws(&mut self) {
        let live = self.late_fog_of(self.pipelines.fog_volume_constants());
        let lacks = |held: &[(&'static str, f64)], live: &[(&'static str, f64)]| {
            live.iter().any(|constant| !held.contains(constant))
        };
        self.checked_build(|renderer| {
            if let Some(draw) =
                renderer.precipitation.as_deref_mut().filter(|draw| lacks(draw.fog(), &live.rain))
            {
                draw.set_fog(live.rain, &renderer.shaders);
            }
            if let Some(draw) = renderer.beams.as_deref_mut().filter(|draw| lacks(draw.fog(), &live.beams)) {
                draw.set_fog(live.beams, &renderer.shaders);
            }
        });
    }

    /// Whether a load that declares `inventory` makes the receivers cast the storm deck's shadow (M6 V12): it may
    /// storm (`PipelineInventory::storm_sky`) on a tier that casts it. What a warm-up builds the receivers with, and
    /// what taking it in finds they were built with; they keep it from then on (`Pipelines::casts_clouds`).
    fn expected_clouds(&self, inventory: &PipelineInventory) -> bool {
        inventory.storm_sky && self.settings.shadows.is_some_and(|shadows| shadows.clouds)
    }

    /// At a frame boundary, before anything reads a pipeline: takes in a warm-up that finished. Never waits.
    fn poll_warm_ups(&mut self) {
        if let Some(done) = self.warm_ups.poll() {
            self.take_in(done);
        }
    }

    /// Takes in what a finished warm-up built (the `warm_up` module's "Taking it in"), and runs the prewarm on
    /// this thread, which then builds nothing; or starts it again, if what it built is stale.
    fn take_in(&mut self, done: WarmUpDone) {
        profiling::scope!("Renderer::take_in");
        let WarmUpDone { request, inventory, sources, mesh, finished } = done;
        let warmed = match finished {
            Some(Ok(warmed)) if sources == self.stats.shader_rebuilds => warmed,
            // Built from shaders that aren't in use any more; or cancelled, which only a drop does.
            Some(Ok(_)) | None => return self.restart_warm_up(request, inventory),
            Some(Err(error)) => {
                tracing::warn!(target: LOG_TARGET, %error, "the warm-up failed; building on the frame's thread");
                self.warm_in(&inventory);
                self.warm_ups.answer(request);
                return self.start_waiting_warm_up();
            }
        };
        let WarmedParts {
            mesh: warmed_mesh,
            shadows,
            ambient,
            skinning,
            post,
            vfx,
            ui,
            sky,
            water,
            debug_draw,
            precipitation,
            precipitation_lookups,
            beams,
            froxels,
            terrain,
            field,
            ice,
            snow_press,
        } = warmed;
        if let Some(pipeline) = snow_press.filter(|_| !self.field.trail().press().has_pipeline()) {
            self.field.trail_mut().press_mut().set_pipeline(Some(pipeline));
        }
        if let Some(pipelines) = water {
            let on = BuildOn::sources(self.edited_shaders);
            let (fog_volumes, clouds) =
                (self.expected_fog_volumes(&inventory), self.expected_clouds(&inventory));
            self.water.adopt(pipelines, fog_volumes, clouds, &self.shaders, on);
        }
        if let Some(built) = terrain {
            self.terrain_built = Some(built);
        }
        if let Some(built) = ice {
            self.ice_built = Some(built);
        }
        if let Some(warmed) = shadows {
            self.shadows.adopt(warmed);
        }
        if let Some(pipelines) = ambient {
            self.ambient.adopt(pipelines);
        }
        if let Some(pass) = skinning {
            self.skinning.adopt(pass);
        }
        if let Some(pipelines) = post {
            self.post.adopt(pipelines);
        }
        if let Some(warmed) = vfx {
            self.vfx.adopt(warmed, BuildOn::sources(self.edited_shaders));
        }
        if let Some(warmed) = ui {
            self.ui.adopt(warmed);
        }
        if let Some(pipelines) = sky {
            self.sky.adopt(pipelines, self.expected_fog_volumes(&inventory));
        }
        if let Some(draw) = debug_draw {
            self.debug_draw.get_or_insert_with(|| Box::new(draw));
        }
        if let Some(draw) = precipitation {
            match self.precipitation.as_deref_mut() {
                // A frame with drops made the pass meanwhile, or the load brought fog constants (M6 V17) to one made
                // before: it's kept, with the warmed one's pipeline over froxel fog's grid (M6 V14b) and the
                // pipelines it was built without, from the same layouts, so `warm_in` builds nothing.
                Some(kept) => kept.adopt(draw, &self.shaders),
                None => self.precipitation = Some(Box::new(draw)),
            }
        }
        if let (Some(lookups), Some(draw)) = (precipitation_lookups, self.precipitation.as_deref_mut()) {
            draw.adopt_lookups(lookups, &self.shaders);
        }
        if let Some(draw) = beams {
            match self.beams.as_deref_mut() {
                Some(kept) => kept.adopt(draw),
                None => self.beams = Some(Box::new(draw)),
            }
        }
        if let Some(draw) = froxels.filter(|_| self.froxels.is_none()) {
            self.adopt_froxels(draw);
        }
        // The mesh set is taken whole, or not at all if something was built into it meanwhile.
        if let Some(pipelines) = warmed_mesh.filter(|pipelines| pipelines.fingerprint() != mesh) {
            if self.pipelines.fingerprint() != mesh {
                self.refog_late_draws();
                return self.restart_warm_up(request, inventory);
            }
            self.pipelines = pipelines;
        }
        // After the mesh set, whose generation it was built for (M6 G2b), and the grass ring's edge (M6 G4b), the
        // field's alone, which that set doesn't carry: it turned the generation the field's step built for.
        if let Some(field) = field {
            if inventory.grass_trail {
                self.pipelines.set_grass_edge(self.settings.foliage_field.grass_edge);
            }
            self.field.adopt(field, &self.pipelines);
        }
        self.warm_in(&inventory);
        self.refog_late_draws();
        self.warm_ups.answer(request);
        self.start_waiting_warm_up();
    }

    /// Starts `request`'s warm-up again from what's built now, with any requests waiting.
    fn restart_warm_up(&mut self, request: WarmUpRequest, inventory: PipelineInventory) {
        tracing::debug!(target: LOG_TARGET, "the warm-up starts again: pipelines or shaders changed meanwhile");
        let (request, inventory) = self.warm_ups.restart(request, inventory);
        self.start_warm_up(request, inventory);
    }

    /// Starts the requests that waited for the warm-up just taken in.
    fn start_waiting_warm_up(&mut self) {
        if let Some((request, inventory)) = self.warm_ups.take_waiting() {
            self.start_warm_up(request, inventory);
        }
    }

    /// Builds everything `inventory` lists that isn't built, on this thread and the workers it spreads builds
    /// across (M3 K1): after a warm-up, what sets what isn't a pipeline, building nothing. Says how many
    /// pipelines it built.
    fn warm_in(&mut self, inventory: &PipelineInventory) -> u32 {
        profiling::scope!("Renderer::warm_in");
        let warming = (!sapphire_jobs::on_warm_up_thread()).then(|| self.pipeline_builds.warming());
        let before = self.pipeline_builds.stats().prewarmed;
        self.checked_build(|renderer| {
            if inventory.probe_grid {
                renderer.ambient.expect_grid(&renderer.shaders);
            }
            if inventory.reflection_probes {
                renderer.ambient.expect_probes(&renderer.shaders);
            }
            // The ambient and fog volumes' constants at once (M6 V2), so a surface that takes both is built once.
            let ambient =
                (inventory.probe_grid || inventory.reflection_probes).then(|| renderer.ambient.constants());
            let fog_volumes = renderer.expected_fog_volumes(inventory);
            let clouds = renderer.expected_clouds(inventory);
            let field_constants =
                clouds || ambient.is_some() || fog_volumes.is_some() || inventory.grass_trail;
            let on = BuildOn::sources(renderer.edited_shaders);
            renderer.pipelines.set_look_constants(&renderer.device, ambient, fog_volumes.clone(), clouds, on);
            if let Some(constants) = fog_volumes {
                renderer.fog_volumes_past_the_meshes(constants, on);
            }
            if clouds {
                renderer.clouds_past_the_meshes(on);
            }
            renderer.start();
            // Foliage's read of grass's interaction buffer (M6 W15b): built already where the warm-up was taken in.
            // The grass ring's edge goes with it (M6 G4b). Neither is turned off by a declaration without grass: a
            // load declares its inventory in parts, and one without grass would clear what another set, building
            // the field's pipelines again on their first use.
            if inventory.grass_trail {
                renderer.read_trail(on);
            }
            for format in PositionFormat::ALL {
                let keys: Vec<PipelineKey> =
                    inventory.meshes.iter().copied().filter(|key| key.format == format).collect();
                if !keys.is_empty() {
                    renderer.prepare_keys(format, &keys);
                }
            }
            if inventory.skinning {
                renderer.skinning.enable(&renderer.device, &renderer.pipeline_builds, &renderer.shaders);
            }
            let on = BuildOn::sources(renderer.edited_shaders);
            renderer.post.prewarm(inventory.post, on);
            let parts = VfxParts {
                sprites: inventory.effects,
                meshes: inventory.effect_meshes,
                decals: inventory.decals,
                stamps: inventory.footprints,
                distortion: renderer.declares_bends(inventory),
                mask: true,
                sheets: inventory.effect_sheets,
                banded: inventory.effect_bands,
                mesh_bands: inventory.effect_mesh_bands,
                strip_bands: inventory.effect_strip_bands,
                stateless: inventory.stateless_effects,
                stateless_sheets: inventory.stateless_effects && inventory.effect_sheets,
                lookups: inventory.froxels && renderer.froxels_drawn(),
            };
            if parts.any() {
                renderer.vfx.build(&renderer.shaders, parts, on);
            }
            if inventory.ui {
                renderer.ui.build(&renderer.shaders);
            }
            if inventory.insets {
                renderer.post.build_inset(on);
            }
            if inventory.focus {
                renderer.post.build_focus(on);
            }
            if renderer.declares_bends(inventory) {
                renderer.post.build_distortion(on);
            }
            for &dichromacy in &inventory.color_vision {
                renderer.post.build_color_vision(dichromacy, on);
            }
            for &material in &inventory.sky {
                renderer.sky.prewarm(material, &renderer.materials, on);
            }
            if inventory.storm_sky {
                renderer.sky.prewarm_storm(on);
            }
            if inventory.sky_optics {
                renderer.sky.prewarm_optics(on);
            }
            renderer.water.build(&renderer.shaders, on, WaterParts::declared(inventory));
            if inventory.fades {
                renderer.prepare_fades();
            }
            if inventory.solid_fades {
                renderer.pipelines.prepare_solid_fades(&renderer.device, on);
            }
            if inventory.debug_draw {
                renderer.pipelines.keep_scene_prepass(&renderer.device, on);
                renderer.make_debug_draw();
            }
            // The weathers its frames may draw in (M5 L4, M6 V5): a cover only where the tier draws one.
            let kept = SurfaceWeather {
                wet: inventory.wet_surfaces,
                covered: inventory.cover_surfaces && renderer.settings.cover_surfaces.cover,
            };
            if kept != SurfaceWeather::default() {
                renderer.pipelines.keep_weathers(&renderer.device, kept, on);
            }
            if inventory.precipitation {
                renderer.make_precipitation();
            }
            // Deep snow's press (M6 V8a): built already where the warm-up was taken in.
            if inventory.cover_surfaces {
                renderer.make_press();
            }
            if inventory.beams {
                renderer.make_beams();
            }
            if inventory.froxels {
                renderer.make_froxels();
            }
            // The rain's pipeline over froxel fog's grid (M6 V14b), where the load declares both.
            if inventory.froxels && inventory.precipitation {
                renderer.make_precipitation_lookups();
            }
            // And live terrain where the load declares a cover or the cloud shadows (M6 V5, V12): a warm-up that
            // failed, or whose job was made before the terrain came, leaves them to the first frame that draws them.
            // Nothing where they're built so.
            let weathered = renderer.weathers_terrain(kept);
            if inventory.terrain || (renderer.terrain.is_some() && (weathered || clouds)) {
                renderer.terrain_pipelines();
            }
            if inventory.ice && renderer.settings.ice_surfaces.ice {
                renderer.ice_pipeline();
            }
            // What a warm-up's field step built is in by now; a failed one's is built here (M6 G2b).
            if inventory.foliage_field && renderer.settings.foliage_field.enabled {
                let formats: Vec<PositionFormat> = PositionFormat::ALL
                    .into_iter()
                    .filter(|&format| {
                        let foliage = |key: &PipelineKey| key.family == MaterialFamily::Foliage;
                        inventory.meshes.iter().any(|key| key.format == format && foliage(key))
                    })
                    .collect();
                renderer.field.build_formats(&renderer.device, &renderer.pipelines, &formats);
                // Its tree kinds' impostors' (M6 W16): one pipeline, whatever the formats, as a field's kinds
                // with an atlas build it at their setting.
                renderer.field.build_impostor(&renderer.device, &renderer.pipelines);
            }
            if renderer.settings.foliage_field.enabled
                && renderer.field.has_kinds()
                && (kept != SurfaceWeather::default() || field_constants)
            {
                // A failed warm-up, or one started before the kinds came, may have missed their formats.
                // Build the missing pieces with the new constants before the first frame.
                renderer.field.build_pipelines(&renderer.device, &renderer.pipelines, &renderer.meshes);
            }
        });
        self.prewarmed_keys.extend(inventory.meshes.iter().copied());
        let built = self.pipeline_builds.stats().prewarmed - before;
        drop(warming);
        built
    }

    /// Counts every pipeline built while what it returns lives as prewarmed (M3 K1): a load's, which stalls no
    /// frame. A capture holds one over its load, which builds what its uploads draw through rather than declare
    /// an inventory, and drops it before its first frame, so that only what a frame built counts as first use.
    /// A game declares its inventory instead ([`Self::prewarm`]), and a bench is held to it.
    pub fn warm_load(&self) -> PipelineWarmup {
        self.pipeline_builds.warming()
    }

    /// Draws a zone's terrain from the next frame on (M6 W13a, the [`terrain`](crate::terrain) module), replacing
    /// the terrain the renderer had, or draws none (`None`). Makes its textures on this thread, and takes its
    /// pipelines from a warm-up that declared [`PipelineInventory::terrain`], else builds them here, as first
    /// uses; a renderer never given terrain builds none. Kept shadow cascades are drawn again, each on its turn.
    /// Refused, keeping what it had, when a tile isn't its side's, the layers don't fit, or the tier's pages or the
    /// device's textures can't hold it.
    pub fn set_terrain(&mut self, tiles: Option<TerrainTiles>) -> Result<(), TerrainError> {
        self.next_ground_turn();
        let Some(tiles) = tiles else {
            if self.terrain.is_some() {
                self.shadows.forget_maps();
            }
            self.terrain = None;
            self.stats.terrain = TerrainStats::default();
            self.stats.terrain_pipelines = 0;
            return Ok(());
        };
        let frame = TerrainFrame::new(tiles, self.settings.terrain)?;
        let gpu = TerrainGpu::new(&self.device, &self.queue, &frame, &self.terrain_layout)?;
        let (pipelines, built) = self.terrain_pipelines();
        self.terrain = Some(Box::new(TerrainDraw { frame, gpu, pipelines, built, casts: Vec::new() }));
        // Kept cascades cast the terrain they last drew: each is drawn again on its turn.
        self.shadows.forget_maps();
        self.stats.terrain_pipelines = self.terrain.as_ref().map_or(0, |terrain| terrain.pipelines.count());
        tracing::debug!(target: LOG_TARGET, "terrain set");
        Ok(())
    }

    /// Moves the terrain's turn (M6 G4d, [`Self::ground_turn`]), past 0.
    fn next_ground_turn(&mut self) {
        self.ground_turn = self.ground_turn.checked_add(1).unwrap_or(1);
    }

    /// Whether it draws a zone's terrain ([`Self::set_terrain`]).
    #[must_use]
    pub fn has_terrain(&self) -> bool {
        self.terrain.is_some()
    }

    /// Takes new versions of some of its terrain's tiles (M6 W14b: a brush's strokes, pushed live), each by its cell
    /// `[x, z]`, never through [`Self::set_terrain`] anew: each tile's rectangle of the coarse map and its page, if one
    /// holds it, are written alone, from the next frame on, and its quadtree spans and holes' bounds worked out
    /// again; nothing else is built or written, and kept shadow cascades are drawn again, each on its turn (M6 W14c's
    /// review: they held the old tiles' shadows). Refused whole, keeping what it had, with no terrain, for a cell
    /// outside it or a tile not its side's. Returns how many tiles it took, which the next frame counts
    /// ([`TerrainStats::tiles_edited`]).
    pub fn edit_terrain(&mut self, tiles: Vec<([i32; 2], TerrainTile)>) -> Result<u32, TerrainError> {
        let terrain = self.terrain.as_mut().ok_or(TerrainError::None)?;
        let shape = *terrain.frame.shape();
        let mut cells = Vec::with_capacity(tiles.len());
        for ([x, z], tile) in tiles {
            let cell = shape.cell_of([x, z]).ok_or(TerrainError::Cell { x, z })?;
            cells.push((cell, tile));
        }
        let (taken, texels) = terrain.replace_tiles(&self.queue, cells)?;
        self.next_ground_turn();
        // Kept cascades cast the tiles as they were (W14c's review): each is drawn again on its turn.
        self.shadows.forget_maps();
        tracing::debug!(target: LOG_TARGET, tiles = taken, texels, "terrain tiles taken again");
        Ok(taken)
    }

    /// The terrain's shape, if it draws one.
    #[must_use]
    pub fn terrain_shape(&self) -> Option<TerrainShape> {
        self.terrain.as_ref().map(|terrain| *terrain.frame.shape())
    }

    /// Its terrain's tile of cell `[x, z]` as it draws it now, if it draws a terrain over that cell.
    #[must_use]
    pub fn terrain_tile(&self, [x, z]: [i32; 2]) -> Option<&TerrainTile> {
        let frame = &self.terrain.as_ref()?.frame;
        let cell = frame.shape().cell_of([x, z])?;
        Some(frame.tiles().tile(cell))
    }

    /// Terrain's patches for the main view as `camera` draws it, and for each cascade the frame draws (M6 W13a):
    /// its pages and quarters copied in, its pipelines taken again first if new shader sources, a probe grid's
    /// ambient constants or the fog volumes' (M6 V2) moved the mesh pipelines' (a first use, as the environment's
    /// are, unless a load expected the grid or the volumes). Whether the main view draws any.
    fn prepare_terrain(&mut self, camera: &CameraData) -> bool {
        let Some(mut terrain) = self.terrain.take() else {
            self.stats.terrain = TerrainStats::default();
            return false;
        };
        // Compared in place: the stamp is built only when it moved.
        let (rebuilds, ambient, fog_volumes, covered, clouds) = &terrain.built;
        if *rebuilds != self.stats.shader_rebuilds
            || ambient[..] != *self.pipelines.ambient_constants()
            || fog_volumes[..] != *self.pipelines.fog_volume_constants()
            || *covered != self.terrain_covers()
            || *clouds != self.pipelines.casts_clouds()
        {
            (terrain.pipelines, terrain.built) = self.terrain_pipelines();
            self.stats.terrain_pipelines = terrain.pipelines.count();
        }
        let frustum = sapphire_math::Frustum::from_view_proj(&(camera.proj * camera.view));
        // Each cascade the frame draws casts its own patches, no finer than its texels can tell apart (M6 W13a),
        // listed in the terrain's own list, reused frame to frame.
        let mut casts = std::mem::take(&mut terrain.casts);
        casts.clear();
        casts.extend(self.shadows.drawn_cascades().map(|(index, view_proj, texel)| {
            (index, sapphire_math::Frustum::from_view_proj(&view_proj), terrain.frame.finest_for(texel))
        }));
        // A balanced refit's first half casts its share of terrain's too (M6 S1f), and its second the rest as kept.
        let halves = self.shadows.balanced_halves();
        terrain.frame.halves = halves;
        casts.extend(halves.first.map(|(index, fit, _)| {
            let camera = fit.camera();
            let frustum = sapphire_math::Frustum::from_view_proj(&(camera.proj * camera.view));
            (index, frustum, terrain.frame.finest_for(fit.texel()))
        }));
        let eye = camera.position.to_array();
        // On the per-object path, its quarters' light lists in the list buffer's room after the field's (M6 W13d).
        let object_lights = self.settings.terrain_object_lights();
        let (lights, gpu) = (&mut self.lights, (&self.device, &self.queue));
        let mut lists_replaced = false;
        // The fresh cascades culled to the receivers in view cull terrain's patches by them too (M6 S1g).
        // One drawn again only because the receivers left the region its map was culled to casts its patches from the
        // eye that map's were chosen from.
        let regions = self.shadows.caster_regions();
        let replays = self.shadows.terrain_replay_eyes().map(|eye| eye.map(|eye| eye.to_array()));
        self.stats.terrain = terrain.prepare(gpu, (eye, &frustum), (&casts, &regions, &replays), |frame| {
            if object_lights {
                lists_replaced = lights.place_terrain(gpu, frame.main_quarters());
            }
            frame.choose_lights(lights.terrain_lights().filter(|_| object_lights));
            lights.set_terrain_lists(frame.light_lists());
        });
        terrain.casts = casts;
        // `prepare` published the lights' stats before terrain took its room: its shortfall counts too.
        self.stats.lights.room_over_limit = self.lights.stats().room_over_limit;
        if lists_replaced {
            self.rebuild_frame_bind_groups();
        }
        let drawn = self.stats.terrain.patches_drawn() > 0;
        self.terrain = Some(terrain);
        drawn
    }

    /// What terrain's pipelines are built from now: the shader sources' generation, the mesh pipelines' ambient
    /// and fog volumes' constants, and whether they hold the covered pipelines ([`Self::terrain_covers`]).
    fn terrain_stamp(&self) -> TerrainStamp {
        let pipelines = &self.pipelines;
        let fog_volumes = pipelines.fog_volume_constants().to_vec();
        (
            self.stats.shader_rebuilds,
            pipelines.ambient_constants().to_vec(),
            fog_volumes,
            self.terrain_covers(),
            pipelines.casts_clouds(),
        )
    }

    /// Whether terrain draws through the main pass's covered pipelines in a frame of `weather`: one with a cover (M6
    /// V5), and a wet one where the tier's ground takes the wet (M6 W24, `TerrainSettings::wet`). Neither where the
    /// tier draws no cover, which is how the wet pixel reads none of it then.
    fn weathers_terrain(&self, weather: SurfaceWeather) -> bool {
        let wet = weather.wet && self.settings.terrain.wet;
        self.settings.cover_surfaces.cover && (weather.covered || wet)
    }

    /// Whether terrain's pipelines hold the main pass's covered ones (M6 V5, `TerrainPipelines::covered`): from the
    /// first frame drawn through them ([`Self::weathers_terrain`]) on, or from a load that declared a cover (as the
    /// environment's surfaces keep theirs), and kept once built, so a bare frame after a covered one builds nothing.
    /// The first covered frame of a load that didn't declare one builds the covered pipelines alone, as first uses,
    /// and keeps the rest.
    fn terrain_covers(&self) -> bool {
        self.weathers_terrain(self.pipelines.weather())
            || self.weathers_terrain(self.pipelines.kept_weather())
            || self.terrain_built.as_ref().is_some_and(|(built, _)| built.covered.is_some())
    }

    /// Terrain's pipelines as they're built now ([`Self::terrain_stamp`]), and what they were built from: a
    /// warm-up's, if it built them so, else built here (a first use, unless a load holds a warm-up) and kept for
    /// the next terrain.
    fn terrain_pipelines(&mut self) -> (TerrainPipelines, TerrainStamp) {
        let stamp = self.terrain_stamp();
        if let Some((pipelines, built)) = &self.terrain_built
            && *built == stamp
        {
            return (pipelines.clone(), stamp);
        }
        // Built bare from the same constants, the storm deck's shadow's among them (M6 Z1c: a blizzard's first frame
        // brings a cover and a deck at once), and now covered (M6 V5): the covered pipelines alone, the rest kept.
        let bare = (stamp.0, &stamp.1, &stamp.2, false, stamp.4);
        if let Some((pipelines, built)) = &self.terrain_built
            && stamp.3
            && (built.0, &built.1, &built.2, built.3, built.4) == bare
        {
            let mut pipelines = pipelines.clone();
            pipelines.covered = Some(self.checked_build(|renderer| {
                let module = crate::shaders::module(&renderer.device, Program::Terrain, &renderer.shaders);
                let group = (&renderer.terrain_layout, &module);
                let pipelines = &renderer.pipelines;
                let constants = (pipelines.ambient_constants(), pipelines.fog_volume_constants());
                let look = &renderer.settings.terrain;
                pipelines.terrain_covered(&renderer.device, &renderer.layouts, group, constants, look)
            }));
            if stamp.0 != self.stats.shader_rebuilds {
                // The new variant failed. Take the fallback's complete set, including its bare pipelines.
                return self.terrain_pipelines();
            }
            self.terrain_built = Some((pipelines.clone(), stamp.clone()));
            return (pipelines, stamp);
        }
        let pipelines = self.checked_build(|renderer| {
            let module = crate::shaders::module(&renderer.device, Program::Terrain, &renderer.shaders);
            let group = (&renderer.terrain_layout, &module);
            let pipelines = &renderer.pipelines;
            let constants = (pipelines.ambient_constants(), pipelines.fog_volume_constants());
            let look = &renderer.settings.terrain;
            pipelines.terrain(
                &renderer.device,
                &renderer.layouts,
                group,
                constants,
                (renderer.shadows.casts(), stamp.3),
                look,
            )
        });
        if stamp.0 != self.stats.shader_rebuilds {
            return self.terrain_pipelines();
        }
        self.terrain_built = Some((pipelines.clone(), stamp.clone()));
        (pipelines, stamp)
    }

    /// A warm-up's step for terrain's pipelines (M6 W13a), built with the ambient and fog volumes' constants the
    /// inventory expects: `None` when they're built so already.
    fn warm_terrain(
        &self,
        ambient: Vec<(&'static str, f64)>,
        fog_volumes: Vec<(&'static str, f64)>,
        covered: bool,
        clouds: bool,
    ) -> Option<Step<WarmedTerrain>> {
        let stamp: TerrainStamp = (self.stats.shader_rebuilds, ambient, fog_volumes, covered, clouds);
        if self.terrain_built.as_ref().is_some_and(|(_, built)| *built == stamp) {
            return None;
        }
        Some(self.terrain_step(stamp))
    }

    fn terrain_step(&self, stamp: TerrainStamp) -> Step<WarmedTerrain> {
        let (device, layouts, mut pipelines) =
            (self.device.clone(), self.layouts.clone(), self.pipelines.clone());
        // Built with the receivers' constants the mesh step sets (M6 V12).
        if stamp.4 {
            pipelines.cast_clouds_from_now();
        }
        let (layout, casts, look) =
            (self.terrain_layout.clone(), self.shadows.casts(), self.settings.terrain);
        Box::new(move |sources, _| {
            let module = crate::shaders::module(&device, Program::Terrain, sources);
            let constants = (&stamp.1[..], &stamp.2[..]);
            let built =
                pipelines.terrain(&device, &layouts, (&layout, &module), constants, (casts, stamp.3), &look);
            (built, stamp)
        })
    }

    /// Every pipeline this renderer has built, an edit's rebuilds aside, in the order it built them (M6 Z1c): what a
    /// load is held to building each of once by, and what lists an inventory's keys.
    pub fn built_pipelines(&self) -> Vec<crate::BuiltPipeline> {
        self.pipeline_builds.built()
    }

    /// Every pipeline built on first use so far, by name (M3 K1): what [`PipelineStats::first_use_builds`]
    /// counts.
    pub fn first_use_report(&self) -> FirstUseReport {
        self.pipeline_builds.first_use_report()
    }

    /// Builds the scene prepass's pipelines, on a renderer whose settings don't read that pass (no
    /// temporal AA, GTAO or [`RenderSettings::scene_velocity`]), which doesn't build what can't run. A
    /// caller that adds a pass reading [`PrepassTargets`]' `depth`, `normals` or `outlines` calls this
    /// first: such a frame, without it, panics saying so.
    pub fn keep_scene_prepass(&mut self) {
        self.checked_build(|renderer| {
            let on = BuildOn::sources(renderer.edited_shaders);
            renderer.pipelines.keep_scene_prepass(&renderer.device, on);
        });
    }

    /// The shader sources the pipelines in use were built from, which pipelines built later
    /// are built from too: compiled in, until a build of new ones was swapped in
    /// ([`Self::request_shader_sources`], [`Self::set_shader_sources`]).
    pub fn shader_sources(&self) -> &ShaderSources {
        &self.shaders
    }

    /// The CPU half of a frame: applies the packet's instance deltas to the persistent scene
    /// (rebuilding the draw list only if the drawn set changed), keeps its poses for skinning,
    /// culls and lists the local lights, points the characters at their light rigs, computes
    /// the frame constants, sizes the buffers and bakes any grading LUT the packet's post
    /// parameters changed. [`Self::record`] then uploads what changed, skins and draws.
    ///
    /// Every packet must be prepared, in order, including frames that draw nothing (no target,
    /// so no [`Self::record`]): a skipped packet would lose its deltas. Debug builds check the
    /// packets' frame numbers. A new renderer starts with no instances, so its first packet
    /// must add every instance; an app that replaces its renderer (after device loss)
    /// re-extracts everything.
    ///
    /// It can't fail: a packet that would fill a buffer past its device's limit degrades the
    /// frame instead (review RA-004), and each kind is logged once. Instances in slots past the
    /// instance buffer's limit don't draw ([`RenderStats::instances_over_limit`]), nor do
    /// instances whose draws would pass the draw records' ([`RenderStats::draws_over_limit`]);
    /// per-object light lists past theirs aren't chosen ([`LightStats::lists_over_limit`]); poses
    /// that would pass a frame's skinning data wait for the next recorded frame
    /// ([`SkinningStats::deferred_poses`]), and deformed instances whose outputs don't fit don't
    /// draw ([`SkinningStats::unplaced`]). The limits are storage bindings, at least 128 MiB:
    /// hundreds of thousands of instances.
    ///
    /// A fog profile outside the GPU's scalar and HDR target range draws a clear atmosphere.
    /// Cards whose light could exceed the supported range are omitted independently. The
    /// frame's [`FogStats`] report both decisions. Cube faces keep their normal update schedule.
    pub fn prepare(&mut self, gpu: &GpuContext, packet: &FramePacket) {
        profiling::scope!("Renderer::prepare");
        debug_assert!(
            gpu.device() == &self.device,
            "prepare() needs the GpuContext the renderer was created with"
        );
        // Every field, by what reads it. With no `..`, one added to the packet doesn't compile until it's said here
        // what does, instead of being filled each frame for nobody.
        let FramePacket {
            // The scene's slots, the poses and what's drawn once for each of them.
            frame: _,
            instances: _,
            skinned: _,
            palettes: _,
            morph_weights: _,
            characters: _,
            // The views, their frame constants and the sky.
            views: _,
            sun: _,
            sky: _,
            celestial: _,
            sky_layers: _,
            sky_material: _,
            sky_optics: _,
            storm: _,
            shadow_tint: _,
            day_night: _,
            emission_scale: _,
            time_seconds: _,
            // Nothing here: the stage lights each character by it before the packet's sent (`characters`).
            character_light: _,
            // Ambient light, local lights and the air they shine in.
            ambient: _,
            probe_keys: _,
            reflection_keys: _,
            lights: _,
            priority_lights: _,
            beams: _,
            froxels: _,
            fog: _,
            fog_volumes: _,
            fog_lifts: _,
            // The weather's surfaces, the wind and the water.
            weather: _,
            frost: _,
            precipitation: _,
            wind: _,
            sea: _,
            still_water: _,
            underwater: _,
            ring_events: _,
            // Effects, post and what's drawn over the world.
            vfx: _,
            stamps: _,
            post: _,
            debug: _,
            ui: _,
            insets: _,
            inset_instances: _,
            // What the frame says of itself: a held scene, and a trail to forget.
            hold_scene: _,
            ground_starts_over: _,
        } = packet;
        let (device, queue) = (gpu.device(), gpu.queue());
        // Copies of raised and lowered textures go ahead of anything this frame submits.
        self.mip_streaming.submit(queue);
        self.pipeline_builds.frame_started();
        self.settle_last_frame();
        // After the last frame's trail is settled, and before a held frame returns: no later packet says it again.
        if packet.ground_starts_over {
            self.field.trail_mut().reset();
        }
        // The rung's bias one step nearer its target, for everything this frame chooses levels by.
        self.rung_lod_bias.step();
        self.device_lost = gpu.is_lost();
        self.fence.begin_frame(self.device_lost);
        // A finished shader build swaps in here, before anything reads a pipeline: the whole
        // frame draws with the old set or with the new.
        self.poll_shader_builds(self.device_lost);
        self.stats.shader_builds = self.builds.stats();
        // And a finished warm-up is taken in, after it: one built from sources just replaced starts again.
        self.poll_warm_ups();
        // Then the constants the frame is the first to need, and what no load built (M6 Z1c), before the weather's
        // surfaces and everything else built below, so that each is built once.
        self.take_look_constants(packet);
        self.start();
        // Then the weather's surfaces, before anything reads a pipeline (M5 L4).
        let covered = self.settings.cover_surfaces.covers(&packet.weather, packet.frost);
        self.follow_weather(SurfaceWeather { wet: packet.weather.is_wet(), covered });
        // And the sea's share, which the water's waves are drawn at (M6 H1a).
        self.water.set_sea(packet.sea);
        // And whether a river runs (M6 H3b).
        self.water.set_still(packet.still_water);
        // And the rings spreading from points on it (M6 W5).
        self.water.set_ring_events(&packet.ring_events);

        if self.scene.prepare(device, queue, packet.frame, &packet.instances) {
            self.scene_bind_groups = create_scene_bind_groups(
                device,
                &self.layouts,
                &self.scene,
                &self.materials,
                &self.fog_cards,
                &self.wind,
                self.field.trail(),
            );
        }
        let meshes = &self.meshes;
        let stale = self.scene.slots_mut().disown(|mesh| meshes.is_current(mesh));
        if stale > 0 && !std::mem::replace(&mut self.warned_stale_mesh, true) {
            tracing::warn!(
                target: LOG_TARGET,
                instances = stale,
                "a packet named a mesh this renderer doesn't hold, or has freed: its instances draw nothing"
            );
        }
        // A held frame (M6 F7, the `held` module) draws nothing of the world, so it prepares nothing of it, unless
        // its packet says something of the world that no later one says again.
        let holds = self.holds_without_world(packet) && !self.says_once(packet);
        if self.hold.holds_unprepared(holds) {
            self.prepare_held(queue, packet);
            return;
        }
        self.materials.prepare();
        self.wind.prepare(packet);
        self.skinning.prepare(device, queue, packet, self.scene.slots_mut(), self.meshes.records());
        self.settle_freed();
        self.stats.mip_streaming = self.mip_streaming.take_stats();
        // Spots that cast shadows are chosen first: each one's light record names its tile (M5 L16).
        self.shadows.choose_spots(packet);
        let mut spot_tiles = [(u32::MAX, 0); MAX_SPOT_SHADOWS];
        let mut spots = 0;
        for (slot, tile) in spot_tiles.iter_mut().zip(self.shadows.spot_tiles()) {
            *slot = tile;
            spots += 1;
        }
        // On the per-object path, room after the instances' lists for the foliage field's (M6 G2d).
        let per_object = self.settings.light_path == LightPath::PerObject;
        let field_lists = if per_object { self.field.light_room() } else { 0 };
        // Light beams (M6 V10): the nearest and brightest in the main view, in the tier's cap of slots of view. Chosen
        // before the lights are packed, which marks the lights of those drawn for the froxel grid to leave to them
        // (M6 V14a, one glow a lamp: `froxels`' "One glow a lamp").
        let cap = self.settings.beams.cap;
        let main = packet.main_view().map(|view| view.camera).filter(|_| cap > 0 && !packet.beams.is_empty());
        if let Some(camera) = main {
            self.checked_build(|renderer| renderer.make_beams());
            let pad = view_cull::PAD_PIXELS + 1.0;
            let frustum = view_cull::Frustum::new(camera.proj * camera.view, self.stats.scene_size, pad);
            let draw = self.beams.as_mut().expect("made above");
            draw.prepare(&packet.beams, camera.position, &frustum, cap);
        } else if let Some(draw) = &mut self.beams {
            draw.skip();
        }
        self.stats.beams = self.beams.as_ref().map_or_else(BeamStats::default, |draw| draw.stats());
        // Only a frame that can light the froxel grid marks them: elsewhere (the phones) a beam entering or leaving
        // the cap changes no light record, so no list is chosen again for it.
        let leave = self.froxels_drawn() && packet.froxels.is_some() && packet.underwater.is_none();
        let beams = self.beams.as_ref().filter(|_| leave);
        self.lights.leave_to_beams(beams.into_iter().flat_map(|draw| draw.drawn_lights(&packet.beams)));
        let push = WindPush::new(&packet.wind, &self.settings);
        let lists_replaced = self.lights.prepare(
            (device, queue),
            packet,
            &spot_tiles[..spots],
            self.scene.slots(),
            (self.meshes.records(), push, |record: &MeshRecord, region: &Sphere| {
                wind_margin(&self.materials, record, &push, region)
            }),
            field_lists,
        );
        // A set shown under a cover is read from the frame that makes it whole (M6 E4), and an inset's picture
        // drawn while it was made reflects the sky: it draws again.
        if self.ambient.follow_probe_read(queue) {
            self.insets.redraw();
        }
        let picker = self.ambient.probe_picker();
        // Each material's family, as the draw list reads it: the characters' binds go on anime character
        // materials alone (M6 A21).
        let materials = &self.materials;
        let family = |handle: MaterialHandle| {
            materials.record(handle).map_or(MaterialFamily::AnimeCharacter, |record| record.family)
        };
        let instances = (self.scene.slots_mut(), self.meshes.records(), &family as &dyn Fn(_) -> _);
        let characters_replaced = self.characters.prepare(device, queue, packet, instances, picker);
        if characters_replaced {
            self.shadows.set_character_buffer(device, self.characters.buffer());
            self.ambient.set_character_buffer(self.characters.buffer());
        }
        // The draw list follows the characters' fades (M1 C7): a fading instance's opaque anime
        // character draws go through the alpha-tested variants, so its records are listed again
        // (patched since M6 J6b; rebuilt whole on the arm that never patches).
        let patch = self.settings.patch_draw_list;
        self.scene.cuts_changed(self.characters.cut_changed(), patch);
        // And what comes near the eye: an opaque environment surface's draws there go through the near variant
        // (the `near` module).
        let reach = packet.main_view().and_then(crate::near::Reach::of);
        self.scene.follow_near(reach, self.meshes.records(), patch);
        let materials = &self.materials;
        let material = |handle: MaterialHandle| {
            materials
                .record(handle)
                .map_or((MaterialFamily::AnimeCharacter, MaterialFlags::empty(), 0), |r| {
                    (r.family, r.flags, r.layer)
                })
        };
        if self.scene.build_draws(device, queue, self.meshes.records(), material, patch) {
            self.view_lists.forget_world();
            // Edited shaders are checked here too: a variant first drawn now builds from them.
            self.checked_build(Self::prepare_drawn_pipelines);
        }
        if lists_replaced || characters_replaced {
            self.rebuild_frame_bind_groups();
        }
        // Each list's capsules, 64 with capsule bins on and 16 with them off (M5 L18).
        let capsules = self.lights.capsule_bins().capacity();
        self.ambient.prepare(packet, self.characters.table(), capsules);
        // What no view draws for being past the tier's distance, and what is never culled by
        // distance or size (M5 D3): the shadow plan leaves the far out of its cascades too.
        let slots = self.scene.slots();
        let fresh = slots.freed().iter().chain(slots.meshed()).copied();
        // A scale view's cull pose (M5 X1) stands in for the camera in what culls and fits.
        let pose = packet.main_view().and_then(|view| self.cull_camera(&view.camera));
        self.view_cull.prepare(
            self.settings.view_culling,
            self.settings.culling,
            pose.as_ref().or(packet.main_view().map(|view| &view.camera)),
            self.scene.draw_list(),
            slots,
            self.meshes.records(),
            self.characters.table(),
            fresh,
        );
        // Grass's interaction buffer's frame (M6 W15b) before the shadows plan theirs, which keep the fresh cascades'
        // maps by where it moves a plant (M6 S1g).
        let press_remade = self.prepare_trail(device, queue, packet);
        let materials = &self.materials;
        let push = push.with_previous(self.wind.last_drawn(), &self.settings);
        let margin = |record: &MeshRecord, region: &Sphere| wind_margin(materials, record, &push, region);
        let air = |record: &MeshRecord| wind_air(materials, record);
        let least_texels =
            if self.settings.view_culling.thresholds() { self.settings.culling.least_texels } else { 0.0 };
        // What the foliage field casts (M6 G2a), which the cascades and the spot tiles (M6 G2d) keep their maps by.
        let field_settings = self.settings.foliage_field;
        let spots = self.shadows.chosen_spots().filter(|_| field_settings.spot_casters);
        let field = self.field.casters(field_settings.enabled, &self.meshes, (&air, &push), spots);
        self.shadows.prepare(
            packet,
            self.scene.slots(),
            self.meshes.records(),
            &margin,
            (self.scene.draw_list(), self.scene.draw_list_builds()),
            self.characters.table(),
            CasterCull {
                culled: self.view_cull.casters(),
                least_texels,
                levels: self.level_settings(),
                pose: pose.as_ref(),
                field,
                terrain: self.terrain.as_ref().is_some_and(|terrain| terrain.pipelines.caster.is_some()),
                // What a balanced refit's second half draws terrain's patches by (M6 S1f), from the main view's eye
                // as terrain chooses them.
                terrain_hold: self
                    .terrain
                    .as_ref()
                    .filter(|terrain| terrain.pipelines.caster.is_some())
                    .zip(packet.main_view())
                    .map(|(terrain, view)| {
                        terrain.frame.hold(glam::Vec2::new(view.camera.position.x, view.camera.position.z))
                    }),
                // Where grass's trail moves a plant (M6 S1g), which moves an entity's foliage as the wind does.
                trail: Some(self.field.trail().stirred()),
            },
            capsules,
        );
        // The other characters' shadows each character receives go into its entry (M5 L12).
        if packet.main_view().is_some() {
            self.characters.receive(self.shadows.received());
        }
        self.prepare_field(device, queue, packet, &push, press_remade);

        // The interface's pipelines (the held frame's too, where it may hold) with its first quads. On a lost device
        // nothing draws.
        if !self.device_lost {
            self.checked_build(|renderer| renderer.ui.prepare_pipeline(&packet.ui, &renderer.shaders));
            self.ui.prepare(queue, &packet.ui);
        }
        self.stats.ui = self.ui.stats();

        // Without a main view the frame has nothing to draw.
        let lights = self.lights.uniforms();
        let main_view = packet.main_view();
        let mut fog = main_view.map(|view| {
            FogAdmission::new(
                &packet.fog,
                packet.sky.horizon,
                view.camera.position.y,
                self.sky.cube_view().texture().format(),
            )
        });
        let profile_issue = fog.as_ref().and_then(|fog| fog.profile_issue);
        if let Some(reason) = profile_issue.filter(|_| !self.stats.fog.unsupported_profile) {
            tracing::warn!(target: LOG_TARGET, reason, "unsupported GPU fog profile draws clear");
        }
        self.stats.fog.unsupported_profile = profile_issue.is_some();
        // None where the programs don't take them (a tier that draws none).
        let drawn = if self.pipelines.fog_volumes() {
            self.settings.fog_volumes
        } else {
            FogVolumeSettings { volumes: 0, ..self.settings.fog_volumes }
        };
        let offered = (&packet.fog_volumes[..], &packet.fog_lifts[..]);
        let volumes = fog.as_mut().map(|fog| fog.volumes(offered, &packet.fog, drawn));
        // The beams' uniforms, each with the volumes it walks (M6 V17).
        if let Some((draw, view)) = self.beams.as_deref().zip(main_view) {
            draw.write(&self.queue, view.camera.position, &volumes.unwrap_or_default());
        }
        self.stats.fog.volumes_offered = packet.fog_volumes.len() as u32;
        self.stats.fog.volumes_drawn = volumes.map_or(0, |volumes| volumes.count());
        self.stats.fog.dark_volumes = volumes.map_or(0, |volumes| volumes.dark());
        self.stats.fog.lifts_drawn = volumes.map_or(0, |volumes| volumes.lifts());
        self.stats.fog.volume_constants = self.pipelines.fog_volumes();
        self.stats.fog.frame_uniform_bytes = size_of::<FrameUniforms>() as u32;
        // The water the camera is in (M6 W4): its fog in front of the air's, by the frame's uniforms alone.
        let underwater = main_view.map_or_else(GpuUnderwater::default, |view| {
            GpuUnderwater::new(packet.underwater.as_ref(), &view.camera).with_look(self.settings.water.look)
        });
        self.stats.fog.underwater = underwater.on();
        self.pending_cut |= main_view.is_some_and(|view| view.cut);
        self.foliage_fade = main_view.map_or(DepthFade::NONE, |view| view.foliage_fade);
        self.solid_fade = main_view
            .map_or((DepthFade::NONE, f32::MAX), |view| (view.solid_fade, crate::near::floor_height(view)));
        self.pending_settle |= std::mem::take(&mut self.settle_asked);
        // The shelter's map when the stage hands a new one (M6 W6), which the world's group 0 binds and the
        // frame's constants place (M6 W7), and the rain on surfaces.
        let shelter_changed =
            self.shelter.prepare(&self.device, &self.queue, packet.precipitation.shelter.as_ref());
        if shelter_changed {
            self.rebuild_frame_bind_groups();
        }
        let rain = self.settings.rain_surfaces.uniform(&packet.precipitation);
        let place = self.shelter.place();
        self.stats.rain_surfaces = RainSurfaceStats::of(packet.weather.is_wet(), rain, place[3] > 0.0);
        // The weather's cover (M6 V5): frost and the tier's glints beside the weather's snow and sand.
        let cover = self.settings.cover_surfaces.uniform(packet.frost);
        let covered = self.pipelines.weather().covered;
        self.stats.cover_surfaces = CoverSurfaceStats::of(covered, &packet.weather.clamped(), cover);
        // And on water, which walks the tier's of the frame's ring layers (M6 H6).
        self.water.set_rain(rain[0] as u32);
        self.prepared =
            main_view.zip(fog.as_ref()).zip(volumes).map(|((view, fog), volumes)| PreparedFrame {
                camera: view.camera,
                // Not under ice (M6 Z3): no sun's caustics reach through it.
                dives: underwater.on()
                    && !packet.underwater.is_some_and(|water| water.frozen)
                    && crate::water::sun_gathers(packet) > 0.0,
                constants: FrameUniforms::new(packet, lights, self.outline_distance, fog.uniforms)
                    .with_fog_volumes(volumes)
                    .with_rain(rain, place)
                    .with_cover(cover)
                    .with_underwater(underwater),
                wind: push,
            });
        // A sky material with a nebula or lit clouds builds its variants the first time it draws.
        self.checked_build(|renderer| {
            let on = BuildOn::sources(renderer.edited_shaders);
            renderer.sky.prepare(packet, &renderer.materials, on);
        });
        // The storm deck's shadow on the world (M6 V12), its noise drifted as the sky just drew it.
        self.shadows.cover(&packet.storm, self.sky.deck_drift(), -packet.sun.direction);
        // The lens flares follow the sun's and the moon's discs as the main view sees them (M6 V10b). A variant
        // nothing built ahead builds now, from the current shader sources.
        let camera = packet.main_view().map(|view| view.camera);
        let on_screen = |disc: Option<BodyDisc>| {
            camera.zip(disc).and_then(|(camera, disc)| DiscOnScreen::new(&camera, disc))
        };
        let bodies = (on_screen(self.sky.sun_disc()), on_screen(self.sky.moon_disc()));
        // The effects' view test (M6 E1), before anything reads what they draw: each live effect's bound against
        // the main view's frustum, its sides out by the instances' pad and a pixel more for the jitter (at most
        // half) and a scene drawn smaller than the last. A frame's size is known only as it records, so the pad's
        // pixels are the last recorded frame's; before one, a pixel is the whole width and nothing is culled.
        let effects_view = camera.as_ref().filter(|_| self.settings.effects_view_test).map(|camera| {
            let pad = view_cull::PAD_PIXELS + 1.0;
            view_cull::Frustum::new(camera.proj * camera.view, self.stats.scene_size, pad)
        });
        self.vfx.test_view(&packet.vfx, effects_view.as_ref());
        // Bends (M5 L6) only where the tier has them and one packs: elsewhere the frame is drawn as if it had
        // none, and post builds and draws its plain composite.
        let bends = self.vfx.bends_draw(&packet.vfx);
        self.checked_build(|renderer| {
            let toward = renderer.sky.shaft_toward(renderer.settings.moon_shafts);
            // Eye adaptation (M6 V4) settles at once on a cut, as temporal AA starts its history again.
            let clock = (packet.time_seconds, renderer.pending_cut || renderer.pending_settle);
            renderer.post.prepare(queue, &packet.post, camera.as_ref(), bodies, toward, bends, clock)
        });
        // The insets (M3 U6), graded as post just settled: their targets, which instances stand in them,
        // and which draw. The first frame showing one builds its resolve unless an inventory declared it.
        if let Some(prepared) = self.prepared.as_ref().filter(|_| !self.device_lost) {
            let world = prepared.constants;
            let bindings = InsetBindings {
                device: &self.device,
                layouts: &self.layouts,
                world: FrameBindings {
                    uniforms: &self.frame_uniforms,
                    lights: &self.lights,
                    characters: &self.characters,
                    shadows: &self.shadows,
                    character_prepass: &self.character_prepass,
                    ambient: &self.ambient,
                    shelter: self.shelter.view(),
                    snow_trenches: self.field.trail().press().trenches(),
                    inset: false,
                    screen_reflections: &self.no_screen_reflections,
                },
                post: &self.post,
                ui: &self.ui,
                labels: self.labels,
            };
            self.insets.prepare(packet, self.scene.slots(), self.meshes.records(), &world, &bindings);
            // The characters the mirror may draw (M6 W11), planned once the frame knows its water.
            if let Some(mirror) = &mut self.planar_reflection {
                let slots = self.scene.slots();
                mirror.take_characters(&packet.characters, |id| slots.slot(id));
            }
            if self.insets.any() {
                let soft_backdrop = self.insets.any_soft_backdrop();
                self.checked_build(|renderer| {
                    renderer.post.build_inset_drawn(soft_backdrop, BuildOn::sources(renderer.edited_shaders))
                });
            }
        }
        self.stats.insets =
            self.insets.stats(self.settings.msaa.sample_count(), self.pipelines.depth_format());
        let unsupported_cards = if let Some((view, fog)) = main_view.zip(fog.as_ref()) {
            let materials = &self.materials;
            let params = |slot| materials.anime_character(slot);
            let (list, slots) = (self.scene.draw_list(), self.scene.slots());
            let meshes = self.meshes.records();
            let insets = self.insets.stands();
            self.outlines.prepare(&view.camera, insets, self.outline_distance, list, slots, meshes, params);
            self.fog_cards.sort(&view.camera, list, slots, meshes, materials, fog)
        } else {
            self.fog_cards.no_view();
            self.outlines.no_view();
            // As the cards' groups: a stretch with no view records nothing, while the pool still evicts.
            self.character_values_group = Default::default();
            self.water_dive_group = Default::default();
            0
        };
        if unsupported_cards != 0 && self.stats.fog.unsupported_cards == 0 {
            tracing::warn!(target: LOG_TARGET, unsupported_cards, "unsupported GPU fog cards were skipped");
        }
        self.stats.fog.unsupported_cards = unsupported_cards;
        // Froxel fog (M6 V14a): on a tier with it, a frame that asks with fog to light, through its main view; never
        // under water, whose fog the grid's medium doesn't take (M6 W4: `froxels`' "Not under water"). The draws after
        // its composite look it up on such a frame (M6 V14b), so they know before they prepare.
        let fogged = packet.fog.is_visible() || self.stats.fog.volumes_drawn > 0;
        let air = packet.froxels.filter(|_| self.froxels_drawn() && fogged && packet.underwater.is_none());
        let lit = packet.main_view().map(|view| view.camera).zip(air);
        let looked_up = lit.is_some_and(|(_, air)| !air.lookups_off);
        // Effects, at the exposure post just settled, which build what the first one draws through.
        self.checked_build(|renderer| {
            let on = BuildOn::sources(renderer.edited_shaders);
            let (exposure, mask) = (renderer.post.exposure(), renderer.post.reads_character_mask());
            renderer.vfx.prepare(
                &packet.vfx,
                (&packet.stamps, renderer.settings.cover_surfaces.cover),
                camera.as_ref(),
                (exposure, looked_up),
                mask,
                &renderer.shaders,
                on,
            );
        });
        let counts = self.scene.draw_counts();
        let draws = |include: fn(SurfaceVariant) -> bool| -> u32 {
            SurfaceVariant::ALL
                .iter()
                .zip(counts)
                .filter(|&(&variant, _)| include(variant))
                .map(|(_, n)| n)
                .sum()
        };
        self.stats.draws = draws(|_| true);
        self.stats.alpha_tested_draws = draws(|variant| variant.coverage == Coverage::AlphaTest);
        self.stats.transparent_draws = draws(|variant| variant.coverage == Coverage::Transparent);
        self.stats.face_draws = draws(|variant| variant.shading == Shading::Character(Part::Face));
        self.stats.hair_draws = draws(|variant| variant.shading == Shading::Character(Part::Hair));
        self.stats.eye_draws = draws(|variant| variant.shading == Shading::Character(Part::Eye));
        self.stats.environment_draws = draws(SurfaceVariant::is_environment);
        self.stats.fog.cards = draws(|variant| variant == SurfaceVariant::FOG_CARD) - unsupported_cards;
        self.stats.fog.layers =
            fog.map_or_else(|| GpuFog::new(&packet.fog).layers(), |fog| fog.uniforms.layers());
        self.stats.foliage_draws = draws(|variant| variant.shading == Shading::Foliage);
        self.stats.foliage_instances = self.scene.draw_list().foliage_instances;
        let outlines = self.outlines.counts();
        (self.stats.outline_draws, self.stats.outlines_culled) = (outlines.drawn, outlines.culled);
        self.stats.instances = self.scene.live_instances();
        self.stats.instances_over_limit = self.scene.instances_over_limit();
        self.stats.draws_over_limit = self.scene.draw_list().over_limit;
        self.stats.changed_instances = self.scene.changed_instances();
        self.stats.draw_list_builds = self.scene.draw_list_builds();
        self.stats.draw_list_patches = self.scene.draw_list_patches();
        self.stats.draw_records_written = self.scene.last_build().1;
        self.stats.lut_bakes = self.post.bakes();
        self.stats.post = self.post.stats();
        self.stats.adaptation = self.post.adaptation_stats();
        self.stats.measured =
            self.measure.as_deref().map_or_else(MeasuredPixels::default, PixelCounter::latest);
        self.stats.unseen = self.unseen.as_deref().map_or_else(UnseenDraws::default, UnseenCounter::latest);
        self.stats.lights = self.lights.stats();
        self.stats.characters = self.characters.lit();
        self.stats.ignored_characters = self.characters.ignored();
        self.stats.faded_characters = self.characters.faded();
        self.stats.faded_draws = self.scene.draw_list().faded;
        self.stats.wet_characters = self.characters.weathered();
        let characters = &self.characters;
        self.stats.character_prepass = CharacterPrepassStats::count(
            self.scene.draw_list(),
            |slot| characters.entry(slot),
            &self.materials,
            &mut self.character_scratch,
        );
        self.stats.skinning = self.skinning.stats();
        self.stats.shadows = self.shadows.stats();
        self.stats.ambient = self.ambient.stats();
        self.stats.material_uploads = self.materials.pending();
        self.update_pool_stats();
        // The debug view (M1 F5): a comparison while none shows.
        if self.debug_view != DebugView::Off {
            let sources = self.stats.shader_rebuilds;
            self.checked_build(Self::prepare_debug_view);
            // A failed replay reverts the shaders. Terrain can change without a new mesh generation.
            if self.stats.shader_rebuilds != sources {
                self.prepare_debug_view();
            }
        } else if let Some(views) = &mut self.debug_views {
            views.hide();
        }
        self.stats.debug_view =
            self.debug_views.as_ref().map_or_else(DebugViewStats::default, |views| views.stats());
        // The colour-vision view (M4 A5): a comparison while it's off.
        self.color_vision_draw = self.color_vision.dichromacy().and_then(|dichromacy| {
            self.checked_build(|renderer| {
                renderer.post.build_color_vision(dichromacy, BuildOn::sources(renderer.edited_shaders))
            });
            self.post.color_vision_draw(dichromacy, self.color_vision_draw.take())
        });
        // Debug draw (M2 T1): a comparison while a frame has no lines.
        let lines = &packet.debug.lines;
        if !lines.is_empty() && packet.main_view().is_some() {
            self.checked_build(|renderer| renderer.prepare_debug_draw(lines));
        } else if let Some(draw) = &mut self.debug_draw {
            draw.skip();
        }
        self.stats.debug_draw = self.debug_draw.as_ref().map_or_else(
            || debug_draw::stats_without_pass(&packet.debug),
            |draw| draw.stats(packet.debug.stats),
        );
        // Rain and snow (M6 W6), past the shelter's map taken above: a comparison while nothing falls. With the
        // camera under water none falls, the rain over the surface seen from below dropped with the rest (M6 H6b);
        // and the water's map when the stage hands a new one, which ends drops at the surface.
        let water = packet.precipitation.water.as_ref().filter(|_| self.settings.precipitation.water);
        let water_changed = self.water_heights.prepare(&self.device, &self.queue, water);
        if (shelter_changed || water_changed)
            && let Some(draw) = &mut self.precipitation
        {
            // Release the old views even on a frame that prepares but never records the pass.
            draw.skip();
        }
        let eye = packet.main_view().map(|view| view.camera.position);
        let submerged = self.settings.precipitation.water
            && packet.underwater.as_ref().zip(eye).is_some_and(|(water, eye)| eye.y < water.surface_y);
        let falls = !submerged
            && packet
                .precipitation
                .layers
                .iter()
                .flatten()
                .any(|layer| self.settings.precipitation.drops(layer) > 0);
        if let Some(eye) = eye.filter(|_| falls) {
            self.checked_build(|renderer| renderer.make_precipitation());
            let air = sapphire_look::WindState::new(&packet.wind.global, packet.time_seconds).direction;
            let frame = FrameLayers {
                layers: &packet.precipitation.layers,
                time: packet.time_seconds,
                air: [air[0] * air[3], air[2] * air[3]],
                settings: self.settings.precipitation,
                place: self.shelter.place(),
                water: self.water_heights.map(),
                eye: eye.to_array(),
            };
            let draw = self.precipitation.as_mut().expect("made above");
            draw.prepare(&self.queue, &frame);
            // Over froxel fog's grid on a frame that lights it (M6 V14b): built on the frame where nothing declared it.
            if looked_up {
                self.checked_build(|renderer| renderer.make_precipitation_lookups());
            }
        } else if let Some(draw) = &mut self.precipitation {
            draw.skip();
        }
        if let Some((camera, air)) = lit {
            self.checked_build(|renderer| renderer.make_froxels());
            let lights = if self.settings.light_path == LightPath::Clustered {
                (self.stats.lights.drawn, self.lights.left_to_beams())
            } else {
                (0, 0)
            };
            let draw = self.froxels.as_mut().expect("made above");
            draw.prepare(&self.queue, camera.proj.w_axis.z, air, lights);
        } else if let Some(draw) = &mut self.froxels {
            draw.skip();
        }
        self.stats.froxels = self.froxels.as_ref().map_or_else(FroxelStats::default, |draw| draw.stats());
        let (shelter_bytes, water_bytes) = (self.shelter.bytes(), self.water_heights.bytes());
        self.stats.precipitation = self.precipitation.as_ref().map_or(
            PrecipitationStats { shelter_bytes, water_bytes, ..PrecipitationStats::default() },
            |draw| draw.stats((shelter_bytes, water_bytes)),
        );
        // The scene held under a modal screen (M6 F7, the `held` module): where the packet asks and the frame can
        // be held as it is, with the interface's pass to put it back, no inset drawing, and nothing of a
        // development build's drawing over the world.
        let asks = packet.hold_scene && self.settings.hold_scene;
        let holds = self.prepared.is_some()
            && !self.device_lost
            && self.ui.holds()
            && self.stats.insets.drawn == 0
            && self.debug_view == DebugView::Off
            && self.debug_draw.as_ref().is_none_or(|draw| !draw.has_lines())
            && self.color_vision_draw.is_none();
        self.hold.follow(asks, holds);
        self.stats.hold = self.hold.stats();
    }

    /// Ends a prepared frame that has no target. Call only while the app is active. Pending
    /// texture and buffer writes would otherwise wait for a graph submission, potentially for
    /// the entire time the window is hidden. Leave the frame unrecorded so histories stay put.
    pub fn finish_skipped_frame(&mut self, gpu: &GpuContext) {
        debug_assert_eq!(gpu.device(), &self.device);
        if gpu.is_lost() {
            return;
        }
        self.meshes.end_uploads(&self.queue);
        if !gpu.is_lost() {
            self.queue.submit([]);
            let _ = self.device.poll(wgpu::PollType::Poll);
        }
    }

    /// Finds out whether the last prepared frame ran, before anything of this frame is prepared.
    /// What it planned or recorded claims what persistent GPU contents hold, and is settled here,
    /// not when planned or recorded (own review RC-4): if the frame never ran, each owner takes
    /// back what it took from the frames to come, so the next frame that runs carries on from the
    /// last one that did, as if this one was never recorded. A camera cut waits for a frame that
    /// runs. The owners only copy a few words for this as they record, and do the rest here, on
    /// the rare frame that needs it.
    fn settle_last_frame(&mut self) {
        let recorded = self.recorded.take();
        let ran = self.frame_ran.swap(false, Ordering::Relaxed);
        if let Some(measure) = &mut self.measure {
            measure.settle(ran);
        }
        if let Some(unseen) = &mut self.unseen {
            unseen.settle(ran);
        }
        self.post.settle(ran);
        if let Some(reflections) = &mut self.screen_reflections {
            reflections.settle(ran);
        }
        self.hold.settle(ran);
        if ran {
            // Deep snow's trenches keep what the frame that ran pressed, whatever a later held frame does (M6 V8b).
            self.field.trail_frame_ran();
            self.pending_cut = false;
            self.pending_settle = false;
            return;
        }
        // The shadows' and the insets' plans are made in `prepare`, so a frame never recorded
        // leaves them unmet too.
        self.shadows.frame_lost();
        self.insets.frame_lost();
        self.rung_lod_bias.frame_lost();
        // Grass's interaction buffer's frame is made in `prepare` too (M6 W15b).
        self.field.trail_frame_lost();
        let Some(recorded) = recorded else { return };
        self.previous_clip_from_world = recorded.previous_clip_from_world;
        self.skinning.frame_lost();
        self.ambient.frame_lost();
        // The mirror's picture (M6 W11) is planned as the frame records: what it drew or cleared may not be there.
        if let Some(mirror) = &mut self.planar_reflection {
            mirror.frame_lost();
        }
        self.sky.frame_lost();
        self.wind.frame_lost();
        self.post.frame_lost();
        if let Some(temporal) = &mut self.temporal {
            temporal.frame_lost();
            self.stats.temporal = temporal.stats();
        }
    }

    /// Readies the debug view asked for in the frame just prepared, making the views' state
    /// with the first one shown and building what it needs that isn't built.
    fn prepare_debug_view(&mut self) {
        if self.debug_views.is_none() {
            let builds = &self.pipeline_builds;
            let views =
                DebugViews::new(&self.device, &self.layouts, self.color_format, &self.shaders, builds);
            self.debug_views = Some(Box::new(views));
        }
        let main = (self.settings.light_path, self.meshes.index_end());
        // Terrain's copies are built from what its own pipelines are built from this frame (M6 W13b).
        let stamp = self.terrain_stamp();
        let terrain = self.terrain.as_ref().map(|_| TerrainSource {
            group: &self.terrain_layout,
            sources: &self.shaders,
            layouts: &self.layouts,
            stamp,
            look: self.settings.terrain,
        });
        let views = self.debug_views.as_mut().expect("made above");
        let list = self.scene.draw_list();
        let scale = ScaleInputs { materials: self.materials.records(), tops: &self.texture_tops };
        views.prepare(self.debug_view, &self.pipelines, list, &self.lights, main, scale);
        if let Some(terrain) = &terrain {
            views.prepare_terrain(&self.pipelines, terrain);
        }
        if let Some((_, depth_format)) = views.water_draws() {
            self.water.build_debug(&self.shaders, depth_format);
        }
    }

    /// Readies the frame's debug lines, making the pass's state with the first frame that has any.
    fn prepare_debug_draw(&mut self, lines: &[DebugLine]) {
        // Its pass reads the scene prepass's depth, so that pass runs while there are lines.
        self.pipelines.keep_scene_prepass(&self.device, BuildOn::sources(self.edited_shaders));
        self.make_debug_draw();
        let draw = self.debug_draw.as_mut().expect("made above");
        draw.prepare(&self.device, &self.queue, lines);
    }

    /// Makes falling weather's pass state (M6 W6), with its pipeline, unless it's made.
    fn make_precipitation(&mut self) {
        if self.precipitation.is_none() {
            let fog = self.late_fog(&PipelineInventory::default());
            let draw = self.precipitation_step(false, fog.rain)(&self.shaders, &Cancel::default());
            self.precipitation = Some(Box::new(draw));
        }
    }

    /// Builds falling weather's pipeline over froxel fog's grid (M6 V14b) on this thread, where its pass is made and
    /// the renderer draws the grid, unless it's built.
    fn make_precipitation_lookups(&mut self) {
        if !self.froxels_drawn() {
            return;
        }
        let layouts = (self.layouts.frame(FrameGroup::World), &self.layouts.view);
        if let Some(draw) = self.precipitation.as_deref_mut() {
            draw.build_lookups(layouts, &self.shaders);
        }
    }

    /// What builds falling weather's pass state from a frame's sources: after temporal AA's resolve where the
    /// renderer has it, at the end of the main pass otherwise; with `lookups`, its pipeline over froxel fog's grid
    /// too, where the renderer draws the grid (M6 V14b). Through `fog`'s constants ([`Self::late_fog`]).
    fn precipitation_step(&self, lookups: bool, fog: Vec<(&'static str, f64)>) -> Step<PrecipitationDraw> {
        let lookups = lookups && self.froxels_drawn();
        let (device, builds) = (self.device.clone(), self.pipeline_builds.clone());
        let layouts = (self.layouts.frame(FrameGroup::World).clone(), self.layouts.view.clone());
        let key = PrecipitationKey::new(
            (self.settings.msaa.sample_count(), self.pipelines.depth_format()),
            self.settings.temporal,
            &self.settings.precipitation,
            &self.settings.wind,
            fog,
        );
        Box::new(move |sources, _| {
            let mut draw =
                PrecipitationDraw::new(&device, (&layouts.0, &layouts.1), key.clone(), sources, &builds);
            if lookups {
                draw.build_lookups((&layouts.0, &layouts.1), sources);
            }
            draw
        })
    }

    /// Makes deep snow's press (M6 V8a) from here on, building its refill's pipeline on this thread unless a
    /// warm-up built it: what a load that declares a cover does on a tier with the press. The textures are made by
    /// the next frame that draws it.
    pub(crate) fn make_press(&mut self) {
        // Wanted on every tier, so a rise from one without the press (Mobile-Low) builds it at the tier change.
        self.press_wanted = true;
        self.press_declared = true;
        if self.makes_press() && !self.field.trail().press().has_pipeline() {
            let pipeline = self.press_step()(&self.shaders, &Cancel::default());
            self.field.trail_mut().press_mut().set_pipeline(Some(pipeline));
        }
    }

    /// Whether a load declaring a cover makes the press (M6 V8a): the tier has texels for it and draws a cover.
    fn makes_press(&self) -> bool {
        // A tier that draws no cover (`CoverSurfaceSettings::cover` off) has no deep snow to press.
        self.settings.snow_press.texels > 0 && self.settings.cover_surfaces.cover
    }

    /// What builds the press's refill (M6 V8a) from a frame's sources.
    fn press_step(&self) -> Step<wgpu::ComputePipeline> {
        let (device, builds) = (self.device.clone(), self.pipeline_builds.clone());
        let layout = self.field.trail().press().pipeline_layout().clone();
        Box::new(move |sources, _| crate::snow_press::build_pipeline(&device, &layout, sources, &builds))
    }

    /// Makes light beams' pass state (M6 V10), with its pipeline, unless it's made.
    fn make_beams(&mut self) {
        if self.beams.is_none() {
            let fog = self.late_fog(&PipelineInventory::default());
            let draw = self.beams_step(fog.beams)(&self.shaders, &Cancel::default());
            self.beams = Some(Box::new(draw));
        }
    }

    /// Whether this renderer draws froxel fog: its tier has it, under temporal AA (M6 V14a).
    fn froxels_drawn(&self) -> bool {
        self.settings.froxels && self.settings.temporal
    }

    /// Makes froxel fog's grid and pipelines (M6 V14a), unless they're made or the renderer doesn't draw them.
    fn make_froxels(&mut self) {
        if self.froxels.is_none()
            && let Some(step) = self.froxels_step()
        {
            let draw = step(&self.shaders, &Cancel::default());
            self.adopt_froxels(draw);
        }
    }

    /// Takes froxel fog's grid in, its compute passes bound to the frame's resources.
    fn adopt_froxels(&mut self, mut draw: FroxelDraw) {
        draw.bind_frame(
            &self.frame_uniforms,
            (self.lights.light_buffer(), self.lights.list_buffer()),
            &self.shadows,
        );
        self.froxels = Some(Box::new(draw));
    }

    /// What builds froxel fog's grid and pipelines from a frame's sources, with the tier's fog volumes' and shadows'
    /// constants: none where the renderer doesn't draw them.
    fn froxels_step(&self) -> Option<Step<FroxelDraw>> {
        if !self.froxels_drawn() {
            return None;
        }
        let (device, builds) = (self.device.clone(), self.pipeline_builds.clone());
        let layouts = (self.layouts.frame(FrameGroup::World).clone(), self.layouts.view.clone());
        let constants = FroxelConstants {
            fog_volumes: self.settings.fog_volumes.constants(),
            // The tier's receiving, never the measurement's switches (M6 S3): the grid isn't a receiver they
            // measure.
            shadows: (self.settings.shadows)
                .map(|shadows| shadows.constants(&ShadowSwitches::SHIPPING))
                .unwrap_or_default(),
        };
        Some(Box::new(move |sources, _| {
            FroxelDraw::new(&device, (&layouts.0, &layouts.1), constants.clone(), sources, &builds)
        }))
    }

    /// What builds light beams' pass state from a frame's sources: after temporal AA's resolve where the renderer
    /// has it, at the end of the main pass otherwise, as falling weather's, through `fog`'s constants
    /// ([`Self::late_fog`]).
    fn beams_step(&self, fog: Vec<(&'static str, f64)>) -> Step<BeamDraw> {
        let (device, builds) = (self.device.clone(), self.pipeline_builds.clone());
        let layouts = (self.layouts.frame(FrameGroup::World).clone(), self.layouts.view.clone());
        let key = BeamKey {
            target: (self.settings.msaa.sample_count(), self.pipelines.depth_format()),
            after_resolve: self.settings.temporal,
            fog,
        };
        Box::new(move |sources, _| {
            BeamDraw::new(&device, (&layouts.0, &layouts.1), key.clone(), sources, &builds)
        })
    }

    /// Makes the debug lines' pass state, with its pipeline, unless it's made.
    fn make_debug_draw(&mut self) {
        if self.debug_draw.is_none() {
            let builds = &self.pipeline_builds;
            let draw = DebugDraw::new(&self.device, self.color_format, &self.shaders, builds);
            self.debug_draw = Some(Box::new(draw));
        }
    }

    /// Builds what a fading character draws through (M1 C7, [`PipelineInventory::fades`]): for every opaque anime
    /// character surface built, its alpha-tested variant, with its outline, eyes through hair if the opaque one
    /// has them, and the prepasses' masked pipelines, as [`Self::prepare_drawn_pipelines`] would on the fade's
    /// first frame.
    fn prepare_fades(&mut self) {
        let on = BuildOn::sources(self.edited_shaders);
        self.pipelines.prepare_fades(&self.device, on);
    }

    /// The GPU half of a frame: adds the frame's uploads, the skinning pass, the prepasses, the
    /// main pass and post-processing to `graph`, drawing into `target`, and returns the
    /// prepasses' outputs for later passes to read. Record at most once per [`Self::prepare`],
    /// and only after preparing a packet with a main view. The renderer stays borrowed until the
    /// graph has been executed, which submits the uploads and so returns their staging buffers
    /// for reuse. Scene changes and poses from prepared frames that were never recorded are
    /// uploaded by the next recorded one. Returns `None`, adding nothing, without a prepared
    /// view, for an empty target, or once [`Self::prepare`] found the device lost.
    ///
    /// **A held frame** (M6 F7, [`FramePacket::hold_scene`], the `held` module) records the frame's
    /// interface half alone: the interface's uploads and its pass, with the insets' pictures it shows, over
    /// the picture the hold's first frame took, which that frame drew whole and had post write in place of
    /// the target. It returns `None`, since nothing of the world is recorded, and the world's owners take the
    /// frame as one that never ran, as above. Where its packet shows no inset, [`Self::prepare`] prepared
    /// nothing of the world for it either, and `record` asks for no prepared view.
    ///
    /// A graph that is dropped, that the executor rejects or that it skips on a lost device loses
    /// the frame alone: the next [`Self::prepare`] finds out, and the next frame that runs uploads
    /// and skins all the lost one would have and carries on from the last frame that ran. A
    /// [camera cut](crate::ViewData::cut) waits for a frame that runs too.
    ///
    /// `target` must be a 2D texture in the format given to [`Self::new`]. The internal
    /// textures (HDR scene color, MSAA color, depth, the scene prepass's targets, the bloom
    /// chain) are transient graph textures sized from it at the render scale
    /// ([`Self::set_render_scale`]), so any size works, including one that changed since the
    /// last frame. Temporal AA's history and kept depth, and the character prepass's depth and
    /// IDs, are persistent textures, made again when the sizes change.
    ///
    /// The surface, outline and sky draws share one render pass that writes linear HDR scene
    /// color, so on mobile GPUs the MSAA color and depth are cleared, resolved and discarded
    /// without ever leaving tile memory. Post then reads the resolved scene color and, below
    /// scale 1, upsamples it to the target in its final pass (see the [`post`](crate::post)
    /// module). Under temporal AA the projection is jittered, and the [`temporal`] resolve
    /// accumulates the scene at the target's size before post reads it. On the clustered light
    /// path, frames with local lights first bin them in a compute pass (see the `lights`
    /// module); frames that pose skinned or morphed instances skin them first (see the
    /// `skinning` module). The character prepass runs every frame, before the main pass, which
    /// reads it; the scene prepass only if a later pass reads what it writes
    /// ([`PrepassTargets`]), as temporal AA does.
    pub fn record<'f>(&'f mut self, graph: &mut FrameGraph<'f>, target: TextureId) -> Option<PrepassTargets> {
        profiling::scope!("Renderer::record");
        // Meshes uploaded through the staging ring land before the frame that may draw them.
        if !self.device_lost {
            self.meshes.end_uploads(&self.queue);
        }
        debug_assert!(
            self.prepared.is_some() || self.hold.unprepared(),
            "record() needs a prepare() of a packet with a main view"
        );
        // A texture raised after `prepare` is bound already: its copies go ahead of this frame's.
        self.mip_streaming.submit(&self.queue);
        // This frame's passes count afresh as they record; a frame that never runs counts nothing.
        self.counts.reset();
        // A held frame that prepared nothing of the world (M6 F7): the interface over the held picture, or, on a
        // target of another size no one said before `prepare` (`Self::set_target_size`), over black, the next
        // frame preparing the world and taking the picture again. Either way the target is written.
        if self.hold.unprepared() {
            let output = graph.size(target);
            if output.0 == 0 || output.1 == 0 {
                return None;
            }
            if !self.hold.holds(output) {
                self.hold.retake();
            }
            return self.record_held(graph, target, output);
        }
        let PreparedFrame { camera, dives, mut constants, wind } = self.prepared.take()?;
        let cut = self.pending_cut;
        let output = graph.size(target);
        // On a lost device the frame's work would do nothing, and the staging belt can't map the
        // buffers it would make for the uploads (wgpu panics on that).
        if output.0 == 0 || output.1 == 0 || self.device_lost {
            return None;
        }
        // Under a modal screen (M6 F7): the held picture under the interface, or this frame drawn whole, its
        // picture taken.
        if self.hold.holds(output) {
            return self.record_held(graph, target, output);
        }
        let takes = self.hold.take(&self.device, &self.ui, output, self.color_format);
        self.stats.hold = self.hold.stats();
        // The scene renders at the render scale; the views, attachments, prepass targets and
        // bloom follow it, and only post's final pass (or temporal AA's resolve, which
        // upsamples) writes the target's size.
        let size = scaled_size(output, self.render_scale);
        self.stats.scene_size = size;
        // The upscaler (M5 L14) follows the size this frame draws at, whatever the scale was at `prepare`.
        self.stats.post.upscale = self.temporal.is_none() && self.post.ready_upscale(size, output);
        // The character prepass's targets follow the scene's size, and GTAO's (new textures for a
        // new size): group 0 binds both.
        let prepass_resized = self.character_prepass.resize(&self.device, size);
        // And the traced reflections' (M6 W10).
        let reflections_resized = self.screen_reflections.as_mut().is_some_and(|pass| pass.fit(size));
        if self.ambient.fit(size) || prepass_resized || reflections_resized {
            self.rebuild_frame_bind_groups();
        }
        // Light shafts (M5 L13) wherever `prepare` found them: they make the scene prepass run (M6 F3).
        self.stats.post.shafts = self.post.draws_shafts();
        // And from which body (M6 V10).
        self.stats.post.moon_shafts =
            self.stats.post.shafts && self.post.shaft_source() == Some(crate::post::ShaftSource::Moon);
        // The glare's reads (M6 V15), at their level of post's input: temporal AA's resolve at the target's size, else
        // the scene's.
        self.stats.post.glare_reads =
            self.post.glare_reads(if self.temporal.is_some() { output } else { size });
        // And through the storm deck's gaps (M6 V16).
        self.stats.post.cloud_shafts = self.stats.post.shafts && self.post.shaft_deck();
        // Unjittered: velocity and reprojection compare the camera's motion alone. After a cut
        // the camera counts as unmoved.
        let clip_from_world = camera.proj * camera.view;
        // Frozen bodies' ice (M6 V6): their ice materials as their water's make them, and the ice's pipelines as
        // the mesh pipelines' constants are, where the tier draws ice and a frozen body is held.
        self.follow_ice();
        // The water's bodies that draw, and their uniforms from their materials' blocks (M6 W3b).
        self.water.prepare(Some((camera.position, clip_from_world, size)), &self.materials, &self.queue);
        // Froxel fog's composite stops at the sea's plane where its surface draws (M6 V14b).
        if let Some(draw) = self.froxels.as_deref_mut() {
            draw.follow_sea(&self.queue, self.water.sea_drawn());
        }
        // And the dive's caustics (M6 H4), where the camera is under water by day.
        self.water.set_dive(dives);
        // And their surfaces a water debug view draws (M6 H7).
        if let Some((draws, _)) = self.debug_views.as_deref_mut().and_then(DebugViews::water_draws) {
            self.water.debug_draws(draws);
        }
        let before = self.previous_clip_from_world.replace(clip_from_world);
        self.recorded = Some(RecordedFrame { previous_clip_from_world: before });
        let previous_clip_from_world = match before {
            Some(previous) if !cut => previous,
            _ => clip_from_world,
        };
        let temporal_frame = self.temporal.as_mut().map(|temporal| {
            let reproject = temporal::previous_clip_from_clip(previous_clip_from_world, clip_from_world);
            temporal.begin(size, output, cut, self.post.exposure(), reproject)
        });
        if let Some(temporal) = &self.temporal {
            self.stats.temporal = temporal.stats();
        }
        let jitter = temporal_frame.map_or([0.0; 2], |frame| frame.jitter);
        let fade_turn = temporal_frame.map_or(0.0, |frame| frame.fade_turn);
        let temporal_reset = temporal_frame.is_some_and(|frame| frame.reset.is_some());
        // The wind, and the last drawn frame's for velocity, which a cut holds still as it does
        // the camera.
        let wind_uniforms = self.wind.record(cut);
        // Which instances each view draws (review RA-O01, M5 D3): the main view's unjittered
        // frustum, padded by the jitter too, so the jittered views and the debug views' unjittered
        // one cull alike, and each inset's camera for its own instances.
        // A scale view's cull pose (M5 X1) culls in the camera's place; the passes draw from the camera.
        let cull_camera = self.cull_camera(&camera).unwrap_or(camera);
        self.cull_views(&cull_camera, size, output, jitter, (&wind, cut));
        // Screen-space reflections trace on a frame where anything asks (M6 W10): a wet frame's surfaces, water
        // drawn from above (the lakes' and rivers' rest depth drawn for the march, the sea's plane) and a character
        // material's metal smooth enough for the read, where the main view draws it (by the cull just made); from
        // the history unless this frame dropped it.
        let water_rest = self.screen_reflections.is_some().then(|| self.water.rest_draw()).flatten();
        let view_cull = &self.view_cull;
        let asks = Asks {
            wet: self.pipelines.weather().wet,
            characters: self
                .screen_reflections
                .as_deref()
                .is_some_and(|pass| pass.metals_in_view(|slot| view_cull.drawn_by(slot).view)),
            water_meshes: water_rest.is_some(),
            sea: self.water.sea_drawn(),
        };
        let tracing = asks.any();
        let reflection_upload =
            self.screen_reflections.as_mut().map(|pass| pass.begin(size, asks, !temporal_reset));
        self.stats.screen_reflections =
            self.screen_reflections.as_ref().map(|pass| pass.stats()).unwrap_or_default();
        // Terrain's patches as the camera draws them (M6 W13a): chosen from where it stands, culled by its frustum.
        let terrain_drawn = self.prepare_terrain(&camera);
        // Its quarters walk their lists only on a frame where a light reaches one (M6 W13d, `TerrainMain::lit`).
        let terrain_lit = self.stats.terrain.patches_lit > 0;
        let terrain_covered = self.weathers_terrain(self.pipelines.weather());
        // The characters' capsules by cluster (M5 L18), for the main view as it is drawn.
        let masks = self.bin_capsules(&camera, size, jitter);
        constants = constants.with_capsules(masks, self.lights.capsule_bins().capacity());
        // The fog volumes a ray through the main view's pixels can reach (M6 W28b): those whose grown spheres its
        // frustum leaves in, its sides out as the instances' cull moves them, the jitter's pixel among them. Counted
        // whatever the skip; taken only where the tier skips by the view.
        let seen_volumes = constants.fog_volumes.seen(
            &view_cull::Frustum::new(clip_from_world, size, view_cull::PAD_PIXELS + 1.0),
            camera.position,
        );
        self.stats.fog.volumes_in_view = seen_volumes.count_ones();
        let seen_volumes =
            if self.settings.fog_volume_skip == FogVolumeSkip::View { seen_volumes } else { ALL_FOG_VOLUMES };
        // The characters mirrored in water (M6 W11): through the plane of the water this frame draws nearest under the
        // eye, where a character stands within reach of it; else a picture an earlier frame left is cleared. Its
        // target, made by the first frame that mirrors and following the scene's size, is bound in group 0.
        let plane = self.water.mirror_plane(camera.position);
        if self
            .planar_reflection
            .as_deref_mut()
            .is_some_and(|mirror| mirror.plan(&camera, plane, &constants, size))
        {
            self.rebuild_frame_bind_groups();
        }
        self.stats.planar_reflection =
            self.planar_reflection.as_deref().map(PlanarReflection::stats).unwrap_or_default();
        // Only the mirrored body's water reads it: the plane, or none, in the water's ring-events header.
        if let Some(mirror) = self.planar_reflection.as_deref() {
            self.water.set_mirror(&self.queue, mirror.plane());
        }
        // Skinning poses only what some view draws this frame (M5 D3), a scale view's replay included: it draws what
        // the main view culled too.
        let view_cull = &self.view_cull;
        let unculled = self.debug_views.as_deref().is_some_and(DebugViews::walks_unculled);
        let stands = self.insets.stands().stands;
        self.skinning.begin_record(&self.device, &self.queue, &self.meshes, |slot| {
            if unculled { view_cull.drawn_unculled(slot, stands) } else { view_cull.drawn(slot) }
        });
        self.stats.skinning = self.skinning.stats();
        let draw_runs = self.settings.draw_runs;
        let wants_prepass_depth = self.settings.main_depth_from_prepass();
        // The frame that takes the held picture draws the interface in its own pass, over it.
        let fold_overlays = !self.settings.measure_unfolded_overlays && !takes;
        let separate_outputs = self.settings.resolve_outputs == ResolveOutputs::Separate;

        // Cleared on load and resolved or discarded on store, so tile-based GPUs (Apple, Mali,
        // Adreno) can keep them entirely in tile memory.
        let samples = self.settings.msaa.sample_count();
        let attachment = |format| TransientDesc {
            width: size.0,
            height: size.1,
            format,
            sample_count: samples,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
        };
        // Without MSAA the pass renders straight into scene color.
        let msaa_color =
            (samples > 1).then(|| graph.create_texture("msaa color", attachment(SCENE_COLOR_FORMAT)));
        // The scene's depth: with a stencil where the main pass may test `Equal` against the prepass's (M6 F5).
        let depth_format = self.pipelines.depth_format();
        let (depth_desc, depth_store) = self.main_depth(attachment(depth_format));
        let scene_color = graph.create_texture(
            "scene color",
            TransientDesc {
                sample_count: 1,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                ..attachment(SCENE_COLOR_FORMAT)
            },
        );
        // The refraction copy (M6 W4), where a body's surface draws on a tier that refracts: half the scene's size,
        // taken in the main pass's record between its two passes.
        let refraction = self.water.refracts().then(|| {
            let (width, height) = crate::water::refraction_size(size);
            graph.create_texture(
                "water refraction",
                TransientDesc {
                    width,
                    height,
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    ..attachment(SCENE_COLOR_FORMAT)
                },
            )
        });
        // Single-sampled, since later passes sample them, and copyable, so tools and tests can
        // read them back.
        let prepass_target = |format| TransientDesc {
            sample_count: 1,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            ..attachment(format)
        };

        // The uploads need the staging belt exclusively; everything else is shared.
        let Self {
            labels,
            ref pipelines,
            ref frame_uniforms,
            ref frame_bind_groups,
            ref view_uniforms,
            ref view_bind_group,
            view_stride,
            ref mut sky,
            ref mut lights,
            ref mut characters,
            ref character_prepass,
            ref mut character_values_group,
            ref mut water_dive_group,
            ref shadows,
            ref wind,
            ref field,
            ref mut ambient,
            ref meshes,
            ref mut materials,
            ref mut scene,
            ref outlines,
            ref view_cull,
            ref mut fog_cards,
            ref mut vfx,
            ref mut water,
            ref terrain,
            ref ice_built,
            ref scene_bind_groups,
            ref layouts,
            ref device,
            ref skinning,
            ref mut post,
            ref mut temporal,
            ref mut uploads,
            ref mut debug_views,
            ref debug_draw,
            ref precipitation,
            ref beams,
            ref froxels,
            ref shelter,
            ref water_heights,
            ref mut screen_reflections,
            ref planar_reflection,
            ref mut color_vision_draw,
            ref frame_ran,
            ref mut measure,
            ref mut unseen,
            ref hold,
            ref counts,
            ref ui,
            ref mut insets,
            first_inset_view,
            color_format,
            ref mut view_lists,
            ref mut run_records,
            first_instance,
            ref queue,
            ref mut stats,
            ref mut coverage_views,
            ..
        } = *self;
        // The scene groups made for the texture that holds this frame's grass trail (M6 V8c).
        let scene_bind_groups = &scene_bind_groups[field.trail().current()];
        // With the colour-vision view on (M4 A5), everything draws into a texture of the target's, which
        // the view's pass then writes into the target as a dichromat sees it.
        let shown = target;
        let target = match color_vision_draw {
            Some(_) => ColorVisionDraw::input(graph, shown, color_format),
            None => target,
        };
        // Temporal AA keeps the scene prepass's depth, outline hulls included (M1 C4), for the
        // next frame's disocclusion test: the scene prepass draws into one of a persistent pair
        // it imports along with its history. The main pass's depth stays in tile memory.
        let temporal = temporal.as_deref_mut().map(Temporal::split_for_record);
        let temporal_targets = temporal.as_ref().map(|(textures, _)| textures.import(graph, temporal_reset));
        let (character_depth, character_ids) = character_prepass.import(graph);
        let targets = PrepassTargets {
            character_depth,
            character_ids,
            depth: match temporal_targets {
                Some(temporal) => temporal.depth,
                // Never in the stencil's format: a renderer that may load the prepass's depth has temporal AA.
                None => graph.create_texture("prepass depth", prepass_target(depth_format)),
            },
            normals: graph.create_texture("normals", prepass_target(NORMALS_FORMAT)),
            velocity: pipelines
                .writes_velocity()
                .then(|| graph.create_texture("velocity", prepass_target(VELOCITY_FORMAT))),
            outlines: graph.create_texture(
                "outline mask",
                prepass_target(crate::screen_reflections::mask_format(screen_reflections.is_some())),
            ),
            responsive: (temporal.is_some() && separate_outputs)
                .then(|| graph.create_texture("responsive mask", temporal::responsive_desc(size))),
            // Set below, once the frame knows where the main pass's depth comes from.
            #[cfg(test)]
            main_depth: character_depth,
        };
        // The buffers fog cards' depth group binds, by handle: the splits below borrow their owners.
        let card_buffers =
            (scene.instance_buffer().clone(), materials.buffer(MaterialFamily::FogCard).clone());
        let (scene_uploads, draw_list, records) = scene.split_for_record();
        let (material_uploads, material_records) = materials.split_for_record();
        let (sky_uniforms, sky_buffer, sky_draw, sky_cube, cube_state) =
            sky.record(material_records, &constants);
        // Whether the scene prepass runs for the renderer's own readers this frame: temporal AA, GTAO, or light
        // shafts, which on Mobile-High are its one reader and draw on some frames alone (M6 F3).
        let shafts = post.draws_shafts();
        let prepass_runs = temporal_targets.is_some() || ambient.gtao_runs() || shafts;
        // Whether the listed characters draw once, first in the scene prepass, into its targets and the
        // character prepass's (M6 F4): on a renderer built for it, on a frame whose scene prepass runs for
        // the renderer's own readers. Any other frame draws the two passes apart.
        let shared = pipelines.shares_characters() && prepass_runs;
        let ambient =
            ambient.split_for_record(sky_cube.as_ref().map_or(0..0, |cube| cube.faces()), cube_state);
        let ambient_upload = ambient.upload;
        let (light_uploads, cluster_pass) = lights.split_for_record();
        let (character_uploads, character_slots) = characters.split_for_record();
        let skinning_frame = skinning.frame();
        // The insets (M3 U6): their uploads, those that draw, and those the interface shows.
        let inset_frame = insets.split_for_record(first_inset_view, view_stride);
        // The characters mirrored in water (M6 W11), its view after the insets'.
        let mirror_view = view_stride * (first_inset_view + MAX_INSETS as u32);
        let mirror_frame =
            planar_reflection.as_deref().and_then(|mirror| mirror.split_for_record(mirror_view));
        // Each view's list (M5 D1): what its passes draw, in their order, from the draw list's
        // groups, tested here once rather than by each pass as it records.
        let lists = {
            profiling::scope!("view lists");
            let lists = &mut **view_lists;
            let listed = |slot| character_slots.listed(slot);
            // Every view reads its instances' verdicts (M5 D3): the character prepass and the insets
            // too, each by the camera its instances stand in.
            let world = ViewTests {
                stands: inset_frame.stands,
                stand: 0,
                hulls: outlines.visible(),
                materials: material_records,
                view: view_cull.culled(),
                levels: Some(view_cull.levels()),
                instance: |_| true,
            };
            let casters = shadows.caster_tests(inset_frame.stands);
            let kept = lists.start_world(draw_list, &world, listed, &casters, shared, draw_runs);
            for (index, draw) in inset_frame.draws.iter().enumerate() {
                let Some(draw) = draw else { continue };
                let inset = ViewTests { stand: draw.stand, ..world };
                lists.compact_view(Walk::InsetMain(index), draw_list, &inset);
                lists.compact_view(Walk::InsetCharacters(index), draw_list, &inset.with_instance(listed));
            }
            // The mirror (M6 W11) draws the characters within reach of the water of those the main view draws.
            if let Some(mirror) = planar_reflection
                .as_deref()
                .filter(|_| mirror_frame.as_ref().is_some_and(|frame| frame.draws))
            {
                let mirrored = world.with_instance(|slot| listed(slot) && mirror.mirrors_slot(slot));
                lists.compact_view(Walk::Mirror, draw_list, &mirrored);
            }
            // A scale view (M5 X1) replays the main view's draws with what it culled.
            if debug_views.as_deref().is_some_and(DebugViews::walks_unculled) {
                lists.compact_view(Walk::Unculled, draw_list, &ViewTests { view: None, ..world });
            }
            // Run records that don't fit their buffer leave the frame a call a draw (review RA-004).
            if !run_records.fits(lists.records().len()) {
                lists.drop_runs();
            }
            let written = run_records.reserve(device, queue, lists.records().len(), kept);
            stats.runs = lists.run_stats(written);
            &**view_lists
        };
        if let Some(views) = debug_views.as_deref_mut() {
            views.classify(lists, draw_list, view_cull, |slot| shadows.holds(slot));
        }
        let run_records = &*run_records;
        let run_list = lists.records();
        // The views, for the estimate of how finely they read each streamed texture (M5 M5) that the
        // stage's streamer asks for.
        let ShadowTexels { cascades, held, map_texels, maps } = shadows.texels();
        *coverage_views = Some(CoverageViews {
            footprint: Footprint::new(camera.view, camera.proj, camera.position, size),
            insets: std::array::from_fn(|index| inset_frame.draws[index].is_some()),
            cascades,
            held,
            map_texels,
            maps,
        });
        // Where the main pass takes its depth from (M5 D10, the crate docs' "A depth-equal main pass"):
        // the scene prepass's, testing `Equal` against it with the stencil keeping ties (M6 F5), where the
        // renderer may (the settings take it and the device has the stencil), the prepass's depth is temporal
        // AA's (one sample, the scene's size, the same jittered view) and nothing in the main view's list has no
        // `Equal` twin (the environment's alpha-tested surfaces, which the prepass cuts through their own pipeline,
        // M6 Z3; what it cuts near the eye has one, the opaque surfaces', as `Equal` keeps the cut), nor anything
        // the foliage field draws there (M6 W28a: a twin not yet built, or an impostor where the prepass draws
        // none); else its own, as before. Runs compose with it: the stencil keeps ties in the pass's own order,
        // whatever draws them.
        let no_equal_twin = lists.list(Walk::Main).is_some_and(|list| {
            let variant = SurfaceVariant::ENVIRONMENT_ALPHA_TEST;
            list.has(Source::Deformed, variant)
                || PositionFormat::ALL.into_iter().any(|format| list.has(Source::Static(format), variant))
        });
        let no_equal_twin = no_equal_twin || field.main_lacks_twins();
        let main_depth =
            if wants_prepass_depth && temporal_targets.is_some() && pipelines.equal_depth() && !no_equal_twin
            {
                MainDepth::FromPrepass
            } else {
                MainDepth::Own
            };
        if wants_prepass_depth && stats.main_depth != main_depth {
            tracing::debug!(target: LOG_TARGET, ?main_depth, no_equal_twin, "the main pass's depth changed");
        }
        stats.main_depth = main_depth;
        // The main pass's own depth, under `MainDepth::Own` alone.
        let depth = (main_depth == MainDepth::Own).then(|| graph.create_texture("depth", depth_desc));
        #[cfg(test)]
        let targets = PrepassTargets { main_depth: depth.unwrap_or(targets.depth), ..targets };
        let mesh_draws = MeshDraws {
            meshes,
            list: draw_list,
            records,
            first_instance,
            skinned: skinning.outputs(),
            materials: material_records,
            lines: false,
            stands: inset_frame.stands,
            stand: 0,
            counter: counts.get(Counted::CharacterPrepass),
            changes: counts.changes(),
            lists,
            walk: Walk::CharacterPrepass,
            // The ordered draws read the verdicts; the shadows' take a copy without them.
            view: view_cull.culled(),
            run_records: run_records.buffer(),
            runs: true,
            levels: Some(view_cull.levels()),
        };
        let InsetFrame { uploads: inset_uploads, draws: inset_draws, shown: inset_shown, .. } = inset_frame;
        // Temporal AA's resolve writes the target's size, so post upsamples only without it: in its fused pass,
        // or, where the tier upscales along edges (M5 L14), in the upscale and sharpen after it, the fused pass
        // then writing the scene's size.
        let upscales = temporal.is_none() && post.upscales(size, output);
        let (post_uniforms, post_buffer) = if upscales {
            post.uniforms(false, size)
        } else {
            post.uniforms(temporal.is_none() && size != output, output)
        };
        let adaptation_upload = post.adaptation_uniforms();
        let upscale_upload = post
            .upscale_uniforms(size, output)
            .filter(|_| upscales)
            .map(|(uniforms, buffer)| (uniforms, buffer.clone()));
        // The character pixel's counters (M6 B6), at the upscaler's sizes on a frame that upscales.
        let measure = measure.as_deref_mut().map(|counter| {
            let easu = upscale_upload.as_ref().map_or([0.0; 4], |(uniforms, _)| uniforms.easu);
            counter.begin(queue, easu, output);
            &*counter
        });
        // Light shafts' (M5 L13), at the size post reads: temporal AA's resolve at the target's, else the scene's.
        let shaft_input = if temporal.is_some() { output } else { size };
        let shaft_upload =
            post.shaft_uniforms(shaft_input).map(|(uniforms, buffer)| (uniforms, buffer.clone()));
        // Handles, so `post` and `temporal` can be borrowed mutably for their passes below.
        let post_buffer = post_buffer.clone();
        let temporal_upload = temporal.as_ref().map(|(_, passes)| {
            let (uniforms, buffer) = passes.uniforms();
            (uniforms, buffer.clone())
        });
        let view = ViewUniforms::new(&camera, size, previous_clip_from_world, jitter)
            .with_fade_turn(fade_turn)
            .with_foliage_fade(self.foliage_fade)
            .with_solid_fade(self.solid_fade.0, self.solid_fade.1)
            .upscaled_to(output, samples)
            .seeing_fog_volumes(seen_volumes);
        // The frame's effects, if any: a frame with none adds nothing to the graph below. Post reads temporal
        // AA's resolve at the target's size, or scene color at the render scale's: the bends' offsets are a share
        // of it (M5 L6).
        let post_input = if temporal.is_some() { output } else { size };
        // Over froxel fog's grid on a frame that lights it (M6 V14b): the sprites look its gathered light up.
        let grid = froxels.as_deref().and_then(FroxelDraw::lookup).map(|(grid, _)| grid);
        let (vfx_upload, vfx_draw) = vfx.split_for_record(output, post_input, grid).unzip();
        let (vfx_main, vfx_after, vfx_decals, vfx_stamps, vfx_distortion) = match vfx_draw {
            Some(draw) => (Some(draw.main), draw.after, draw.decals, draw.stamps, draw.distortion),
            None => (None, None, None, None, None),
        };
        // The frame's rain and snow (M6 W6), if anything falls: after the resolve under temporal AA, at the end of
        // the main pass without it.
        let falling = precipitation.as_deref().filter(|draw| draw.has_drops());
        let falls_after = falling.filter(|draw| draw.after_resolve());
        let falls_in_main = falling.filter(|draw| !draw.after_resolve());
        let fall_inputs =
            DrawInputs { wind: wind.buffer(), shelter: shelter.view(), water: water_heights.view() };
        // The frame's light beams (M6 V10), if any: after the resolve under temporal AA, at the end of the main pass
        // without it, as the rain.
        let beaming = beams.as_deref().filter(|draw| draw.has_beams());
        let beams_after = beaming.filter(|draw| draw.after_resolve());
        let beams_in_main = beaming.filter(|draw| !draw.after_resolve());
        // Whether anything draws after temporal AA's resolve this frame (M6 F6): the one predicate both the
        // resolve's display frame and post's `effects` hook below go by, so a frame that draws after the resolve
        // always has a frame other than the history to draw on. The effects, the precipitation (M6 W6) and the light
        // beams (M6 V10) are all of it today, N8b's stateless particles among the effects (they draw in the effects'
        // pass, so `vfx_after` holds a frame with any); whatever else draws there (N4b's particles) joins this
        // predicate, never a test of its own (`vfx::AfterResolveTargets`).
        // Froxel fog's grid (M6 V14a), on a frame that lights it: its composite draws there too. A grid held from
        // an earlier frame that this one doesn't light draws nothing, so it takes no display frame.
        let froxels = froxels.as_deref().filter(|draw| draw.runs());
        let families = [froxels.is_some(), vfx_after.is_some(), falls_after.is_some(), beams_after.is_some()];
        let draws_after_resolve = families.contains(&true);
        // How many render passes they draw in (M6 Y5c): one, or one a family in the measurement arm.
        let after_resolve_passes = self.settings.after_resolve_passes;
        stats.after_resolve_passes = after_resolve::render_passes(families, after_resolve_passes);
        // A debug view draws through the main view without temporal AA's jitter or the fade's
        // turn, so it holds still (M1 F5), into single-sampled targets. Boxed, so the uploads'
        // pass doesn't grow by a view while none shows.
        let debug_view = debug_views.as_deref().filter(|views| views.shown() != DebugView::Off);
        let debug_upload = debug_view.map(|views| {
            let view = ViewUniforms::new(&camera, size, clip_from_world, [0.0; 2]).upscaled_to(output, 1);
            Box::new((views.view_uniforms(), view))
        });
        // Debug draw (M2 T1): over everything, through the same unjittered view. Boxed for the
        // same reason.
        let debug_draw = debug_draw.as_deref().filter(|draw| draw.has_lines());
        let debug_draw_upload =
            debug_draw.map(|draw| (draw, Box::new(DebugDrawUniforms::new(&camera, size, output))));
        let ui_upload = ui.uploads();
        let field_wind_hold = field.wind_hold();

        // Buffers aren't graph resources (see the crate docs), so the uploads are a side effect
        // added first: the passes after read what they copy.
        graph.add_pass("uploads").side_effect().weight(pass_weight::MAP).record(move |ctx| {
            frame_ran.store(true, Ordering::Relaxed);
            upload(uploads, ctx.encoder, frame_uniforms, bytemuck::bytes_of(&constants));
            upload(uploads, ctx.encoder, view_uniforms, bytemuck::bytes_of(&view));
            upload(uploads, ctx.encoder, sky_buffer, bytemuck::bytes_of(&sky_uniforms));
            upload(uploads, ctx.encoder, wind.buffer(), bytemuck::bytes_of(&wind_uniforms));
            // A balanced refit's first half that kept field casters for its second (M6 S1f): its wind for them.
            if let Some(held) = field_wind_hold {
                upload(uploads, ctx.encoder, held, bytemuck::bytes_of(&wind_uniforms));
            }
            scene_uploads.write(uploads, ctx.encoder);
            run_records.write(uploads, ctx.encoder, run_list, &draw_list.draws);
            material_uploads.write(uploads, ctx.encoder);
            light_uploads.write(uploads, ctx.encoder);
            character_uploads.write(uploads, ctx.encoder);
            if let Some(skinning) = &skinning_frame {
                skinning.upload(uploads, ctx.encoder);
            }
            upload(uploads, ctx.encoder, &post_buffer, bytemuck::bytes_of(&post_uniforms));
            if let Some((uniforms, buffer)) = &adaptation_upload {
                upload(uploads, ctx.encoder, buffer, bytemuck::bytes_of(uniforms));
            }
            if let Some((uniforms, buffer)) = &upscale_upload {
                upload(uploads, ctx.encoder, buffer, bytemuck::bytes_of(uniforms));
            }
            if let Some((uniforms, buffer)) = &shaft_upload {
                upload(uploads, ctx.encoder, buffer, bytemuck::bytes_of(uniforms));
            }
            if let Some((uniforms, buffer)) = &temporal_upload {
                upload(uploads, ctx.encoder, buffer, bytemuck::bytes_of(uniforms));
            }
            if let Some(reflections) = &reflection_upload {
                upload(uploads, ctx.encoder, reflections.buffer(), reflections.bytes());
            }
            shadows.upload(uploads, ctx.encoder, view_uniforms, FIRST_SHADOW_VIEW, view_stride);
            if let Some(ambient_upload) = &ambient_upload {
                ambient_upload.write(uploads, ctx.encoder);
            }
            if let Some(debug_upload) = &debug_upload {
                let (buffer, view) = &**debug_upload;
                upload(uploads, ctx.encoder, buffer, bytemuck::bytes_of(view));
            }
            if let Some((draw, uniforms)) = &debug_draw_upload {
                draw.upload(uploads, ctx.encoder, uniforms);
            }
            if let Some(vfx_upload) = &vfx_upload {
                vfx_upload.write(uploads, ctx.encoder);
            }
            if let Some(ui_upload) = &ui_upload {
                ui_upload.write(uploads, ctx.encoder);
            }
            for inset in inset_uploads.iter().flatten() {
                inset.write(uploads, ctx.encoder, view_uniforms);
            }
            if let Some(mirror) = &mirror_frame {
                mirror.write(uploads, ctx.encoder, view_uniforms);
            }
            uploads.finish_and_recall_on_submit(ctx.encoder);
        });
        // Also side effects: the passes after read the buffers they write.
        if let Some(skinning) = skinning_frame {
            graph.add_pass("skinning").side_effect().record(move |ctx| {
                skinning.record(ctx.encoder, labels, ctx.compute_timestamp_writes());
            });
        }
        if let Some((cluster_pass, light_count)) = cluster_pass {
            graph.add_pass("light clusters").side_effect().record(move |ctx| {
                let timestamps = ctx.compute_timestamp_writes();
                cluster_pass.record(ctx.encoder, view_bind_group, light_count, labels, timestamps);
            });
        }
        // The sky cube's face (all six on the first frame): persistent, so a side effect too,
        // before the main pass, whose readers (W4, W5) then see this frame's sky.
        if let Some(cube) = sky_cube {
            graph.add_pass("sky cube").side_effect().record(move |ctx| {
                let timestamps = ctx.timestamp_writes();
                let offset = |face: u32| view_stride * (1 + face);
                let frame = frame_bind_groups.get(FrameGroup::Sky);
                cube.record(ctx.encoder, frame, view_bind_group, offset, labels, timestamps);
            });
        }
        // Grass's interaction buffer (M6 W15b): persistent, so a side effect before every pass that displaces the
        // field's plants (the casters, the scene prepass and the main pass).
        if field.trail().draws() {
            let trail = field.trail();
            graph.add_pass(crate::grass_trail::PASS).side_effect().record(move |ctx| {
                trail.record(ctx.encoder, labels, ctx.timestamp_writes());
            });
        }
        // The shadow maps (M1 R4): persistent too, so side effects before the main pass. Their
        // casters bind the anime character family's scene group, as the prepasses do, and
        // foliage's casters foliage's (M1 W6).
        let foliage_group = Shading::Foliage.scene_group();
        let environment_group = Shading::Environment.scene_group();
        let casters = CasterBindings {
            scene_group: &scene_bind_groups[0],
            foliage_group: &scene_bind_groups[foliage_group],
            mesh: pipelines,
            field,
            // The cascades cast terrain whatever the main view draws: their patches are their own selections, so
            // a view tilted off the ground still shadows what stands on it.
            terrain: terrain.as_deref(),
        };
        let (first, stride) = (FIRST_SHADOW_VIEW, view_stride);
        // The shadows cull by their plan, toward the light, not by the views' verdicts.
        // A cascade's levels come from its plan; a character map's are 0.
        let shadow_draws = MeshDraws { view: None, ..mesh_draws };
        shadows.record(graph, shadow_draws, counts, view_bind_group, casters, first, stride, labels);
        // Froxel fog's grid (M6 V14a), lit through the cascades just drawn and the light clusters' lists: a side
        // effect too, its textures persistent; its composite draws after temporal AA's resolve.
        if let Some(draw) = froxels {
            graph.add_pass(crate::froxels::PASS).side_effect().record(move |ctx| {
                draw.record(ctx, view_bind_group, labels);
            });
        }
        // Every view's passes skip what its culling left out (review RA-O01, M5 D3): the scene
        // prepass, the main pass, the debug views' replays of it, the character prepass and each
        // inset's passes, so all agree.
        let view_draws = MeshDraws { counter: counts.get(Counted::Main), walk: Walk::Main, ..mesh_draws };
        let scene_draws =
            MeshDraws { counter: counts.get(Counted::ScenePrepass), walk: Walk::ScenePrepass, ..view_draws };
        // The unseen draws' counter (M6 J7) lists the main view's draws it tests this frame.
        let unseen = unseen.as_deref_mut().map(|counter| {
            counter.begin(&view_draws);
            &*counter
        });
        // The main view and the mesh pool's indices. The main pass binds each family's frame and
        // scene groups in turn (`draw_main_pass`).
        let bind = move |pass: &mut wgpu::RenderPass<'_>| {
            pass.set_bind_group(1, view_bind_group, &[0]);
            pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
        };
        let groups = MeshGroups { frame: frame_bind_groups, scene: scene_bind_groups };

        // The character prepass (M1 C5): the main pass reads it through group 0 and temporal AA
        // through the graph; its targets are imported, so it always runs. The characters the
        // frame lists alone, their anime character surfaces that write depth (transparent ones
        // don't): an unlisted instance (a skinned prop, an anime-shaded pedestal) stays out of
        // what the rim, the bangs' shadow, eyes through hair and the responsive mask read. Its
        // layout leaves group 0, which binds its targets, out.
        //
        // Where the scene prepass draws them (M6 F4, `shared`), the same draws are that pass's first
        // section instead, and the character prepass is a triangle that unpacks their depth and IDs
        // from the colour that section left.
        if !shared {
            graph
                .add_pass(CHARACTER_PREPASS)
                .weight(pass_weight::CHARACTERS)
                .write(targets.character_depth)
                .write(targets.character_ids)
                .record(move |ctx| {
                    let colors = [Some(targets.character_ids)];
                    let mut pass =
                        begin_prepass(ctx, CHARACTER_PREPASS, targets.character_depth, &colors, labels);
                    pass.set_bind_group(1, view_bind_group, &[0]);
                    pass.set_bind_group(2, &scene_bind_groups[0], &[]);
                    pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                    // Every part but hair, then hair, which writes the nearest surface's ID alone, so
                    // the other ID keeps the nearest surface that isn't hair: the eye depth mask (M1
                    // C6). Each the opaque surfaces through the plain pipeline, then the alpha-tested
                    // ones (fading characters' among them, which the draw list moves there) through
                    // the masked one (M1 C7), cut out as the main pass cuts them, then the two-sided
                    // ones through theirs, which cull nothing (M1 C8).
                    draw_character_prepass(
                        &mut pass,
                        pipelines,
                        &mesh_draws,
                        MeshPipelines::character_prepasses,
                    );
                });
        }
        // The scene prepass's character target on a renderer that draws the characters in it (M6 F4):
        // the characters' IDs and depth packed in one colour, which the pass's pipelines write nothing
        // to on a frame that doesn't draw them there (whose scene prepass runs only for a reader of an
        // app's, if at all).
        let shared_values = pipelines.shares_characters().then(|| {
            graph.create_texture("character values", prepass_target(crate::character_prepass::SHARED_FORMAT))
        });
        let mut scene_prepass = graph
            .add_pass(SCENE_PREPASS)
            .weight(pass_weight::SCENE)
            .write(targets.depth)
            .write(targets.normals)
            .write(targets.outlines);
        if let Some(velocity) = targets.velocity {
            scene_prepass = scene_prepass.write(velocity);
        }
        if let Some(values) = shared_values {
            scene_prepass = scene_prepass.write(values);
        }
        let prepass_terrain = terrain.as_deref().filter(|_| terrain_drawn);
        // Frozen bodies' ice (M6 V6), where its prepass pipeline is built: its depth, normal, velocity and mask, so
        // what reads this pass reads the ice's surface, not the bed under it.
        let prepass_ice = ice_built
            .as_ref()
            .and_then(|(built, _)| built.prepass.as_ref())
            .and_then(|pipeline| Some((water.ice_prepass(material_records)?, pipeline)));
        scene_prepass.record(move |ctx| {
            let colors = [Some(targets.normals), targets.velocity, Some(targets.outlines), shared_values];
            let colors = if shared_values.is_some() { &colors[..] } else { &colors[..3] };
            let mut pass = begin_prepass(ctx, SCENE_PREPASS, targets.depth, colors, labels);
            bind(&mut pass);
            // The listed characters first, on the character prepass's layout and in its order, so
            // the depth they're tested against is theirs alone, as in a pass of their own (M6 F4).
            if shared {
                pass.set_bind_group(2, &scene_bind_groups[0], &[]);
                draw_character_prepass(&mut pass, pipelines, &mesh_draws, MeshPipelines::shared_prepasses);
            }
            scene_draws.count_left_out();
            // The anime character family's frame and scene groups, which the prepasses bind for
            // every family's draws but foliage's: the characters' but for
            // the character prepass's targets, where this pass writes them.
            let frame = if shared_values.is_some() { FrameGroup::Prepass } else { FrameGroup::Characters };
            let characters = groups.frame.get(frame);
            pass.set_bind_group(0, characters, &[]);
            pass.set_bind_group(2, &scene_bind_groups[0], &[]);
            // Opaque and alpha-tested surfaces of every family but foliage, through one
            // pipeline per format, but the alpha-tested anime character surfaces (fading
            // characters' among them), which draw through the masked one (M1 C7), cut out
            // as the main pass cuts them, and the environment's alpha-tested ones (below).
            // Two-sided anime character surfaces draw through their own, which cull nothing
            // (M1 C8). Transparent surfaces write no depth.
            let set = DrawSet::Surfaces;
            for format in PositionFormat::ALL {
                let Some(mesh) = pipelines.mesh(format) else { continue };
                for (pipeline, kind, variants) in mesh.scene_prepasses() {
                    if variants.iter().any(|&variant| scene_draws.has_static(format, variant)) {
                        scene_draws.set_pipeline(&mut pass, pipeline.expect(SCENE_PREPASS_READ));
                        for &variant in variants {
                            scene_draws.draw_static(&mut pass, kind, format, variant, set);
                        }
                    }
                }
            }
            if let Some(mesh) = pipelines.mesh(PositionFormat::Float32) {
                for (pipeline, kind, variants) in mesh.scene_prepasses() {
                    if variants.iter().any(|&variant| scene_draws.has_deformed(variant)) {
                        scene_draws.set_pipeline(&mut pass, pipeline.expect(SCENE_PREPASS_READ));
                        for &variant in variants {
                            scene_draws.draw_deformed(&mut pass, kind, variant, set);
                        }
                    }
                }
            }
            // The environment's alpha-tested surfaces (M6 Z3) through their own pipeline per format, on their
            // family's layout (the world's frame group, its scene group) and each draw's group 3, cut out as the
            // main pass cuts them, so the water's and the fog cards' test, temporal AA and GTAO see through their
            // holes. Deformed ones through the f32 format's.
            let environment = SurfaceVariant::ENVIRONMENT_ALPHA_TEST;
            let mut environment_bound = false;
            let cut = MeshPass::MaskedScenePrepass;
            for format in PositionFormat::ALL {
                let Some(mesh) = pipelines.mesh(format) else { continue };
                let static_draws = scene_draws.has_static(format, environment);
                let deformed_draws =
                    format == PositionFormat::Float32 && scene_draws.has_deformed(environment);
                if !static_draws && !deformed_draws {
                    continue;
                }
                if !environment_bound {
                    pass.set_bind_group(0, groups.frame.get(FrameGroup::World), &[]);
                    pass.set_bind_group(2, &scene_bind_groups[environment_group], &[]);
                    environment_bound = true;
                }
                scene_draws.set_pipeline(&mut pass, mesh.environment_prepass().expect(SCENE_PREPASS_READ));
                if static_draws {
                    scene_draws.draw_static(&mut pass, cut, format, environment, DrawSet::Surfaces);
                }
                if deformed_draws {
                    scene_draws.draw_deformed(&mut pass, cut, environment, DrawSet::Surfaces);
                }
            }
            // Foliage (M1 W6) through its own pipelines per coverage, on its family's layout
            // (the world's frame group, its scene group with the wind) and each draw's group 3:
            // displaced by this frame's wind, with velocity from the last drawn frame's, and its
            // alpha-tested cards cut out as the main pass cuts them.
            let mut foliage_bound = false;
            for format in PositionFormat::ALL {
                let Some(mesh) = pipelines.mesh(format) else { continue };
                for variant in SurfaceVariant::FOLIAGE {
                    if !scene_draws.has_static(format, variant) {
                        continue;
                    }
                    let pipeline = mesh.foliage_prepass(variant.coverage).expect(SCENE_PREPASS_READ);
                    if !foliage_bound {
                        pass.set_bind_group(0, groups.frame.get(FrameGroup::World), &[]);
                        pass.set_bind_group(2, &scene_bind_groups[foliage_group], &[]);
                        foliage_bound = true;
                    }
                    scene_draws.set_pipeline(&mut pass, pipeline);
                    let foliage = MeshPass::FoliagePrepass;
                    scene_draws.draw_static(&mut pass, foliage, format, variant, DrawSet::Surfaces);
                }
            }
            // The foliage field's plants (M6 G2a), displaced and cut out alike, on its own group 2, and its impostor
            // trees (M6 W28a), each card cut as the main pass cuts it, its atlas at group 3.
            let field_draws = field.view(FieldView::Prepass);
            if !field_draws.is_empty() {
                field_draws.record(&mut pass, Some(groups.frame.get(FrameGroup::World)), &scene_draws);
                foliage_bound = true;
            }
            if foliage_bound || environment_bound {
                pass.set_bind_group(0, characters, &[]);
                pass.set_bind_group(2, &scene_bind_groups[0], &[]);
            }
            // Then the outline hulls, after every surface as in the main pass and with the
            // same depths, writing their own velocity (M1 C4): temporal AA reprojects a line
            // by its own motion. The opaque variants share one pipeline per format, the
            // alpha-tested ones the masked one (M1 C7), which keeps the pixels their main pass
            // keeps.
            let set = DrawSet::Outlines;
            for format in PositionFormat::ALL {
                let Some(mesh) = pipelines.mesh(format) else { continue };
                for (pipeline, kind, variants) in mesh.outline_prepasses() {
                    if variants.iter().any(|&variant| scene_draws.has_static(format, variant)) {
                        scene_draws.set_pipeline(&mut pass, pipeline.expect(SCENE_PREPASS_READ));
                        for &variant in variants {
                            scene_draws.draw_static(&mut pass, kind, format, variant, set);
                        }
                    }
                }
            }
            if let Some(mesh) = pipelines.mesh(PositionFormat::Float32) {
                for (pipeline, kind, variants) in mesh.outline_prepasses() {
                    if variants.iter().any(|&variant| scene_draws.has_deformed(variant)) {
                        scene_draws.set_pipeline(&mut pass, pipeline.expect(SCENE_PREPASS_READ));
                        for &variant in variants {
                            scene_draws.draw_deformed(&mut pass, kind, variant, set);
                        }
                    }
                }
            }
            // Terrain last (M6 W13a), depth-tested as everything here: its own group 2 and index buffer, on the
            // world's frame group as in the main pass. Its shader reads no group 0, but its layout must have one:
            // after the surfaces' and outlines' layouts, which bind one, a gap there would leave D3D12 drawing on
            // their root arguments, the view's among them (docs/conventions.md, "A pipeline layout that leaves a
            // group out").
            if let Some(terrain) = prepass_terrain {
                pass.set_bind_group(0, groups.frame.get(FrameGroup::World), &[]);
                scene_draws.counter.add(&terrain.draw(&mut pass, &terrain.pipelines.prepass));
            }
            // Then the ice (M6 V6), last, on the world's frame group and the view alone, with its own buffers.
            if let Some((ice, pipeline)) = &prepass_ice {
                scene_draws.counter.add(&ice.draw(&mut pass, pipeline, groups.frame.get(FrameGroup::World)));
            }
        });
        // The character prepass where the scene prepass drew the characters (M6 F4): their depth and
        // IDs, from the colour its character section wrote, for the rim, the bangs' shadow, eyes
        // through hair, GTAO and temporal AA's responsive mask, as their own pass would have left them.
        if let Some(values) = shared_values.filter(|_| shared) {
            graph
                .add_pass(CHARACTER_PREPASS)
                .read(values)
                .write(targets.character_depth)
                .write(targets.character_ids)
                .record(move |ctx| {
                    let group = character_values_group.get_at(
                        device,
                        labels.then_some("character values"),
                        &layouts.character_depth,
                        &[ctx.view(values)],
                        &[crate::pipelines::CHARACTER_VALUES_BINDING],
                    );
                    let colors = [Some(targets.character_ids)];
                    let mut pass =
                        begin_prepass(ctx, CHARACTER_PREPASS, targets.character_depth, &colors, labels);
                    pass.set_pipeline(pipelines.character_depth().expect("built where the characters share"));
                    pass.set_bind_group(0, group, &[]);
                    pass.draw(0..3, 0..1);
                    counts.get(Counted::CharacterUnpack).add(&PassCounts::fullscreen());
                });
        } else {
            // As post's caches do: a frame that doesn't share lets the pool's `character values` go,
            // so the group doesn't keep it.
            *character_values_group = Default::default();
        }
        // The ambient pass (M1 W5), a side effect before the main pass, which reads what it
        // writes: with a probe grid, the sky's projection and the reflection cube's prefilter,
        // which read this frame's face, the grid's relight and the characters' ambient; with GTAO,
        // GTAO from the scene prepass, which its reads make run, without the characters the
        // character prepass marks.
        if let Some(pass) = ambient.pass {
            let inputs = GtaoInputs {
                depth: targets.depth,
                normals: targets.normals,
                outlines: targets.outlines,
                characters: targets.character_depth,
            };
            pass.add(graph, view_bind_group, inputs, labels);
        }
        // Screen-space reflections (M6 W10) on a frame where anything asks, before the main pass, whose surfaces
        // read them: from the scene prepass's targets, which its reads make run, and the water's rest depth, drawn
        // first, into the last resolved frame.
        let tracing = screen_reflections.as_deref_mut().filter(|_| tracing);
        // Froxel fog's composite stops at the same rest depth (M6 V14b), where it's drawn.
        let mut water_rest_depth = None;
        if let (Some(pass), Some(temporal), Some(velocity)) = (tracing, temporal_targets, targets.velocity) {
            // At the trace's size: the march reads one texel of it a traced pixel, and its neighbours there.
            let (width, height) = pass.size();
            let water = water_rest.map(|rest| {
                let depth = graph.create_texture(
                    crate::water::REST_PASS,
                    TransientDesc { width, height, ..prepass_target(crate::water::REST_DEPTH_FORMAT) },
                );
                graph.add_pass(crate::water::REST_PASS).write(depth).record(move |ctx| {
                    let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: labels.then_some(crate::water::REST_PASS),
                        color_attachments: &[],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: ctx.attachment_view(depth),
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Store,
                            }),
                            stencil_ops: None,
                        }),
                        timestamp_writes: ctx.timestamp_writes(),
                        occlusion_query_set: None,
                        multiview_mask: None,
                    });
                    pass.set_bind_group(1, view_bind_group, &[0]);
                    rest.draw(&mut pass);
                });
                depth
            });
            water_rest_depth = water;
            let inputs = TraceInputs {
                depth: targets.depth,
                normals: targets.normals,
                mask: targets.outlines,
                velocity,
                history: temporal.last(),
                water,
            };
            pass.add(graph, view_bind_group, inputs, labels);
        }

        // The characters mirrored in water (M6 W11), before the main pass, whose water reads them through group 0: a
        // side effect, since its target is persistent, drawing through the main pass's pipelines from the mirrored
        // view, its MSAA colour and depth in tile memory as the main pass's. A frame after one that mirrored that
        // mirrors nothing only clears it.
        if let Some(mirror) = mirror_frame {
            let mirror_attachment = |format| TransientDesc {
                width: mirror.size.0,
                height: mirror.size.1,
                format,
                sample_count: samples,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
            };
            let msaa = (mirror.draws && samples > 1).then(|| {
                graph.create_texture("planar reflection msaa color", mirror_attachment(SCENE_COLOR_FORMAT))
            });
            let mirror_depth = mirror
                .draws
                .then(|| graph.create_texture("planar reflection depth", mirror_attachment(depth_format)));
            let draws = MeshDraws { counter: counts.get(Counted::Mirror), walk: Walk::Mirror, ..mesh_draws };
            let mut pass =
                graph.add_pass(crate::planar_reflection::PASS).weight(pass_weight::CHARACTERS).side_effect();
            for texture in msaa.into_iter().chain(mirror_depth) {
                pass = pass.write(texture);
            }
            pass.record(move |ctx| {
                let (view, resolve_target, store) = match msaa {
                    Some(msaa) => (ctx.view(msaa), Some(mirror.target), wgpu::StoreOp::Discard),
                    None => (mirror.target, None, wgpu::StoreOp::Store),
                };
                let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: labels.then_some(crate::planar_reflection::PASS),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        // Opaque black where no character covers: the character pipelines write alpha 0 where
                        // one does (post's mask), so the read takes 1 − alpha as coverage.
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store },
                    })],
                    depth_stencil_attachment: mirror_depth.map(|depth| {
                        wgpu::RenderPassDepthStencilAttachment {
                            view: ctx.view(depth),
                            depth_ops: Some(wgpu::Operations {
                                load: wgpu::LoadOp::Clear(0.0),
                                store: wgpu::StoreOp::Discard,
                            }),
                            stencil_ops: tie_stencil_ops(depth_format, wgpu::StoreOp::Discard),
                        }
                    }),
                    timestamp_writes: ctx.timestamp_writes(),
                    ..Default::default()
                });
                if !mirror.draws {
                    return;
                }
                pass.set_bind_group(1, view_bind_group, &[mirror.view_offset]);
                pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                let pipeline = |format, variant, set| {
                    main_pass_pipeline(pipelines, format, variant, set, MainDepth::Own).map(DrawThrough::One)
                };
                let groups = MeshGroups { frame: mirror.frame_groups, scene: scene_bind_groups };
                draws.count_left_out();
                draw_main_pass(&mut pass, &pipeline, &draws, groups, None, None, |_| true);
            });
        }

        // Fog cards fade against the scene prepass's depth where the frame has it.
        let card_depth_fade = fog_cards.depth_fade();
        let (card_draws, card_groups) = fog_cards.split_for_record();
        let card_depth = (card_depth_fade && !card_draws.is_empty()).then_some(targets.depth);
        // The water reads the same depth for its thickness where its tier does (M6 W3b).
        let water_depth = (water.reads_depth() && water.draws()).then_some(targets.depth);
        // The dive's caustics (M6 H4) draw last in the main pass, in whichever of its render passes is current, the
        // scene prepass's depth and normals sampled (M6 H4b): the scene's colour stays on the GPU's tiles, where a
        // pass of their own loaded and stored all of it. Under MSAA, whose second render pass would draw over the
        // resolved colour, they keep their own.
        let dive = water.dive_draw();
        let (dive_in_main, dive_alone) = match dive {
            Some(dive) if msaa_color.is_none() => (Some(dive), None),
            dive => (None, dive),
        };
        let mut dive_group = Some(water_dive_group);
        let dive_main_group = if dive_in_main.is_some() { dive_group.take() } else { None };
        let mut main = graph
            .add_pass(MAIN_PASS)
            .weight(pass_weight::SCENE)
            .read(targets.character_depth)
            .read(targets.character_ids)
            .write(scene_color);
        // Its own depth, or the scene prepass's, which it reads: it loads that read-only and nothing in it
        // writes depth (M5 D10); only the stencil's tie bit, which it clears (M6 F5).
        main = match depth {
            Some(depth) => main.write(depth),
            None => main.read(targets.depth),
        };
        if let Some(msaa_color) = msaa_color {
            main = main.write(msaa_color);
        }
        if let Some(refraction) = refraction {
            main = main.write(refraction);
        }
        if let Some(sampled) = card_depth.or(water_depth).filter(|_| depth.is_some()) {
            main = main.read(sampled);
        }
        if dive_in_main.is_some() {
            main = main.read(targets.normals);
            if depth.is_some() {
                main = main.read(targets.depth);
            }
        }
        main.record(move |ctx| {
            // The dive's group of the scene prepass's depth and normals (M6 H4b), made before the pass begins as the
            // cards' is.
            let dive_reads = dive_in_main.as_ref().zip(dive_main_group).map(|(dive, group)| {
                let reads = group.get_at(
                    device,
                    labels.then_some(crate::water::DIVE_PASS),
                    &dive.layout,
                    &[ctx.view(targets.depth), ctx.view(targets.normals)],
                    &crate::water::DIVE_BINDINGS,
                );
                (dive, reads)
            });
            // Fog cards' scene group, with the depth they fade against where they read the
            // prepass's: made before the pass begins, since the depth's view borrows the context.
            let card_family = SurfaceVariant::FOG_CARD.shading.scene_group();
            let card_group = match card_depth {
                Some(card_depth) => {
                    let (instances, materials) = &card_buffers;
                    let layout = &layouts.scene[card_family];
                    card_groups.get(device, layout, instances, materials, ctx.view(card_depth))
                }
                None => &scene_bind_groups[card_family],
            };
            let (view, resolve_target, store) = match msaa_color {
                Some(msaa_color) => {
                    (ctx.view(msaa_color), Some(ctx.view(scene_color)), wgpu::StoreOp::Discard)
                }
                None => (ctx.view(scene_color), None, wgpu::StoreOp::Store),
            };
            // Where the cards sample the depth whose tie bit this pass writes (M6 F5), they draw in a render pass
            // of their own after it, which loads the frame and holds the depth and stencil read-only: wgpu can't
            // sample a texture while a pass writes any aspect of it. The two are timed as one, the start's
            // timestamp on the first and the end's on the second.
            let cards_apart = card_depth.is_some() && depth.is_none() && !card_draws.is_empty();
            // So does the water where it samples that depth, and the cards then follow it there, over it. And where it
            // refracts (M6 W4), it draws there over the copy of the scene's colour taken between the two, the scene
            // prepass's depth held read-only as its test.
            let refraction_copy = refraction.and_then(|_| water.refraction_copy(ctx.view(scene_color)));
            let (water_draw, ice_draw) = water.split_for_record(
                water_depth.map(|depth| ctx.view(depth)),
                refraction.filter(|_| refraction_copy.is_some()).map(|refraction| ctx.view(refraction)),
                material_records,
            );
            let water_apart = water_draw.is_some()
                && water_depth.is_some()
                && (depth.is_none() || refraction_copy.is_some());
            // And the dive's caustics where the first render pass attaches the scene prepass's depth, writing its
            // stencil (M6 H4b): with the main pass's own depth they sample the prepass's in the first, and split
            // nothing.
            let apart = cards_apart || water_apart || (dive_reads.is_some() && depth.is_none());
            let timestamps = ctx.timestamp_writes().map(|writes| match apart {
                true => {
                    let end = wgpu::RenderPassTimestampWrites {
                        beginning_of_pass_write_index: None,
                        ..writes.clone()
                    };
                    (wgpu::RenderPassTimestampWrites { end_of_pass_write_index: None, ..writes }, Some(end))
                }
                false => (writes, None),
            });
            let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: labels.then_some(MAIN_PASS),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view,
                    depth_slice: None,
                    resolve_target,
                    // The sky covers every pixel left uncovered; clearing is still the cheapest
                    // load on tilers.
                    ops: wgpu::Operations { load: wgpu::LoadOp::Clear(wgpu::Color::BLACK), store },
                })],
                depth_stencil_attachment: Some(match depth {
                    Some(depth) => wgpu::RenderPassDepthStencilAttachment {
                        view: ctx.view(depth),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: depth_store,
                        }),
                        stencil_ops: tie_stencil_ops(depth_format, depth_store),
                    },
                    // The scene prepass's depth, read-only, as it wrote it, and the tie bit cleared: stored, as
                    // a read-only depth is, so the two aspects store alike.
                    None => wgpu::RenderPassDepthStencilAttachment {
                        view: ctx.attachment_view(targets.depth),
                        depth_ops: None,
                        stencil_ops: tie_stencil_ops(depth_format, wgpu::StoreOp::Store),
                    },
                }),
                timestamp_writes: timestamps.as_ref().map(|(begin, _)| begin.clone()),
                ..Default::default()
            });
            bind(&mut pass);
            view_draws.count_left_out();
            let pipeline = |format, variant, set| {
                main_pass_pipeline(pipelines, format, variant, set, main_depth).map(DrawThrough::One)
            };
            // Fog cards' scene group holds the depth they fade against.
            let cards = (card_group, card_draws);
            let sky = |pass: &mut wgpu::RenderPass<'_>| {
                sky_draw.draw(pass);
                view_draws.counter.add(&PassCounts::fullscreen());
            };
            // Terrain on the main pass's own depth after the opaque characters and before the opaque world's meshes
            // (M6 W22d), so that its depth rejects every fragment of theirs it hides (rocks sunk in it, the far land
            // behind its hills, buildings behind a rise) before they shade; under `MainDepth::FromPrepass` after them
            // (M6 W13a), the scene prepass's order, which its stencil keeps the ties in (M6 F5). Then the foliage
            // field's plants (M6 G2a) after the opaque and alpha-tested surfaces, the world's frame group bound, then
            // the footprints' stamps (M6 V7) and the ground decals over all of them, under outlines and everything
            // after (M5 L7). Terrain binds its own index buffer, and the mesh pool's is bound again after it; the
            // field and the decals bind their own groups 0 and 2, and what follows binds its own again. Frozen
            // bodies' ice (M6 V6) after the opaque and alpha-tested surfaces, opaque, binding its own groups 0, 2 and
            // 3, vertex and index buffers, the mesh pool's index buffer bound again after it.
            let counter = &view_draws.counter;
            let terrain = terrain.as_deref().filter(|_| terrain_drawn);
            let field_draws = field.view(FieldView::Main(main_depth));
            let world = groups.frame.get(FrameGroup::World);
            let ice = ice_draw.as_ref().zip(ice_built.as_ref().map(|(built, _)| built));
            let ice_scene = &scene_bind_groups[Shading::Environment.scene_group()];
            let ground = terrain.map(|terrain| {
                move |pass: &mut wgpu::RenderPass<'_>| {
                    pass.set_bind_group(0, world, &[]);
                    // Its `Equal` twin where the main pass tests against the prepass's depth (M6 F5), which
                    // terrain's prepass drew.
                    // And its covered ones on a frame whose weather its ground takes (M6 V5, W24), its lit ones on a
                    // frame with a quarter a light reaches (M6 W13d).
                    let equal = main_depth == MainDepth::FromPrepass;
                    let pipelines = terrain.pipelines.drawn(terrain_covered, terrain_lit, equal);
                    counter.add(&terrain.draw(pass, pipelines));
                    pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                }
            });
            let ground = ground.as_ref().map(|draw| draw as &dyn Fn(&mut wgpu::RenderPass<'_>));
            let (ground_first, ground_after) = match main_depth {
                MainDepth::Own => (ground, None),
                MainDepth::FromPrepass => (None, ground),
            };
            let after_surfaces = (ground_after.is_some()
                || ice.is_some()
                || vfx_decals.is_some()
                || vfx_stamps.is_some()
                || !field_draws.is_empty())
            .then_some(move |pass: &mut wgpu::RenderPass<'_>| {
                if let Some(ground) = ground_after {
                    ground(pass);
                }
                if let Some((ice, built)) = ice {
                    // Its `Equal` twin where the main pass tests against the prepass's depth, which the ice's
                    // prepass draw wrote (M6 F5).
                    let pipeline = built.drawn(main_depth == MainDepth::FromPrepass);
                    counter.add(&ice.draw(pass, pipeline, (world, ice_scene)));
                    pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                }
                field_draws.record(pass, Some(world), &view_draws);
                if let Some(stamps) = vfx_stamps {
                    counter.add(&stamps.draw(pass, world));
                }
                if let Some(decals) = vfx_decals {
                    counter.add(&decals.draw(pass, world));
                }
            });
            let decals = after_surfaces.as_ref().map(|draw| draw as &dyn Fn(&mut wgpu::RenderPass<'_>));
            // The water binds its own groups 0, 2 and 3 and index buffer, then the view's again.
            let water = water_draw.as_ref().map(|draw| {
                move |pass: &mut wgpu::RenderPass<'_>| {
                    counter.add(&draw.draw(pass, world));
                    bind(pass);
                }
            });
            let water = water.as_ref().map(|draw| draw as &dyn Fn(&mut wgpu::RenderPass<'_>));
            draw_main_pass_with_decals(
                &mut pass,
                &pipeline,
                &view_draws,
                groups,
                Some(&sky),
                MainPassWorld { ground: ground_first, decals },
                MainPassLast { water: water.filter(|_| !apart), cards: (!apart).then_some(cards) },
                |_| true,
            );
            if apart {
                drop(pass);
                view_draws.counter.add(&PassCounts { split_render_passes: 1, ..PassCounts::default() });
                if let Some((copy, refraction)) = refraction_copy.as_ref().zip(refraction) {
                    let mut copy_pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: labels.then_some("water refraction copy"),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: ctx.view(refraction),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })],
                        ..Default::default()
                    });
                    view_draws.counter.add(&copy.draw(&mut copy_pass));
                }
                pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: labels.then_some("main pass fog cards"),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: ctx.view(scene_color),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: ctx.attachment_view(targets.depth),
                        depth_ops: None,
                        stencil_ops: None,
                    }),
                    timestamp_writes: timestamps.and_then(|(_, end)| end),
                    ..Default::default()
                });
                bind(&mut pass);
                if let Some(water) = water {
                    water(&mut pass);
                }
                draw_cards(&mut pass, &pipeline, &view_draws, groups, &mut Bound::default(), cards);
            }
            // Effects after everything: their mask, and without temporal AA their light.
            if let Some(vfx_main) = &vfx_main {
                let drawn = vfx_main.draw(&mut pass, groups.frame.get(FrameGroup::World));
                view_draws.counter.add(&drawn);
            }
            // And falling weather over them (M6 W6), without temporal AA.
            if let Some(draw) = falls_in_main {
                let drawn = draw.draw_main(&mut pass, groups.frame.get(FrameGroup::World), &fall_inputs);
                view_draws.counter.add(&drawn);
            }
            // And light beams over all of it (M6 V10), without temporal AA.
            if let Some(draw) = beams_in_main {
                let drawn = draw.draw_main(&mut pass, groups.frame.get(FrameGroup::World));
                view_draws.counter.add(&drawn);
            }
            // Last, the dive's caustics (M6 H4b), multiplying all of it under the water's surface, in the render pass
            // that is current: as their own pass after this one drew them, on the same colour.
            if let Some((dive, reads)) = dive_reads {
                bind(&mut pass);
                let world = groups.frame.get(FrameGroup::World);
                view_draws.counter.add(&dive.draw(&mut pass, world, reads));
            }
        });
        // The dive's caustics in a pass of their own under MSAA (M6 H4): a triangle multiplying what's drawn under
        // the water's surface, before the resolve, its points from the scene prepass's depth and normals, which it
        // holds read-only as the main pass's second render pass does, so one pipeline draws in either.
        if let Some((dive, water_dive_group)) = dive_alone.zip(dive_group.take()) {
            graph
                .add_pass(crate::water::DIVE_PASS)
                .read(targets.depth)
                .read(targets.normals)
                .read(scene_color)
                .write(scene_color)
                .record(move |ctx| {
                    let reads = water_dive_group.get_at(
                        device,
                        labels.then_some(crate::water::DIVE_PASS),
                        &dive.layout,
                        &[ctx.view(targets.depth), ctx.view(targets.normals)],
                        &crate::water::DIVE_BINDINGS,
                    );
                    let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label: labels.then_some(crate::water::DIVE_PASS),
                        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                            view: ctx.view(scene_color),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations { load: wgpu::LoadOp::Load, store: wgpu::StoreOp::Store },
                        })],
                        depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                            view: ctx.attachment_view(targets.depth),
                            depth_ops: None,
                            stencil_ops: None,
                        }),
                        timestamp_writes: ctx.timestamp_writes(),
                        ..Default::default()
                    });
                    bind(&mut pass);
                    let world = groups.frame.get(FrameGroup::World);
                    view_draws.counter.add(&dive.draw(&mut pass, world, reads));
                });
        } else if let Some(water_dive_group) = dive_group.take() {
            // As the character values' group: a frame that doesn't dive lets the pool's targets go.
            *water_dive_group = Default::default();
        }
        // The unseen draws' pass (M6 J7), over the depth the main pass finished with: its own, or the scene
        // prepass's it tested `Equal` against.
        if let Some(counter) = unseen {
            let groups = (view_bind_group, &scene_bind_groups[0]);
            counter.add_pass(graph, view_draws, groups, depth.unwrap_or(targets.depth), labels);
        }

        // The insets that draw this frame (M3 U6), each through its own character prepass and main pass
        // into a scene of its own, which post resolves into its picture. Their instances stand in
        // their own view, so `stand` picks them alone, and every world pass above skipped them.
        let mut inset_pictures: [Option<TextureId>; MAX_INSETS] = [None; MAX_INSETS];
        for (picture, shown) in inset_pictures.iter_mut().zip(&inset_shown) {
            *picture = shown.map(|shown| graph.import_texture("inset picture", shown.picture));
        }
        let mut inset_resolves: [Option<InsetResolve<'f>>; MAX_INSETS] = std::array::from_fn(|_| None);
        let inset_passes = inset_resolves.iter_mut().zip(inset_draws).zip(inset_pictures).enumerate();
        for (index, ((resolve, draw), picture)) in inset_passes {
            let (Some(draw), Some(picture)) = (draw, picture) else { continue };
            let InsetDraw {
                stand,
                view_offset,
                frame_groups,
                character_prepass,
                post,
                scene_size,
                backdrop,
                soft_backdrop,
            } = draw;
            let (character_depth, character_ids) = character_prepass.import(graph);
            let inset_attachment = |format| TransientDesc {
                width: scene_size.0,
                height: scene_size.1,
                format,
                sample_count: samples,
                usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TRANSIENT_ATTACHMENT,
            };
            let inset_color = graph.create_texture(
                "inset scene color",
                TransientDesc {
                    sample_count: 1,
                    usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
                    ..inset_attachment(SCENE_COLOR_FORMAT)
                },
            );
            let inset_msaa = (samples > 1)
                .then(|| graph.create_texture("inset msaa color", inset_attachment(SCENE_COLOR_FORMAT)));
            let inset_depth = graph.create_texture("inset depth", inset_attachment(depth_format));
            let counter = counts.get(Counted::Inset(index));
            let draws = MeshDraws { stand, counter, walk: Walk::InsetCharacters(index), ..mesh_draws };
            let main_draws = MeshDraws { walk: Walk::InsetMain(index), ..draws };
            graph
                .add_pass(INSET_CHARACTER_PASS)
                .weight(pass_weight::CHARACTERS)
                .write(character_depth)
                .write(character_ids)
                .record(move |ctx| {
                    let colors = [Some(character_ids)];
                    let mut pass = begin_prepass(ctx, INSET_CHARACTER_PASS, character_depth, &colors, labels);
                    pass.set_bind_group(1, view_bind_group, &[view_offset]);
                    pass.set_bind_group(2, &scene_bind_groups[0], &[]);
                    pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                    draw_character_prepass(&mut pass, pipelines, &draws, MeshPipelines::character_prepasses);
                });
            let mut inset_main = graph
                .add_pass(INSET_MAIN_PASS)
                .weight(pass_weight::CHARACTERS)
                .read(character_depth)
                .read(character_ids)
                .write(inset_color)
                .write(inset_depth);
            if let Some(msaa) = inset_msaa {
                inset_main = inset_main.write(msaa);
            }
            inset_main.record(move |ctx| {
                let (view, resolve_target, store) = match inset_msaa {
                    Some(msaa) => (ctx.view(msaa), Some(ctx.view(inset_color)), wgpu::StoreOp::Discard),
                    None => (ctx.view(inset_color), None, wgpu::StoreOp::Store),
                };
                let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: labels.then_some(INSET_MAIN_PASS),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view,
                        depth_slice: None,
                        resolve_target,
                        // No sky: the backdrop fills what no character covers.
                        ops: wgpu::Operations { load: wgpu::LoadOp::Clear(backdrop), store },
                    })],
                    depth_stencil_attachment: Some(wgpu::RenderPassDepthStencilAttachment {
                        view: ctx.view(inset_depth),
                        depth_ops: Some(wgpu::Operations {
                            load: wgpu::LoadOp::Clear(0.0),
                            store: wgpu::StoreOp::Discard,
                        }),
                        stencil_ops: tie_stencil_ops(depth_format, wgpu::StoreOp::Discard),
                    }),
                    timestamp_writes: ctx.timestamp_writes(),
                    ..Default::default()
                });
                pass.set_bind_group(1, view_bind_group, &[view_offset]);
                pass.set_index_buffer(meshes.index_buffer().slice(..), wgpu::IndexFormat::Uint32);
                let pipeline = |format, variant, set| {
                    main_pass_pipeline(pipelines, format, variant, set, MainDepth::Own).map(DrawThrough::One)
                };
                let groups = MeshGroups { frame: frame_groups, scene: scene_bind_groups };
                main_draws.count_left_out();
                draw_main_pass(&mut pass, &pipeline, &main_draws, groups, None, None, |_| true);
            });
            *resolve = Some(InsetResolve { post, scene: inset_color, picture, soft_backdrop });
        }

        // Temporal AA resolves the HDR scene into the target's size before bloom and grading. Where effects draw
        // over the resolve itself (they do, without depth of field), it writes the display frame beside the
        // history for them (M6 F6), which post reads in the history's place.
        let resolved = match (temporal, temporal_targets) {
            (Some((textures, passes)), Some(temporal_targets)) => {
                let inputs = TemporalInputs {
                    color: scene_color,
                    depth: targets.depth,
                    velocity: targets.velocity.expect("written under temporal AA"),
                    characters: targets.character_depth,
                    outlines: targets.outlines,
                };
                // MetalFX's output is no history (M6 W17a): effects draw over it as over a display frame.
                let frame = match targets.responsive {
                    _ if passes.is_external() => ResolveFrame::Inline,
                    Some(mask) => ResolveFrame::Masked(mask),
                    None if draws_after_resolve && !post.focuses() => {
                        let size = graph.size(temporal_targets.output);
                        ResolveFrame::Display(graph.create_texture("display", temporal::display_desc(size)))
                    }
                    None => ResolveFrame::Inline,
                };
                let slot = textures.write_slot();
                let counter = counts.get(Counted::Temporal);
                passes.record(graph, inputs, temporal_targets, frame, slot, labels, counter);
                match frame {
                    ResolveFrame::Display(display) => display,
                    _ => temporal_targets.output,
                }
            }
            _ => scene_color,
        };
        // Under temporal AA effects draw after the resolve, so the history never holds them (see the `vfx`
        // module): over the display frame, or over depth of field's composite, a frame nothing else reads, either
        // loaded, so no frame is copied (M6 F6); with the measurement arm's separate outputs, over a copy of what
        // post would have read, as before F6. Post hands them its input after depth of field's passes (M5 L8),
        // so an effect is drawn over the blurred frame and is never blurred itself: a slash across a sharp
        // subject's edge isn't half sharp and half soft.
        let history = temporal_targets.and_then(|targets| targets.history());
        let effects = move |graph: &mut FrameGraph<'f>, input: TextureId| {
            if !draws_after_resolve {
                return input;
            }
            // The measurement arm copies the frame first, in a pass of its own, whatever draws after it: so a
            // frame that draws here without effects has a filled frame in both arms.
            let frame = if separate_outputs {
                let copy = graph.create_texture("vfx color", vfx::composed_desc(graph.size(input)));
                graph.add_pass(vfx::COPY_PASS).read(input).write(copy).record(move |ctx| {
                    let (from, to) = (ctx.texture(input), ctx.texture(copy));
                    ctx.encoder.copy_texture_to_texture(
                        from.as_image_copy(),
                        to.as_image_copy(),
                        from.size(),
                    );
                });
                copy
            } else {
                input
            };
            // What draws here is never in the history: the display frame or the focus composite stands in for
            // it, or the arm's copy does (in the arm, `input` is the history itself without depth of field).
            debug_assert_ne!(Some(frame), history, "a pass after the resolve would draw into the history");
            // Froxel fog's composite (M6 V14a) under everything else that draws here: it lights the air in front of
            // the opaque surfaces, which the effects, the rain (M6 W6) and the beams (M6 V10) draw over, in that
            // order, in one render pass (M6 Y5c, `after_resolve`).
            let draws = after_resolve::Draws {
                composite: froxels.map(|draw| after_resolve::Composite {
                    draw,
                    characters: targets.character_depth,
                    water: water_rest_depth,
                }),
                effects: vfx_after,
                precipitation: falls_after.map(|draw| after_resolve::Precipitation {
                    draw,
                    inputs: fall_inputs,
                    lookup: froxels.and_then(FroxelDraw::lookup),
                }),
                beams: beams_after,
            };
            let pass = AfterResolveTargets { frame, depth: targets.depth };
            let groups = (frame_bind_groups.get(FrameGroup::World), view_bind_group);
            draws.add(graph, after_resolve_passes, pass, groups, (counts.get(Counted::Temporal), labels));
            frame
        };
        // Depth of field reads the scene prepass's depth, which temporal AA keeps (`DepthOfFieldSettings`).
        let depth = temporal_targets.map(|_| targets.depth);
        // Effects' bends (M5 L6): their offsets, which post's fused pass reads the frame through, drawn where
        // the frame has one; over temporal AA's frame against the scene prepass's depth.
        let distortion = vfx_distortion.map(|draw| {
            let offsets = graph.create_texture(distortion::PASS, draw.desc());
            let depth = depth.filter(|_| draw.reads_depth());
            let mut pass = graph.add_pass(distortion::PASS);
            if let Some(depth) = depth {
                pass = pass.read(depth);
            }
            pass.write(offsets).record(move |ctx| {
                let drawn = draw.record(ctx, device, offsets, depth, labels);
                counts.get(Counted::Post).add(&drawn);
            });
            offsets
        });
        // Light shafts (M5 L13) read the scene prepass's depth, so a frame that draws them runs it (M6 F3): on the
        // desktops temporal AA runs it anyway, and on Mobile-High they are its one reader.
        let shaft_depth = shafts.then_some(targets.depth);
        // A hold's first frame (M6 F7): post writes the held picture, which the interface's pass puts back.
        let held = hold
            .picture()
            .filter(|_| takes)
            .map(|(view, group)| UiHeld { group, texture: graph.import_texture("held frame", view) });
        let post_target = held.map_or(target, |held| held.texture);
        let inputs =
            PostInputs { input: resolved, scene_color, depth, target: post_target, distortion, shaft_depth };
        let (insets, counter) = (inset_resolves.into_iter().flatten(), counts.get(Counted::Post));
        // The interface, over the frame and any debug view (M2 I2); then debug draws, over all of it; the
        // overlay draws over them.
        let mut pictures: [Option<UiPicture<'f>>; MAX_INSETS] = [None; MAX_INSETS];
        for ((picture, shown), texture) in pictures.iter_mut().zip(inset_shown).zip(inset_pictures) {
            *picture = shown.zip(texture).and_then(|(shown, texture)| {
                Some(UiPicture { inset: shown.inset, group: shown.group?, texture })
            });
        }
        let overlays = Overlays::new(
            ui.overlay(output, pictures, Some(counts.get(Counted::Ui)), held),
            debug_draw.map(|draw| draw.overlay(targets.depth, labels, counts.get(Counted::Debug))),
        );
        // On a frame that upscales they draw in the sharpen's pass (M6 F1, the `overlays` module), unless a debug
        // view draws between post and them, or the measurement switch keeps them apart to time them.
        let (to_post, after_views) = match debug_view {
            None if fold_overlays => (overlays, None),
            _ => (None, overlays),
        };
        let upscale_counter = counts.get(Counted::Upscale);
        let (upscale_input, unfolded) =
            post.record(graph, inputs, effects, insets, to_post, labels, counter, upscale_counter);
        if let Some(counter) = measure {
            let read = (scene_color, targets.character_ids);
            counter.add_passes(graph, device, read, upscale_input, output, labels);
        }
        // The debug view over the finished frame (M1 F5).
        if let Some(views) = debug_view {
            let frame = DebugFrame {
                target,
                size,
                prepass: targets,
                draws: MeshDraws { counter: counts.get(Counted::Debug), runs: false, ..view_draws },
                groups,
                index_buffer: meshes.index_buffer(),
                index_end: meshes.index_end(),
                cards: card_draws,
                labels,
                main_depth,
                terrain: terrain.as_deref().filter(|_| terrain_drawn),
                materials: material_records,
            };
            views.record(graph, frame);
        }
        // What didn't draw in post's last pass: in passes of their own.
        if let Some(overlays) = unfolded.or(after_views) {
            overlays.record(graph, target);
        }
        // The colour-vision view over all of it (M4 A5).
        if let Some(vision) = color_vision_draw {
            vision.record(graph, target, shown, labels, counts.get(Counted::Post));
        }
        Some(targets)
    }

    /// Whether the frame just prepared draws the world to an output of `output`'s size, rather than the interface
    /// alone: over the held picture ([`FramePacket::hold_scene`]), or with no view at all. What
    /// [`Quality::follow_world`](crate::quality::Quality::follow_world) asks, since such a frame's time says
    /// nothing of the world's. Between [`Self::prepare`] and [`Self::record`].
    #[must_use]
    pub fn draws_world(&self, output: (u32, u32)) -> bool {
        self.prepared.is_some() && !self.hold.holds(output)
    }

    /// Whether `packet` could hold with nothing of the world prepared (M6 F7): it asks, the arm is on, the
    /// interface can put the picture back, and nothing that needs the world shows: no inset (whether one redraws
    /// is the world's preparation's to say), debug view, debug lines or colour-vision view.
    fn holds_without_world(&self, packet: &FramePacket) -> bool {
        packet.hold_scene
            && self.settings.hold_scene
            && !self.device_lost
            && self.ui.holds()
            && packet.insets.is_empty()
            // The first frame without insets must still retire the pictures the last one showed.
            && !self.insets.any()
            && packet.debug.lines.is_empty()
            && self.debug_view == DebugView::Off
            && self.color_vision.dichromacy().is_none()
    }

    /// Whether `packet`, its instance deltas just applied, says something of the world that no later packet says
    /// again (M6 Z3): an instance added, moved, given another mesh or removed, or a mesh replaced under one, which
    /// skinning, the light lists and the views' culling follow from this packet's lists; a pose; or a camera cut.
    /// A move alone is in neither `freed` nor `meshed`, and the per-object light lists (`ObjectLists::update`) are
    /// chosen again only for this packet's `changed` instances, so a move held unprepared would keep its old list:
    /// `what_packets_say_once_under_a_hold_is_drawn_after_it`'s move into the lamp's reach fails without the clause.
    /// What it says whole every frame (its lights, characters, effects and the rest) isn't asked: the next frame
    /// that draws says it again. A paused world sends none of these, so its still frames prepare nothing.
    fn says_once(&self, packet: &FramePacket) -> bool {
        let slots = self.scene.slots();
        !packet.instances.changed.is_empty()
            || !slots.freed().is_empty()
            || !slots.meshed().is_empty()
            || !packet.skinned.is_empty()
            || packet.main_view().is_some_and(|view| view.cut)
    }

    /// A held frame's preparation (M6 F7, [`Self::prepare`]): the interface's alone. Nothing of the world is
    /// culled, packed, shadowed, lit or uploaded, and nothing is prepared for [`Self::record`] to draw. What was
    /// freed still goes back to the device, and textures still rise, as under any frame (M6 Z3).
    fn prepare_held(&mut self, queue: &wgpu::Queue, packet: &FramePacket) {
        profiling::scope!("Renderer::prepare_held");
        self.settle_freed();
        self.stats.mip_streaming = self.mip_streaming.take_stats();
        self.prepared = None;
        self.checked_build(|renderer| renderer.ui.prepare_pipeline(&packet.ui, &renderer.shaders));
        self.ui.prepare(queue, &packet.ui);
        self.stats.ui = self.ui.stats();
        self.hold.follow_unprepared();
        self.stats.hold = self.hold.stats();
        // Nothing of the world's is prepared, so no build is this frame's (M6 J6b).
        self.scene.keep_draws();
        self.stats.draw_records_written = 0;
    }

    /// A held frame's passes (M6 F7, [`Self::record`]): the interface's uploads, then its pass over the held
    /// picture, with the insets' pictures it shows. Nothing of the world's is recorded, and the frame doesn't
    /// count as one that ran. On a target of another size than the picture, which no one said before `prepare`
    /// ([`Self::set_target_size`]), the interface draws over black instead ([`HELD_CLEAR_PASS`]), once: the next
    /// frame prepares the world and takes the picture again.
    fn record_held<'f>(
        &'f mut self,
        graph: &mut FrameGraph<'f>,
        target: TextureId,
        output: (u32, u32),
    ) -> Option<PrepassTargets> {
        profiling::scope!("Renderer::record_held");
        // The sky cube's faces and the grid's relight due under the hold are drawn at once on the next frame that
        // records the world (M6 line 51).
        self.sky.follow_hold();
        self.ambient.follow_hold();
        let holds = self.hold.holds(output);
        if holds {
            self.hold.held();
        }
        self.stats.hold = self.hold.stats();
        graph.mark_held();
        let first = graph.passes();
        let Self {
            ref ui,
            ref hold,
            ref mut insets,
            ref mut uploads,
            ref counts,
            ref mut stats,
            first_inset_view,
            view_stride,
            labels,
            ..
        } = *self;
        // No inset draws on a held frame (`prepare`): those it shows hold their pictures.
        let shown = insets.split_for_record(first_inset_view, view_stride).shown;
        let mut pictures: [Option<UiPicture<'f>>; MAX_INSETS] = [None; MAX_INSETS];
        for (picture, shown) in pictures.iter_mut().zip(shown) {
            *picture = shown.and_then(|shown| {
                let group = shown.group?;
                Some(UiPicture {
                    inset: shown.inset,
                    group,
                    texture: graph.import_texture("inset picture", shown.picture),
                })
            });
        }
        let ui_upload = ui.uploads();
        graph.add_pass(HELD_UPLOADS_PASS).side_effect().weight(pass_weight::MAP).record(move |ctx| {
            if let Some(ui_upload) = &ui_upload {
                ui_upload.write(uploads, ctx.encoder);
            }
            uploads.finish_and_recall_on_submit(ctx.encoder);
        });
        let held = holds.then(|| {
            let (view, group) = hold.picture().expect("a held frame has its picture");
            UiHeld { group, texture: graph.import_texture("held frame", view) }
        });
        if held.is_none() {
            graph.add_pass(HELD_CLEAR_PASS).write(target).record(move |ctx| {
                ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                    label: labels.then_some(HELD_CLEAR_PASS),
                    color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                        view: ctx.view(target),
                        depth_slice: None,
                        resolve_target: None,
                        ops: wgpu::Operations {
                            load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                            store: wgpu::StoreOp::Store,
                        },
                    })],
                    timestamp_writes: ctx.timestamp_writes(),
                    ..Default::default()
                });
            });
        }
        let overlay = ui.overlay(output, pictures, Some(counts.get(Counted::Ui)), held);
        match overlay {
            Some(overlay) => overlay.record(graph, target),
            None => debug_assert!(!holds, "the held frame's pipeline is built"),
        }
        stats.hold.passes = u32::try_from(graph.passes() - first).unwrap_or(u32::MAX);
        None
    }

    /// Builds what every renderer starts with and its making left for a load's constants (M6 Z1c): the opaque anime
    /// character's main-pass pipelines, the plainest sky's and, on a tier that casts the storm deck's shadow, the
    /// face pass's. The first warm-up builds them with the constants its load declares; this, at the first upload or
    /// frame of a renderer given none, as the part of its making they are: prewarmed, not first uses. A renderer given
    /// a warm-up takes no upload before [`Self::is_warm`] of it, or that upload builds them here on its own thread and
    /// the warm-up builds them again (found by T10's thumbnails' test).
    pub(super) fn start(&mut self) {
        if !self.pipelines.owes_start() && !self.sky.owes_start() && !self.shadows.owes_start() {
            return;
        }
        profiling::scope!("Renderer::start");
        let _warming = (!sapphire_jobs::on_warm_up_thread()).then(|| self.pipeline_builds.warming());
        self.checked_build(|renderer| {
            let on = BuildOn::sources(renderer.edited_shaders);
            renderer.pipelines.prepare_format(&renderer.device, PositionFormat::Unorm16, on);
            renderer.sky.start(on);
            renderer.shadows.start(&renderer.device, &renderer.shaders);
        });
    }

    /// Builds what submeshes with `keys`, all in `format`, draw through and isn't built: the one way from a
    /// key to its pipelines, for an upload and a prewarm alike, so they can't disagree.
    fn prepare_keys(&mut self, format: PositionFormat, keys: &[PipelineKey]) {
        self.start();
        let on = BuildOn::sources(self.edited_shaders);
        self.pipelines.prepare_format(&self.device, format, on);
        self.shadows.prepare_format(&self.device, format, &self.shaders);
        let draws: Vec<Drawn> = keys.iter().copied().filter_map(Drawn::of_key).collect();
        self.pipelines.prepare_draws(&self.device, format, &draws, on);
        // What a reflective material's frames prefilter the reflection cube with (M3 K1).
        if keys.iter().any(|key| key.reflection) {
            self.ambient.build_reflection_pipelines(&self.shaders);
        }
    }

    /// Tells screen-space reflections' pass, where the renderer traces (M6 W10), the slots of the instances the draw
    /// list draws with a character material that asks for the trace (`MaterialRecord::traced`): a frame traces for
    /// them where the main view draws one.
    pub(super) fn find_metals(&mut self) {
        let Some(pass) = self.screen_reflections.as_deref_mut() else { return };
        let (list, materials) = (self.scene.draw_list(), &self.materials);
        pass.refill_metals(|metals| {
            character_draws(list, materials, |record, slot| {
                if record.traced {
                    metals.push(slot);
                }
                true
            });
        });
    }

    /// Builds the pipelines the rebuilt draw list needs that no upload has (M1 C7): a fading
    /// character's opaque draws move to alpha-tested variants, with their outlines, eyes through
    /// hair and the prepasses' masked pipelines; and a reflective character material's draws
    /// make the ambient pass prefilter the reflection cube, building its pipelines the first time.
    /// Building here, on the calling thread, can hitch once, as a material edit into a new
    /// variant does.
    fn prepare_drawn_pipelines(&mut self) {
        let list = self.scene.draw_list();
        let materials = &self.materials;
        let reflects =
            |material: MaterialHandle| materials.record(material).is_some_and(|record| record.reflects);
        // After a patch (M6 J6b) only its fresh records can start the list reflecting, and only
        // records it took out stop it, so the whole list is walked only then.
        let (fresh, took) = list.patched_characters();
        let patched = self.scene.last_build().0 == crate::DrawListChange::Patched;
        let walk_reflective = !patched || (took && self.ambient.reflective());
        let mut reflective = !walk_reflective
            && (self.ambient.reflective() || fresh.iter().any(|&material| reflects(material)));
        // The instances whose character materials ask for a traced reflection (M6 W10), on a renderer that traces:
        // a frame traces for them where the main view draws one. Found by the reflective list's walk, refilled where
        // the whole list is walked or a patch's fresh records hold one.
        let traced =
            |material: MaterialHandle| materials.record(material).is_some_and(|record| record.traced);
        let metals = self.screen_reflections.as_deref_mut().filter(|pass| {
            !patched || (took && pass.has_metals()) || fresh.iter().any(|&material| traced(material))
        });
        match metals {
            Some(pass) => pass.refill_metals(|metals| {
                character_draws(list, materials, |record, slot| {
                    reflective |= walk_reflective && record.reflects;
                    if record.traced {
                        metals.push(slot);
                    }
                    true
                });
            }),
            None if walk_reflective => character_draws(list, materials, |record, _| {
                reflective |= record.reflects;
                !reflective
            }),
            None => {}
        }
        if self.ambient.set_reflective(reflective, &self.shaders) {
            self.rebuild_frame_bind_groups();
        }
        let list = self.scene.draw_list();
        for (format_slot, format) in PositionFormat::ALL.into_iter().enumerate() {
            let deformed = format == PositionFormat::Float32;
            if self.pipelines.mesh(format).is_none() {
                continue;
            }
            for variant in SurfaceVariant::ALL {
                let commands = &list.commands[format_slot][variant.index()];
                let drawn = !commands.is_empty() || (deformed && !list.deformed[variant.index()].is_empty());
                if drawn && !self.pipelines.draws(format, variant) {
                    self.pipelines.prepare_variant(&self.device, format, variant);
                }
                if drawn && variant.through_hair_index().is_some() {
                    let materials = &self.materials;
                    let through = |material: MaterialHandle| {
                        materials
                            .record(material)
                            .is_some_and(|r| r.flags.contains(MaterialFlags::THROUGH_HAIR))
                    };
                    let through_hair = commands.iter().any(|command| through(command.material))
                        || (deformed
                            && list.deformed[variant.index()].iter().any(|draw| through(draw.material)));
                    if through_hair {
                        self.pipelines.prepare_through_hair(&self.device, format, variant);
                    }
                }
            }
        }
    }

    /// The main pass's depth, a transient, and how it is stored: kept in tile memory and
    /// discarded, but stored where the unseen draws' pass reads it after (M6 J7).
    #[cfg(not(test))]
    fn main_depth(&self, desc: TransientDesc) -> (TransientDesc, wgpu::StoreOp) {
        if self.unseen.is_none() {
            return (desc, wgpu::StoreOp::Discard);
        }
        (TransientDesc { usage: wgpu::TextureUsages::RENDER_ATTACHMENT, ..desc }, wgpu::StoreOp::Store)
    }

    /// The main pass's depth, a transient, and how it is stored: stored where the unseen draws' pass
    /// reads it after (M6 J7), and stored and copyable when a test reads it.
    #[cfg(test)]
    fn main_depth(&self, desc: TransientDesc) -> (TransientDesc, wgpu::StoreOp) {
        if !self.readable_depth && self.unseen.is_none() {
            return (desc, wgpu::StoreOp::Discard);
        }
        let copied =
            if self.readable_depth { wgpu::TextureUsages::COPY_SRC } else { wgpu::TextureUsages::empty() };
        let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | copied;
        (TransientDesc { usage, ..desc }, wgpu::StoreOp::Store)
    }

    /// What this renderer's glyph pages hold, which a glyph atlas must be handed to start a frame
    /// ([`UiPageState`](sapphire_look::UiPageState)).
    pub fn ui_page_state(&self) -> sapphire_look::UiPageState {
        self.ui.page_state()
    }

    /// The pipelines the last recorded frame's mesh passes set, by pass ([`crate::PIPELINE_PASSES`]'s order):
    /// [`StateChanges::pipelines`](crate::StateChanges::pipelines) split, for the scale lane's walks (M5 X4).
    pub fn pipelines_by_pass(&self) -> [u32; crate::PIPELINE_PASSES.len()] {
        self.counts.pipelines_by_pass()
    }

    /// What the last frame's timed spans took on the CPU: [`Self::prepare`]'s (M6 E1, J6), and the compile of the
    /// last graph `graph` executed, the executor this renderer's frames run on (M6 J6).
    pub fn timings(&self, graph: &GraphExecutor) -> RenderTimings {
        RenderTimings {
            effects_view_test: self.vfx.view_test_time(),
            draw_list: self.scene.build_time(),
            draw_list_change: self.scene.last_build().0,
            graph_compile: graph.compile_time(),
        }
    }

    /// A newly encountered field format can expose an invalid edit. Build under the same error
    /// scopes as the mesh set so fallback replaces the field pieces before any are drawn.
    fn build_field_pipelines(&mut self) {
        self.checked_build(|renderer| {
            renderer.field.build_pipelines(&renderer.device, &renderer.pipelines, &renderer.meshes);
        });
    }

    /// Grass's interaction buffer's frame (M6 W15b), before the shadows plan theirs: the foliage field's pipelines
    /// where a shader edit or a tier change dropped them (the trail's refill among them), then the trail's writes from
    /// the packet, so the shadow plan keeps the fresh cascades' maps by where it moves a plant (M6 S1g,
    /// `GrassTrail::stirred`). Whether the press replaced the trenches buffer bound by the world's
    /// frame group ([`Self::prepare_field`]).
    fn prepare_trail(&mut self, device: &wgpu::Device, queue: &wgpu::Queue, packet: &FramePacket) -> bool {
        let settings = self.settings.foliage_field;
        if settings.enabled && self.field.has_kinds() {
            self.build_field_pipelines();
        }
        let view = packet.main_view();
        let trail = TrailFrameInputs {
            settings: self.settings.grass_trail,
            time: packet.time_seconds,
            eye: view.map(|view| view.camera.position),
            characters: &packet.characters,
            terrain: self.terrain.as_ref().map(|terrain| &terrain.frame),
            wind: &packet.wind,
            // Deep snow's press (M6 V8a), drawn in the trail's pass where a load declared it.
            press: PressInputs {
                settings: self.settings.snow_press,
                grid: self.settings.snow_press.grid(&self.settings.grass_trail),
                declared: self.press_declared,
                // The cover patches' lattice window (M6 V5e), on a tier that draws the cover and reads it.
                lattice: self.settings.cover_surfaces.cover
                    && self.settings.cover_surfaces.lattice == crate::CoverLattice::Window,
                time: packet.time_seconds,
                snowfall: crate::snow_press::snowfall(&packet.precipitation),
                trenches_in: view
                    .filter(|_| self.settings.cover_surfaces.cover && packet.weather.snow > 0.0)
                    .map(|view| {
                        sapphire_math::Frustum::from_view_proj(&(view.camera.proj * view.camera.view))
                    }),
            },
        };
        let read = self.pipelines.trail();
        let press_generation = self.field.trail().press().generation();
        self.field.prepare_trail(device, queue, &trail, read);
        // Entity foliage reads it through foliage's scene group, made again when the trail's textures are.
        let generation = self.field.trail().bindings().generation;
        if generation != self.scene_trail {
            self.scene_trail = generation;
            self.scene_bind_groups = create_scene_bind_groups(
                device,
                &self.layouts,
                &self.scene,
                &self.materials,
                &self.fog_cards,
                &self.wind,
                self.field.trail(),
            );
        }
        press_generation != self.field.trail().press().generation()
    }

    /// The foliage field's frame (M6 G2a), after grass's trail's ([`Self::prepare_trail`]) and the shadows': its
    /// culling, levels and draws in the main view and each cascade drawn. `press_remade`: the world's frame group
    /// needs to bind a new trenches buffer.
    fn prepare_field(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        packet: &FramePacket,
        push: &WindPush,
        press_remade: bool,
    ) {
        let settings = self.settings.foliage_field;
        let materials = &self.materials;
        let air = |record: &MeshRecord| wind_air(materials, record);
        let view = packet.main_view();
        let inputs = FieldFrameInputs {
            meshes: &self.meshes,
            materials: self.materials.records(),
            camera: view.map(|view| (&view.camera, self.stats.scene_size)),
            cut: view.is_some_and(|view| view.cut) || std::mem::take(&mut self.field_preview_cut),
            time: packet.time_seconds,
            settings,
            preview: self.field_preview,
            air: &air,
            push,
            cascades: self.shadows.drawn_fits(),
            regions: self.shadows.caster_regions(),
            replay_eyes: self.shadows.replay_eyes(),
            refit: self.shadows.balanced_halves(),
            kept: self.shadows.kept_fits(),
            cascade_starts: self.shadows.slice_starts(),
            spots: if settings.spot_casters {
                self.shadows.drawn_spot_fits()
            } else {
                [None; MAX_SPOT_SHADOWS]
            },
            lights: self.lights.field_lights(),
            foliage_materials: self.materials.buffer(MaterialFamily::Foliage),
            wind: self.wind.buffer(),
            // The ground the grass ring's edge takes its colour from (M6 G4d), where the zone has terrain.
            ground: self.terrain.as_ref().map(|terrain| (&terrain.frame, self.ground_turn)),
            weathered: self.pipelines.foliage_weathered(),
            // An impostor tree sinks by the ground's error (M6 W16d) only where the zone has terrain, and the tier
            // sinks them (every tier's does; `--impostor-sink off` prices it).
            sink_grid: if self.terrain.is_some() && self.settings.foliage_field.impostor_sink {
                self.settings.terrain.sink_grid()
            } else {
                0.0
            },
        };
        self.field.prepare(device, queue, &inputs);
        // Its chunks' light lists on the per-object path (M6 G2d), after the instances'.
        self.lights.set_field_lists(self.field.light_lists());
        // The world's frame group binds the press (M6 V8b).
        if press_remade {
            self.rebuild_frame_bind_groups();
        }
    }

    /// Settles eye adaptation (M6 V4) at once on the next frame that runs, at the offset that frame wants, as a
    /// camera cut does but with nothing else started over: for a still preview, whose clock never moves, so the
    /// eye would never step (the editor's look-dev panes and its viewport with no run playing, and photo mode over
    /// its held fight), asked before each of its frames. Nothing to the eye on a tier without adaptation. The lens
    /// flares' eased visibility (M6 V10b), on every tier, takes that frame's measure likewise
    /// ([`PostStats::settled`](crate::PostStats::settled)).
    pub fn settle_eye(&mut self) {
        self.settle_asked = true;
    }

    /// Grass's interaction buffer's counters from the last [`Self::prepare`], with its refill's and deep snow's
    /// press's pipelines as built now (M6 V8a), as the field's count is read: a warm-up builds them between frames.
    fn trail_stats(&self) -> GrassTrailStats {
        let trail = self.field.trail();
        let press =
            SnowPressStats { pipelines: u32::from(trail.press().has_pipeline()), ..trail.stats().press };
        GrassTrailStats { pipelines: u32::from(trail.has_pipeline()), press, ..trail.stats() }
    }

    /// Counters from the last [`Self::prepare`] plus pool totals, and the last recorded scene
    /// size, sky cube faces and ambient textures.
    pub fn stats(&self) -> RenderStats {
        RenderStats {
            pipelines: self.pipeline_builds.stats(),
            warm_up: self.warm_ups.stats(),
            character_pipelines: self.pipelines.built(MaterialFamily::AnimeCharacter),
            environment_pipelines: self.pipelines.built(MaterialFamily::Environment),
            foliage_pipelines: self.pipelines.built(MaterialFamily::Foliage),
            foliage_field: FieldStats { pipelines: self.field.pipelines_built(), ..self.field.stats() },
            grass_trail: self.trail_stats(),
            foliage_weather: FoliageWeatherStats {
                weathered: u32::from(self.pipelines.foliage_weathered()),
                pipelines: self.pipelines.foliage_weathered_built() + self.field.weathered_pipelines(),
            },
            sky: self.sky.stats(),
            water: self.water.stats(),
            ice_surfaces: IceSurfaceStats {
                pipelines: self.ice_built.as_ref().map_or(0, |(built, _)| built.count()),
                ..self.water.ice_stats()
            },
            fog: FogStats { card_pipelines: self.pipelines.built(MaterialFamily::FogCard), ..self.stats.fog },
            ambient: self.ambient.stats(),
            vfx: self.vfx.stats(),
            passes: self.counts.read(),
            state_changes: self.counts.read_changes(),
            half_precision: HalfPrecision::of(self.post.half_upscale(), self.pipelines.half_character()),
            ..*self.stats
        }
    }

    /// Uploads a zone's ambient probe grid ([`sapphire_assets::probes::ProbeGrid::read`], M1
    /// W5), replacing the grid the renderer had (a hot reload hands the new one here), or removes
    /// it (`None`). The next frame relights all of it, later ones as the light changes; the
    /// environment shader reads it in place of the ambient hemisphere where it reaches, and
    /// characters read their ambient from it (see the [`ambient`](crate::ambient) module). The
    /// environment's pipelines are built again with the grid's constants on, unless a load
    /// expected it, and the first grid builds the ambient pass's light pipelines and the
    /// reflection cube, on this thread: a load-time cost. Removing a grid keeps its constants,
    /// whose pipelines read the hemisphere exactly where there's no grid, so it builds nothing
    /// (M5 M6: a trip into a zone without one).
    ///
    /// Fails, keeping no grid, if the grid is larger than the device's atlas, buffers or
    /// dispatches allow.
    pub fn set_probe_grid(&mut self, grid: Option<&ArchivedProbeGrid>) -> Result<(), RenderError> {
        profiling::scope!("Renderer::set_probe_grid");
        let result = self
            .checked_build(|renderer| renderer.ambient.set_grid(&renderer.queue, grid, &renderer.shaders));
        if result.is_err() {
            self.ambient.set_grid(&self.queue, None, &self.shaders).expect("removing a grid can't fail");
        }
        self.rebuild_frame_bind_groups();
        let constants = self.ambient.constants();
        self.checked_build(|renderer| renderer.pipelines.set_ambient_constants(&renderer.device, constants));
        // Entries the character pass wrote for the old grid go back to the CPU's.
        self.characters.invalidate();
        // Held inset pictures were lit by the old grid, through pipelines built for it.
        self.insets.redraw();
        result
    }

    /// Uploads a zone's reflection probes ([`sapphire_assets::reflections::ReflectionProbes::read`], M5 L3):
    /// every key of every probe, which stays on the GPU until [`Self::free_reflection_probes`]. Nothing reads
    /// them until they're shown ([`Self::set_reflection_probes`]). Fails if a probe's keys don't fit one of the
    /// device's textures.
    pub fn upload_reflection_probes(
        &mut self,
        probes: &ArchivedReflectionProbes,
    ) -> Result<ReflectionProbesHandle, RenderError> {
        profiling::scope!("Renderer::upload_reflection_probes");
        let handle = self.ambient.upload_probes(&self.queue, probes)?;
        Ok(handle)
    }

    /// Uploads a water body's surface (M6 W3b, the [`water`](crate::water) module), drawn with `look` from the next
    /// frame, if it's shown. The first body builds the water's two pipelines, unless a load declared water
    /// ([`PipelineInventory::water`](crate::PipelineInventory)), and uploads the renderer's own water material.
    /// Fails if the surface's parts disagree or a shown body would exceed [`MAX_BODIES`](crate::water::MAX_BODIES).
    pub fn upload_water(
        &mut self,
        surface: WaterSurface<'_>,
        look: WaterLook,
    ) -> Result<WaterHandle, RenderError> {
        profiling::scope!("Renderer::upload_water");
        let handle = self.checked_build(|renderer| {
            let materials = (&renderer.queue, &mut renderer.materials, &renderer.layouts.materials[..]);
            renderer.water.upload(surface, look, materials, &renderer.shaders)
        })?;
        self.follow_frozen(look);
        Ok(handle)
    }

    /// Sets how an uploaded water body draws, from the next frame. A body that thaws on a renderer that built no
    /// water pipeline builds them here, and one that freezes the ice's pipelines (M6 V6), each as first uses
    /// unless a load declared them. Show at most [`MAX_BODIES`](crate::water::MAX_BODIES) per frame.
    /// If more are shown, only the first in slot order draw.
    pub fn set_water_look(&mut self, handle: WaterHandle, look: WaterLook) {
        self.set_ordered_water_look(handle, look, 0);
    }

    /// Like [`Self::set_water_look`], with an explicit draw order for overlapping meshes.
    /// For each side in a pass, lower orders draw first among meshes. Ties keep slot order.
    /// The default order is zero.
    pub fn set_ordered_water_look(&mut self, handle: WaterHandle, look: WaterLook, order: u32) {
        if self.water.set_look(handle, look, order) {
            self.follow_frozen(look);
        }
    }

    /// Builds what a shown body draws through, unless it's built: the ice's pipelines where it's frozen and the
    /// tier draws ice (M6 V6), or the water's. An unshown body builds nothing: a body a trip is bringing doesn't know
    /// yet whether it's frozen, so its zone's prewarm builds what it draws through, or its arrival does. Only for a
    /// cooked mesh's body: the sea builds its own pair at its upload and never freezes.
    fn follow_frozen(&mut self, look: WaterLook) {
        if !look.shown {
            return;
        }
        if look.frozen {
            if self.settings.ice_surfaces.ice {
                self.ice_pipeline();
            }
        } else if !self.water.held().bodies {
            let parts = WaterParts { bodies: true, sea: false };
            self.checked_build(|renderer| {
                renderer.water.build(&renderer.shaders, BuildOn::ThisThread, parts)
            });
        }
    }

    /// Lets go of a water body, and its ice material if it's frozen (M6 V6): it draws no more. Says whether
    /// `handle` named one.
    pub fn free_water(&mut self, handle: WaterHandle) -> bool {
        let Some(ice) = self.water.free(handle) else { return false };
        if let Some(material) = ice {
            self.free_material(material);
        }
        true
    }

    /// Frozen bodies' ice (M6 V6, the [`ice_surfaces`](crate::ice_surfaces) module), each frame before the water
    /// prepares: each body's ice material made, or made again in its slot when its water material changed (a hot
    /// reload), and the ice's pipelines taken again if new shader sources, a probe grid or fog volumes moved the mesh
    /// pipelines' constants (as terrain's are). Builds nothing while no frozen body is held or the tier draws no
    /// ice; allocates nothing while every body's is current.
    fn follow_ice(&mut self) {
        let drawn = self.settings.ice_surfaces.ice && self.water.holds_ice();
        if drawn {
            for (body, held, made) in self.water.stale_ice(&self.materials) {
                if let Some(material) = self.make_ice_material(held, &made) {
                    if let Some((shore, placement)) = self.water.shore(body) {
                        let layouts = &self.layouts.materials;
                        self.materials.bind_ice_shore(&self.device, layouts, material, shore, placement);
                    }
                    self.water.set_ice(body, material, made);
                }
            }
            self.ice_pipeline();
        }
        self.water.set_ice_drawn(drawn && self.ice_built.is_some());
    }

    /// Uploads `made`, a frozen body's ice material (M6 V6), into `held`'s slot if it has one, else a new one.
    /// `None`, with a warning, if the material store refuses it.
    fn make_ice_material(
        &mut self,
        held: Option<MaterialHandle>,
        made: &EnvironmentMaterial,
    ) -> Option<MaterialHandle> {
        let made = cooked_ice(made).and_then(|cooked| {
            let material = Material::read(&cooked)?;
            match held {
                Some(handle) => self.update_material(handle, material, |_| None).map(|()| handle),
                None => self.upload_material(material, |_| None),
            }
        });
        made.map_err(|error| tracing::warn!(target: LOG_TARGET, %error, "a frozen body's ice material")).ok()
    }

    /// The ice's pipelines as the mesh pipelines' constants are now (M6 V6): a warm-up's, if it built them so, else
    /// built here (first uses, unless a load holds a warm-up) and kept.
    fn ice_pipeline(&mut self) {
        if self.ice_current() {
            return;
        }
        let stamp = self.ice_stamp();
        let pipeline = self.checked_build(|renderer| {
            let pipelines = &renderer.pipelines;
            let constants = (pipelines.ambient_constants(), pipelines.fog_volume_constants());
            let ice = (renderer.settings.ice_surfaces, stamp.3);
            pipelines.ice(&renderer.device, &renderer.layouts, None, constants, ice)
        });
        if stamp.0 != self.stats.shader_rebuilds {
            return self.ice_pipeline();
        }
        self.ice_built = Some((pipeline, stamp));
    }

    /// Whether the ice's pipelines are built as [`Self::ice_stamp`] says they should be now, allocating nothing:
    /// asked every frame ice draws.
    fn ice_current(&self) -> bool {
        let pipelines = &self.pipelines;
        self.ice_built.as_ref().is_some_and(|(_, (rebuilds, ambient, fog_volumes, prepass, clouds))| {
            *rebuilds == self.stats.shader_rebuilds
                && ambient[..] == *pipelines.ambient_constants()
                && fog_volumes[..] == *pipelines.fog_volume_constants()
                && *prepass == pipelines.reads_scene_prepass()
                && *clouds == pipelines.casts_clouds()
        })
    }

    /// Uploads a zone's sea (M6 H1b, the [`water`](crate::water) module's grid) at `height` metres, drawn with
    /// `look` from the next frame if it's shown, through the grid that follows the camera, with its coast's info
    /// texture `coast` (M6 H2, the sea's cooked `.swater`; none for open sea to its shores); the handle is a water
    /// body's like any other. The first sea builds the grid's two pipelines, unless a load declared one
    /// ([`PipelineInventory::ocean`](crate::PipelineInventory)). Fails if the height isn't finite, the coast's
    /// texels don't add up, or a shown body would exceed [`MAX_BODIES`](crate::water::MAX_BODIES).
    pub fn upload_sea(
        &mut self,
        height: f32,
        coast: Option<WaterInfo<'_>>,
        look: WaterLook,
    ) -> Result<WaterHandle, RenderError> {
        profiling::scope!("Renderer::upload_sea");
        self.checked_build(|renderer| {
            let materials = (&renderer.queue, &mut renderer.materials, &renderer.layouts.materials[..]);
            renderer.water.upload_sea(height, coast, look, materials, &renderer.shaders)
        })
    }

    /// What the ice's pipelines are built from now: the shader sources' generation, the mesh pipelines' ambient and
    /// fog volumes' constants, whether they read the scene prepass, and whether the receivers cast the storm deck's
    /// shadow (M6 V12).
    fn ice_stamp(&self) -> IceStamp {
        let pipelines = &self.pipelines;
        let (ambient, fog_volumes) = (pipelines.ambient_constants(), pipelines.fog_volume_constants());
        let (prepass, clouds) = (pipelines.reads_scene_prepass(), pipelines.casts_clouds());
        (self.stats.shader_rebuilds, ambient.to_vec(), fog_volumes.to_vec(), prepass, clouds)
    }

    /// A warm-up's step for the ice's pipelines (M6 V6), built with the ambient and fog volumes' constants the
    /// inventory expects, and casting the storm deck's shadow where `clouds` (M6 V12): `None` when they're built so
    /// already.
    fn warm_ice(
        &self,
        ambient: Vec<(&'static str, f64)>,
        fog_volumes: Vec<(&'static str, f64)>,
        prepass: bool,
        clouds: bool,
    ) -> Option<Step<WarmedIce>> {
        let stamp: IceStamp = (self.stats.shader_rebuilds, ambient, fog_volumes, prepass, clouds);
        if self.ice_built.as_ref().is_some_and(|(_, built)| *built == stamp) {
            return None;
        }
        Some(self.ice_step(stamp))
    }

    fn ice_step(&self, stamp: IceStamp) -> Step<WarmedIce> {
        let (device, layouts, mut pipelines, ice) =
            (self.device.clone(), self.layouts.clone(), self.pipelines.clone(), self.settings.ice_surfaces);
        // Built with the receivers' constants the mesh step sets, as terrain's are.
        if stamp.4 {
            pipelines.cast_clouds_from_now();
        }
        Box::new(move |sources, _| {
            let module = crate::shaders::module(&device, Program::Environment, sources);
            let built = pipelines.ice(&device, &layouts, Some(&module), (&stamp.1, &stamp.2), (ice, stamp.3));
            (built, stamp)
        })
    }

    /// Lets go of uploaded reflection probes, hiding them first if they're shown.
    pub fn free_reflection_probes(&mut self, handle: ReflectionProbesHandle) {
        if self.ambient.free_probes(&self.queue, handle) {
            self.reflection_probes_changed();
        }
    }

    /// Shows uploaded reflection probes in place of any shown, or none (`None`) (M5 L3, the `reflection_probes`
    /// module of [`ambient`](crate::ambient)): the environment's glossy surfaces reflect the probe of the cell
    /// they're in, and characters the probe they stand by, in place of the sky's reflection, each probe's
    /// cube composed by the hour. The first frame composes every probe, and a load that didn't expect them
    /// builds their pipelines and the environment's again on this thread. Hiding them keeps the environment's
    /// pipelines, which then find no probe.
    pub fn set_reflection_probes(
        &mut self,
        handle: Option<ReflectionProbesHandle>,
    ) -> Result<(), RenderError> {
        profiling::scope!("Renderer::set_reflection_probes");
        self.checked_build(|renderer| {
            renderer.ambient.show_probes(&renderer.queue, handle, &renderer.shaders, false)
        })?;
        self.reflection_probes_changed();
        Ok(())
    }

    /// Shows uploaded reflection probes as [`Self::set_reflection_probes`] does, under a cover that hides the frames
    /// after (M6 E4: a trip's arrival under its wipe): the set is composed over frames, four probes a frame on the
    /// tiers whose environment reads probes and one on Mobile-Low, the nearest the camera first, and reads as no set,
    /// the sky's reflection alone, until the frame that makes it whole ([`Self::reflection_probes_whole`], which
    /// the cover waits for). A capture still composes it whole on its first frame
    /// ([`Self::finish_reflection_probes`]), and with [`RenderSettings::spread_probe_shows`] off this is
    /// [`Self::set_reflection_probes`].
    pub fn set_reflection_probes_covered(
        &mut self,
        handle: Option<ReflectionProbesHandle>,
    ) -> Result<(), RenderError> {
        profiling::scope!("Renderer::set_reflection_probes_covered");
        let spread = self.settings.spread_probe_shows;
        self.checked_build(|renderer| {
            renderer.ambient.show_probes(&renderer.queue, handle, &renderer.shaders, spread)
        })?;
        self.reflection_probes_changed();
        Ok(())
    }

    /// Hides the reflection probes shown and shows them again under a cover ([`Self::set_reflection_probes_covered`]),
    /// composed afresh: a dev sandbox's `--reflection-reshow`, M6 E4's timed unit, which stands for a trip's show.
    /// Nothing if none is shown.
    #[doc(hidden)]
    pub fn show_reflection_probes_again(&mut self) -> Result<(), RenderError> {
        if self.ambient.shown_probes().is_none() {
            return Ok(());
        }
        let spread = self.settings.spread_probe_shows;
        self.checked_build(|renderer| {
            renderer.ambient.show_probes_again(&renderer.queue, &renderer.shaders, spread)
        })?;
        self.reflection_probes_changed();
        Ok(())
    }

    /// Whether the reflection probes shown are whole as of the last frame recorded: every probe composed since they
    /// were shown, or none are shown (M6 E4). A set shown at once is whole after its first frame; one shown under a
    /// cover ([`Self::set_reflection_probes_covered`]) after a few, which the cover waits for.
    #[must_use]
    pub fn reflection_probes_whole(&self) -> bool {
        self.ambient.probes_whole()
    }

    /// Composes every reflection probe out of date with the next frame, however many: a capture's, which
    /// mustn't depend on the one-a-frame rotation, as it finishes every texture's levels.
    pub fn finish_reflection_probes(&mut self) {
        self.ambient.finish_probes();
    }

    /// What follows a change of the probes shown: group 0, the environment's constants, the characters'
    /// probes and the insets' pictures.
    fn reflection_probes_changed(&mut self) {
        self.rebuild_frame_bind_groups();
        let constants = self.ambient.constants();
        self.checked_build(|renderer| renderer.pipelines.set_ambient_constants(&renderer.device, constants));
        self.characters.invalidate();
        self.insets.redraw();
    }

    /// Builds every fogged pipeline built so far again with the tier's fog-volume constants (M6 V2) where `volumes`
    /// and the water's fog compiled in (M6 W4) where `under_water` ([`Self::fog_constants`]), the mesh families',
    /// the sky's, the water's (its bodies' and its sea's) and terrain's, where `on` says, and every later one with
    /// them: the first frame with volumes or under water, or a load that declared them. They keep them from then
    /// on. Builds nothing once they have them.
    pub(crate) fn draw_fog_constants(&mut self, on: BuildOn, volumes: bool, under_water: bool) {
        let constants = self.fog_constants(volumes, under_water);
        self.pipelines.set_fog_volume_constants(&self.device, constants.clone(), on);
        self.fog_volumes_past_the_meshes(constants, on);
    }

    /// [`Self::draw_fog_constants`] past the mesh families: the sky's main variants, the water's pairs (each a surface
    /// and an underside: the bodies' and the sea's grid's, M6 H1b), terrain's main pass and its twin, and the ice's
    /// (M6 V6), taken again by their stamp, which holds the mesh pipelines' constants (a warm-up's, if it built them
    /// so); and what draws after the resolve (M6 V17), the effects' parts, falling weather and light beams, with the
    /// constants the tier gives them; where `on` says. Builds nothing once they have them, or a warm-up built them
    /// with them.
    fn fog_volumes_past_the_meshes(&mut self, constants: Vec<(&'static str, f64)>, on: BuildOn) {
        self.sky.set_fog_volumes(constants.clone(), on);
        self.water.set_fog_volumes(&constants, &self.shaders, on);
        self.terrain_again();
        self.vfx.set_fog(&constants, on);
        let late = self.late_fog_of(&constants);
        if let Some(draw) = self.precipitation.as_deref_mut() {
            draw.set_fog(late.rain, &self.shaders);
        }
        if let Some(draw) = self.beams.as_deref_mut() {
            draw.set_fog(late.beams, &self.shaders);
        }
    }

    /// Takes terrain's pipelines again where what they're built from changed ([`Self::terrain_stamp`]).
    fn terrain_again(&mut self) {
        if let Some(mut terrain) = self.terrain.take() {
            if terrain.built != self.terrain_stamp() {
                (terrain.pipelines, terrain.built) = self.terrain_pipelines();
                self.stats.terrain_pipelines = terrain.pipelines.count();
            }
            self.terrain = Some(terrain);
        }
        // A load that warmed the ice before its zone's fog volumes were known takes it again here, with them, not
        // on the first frame; and ice built before the first deck takes the deck's shadow here (M6 V12).
        if self.ice_built.is_some() {
            self.ice_pipeline();
        }
    }

    /// Makes every receiver cast the storm deck's shadow (M6 V12, `shadows::clouds`), on a tier that casts it, and
    /// builds every receiver built so far again so, where `on` says: the mesh families' and their twins, then
    /// [`Self::clouds_past_the_meshes`]. The first frame with a deck in a load that declared none (a first use), or
    /// a tier change's renderer for one that cast it. They keep it from then on. Builds nothing on a tier without
    /// it, or once they cast it.
    fn cast_clouds(&mut self, on: BuildOn) {
        if !self.settings.shadows.is_some_and(|shadows| shadows.clouds) || self.pipelines.casts_clouds() {
            return;
        }
        self.pipelines.set_look_constants(&self.device, None, None, true, on);
        self.clouds_past_the_meshes(on);
    }

    /// [`Self::cast_clouds`] past the mesh families: the water's pairs, terrain's and the ice's (each by its stamp,
    /// which holds whether the mesh pipelines cast it, a warm-up's if it built them so) and the face pass's, where
    /// `on` says. The foliage field builds its own again by the mesh pipelines' generation.
    fn clouds_past_the_meshes(&mut self, on: BuildOn) {
        self.water.cast_clouds(&self.shaders, on);
        self.terrain_again();
        self.shadows.cast_clouds(&self.device, &self.shaders);
    }

    /// Rebuilds group 0 after a buffer or texture in it was replaced.
    fn rebuild_frame_bind_groups(&mut self) {
        self.frame_bind_groups = create_frame_bind_groups(&self.device, &self.layouts, self.frame_bindings());
        // Froxel fog's compute passes bind the same resources on a group of their own (M6 V14a).
        if let Some(draw) = self.froxels.as_deref_mut() {
            let lights = (self.lights.light_buffer(), self.lights.list_buffer());
            draw.bind_frame(&self.frame_uniforms, lights, &self.shadows);
        }
        // The insets' groups bind the same resources but their own constants and character targets.
        let Self {
            insets,
            device,
            layouts,
            frame_uniforms,
            lights,
            characters,
            shadows,
            character_prepass,
            ambient,
            shelter,
            field,
            no_screen_reflections,
            planar_reflection,
            post,
            ui,
            labels,
            ..
        } = self;
        let world = FrameBindings {
            uniforms: frame_uniforms,
            lights,
            characters,
            shadows,
            character_prepass,
            ambient,
            shelter: shelter.view(),
            snow_trenches: field.trail().press().trenches(),
            inset: false,
            screen_reflections: no_screen_reflections,
        };
        insets.rebind(&InsetBindings { device, layouts, world, post, ui, labels: *labels });
        // And the mirror's (M6 W11), whose view the main view's trace or mirror doesn't fit either.
        if let Some(mirror) = planar_reflection {
            mirror.rebind(layouts, world);
        }
    }

    /// What the world's group 0 binds: the main view's, with its traced reflections where it traces them, or its
    /// characters mirrored in water where it mirrors them (M6 W11).
    fn frame_bindings(&self) -> FrameBindings<'_> {
        FrameBindings {
            uniforms: &self.frame_uniforms,
            lights: &self.lights,
            characters: &self.characters,
            shadows: &self.shadows,
            character_prepass: &self.character_prepass,
            ambient: &self.ambient,
            shelter: self.shelter.view(),
            snow_trenches: self.field.trail().press().trenches(),
            inset: false,
            screen_reflections: self
                .screen_reflections
                .as_deref()
                .and_then(ScreenReflectionPass::view)
                .or(self.planar_reflection.as_deref().map(PlanarReflection::view))
                .unwrap_or(&self.no_screen_reflections),
        }
    }

    /// Sets the scene's size as a fraction of the target's width and height, from the next
    /// [`Self::record`]: the hook for quality tiers and dynamic resolution
    /// ([`Quality::render_scale`](crate::quality::Quality::render_scale)). Clamped to
    /// [`MIN_RENDER_SCALE`]..=1, and 1 when it isn't finite.
    ///
    /// At 1 every frame is exactly as without a render scale. Below it, the scene's targets
    /// shrink to [`scaled_size`] and post upsamples to the target: temporal AA's resolve where the tier has it,
    /// the edge upscaler on a tier with it ([`RenderSettings::upscaler`]), otherwise the fused pass bilinearly; the
    /// pool makes new transients for each new size, so callers should change it in steps
    /// (dynamic resolution moves in 5% steps).
    pub fn set_render_scale(&mut self, scale: f32) {
        self.render_scale = clamp_render_scale(scale);
    }

    /// Says the size of the target the next [`Self::record`] draws to, before [`Self::prepare`], which reads it
    /// once (M6 F7, the `held` module): a frame held under a modal screen whose picture is of another size, as
    /// after a resize or a rotation under a pause menu, then prepares the world and draws whole, taking the
    /// picture again. A stage says it every frame. A held frame no one said it of finds the size changed only at
    /// `record`, with nothing of the world prepared, and draws its interface over black that once.
    pub fn set_target_size(&mut self, size: (u32, u32)) {
        self.hold.expect_target(size);
    }

    /// Scales every material's outline LOD cutoff (M1 C4, `OutlineCurve::cutoff`) from the next
    /// [`Self::prepare`]: below 1 lines stop nearer, fading out over the cutoff's last quarter as
    /// always; 0 draws no hulls at all. The hook for the `r.outline_distance` cvar
    /// ([`Quality::outline_distance`](crate::quality::Quality::outline_distance)), for tuning and
    /// profiling. Clamped to at least 0, and 1 when it isn't finite.
    pub fn set_outline_distance(&mut self, scale: f32) {
        let scale = if scale.is_finite() { scale.max(0.0) } else { 1.0 };
        if self.outline_distance != scale {
            self.outline_distance = scale;
            self.insets.redraw();
        }
    }

    /// The settings it draws with, its tier's as the caller resolved them: a stage takes the tier's
    /// CPU wind volumes from them before each frame's packet (M6 Y1).
    pub fn settings(&self) -> &RenderSettings {
        &self.settings
    }

    /// Whether its scene's size must hold still (M6 W17a): MetalFX's temporal scaler runs, whose textures are
    /// fixed-size ([`Quality::follow_renderer`](crate::quality::Quality::follow_renderer)).
    pub fn holds_scene_size(&self) -> bool {
        self.temporal.as_ref().is_some_and(|temporal| temporal.stats().upscaler == TemporalUpscaler::MetalFx)
    }

    /// Shows `view` from the next [`Self::prepare`] (M1 F5, the [`debug_view`](crate::debug_view)
    /// module): the frame as a wireframe, as overdraw or as the light-cluster heatmap, drawn over
    /// the finished frame after post; `Off` draws it as it looks. The hook for the `r.debug_view`
    /// cvar ([`DEBUG_VIEW`](crate::debug_view::DEBUG_VIEW)), which apps pass on every frame, as
    /// they pass `r.outline_distance`. Nothing is built for the views until one is shown; the
    /// first frame that shows one builds what it needs, on this thread.
    pub fn set_debug_view(&mut self, view: DebugView) {
        self.debug_view = view;
    }

    /// Culls the frame, chooses its levels of detail and fits its shadow cascades from `pose`
    /// instead of the camera while a scale view shows (M5 X1, the sandbox's `--debug-cull-from`):
    /// the passes still draw from the camera, so what the pose culls shows in the view's culled
    /// colours; `None` culls from the camera. With no scale view shown it changes nothing. Apps
    /// pass it on every frame, beside the debug view.
    pub fn set_cull_pose(&mut self, pose: Option<CullPose>) {
        if pose != self.cull_pose
            && let Some(pose) = pose
        {
            tracing::info!(
                target: LOG_TARGET,
                position = ?pose.position,
                yaw = pose.yaw.to_degrees(),
                pitch = pose.pitch.to_degrees(),
                "while a scale view shows, the frame's culling, levels of detail and shadow fit are the cull pose's, not the camera's"
            );
        }
        self.cull_pose = pose;
    }

    /// The streamed textures' tops for the texture view (M5 X1): for each texture the app streams
    /// that isn't held whole, the top its views want and the one on the GPU, replacing what was
    /// sent before. The app sends them only while that view shows, and nothing with streaming
    /// off, where every texture reads as not streamed.
    pub fn set_texture_tops(&mut self, tops: impl IntoIterator<Item = (AssetId, StreamedTops)>) {
        self.texture_tops.clear();
        self.texture_tops.extend(tops);
    }

    /// The camera the frame culls, chooses levels and fits its shadows from (M5 X1): the cull
    /// pose's, with `camera`'s projection, while a scale view shows and a pose is set; `None` for
    /// `camera` itself.
    fn cull_camera(&self, camera: &CameraData) -> Option<CameraData> {
        self.cull_pose.filter(|_| self.debug_view.is_scale()).map(|pose| pose.camera(camera))
    }

    /// Shows the frame as `vision` from the next [`Self::prepare`] (M4 A5, the
    /// [`color_vision`](crate::color_vision) module): as a dichromat sees it, the interface included,
    /// or as it is. The hook for the `r.color_vision` cvar, which apps pass on every frame as they pass
    /// `r.debug_view`. Nothing is built until a dichromacy is shown, and the first frame that shows one
    /// builds its pipeline on this thread.
    pub fn set_color_vision(&mut self, vision: ColorVision) {
        self.color_vision = vision;
    }

    /// The render scale the next [`Self::record`] uses.
    pub fn render_scale(&self) -> f32 {
        self.render_scale
    }

    /// Sheds `passes` from the next frame, each a step below what the renderer was made with, and
    /// brings back what an earlier call shed and `passes` leaves out: the thermal ladder's
    /// [`Rung::Shed`](crate::quality::Rung::Shed) (M4 T2), which [`Quality::follow_heat`] says when
    /// to apply. All in place, so nothing builds: GTAO's passes skip and the environment reads the
    /// open stand-in (its pipelines and the GTAO constant stay), post draws one bloom level fewer with
    /// the same pipelines, and the sky draws its faces half as often. A pass only a new renderer can
    /// shed ([`OptionalPass::in_place`]) is refused, changing nothing.
    ///
    /// [`Quality::follow_heat`]: crate::quality::Quality::follow_heat
    pub fn set_shed(&mut self, passes: OptionalPasses) -> Result<(), RenderError> {
        if passes.iter().any(|pass| !pass.in_place()) {
            return Err(RenderError::InvalidSettings {
                field: "shed",
                problem: "the cirrus and the wind levels shed only with a new renderer",
            });
        }
        if passes == self.shed {
            return Ok(());
        }
        self.shed = passes;
        self.ambient.shed_gtao(passes.contains(OptionalPass::Gtao));
        self.post.shed_bloom_levels(u32::from(passes.contains(OptionalPass::BloomLevel)));
        self.post.shed_shafts(passes.contains(OptionalPass::Shafts));
        let interval = self.settings.sky.cube_interval;
        let doubled = passes.contains(OptionalPass::SkyFaceRate);
        self.sky.set_cube_interval(if doubled { interval * 2 } else { interval });
        tracing::debug!(target: LOG_TARGET, shed = %passes, "optional passes shed in place");
        Ok(())
    }

    /// What [`Self::set_shed`] sheds.
    pub fn shed(&self) -> OptionalPasses {
        self.shed
    }

    /// Adds `bias` to the tier's levels of detail's bias ([`RenderSettings::levels`]): the thermal
    /// ladder's [`Rung::LodBias`](crate::quality::Rung::LodBias), 0 for none. It builds nothing, and
    /// the frames apply it a 32nd of a doubling at a time, from the next on, either way (the
    /// `levels` module's `RungBias`): a rung of 1 arrives over 32 frames, so each frame switches
    /// what a 2% step of the camera would, never half the view at once. A tier change drops it at
    /// once. A bias that isn't finite, or that would take the sum past
    /// ±[`LevelSettings::MAX_BIAS`], is refused.
    pub fn set_rung_lod_bias(&mut self, bias: f32) -> Result<(), RenderError> {
        let total = self.settings.levels.bias + bias;
        if !(bias.is_finite() && total.abs() <= LevelSettings::MAX_BIAS) {
            return Err(RenderError::InvalidSettings {
                field: "rung_lod_bias",
                problem: "must be finite, and keep the tier's bias with it within -4..=4",
            });
        }
        self.rung_lod_bias.set(bias);
        Ok(())
    }

    /// The levels of detail this frame chooses by: the tier's mode, and its bias with the rung's as
    /// far as the frames have applied it.
    fn level_settings(&self) -> LevelSettings {
        LevelSettings {
            bias: self.settings.levels.bias + self.rung_lod_bias.applied(),
            ..self.settings.levels
        }
    }

    /// The rung's bias the last frame prepared chose its levels by, for tests.
    #[cfg(test)]
    pub(crate) fn rung_lod_bias(&self) -> f32 {
        self.rung_lod_bias.applied()
    }

    /// The lens flares' step's state on the GPU (M6 V10b), read back with a wait: for tests.
    #[cfg(test)]
    pub(crate) fn flare_state(&self) -> crate::post::FlareState {
        self.post.flare_state(&self.device, &self.queue)
    }

    /// The local lights, for tests that read their buffers back.
    #[cfg(test)]
    pub(crate) fn lights(&self) -> &Lights {
        &self.lights
    }

    /// The skinning state, for tests that read its outputs back.
    #[cfg(test)]
    pub(crate) fn skinning(&self) -> &Skinning {
        &self.skinning
    }

    /// The skinning state, for tests that limit its buffers.
    #[cfg(test)]
    pub(crate) fn skinning_mut(&mut self) -> &mut Skinning {
        &mut self.skinning
    }

    /// Temporal AA's state, for tests that read its history back.
    #[cfg(test)]
    pub(crate) fn temporal(&self) -> Option<&Temporal> {
        self.temporal.as_deref()
    }

    /// The materials, for tests that read their buffers back.
    #[cfg(test)]
    pub(crate) fn materials(&self) -> &Materials {
        &self.materials
    }

    /// Limits `family`'s material buffer to `slots` slots (tests of a full one, see
    /// `Materials::limit_slots`).
    #[cfg(test)]
    pub(crate) fn limit_material_slots(&mut self, family: MaterialFamily, slots: u64) {
        self.materials.limit_slots(&self.device, family, slots);
    }

    /// The sky, for tests that read its cube back.
    #[cfg(test)]
    pub(crate) fn sky(&self) -> &Sky {
        &self.sky
    }

    /// Exercises the iOS Simulator's draw-record bindings on a device with first instance.
    #[cfg(test)]
    pub(crate) fn use_record_offsets(&mut self) {
        assert!(std::mem::replace(&mut self.first_instance, false));
    }

    /// Gives the buffers that grow with the scene new, smaller limits, for tests of full ones
    /// (review RA-004): `instances` instances and `draws` draw records, `light_lists` per-object
    /// lists (on that path) and `skinning_frame` bytes of a frame's skinning jobs, palettes and
    /// weights. Before the first frame is prepared.
    #[cfg(test)]
    pub(crate) fn limit_buffers(
        &mut self,
        instances: u64,
        draws: u64,
        light_lists: Option<u64>,
        skinning_frame: Option<u64>,
    ) {
        self.scene.limit(&self.device, instances, draws);
        self.scene_bind_groups = create_scene_bind_groups(
            &self.device,
            &self.layouts,
            &self.scene,
            &self.materials,
            &self.fog_cards,
            &self.wind,
            self.field.trail(),
        );
        if let Some(slots) = light_lists {
            self.lights.limit_lists(&self.device, slots);
            self.rebuild_frame_bind_groups();
        }
        if let Some(bytes) = skinning_frame {
            self.skinning.limit_frame(&self.device, bytes);
        }
    }

    fn update_pool_stats(&mut self) {
        self.stats.mesh_pool_bytes = self.meshes.bytes_used();
        self.stats.mesh_pool_capacity = self.meshes.capacity_bytes();
        self.stats.mesh_pool = MeshPoolStats {
            floor: self.meshes.floor_bytes(),
            retired: self.meshes.retired_bytes(),
            growths: self.meshes.growths().replacements,
            compactions: self.meshes.compactions(),
            compacting: self.meshes.compacting(),
        };
        self.stats.meshes = self.meshes.live() as u32;
        self.stats.meshes_freed = self.meshes.freed();
        self.stats.retiring = (self.meshes.retiring() + self.materials.retiring()) as u32;
        self.stats.materials = self.materials.len();
        self.stats.material_bytes = self.materials.bytes_used();
        let growths = self.meshes.growths()
            + self.materials.growths()
            + self.scene.growths()
            + self.lights.growths()
            + self.characters.growths()
            + self.skinning.growths();
        self.stats.buffer_growths = growths.replacements;
        self.stats.growth_submissions = growths.submissions;
    }
}

/// Gives the pipeline the main pass, or a debug view's replay of it, draws `set` of a variant's
/// draws in a position format with; `None` leaves them out.
pub(crate) type MainPassPipeline<'p> =
    dyn Fn(PositionFormat, SurfaceVariant, DrawSet) -> Option<DrawThrough<'p>> + 'p;

/// The pipelines a group of the main pass's draws goes through.
#[derive(Clone, Copy, Debug)]
pub(crate) enum DrawThrough<'p> {
    /// The main pass's, or one copy of it.
    One(&'p wgpu::RenderPipeline),
    /// Each draw through both in turn: a debug view's replay that counts a draw's fragments and
    /// then writes its depth (`debug_view`).
    Both([&'p wgpu::RenderPipeline; 2]),
}

/// The bind groups mesh pipelines bind by family (M5 L1): group 0, the frame's per
/// [`FrameGroup`], and group 2, the scene's per [`MESH_FAMILIES`] entry.
#[derive(Clone, Copy)]
pub(crate) struct MeshGroups<'g> {
    pub frame: &'g FrameBindGroups,
    pub scene: &'g [wgpu::BindGroup],
}

/// The frame and scene groups of [`MeshGroups`] a pass has bound: `None` for one it hasn't, or
/// one a draw that isn't a mesh's replaced.
#[derive(Clone, Copy, Default)]
struct Bound {
    frame: Option<FrameGroup>,
    scene: Option<usize>,
}

impl Bound {
    /// Binds `frame` as group 0 unless it is bound already.
    fn frame(&mut self, pass: &mut wgpu::RenderPass<'_>, groups: MeshGroups<'_>, frame: FrameGroup) {
        if self.frame != Some(frame) {
            pass.set_bind_group(0, groups.frame.get(frame), &[]);
            self.frame = Some(frame);
        }
    }

    /// Binds the frame and scene groups `shading`'s pipelines bind, unless they are bound already.
    fn family(&mut self, pass: &mut wgpu::RenderPass<'_>, groups: MeshGroups<'_>, shading: Shading) {
        self.frame(pass, groups, FrameGroup::of(shading.family()));
        let scene = shading.scene_group();
        if self.scene != Some(scene) {
            pass.set_bind_group(2, &groups.scene[scene], &[]);
            self.scene = Some(scene);
        }
    }
}

/// The main pass's draws, in their order (see [`Renderer::record`]): opaque and alpha-tested
/// surfaces (characters before the world in each coverage, so depth rejects the world behind
/// them), then the characters' outlines, after them so depth rejects the hull wherever a surface
/// covers it, then eyes through the bangs over the hair (M1 C5), then `sky` where no geometry
/// wrote depth, then transparent surfaces over all of it, and the fog cards last, back to front
/// (M1 W3), through `cards`: their scene group (with the depth they fade against) and their
/// order. Each surface variant draws through its own pipeline (a face's outline is its
/// coverage's), binding its family's frame and scene groups of `groups` when the family changes;
/// skinned and morphed instances draw last in each group, through the f32 pipelines. The sky
/// draws with its own frame group bound (`FrameGroup::Sky`).
///
/// Group 1 and the index buffer must be bound. A debug view replays the pass through it
/// (`debug_view`) with copies of the pipelines, of a subset (`pipeline` gives `None` for what it
/// leaves out) or of the draws `instance` picks; it draws no ground decals, which
/// [`draw_main_pass_with_decals`] adds.
pub(crate) fn draw_main_pass<'p>(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &MainPassPipeline<'p>,
    draws: &MeshDraws<'_>,
    groups: MeshGroups<'_>,
    sky: Option<&dyn Fn(&mut wgpu::RenderPass<'_>)>,
    cards: Option<(&wgpu::BindGroup, &[DrawRef])>,
    instance: impl Fn(Pick) -> bool + Copy,
) {
    draw_main_pass_with_decals(
        pass,
        pipeline,
        draws,
        groups,
        sky,
        MainPassWorld { ground: None, decals: None },
        MainPassLast { water: None, cards },
        instance,
    );
}

/// [`draw_main_pass`], with what `world` draws of the world beside its meshes: its ground (`world.ground`,
/// terrain on the main pass's own depth, M6 W22d) right after the opaque anime character surfaces and before
/// the opaque world's, so its depth rejects what it hides of theirs and the characters' rejects what they hide
/// of it, and the frame's ground decals (M5 L7) through `world.decals` right after the opaque and alpha-tested
/// surfaces, when every depth they test against is written, and before the characters' outlines and
/// everything after (the `vfx::decal` module's docs). Each binds its own groups 0 and 2 and index buffer;
/// what follows binds its own again.
///
/// Under [`MainDepth::FromPrepass`] (M5 D10), where `pipeline` gives the surfaces' and hulls' `Equal`
/// twins and the pass loads the scene prepass's depth, everything draws in the same order: where draws or
/// triangles tie at a pixel's depth, the first that passes `Equal` sets the stencil's tie bit and keeps the
/// pixel (M6 F5), as the first that passed `Greater` did. Decals, eyes through hair, the sky, transparent
/// surfaces, the water and fog cards, which write no depth, draw as before. The pass's own (`instance` takes
/// every slot).
///
/// `last` draws after the transparent surfaces: the water (M6 W3b), which binds its own groups, then the fog
/// cards.
#[expect(clippy::too_many_arguments, reason = "the pass's shared state, then what draws in it")]
pub(crate) fn draw_main_pass_with_decals<'p>(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &MainPassPipeline<'p>,
    draws: &MeshDraws<'_>,
    groups: MeshGroups<'_>,
    sky: Option<&dyn Fn(&mut wgpu::RenderPass<'_>)>,
    world: MainPassWorld<'_>,
    last: MainPassLast<'_>,
    instance: impl Fn(Pick) -> bool + Copy,
) {
    let MainPassWorld { ground, decals } = world;
    let MainPassLast { water, cards } = last;
    let mut bound = Bound::default();
    // The opaque anime character variants lead the depth-writing ones (`SurfaceVariant::ALL`'s order).
    let (characters, rest) = SurfaceVariant::DEPTH_WRITING.split_at(SurfaceVariant::CHARACTER_OPAQUE.len());
    debug_assert_eq!(characters, SurfaceVariant::CHARACTER_OPAQUE, "the opaque characters draw first");
    for &variant in characters {
        draw_main(pass, pipeline, draws, groups, &mut bound, variant, DrawSet::Surfaces, instance);
    }
    if let Some(ground) = ground {
        ground(pass);
        bound = Bound::default();
    }
    for &variant in rest {
        draw_main(pass, pipeline, draws, groups, &mut bound, variant, DrawSet::Surfaces, instance);
    }
    if let Some(decals) = decals {
        decals(pass);
        bound = Bound::default();
    }
    for variant in SurfaceVariant::OUTLINED {
        draw_main(pass, pipeline, draws, groups, &mut bound, variant, DrawSet::Outlines, instance);
    }
    for variant in SurfaceVariant::DRAWS_THROUGH_HAIR {
        draw_main(pass, pipeline, draws, groups, &mut bound, variant, DrawSet::ThroughHair, instance);
    }
    if let Some(sky) = sky {
        bound.frame(pass, groups, FrameGroup::of(MaterialFamily::Sky));
        sky(pass);
    }
    // The sky's pipeline bound its own groups 2 and 3; mesh draws bind their family's group 2
    // again, and group 3 per draw.
    bound.scene = None;
    for variant in SurfaceVariant::TRANSPARENT {
        let set = DrawSet::Surfaces;
        draw_main(pass, pipeline, draws, groups, &mut bound, variant, set, instance);
    }
    if let Some(water) = water {
        water(pass);
        bound = Bound::default();
    }
    if let Some(cards) = cards {
        draw_cards(pass, pipeline, draws, groups, &mut bound, cards);
    }
}

/// What the main pass draws of the world beside its meshes ([`draw_main_pass_with_decals`]): its ground, after the
/// opaque anime character surfaces, and its ground decals, after the opaque and alpha-tested surfaces.
pub(crate) struct MainPassWorld<'a> {
    pub ground: Option<&'a dyn Fn(&mut wgpu::RenderPass<'_>)>,
    pub decals: Option<&'a dyn Fn(&mut wgpu::RenderPass<'_>)>,
}

/// What the main pass draws last, after its transparent surfaces ([`draw_main_pass_with_decals`]): the water,
/// then the fog cards with their scene group.
pub(crate) struct MainPassLast<'a> {
    pub water: Option<&'a dyn Fn(&mut wgpu::RenderPass<'_>)>,
    pub cards: Option<(&'a wgpu::BindGroup, &'a [DrawRef])>,
}

/// The fog cards, back to front in `order`, with their scene group `group`, which holds the depth they fade
/// against: the main pass's last draws, or a pass of their own after it where the main pass writes the
/// stencil of the depth they sample (M6 F5).
fn draw_cards<'p>(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &MainPassPipeline<'p>,
    draws: &MeshDraws<'_>,
    groups: MeshGroups<'_>,
    bound: &mut Bound,
    (group, order): (&wgpu::BindGroup, &[DrawRef]),
) {
    if order.is_empty() {
        return;
    }
    bound.frame(pass, groups, FrameGroup::of(MaterialFamily::FogCard));
    pass.set_bind_group(2, group, &[]);
    let card = |format| match pipeline(format, SurfaceVariant::FOG_CARD, DrawSet::Surfaces) {
        Some(DrawThrough::One(pipeline)) => pipeline,
        Some(DrawThrough::Both(_)) => unreachable!("fog cards write no depth to draw after a count"),
        None => panic!("built when a fog card draw was added"),
    };
    draws.draw_ordered(pass, MeshPass::Main, SurfaceVariant::FOG_CARD, order, card);
}

/// The main pass's own pipeline for `set` of `variant`'s draws in `format`, built when the draws
/// were added: for `depth`, its surfaces' and hulls' `Equal` twins under [`MainDepth::FromPrepass`]
/// (M5 D10). Eyes through hair are only for the draws whose material draws through: a face or eye
/// variant with none has no pipeline for it, and nothing to draw.
fn main_pass_pipeline(
    pipelines: &Pipelines,
    format: PositionFormat,
    variant: SurfaceVariant,
    set: DrawSet,
    depth: MainDepth,
) -> Option<&wgpu::RenderPipeline> {
    let mesh = pipelines.mesh(format).expect("built when a mesh in this format was uploaded");
    match set {
        DrawSet::Surfaces => {
            Some(mesh.surface_at(variant, depth).expect("built when a draw of this variant was added"))
        }
        DrawSet::Outlines => {
            Some(mesh.outline_at(variant, depth).expect("built when a draw of this variant was added"))
        }
        DrawSet::ThroughHair => mesh.through_hair(variant),
    }
}

/// Draws `set` of the main pass's draws of `variant` that `instance` picks, static
/// meshes per format and then the skinned and morphed ones, each group through the pipeline
/// `pipeline` gives, if any. Binds the variant's family's frame and scene groups first unless
/// `bound` says they are bound already, and only if the variant has draws.
#[expect(clippy::too_many_arguments, reason = "the pass's shared state, then what to draw of it")]
fn draw_main<'p>(
    pass: &mut wgpu::RenderPass<'_>,
    pipeline: &MainPassPipeline<'p>,
    draws: &MeshDraws<'_>,
    groups: MeshGroups<'_>,
    bound: &mut Bound,
    variant: SurfaceVariant,
    set: DrawSet,
    instance: impl Fn(Pick) -> bool + Copy,
) {
    if !draws.has_any(variant) {
        return;
    }
    bound.family(pass, groups, variant.shading);
    // Foliage reads its own stream too.
    let kind = variant.shading.main_pass();
    for format in PositionFormat::ALL {
        if draws.has_static(format, variant)
            && let Some(through) = pipeline(format, variant, set)
        {
            match through {
                DrawThrough::One(pipeline) => {
                    draws.set_pipeline(pass, pipeline);
                    draws.draw_static_where(pass, kind, format, variant, set, instance);
                }
                DrawThrough::Both(pipelines) => {
                    draws.draw_static_through_where(pass, kind, format, variant, set, instance, &pipelines);
                }
            }
        }
    }
    if draws.has_deformed(variant)
        && let Some(through) = pipeline(PositionFormat::Float32, variant, set)
    {
        match through {
            DrawThrough::One(pipeline) => {
                draws.set_pipeline(pass, pipeline);
                draws.draw_deformed_where(pass, kind, variant, set, instance);
            }
            DrawThrough::Both(pipelines) => {
                draws.draw_deformed_through_where(pass, kind, variant, set, instance, &pipelines);
            }
        }
    }
}

/// How far `wind` carries foliage mesh `record` past its bounds: its materials' reach
/// (`foliage::WindPush::margin`), 0 for every other mesh. Shadow casters' culling and the main view's
/// grow foliage's bounds by it.
///
/// `region` holds every point the mesh's plant samples the local air at (its world bounds and its root): only the
/// volumes meeting it pad it (M6 Y1c).
fn wind_margin(materials: &Materials, record: &MeshRecord, wind: &WindPush, region: &Sphere) -> f32 {
    if record.foliage.is_none() {
        return 0.0;
    }
    wind.margin(wind_air(materials, record), wind.held(region))
}

/// How far foliage mesh `record`'s materials reach at unit wind (`foliage::wind_reach`), 0 for every other mesh:
/// what its margin multiplies.
fn wind_air(materials: &Materials, record: &MeshRecord) -> f32 {
    if record.foliage.is_none() {
        return 0.0;
    }
    record
        .slots
        .iter()
        .filter_map(|slot| materials.foliage_wind(slot.material.handle))
        .map(foliage::wind_reach)
        .fold(0.0, f32::max)
}

/// Checks a material a mesh embeds, before anything is uploaded: valid, of a family meshes draw
/// with, and naming no textures (importers make no texture assets, so none could be bound).
fn check_embedded(material: &ArchivedMaterial) -> Result<(), RenderError> {
    material.validate()?;
    if !MESH_FAMILIES.contains(&material.family) {
        return Err(RenderError::NotDrawable(material.family));
    }
    let mut slots = material.family.texture_slots().iter().zip(material.textures.iter());
    match slots.find_map(|(desc, binding)| Some((desc, binding.texture()?))) {
        Some((desc, id)) => Err(RenderError::MissingTexture { slot: desc.name, id }),
        None => Ok(()),
    }
}

/// Checks that a mesh drawing with materials of `families` can draw foliage: only a static mesh
/// with a foliage stream can (see the [`foliage`] module).
fn check_foliage(
    mesh: &ArchivedMesh,
    families: impl IntoIterator<Item = MaterialFamily>,
) -> Result<(), RenderError> {
    if !families.into_iter().any(|family| family == MaterialFamily::Foliage) {
        return Ok(());
    }
    check_foliage_stream(
        mesh.skin.is_some() || !mesh.morph_targets.is_empty(),
        !mesh.streams.foliage_bytes().is_empty(),
    )
}

fn check_foliage_stream(deformed: bool, has_foliage: bool) -> Result<(), RenderError> {
    if deformed {
        return Err(RenderError::DeformedFoliage);
    }
    if !has_foliage {
        return Err(RenderError::NoFoliageStream);
    }
    Ok(())
}

/// Draws the character prepass's surfaces of `draws`, whose list holds the listed characters' alone:
/// every part but hair, then hair, each the opaque, alpha-tested and two-sided surfaces through their
/// pipelines ([`Renderer::record`] says why), `prepasses`' of each format: the character prepass's own,
/// or the scene prepass's character section's (M6 F4). Groups 1 and 2 and the index buffer must be bound.
fn draw_character_prepass(
    pass: &mut wgpu::RenderPass<'_>,
    pipelines: &Pipelines,
    draws: &MeshDraws<'_>,
    prepasses: for<'p> fn(&'p MeshPipelines) -> [PrepassDraws<'p>; MeshPipelines::CHARACTER_PREPASSES],
) {
    draws.count_left_out();
    let set = DrawSet::Surfaces;
    for prepass in 0..MeshPipelines::CHARACTER_PREPASSES {
        for format in PositionFormat::ALL {
            let Some(mesh) = pipelines.mesh(format) else { continue };
            let (pipeline, kind, variants) = prepasses(mesh)[prepass];
            if variants.iter().any(|&variant| draws.has_static(format, variant)) {
                draws.set_pipeline(pass, pipeline.expect("built with the variants' surfaces"));
                for &variant in variants {
                    draws.draw_static(pass, kind, format, variant, set);
                }
            }
        }
        if let Some(mesh) = pipelines.mesh(PositionFormat::Float32) {
            let (pipeline, kind, variants) = prepasses(mesh)[prepass];
            if variants.iter().any(|&variant| draws.has_deformed(variant)) {
                draws.set_pipeline(pass, pipeline.expect("built with the variants' surfaces"));
                for &variant in variants {
                    draws.draw_deformed(pass, kind, variant, set);
                }
            }
        }
    }
}

/// Begins a prepass's render pass: `depth` and the `colors` cleared, all stored.
fn begin_prepass<'p>(
    ctx: &'p mut PassContext<'_>,
    label: &'static str,
    depth: TextureId,
    colors: &[Option<TextureId>],
    labels: bool,
) -> wgpu::RenderPass<'p> {
    let color_attachments: [Option<wgpu::RenderPassColorAttachment<'_>>; 4] = std::array::from_fn(|index| {
        colors.get(index).copied().flatten().map(|color| wgpu::RenderPassColorAttachment {
            view: ctx.view(color),
            depth_slice: None,
            resolve_target: None,
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::TRANSPARENT),
                store: wgpu::StoreOp::Store,
            },
        })
    });
    // The scene prepass's depth has the main pass's tie bit beside it where that pass may test `Equal`
    // (M6 F5): cleared and stored with the depth, which nothing here tests.
    let format = ctx.texture(depth).format();
    let depth_stencil_attachment = Some(wgpu::RenderPassDepthStencilAttachment {
        view: ctx.attachment_view(depth),
        depth_ops: Some(wgpu::Operations { load: wgpu::LoadOp::Clear(0.0), store: wgpu::StoreOp::Store }),
        stencil_ops: tie_stencil_ops(format, wgpu::StoreOp::Store),
    });
    let timestamp_writes = ctx.timestamp_writes();
    ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label: labels.then_some(label),
        color_attachments: &color_attachments[..colors.len()],
        depth_stencil_attachment,
        timestamp_writes,
        ..Default::default()
    })
}

/// Copies `bytes` to the start of `target` through the staging belt. Empty uploads are skipped.
fn upload(
    belt: &mut wgpu::util::StagingBelt,
    encoder: &mut wgpu::CommandEncoder,
    target: &wgpu::Buffer,
    bytes: &[u8],
) {
    buffer::stage(belt, encoder, target, 0, bytes);
}

/// What group 0 binds, by owner (the crate docs' binding table).
#[derive(Clone, Copy)]
pub(crate) struct FrameBindings<'a> {
    pub uniforms: &'a wgpu::Buffer,
    pub lights: &'a Lights,
    pub characters: &'a Characters,
    pub shadows: &'a Shadows,
    pub character_prepass: &'a CharacterPrepassTargets,
    pub ambient: &'a Ambient,
    /// The shelter map (M6 W6's `ShelterTexture`), which the world's wet surfaces read (M6 W7).
    pub shelter: &'a wgpu::TextureView,
    /// Deep snow's press as the cover's pipelines read it (M6 V8b, the [`trenches`](crate::trenches) module).
    pub snow_trenches: &'a wgpu::Buffer,
    /// Whether an inset's view binds these (M6 V12): its receivers take no storm deck's shadow, nor the main view's
    /// ambient occlusion.
    pub inset: bool,
    /// The traced reflections (M6 W10), which the world's wet surfaces read on a renderer that traces them: the
    /// transparent stand-in elsewhere.
    pub screen_reflections: &'a wgpu::TextureView,
}

/// Group 0's bind groups, one per [`FrameGroup`] (M5 L1): each binds its part of the same
/// resources, and the pipelines of a family bind their family's ([`FrameGroup::of`]).
#[derive(Debug)]
pub(crate) struct FrameBindGroups([wgpu::BindGroup; FrameGroup::ALL.len()]);

impl FrameBindGroups {
    pub(crate) fn get(&self, group: FrameGroup) -> &wgpu::BindGroup {
        &self.0[group.index()]
    }
}

pub(crate) fn create_frame_bind_groups(
    device: &wgpu::Device,
    layouts: &Layouts,
    bindings: FrameBindings<'_>,
) -> FrameBindGroups {
    let FrameBindings {
        uniforms: frame_uniforms,
        lights,
        characters,
        shadows,
        character_prepass,
        ambient,
        shelter,
        snow_trenches,
        inset,
        screen_reflections,
    } = bindings;
    let [shadow_uniforms, cascades, atlas, sampler] = shadows.frame_entries(inset);
    let [character_depth, character_ids, character_sampler] = character_prepass.frame_entries();
    let [
        ambient_uniforms,
        probe_atlas,
        bricks,
        reflection,
        occlusion,
        ambient_sampler,
        probe_cubes,
        probe_cells,
        probe_uniforms,
    ] = ambient.frame_entries(inset);
    let entries = [
        wgpu::BindGroupEntry { binding: 0, resource: frame_uniforms.as_entire_binding() },
        wgpu::BindGroupEntry { binding: 1, resource: lights.light_buffer().as_entire_binding() },
        wgpu::BindGroupEntry { binding: 2, resource: lights.list_buffer().as_entire_binding() },
        lights.capsule_bins().frame_entry(),
        wgpu::BindGroupEntry {
            binding: frame_binding::CHARACTERS,
            resource: characters.buffer().as_entire_binding(),
        },
        shadow_uniforms,
        cascades,
        atlas,
        sampler,
        character_depth,
        character_ids,
        character_sampler,
        ambient_uniforms,
        probe_atlas,
        bricks,
        reflection,
        occlusion,
        ambient_sampler,
        probe_cubes,
        probe_cells,
        probe_uniforms,
        wgpu::BindGroupEntry {
            binding: frame_binding::SHELTER,
            resource: wgpu::BindingResource::TextureView(shelter),
        },
        wgpu::BindGroupEntry {
            binding: frame_binding::SCREEN_REFLECTIONS,
            resource: wgpu::BindingResource::TextureView(screen_reflections),
        },
        wgpu::BindGroupEntry {
            binding: frame_binding::SNOW_TRENCHES,
            resource: snow_trenches.as_entire_binding(),
        },
    ];
    FrameBindGroups(FrameGroup::ALL.map(|group| {
        let entries: Vec<wgpu::BindGroupEntry<'_>> =
            entries.iter().filter(|entry| group.binds(entry.binding)).cloned().collect();
        device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("frame"),
            layout: layouts.frame(group),
            entries: &entries,
        })
    }))
}

/// Group 2 per [`MESH_FAMILIES`] entry, for that family's pipelines: the instances and the
/// family's materials, for fog cards the stand-in for the depth they fade against (frames that
/// read the prepass's bind a group of their own, `fog::CardGroupCache`), for foliage the wind and
/// grass's trail, and for anime characters the sky cube (M1 C7); a set for each of the trail's two
/// textures holding the frame's trail (M6 V8c, `GrassTrail::current`).
/// The shared prepass and caster pipelines bind the
/// anime character family's.
fn create_scene_bind_groups(
    device: &wgpu::Device,
    layouts: &Layouts,
    scene: &GpuScene,
    materials: &Materials,
    fog_cards: &FogCards,
    wind: &GpuWind,
    trail: &crate::grass_trail::GrassTrail,
) -> [[wgpu::BindGroup; MESH_FAMILIES.len()]; 2] {
    let trail = trail.bindings();
    [0, 1].map(|current| {
        std::array::from_fn(|group| {
            let family = MESH_FAMILIES[group];
            let mut entries = vec![
                wgpu::BindGroupEntry { binding: 0, resource: scene.instance_buffer().as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: materials.buffer(family).as_entire_binding() },
            ];
            match family {
                MaterialFamily::FogCard => entries.push(wgpu::BindGroupEntry {
                    binding: FOG_CARD_DEPTH_BINDING,
                    resource: wgpu::BindingResource::TextureView(fog_cards.stand_in()),
                }),
                MaterialFamily::Foliage => {
                    let resource = wind.buffer().as_entire_binding();
                    entries.push(wgpu::BindGroupEntry { binding: FOLIAGE_WIND_BINDING, resource });
                    // Grass's interaction buffer (M6 W15b), which entity foliage's vertex stages read.
                    entries.extend(trail.entries(current));
                }
                _ => {}
            }
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(family.name()),
                layout: &layouts.scene[group],
                entries: &entries,
            })
        })
    })
}

mod tier_change;

pub use tier_change::{TierBuild, TierRefused};

/// Walks the draw list's character draws, its commands in every format and its deformed draws: `visit` takes each
/// one's material record and instance slot, and ends the walk by returning false (M6 W10).
fn character_draws(
    list: &DrawList,
    materials: &Materials,
    mut visit: impl FnMut(&MaterialRecord, u32) -> bool,
) {
    for variant in SurfaceVariant::ALL {
        if !matches!(variant.shading, Shading::Character(_)) {
            continue;
        }
        let commands = list.commands.iter().flat_map(|commands| &commands[variant.index()]);
        let draws = commands
            .map(|command| (command.material, command.slot))
            .chain(list.deformed[variant.index()].iter().map(|draw| (draw.material, draw.slot)));
        for (material, slot) in draws {
            if let Some(record) = materials.record(material)
                && !visit(record, slot)
            {
                return;
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// A renderer moves by value through `Result`s and its holders while the app starts, so each of
    /// those frames near `main` holds copies of it, and iOS gives that thread 1 MiB. At 45 KiB, a
    /// plain capture had used about 500 KiB before it reached the first pipeline. The fields that
    /// took most of it are boxed: box the next one rather than raise this.
    #[test]
    fn a_renderer_is_small_enough_to_move_on_the_main_thread() {
        let size = size_of::<Renderer>();
        assert!(size <= 24 * 1024, "a renderer takes {size} bytes");
    }

    #[test]
    fn scaled_sizes_round_per_side_and_stay_in_the_target() {
        assert_eq!(scaled_size((1920, 1080), 1.0), (1920, 1080), "scale 1 is the target's size");
        assert_eq!(scaled_size((1920, 1080), 0.7), (1344, 756));
        // Odd sizes round to the nearest pixel, halves away from zero.
        assert_eq!(scaled_size((641, 361), 0.5), (321, 181));
        assert_eq!(scaled_size((3, 1), 0.5), (2, 1), "never below one pixel");
        assert_eq!(scaled_size((1000, 100), 0.1), (250, 25), "clamped to the minimum scale");
        assert_eq!(scaled_size((640, 360), 1.5), (640, 360), "never above the target");
        assert_eq!(scaled_size((640, 360), f32::NAN), (640, 360));
        assert_eq!(scaled_size((0, 0), 0.5), (1, 1));
    }
}
