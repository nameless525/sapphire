//! Quality tiers (spec §3.1, §5.12 "Quality tiers", M1 R6): the tier table, choosing a tier for
//! the device, and the render scale every frame, which dynamic resolution can lower.
//!
//! # The table
//!
//! `tiers.ron`, next to this crate's manifest, is a [`TierTable`] document (schema 1) holding one
//! [`QualityTier`] for each tier of spec §3.1: Desktop-High, Desktop-Low, Mobile-High and
//! Mobile-Low. It is compiled into the renderer ([`TierTable::shipped`]) rather than cooked into
//! content: the app can't draw a frame without a tier, and a table in the binary can't be
//! missing, stale or unreadable on a device, while a unit test proves it parses and validates.
//! Hot reload and live link (A8, A9) can later hand an edited table to [`TierTable::from_ron`],
//! which validates it the same way; a [`TierTable`] is valid however it was made.
//!
//! Active knobs name the package that reads them. Drawn from today:
//!
//! - **Render scale** ([`Resolution`]): the scene's size as a fraction of the output, capped in
//!   height (§3.1's internal resolutions: 1440 rows on Desktop-High, 1080 on Desktop-Low, "~1280×590
//!   → native" on any phone), and the floor dynamic resolution may lower it to.
//!   [`Quality::render_scale`] turns it into [`Renderer::set_render_scale`](crate::Renderer::set_render_scale)
//!   every frame.
//! - **Antialiasing** ([`Antialiasing`], M1 R7): temporal AA with MSAA off on the desktop tiers,
//!   whose resolve also upsamples to the output; 4× MSAA kept in tile memory on phones.
//! - **MSAA and temporal AA, bloom levels, the light path, the light budget, the sky** (its
//!   cube's size and update rate, and the cirrus layer, M1 W2), **the environment shader's
//!   specular model** (M1 W4) and where it reads a probe grid (per pixel or per vertex, M1 W5),
//!   **the shadows** (cascades, their resolution, distance and
//!   caching, the characters' maps or capsules and the filter, M1 R4; the latch on the key
//!   light's steps, M6 S1), **the screen effects'
//!   cost** (the radial blur's taps, [`PostEffectSettings`], M1 P3), **foliage** (its wind
//!   levels, alpha-to-coverage and translucency, M1 W6), **ambient occlusion** (capsule AO, and
//!   GTAO's slices, steps and radius) **and the reflection cube's size** (M1 W5):
//!   [`QualityTier::render_settings`], which a renderer is created with. The player's settings
//!   can turn the shadows off ([`QualitySettings::shadows`]) and choose the ambient occlusion
//!   ([`QualitySettings::ambient_occlusion`]).
//! - **Frame rate and GPU frame budget** (§3.1): dynamic resolution's targets.
//!
//! The player's settings can also shed [`OptionalPass`]es, each a step of what the tier draws that
//! the look can spare (GTAO, the cirrus, a wind level, half the sky's face rate, a bloom level):
//! [`QualitySettings::shed`], with the renderer, and the sandbox's `--shed`.
//!
//! # The thermal ladder
//!
//! Each tier lists the rungs it gives up when the device runs hot or the GPU can't hold its budget
//! ([`QualityTier::ladder`], M4 T2): a lower render scale, optional passes off in place, a frame-rate
//! cap, and last a lower tier. [`Quality::follow_heat`] runs the tier's [`Ladder`] every frame from the
//! platform's [`ThermalReading`] and dynamic resolution's pressure; [`ladder`] has the controller.
//!
//! One more knob is a cvar rather than a tier's: `r.outline_distance`, a scale on every
//! material's outline LOD cutoff (M1 C4), for tuning and profiling ([`Quality::outline_distance`];
//! the sandbox's `--outline-distance`). Every tier draws the same lines today, within its budget.
//!
//! The zone texture pool ([`QualityTier::texture_pool_mib`], §3.4) is the stage's rather than the
//! renderer's: the asset server's texture budget on the tier (M5 M2), 2,560 MiB on the desktop tiers, 600
//! on Mobile-High and 400 on Mobile-Low. So is the most encoders a frame records into
//! ([`QualityTier::max_encoders`], M6 J3), the graph executor's: 6 on the desktops, 4 and 3 on the phones.
//!
//! Plain data until their packages read them: volumetric fog (after W3's distance and height fog,
//! which every tier has), screen-space environment outlines (the desktop option beside C4's
//! character hulls, which no M1 package builds) and the particle cap (`sapphire_vfx`, M2). The LOD
//! bias is the levels of detail's allowance exponent since M5 D4 ([`QualityTier::lod_bias`]). The
//! frame rate is also what frame pacing (§6.2, F7) will hold.
//!
//! # Choosing a tier
//!
//! A [`DeviceProfile`] (the device class, the GPU's kind, API, vendor and name from [`GpuCaps`], and
//! the RAM) is matched against each tier's `select_when` rules: a device gets the highest tier of its
//! class whose rules it meets, and each class's lowest tier has none, so every device gets one. A
//! desktop adapter the [`GpuTable`] knows (`gpus.ron`, M4 T4; [`gpus`]) takes no higher than its
//! family's ceiling, so an old or low-end GPU with plenty of RAM isn't Desktop-High; a handheld PC
//! takes its class's lowest. [`TierTable::select`] says which of these chose ([`SelectedBy`]), and
//! [`Quality::new`] logs it. Never by OS (rule R7). Three sources override it, in this order:
//!
//! 1. the `r.tier` cvar, unless `auto` (development builds, from the overlay);
//! 2. the player's setting ([`QualitySettings::tier`]; the sandbox's `--tier`);
//! 3. the device's tier.
//!
//! Any tier runs on any device, so mobile tiers can be previewed on a desktop. A renderer is
//! created with its tier's settings. The game changes tier in place (M4 T3): the new tier's
//! renderer builds on the warm-up pool ([`Renderer::build_tier`](crate::Renderer::build_tier)), and
//! [`Renderer::take_tier`](crate::Renderer::take_tier) swaps it in at a pause or a wipe, keeping every
//! mesh, material and instance, so no frame builds. The sandbox's `r.tier` still makes a new
//! renderer ([`Quality::update_tier`]), as device loss does.
//!
//! # Render scale and dynamic resolution
//!
//! Each frame [`Quality::render_scale`] takes the base scale (`r.render_scale` if set, else the
//! player's, else the tier's [`Resolution::base_scale`] for the output) and lets
//! [`DynamicResolution`] lower it, in 5% steps down to the tier's floor, to bring a GPU frame over
//! the tier's budget back under it (a phone's, once it makes frames late). Dynamic resolution is off by default here (`r.dynamic_resolution`,
//! [`QualitySettings::dynamic_resolution`]), and the game starts a phone with it on; while it is on, the
//! app turns on the frame graph's GPU timing ([`Quality::wants_gpu_timing`]). See [`dynamic`] for the controller.
//!
//! # Later milestones
//!
//! - **Selection by measurement:** the rules and the GPU table are a first heuristic from specs
//!   (spec §3's numbers are all Proposals); a startup benchmark, and measurements on the reference
//!   devices, would refine them.
//! - **A tier without a pause:** a tier change waits for a pause or a wipe, since the swap is a
//!   camera cut that starts temporal history and the shadows' caches again. Settings that build no
//!   pipeline, as the ladder's rungs already shed, could change mid-fight.
//! - **Shadows and ambient occlusion for the player:** the game's settings come from its settings
//!   screen and its save, not the command line, and change while it runs (M4 T3): its tier and
//!   dynamic resolution reach [`Quality::set_settings`]. Turning shadows off and choosing the
//!   ambient occlusion are still the sandbox's flags, and take effect only with a new tier's
//!   renderer.
//! - **Cheaper timing:** GPU timing costs about 50 µs of CPU and 100 allocations per frame on
//!   Metal (spec §5.12, M1 R6's cost), while dynamic resolution needs a few samples a second.
//!   Timing every few frames, a frame graph option, would cut that to a fraction.
//! - **A tuned controller:** per-tier bands and steps once devices are measured, and an
//!   upscaler's input range (R7) in place of a fixed floor.

pub mod dynamic;
pub mod gpus;
pub mod ladder;

use std::num::NonZeroU32;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use bevy_reflect::{Reflect, TypePath};
use sapphire_core::cvar::{AnyCvar, Cvar, CvarKind, CvarType, CvarValue};
use sapphire_core::target::FormFactor;
use sapphire_core::thermal::ThermalReading;
use sapphire_reflect::Versioned;
use sapphire_rhi::{GpuCaps, wgpu};
use sapphire_serialize::DocumentError;
use serde::{Deserialize, Serialize};

use crate::{
    AmbientOcclusion, BeamSettings, CharacterSwitches, CoverSurfaceSettings, CullingMode, CullingThresholds,
    DepthOfFieldSettings, DistortionResolution, DrawRuns, EnvironmentSettings, FieldSettings,
    FogVolumeSettings, FogVolumeSkip, FoliageSettings, GlareSettings, GrassTrailSettings, GtaoSettings,
    HalfPrecision, IceSurfaceSettings, InsetSettings, LOG_TARGET, LevelSettings, LevelsMode, LightPath,
    MAX_BLOOM_LEVELS, MAX_LIGHTS, MIN_RENDER_SCALE, MainDepth, Msaa, PostEffectSettings, PostVariants,
    PrecipitationSettings, RainSurfaceSettings, ReflectionSettings, RenderSettings, ResolveOutputs,
    ScreenReflections, ShadowSettings, SkySettings, SnowPressSettings, TemporalUpscaler, Upscaler,
    UpscalerFallback, WaterSettings, WindSettings, renderer::HALF_UPSCALE_NEEDS_EDGE, scaled_size,
    terrain::TerrainSettings,
};
pub use dynamic::{
    DynamicResolution, DynamicResolutionStats, FrameTiming, Pressure, ResolutionBudget, ResolutionSignal,
};
pub use gpus::{GpuFamily, GpuTable, GpuTableError, GpuVendor};
pub use ladder::{Cause, Ladder, LadderState, LadderStats, LadderStep, Rung};

/// The shipped table (see the module docs).
const SHIPPED: &str = include_str!("../tiers.ron");

/// The quality tiers of spec §3.1. They order lowest first within each class.
#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum TierId {
    MobileLow,
    MobileHigh,
    DesktopLow,
    DesktopHigh,
}

impl TierId {
    pub const ALL: [Self; 4] = [Self::DesktopHigh, Self::DesktopLow, Self::MobileHigh, Self::MobileLow];

    /// The class of device the tier is made for.
    pub fn class(self) -> FormFactor {
        match self {
            Self::DesktopHigh | Self::DesktopLow => FormFactor::Desktop,
            Self::MobileHigh | Self::MobileLow => FormFactor::Mobile,
        }
    }

    /// The lowest tier of `class`, which every device of the class qualifies for.
    pub fn lowest(class: FormFactor) -> Self {
        match class {
            FormFactor::Desktop => Self::DesktopLow,
            FormFactor::Mobile => Self::MobileLow,
        }
    }

    /// The tier a boot falls back to when a renderer can't be built at this one (M4 H9): the next lower of its
    /// class, Desktop-High to Desktop-Low and Mobile-High to Mobile-Low. None below a class's lowest.
    pub fn lower(self) -> Option<Self> {
        match self {
            Self::DesktopHigh => Some(Self::DesktopLow),
            Self::MobileHigh => Some(Self::MobileLow),
            Self::DesktopLow | Self::MobileLow => None,
        }
    }

    /// This tier, or `ceiling` where that's a lower tier of its class: what a device that couldn't build a
    /// tier gets in its place ([`QualitySettings::ceiling`]).
    pub fn under(self, ceiling: Option<Self>) -> Self {
        match ceiling {
            Some(ceiling) if ceiling.class() == self.class() && ceiling < self => ceiling,
            _ => self,
        }
    }

    /// The spec's name: `Desktop-High`.
    pub fn name(self) -> &'static str {
        match self {
            Self::DesktopHigh => "Desktop-High",
            Self::DesktopLow => "Desktop-Low",
            Self::MobileHigh => "Mobile-High",
            Self::MobileLow => "Mobile-Low",
        }
    }

    /// How cvars and the command line spell it: `desktop-high`.
    pub fn key(self) -> &'static str {
        match self {
            Self::DesktopHigh => "desktop-high",
            Self::DesktopLow => "desktop-low",
            Self::MobileHigh => "mobile-high",
            Self::MobileLow => "mobile-low",
        }
    }

    /// The tier [`Self::key`] spells, ignoring case.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|tier| tier.key().eq_ignore_ascii_case(key))
    }
}

impl std::fmt::Display for TierId {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.name())
    }
}

/// One tier's knobs (spec §5.12 "Quality tiers"). All numbers are Proposals until M2 measures
/// the reference devices (spec §3).
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct QualityTier {
    pub id: TierId,
    /// Devices that qualify, any rule matching; empty for each class's lowest tier, which every
    /// device of the class gets.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub select_when: Vec<TierRule>,
    /// Frames per second the tier is built for (§3.1): dynamic resolution's frame-time target,
    /// and the rate frame pacing holds (§6.2, M1 F7).
    pub frame_rate: u32,
    /// The GPU frame budget in milliseconds (§3.1), which dynamic resolution brings frames under.
    pub gpu_frame_ms: f32,
    pub resolution: Resolution,
    pub antialiasing: Antialiasing,
    /// Bloom's levels below the scene's size ([`RenderSettings::bloom_levels`]).
    pub bloom_levels: u32,
    /// How local lights are listed ([`RenderSettings::light_path`]).
    pub light_path: LightPath,
    /// The most local lights a frame draws ([`RenderSettings::max_lights`]; §3.4).
    pub max_lights: u32,
    /// The key light's shadows: cascades and characters' own shadows (M1 R4,
    /// [`RenderSettings::shadows`]).
    pub shadows: ShadowSettings,
    /// Capsule AO and GTAO (M1 W5, [`RenderSettings::ambient_occlusion`]).
    pub ambient_occlusion: AmbientOcclusion,
    /// Froxel fog over the distance and height fog every tier has (M6 V14a, [`RenderSettings::froxels`]), in zones
    /// that opt in: the desktops'. Its kill line takes it out of `tiers.ron` if it fails.
    pub volumetric_fog: bool,
    /// Reserved for a screen-space edge pass for the environment. This has no effect on
    /// characters' inverted-hull outlines.
    #[serde(default)]
    pub screen_space_outlines: bool,
    /// The zone texture pool in MiB (§3.4): the textures' residency budget the stage gives the asset
    /// server on this tier (M5 M2). The renderer doesn't read it.
    pub texture_pool_mib: u32,
    /// KiB of texture levels a frame may write raising textures while they stream (M5 M5): what the stage
    /// hands [`crate::Renderer::set_mip_budget`]. The first raise of a frame goes whatever its size. The
    /// renderer doesn't read it. `tiers.ron`'s values are placeholders until the district's timed walks
    /// choose them.
    pub texture_raise_kib: u32,
    /// The most command encoders a frame's graph records into at once (M6 J3): what the stage hands
    /// [`GraphExecutor::set_max_encoders`](crate::graph::GraphExecutor::set_max_encoders), beside the frame's
    /// passes and the compute pool's workers, which also bound it. Command buffers submit in the plan's order
    /// however many there are, so it moves no picture. The renderer doesn't read it.
    pub max_encoders: u32,
    /// Reserved for live GPU particles. CPU effects use the budget table in `sapphire_vfx`.
    /// The active GPU limit is [`Self::stateless_particles`].
    #[serde(default)]
    pub max_particles: u32,
    /// Stateless particles drawn at most (M6 N8b, spec §3.3's proposed row; the renderer's `vfx::stateless`):
    /// the slots the frame's stateless instances draw, the nearest instances' first, the farthest left out and
    /// counted past it ([`RenderSettings::stateless_particles`]).
    pub stateless_particles: u32,
    /// Ambient motes at most (M6 V9, spec §3.4's proposed row; `sapphire_world::ambience`): what a zone's
    /// ambience lays about the eye, the kinds' whole copies nearest and most specific first. The stage reads it
    /// with the tier's world (`Scene::set_world_tier`), beside its row of the world's effects; the renderer doesn't,
    /// so it's no render setting.
    pub ambient_motes: u32,
    /// The most footprints the stage's pool holds (M6 V7): a print laid when it's full replaces the oldest. The
    /// stage reads it with the tier's world (`Scene::set_world_tier`), as it does the ambient motes; the renderer
    /// draws whatever stamps a frame lists and doesn't, so it's no render setting.
    pub footprints: u32,
    /// Whether a zone's far dressing is placed (M6 W22b, `ZonePresentation::far`): its far rocks and landmarks,
    /// placed everywhere but Mobile-Low, so one phone cook serves both phones and Mobile-Low draws fewer rocks. The
    /// stage reads it when a zone opens (`stream_settings`); the renderer draws what's placed and doesn't, so it's no
    /// render setting.
    pub far_dressing: bool,
    /// The levels of detail's allowance exponent (M5 D4, the `levels` module): a level is good
    /// enough when its error covers at most 2^`lod_bias` output pixels, so positive picks coarser
    /// levels sooner ([`RenderSettings::levels`]). The ladder's
    /// [`Rung::LodBias`] adds to it.
    pub lod_bias: f32,
    /// The sky's cube size and update rate and its cirrus layer ([`RenderSettings::sky`]). A
    /// table without it gets the desktop tiers' sky.
    #[serde(default)]
    pub sky: SkySettings,
    /// The environment shader's specular model and where it reads a probe grid
    /// ([`RenderSettings::environment`]). A table without it gets the desktop tiers' full
    /// specular and per-pixel grid.
    #[serde(default)]
    pub environment: EnvironmentSettings,
    /// What the screen effects spend ([`RenderSettings::post_effects`], M1 P3). A table without
    /// it gets Desktop-Low's.
    #[serde(default)]
    pub post_effects: PostEffectSettings,
    /// Foliage's wind levels, alpha-to-coverage and translucency ([`RenderSettings::foliage`]).
    /// A table without it gets the desktop tiers' foliage.
    #[serde(default)]
    pub foliage: FoliageSettings,
    /// How many of the wind field's volumes its readers take, on the GPU and the CPU (M6 Y1,
    /// [`RenderSettings::wind`]). A table without it gets the desktop tiers' every volume.
    #[serde(default)]
    pub wind: WindSettings,
    /// How much rain, snow, hail and dust fall (M6 W6 and Y5, [`RenderSettings::precipitation`]). A table
    /// without it gets Desktop-High's.
    #[serde(default)]
    pub precipitation: PrecipitationSettings,
    /// The light beams' slots of view (M6 V10, [`RenderSettings::beams`]). A table without it gets
    /// Desktop-High's.
    #[serde(default)]
    pub beams: BeamSettings,
    /// The water surface's tier (M6 W3b, [`RenderSettings::water`]). A table without it gets the desktops'.
    #[serde(default)]
    pub water: WaterSettings,
    /// The foliage field's level distances and draw cap (M6 G2a,
    /// [`RenderSettings::foliage_field`]). A table without it gets the desktops'.
    #[serde(default)]
    pub foliage_field: FieldSettings,
    /// Grass's interaction buffer (M6 W15b, [`RenderSettings::grass_trail`]). A table without it gets the
    /// desktops'.
    #[serde(default)]
    pub grass_trail: GrassTrailSettings,
    /// Deep snow's press in that buffer (M6 V8a, [`RenderSettings::snow_press`]). A table without it gets the
    /// desktops'.
    #[serde(default)]
    pub snow_press: SnowPressSettings,
    /// How terrain draws (M6 W13a, [`RenderSettings::terrain`]). A table without it gets the desktop tiers'.
    #[serde(default)]
    pub terrain: TerrainSettings,
    /// How many local fog volumes a frame draws, and whether they thin with height (M6 V2,
    /// [`RenderSettings::fog_volumes`]), and how many lights lift a dark one (M6 V3). A table without it gets the
    /// desktop tiers' eight and four.
    #[serde(default)]
    pub fog_volumes: FogVolumeSettings,
    /// What rain does to surfaces (M6 W7, [`RenderSettings::rain_surfaces`]). A table without it gets the
    /// desktop tiers'.
    #[serde(default)]
    pub rain_surfaces: RainSurfaceSettings,
    /// What the weather's cover draws (M6 V5, [`RenderSettings::cover_surfaces`]). A table without it gets the
    /// desktop tiers'.
    #[serde(default)]
    pub cover_surfaces: CoverSurfaceSettings,
    /// What ice draws (M6 V6, [`RenderSettings::ice_surfaces`]). A table without it gets the desktop tiers'.
    #[serde(default)]
    pub ice_surfaces: IceSurfaceSettings,
    /// The reflection cube a probe grid's environment specular reads (M1 W5,
    /// [`RenderSettings::reflections`]). A table without it gets the desktop tiers'.
    #[serde(default)]
    pub reflections: ReflectionSettings,
    /// How large 3D insets' pictures and scenes are (M3 U6, [`RenderSettings::inset`]). A table
    /// without it gets the desktop tiers'.
    #[serde(default)]
    pub inset: InsetSettings,
    /// What of depth of field it has (M5 L8, [`RenderSettings::depth_of_field`]). A table without it gets
    /// none.
    #[serde(default)]
    pub depth_of_field: DepthOfFieldSettings,
    /// How large its bends' offsets are (M5 L6, [`RenderSettings::distortion`]). A table without it gets none.
    #[serde(default)]
    pub distortion: DistortionResolution,
    /// Screen-space reflections' size (M6 W10, [`RenderSettings::screen_reflections`]). A table without it gets
    /// none.
    #[serde(default)]
    pub screen_reflections: ScreenReflections,
    /// The characters mirrored in water (M6 W11, [`RenderSettings::planar_reflection`]): Mobile-High's. A table
    /// without it mirrors none.
    #[serde(default)]
    pub planar_reflection: bool,
    /// Distance and size culling (M5 D3, [`RenderSettings::culling`]). A table without it culls by
    /// neither.
    #[serde(default)]
    pub culling: CullingThresholds,
    /// How a frame below render scale 1 reaches the output without temporal AA (M5 L14,
    /// [`RenderSettings::upscaler`]). A table without it gets bilinear.
    #[serde(default)]
    pub upscaler: Upscaler,
    /// Whether the main view and the insets draw the world's opaque surfaces in instanced runs too
    /// (M5 D2, [`DrawRuns::EveryViewOpaque`] in [`RenderSettings::draw_runs`]): the phones', whose
    /// 700 main-pass calls need it. On Metal it moves a few pixels at triangle edges by a code
    /// value or two, since an instanced call's derivatives there differ from a call an instance's;
    /// the desktop tiers leave it off and draw what `DrawRuns::Off` draws, byte for byte. A table
    /// without it leaves it off.
    #[serde(default)]
    pub opaque_runs: bool,
    /// Where the main pass takes its depth (M6 F5, [`RenderSettings::main_depth`]): its own, or the scene
    /// prepass's, testing `Equal` with a stencil bit that keeps exact ties as its own depth kept them, which
    /// composes with [`Self::opaque_runs`]. Taken only with temporal AA and one sample, and on a device with
    /// 32-bit depth and a stencil. A table without it keeps its own.
    #[serde(default)]
    pub main_depth: MainDepth,
    /// The choices for particular GPUs (M6 F5, P7): the first entry whose rule the device meets sets
    /// [`Self::main_depth`] and [`Self::opaque_runs`] in place of the tier's own, and [`Self::half_precision`]
    /// where it names one, so Apple's GPUs and the others can differ within one tier. One entry a family: the table
    /// refuses an entry an earlier one's rule leaves no device for ([`TierRule::covers`]). A table without it has none.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub by_gpu: Vec<GpuChoice>,
    /// Light shafts from a low sun (M5 L13, [`RenderSettings::shafts`]). A table without it draws none.
    #[serde(default)]
    pub shafts: bool,
    /// Eye adaptation within ±0.75 EV of the authored exposure (M6 V4, [`RenderSettings::adaptation`]). A table
    /// without it keeps the authored exposure alone.
    #[serde(default)]
    pub adaptation: bool,
    /// Glare's star about the brightest points (M6 V15, [`RenderSettings::glare`]). A table without it draws none.
    #[serde(default)]
    pub glare: GlareSettings,
    /// The shafts from the moon while the sun is down (M6 V10, [`RenderSettings::moon_shafts`]). A table without it
    /// draws them from the sun alone.
    #[serde(default)]
    pub moon_shafts: bool,
    /// Which programs build in half precision (M6 P7, [`RenderSettings::half_precision`]): the edge upscale, the
    /// anime character's colour assembly, both or neither, on a device with `shader_f16` (elsewhere none). A table
    /// without it builds none, as every shipped tier does until the timed sitting reads the kill lines.
    #[serde(default)]
    pub half_precision: HalfPrecision,
    /// Which temporal upscaler runs in the resolve's place (M6 W17a, [`RenderSettings::temporal_upscaler`]):
    /// temporal AA's own resolve, or MetalFX's temporal scaler where the device runs it, and only on a tier whose
    /// antialiasing is temporal. A table without it resolves with TAAU, as every shipped tier does.
    #[serde(default)]
    pub temporal_upscaler: TemporalUpscaler,
    /// The thermal ladder's rungs, from the top (M4 T2, [`ladder`]). A tier without them answers
    /// neither heat nor dynamic resolution's pressure.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub ladder: Vec<Rung>,
}

/// A tier's choices on the GPUs a rule names ([`QualityTier::by_gpu`]): the main pass's depth and runs (M6 F5), for
/// Apple silicon, say, whose hidden-surface removal already takes the opaque overdraw a depth-equal pass saves
/// elsewhere, and which programs build in half precision (M6 P7). A rule tells GPUs apart by kind and graphics API
/// alone: Apple's from Android's, but not an Adreno from a Mali.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[serde(deny_unknown_fields)]
#[type_path = "sapphire::render"]
pub struct GpuChoice {
    /// The GPUs it is for, matched as a tier's `select_when` rules match a device: by kind and graphics
    /// API (an integrated GPU on Metal is Apple silicon), never by OS.
    pub when: TierRule,
    /// In place of the tier's [`QualityTier::main_depth`].
    pub main_depth: MainDepth,
    /// In place of the tier's [`QualityTier::opaque_runs`].
    pub opaque_runs: bool,
    /// In place of the tier's [`QualityTier::half_precision`] where given (M6 P7); `None`, or left out, keeps the
    /// tier's own, so an entry written for the main pass alone changes nothing else.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub half_precision: Option<HalfPrecision>,
    /// In place of the tier's [`QualityTier::temporal_upscaler`] where given (M6 W17a): MetalFX on Apple's GPUs, say.
    /// `None`, or left out, keeps the tier's own.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub temporal_upscaler: Option<TemporalUpscaler>,
}

/// The scene's size relative to the output.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct Resolution {
    /// The scene's width and height as a fraction of the output's, in 0.25..=1.
    pub scale: f32,
    /// The most rows the scene renders: below `scale` on taller outputs, so the spec's internal
    /// resolutions hold on any display ("~1280×590 → native"; "1440p native, or 4K upscaled").
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub max_height: Option<u32>,
    /// Dynamic resolution's floor, as a fraction of the base scale, in 0.25..=1.
    pub dynamic_floor: f32,
}

impl Resolution {
    /// The base scale for an output `height` pixels tall: `scale`, lowered to fit `max_height`,
    /// and at least [`MIN_RENDER_SCALE`].
    pub fn base_scale(&self, height: u32) -> f32 {
        let fit = match self.max_height {
            Some(max) if height > max => max as f32 / height as f32,
            _ => 1.0,
        };
        self.scale.min(fit).clamp(MIN_RENDER_SCALE, 1.0)
    }
}

/// Edge antialiasing (spec §5.12; plan pillar 6). `tiers.ron` says why each class uses what.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct Antialiasing {
    /// Multisampling of the main pass: off on the desktop tiers, whose temporal AA resolves the
    /// edges; 4× on phones, kept in tile memory (transient attachments).
    pub msaa: Msaa,
    /// Temporal AA and upsampling with velocity and a responsive mask (M1 R7,
    /// [`RenderSettings::temporal`]): the desktop tiers.
    pub temporal: bool,
}

/// One way a device qualifies for a tier: it must meet every condition the rule sets.
#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub struct TierRule {
    /// The GPU is one of these kinds; empty: any.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub gpus: Vec<GpuKind>,
    /// The device runs one of these graphics APIs; empty: any. With the GPU's kind it names Apple
    /// silicon (an integrated GPU on Metal), whose adapters report no vendor.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backends: Vec<GpuBackend>,
    /// Physical RAM of at least this many MiB, where the spec's memory budgets (§3.1) apply.
    #[serde(default, skip_serializing_if = "is_zero")]
    pub min_ram_mib: u32,
}

impl TierRule {
    pub fn matches(&self, device: &DeviceProfile) -> bool {
        (self.gpus.is_empty() || self.gpus.contains(&device.gpu))
            && (self.backends.is_empty() || self.backends.contains(&device.backend))
            && device.ram_mib >= self.min_ram_mib
    }

    /// Whether this rule matches every device `other` matches, so an entry under `other` after one under this
    /// rule could never be taken (M6 F5b, [`QualityTier::by_gpu`]). Pairwise only: an entry that several earlier
    /// ones cover between them (`backends: [Metal]`, then the other backends, then `gpus: [Integrated]`) isn't
    /// caught, and a list naming every variant isn't read as "any".
    pub fn covers(&self, other: &TierRule) -> bool {
        fn within<T: PartialEq>(mine: &[T], theirs: &[T]) -> bool {
            mine.is_empty() || (!theirs.is_empty() && theirs.iter().all(|kind| mine.contains(kind)))
        }
        within(&self.gpus, &other.gpus)
            && within(&self.backends, &other.backends)
            && self.min_ram_mib <= other.min_ram_mib
    }
}

/// What kind of GPU a device has (wgpu's `DeviceType`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum GpuKind {
    Discrete,
    /// Sharing memory with the CPU: Apple silicon, phones, most laptops.
    Integrated,
    /// A virtual machine's or a hosted runner's paravirtual GPU.
    Virtual,
    /// A software rasterizer: lavapipe, WARP, SwiftShader.
    Cpu,
    Other,
}

impl From<wgpu::DeviceType> for GpuKind {
    fn from(kind: wgpu::DeviceType) -> Self {
        match kind {
            wgpu::DeviceType::DiscreteGpu => Self::Discrete,
            wgpu::DeviceType::IntegratedGpu => Self::Integrated,
            wgpu::DeviceType::VirtualGpu => Self::Virtual,
            wgpu::DeviceType::Cpu => Self::Cpu,
            wgpu::DeviceType::Other => Self::Other,
        }
    }
}

/// The graphics API a device runs on.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum GpuBackend {
    Vulkan,
    Metal,
    Dx12,
    Other,
}

impl From<wgpu::Backend> for GpuBackend {
    fn from(backend: wgpu::Backend) -> Self {
        match backend {
            wgpu::Backend::Vulkan => Self::Vulkan,
            wgpu::Backend::Metal => Self::Metal,
            wgpu::Backend::Dx12 => Self::Dx12,
            _ => Self::Other,
        }
    }
}

/// What tier selection knows about a device.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct DeviceProfile {
    pub class: FormFactor,
    pub gpu: GpuKind,
    pub backend: GpuBackend,
    /// The adapter's PCI vendor id (`wgpu::AdapterInfo::vendor`): 0 where the API reports none, as
    /// Metal does.
    pub vendor: u32,
    /// The adapter's name as its driver reports it (`wgpu::AdapterInfo::name`), by which the
    /// [`GpuTable`] knows its family.
    pub adapter: String,
    /// Physical RAM in MiB (`sapphire_platform::SystemInfo::ram_mib`): shared with the GPU on
    /// Apple silicon and phones.
    pub ram_mib: u32,
    /// The GPU can time passes (`GpuCaps::timestamp_query`), so dynamic resolution follows GPU
    /// time; without it, the frame time.
    pub timestamps: bool,
    /// A handheld PC (`sapphire_platform::SystemInfo::handheld`, a Steam Deck): it starts on its class's lowest
    /// tier, whatever its GPU and RAM would qualify for, since its panel is 1280 × 800 and its battery small
    /// (M4 T3).
    pub handheld: bool,
}

impl DeviceProfile {
    /// A device of `class` with `caps`' GPU and `ram_mib` of RAM.
    pub fn new(class: FormFactor, caps: &GpuCaps, ram_mib: u32) -> Self {
        Self {
            class,
            gpu: caps.adapter.device_type.into(),
            backend: caps.backend().into(),
            vendor: caps.adapter.vendor,
            adapter: caps.adapter.name.clone(),
            ram_mib,
            timestamps: caps.timestamp_query,
            handheld: false,
        }
    }

    /// The same device, a handheld PC or not.
    #[must_use]
    pub fn handheld(self, handheld: bool) -> Self {
        Self { handheld, ..self }
    }
}

/// Which views form runs: every view's but the main view's opaque surfaces, or those too (`opaque_runs`).
fn draw_runs(opaque_runs: bool) -> DrawRuns {
    if opaque_runs { DrawRuns::EveryViewOpaque } else { DrawRuns::EveryView }
}

impl QualityTier {
    /// What a renderer for this tier is created with on `device`: [`Self::render_settings`], with the main pass
    /// (M6 F5) and the half-precision arm (M6 P7, where it names one) the first of [`Self::by_gpu`] whose rule
    /// `device` meets chooses.
    pub fn render_settings_on(&self, device: &DeviceProfile) -> RenderSettings {
        let settings = self.render_settings();
        match self.by_gpu.iter().find(|choice| choice.when.matches(device)) {
            Some(choice) => RenderSettings {
                main_depth: choice.main_depth,
                draw_runs: draw_runs(choice.opaque_runs),
                half_precision: choice.half_precision.unwrap_or(settings.half_precision),
                temporal_upscaler: choice.temporal_upscaler.unwrap_or(settings.temporal_upscaler),
                ..settings
            },
            None => settings,
        }
    }

    /// What a renderer for this tier is created with, with the tier's own main pass whatever the GPU
    /// ([`Self::render_settings_on`] takes a GPU's).
    pub fn render_settings(&self) -> RenderSettings {
        RenderSettings {
            msaa: self.antialiasing.msaa,
            scene_velocity: false,
            temporal: self.antialiasing.temporal,
            bloom_levels: self.bloom_levels,
            light_path: self.light_path,
            max_lights: self.max_lights,
            sky: self.sky,
            environment: self.environment,
            shadows: Some(self.shadows),
            post_effects: self.post_effects,
            post_variants: PostVariants::COMPOSITING,
            foliage: self.foliage,
            wind: self.wind,
            precipitation: self.precipitation,
            beams: self.beams,
            froxels: self.volumetric_fog,
            water: self.water,
            foliage_field: self.foliage_field,
            grass_trail: self.grass_trail,
            snow_press: self.snow_press,
            terrain: self.terrain,
            fog_volumes: self.fog_volumes,
            rain_surfaces: self.rain_surfaces,
            cover_surfaces: self.cover_surfaces,
            ice_surfaces: self.ice_surfaces,
            ambient_occlusion: self.ambient_occlusion,
            reflections: self.reflections,
            inset: self.inset,
            depth_of_field: self.depth_of_field,
            distortion: self.distortion,
            screen_reflections: self.screen_reflections,
            planar_reflection: self.planar_reflection,
            upscaler: self.upscaler,
            shafts: self.shafts,
            adaptation: self.adaptation,
            glare: self.glare,
            moon_shafts: self.moon_shafts,
            view_culling: CullingMode::On,
            culling: self.culling,
            levels: LevelSettings { mode: LevelsMode::On, bias: self.lod_bias },
            draw_runs: draw_runs(self.opaque_runs),
            capsule_bins: true,
            main_depth: self.main_depth,
            // A dev sandbox's alone (M6 B6).
            character_switches: CharacterSwitches::SHIPPING,
            shadow_switches: crate::measure::ShadowSwitches::SHIPPING,
            measure_pixels: false,
            measure_occlusion: false,
            measure_unfolded_overlays: false,
            resolve_outputs: ResolveOutputs::Inline,
            after_resolve_passes: crate::AfterResolvePasses::One,
            temporal_upscaler: self.temporal_upscaler,
            upscaler_fallback: None,
            measure_separate_prepasses: false,
            effects_view_test: true,
            fog_volume_skip: FogVolumeSkip::View,
            hold_scene: true,
            half_precision: self.half_precision,
            probe_cell_classes: true,
            // The gather (M6 V5d); the loads are a dev sandbox's arm alone.
            shelter_read: crate::ShelterRead::Gather,
            spread_probe_shows: true,
            measure_probe_paths: false,
            measure_sky_deck: false,
            patch_draw_list: true,
            stateless_particles: self.stateless_particles,
        }
    }

    /// The budgets dynamic resolution holds this tier's frames to.
    pub fn resolution_budget(&self) -> ResolutionBudget {
        self.resolution_budget_at(self.frame_rate)
    }

    /// The budgets at `frame_rate` frames a second, a ladder's cap: the GPU frame stretched as the
    /// frame is.
    pub fn resolution_budget_at(&self, frame_rate: u32) -> ResolutionBudget {
        let frame_rate = frame_rate.max(1);
        let gpu_frame = Duration::from_secs_f32(self.gpu_frame_ms / 1000.0);
        ResolutionBudget {
            gpu_frame: if frame_rate == self.frame_rate {
                gpu_frame
            } else {
                gpu_frame.mul_f64(f64::from(self.frame_rate) / f64::from(frame_rate))
            },
            frame: Duration::from_secs_f64(1.0 / f64::from(frame_rate)),
            floor: self.resolution.dynamic_floor,
            holds_on_pace: self.id.class() == FormFactor::Mobile,
        }
    }

    /// Whether `device` qualifies for the tier by its rules (its class aside).
    pub fn qualifies(&self, device: &DeviceProfile) -> bool {
        self.select_when.is_empty() || self.select_when.iter().any(|rule| rule.matches(device))
    }

    /// Checks every knob is in its range.
    pub fn validate(&self) -> Result<(), TierError> {
        let invalid = |field: &'static str, problem: &str| {
            Err(TierError::Invalid { tier: self.id, field, problem: problem.into() })
        };
        let fraction = MIN_RENDER_SCALE..=1.0;
        let resolution = &self.resolution;
        if !fraction.contains(&resolution.scale) {
            return invalid("resolution.scale", "must be within 0.25..=1");
        }
        if resolution.max_height == Some(0) {
            return invalid("resolution.max_height", "must be at least 1");
        }
        if !fraction.contains(&resolution.dynamic_floor) {
            return invalid("resolution.dynamic_floor", "must be within 0.25..=1");
        }
        if !(1..=240).contains(&self.frame_rate) {
            return invalid("frame_rate", "must be within 1..=240");
        }
        let frame_ms = 1000.0 / self.frame_rate as f32;
        if !(self.gpu_frame_ms > 0.0 && self.gpu_frame_ms <= frame_ms) {
            return invalid("gpu_frame_ms", "must be positive and fit in the frame");
        }
        if self.bloom_levels > MAX_BLOOM_LEVELS {
            return invalid("bloom_levels", "must be at most 6");
        }
        if self.max_lights > MAX_LIGHTS {
            return invalid("max_lights", "must be at most 1024");
        }
        if let Err((field, problem)) = self.shadows.validate() {
            return invalid(field, problem);
        }
        if self.texture_pool_mib == 0 {
            return invalid("texture_pool_mib", "must be at least 1");
        }
        if self.texture_raise_kib == 0 {
            return invalid("texture_raise_kib", "must be at least 1");
        }
        // 16: the job system's most desktop workers.
        if !(1..=16).contains(&self.max_encoders) {
            return invalid("max_encoders", "must be within 1..=16");
        }
        if !(1..=1_000_000).contains(&self.stateless_particles) {
            return invalid("stateless_particles", "must be within 1..=1000000");
        }
        if self.ambient_motes > self.stateless_particles {
            return invalid("ambient_motes", "must be at most stateless_particles");
        }
        if !(1..=1024).contains(&self.footprints) {
            return invalid("footprints", "must be within 1..=1024");
        }
        if !(-4.0..=4.0).contains(&self.lod_bias) {
            return invalid("lod_bias", "must be within -4..=4");
        }
        if let Err((field, problem)) = self.sky.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.post_effects.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.foliage.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.wind.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.precipitation.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.beams.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.glare.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.water.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.foliage_field.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.grass_trail.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.snow_press.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.terrain.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.fog_volumes.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.rain_surfaces.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.cover_surfaces.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.ice_surfaces.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.ambient_occlusion.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.reflections.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.inset.validate() {
            return invalid(field, problem);
        }
        if let Err((field, problem)) = self.culling.validate() {
            return invalid(field, problem);
        }
        if let Err(problem) = ladder::validate(self) {
            return invalid("ladder", problem);
        }
        // The depth-equal main pass, the tier's or a GPU family's, only where it can be taken (M6 F5): temporal AA
        // and one sample, so the prepass's depth is temporal AA's. Elsewhere the choice would do nothing.
        let asks = |depth: MainDepth| depth == MainDepth::FromPrepass;
        let taken = RenderSettings { main_depth: MainDepth::FromPrepass, ..self.render_settings() };
        if (asks(self.main_depth) || self.by_gpu.iter().any(|choice| asks(choice.main_depth)))
            && !taken.main_depth_from_prepass()
        {
            return invalid("main_depth", "takes the prepass's depth only with temporal AA and one sample");
        }
        // One entry a GPU family, carrying each of its choices (M6 F5b): an entry whose every device an earlier
        // entry's rule takes first would never be taken, and what it says would be silently lost.
        for (index, choice) in self.by_gpu.iter().enumerate() {
            if self.by_gpu[..index].iter().any(|earlier| earlier.when.covers(&choice.when)) {
                return invalid("by_gpu", "an earlier entry's rule takes every device this entry's does");
            }
        }
        // The half upscale, the tier's or a GPU family's, only where the tier upscales along edges (M6 P7).
        let halves = |arm: HalfPrecision| arm.upscaler();
        if (halves(self.half_precision)
            || self.by_gpu.iter().filter_map(|choice| choice.half_precision).any(halves))
            && !self.upscaler.edge()
        {
            return invalid("half_precision", HALF_UPSCALE_NEEDS_EDGE);
        }
        // MetalFX's temporal scaler, the tier's or a GPU family's, runs only in temporal AA's place (M6 W17a).
        let metal_fx = |upscaler: TemporalUpscaler| upscaler == TemporalUpscaler::MetalFx;
        if (metal_fx(self.temporal_upscaler)
            || self.by_gpu.iter().filter_map(|choice| choice.temporal_upscaler).any(metal_fx))
            && !self.antialiasing.temporal
        {
            return invalid("temporal_upscaler", "MetalFX upscales only in temporal AA's place");
        }
        // MetalFX's spatial scaler is a dev arm (M6 W17b), the timed sitting's and a phone session's to price: a
        // dev sandbox's `--upscaler metal-fx` sets it, never a tier.
        if matches!(self.upscaler, Upscaler::MetalFx { .. }) {
            return invalid("upscaler", "MetalFX's spatial scaler is a dev arm, never a tier's");
        }
        Ok(())
    }
}

/// The tier table (`tiers.ron`): exactly one [`QualityTier`] per [`TierId`], each valid, and
/// each class's lowest tier without rules. Every way of making one checks this, deserializing
/// included. It has a stable type path but no `Reflect`, which could build or edit one without
/// the checks; an editor edits a [`QualityTier`] and makes a new table.
#[derive(Clone, Debug, PartialEq, Serialize, Deserialize, TypePath)]
#[type_path = "sapphire::render"]
#[serde(try_from = "UncheckedTable")]
pub struct TierTable {
    tiers: Vec<QualityTier>,
}

impl Versioned for TierTable {
    const VERSION: u32 = 1;
}

/// A table as written, before [`TierTable::new`] checks it.
#[derive(Deserialize)]
struct UncheckedTable {
    tiers: Vec<QualityTier>,
}

impl TryFrom<UncheckedTable> for TierTable {
    type Error = TierError;

    fn try_from(table: UncheckedTable) -> Result<Self, TierError> {
        Self::new(table.tiers)
    }
}

/// Why a tier table is invalid.
#[derive(Clone, Debug, PartialEq, thiserror::Error)]
pub enum TierError {
    #[error("{tier}: `{field}` {problem}")]
    Invalid { tier: TierId, field: &'static str, problem: String },
    #[error("the table has no {0} tier")]
    Missing(TierId),
    #[error("the table has {0} more than once")]
    Duplicate(TierId),
    #[error("{0} is its class's lowest tier, which every device must qualify for: it can't have rules")]
    ConditionalLowest(TierId),
}

impl TierTable {
    /// A table of `tiers`, checked.
    pub fn new(tiers: Vec<QualityTier>) -> Result<Self, TierError> {
        for id in TierId::ALL {
            match tiers.iter().filter(|tier| tier.id == id).count() {
                0 => return Err(TierError::Missing(id)),
                1 => {}
                _ => return Err(TierError::Duplicate(id)),
            }
        }
        for tier in &tiers {
            tier.validate()?;
            if tier.id == TierId::lowest(tier.id.class()) && !tier.select_when.is_empty() {
                return Err(TierError::ConditionalLowest(tier.id));
            }
        }
        Ok(Self { tiers })
    }

    /// The table compiled into the renderer (`tiers.ron`).
    pub fn shipped() -> Self {
        Self::from_ron(SHIPPED).expect("the shipped tier table is checked by this module's tests")
    }

    /// Reads a table document, upgrading older schema versions and checking the table.
    pub fn from_ron(text: &str) -> Result<Self, DocumentError> {
        sapphire_serialize::from_ron(text)
    }

    pub fn to_ron(&self) -> Result<String, DocumentError> {
        sapphire_serialize::to_ron(self)
    }

    /// Every tier, in the table's order.
    pub fn tiers(&self) -> &[QualityTier] {
        &self.tiers
    }

    pub fn get(&self, id: TierId) -> &QualityTier {
        self.tiers.iter().find(|tier| tier.id == id).expect("a checked table holds every tier")
    }

    /// The highest tier of `device`'s class that it qualifies for, at most the ceiling `gpus` gives a
    /// desktop adapter it knows; a handheld's lowest. Says which chose.
    pub fn select(&self, gpus: &GpuTable, device: &DeviceProfile) -> Selection {
        let lowest = TierId::lowest(device.class);
        if device.handheld {
            return Selection { tier: lowest, by: SelectedBy::Handheld };
        }
        let rules = self
            .tiers
            .iter()
            .filter(|tier| tier.id.class() == device.class && tier.qualifies(device))
            .map(|tier| tier.id)
            .max()
            .unwrap_or(lowest);
        let known = match device.class {
            FormFactor::Desktop => gpus.find(device.vendor, &device.adapter),
            FormFactor::Mobile => None,
        };
        match known {
            Some(family) if family.ceiling < rules => Selection {
                tier: family.ceiling,
                by: SelectedBy::Gpu { family: family.family.clone(), rules },
            },
            _ => Selection {
                tier: rules,
                by: SelectedBy::Rules { gpu: known.map(|family| family.family.clone()) },
            },
        }
    }
}

/// The tier [`TierTable::select`] gives a device, and why.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Selection {
    pub tier: TierId,
    pub by: SelectedBy,
}

/// Which rule chose a device's tier, for the log and a bug report.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum SelectedBy {
    /// A handheld PC, which starts on its class's lowest tier.
    Handheld,
    /// The tiers' `select_when` rules (the GPU's kind and API, and the RAM). `gpu` names the
    /// [`GpuTable`]'s family where it knows the adapter, its ceiling no lower than the rules' tier.
    Rules { gpu: Option<String> },
    /// The [`GpuTable`]'s `family`, whose ceiling is below the tier the `rules` give.
    Gpu { family: String, rules: TierId },
}

impl std::fmt::Display for SelectedBy {
    /// `the GPU table's GeForce GTX row, under the rules' Desktop-High`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        match self {
            Self::Handheld => f.write_str("a handheld PC's lowest tier"),
            Self::Rules { gpu: None } => {
                f.write_str("the rules (GPU kind and RAM), an adapter the GPU table doesn't know")
            }
            Self::Rules { gpu: Some(family) } => {
                write!(f, "the rules (GPU kind and RAM), within the GPU table's {family} row")
            }
            Self::Gpu { family, rules } => {
                write!(f, "the GPU table's {family} row, under the rules' {rules}")
            }
        }
    }
}

/// A tier chosen by name, or `Auto`: `r.tier`'s values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd)]
pub enum TierChoice {
    /// The player's setting, else the device's tier.
    #[default]
    Auto,
    Tier(TierId),
}

const TIER_CHOICES: [&str; 5] = ["auto", "desktop-high", "desktop-low", "mobile-high", "mobile-low"];

impl CvarType for TierChoice {
    const KIND: CvarKind = CvarKind::Choice(&TIER_CHOICES);

    fn to_bits(self) -> u32 {
        match self {
            Self::Auto => 0,
            Self::Tier(id) => {
                1 + TierId::ALL.iter().position(|&tier| tier == id).expect("ALL lists every tier") as u32
            }
        }
    }

    fn from_bits(bits: u32) -> Self {
        match bits.checked_sub(1) {
            Some(index) => TierId::ALL.get(index as usize).map_or(Self::Auto, |&id| Self::Tier(id)),
            None => Self::Auto,
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let index = TIER_CHOICES.iter().position(|name| name.eq_ignore_ascii_case(text))?;
        Some(Self::from_bits(index as u32))
    }

    fn to_value(self) -> CvarValue {
        CvarValue::Choice { index: self.to_bits(), names: &TIER_CHOICES }
    }

    fn from_value(value: CvarValue) -> Option<Self> {
        match value {
            CvarValue::Choice { index, .. } if (index as usize) < TIER_CHOICES.len() => {
                Some(Self::from_bits(index))
            }
            _ => None,
        }
    }
}

/// The temporal upscaler a renderer runs under dynamic resolution (`dynamic`, M6 W17a): MetalFX's textures are
/// fixed-size, and a scaler started over at each render-scale step would flash (spec §5.12: a reset moves a still
/// image 0.41 steps against the resolve's 0.01), so while dynamic resolution is on MetalFX resolves to TAAU, whose
/// history is at the output's size and rides out a step.
pub fn fixed_size_upscaler(upscaler: TemporalUpscaler, dynamic: bool) -> TemporalUpscaler {
    match upscaler {
        TemporalUpscaler::MetalFx if dynamic => TemporalUpscaler::Taau,
        upscaler => upscaler,
    }
}

/// An on/off override that can also defer: `r.dynamic_resolution`'s values.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd)]
pub enum Switch {
    /// Whatever the setting it overrides says.
    #[default]
    Auto,
    On,
    Off,
}

const SWITCH_CHOICES: [&str; 3] = ["auto", "on", "off"];

impl Switch {
    /// On or off, deferring to `setting` when `Auto`.
    pub fn resolve(self, setting: bool) -> bool {
        match self {
            Self::Auto => setting,
            Self::On => true,
            Self::Off => false,
        }
    }
}

impl CvarType for Switch {
    const KIND: CvarKind = CvarKind::Choice(&SWITCH_CHOICES);

    fn to_bits(self) -> u32 {
        self as u32
    }

    fn from_bits(bits: u32) -> Self {
        match bits {
            1 => Self::On,
            2 => Self::Off,
            _ => Self::Auto,
        }
    }

    fn parse(text: &str) -> Option<Self> {
        let index = SWITCH_CHOICES.iter().position(|name| name.eq_ignore_ascii_case(text))?;
        Some(Self::from_bits(index as u32))
    }

    fn to_value(self) -> CvarValue {
        CvarValue::Choice { index: self as u32, names: &SWITCH_CHOICES }
    }

    fn from_value(value: CvarValue) -> Option<Self> {
        match value {
            CvarValue::Choice { index, .. } if (index as usize) < SWITCH_CHOICES.len() => {
                Some(Self::from_bits(index))
            }
            _ => None,
        }
    }
}

/// The active tier, over the player's setting and the device's (see the module docs).
pub static TIER: Cvar<TierChoice> = Cvar::new(
    "r.tier",
    TierChoice::Auto,
    "Quality tier (spec §3.1): auto is the player's setting, else the device's. A change makes a new renderer.",
);
/// The base render scale, over the player's and the tier's.
pub static RENDER_SCALE: Cvar<f32> = Cvar::with_range(
    "r.render_scale",
    0.0,
    0.0,
    1.0,
    "Base render scale, a fraction of the output's size (at least 0.25): 0 is the player's, else the tier's.",
);
/// Dynamic resolution on or off, over the player's setting.
pub static DYNAMIC_RESOLUTION: Cvar<Switch> = Cvar::new(
    "r.dynamic_resolution",
    Switch::Auto,
    "Dynamic resolution, lowering the render scale to hold the tier's GPU budget: auto is the player's setting.",
);

/// The reach of outline hulls (M1 C4): a scale on every material's outline LOD cutoff.
pub static OUTLINE_DISTANCE: Cvar<f32> = Cvar::with_range(
    "r.outline_distance",
    1.0,
    0.0,
    4.0,
    "Scales every material's outline LOD cutoff: below 1 lines stop nearer, fading out as always; 0 draws none (profiling).",
);

/// Holds the thermal ladder at a depth (M4 T2): goldens, the overlay and tests walk it with this.
pub static RUNG: Cvar<i32> = Cvar::with_range(
    "r.rung",
    -1,
    -1,
    ladder::MAX_RUNGS as i32,
    "Holds the thermal ladder this many rungs down (spec §6.3): -1 follows heat and dynamic resolution's pressure.",
);

/// This module's cvars, for the app's registry.
pub static CVARS: [&dyn AnyCvar; 5] = [&TIER, &RENDER_SCALE, &DYNAMIC_RESOLUTION, &OUTLINE_DISTANCE, &RUNG];

/// The player's quality settings: a settings screen's, saved with the player's settings later
/// (M3); the sandbox takes them from its command line.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct QualitySettings {
    /// A tier instead of the device's.
    pub tier: Option<TierId>,
    /// A base render scale instead of the tier's.
    pub render_scale: Option<f32>,
    /// Let dynamic resolution lower the scale. Off by default.
    pub dynamic_resolution: bool,
    /// Shadows: the tier's (`Auto`, the default, or `On`), or none (`Off`), which draws no shadow
    /// maps at all.
    pub shadows: Switch,
    /// Ambient occlusion: the tier's, or a level of the player's (M1 W5).
    pub ambient_occlusion: OcclusionSetting,
    /// Eye adaptation (M6 V4): the tier's (`Auto`, the default, or `On`), or the authored exposure alone (`Off`),
    /// which builds and dispatches nothing of it. `On` adds none where the tier has none (Mobile-Low). A capture, and
    /// a tool's pane that shows what a capture does, keep it off.
    pub adaptation: Switch,
    /// Glare (M6 V15): the tier's (`Auto`, the default, or `On`), or none (`Off`), which builds and draws nothing of
    /// it. `On` adds none where the tier has none (the phones). A capture, and a tool's pane that shows what a
    /// capture does, keep it off unless asked, so the pictures from before it draw as they did.
    pub glare: Switch,
    /// Optional passes to go without, after the settings above, with the renderer: the sandbox's
    /// `--shed` for captures and benches (M4 T0). The ladder sheds in place on top of them.
    pub shed: OptionalPasses,
    /// The highest tier of its class this device is given, whoever chose: below one whose renderer couldn't be
    /// built (M4 H9, [`Quality::fall_back`]), so it's never built again in this run. `None`, no limit. It only
    /// lowers: [`Quality::set_settings`] keeps the lower of the two.
    pub ceiling: Option<TierId>,
}

/// A pass a tier can go without and keep the look (M4 plan §3, "The ladder"): shedding one never
/// touches the character family, the outlines, the ramps or the grade. Each sheds one step of what
/// its tier draws, and nothing where the tier draws none. M4 T0 measured what each saves. Three shed
/// in place, on a renderer that has them ([`Self::in_place`]); the other two only with a new one.
///
/// The ladder's list names two more that nothing here sheds: volumetric fog (M6 V14a's froxels, which a
/// tier has or hasn't: no rung sheds them yet), and the particle cap, which is `sapphire_vfx`'s budget row and
/// not the renderer's.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum OptionalPass {
    /// GTAO, leaving capsule AO, which grounds the characters.
    Gtao,
    /// The sky's cirrus layer; the card clouds stay.
    Cirrus,
    /// Foliage's finest wind level: leaf flutter on a tier with three, branch bend with two.
    WindLevel,
    /// Half the sky cube's face rate: a face every other frame where it drew one a frame.
    SkyFaceRate,
    /// Bloom's lowest level, its widest glow.
    BloomLevel,
    /// Light shafts (M5 L13): the sky's light past roofs and trees at golden hour, an accent the look keeps
    /// without.
    Shafts,
}

impl OptionalPass {
    pub const ALL: [Self; 6] =
        [Self::Gtao, Self::Cirrus, Self::WindLevel, Self::SkyFaceRate, Self::BloomLevel, Self::Shafts];

    /// How the command line spells it: `sky-face-rate`.
    pub fn key(self) -> &'static str {
        match self {
            Self::Gtao => "gtao",
            Self::Cirrus => "cirrus",
            Self::WindLevel => "wind-level",
            Self::SkyFaceRate => "sky-face-rate",
            Self::BloomLevel => "bloom-level",
            Self::Shafts => "shafts",
        }
    }

    /// The pass [`Self::key`] spells, ignoring case.
    pub fn from_key(key: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|pass| pass.key().eq_ignore_ascii_case(key))
    }

    /// Whether [`Renderer::set_shed`](crate::Renderer::set_shed) sheds it in place, building nothing:
    /// GTAO, the sky's face rate, a bloom level and light shafts (M5 L13), the passes the thermal ladder takes. The cirrus
    /// and the wind levels aren't rungs (M4 plan §3), and only a new renderer sheds them: both are
    /// pipeline constants (the cirrus `SKY_CIRRUS` since M6 Z3).
    pub fn in_place(self) -> bool {
        matches!(self, Self::Gtao | Self::SkyFaceRate | Self::BloomLevel | Self::Shafts)
    }

    /// `settings` without this pass: as they are where they draw none of it.
    pub fn shed(self, settings: RenderSettings) -> RenderSettings {
        let RenderSettings { ambient_occlusion, sky, foliage, bloom_levels, .. } = settings;
        match self {
            Self::Gtao => RenderSettings {
                ambient_occlusion: AmbientOcclusion { gtao: None, ..ambient_occlusion },
                ..settings
            },
            Self::Cirrus => RenderSettings { sky: SkySettings { cirrus: false, ..sky }, ..settings },
            Self::WindLevel => RenderSettings {
                foliage: FoliageSettings { wind_levels: foliage.wind_levels.saturating_sub(1), ..foliage },
                ..settings
            },
            Self::SkyFaceRate => RenderSettings {
                sky: SkySettings {
                    cube_interval: (sky.cube_interval * 2).min(SkySettings::MAX_CUBE_INTERVAL),
                    ..sky
                },
                ..settings
            },
            Self::BloomLevel => RenderSettings { bloom_levels: bloom_levels.saturating_sub(1), ..settings },
            Self::Shafts => RenderSettings { shafts: false, ..settings },
        }
    }
}

/// A set of [`OptionalPass`]es.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub struct OptionalPasses(u8);

impl OptionalPasses {
    pub const NONE: Self = Self(0);

    /// The set with `pass` added.
    pub fn with(self, pass: OptionalPass) -> Self {
        Self(self.0 | 1 << pass as u8)
    }

    pub fn contains(self, pass: OptionalPass) -> bool {
        self.0 & 1 << pass as u8 != 0
    }

    pub fn is_empty(self) -> bool {
        self.0 == 0
    }

    /// Its passes, in [`OptionalPass::ALL`]'s order.
    pub fn iter(self) -> impl Iterator<Item = OptionalPass> {
        OptionalPass::ALL.into_iter().filter(move |&pass| self.contains(pass))
    }

    /// `settings` without any of its passes.
    pub fn shed(self, settings: RenderSettings) -> RenderSettings {
        self.iter().fold(settings, |settings, pass| pass.shed(settings))
    }
}

impl std::fmt::Display for OptionalPasses {
    /// `gtao+bloom-level`, or `none`.
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        if self.is_empty() {
            return f.write_str("none");
        }
        for (index, pass) in self.iter().enumerate() {
            if index > 0 {
                f.write_str("+")?;
            }
            f.write_str(pass.key())?;
        }
        Ok(())
    }
}

impl FromIterator<OptionalPass> for OptionalPasses {
    fn from_iter<I: IntoIterator<Item = OptionalPass>>(passes: I) -> Self {
        passes.into_iter().fold(Self::NONE, Self::with)
    }
}

/// The player's ambient occlusion setting (M1 W5; the sandbox's `--ao`).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum OcclusionSetting {
    /// The tier's.
    #[default]
    Auto,
    /// None: no passes, and the environment shader as it was without it.
    Off,
    /// Capsule AO alone.
    Capsules,
    /// Capsule AO and GTAO: the tier's GTAO, or on a tier without it its class's ([`GtaoSettings::DESKTOP`] or
    /// [`GtaoSettings::MOBILE`], what Mobile-High drew before M6 F3).
    Full,
}

impl OcclusionSetting {
    /// The ambient occlusion it gives on a tier of `class` with `tier`'s.
    pub fn resolve(self, tier: AmbientOcclusion, class: FormFactor) -> AmbientOcclusion {
        match self {
            Self::Auto => tier,
            Self::Off => AmbientOcclusion::OFF,
            Self::Capsules => AmbientOcclusion { capsules: true, gtao: None },
            Self::Full => {
                let own = match class {
                    FormFactor::Desktop => GtaoSettings::DESKTOP,
                    FormFactor::Mobile => GtaoSettings::MOBILE,
                };
                AmbientOcclusion { capsules: true, gtao: Some(tier.gtao.unwrap_or(own)) }
            }
        }
    }
}

/// Where the active tier came from, in precedence order (lowest first).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TierSource {
    /// Selected for the device by the table's rules.
    Device,
    /// The player's setting.
    Setting,
    /// The `r.tier` cvar.
    Cvar,
    /// The thermal ladder's, at a pause or a wipe ([`Quality::take_tier_request`]).
    Ladder,
}

/// The tier in use and where it came from.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ActiveTier {
    pub id: TierId,
    pub source: TierSource,
}

/// The tier `r.tier` (`cvar`), the player's `setting` and the `device`'s tier give, in that
/// order of precedence.
pub fn choose_tier(cvar: TierChoice, setting: Option<TierId>, device: TierId) -> ActiveTier {
    match (cvar, setting) {
        (TierChoice::Tier(id), _) => ActiveTier { id, source: TierSource::Cvar },
        (TierChoice::Auto, Some(id)) => ActiveTier { id, source: TierSource::Setting },
        (TierChoice::Auto, None) => ActiveTier { id: device, source: TierSource::Device },
    }
}

/// Quality tiers as an app runs them: the table, the device's tier, the player's settings, the
/// active tier, its thermal ladder and its dynamic resolution. Per frame it reads four cvars and
/// does a few dozen floating-point operations, and allocates nothing.
#[derive(Debug)]
pub struct Quality {
    table: TierTable,
    device: TierId,
    /// The device, whose GPU a tier's [`QualityTier::by_gpu`] may give a main pass of its own (M6 F5).
    profile: Box<DeviceProfile>,
    /// Which rule chose the device's tier, for the log.
    selected_by: SelectedBy,
    settings: QualitySettings,
    active: ActiveTier,
    /// `r.tier` when last read, so each change applies once.
    seen: TierChoice,
    /// The device can time GPU passes, for each tier's dynamic resolution.
    timestamps: bool,
    dynamic: DynamicResolution,
    resolution_cap: Option<NonZeroU32>,
    ladder: Ladder,
    /// Both controllers of the tier a change replaced, for [`Self::restore`].
    previous: Option<(Ladder, DynamicResolution)>,
    /// What the last [`Self::render_scale`] chose.
    base_scale: f32,
    render_scale: f32,
    /// What the renderer that draws runs (M6 W17a), as [`Self::follow_renderer`] last read it.
    running: Running,
    /// The value of dynamic resolution a new renderer was last asked for at ([`Self::update_tier`]), so a
    /// renderer that can't be made isn't asked for again each frame; cleared once nothing is due, so the next
    /// change asks again.
    refixed_for: Option<bool>,
    /// A scale held over the tier's and dynamic resolution's ([`Self::pin_render_scale`]).
    pinned: Option<f32>,
    /// Whether the last frame [`Self::follow_world`] heard of drew the world.
    draws_world: bool,
}

/// What the renderer that draws runs of MetalFX (M6 W17a), for [`Quality`].
#[derive(Clone, Copy, Debug, Default)]
struct Running {
    /// MetalFX's temporal scaler runs: the scene's size holds still.
    holds: bool,
    /// Its settings run one of MetalFX's scalers.
    metal_fx: bool,
    /// Why one its settings asked for gave way.
    fallback: Option<UpscalerFallback>,
}

impl Running {
    /// What a renderer made with `settings` runs, `holds` whether its scene's size holds still
    /// ([`Renderer::holds_scene_size`](crate::Renderer::holds_scene_size)).
    fn of(settings: &RenderSettings, holds: bool) -> Self {
        Self {
            holds,
            metal_fx: settings.temporal_upscaler == TemporalUpscaler::MetalFx
                || matches!(settings.upscaler, Upscaler::MetalFx { .. }),
            fallback: settings.upscaler_fallback,
        }
    }
}

/// Quality counters for the stats overlay (rule R9).
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct QualityStats {
    pub tier: ActiveTier,
    /// The tier the device qualified for.
    pub device_tier: TierId,
    /// The last frame's base scale, and the scale it rendered at: the base lowered by dynamic
    /// resolution.
    pub base_scale: f32,
    pub render_scale: f32,
    pub dynamic: DynamicResolutionStats,
    pub ladder: LadderStats,
    /// Why the renderer runs no MetalFX scaler its settings asked for, if dynamic resolution resolved it away
    /// ([`Quality::fixed_size`], M6 W17); the device's own fallbacks are the renderer's stats'.
    pub upscaler_fallback: Option<UpscalerFallback>,
}

impl Quality {
    /// Selects `device`'s tier in `table`, under `gpus`' ceilings, and applies the overrides.
    pub fn new(table: TierTable, gpus: &GpuTable, device: &DeviceProfile, settings: QualitySettings) -> Self {
        let Selection { tier: device_tier, by: selected_by } = table.select(gpus, device);
        let seen = TIER.get();
        let active = choose_tier(seen, settings.tier, device_tier);
        let active = ActiveTier { id: active.id.under(settings.ceiling), ..active };
        let dynamic = DynamicResolution::new(table.get(active.id).resolution_budget(), device.timestamps);
        let ladder = Ladder::new(table.get(active.id));
        tracing::info!(
            target: LOG_TARGET,
            tier = active.id.name(),
            source = ?active.source,
            device_tier = device_tier.name(),
            by = %selected_by,
            ?device,
            "quality tier"
        );
        Self {
            table,
            device: device_tier,
            profile: Box::new(device.clone()),
            selected_by,
            settings,
            active,
            seen,
            timestamps: device.timestamps,
            dynamic,
            resolution_cap: None,
            ladder,
            previous: None,
            base_scale: 1.0,
            render_scale: 1.0,
            running: Running::default(),
            refixed_for: None,
            pinned: None,
            draws_world: true,
        }
    }

    /// Follows whether the frame about to be recorded draws the world
    /// ([`Renderer::draws_world`](crate::Renderer::draws_world)): call it once a frame, after the renderer prepared it
    /// and before [`Self::render_scale`] (M6 Z3). One that draws none, held under a modal screen say, takes a
    /// fraction of the time, so dynamic resolution and the ladder's pressure stand where they were until the world
    /// draws again ([`DynamicResolution::hold`], [`Ladder::hold`]); heat is still followed.
    pub fn follow_world(&mut self, draws: bool) {
        self.draws_world = draws;
    }

    /// Holds every frame's render scale at `scale` until called with `None`, over the tier's base and its
    /// height cap, with dynamic resolution and the ladder left where they stood: frames drawn aside from play,
    /// such as photo mode's picture (M6 W18), which must neither be lowered by the frame's budget nor move it.
    /// Dynamic resolution stays here; the ladder stays because the stage skips it while pinned. Pin through
    /// `sapphire_stage`'s `Stage::draw_aside`, which always lets go.
    pub fn pin_render_scale(&mut self, scale: Option<f32>) {
        self.pinned =
            scale.map(|scale| if scale.is_finite() { scale.clamp(MIN_RENDER_SCALE, 1.0) } else { 1.0 });
    }

    /// Whether the device times its GPU passes ([`DeviceProfile::timestamps`]). Without, dynamic resolution judges by
    /// the frames' lengths alone.
    #[must_use]
    pub fn times_gpu_passes(&self) -> bool {
        self.timestamps
    }

    /// The scale [`Self::pin_render_scale`] holds, if any.
    #[must_use]
    pub fn pinned_render_scale(&self) -> Option<f32> {
        self.pinned
    }

    /// The active tier's knobs.
    pub fn tier(&self) -> &QualityTier {
        self.table.get(self.active.id)
    }

    /// The frame rate the active tier is built for, under the ladder's cap, which the platform
    /// paces frames to (spec §6.2, M1 F7). Tables are validated, so it is never zero.
    pub fn frame_rate(&self) -> Option<NonZeroU32> {
        let tier = self.tier().frame_rate;
        NonZeroU32::new(self.ladder.state().frame_rate.map_or(tier, |cap| cap.min(tier)))
    }

    /// The active tier's thermal ladder.
    pub fn ladder(&self) -> &Ladder {
        &self.ladder
    }

    /// Set the rung before preparation fixes the frame's bloom depth, even on a new renderer.
    /// A forced depth is known now. Heat and pressure still follow the prepared world.
    pub fn prepare_rung(&self, renderer: &mut crate::Renderer) -> Result<(), crate::RenderError> {
        if self.pinned.is_some() {
            return Ok(());
        }
        let mut state = self.ladder.state();
        if let Ok(depth) = usize::try_from(RUNG.get()) {
            let depth = depth.min(self.ladder.rungs().len());
            if depth != state.depth {
                state = self.ladder.state_at(depth);
            }
        }
        state.apply_to(renderer)
    }

    /// Follows heat and dynamic resolution's pressure along the active tier's ladder ([`ladder`]):
    /// call it once a frame, after [`Self::follow_renderer`] and before [`Self::render_scale`], with the app's
    /// clock (it only moves forward) and the platform's reading. A move is logged and returned for the app to apply:
    /// [`Renderer::set_shed`](crate::Renderer::set_shed) with `to.shed` when the shed changed, and
    /// [`Self::frame_rate`] to the platform when the cap did; the scale follows in
    /// [`Self::render_scale`]. A tier the ladder asks for waits for [`Self::take_tier_request`].
    pub fn follow_heat(&mut self, now: Duration, reading: &ThermalReading) -> Option<LadderStep> {
        let forced = usize::try_from(RUNG.get()).ok();
        let asked = self.ladder.tier_request();
        let step = if self.draws_world || !self.dynamic.is_enabled() {
            self.ladder.cap_rate(self.resolution_cap);
            self.ladder.try_again(self.dynamic.blames_the_gpu());
            let mut pressure = self.dynamic.recovery_pressure(self.ladder.above().scale);
            // At a clock lowered to the pace a time can show there is room, not that there is none. One past the low
            // water is a scale's that was just lowered.
            if matches!(self.dynamic.pressure(), Pressure::Within(share) if share <= dynamic::LOW_WATER)
                && self.dynamic.keeps_pace()
                && !self.ladder.room(pressure)
            {
                pressure = Pressure::Paced;
            }
            self.ladder.update(now, reading, pressure, forced)
        } else {
            self.ladder.hold(now, reading, forced)
        };
        let asking = self.ladder.tier_request();
        if asking != asked {
            tracing::info!(
                target: LOG_TARGET,
                tier = asking.map(TierId::name),
                active = self.active.id.name(),
                "thermal ladder asks for a tier at the next pause"
            );
        }
        let step = step?;
        if step.from.frame_rate != step.to.frame_rate {
            self.dynamic.set_budget(self.tier().resolution_budget_at(self.capped_rate()));
        }
        tracing::info!(
            target: LOG_TARGET,
            depth = step.to.depth,
            from = step.from.depth,
            cause = ?step.cause,
            scale = format_args!("{:.2}", step.to.scale),
            shed = %step.to.shed,
            frame_rate = step.to.frame_rate,
            heat = %reading,
            "thermal ladder"
        );
        Some(step)
    }

    /// The tier the ladder asks for: lower, at its last rung, or back to the one it lowered from once
    /// calm. Never in a fight: the game takes it with [`Self::take_tier_request`] at a pause or a wipe.
    pub fn tier_request(&self) -> Option<TierId> {
        self.ladder.tier_request()
    }

    /// Makes the tier the ladder asks for active, at `now`: the game calls it at a pause or a wipe,
    /// then makes a new renderer from [`Self::render_settings`] (its pipelines warmed first, H1),
    /// sheds [`Ladder::state`]'s passes on it and paces to [`Self::frame_rate`], as for
    /// [`Self::update_tier`], or calls [`Self::restore`] with what this returns if that fails. The new
    /// tier's ladder starts at its deepest rung short of a tier and climbs back as its holds allow.
    pub fn take_tier_request(&mut self, now: Duration) -> Option<ActiveTier> {
        let ceiling = self.settings.ceiling;
        let id = self.ladder.tier_request().map(|id| id.under(ceiling)).filter(|&id| id != self.active.id)?;
        let previous = self.active;
        // An override may have gone away while the lower renderer was warming. Recover only to
        // the tier that automatic selection still allows, even when the previous one was higher.
        let automatic = self.device.under(ceiling);
        let lowered_from =
            (id < previous.id && id.class() == automatic.class() && id < automatic).then_some(automatic);
        let ladder = Ladder::entered(self.table.get(id), &self.ladder, lowered_from, now);
        self.active = ActiveTier { id, source: TierSource::Ladder };
        self.install_ladder(ladder);
        tracing::info!(
            target: LOG_TARGET,
            tier = id.name(),
            from = previous.id.name(),
            "quality tier changed by the thermal ladder"
        );
        Some(previous)
    }

    /// The player's settings.
    pub fn settings(&self) -> QualitySettings {
        self.settings
    }

    /// Takes the player's new settings (M4 T3). Dynamic resolution and the render scale follow from the next
    /// frame. A tier they choose, or automatic in place of one, waits for [`Self::wanted_tier`] and
    /// [`Self::change_tier`]; so do shadows and ambient occlusion, which only a new renderer changes.
    pub fn set_settings(&mut self, settings: QualitySettings) {
        let ceiling = match (self.settings.ceiling, settings.ceiling) {
            (Some(kept), Some(new)) if kept.class() == new.class() => Some(kept.min(new)),
            (kept, new) => kept.or(new),
        };
        let settings = QualitySettings { ceiling, ..settings };
        if settings != self.settings {
            tracing::info!(target: LOG_TARGET, ?settings, "quality settings");
        }
        self.settings = settings;
    }

    /// The tier `r.tier` or the player chose, if either did: one the ladder never changes ([`Self::wanted_tier`]).
    fn chosen(&self) -> Option<ActiveTier> {
        let chosen = choose_tier(TIER.get(), self.settings.tier, self.device);
        (chosen.source != TierSource::Device).then_some(chosen)
    }

    /// The tier the game should change to at its next pause or wipe (M4 T3), if not the active one: the one
    /// `r.tier` or the player chose; with neither, automatic, the ladder's request, or the device's tier in
    /// place of one a choice had made active. A chosen tier holds whatever the heat, its ladder stepping down
    /// only within it: the player asked for that look. The game builds its renderer from
    /// [`Self::render_settings_of`] off the frame first, then calls [`Self::change_tier`].
    pub fn wanted_tier(&self) -> Option<TierId> {
        let wanted = match self.chosen() {
            Some(chosen) => chosen.id,
            None => match self.active.source {
                TierSource::Setting | TierSource::Cvar => self.ladder.tier_request().unwrap_or(self.device),
                TierSource::Device | TierSource::Ladder => self.ladder.tier_request()?,
            },
        };
        let wanted = wanted.under(self.settings.ceiling);
        (wanted != self.active.id).then_some(wanted)
    }

    /// What a renderer for tier `id` is made with, under the player's settings: [`Self::render_settings`] for a
    /// tier not yet active.
    pub fn render_settings_of(&self, id: TierId) -> RenderSettings {
        self.fixed_size(self.settings_for(self.table.get(id)))
    }

    /// Makes [`Self::wanted_tier`] active, at `now` on the ladder's clock, once the game has the new tier's
    /// renderer: at a pause or a wipe, never in a fight's frame. Returns the tier it replaced, for
    /// [`Self::restore`] if the renderer can't be taken after all. A ladder's tier starts at its deepest rung
    /// short of a tier ([`Self::take_tier_request`]); a chosen one, or the device's, at the top.
    pub fn change_tier(&mut self, now: Duration) -> Option<ActiveTier> {
        let id = self.wanted_tier()?;
        self.seen = TIER.get();
        let chosen = self.chosen();
        if chosen.is_none() && self.ladder.tier_request() == Some(id) {
            return self.take_tier_request(now);
        }
        let previous = self.active;
        let source = chosen.map_or(TierSource::Device, |chosen| chosen.source);
        let ladder = Ladder::new(self.table.get(id));
        self.active = ActiveTier { id, source };
        self.install_ladder(ladder);
        tracing::info!(
            target: LOG_TARGET,
            tier = id.name(),
            from = previous.id.name(),
            ?source,
            device_by = %self.selected_by,
            "quality tier changed"
        );
        Some(previous)
    }

    /// Allow for deliberate pacing (player or battery saver) in the dynamic resolution budget.
    pub fn set_resolution_cap(&mut self, cap: Option<NonZeroU32>) {
        if self.resolution_cap != cap {
            self.resolution_cap = cap;
            self.dynamic.set_budget(self.tier().resolution_budget_at(self.capped_rate()));
        }
    }

    fn capped_rate(&self) -> u32 {
        let rate = self.frame_rate().map_or(self.tier().frame_rate, NonZeroU32::get);
        self.resolution_cap.map_or(rate, |cap| cap.get().min(rate))
    }

    /// Start both controllers for the new tier, retaining the current pair until adoption.
    fn install_ladder(&mut self, ladder: Ladder) {
        let previous = std::mem::replace(&mut self.ladder, ladder);
        let dynamic = self.fresh_dynamic();
        self.previous = Some((previous, std::mem::replace(&mut self.dynamic, dynamic)));
    }

    fn fresh_dynamic(&self) -> DynamicResolution {
        let budget = self.tier().resolution_budget_at(self.capped_rate());
        DynamicResolution::new(budget, self.timestamps)
    }

    pub fn active(&self) -> ActiveTier {
        self.active
    }

    pub fn table(&self) -> &TierTable {
        &self.table
    }

    /// What a renderer for the active tier is created with, under the player's settings.
    pub fn render_settings(&self) -> RenderSettings {
        self.fixed_size(self.tier_settings())
    }

    /// The active tier's settings under the player's, before [`Self::fixed_size`]: for an app that overrides some
    /// of them, then resolves what it made once.
    pub fn tier_settings(&self) -> RenderSettings {
        self.settings_for(self.tier())
    }

    /// `settings` with MetalFX's scalers, whose textures are fixed-size, resolved for the render scale's steps
    /// (M6 W17a, W17b): while dynamic resolution is on, the temporal scaler to TAAU ([`fixed_size_upscaler`]) and
    /// the spatial one to the edge upscaler ([`Upscaler::fixed_size`]), with one warning a process and
    /// [`RenderSettings::upscaler_fallback`] saying why, which the renderer made with them keeps
    /// ([`QualityStats::upscaler_fallback`]). [`Self::render_settings`] calls it; an app that overrides the tier's
    /// upscalers calls it on [`Self::tier_settings`] with its overrides. It changes nothing else: what the renderer
    /// that draws runs is [`Self::follow_renderer`]'s.
    pub fn fixed_size(&self, settings: RenderSettings) -> RenderSettings {
        let dynamic = self.wants_gpu_timing();
        let temporal_upscaler = fixed_size_upscaler(settings.temporal_upscaler, dynamic);
        let upscaler = settings.upscaler.fixed_size(dynamic);
        if (temporal_upscaler, upscaler) == (settings.temporal_upscaler, settings.upscaler) {
            return settings;
        }
        static WARNED: AtomicBool = AtomicBool::new(false);
        if !WARNED.swap(true, Ordering::Relaxed) {
            tracing::warn!(target: LOG_TARGET, "dynamic resolution is on: MetalFX's fixed-size scalers give way");
        }
        let upscaler_fallback = Some(UpscalerFallback::DynamicResolution);
        RenderSettings { temporal_upscaler, upscaler, upscaler_fallback, ..settings }
    }

    /// Follows the renderer that draws (M6 W17a): call it once a frame, before [`Self::follow_heat`] and
    /// [`Self::render_scale`], so the ladder steps for the renderer it will draw with. While it
    /// runs MetalFX's temporal scaler ([`Renderer::holds_scene_size`](crate::Renderer::holds_scene_size)),
    /// the render scale holds at its base: dynamic resolution's controller is off, and the thermal ladder skips its
    /// `Scale` rungs, so heat takes the next rung that relieves something and no step makes a scaler again on
    /// the frame. What its settings run, and why one gave way, are what [`Self::update_tier`] re-decides from.
    pub fn follow_renderer(&mut self, renderer: &crate::Renderer) {
        self.follow(Running::of(renderer.settings(), renderer.holds_scene_size()));
    }

    fn follow(&mut self, running: Running) {
        self.running = running;
        self.ladder.hold_scale(running.holds);
    }

    /// What a renderer for `tier` is made with, under the player's settings.
    fn settings_for(&self, tier: &QualityTier) -> RenderSettings {
        let class = tier.id.class();
        let tier = tier.render_settings_on(&self.profile);
        self.settings.shed.shed(RenderSettings {
            shadows: tier.shadows.filter(|_| self.settings.shadows.resolve(true)),
            ambient_occlusion: self.settings.ambient_occlusion.resolve(tier.ambient_occlusion, class),
            adaptation: tier.adaptation && self.settings.adaptation.resolve(true),
            glare: if self.settings.glare.resolve(true) { tier.glare } else { GlareSettings::OFF },
            ..tier
        })
    }

    /// Follows `r.tier`. When it changed since the last call to a choice that selects another
    /// tier, that tier becomes active and the one it replaced is returned: the app then makes a
    /// new renderer from [`Self::render_settings`], or calls [`Self::restore`] with it if that
    /// fails. The cvar isn't followed again until it changes again.
    pub fn update_tier(&mut self) -> Option<ActiveTier> {
        let choice = TIER.get();
        if choice == self.seen {
            return self.refix();
        }
        self.seen = choice;
        let next = choose_tier(choice, self.settings.tier, self.device);
        let next = ActiveTier { id: next.id.under(self.settings.ceiling), ..next };
        let previous = std::mem::replace(&mut self.active, next);
        if previous.id == next.id {
            return None;
        }
        let ladder = Ladder::new(self.tier());
        self.install_ladder(ladder);
        tracing::info!(
            target: LOG_TARGET,
            tier = next.id.name(),
            from = previous.id.name(),
            source = ?next.source,
            device_by = %self.selected_by,
            "quality tier changed"
        );
        Some(previous)
    }

    /// The active tier again, for a new renderer, when `r.dynamic_resolution` changed under the renderer that
    /// draws so that [`Self::fixed_size`] would resolve its MetalFX scalers otherwise (M6 W17a): they give way, or
    /// come back. Asked once a change: a renderer that can't be made isn't asked for again while the value
    /// stands, and once nothing is due the next change asks again. Only an app
    /// that follows `r.tier` here re-decides (the sandbox); a stage's game and the editor keep the renderer
    /// they made until the next tier change.
    fn refix(&mut self) -> Option<ActiveTier> {
        let dynamic = self.wants_gpu_timing();
        let running = self.running;
        let due = if dynamic {
            running.metal_fx
        } else {
            running.fallback == Some(UpscalerFallback::DynamicResolution)
        };
        if !due {
            self.refixed_for = None;
            return None;
        }
        if self.refixed_for == Some(dynamic) {
            return None;
        }
        self.refixed_for = Some(dynamic);
        self.previous = None;
        Some(self.active)
    }

    /// Makes the next lower tier of the active one's class active, for good: a renderer for the active tier
    /// couldn't be built (M4 H9, a boot's). It becomes [`QualitySettings::ceiling`], so neither the player's
    /// choice, `r.tier` nor the ladder's climb asks for the tier it fell from again. Its ladder starts at the top.
    /// Returns the tier it fell back to, or `None` at its class's lowest, where nothing is left to fall back to.
    pub fn fall_back(&mut self) -> Option<TierId> {
        let from = self.active.id;
        let to = from.lower()?;
        self.settings.ceiling = Some(to);
        self.active.id = to;
        self.ladder = Ladder::new(self.table.get(to));
        self.previous = None;
        self.dynamic = self.fresh_dynamic();
        tracing::warn!(
            target: LOG_TARGET,
            tier = to.name(),
            from = from.name(),
            "a renderer couldn't be built at the quality tier: it falls back to the next lower"
        );
        Some(to)
    }

    /// Makes `previous` (from [`Self::update_tier`] or [`Self::take_tier_request`]) active again,
    /// with its ladder, scale and timing history as they were. A same-tier scaler change keeps both.
    pub fn restore(&mut self, previous: ActiveTier) {
        self.active = previous;
        if let Some((ladder, dynamic)) = self.previous.take() {
            self.ladder = ladder;
            self.dynamic = dynamic;
        }
    }

    /// Whether dynamic resolution is on, so the frame graph should time passes on the GPU
    /// ([`GraphExecutor::set_gpu_timing`](crate::graph::GraphExecutor::set_gpu_timing)).
    pub fn wants_gpu_timing(&self) -> bool {
        DYNAMIC_RESOLUTION.get().resolve(self.settings.dynamic_resolution)
    }

    /// The render scale for the next frame into an output of `size`, given what `timing`
    /// measured: the base scale, lowered by dynamic resolution while it is on. Pass it to
    /// [`Renderer::set_render_scale`](crate::Renderer::set_render_scale) before recording.
    pub fn render_scale(&mut self, size: (u32, u32), timing: &FrameTiming) -> f32 {
        if let Some(pinned) = self.pinned {
            return pinned;
        }
        let cvar = RENDER_SCALE.get();
        let base = if cvar > 0.0 {
            cvar
        } else {
            self.settings.render_scale.unwrap_or_else(|| self.tier().resolution.base_scale(size.1))
        };
        let base = if base.is_finite() { base.clamp(MIN_RENDER_SCALE, 1.0) } else { 1.0 };
        // Under MetalFX's temporal scaler the scale holds at its base (`follow_renderer`).
        let held = self.running.holds;
        self.dynamic.set_enabled(self.wants_gpu_timing() && !held);
        self.dynamic.limit_floor(MIN_RENDER_SCALE / base);
        self.dynamic.set_ceiling(if held { 1.0 } else { self.ladder.state().scale });
        let (width, height) = scaled_size(size, base);
        let factor = if self.draws_world {
            self.dynamic.update(timing, width as f32 * height as f32)
        } else {
            self.dynamic.hold(timing);
            self.dynamic.factor()
        };
        self.base_scale = base;
        self.render_scale = (base * factor).clamp(MIN_RENDER_SCALE, 1.0);
        self.render_scale
    }

    /// The scale on materials' outline LOD cutoffs (`r.outline_distance`, 1 unless tuned): pass it
    /// to [`Renderer::set_outline_distance`](crate::Renderer::set_outline_distance) before
    /// recording.
    pub fn outline_distance(&self) -> f32 {
        let scale = OUTLINE_DISTANCE.get();
        if scale.is_finite() { scale.max(0.0) } else { 1.0 }
    }

    pub fn stats(&self) -> QualityStats {
        QualityStats {
            tier: self.active,
            device_tier: self.device,
            base_scale: self.base_scale,
            render_scale: self.pinned.unwrap_or(self.render_scale),
            dynamic: self.dynamic.stats(),
            ladder: self.ladder.stats(),
            upscaler_fallback: self.upscaler_fallback(),
        }
    }

    /// Why the renderer that draws runs no MetalFX scaler its settings asked for, if dynamic resolution resolved
    /// it away.
    fn upscaler_fallback(&self) -> Option<UpscalerFallback> {
        self.running.fallback
    }
}

fn is_zero(value: &u32) -> bool {
    *value == 0
}

#[cfg(test)]
mod tests {
    use std::sync::{PoisonError, RwLock};

    use super::*;
    use crate::{Supersample, WaterCaustics};

    /// The module's cvars are process-wide: whatever makes a [`Quality`] reads them, one test sets them.
    static CVARS_IN_USE: RwLock<()> = RwLock::new(());

    /// A device whose adapter reports no vendor and no name, which the GPU table never knows.
    fn device(class: FormFactor, gpu: GpuKind, backend: GpuBackend, ram_gib: u32) -> DeviceProfile {
        DeviceProfile {
            class,
            gpu,
            backend,
            vendor: 0,
            adapter: String::new(),
            ram_mib: ram_gib * 1024,
            timestamps: true,
            handheld: false,
        }
    }

    /// `profile` with its adapter named `name` by `vendor`.
    fn named(profile: DeviceProfile, vendor: u32, name: &str) -> DeviceProfile {
        DeviceProfile { vendor, adapter: name.into(), ..profile }
    }

    /// The shipped table with `edit` applied to `id`'s tier, unchecked.
    fn edited(id: TierId, edit: impl FnOnce(&mut QualityTier)) -> Vec<QualityTier> {
        let mut tiers = TierTable::shipped().tiers;
        edit(tiers.iter_mut().find(|tier| tier.id == id).unwrap());
        tiers
    }

    fn invalid_field(tiers: Vec<QualityTier>) -> &'static str {
        match TierTable::new(tiers) {
            Err(TierError::Invalid { field, .. }) => field,
            other => panic!("expected an invalid field, got {other:?}"),
        }
    }

    /// Every tier's shadow maps fit Vulkan 1.1's least 2D texture side, the least of any device the
    /// engine takes (`sapphire_rhi::caps`), so a shipped tier never meets `RenderError::ShadowMapTooLarge`.
    #[test]
    fn the_shipped_tiers_shadow_maps_fit_every_device() {
        for tier in TierTable::shipped().tiers() {
            assert!(tier.shadows.check_limit(4096).is_ok(), "{}", tier.id);
        }
    }

    /// M6 F5, F5b, F5c: every shipped tier keeps the main pass's own depth, and the desktops give an integrated GPU
    /// on Metal the scene prepass's, with the tier's own runs; a tier's `by_gpu` gives the first matching GPU its
    /// main pass, and a table may say so.
    #[test]
    fn a_gpu_family_may_choose_its_main_pass() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let table = TierTable::shipped();
        let apple =
            TierRule { gpus: vec![GpuKind::Integrated], backends: vec![GpuBackend::Metal], min_ram_mib: 0 };
        let mac = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Metal, 16);
        let pc = device(FormFactor::Desktop, GpuKind::Discrete, GpuBackend::Vulkan, 16);
        for tier in table.tiers() {
            assert_eq!(tier.main_depth, MainDepth::Own, "{}", tier.id);
            let desktop = matches!(tier.id, TierId::DesktopHigh | TierId::DesktopLow);
            let chosen: Vec<_> = tier.by_gpu.iter().map(|choice| (&choice.when, choice.main_depth)).collect();
            let expected = if desktop { vec![(&apple, MainDepth::FromPrepass)] } else { vec![] };
            assert_eq!(chosen, expected, "{}", tier.id);
            let on_mac = tier.render_settings_on(&mac);
            assert_eq!(on_mac.main_depth_from_prepass(), desktop, "{}", tier.id);
            assert_eq!(on_mac.draw_runs, tier.render_settings().draw_runs, "{}: the tier's runs", tier.id);
            assert_eq!(on_mac.half_precision, tier.render_settings().half_precision, "{}", tier.id);
            assert_eq!(on_mac.temporal_upscaler, tier.render_settings().temporal_upscaler, "{}", tier.id);
            assert_eq!(tier.render_settings_on(&pc), tier.render_settings(), "{}: another GPU's", tier.id);
        }
        let tiers = edited(TierId::DesktopHigh, |tier| {
            tier.by_gpu = vec![GpuChoice {
                when: apple.clone(),
                main_depth: MainDepth::FromPrepass,
                opaque_runs: true,
                half_precision: None,
                temporal_upscaler: None,
            }];
        });
        let text = TierTable::new(tiers).expect("valid").to_ron().expect("write");
        let read_back = TierTable::from_ron(&text).expect("read back");
        let tier = read_back.get(TierId::DesktopHigh);
        let on_mac = tier.render_settings_on(&mac);
        assert_eq!(
            (on_mac.main_depth, on_mac.draw_runs),
            (MainDepth::FromPrepass, DrawRuns::EveryViewOpaque)
        );
        assert!(on_mac.main_depth_from_prepass());
        assert_eq!(tier.render_settings_on(&pc), tier.render_settings(), "another GPU takes the tier's own");
        assert_eq!(tier.render_settings().main_depth, MainDepth::Own);
        // The quality a device makes takes its GPU's choice for every tier it makes settings for.
        let quality = Quality::new(read_back.clone(), &GpuTable::shipped(), &mac, QualitySettings::default());
        assert_eq!(quality.render_settings_of(TierId::DesktopHigh).main_depth, MainDepth::FromPrepass);
        let quality = Quality::new(read_back, &GpuTable::shipped(), &pc, QualitySettings::default());
        assert_eq!(quality.render_settings_of(TierId::DesktopHigh).main_depth, MainDepth::Own);
        // A phone tier, without temporal AA, can't take it: the table refuses the choice rather than ignore it.
        let phone = |edit: fn(&mut QualityTier)| invalid_field(edited(TierId::MobileHigh, edit));
        assert_eq!(phone(|tier| tier.main_depth = MainDepth::FromPrepass), "main_depth");
        assert_eq!(
            phone(|tier| {
                let when = TierRule { gpus: vec![GpuKind::Integrated], backends: vec![], min_ram_mib: 0 };
                tier.by_gpu = vec![GpuChoice {
                    when,
                    main_depth: MainDepth::FromPrepass,
                    opaque_runs: true,
                    half_precision: None,
                    temporal_upscaler: None,
                }];
            }),
            "main_depth"
        );
    }

    /// M6 P7: a GPU family's entry may name its half-precision arm, which the first matching GPU takes in place of
    /// the tier's; one that names none keeps the tier's own, and any other GPU the tier's. A half upscale is refused
    /// on a tier that doesn't upscale along edges, the tier's own or a family's.
    #[test]
    fn a_gpu_family_may_choose_its_half_precision() {
        let apple =
            TierRule { gpus: vec![GpuKind::Integrated], backends: vec![GpuBackend::Metal], min_ram_mib: 0 };
        let choice = |half_precision| GpuChoice {
            when: apple.clone(),
            main_depth: MainDepth::Own,
            opaque_runs: true,
            half_precision,
            temporal_upscaler: None,
        };
        let tiers = edited(TierId::MobileHigh, |tier| {
            tier.half_precision = HalfPrecision::Upscaler;
            tier.by_gpu = vec![choice(Some(HalfPrecision::Character))];
        });
        let text = TierTable::new(tiers).expect("valid").to_ron().expect("write");
        let read_back = TierTable::from_ron(&text).expect("read back");
        let tier = read_back.get(TierId::MobileHigh);
        let iphone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Metal, 8);
        let android = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        assert_eq!(tier.render_settings_on(&iphone).half_precision, HalfPrecision::Character);
        assert_eq!(
            tier.render_settings_on(&android).half_precision,
            HalfPrecision::Upscaler,
            "the tier's own"
        );
        // An entry written for the main pass alone keeps the tier's arm, and writes no half precision.
        let tiers = edited(TierId::MobileHigh, |tier| {
            tier.half_precision = HalfPrecision::Both;
            tier.by_gpu = vec![choice(None)];
        });
        let table = TierTable::new(tiers).expect("valid");
        let text = table.to_ron().expect("write");
        assert_eq!(text.matches("half_precision").count(), TierId::ALL.len(), "the tiers' alone: {text}");
        assert_eq!(
            table.get(TierId::MobileHigh).render_settings_on(&iphone).half_precision,
            HalfPrecision::Both
        );
        // The desktops upscale with temporal AA, never along edges: a half upscale there would build nothing.
        let desktop = |edit: fn(&mut QualityTier)| invalid_field(edited(TierId::DesktopHigh, edit));
        assert_eq!(desktop(|tier| tier.half_precision = HalfPrecision::Upscaler), "half_precision");
        assert_eq!(
            desktop(|tier| {
                let when = TierRule { gpus: vec![GpuKind::Integrated], backends: vec![], min_ram_mib: 0 };
                tier.by_gpu = vec![GpuChoice {
                    when,
                    main_depth: MainDepth::Own,
                    opaque_runs: false,
                    half_precision: Some(HalfPrecision::Both),
                    temporal_upscaler: None,
                }];
            }),
            "half_precision"
        );
        let character = edited(TierId::DesktopHigh, |tier| tier.half_precision = HalfPrecision::Character);
        assert!(TierTable::new(character).is_ok(), "the character's arm needs no upscale");
    }

    /// M6 W17a: MetalFX's temporal scaler, the tier's or a GPU family's, only where the tier runs temporal AA; a
    /// family's choice in place of the tier's; TAAU while dynamic resolution is on, and where the device has no
    /// MetalFX. Every shipped tier keeps TAAU until the timed pair says otherwise.
    #[test]
    fn metal_fx_needs_temporal_aa_a_fixed_render_size_and_the_device() {
        let table = TierTable::shipped();
        for id in TierId::ALL {
            assert_eq!(table.get(id).temporal_upscaler, TemporalUpscaler::Taau, "{id}");
        }
        let apple =
            TierRule { gpus: vec![GpuKind::Integrated], backends: vec![GpuBackend::Metal], min_ram_mib: 0 };
        let choice = |temporal_upscaler| GpuChoice {
            when: apple.clone(),
            main_depth: MainDepth::Own,
            opaque_runs: false,
            half_precision: None,
            temporal_upscaler,
        };
        // The phones have no temporal AA to stand in for, by the tier or by a family.
        let phone = |edit: &dyn Fn(&mut QualityTier)| invalid_field(edited(TierId::MobileHigh, edit));
        assert_eq!(phone(&|tier| tier.temporal_upscaler = TemporalUpscaler::MetalFx), "temporal_upscaler");
        assert_eq!(
            phone(&|tier| tier.by_gpu = vec![choice(Some(TemporalUpscaler::MetalFx))]),
            "temporal_upscaler"
        );
        // A desktop tier: Apple's GPUs take the family's choice, the rest the tier's.
        let tiers =
            edited(TierId::DesktopHigh, |tier| tier.by_gpu = vec![choice(Some(TemporalUpscaler::MetalFx))]);
        let table = TierTable::new(tiers).expect("valid");
        let tier = table.get(TierId::DesktopHigh);
        let mac = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Metal, 16);
        let laptop = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Vulkan, 16);
        assert_eq!(tier.render_settings_on(&mac).temporal_upscaler, TemporalUpscaler::MetalFx);
        assert_eq!(tier.render_settings_on(&laptop).temporal_upscaler, TemporalUpscaler::Taau);
        // Dynamic resolution steps the scene's size, which MetalFX's scaler is made for: TAAU rides the steps out.
        for upscaler in TemporalUpscaler::ALL {
            assert_eq!(fixed_size_upscaler(upscaler, false), upscaler);
            assert_eq!(fixed_size_upscaler(upscaler, true), TemporalUpscaler::Taau);
        }
        // A device without MetalFX's temporal scaler falls back, and says why.
        assert_eq!(TemporalUpscaler::MetalFx.on(true), (TemporalUpscaler::MetalFx, None));
        assert_eq!(
            TemporalUpscaler::MetalFx.on(false),
            (TemporalUpscaler::Taau, Some(UpscalerFallback::NoMetalFx))
        );
        assert_eq!(TemporalUpscaler::Taau.on(false), (TemporalUpscaler::Taau, None));
        // M6 W17b: MetalFX's spatial scaler is a dev arm, never a tier's (its fallbacks are `post::upscale`'s).
        assert_eq!(phone(&|tier| tier.upscaler = Upscaler::MetalFx { sharpen: 50 }), "upscaler");
    }

    /// M6 F5b: a tier's GPU entries are one a family. An entry that no device reaches, since an earlier entry's
    /// rule takes every device its rule does, is refused (pairwise: [`TierRule::covers`]) rather than silently skipped; a narrower rule before a
    /// wider one is the way to give one family its own choices within another's.
    #[test]
    fn a_gpu_entry_an_earlier_entry_covers_is_refused() {
        let rule = |gpus: &[GpuKind], backends: &[GpuBackend], min_ram_mib| TierRule {
            gpus: gpus.to_vec(),
            backends: backends.to_vec(),
            min_ram_mib,
        };
        let apple = rule(&[GpuKind::Integrated], &[GpuBackend::Metal], 0);
        let integrated = rule(&[GpuKind::Integrated], &[], 0);
        assert!(apple.covers(&apple));
        assert!(integrated.covers(&apple) && !apple.covers(&integrated));
        assert!(TierRule::default().covers(&apple), "a rule with no conditions takes every device");
        let roomy_apple = rule(&[GpuKind::Integrated], &[GpuBackend::Metal], 16_000);
        assert!(apple.covers(&roomy_apple) && !roomy_apple.covers(&apple), "by RAM");
        let either = rule(&[GpuKind::Integrated, GpuKind::Discrete], &[GpuBackend::Metal], 0);
        assert!(either.covers(&apple) && !apple.covers(&either), "by kind");
        let vulkan = rule(&[GpuKind::Integrated], &[GpuBackend::Vulkan], 0);
        assert!(!apple.covers(&vulkan) && !vulkan.covers(&apple), "disjoint");

        let choice = |when: &TierRule, main_depth| GpuChoice {
            when: when.clone(),
            main_depth,
            opaque_runs: false,
            half_precision: None,
            temporal_upscaler: None,
        };
        let table = |entries: Vec<GpuChoice>| {
            TierTable::new(edited(TierId::DesktopHigh, |tier| tier.by_gpu = entries))
        };
        // Apple's within the integrated GPUs, then the rest of them: each reached.
        let narrow_first =
            table(vec![choice(&apple, MainDepth::FromPrepass), choice(&integrated, MainDepth::Own)]);
        let tier = narrow_first.expect("valid").get(TierId::DesktopHigh).clone();
        let mac = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Metal, 16);
        let laptop = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Vulkan, 16);
        assert_eq!(tier.render_settings_on(&mac).main_depth, MainDepth::FromPrepass);
        assert_eq!(tier.render_settings_on(&laptop).main_depth, MainDepth::Own);
        // The wider rule first leaves Apple's entry unreached, and two entries for one family leave the second so.
        let refused = |entries| invalid_field(edited(TierId::DesktopHigh, |tier| tier.by_gpu = entries));
        let wide_first = vec![choice(&integrated, MainDepth::Own), choice(&apple, MainDepth::FromPrepass)];
        assert_eq!(refused(wide_first), "by_gpu");
        let twice = vec![choice(&apple, MainDepth::FromPrepass), choice(&apple, MainDepth::Own)];
        assert_eq!(refused(twice), "by_gpu");
        let disjoint =
            table(vec![choice(&apple, MainDepth::FromPrepass), choice(&vulkan, MainDepth::FromPrepass)]);
        assert!(disjoint.is_ok(), "two families apart");
    }

    #[test]
    fn the_shipped_table_is_valid_and_round_trips() {
        let table = TierTable::shipped();
        assert_eq!(table.tiers().len(), 4);
        let text = table.to_ron().expect("write");
        assert!(
            text.starts_with("(\n    type: \"sapphire::render::TierTable\",\n    version: 1,\n"),
            "{text}"
        );
        assert_eq!(TierTable::from_ron(&text).expect("read back"), table);
        for id in TierId::ALL {
            assert_eq!(table.get(id).id, id);
        }
    }

    /// The far dressing's switch (M6 W22b) reads from the table's text and writes back as it was, Mobile-Low's off,
    /// and a table that leaves it out is refused, as every knob is.
    #[test]
    fn the_far_dressing_switch_round_trips() {
        use TierId::*;
        let text = TierTable::shipped().to_ron().expect("write");
        assert_eq!(text.matches("far_dressing: false,").count(), 1, "Mobile-Low's alone");
        let read = TierTable::from_ron(&text).expect("read back");
        assert!(!read.get(MobileLow).far_dressing && read.get(MobileHigh).far_dressing);
        let flipped = text.replace("far_dressing: false,", "far_dressing: true,");
        assert!(TierTable::from_ron(&flipped).expect("reads").get(MobileLow).far_dressing);
        let written = TierTable::new(edited(MobileHigh, |tier| tier.far_dressing = false)).expect("valid");
        let again = TierTable::from_ron(&written.to_ron().expect("write")).expect("read back");
        assert!(!again.get(MobileHigh).far_dressing, "an edit round-trips");
        let left_out = text.replacen("far_dressing: true,", "", 1);
        let error = TierTable::from_ron(&left_out).expect_err("a knob left out").to_string();
        assert!(error.contains("far_dressing"), "{error}");
    }

    #[test]
    fn desktop_tiers_resolve_with_taa_and_phones_with_msaa() {
        // Desktop tiers: temporal AA with MSAA off, otherwise the default settings, which the
        // golden scenes from before M1 R7 pin with 4× MSAA instead (`--aa msaa`). At 640×360 and
        // 1920×1080 (the goldens' and the bench's sizes) both render at native height. The
        // radial blur takes 16 taps on Desktop-High and the default 12 on Desktop-Low (M1 P3).
        let table = TierTable::shipped();
        for (id, taps) in [(TierId::DesktopHigh, 16), (TierId::DesktopLow, 12)] {
            let tier = table.get(id);
            let shadows = Some(tier.shadows);
            let post_effects = PostEffectSettings { radial_blur_taps: taps };
            let ambient_occlusion = tier.ambient_occlusion;
            let expected = RenderSettings {
                msaa: Msaa::Off,
                temporal: true,
                shadows,
                post_effects,
                ambient_occlusion,
                inset: tier.inset,
                depth_of_field: DepthOfFieldSettings { view: true, insets: true },
                distortion: DistortionResolution::Half,
                // Screen-space reflections (M6 W10): half the scene's size on Desktop-High, a quarter on Desktop-Low.
                screen_reflections: if id == TierId::DesktopHigh {
                    ScreenReflections::Half
                } else {
                    ScreenReflections::Quarter
                },
                shafts: true,
                adaptation: true,
                // Glare (M6 V15): six arms on Desktop-High, four on Desktop-Low.
                glare: if id == TierId::DesktopHigh {
                    GlareSettings { arms: 6, length: 0.12 }
                } else {
                    GlareSettings { arms: 4, length: 0.1 }
                },
                moon_shafts: true,
                // Froxel fog (M6 V14a), in zones that opt in.
                froxels: true,
                culling: tier.culling,
                levels: LevelSettings { mode: LevelsMode::On, bias: tier.lod_bias },
                precipitation: tier.precipitation,
                // Spec §3.3's proposed row (M6 N8b): 24,000 and 16,000 stateless particles.
                stateless_particles: if id == TierId::DesktopHigh { 24_000 } else { 16_000 },
                // The sea's grid (M6 H1b): Desktop-Low 6 rings of 48 squares, Desktop-High the default 7 of 64; both
                // refract (M6 W4) and draw the sun's caustics, with the dive pass (M6 H4).
                water: if id == TierId::DesktopHigh {
                    WaterSettings {
                        refraction: true,
                        caustics: WaterCaustics::Dive,
                        ..WaterSettings::default()
                    }
                } else {
                    let ocean =
                        crate::OceanSettings { rings: 6, cells: 48, ..crate::OceanSettings::default() };
                    WaterSettings {
                        ocean,
                        refraction: true,
                        caustics: WaterCaustics::Dive,
                        ..WaterSettings::default()
                    }
                },
                // Spec §3.4's grass rings (M6 W15a): 60 and 45 m.
                foliage_field: FieldSettings {
                    grass_ring: if id == TierId::DesktopHigh { 60 } else { 45 },
                    ..FieldSettings::default()
                },
                // The sky cube's face every other frame on Desktop-High (M6 W4b's step), every frame on Desktop-Low.
                sky: SkySettings {
                    cube_interval: if id == TierId::DesktopHigh { 2 } else { 1 },
                    ..SkySettings::default()
                },
                ..RenderSettings::default()
            };
            assert_eq!(tier.render_settings(), expected, "{id}");
            // M6 V7's pools, the stage's.
            assert_eq!(tier.footprints, if id == TierId::DesktopHigh { 64 } else { 48 }, "{id}");
            assert!(tier.far_dressing, "{id}: every far rock and landmark (M6 W22b)");
            // No MSAA, so an inset supersamples: a cut-in too, until E2's probe prices 1.5× (M6 E2).
            let twice = (tier.inset.supersample, tier.inset.cutin_supersample);
            assert_eq!(
                twice,
                (Supersample::Two, Supersample::Two),
                "{id}: no MSAA, so an inset supersamples"
            );
            assert!(!tier.inset.cutin_filter, "{id}: no 1× cut-in, so none filtered");
            assert_eq!(tier.resolution.base_scale(360), 1.0, "{id}");
            assert_eq!(tier.resolution.base_scale(1080), 1.0, "{id}: the bench's size");
        }
        // Phones: 4× MSAA kept on tile and no temporal AA (the renderer makes the multisampled
        // attachments transient: `renderer::tests`).
        for id in [TierId::MobileHigh, TierId::MobileLow] {
            let settings = table.get(id).render_settings();
            assert_eq!((settings.msaa, settings.temporal), (Msaa::X4, false), "{id}");
            // No froxel fog (M6 V14a): a phone builds and lights none, whatever its zone.
            assert!(!settings.froxels, "{id}");
            // The phones' main view runs the buildings too (M5 D2, `QualityTier::opaque_runs`); the
            // desktops' draws them a call a draw, as the default does (above).
            assert_eq!(settings.draw_runs, DrawRuns::EveryViewOpaque, "{id}");
            assert_eq!(
                (settings.light_path, settings.max_lights),
                (LightPath::PerObject, 8),
                "{id}: spec §3.4's mobile budget"
            );
            assert_eq!(settings.post_effects.radial_blur_taps, 8, "{id}");
            // Mobile-High grows three quarters of the meadow's grass in its 40 m ring (M6 G11b, the meadow's kill
            // line), Mobile-Low half in its 25 m ring (M6 G11); the desktops all of it.
            let density = if id == TierId::MobileHigh { 75 } else { 50 };
            assert_eq!(settings.foliage_field.grass_density, density, "{id}");
            let once = (settings.inset.supersample, settings.inset.cutin_supersample);
            assert_eq!(
                once,
                (Supersample::One, Supersample::One),
                "{id}: an inset takes the main pass's MSAA"
            );
            // Depth of field reads temporal AA's depth, so a phone's main view has none; Mobile-High softens
            // an inset's backdrop (M5 L8).
            let insets = id == TierId::MobileHigh;
            assert_eq!(settings.depth_of_field, DepthOfFieldSettings { view: false, insets }, "{id}");
            // Bends' offsets at a quarter on Mobile-High, none on Mobile-Low (M5 L6).
            let distortion = if insets { DistortionResolution::Quarter } else { DistortionResolution::Off };
            assert_eq!(settings.distortion, distortion, "{id}");
            // No screen-space reflections (M6 W10): no temporal AA's history to trace into.
            assert_eq!(settings.screen_reflections, ScreenReflections::Off, "{id}");
            // The edge upscaler and its sharpen (M5 L14): phones only, as no TAA upsamples their frames.
            assert!(settings.upscaler.edge(), "{id}");
            // Light shafts (M5 L13) on Mobile-High, not Mobile-Low, and since M6 F3 the phones' one reader of the
            // scene prepass: capsule AO alone, no velocity, so the prepass runs on Mobile-High's shaft frames alone.
            assert_eq!(settings.shafts, insets, "{id}");
            assert_eq!(settings.reads_scene_prepass(), settings.shafts, "{id}");
            assert_eq!(settings.ambient_occlusion.gtao, None, "{id}");
            let unshafted = RenderSettings { shafts: false, ..settings };
            assert!(!unshafted.reads_scene_prepass(), "{id}: shafts off, as Mobile-Low, nothing reads it");
            // Stateless particles drawn at most (M6 N8b, spec §3.3's proposed row).
            assert_eq!(settings.stateless_particles, if insets { 6_000 } else { 3_000 }, "{id}");
            // Eye adaptation (M6 V4) on Mobile-High; Mobile-Low keeps the authored exposure (m6-plan §3).
            assert_eq!(settings.adaptation, insets, "{id}");
            // Footprints' pools (M6 V7).
            assert_eq!(table.get(id).footprints, if insets { 32 } else { 16 }, "{id}");
            // Far dressing (M6 W22b) on Mobile-High, not Mobile-Low.
            assert_eq!(table.get(id).far_dressing, insets, "{id}");
            // No glare on either phone (M6 V15, spec §3.3's row): nothing built, nothing drawn.
            assert_eq!(settings.glare, GlareSettings::OFF, "{id}");
        }
        // And on both desktops, whose temporal AA runs the prepass every frame, shafts or not.
        for id in [TierId::DesktopHigh, TierId::DesktopLow] {
            let settings = table.get(id).render_settings();
            assert!(settings.shafts && settings.temporal, "{id}");
        }
        // Grass's interaction buffer (M6 W15b): 256 texels over 32 m on the desktops, 128 on Mobile-High, and
        // none on Mobile-Low, which pushes from its four nearest bodies.
        for (id, texels, near) in [
            (TierId::DesktopHigh, 256, 0),
            (TierId::DesktopLow, 256, 0),
            (TierId::MobileHigh, 128, 0),
            (TierId::MobileLow, 0, 4),
        ] {
            let trail = table.get(id).render_settings().grass_trail;
            assert_eq!((trail.texels, trail.extent, trail.near_bodies), (texels, 32, near), "{id}");
        }
        // Deep snow's press in it (M6 V8a, spec §3.4): 512 texels on the desktops, 256 on Mobile-High, none on
        // Mobile-Low.
        for (id, texels) in [
            (TierId::DesktopHigh, 512),
            (TierId::DesktopLow, 512),
            (TierId::MobileHigh, 256),
            (TierId::MobileLow, 0),
        ] {
            assert_eq!(table.get(id).render_settings().snow_press.texels, texels, "{id}");
        }
        // Light beams (M6 V10): 8, 8, 4 and 2 a frame; the moon's shafts wherever there are shafts.
        for (id, cap) in [
            (TierId::DesktopHigh, 8),
            (TierId::DesktopLow, 8),
            (TierId::MobileHigh, 4),
            (TierId::MobileLow, 2),
        ] {
            let settings = table.get(id).render_settings();
            assert_eq!(settings.beams.cap, cap, "{id}");
            assert_eq!(settings.moon_shafts, settings.shafts, "{id}");
        }
    }

    #[test]
    fn phones_take_cheaper_environment_specular() {
        use crate::EnvironmentSpecular as Specular;
        let table = TierTable::shipped();
        let specular = |id| table.get(id).render_settings().environment.specular;
        // The desktop tiers draw the default, which the golden images render with.
        assert_eq!(specular(TierId::DesktopHigh), Specular::Full);
        assert_eq!(specular(TierId::DesktopLow), Specular::Full);
        assert_eq!(specular(TierId::MobileHigh), Specular::Approximate);
        assert_eq!(specular(TierId::MobileLow), Specular::Off);
    }

    #[test]
    fn mobile_low_reads_the_probe_grid_per_vertex() {
        let table = TierTable::shipped();
        let lookup = |id| table.get(id).render_settings().environment.probes;
        for id in [TierId::DesktopHigh, TierId::DesktopLow, TierId::MobileHigh] {
            assert_eq!(lookup(id), crate::ProbeLookup::PerPixel, "{id}");
        }
        assert_eq!(lookup(TierId::MobileLow), crate::ProbeLookup::PerVertex);
    }

    #[test]
    fn every_tier_has_capsule_ao_and_gtao_runs_on_the_desktops() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let table = TierTable::shipped();
        for id in TierId::ALL {
            let occlusion = table.get(id).render_settings().ambient_occlusion;
            assert!(occlusion.capsules, "{id}");
            // Mobile-High's capsules alone since M6 F3.
            assert_eq!(occlusion.gtao.is_some(), id.class() == FormFactor::Desktop, "{id}");
        }
        // The desktop tiers search alike, so golden images match on every desktop GPU.
        let desktop = |id| table.get(id).ambient_occlusion.gtao;
        assert_eq!(desktop(TierId::DesktopHigh), Some(GtaoSettings::DESKTOP));
        assert_eq!(desktop(TierId::DesktopLow), Some(GtaoSettings::DESKTOP));
        // The player's setting over the tier's.
        let tier = table.get(TierId::MobileLow).ambient_occlusion;
        let mobile = FormFactor::Mobile;
        assert_eq!(OcclusionSetting::Auto.resolve(tier, mobile), tier);
        assert_eq!(OcclusionSetting::Off.resolve(tier, mobile), AmbientOcclusion::OFF);
        assert_eq!(
            OcclusionSetting::Capsules.resolve(tier, mobile),
            AmbientOcclusion { capsules: true, gtao: None }
        );
        // `Full` on a tier without GTAO takes its class's: on Mobile-High, what it drew before M6 F3, which the
        // probes' `full` arm prices.
        let mobile_high = table.get(TierId::MobileHigh).ambient_occlusion;
        let full = AmbientOcclusion { capsules: true, gtao: Some(GtaoSettings::MOBILE) };
        assert_eq!(OcclusionSetting::Full.resolve(mobile_high, mobile), full);
        assert_eq!(OcclusionSetting::Full.resolve(tier, mobile), full);
        assert_eq!(GtaoSettings::MOBILE, GtaoSettings { slices: 1, steps: 4, radius: 0.75 });
        let capsules = AmbientOcclusion { capsules: true, gtao: None };
        let desktop = OcclusionSetting::Full.resolve(capsules, FormFactor::Desktop);
        assert_eq!(desktop.gtao, Some(GtaoSettings::DESKTOP));
        let desktop_low = table.get(TierId::DesktopLow).ambient_occlusion;
        assert_eq!(
            OcclusionSetting::Full.resolve(desktop_low, FormFactor::Desktop),
            desktop_low,
            "its own GTAO"
        );
        // Through a quality's settings, as the sandbox's `--ao full` reaches them.
        let asked = quality(QualitySettings {
            tier: Some(TierId::MobileHigh),
            ambient_occlusion: OcclusionSetting::Full,
            ..QualitySettings::default()
        });
        assert_eq!(asked.render_settings().ambient_occlusion, full);
        // Mobile-High's first rung still sheds GTAO, so a player's `Full` is the first thing the heat takes, and
        // on the tier's own capsules the step sheds nothing.
        let Rung::Shed(first) = &table.get(TierId::MobileHigh).ladder[0] else {
            panic!("Mobile-High's first rung sheds passes in place");
        };
        assert!(first.contains(&OptionalPass::Gtao));
        let shed =
            |settings: RenderSettings| first.iter().fold(settings, |settings, pass| pass.shed(settings));
        assert_eq!(shed(asked.render_settings()).ambient_occlusion, capsules);
        let shipped = table.get(TierId::MobileHigh).render_settings();
        assert_eq!(OptionalPass::Gtao.shed(shipped), shipped, "nothing to shed on capsules alone");
    }

    #[test]
    fn base_scales_hold_the_internal_height() {
        let table = TierTable::shipped();
        // Mobile-Low's ~590 rows on an iPhone 12 in landscape (2532×1170).
        let mobile_low = table.get(TierId::MobileLow).resolution.base_scale(1170);
        assert!((mobile_low * 1170.0 - 590.0).abs() < 1.0, "{mobile_low}");
        // Desktop-High: 1440p native, or 4K upsampled from 1440 rows by temporal AA.
        let desktop_high = &table.get(TierId::DesktopHigh).resolution;
        assert_eq!(desktop_high.base_scale(1440), 1.0);
        assert_eq!(scaled_size((3840, 2160), desktop_high.base_scale(2160)), (2560, 1440));
        // Desktop-Low: 1080 rows.
        let desktop_low = &table.get(TierId::DesktopLow).resolution;
        assert_eq!(desktop_low.base_scale(1080), 1.0);
        assert_eq!(scaled_size((2560, 1440), desktop_low.base_scale(1440)), (1920, 1080));
        assert_eq!(scaled_size((3840, 2160), desktop_low.base_scale(2160)), (1920, 1080));
        let tiny = Resolution { scale: 1.0, max_height: Some(10), dynamic_floor: 1.0 };
        assert_eq!(tiny.base_scale(1000), MIN_RENDER_SCALE, "never below the minimum");
    }

    /// A change to one tier, and the field it makes invalid.
    type BadValue = (TierId, &'static str, fn(&mut QualityTier));

    #[test]
    fn bad_values_are_rejected() {
        use TierId::*;
        let cases: [BadValue; 22] = [
            (DesktopHigh, "resolution.scale", |tier| tier.resolution.scale = 0.0),
            (DesktopHigh, "resolution.scale", |tier| tier.resolution.scale = 1.5),
            (DesktopLow, "resolution.scale", |tier| tier.resolution.scale = f32::NAN),
            (MobileHigh, "resolution.max_height", |tier| tier.resolution.max_height = Some(0)),
            (MobileLow, "resolution.dynamic_floor", |tier| tier.resolution.dynamic_floor = 0.1),
            (MobileLow, "frame_rate", |tier| tier.frame_rate = 0),
            (MobileLow, "gpu_frame_ms", |tier| tier.gpu_frame_ms = 40.0),
            (DesktopLow, "gpu_frame_ms", |tier| tier.gpu_frame_ms = -1.0),
            (DesktopHigh, "bloom_levels", |tier| tier.bloom_levels = 7),
            (DesktopHigh, "max_lights", |tier| tier.max_lights = 2000),
            (MobileHigh, "shadows.cascades", |tier| tier.shadows.cascades = 5),
            (MobileHigh, "shadows.resolution", |tier| tier.shadows.resolution = 1000),
            (DesktopLow, "shadows.distance", |tier| tier.shadows.distance = 0),
            (DesktopHigh, "shadows.cached_cascades", |tier| tier.shadows.cached_cascades = 4),
            (MobileLow, "shadows.cached_cascades", |tier| tier.shadows.cached_cascades = 2),
            (DesktopHigh, "shadows.character_resolution", |tier| tier.shadows.character_resolution = 100),
            (DesktopLow, "shadows.light_latch.frames", |tier| tier.shadows.light_latch.frames = 121),
            (MobileLow, "shadows.light_latch.steps", |tier| tier.shadows.light_latch.steps = 0),
            (DesktopLow, "lod_bias", |tier| tier.lod_bias = f32::INFINITY),
            (DesktopHigh, "ambient_occlusion.gtao.slices", |tier| {
                tier.ambient_occlusion.gtao = Some(GtaoSettings { slices: 9, ..GtaoSettings::DESKTOP });
            }),
            (MobileHigh, "ambient_occlusion.gtao.radius", |tier| {
                tier.ambient_occlusion.gtao = Some(GtaoSettings { radius: -1.0, ..GtaoSettings::DESKTOP });
            }),
            (MobileLow, "reflections.cube_size", |tier| tier.reflections.cube_size = 100),
        ];
        for (id, field, edit) in cases {
            assert_eq!(invalid_field(edited(id, edit)), field, "{id}");
        }

        let mut tiers = TierTable::shipped().tiers;
        tiers.retain(|tier| tier.id != MobileHigh);
        assert_eq!(TierTable::new(tiers.clone()), Err(TierError::Missing(MobileHigh)));
        tiers.push(tiers[0].clone());
        tiers.push(TierTable::shipped().get(MobileHigh).clone());
        assert!(matches!(TierTable::new(tiers), Err(TierError::Duplicate(_))));
        let rules = edited(MobileLow, |tier| tier.select_when.push(TierRule::default()));
        assert_eq!(TierTable::new(rules), Err(TierError::ConditionalLowest(MobileLow)));
    }

    #[test]
    fn omitted_foliage_options_default_but_misspelled_ones_do_not() {
        let tier = |field| TierTable::from_ron(&SHIPPED.replacen("wind_levels: 3,", field, 1));
        assert_eq!(tier("wind_levels: 1,").unwrap().get(TierId::DesktopHigh).foliage.wind_levels, 1);
        assert!(tier("wind_levles: 1,").is_err());
        assert_eq!(tier("").unwrap().get(TierId::DesktopHigh).foliage.wind_levels, 3);
    }

    #[test]
    fn omitting_reserved_fields_preserves_frame_settings() {
        let text = SHIPPED
            .lines()
            .filter(|line| {
                let line = line.trim_start();
                !line.starts_with("screen_space_outlines:") && !line.starts_with("max_particles:")
            })
            .collect::<Vec<_>>()
            .join("\n");
        let table = TierTable::from_ron(&text).unwrap();
        let shipped = TierTable::shipped();
        for tier in table.tiers() {
            assert!(!tier.screen_space_outlines);
            assert_eq!(tier.max_particles, 0);
            assert_eq!(tier.render_settings(), shipped.get(tier.id).render_settings());
        }
    }

    #[test]
    fn documents_are_checked_as_they_load() {
        let text = TierTable::shipped().to_ron().unwrap().replace("bloom_levels: 5,", "bloom_levels: 9,");
        let error = TierTable::from_ron(&text).unwrap_err().to_string();
        assert!(error.contains("bloom_levels"), "{error}");
        // The active stateless limit stays required.
        let text = TierTable::shipped().to_ron().unwrap().replacen("stateless_particles: 24000,", "", 1);
        assert!(TierTable::from_ron(&text).is_err());
        let newer = SHIPPED.replace("version: 1", "version: 2");
        assert!(matches!(TierTable::from_ron(&newer), Err(DocumentError::TooNew { found: 2, current: 1 })));
    }

    /// §3.4's zone texture pools, with Mobile-Low's at 400 MiB (m5-plan §3, M5 M2).
    #[test]
    fn each_tier_has_its_texture_pool() {
        use TierId::*;
        let table = TierTable::shipped();
        let pools = [DesktopHigh, DesktopLow, MobileHigh, MobileLow].map(|id| table.get(id).texture_pool_mib);
        assert_eq!(pools, [2560, 2560, 600, 400]);
        assert_eq!(invalid_field(edited(MobileLow, |tier| tier.texture_pool_mib = 0)), "texture_pool_mib");
        let raises =
            [DesktopHigh, DesktopLow, MobileHigh, MobileLow].map(|id| table.get(id).texture_raise_kib);
        // The desktops' 8 MiB is M5 Z2's paced walks' (the phones' 2 MiB still placeholders).
        assert_eq!(raises, [8192, 8192, 2048, 2048]);
        assert_eq!(invalid_field(edited(MobileLow, |tier| tier.texture_raise_kib = 0)), "texture_raise_kib");
    }

    /// The most encoders a frame records into (M6 J3): the desktops keep the six measured on this Mac's nine
    /// workers, and the phones record on fewer than their pools could wake (`tiers.ron` says why).
    #[test]
    fn each_tier_has_its_most_encoders() {
        use TierId::*;
        let table = TierTable::shipped();
        let most = [DesktopHigh, DesktopLow, MobileHigh, MobileLow].map(|id| table.get(id).max_encoders);
        assert_eq!(most, [crate::graph::MAX_ENCODERS, crate::graph::MAX_ENCODERS, 4, 3]);
        assert_eq!(invalid_field(edited(MobileLow, |tier| tier.max_encoders = 0)), "max_encoders");
        assert_eq!(invalid_field(edited(DesktopHigh, |tier| tier.max_encoders = 17)), "max_encoders");
    }

    /// The most ambient motes a zone's ambience lays (M6 V9, spec §3.4's proposed row), each within the tier's
    /// stateless particles, which draw them.
    #[test]
    fn each_tier_has_its_most_ambient_motes() {
        use TierId::*;
        let table = TierTable::shipped();
        let most = [DesktopHigh, DesktopLow, MobileHigh, MobileLow].map(|id| table.get(id).ambient_motes);
        assert_eq!(most, [1_500, 1_000, 600, 250]);
        let over = |tier: &mut QualityTier| tier.ambient_motes = tier.stateless_particles + 1;
        assert_eq!(invalid_field(edited(MobileLow, over)), "ambient_motes");
    }

    #[test]
    fn selection_follows_the_device_class_and_gpu() {
        use FormFactor::{Desktop, Mobile};
        use GpuBackend::{Dx12, Metal, Vulkan};
        use GpuKind::{Cpu, Discrete, Integrated, Virtual};
        let table = TierTable::shipped();
        let gpus = GpuTable::shipped();
        let pick = |profile: DeviceProfile| table.select(&gpus, &profile).tier;
        // Desktop-High: a discrete GPU, or Apple silicon, with 16 GB.
        assert_eq!(pick(device(Desktop, Discrete, Vulkan, 32)), TierId::DesktopHigh);
        assert_eq!(pick(device(Desktop, Discrete, Dx12, 16)), TierId::DesktopHigh);
        assert_eq!(pick(device(Desktop, Integrated, Metal, 16)), TierId::DesktopHigh, "M2 Pro");
        assert_eq!(pick(device(Desktop, Integrated, Metal, 8)), TierId::DesktopLow, "M1 8 GB");
        assert_eq!(pick(device(Desktop, Integrated, Vulkan, 16)), TierId::DesktopLow, "Steam Deck");
        assert_eq!(pick(device(Desktop, Discrete, Vulkan, 8)), TierId::DesktopLow);
        // Software and paravirtual GPUs (the golden-image runners) take the lowest tier.
        assert_eq!(pick(device(Desktop, Cpu, Vulkan, 64)), TierId::DesktopLow, "lavapipe");
        assert_eq!(pick(device(Desktop, Virtual, Metal, 16)), TierId::DesktopLow);
        // Phones: 8 GB for Mobile-High, never a desktop tier.
        assert_eq!(pick(device(Mobile, Integrated, Metal, 8)), TierId::MobileHigh, "iPhone 15 Pro");
        assert_eq!(pick(device(Mobile, Integrated, Vulkan, 12)), TierId::MobileHigh);
        assert_eq!(pick(device(Mobile, Integrated, Metal, 4)), TierId::MobileLow, "iPhone 12");
        assert_eq!(pick(device(Mobile, Integrated, Vulkan, 6)), TierId::MobileLow, "Snapdragon 865");
        assert_eq!(pick(device(Mobile, GpuKind::Other, Vulkan, 4)), TierId::MobileLow, "an emulator");
        assert_eq!(pick(device(Mobile, Discrete, Vulkan, 64)).class(), Mobile);
    }

    /// M4 T4: a desktop adapter the GPU table knows takes no higher than its family's ceiling, and the
    /// selection says which rule chose.
    #[test]
    fn a_known_gpu_takes_no_higher_than_its_family() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use FormFactor::{Desktop, Mobile};
        use GpuKind::{Discrete, Integrated};
        let table = TierTable::shipped();
        let gpus = GpuTable::shipped();
        let pick = |profile: DeviceProfile| table.select(&gpus, &profile);
        let discrete = |ram_gib, vendor, name| {
            named(device(Desktop, Discrete, GpuBackend::Vulkan, ram_gib), vendor, name)
        };
        let rules = |gpu: Option<&str>| SelectedBy::Rules { gpu: gpu.map(Into::into) };
        // A GTX 1060 with 16 GB, which the RAM rule alone made Desktop-High.
        let gtx_1060 = discrete(16, 0x10DE, "NVIDIA GeForce GTX 1060 6GB");
        assert_eq!(
            pick(gtx_1060.clone()),
            Selection {
                tier: TierId::DesktopLow,
                by: SelectedBy::Gpu { family: "GeForce GTX".into(), rules: TierId::DesktopHigh },
            }
        );
        // A known high-end card: Desktop-High, with the RAM rule still deciding under its ceiling.
        let rtx_3070 = |ram_gib| discrete(ram_gib, 0x10DE, "NVIDIA GeForce RTX 3070");
        assert_eq!(
            pick(rtx_3070(32)),
            Selection { tier: TierId::DesktopHigh, by: rules(Some("GeForce RTX")) }
        );
        assert_eq!(pick(rtx_3070(8)), Selection { tier: TierId::DesktopLow, by: rules(Some("GeForce RTX")) });
        let rx_6700 = discrete(16, 0x1002, "AMD Radeon RX 6700 XT");
        assert_eq!(pick(rx_6700).tier, TierId::DesktopHigh);
        // The weak discrete GPUs the frame review found taking Desktop-High on 14 GB of RAM or more (M6 Z3).
        for (vendor, name) in [
            (0x10DE, "NVIDIA GeForce 940MX"),
            (0x10DE, "Quadro P1000"),
            (0x10DE, "NVIDIA RTX A2000"),
            (0x1002, "AMD Radeon RX 6550M"),
            (0x1002, "AMD Radeon RX 640"),
            (0x1002, "AMD Radeon 540X"),
            (0x1002, "AMD Radeon HD 8790M"),
            (0x1002, "AMD Radeon Pro WX 4100"),
            (0x8086, "Intel(R) Arc(TM) A550M Graphics"),
        ] {
            let selection = pick(discrete(16, vendor, name));
            assert_eq!(selection.tier, TierId::DesktopLow, "{name}");
            assert!(matches!(selection.by, SelectedBy::Gpu { rules: TierId::DesktopHigh, .. }), "{name}");
        }
        // An adapter the table doesn't know falls to the rules unchanged.
        let unknown = discrete(16, 0x10DE, "NVIDIA GeForce RTX 6090");
        assert_eq!(pick(unknown), Selection { tier: TierId::DesktopHigh, by: rules(None) });
        // Apple silicon on Metal reports no vendor: the name alone. An M1 with 16 GB is Desktop-Low, an M2 Pro
        // Desktop-High.
        let apple = |ram_gib, name| named(device(Desktop, Integrated, GpuBackend::Metal, ram_gib), 0, name);
        assert_eq!(pick(apple(16, "Apple M1")).tier, TierId::DesktopLow);
        assert_eq!(pick(apple(16, "Apple M2 Pro")).tier, TierId::DesktopHigh);
        // Phones never read the table, and a handheld keeps its own rule.
        let phone = named(device(Mobile, Integrated, GpuBackend::Metal, 8), 0, "Apple M1");
        assert_eq!(pick(phone), Selection { tier: TierId::MobileHigh, by: rules(None) });
        let handheld = discrete(32, 0x10DE, "NVIDIA GeForce RTX 4090").handheld(true);
        assert_eq!(pick(handheld), Selection { tier: TierId::DesktopLow, by: SelectedBy::Handheld });
        // The player's tier, and `r.tier` over it (`overrides_take_precedence_in_order`), still win.
        let chosen = QualitySettings { tier: Some(TierId::DesktopHigh), ..QualitySettings::default() };
        let quality = Quality::new(table.clone(), &gpus, &gtx_1060, chosen);
        assert_eq!(quality.active(), ActiveTier { id: TierId::DesktopHigh, source: TierSource::Setting });
        assert_eq!(quality.stats().device_tier, TierId::DesktopLow);
    }

    /// M4 T4: the adapters goldens are drawn on select exactly what they did before the GPU table, at any RAM:
    /// CI's lavapipe and WARP, macOS runners' paravirtual GPU, the Apple M5 the Metal goldens came from (the
    /// MacBook), and the Apple M5 Max they're drawn on since (the Mac Studio, M6 B10), which no row names either:
    /// each at its own machine's RAM takes Desktop-High by the rules. wgpu's Metal backend reports the paravirtual
    /// device as integrated (unified memory), never virtual, so it is Desktop-Low by its runner's 7 GiB alone, and
    /// the desktops' `by_gpu` entry (M6 F5b, F5c) takes it as it takes the Macs: CI's Metal goldens draw the
    /// depth-equal main pass too, as the Metal goldens committed from this Mac do.
    #[test]
    fn golden_adapters_select_as_before_the_gpu_table() {
        use GpuBackend::{Dx12, Metal, Vulkan};
        use GpuKind::{Cpu, Integrated};
        let table = TierTable::shipped();
        let shipped = GpuTable::shipped();
        let none = GpuTable::new(Vec::new()).unwrap();
        let adapters = [
            (Cpu, Vulkan, 0x10005, "llvmpipe (LLVM 15.0.7, 256 bits)", 24, TierId::DesktopLow, false),
            (Cpu, Dx12, 0x1414, "Microsoft Basic Render Driver", 24, TierId::DesktopLow, false),
            (Integrated, Metal, 0, "Apple Paravirtual device", 7, TierId::DesktopLow, true),
            (Integrated, Metal, 0, "Apple M5", 24, TierId::DesktopHigh, true),
            (Integrated, Metal, 0, "Apple M5 Max", 128, TierId::DesktopHigh, true),
        ];
        for (gpu, backend, vendor, name, its_ram, at_its_ram, prepass) in adapters {
            for ram_gib in [4, 8, 16, 24, 64, 128] {
                let profile = named(device(FormFactor::Desktop, gpu, backend, ram_gib), vendor, name);
                let selection = table.select(&shipped, &profile);
                assert_eq!(selection, table.select(&none, &profile), "{name} with {ram_gib} GiB");
                assert_eq!(selection.by, SelectedBy::Rules { gpu: None }, "{name}");
            }
            let profile = named(device(FormFactor::Desktop, gpu, backend, its_ram), vendor, name);
            let selected = table.select(&shipped, &profile).tier;
            assert_eq!(selected, at_its_ram, "{name} at {its_ram} GiB");
            let settings = table.get(selected).render_settings_on(&profile);
            assert_eq!(settings.main_depth_from_prepass(), prepass, "{name}: the prepass's depth");
        }
    }

    #[test]
    fn a_handheld_starts_on_its_class_s_lowest_tier() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let table = TierTable::shipped();
        let gpus = GpuTable::shipped();
        let pick = |profile: &DeviceProfile| table.select(&gpus, profile).tier;
        // A Steam Deck, as `sapphire_platform` names it: Desktop-Low, whatever a later handheld's GPU and RAM.
        let deck = device(FormFactor::Desktop, GpuKind::Integrated, GpuBackend::Vulkan, 16).handheld(true);
        assert_eq!(pick(&deck), TierId::DesktopLow);
        let stronger = device(FormFactor::Desktop, GpuKind::Discrete, GpuBackend::Vulkan, 32).handheld(true);
        assert_eq!(pick(&stronger), TierId::DesktopLow);
        assert_eq!(pick(&stronger.handheld(false)), TierId::DesktopHigh);
        let quality = Quality::new(table, &gpus, &deck, QualitySettings::default());
        assert_eq!(quality.active(), ActiveTier { id: TierId::DesktopLow, source: TierSource::Device });
    }

    #[test]
    fn profiles_name_the_gpu_as_wgpu_reports_it() {
        // `DeviceProfile::new` reads these two from `GpuCaps::adapter`.
        assert_eq!(GpuKind::from(wgpu::DeviceType::Cpu), GpuKind::Cpu);
        assert_eq!(GpuKind::from(wgpu::DeviceType::IntegratedGpu), GpuKind::Integrated);
        assert_eq!(GpuKind::from(wgpu::DeviceType::DiscreteGpu), GpuKind::Discrete);
        assert_eq!(GpuKind::from(wgpu::DeviceType::VirtualGpu), GpuKind::Virtual);
        assert_eq!(GpuBackend::from(wgpu::Backend::Metal), GpuBackend::Metal);
        assert_eq!(GpuBackend::from(wgpu::Backend::Dx12), GpuBackend::Dx12);
        assert_eq!(GpuBackend::from(wgpu::Backend::Noop), GpuBackend::Other);
    }

    #[test]
    fn overrides_take_precedence_in_order() {
        use TierId::*;
        let device = DesktopHigh;
        assert_eq!(
            choose_tier(TierChoice::Auto, None, device),
            ActiveTier { id: device, source: TierSource::Device }
        );
        assert_eq!(
            choose_tier(TierChoice::Auto, Some(MobileLow), device),
            ActiveTier { id: MobileLow, source: TierSource::Setting }
        );
        assert_eq!(
            choose_tier(TierChoice::Tier(DesktopLow), Some(MobileLow), device),
            ActiveTier { id: DesktopLow, source: TierSource::Cvar },
            "the cvar wins over the player's setting"
        );
        assert!(Switch::Auto.resolve(true) && !Switch::Auto.resolve(false));
        assert!(Switch::On.resolve(false) && !Switch::Off.resolve(true));
    }

    #[test]
    fn cvar_choices_round_trip() {
        for choice in [TierChoice::Auto].into_iter().chain(TierId::ALL.map(TierChoice::Tier)) {
            assert_eq!(TierChoice::from_bits(choice.to_bits()), choice);
            assert_eq!(TierChoice::parse(&choice.to_value().to_string()), Some(choice));
            assert_eq!(TierChoice::from_value(choice.to_value()), Some(choice));
        }
        assert_eq!(TierChoice::parse("Mobile-Low"), Some(TierChoice::Tier(TierId::MobileLow)));
        assert_eq!(TierChoice::parse("ultra"), None);
        for id in TierId::ALL {
            assert_eq!(TierId::from_key(id.key()), Some(id));
        }
        for switch in [Switch::Auto, Switch::On, Switch::Off] {
            assert_eq!(Switch::parse(&switch.to_value().to_string()), Some(switch));
        }
    }

    /// A [`Quality`] for a desktop that selects Desktop-High, with `settings`.
    fn quality(settings: QualitySettings) -> Quality {
        let profile = device(FormFactor::Desktop, GpuKind::Discrete, GpuBackend::Vulkan, 32);
        Quality::new(TierTable::shipped(), &GpuTable::shipped(), &profile, settings)
    }

    #[test]
    fn cpu_timing_respects_a_deliberate_30_hz_cap() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let mut profile = device(FormFactor::Desktop, GpuKind::Discrete, GpuBackend::Vulkan, 32);
        profile.timestamps = false;
        for (cap, ms, drops) in [(None, 17, false), (Some(30), 33, false), (None, 33, true)] {
            let mut quality = Quality::new(
                TierTable::shipped(),
                &GpuTable::shipped(),
                &profile,
                QualitySettings::default(),
            );
            quality.set_resolution_cap(cap.and_then(NonZeroU32::new));
            quality.dynamic.set_enabled(true);
            for frame in 1..=24 {
                let timing = FrameTiming { frame, gpu: None, frame_time: Duration::from_millis(ms) };
                quality.dynamic.update(&timing, 1_000_000.0);
            }
            assert_eq!(quality.dynamic.factor() < 1.0, drops);
        }
    }

    /// Under the player's 30 fps a frame-rate rung holds nothing more, so letting it go leaves the frame its budget:
    /// a GPU three fifths loaded there has room for it, and at the tier's 60 it hasn't.
    #[test]
    fn a_frame_rate_rung_under_a_30_hz_cap_comes_back() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use sapphire_core::thermal::ThermalState;
        for (cap, climbs) in [(Some(30), true), (None, false)] {
            let mut quality = quality(QualitySettings::default());
            quality.set_resolution_cap(cap.and_then(NonZeroU32::new));
            quality.dynamic.set_enabled(true);
            let reading = |state| ThermalReading { state, ..ThermalReading::default() };
            quality.follow_heat(Duration::ZERO, &reading(ThermalState::Severe));
            let capped = quality.ladder.state();
            assert_eq!(capped.frame_rate, Some(30), "every rung short of a tier");
            let gpu = quality.tier().resolution_budget_at(30).gpu_frame.mul_f32(0.6);
            for frame in 1..=30 * 180u64 {
                let timing = FrameTiming {
                    frame,
                    gpu: Some((frame.saturating_sub(1), gpu)),
                    frame_time: Duration::from_millis(33),
                };
                quality.dynamic.update(&timing, 1_000_000.0);
                let now = Duration::from_secs_f64(frame as f64 / 30.0);
                quality.follow_heat(now, &reading(ThermalState::Nominal));
            }
            let depth = if climbs { 0 } else { capped.depth };
            assert_eq!(quality.ladder.state().depth, depth, "capped at {cap:?}");
        }
    }

    /// A phone whose first view is too heavy for it takes rungs, the 30 fps cap among them, and wins back all of it in
    /// the lighter one after, though its GPU's clock never shows the room: it fills nine tenths of each frame.
    #[test]
    fn a_phone_wins_back_what_a_heavy_view_took() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        let mut quality =
            Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, QualitySettings::default());
        assert_eq!(quality.active().id, TierId::MobileHigh);
        quality.dynamic.set_enabled(true);
        let (mut now, mut frame, mut deepest, mut late) = (0.0, 1u64, 0, 0);
        let (mut gpu, mut length) = (0.0, 1.0 / 60.0);
        while now < 300.0 {
            quality.follow_heat(Duration::from_secs_f64(now), &ThermalReading::default());
            quality.dynamic.set_ceiling(quality.ladder.state().scale);
            let timing = FrameTiming {
                frame,
                gpu: Some((frame - 1, Duration::from_secs_f64(gpu))),
                frame_time: Duration::from_secs_f64(length),
            };
            let factor = f64::from(quality.dynamic.update(&timing, 1_000_000.0));
            let pace = 1.0 / f64::from(quality.frame_rate().expect("a rate").get());
            let work = if now < 20.0 { 0.036 } else { 0.012 } * factor * factor;
            gpu = work.max(0.9 * pace);
            length = pace.max((work * 60.0).ceil() / 60.0);
            late += u32::from(now > 20.0 && length > pace);
            deepest = deepest.max(quality.ladder.state().depth);
            now += length;
            frame += 1;
        }
        assert_eq!((deepest, quality.ladder.state(), late), (5, LadderState::TOP, 0));
        assert_eq!((quality.dynamic.factor(), quality.tier_request()), (1.0, None));
    }

    /// A load that lowers a phone's scale starts the hold of heat's rung again: the frame has no room yet.
    #[test]
    fn a_load_holds_the_rung_heat_took_on_a_phone() {
        use sapphire_core::thermal::ThermalState::{Light, Nominal};
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        let mut quality =
            Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, QualitySettings::default());
        quality.dynamic.set_enabled(true);
        let (mut lowered, mut back) = (None, None);
        for frame in 1..=60 * 40u64 {
            let now = frame as f64 / 60.0;
            // Heat for a second, then a load from the tenth until the scale answers it.
            let state = if now < 1.0 { Light } else { Nominal };
            let loaded = now >= 10.0 && lowered.is_none();
            let (gpu, length) = if loaded { (20.0, 2.0 / 60.0) } else { (14.0, 1.0 / 60.0) };
            let gpu = Some((frame.saturating_sub(1), Duration::from_secs_f64(gpu / 1000.0)));
            let timing = FrameTiming { frame, gpu, frame_time: Duration::from_secs_f64(length) };
            quality.dynamic.update(&timing, 1_000_000.0);
            if quality.dynamic.factor() < 1.0 {
                lowered = lowered.or(Some(now));
            }
            quality.follow_heat(
                Duration::from_secs_f64(now),
                &ThermalReading { state, ..ThermalReading::default() },
            );
            if now >= 1.0 && quality.ladder.state().depth == 0 {
                back = back.or(Some(now));
            }
        }
        let (lowered, back) = (lowered.unwrap(), back.unwrap());
        assert!((10.0..11.0).contains(&lowered) && back >= lowered + 10.0, "{lowered} s, {back} s");
    }

    /// A phone that times no GPU passes: a frame lasts the refreshes the ladder's pace is due on, as the platform's
    /// pacer counts them, or as many as its GPU takes, `full_ms` at full scale and an eighth less without the
    /// optional passes.
    struct Untimed {
        quality: Quality,
        full_ms: f32,
        /// The display's refresh rate, 60 unless a test sets it.
        hz: f64,
        /// Every eighth frame takes this many times as long, 1 unless a test sets it.
        eighth: f32,
        /// What the frames so far overpaid, in refreshes.
        carry: f64,
        /// Frames that took longer than their pace.
        missed: u32,
        frame: u64,
        now: f64,
        length: f64,
        /// When the ladder moved, and to what depth.
        moves: Vec<(f64, usize)>,
    }

    impl Untimed {
        fn new(full_ms: f32) -> Self {
            let mut phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
            phone.timestamps = false;
            let settings = QualitySettings::default();
            let mut quality = Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, settings);
            assert_eq!(quality.active().id, TierId::MobileHigh);
            quality.dynamic.set_enabled(true);
            Self {
                quality,
                full_ms,
                hz: 60.0,
                eighth: 1.0,
                carry: 0.0,
                missed: 0,
                frame: 1,
                now: 0.0,
                length: 1.0 / 60.0,
                moves: Vec::new(),
            }
        }

        fn run(&mut self, seconds: f64, heat: sapphire_core::thermal::ThermalState) {
            let reading = ThermalReading { state: heat, ..ThermalReading::default() };
            let end = self.now + seconds;
            while self.now < end {
                if let Some(step) = self.quality.follow_heat(Duration::from_secs_f64(self.now), &reading) {
                    self.moves.push((self.now, step.to.depth));
                }
                let state = self.quality.ladder.state();
                self.quality.dynamic.set_ceiling(state.scale);
                let frame_time = Duration::from_secs_f64(self.length);
                let timing = FrameTiming { frame: self.frame, gpu: None, frame_time };
                let factor = self.quality.dynamic.update(&timing, 1_000_000.0);
                let shed = if state.shed.is_empty() { 1.0 } else { 0.87 };
                let slow = if self.frame.is_multiple_of(8) { self.eighth } else { 1.0 };
                let work = f64::from(self.full_ms * factor * factor * shed * slow) * self.hz / 1000.0;
                let rate = self.quality.frame_rate().expect("a rate").get();
                let owed = self.hz / f64::from(rate) - self.carry;
                let due = (owed - 1e-4).ceil();
                let late = work.ceil() > due;
                self.missed += u32::from(late);
                self.carry = if late { 0.0 } else { due - owed };
                self.length = work.ceil().max(due) / self.hz;
                self.now += self.length;
                self.frame += 1;
            }
        }

        fn depth(&self) -> usize {
            self.quality.ladder.state().depth
        }
    }

    /// A phone whose GPU keeps its frames at their pace by filling `share` of each, at whatever clock that takes.
    /// Returns the depths it moved to in ten cool minutes, and in the ten after a minute's heat.
    fn clocked(share: f64) -> (Vec<usize>, Vec<usize>, Quality) {
        use sapphire_core::thermal::ThermalState::{Nominal, Severe};
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        let mut quality =
            Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, QualitySettings::default());
        assert_eq!(quality.active().id, TierId::MobileHigh);
        quality.dynamic.set_enabled(true);
        let (mut now, mut frame, mut length) = (0.0, 1u64, 0.0);
        let mut run = |quality: &mut Quality, seconds: f64, state| {
            let (end, mut moves) = (now + seconds, Vec::new());
            while now < end {
                let reading = ThermalReading { state, ..ThermalReading::default() };
                moves.extend(
                    quality.follow_heat(Duration::from_secs_f64(now), &reading).map(|step| step.to.depth),
                );
                quality.dynamic.set_ceiling(quality.ladder.state().scale);
                let timing = FrameTiming {
                    frame,
                    gpu: frame.checked_sub(1).map(|last| (last, Duration::from_secs_f64(length * share))),
                    frame_time: Duration::from_secs_f64(length),
                };
                quality.dynamic.update(&timing, 1_000_000.0);
                length = 1.0 / f64::from(quality.frame_rate().expect("a rate").get());
                now += length;
                frame += 1;
            }
            moves
        };
        let cool = run(&mut quality, 600.0, Nominal);
        run(&mut quality, 60.0, Severe);
        let after = run(&mut quality, 600.0, Nominal);
        (cool, after, quality)
    }

    /// Frames in time at the player's 30 are in time from the first on; without that cap a 60 fps tier's are late.
    #[test]
    fn a_phone_capped_from_the_start_keeps_its_scale() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        for (cap, factor) in [(Some(30), 1.0), (None, 0.75)] {
            let mut quality =
                Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, QualitySettings::default());
            quality.dynamic.set_enabled(true);
            quality.set_resolution_cap(cap.and_then(NonZeroU32::new));
            for frame in 1..=1000 {
                let gpu = Some((frame - 1, Duration::from_secs_f64(0.9 / 30.0)));
                let timing = FrameTiming { frame, gpu, frame_time: Duration::from_secs_f64(1.0 / 30.0) };
                quality.dynamic.update(&timing, 1_000_000.0);
            }
            assert_eq!(quality.dynamic.factor(), factor, "{cap:?}");
        }
    }

    /// However much of the frame its governor fills, a phone in time takes no rung, and gets back each that heat
    /// took. (Mobile-High's budget is 78% of the frame.)
    #[test]
    fn a_phone_in_time_keeps_its_rungs_at_any_clock() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        for share in [0.3, 0.5, 0.6, 0.7, 0.8, 0.9, 0.98] {
            let (cool, after, quality) = clocked(share);
            assert!(cool.is_empty(), "{share}: {cool:?}");
            assert_eq!(after, [4, 3, 2, 1, 0], "{share}");
            assert_eq!(quality.dynamic.factor(), 1.0, "{share}");
        }
    }

    /// Without GPU timings a paced frame says nothing of the room left. Heat's rungs come back all the same, and
    /// the scale with them, to where the same load stands on a phone that was never hot.
    #[test]
    fn untimed_frames_give_back_what_heat_took() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use sapphire_core::thermal::ThermalState::{Nominal, Severe};
        // With room at full scale, with room at a lower one, and only at 30 frames a second.
        for (full_ms, depth) in [(10.0, 0), (20.0, 0), (40.0, 5)] {
            let mut cool = Untimed::new(full_ms);
            cool.run(600.0, Nominal);
            assert_eq!(cool.depth(), depth, "{full_ms} ms, never hot: {:?}", cool.moves);
            let mut hot = Untimed::new(full_ms);
            hot.run(5.0, Nominal);
            hot.run(30.0, Severe);
            assert_eq!(hot.depth(), 5, "{full_ms} ms, hot");
            hot.run(600.0, Nominal);
            assert_eq!(hot.depth(), depth, "{full_ms} ms, cool again: {:?}", hot.moves);
            assert_eq!(hot.quality.dynamic.factor(), cool.quality.dynamic.factor(), "{full_ms} ms");
        }
    }

    /// The other side of it: a phone at its limit takes each rung the load needs once, and doesn't try it again
    /// while it's as hot as it was then, whether the heat stays or comes and goes.
    #[test]
    fn untimed_frames_try_a_rung_the_load_needs_once() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use sapphire_core::thermal::ThermalState::{Light, Nominal, Severe};
        for full_ms in [40.0, 80.0] {
            for warm in [Nominal, Light] {
                let mut phone = Untimed::new(full_ms);
                phone.run(30.0, Severe);
                phone.run(600.0, warm);
                let settled = phone.moves.len();
                assert!(settled <= 4, "{full_ms} ms, {warm:?}: {:?}", phone.moves);
                phone.run(3600.0, warm);
                assert_eq!(phone.moves.len(), settled, "{full_ms} ms, {warm:?}: {:?}", phone.moves);
            }
            let mut phone = Untimed::new(full_ms);
            for _ in 0..6 {
                phone.run(300.0, Light);
                phone.run(300.0, Nominal);
            }
            let settled = phone.moves.len();
            for _ in 0..6 {
                phone.run(300.0, Light);
                phone.run(300.0, Nominal);
            }
            assert_eq!(phone.moves.len(), settled, "{full_ms} ms, waves: {:?}", phone.moves);
        }
    }

    /// At 90 or 144 Hz a 60 fps frame is one refresh longer than the next, so the one that comes first after a move
    /// may be a long one: a phone with room keeps its full scale through it.
    #[test]
    fn untimed_frames_of_uneven_length_keep_the_scale() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use sapphire_core::thermal::ThermalState::{Moderate, Nominal, Severe};
        for hz in [90.0, 120.0, 144.0] {
            let mut phone = Untimed::new(10.0);
            phone.hz = hz;
            phone.run(60.0, Nominal);
            assert_eq!(phone.quality.dynamic.factor(), 1.0, "{hz} Hz, never hot");
            for heat in [Severe, Moderate, Severe] {
                phone.run(35.0, heat);
                phone.run(601.0, Nominal);
                assert_eq!(
                    (phone.depth(), phone.quality.dynamic.factor()),
                    (0, 1.0),
                    "{hz} Hz, after {heat:?}"
                );
            }
            assert_eq!(phone.missed, 0, "{hz} Hz");
        }
    }

    /// A rung given back that misses a frame now and then, never for long, goes again, as far down as the load needs:
    /// the phone stood without a miss before it came back.
    #[test]
    fn untimed_frames_take_back_a_rung_that_misses_now_and_then() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        use sapphire_core::thermal::ThermalState::{Nominal, Severe};
        for (eighth, depth) in [(1.1, 1), (1.4, 5)] {
            let mut phone = Untimed::new(29.0);
            phone.eighth = eighth;
            phone.run(60.0, Severe);
            phone.run(300.0, Nominal);
            phone.missed = 0;
            phone.run(1800.0, Nominal);
            assert_eq!((phone.missed, phone.depth()), (0, depth), "{eighth}: {:?}", phone.moves);
        }
    }

    /// A 30 fps rung relieves nothing where the player's cap holds 30 already: the load that would take it takes the
    /// one after it, or none.
    #[test]
    fn pressure_passes_a_frame_rate_rung_under_a_30_hz_cap() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        for (id, depths) in [(TierId::DesktopHigh, vec![2, 4, 6]), (TierId::DesktopLow, vec![2, 4])] {
            let mut quality = quality(QualitySettings { tier: Some(id), ..QualitySettings::default() });
            quality.set_resolution_cap(NonZeroU32::new(30));
            quality.dynamic.set_enabled(true);
            let gpu = quality.tier().resolution_budget_at(30).gpu_frame * 4;
            let mut moves = Vec::new();
            for frame in 1..=30 * 60u64 {
                let timing = FrameTiming {
                    frame,
                    gpu: Some((frame.saturating_sub(1), gpu)),
                    frame_time: Duration::from_millis(33),
                };
                quality.dynamic.update(&timing, 1_000_000.0);
                let now = Duration::from_secs_f64(frame as f64 / 30.0);
                moves.extend(quality.follow_heat(now, &ThermalReading::default()).map(|step| step.to.depth));
            }
            assert_eq!(moves, depths, "{id}");
        }
    }

    /// At a low base scale the controller stops where the renderer's minimum does: its factor
    /// and pixels stay the scene's, under a load that keeps asking for less (OPT-017).
    #[test]
    fn dynamic_resolution_stops_at_what_the_renderer_can_draw() {
        let timing = |frame| FrameTiming {
            frame,
            gpu: Some((frame.saturating_sub(1), Duration::from_secs(1))),
            frame_time: Duration::from_secs(1),
        };
        let mut controller = DynamicResolution::new(
            ResolutionBudget {
                gpu_frame: Duration::from_millis(12),
                frame: Duration::from_millis(16),
                floor: 0.7,
                holds_on_pace: false,
            },
            true,
        );
        for (base, lowest) in [(0.25, 1.0), (0.3, 0.25 / 0.3), (0.5, 0.7), (1.0, 0.7)] {
            controller.set_enabled(false);
            controller.limit_floor(MIN_RENDER_SCALE / base);
            controller.set_enabled(true);
            let mut factor = 1.0;
            for frame in 1..200 {
                factor = controller.update(&timing(frame), 1_000_000.0 * base * base);
            }
            assert!((factor - lowest).abs() < 1e-5, "at {base}: {factor}, not {lowest}");
            assert!(base * factor >= MIN_RENDER_SCALE - 1e-5, "at {base}: {}", base * factor);
            assert_eq!(controller.stats().floor, lowest);
        }
        // A lower base later pulls a factor already past its floor back up to it.
        controller.limit_floor(MIN_RENDER_SCALE / 0.25);
        assert_eq!(controller.factor(), 1.0);
    }

    /// Each optional pass sheds one step of what its tier draws, nothing where it draws none,
    /// and nothing else: the look's own settings stay the tier's.
    #[test]
    fn optional_passes_shed_one_step_and_nothing_else() {
        let _kept = CVARS_IN_USE.read().unwrap_or_else(PoisonError::into_inner);
        let table = TierTable::shipped();
        let desktop_low = table.get(TierId::DesktopLow).render_settings();
        let mobile_low = table.get(TierId::MobileLow).render_settings();
        let shed = |pass: OptionalPass, settings| pass.shed(settings);
        assert_eq!(
            shed(OptionalPass::Gtao, desktop_low).ambient_occlusion,
            AmbientOcclusion { capsules: true, gtao: None }
        );
        assert_eq!(shed(OptionalPass::Gtao, mobile_low), mobile_low, "Mobile-Low has no GTAO");
        assert!(!shed(OptionalPass::Cirrus, desktop_low).sky.cirrus);
        assert_eq!(shed(OptionalPass::Cirrus, mobile_low), mobile_low, "Mobile-Low has no cirrus");
        assert_eq!(shed(OptionalPass::WindLevel, desktop_low).foliage.wind_levels, 2);
        assert_eq!(shed(OptionalPass::WindLevel, mobile_low).foliage.wind_levels, 1);
        assert_eq!(shed(OptionalPass::SkyFaceRate, desktop_low).sky.cube_interval, 2);
        assert_eq!(shed(OptionalPass::SkyFaceRate, mobile_low).sky.cube_interval, 4);
        assert_eq!(shed(OptionalPass::BloomLevel, desktop_low).bloom_levels, 4);
        assert_eq!(shed(OptionalPass::BloomLevel, mobile_low).bloom_levels, 3);
        assert!(desktop_low.shafts && !shed(OptionalPass::Shafts, desktop_low).shafts);
        assert_eq!(shed(OptionalPass::Shafts, mobile_low), mobile_low, "Mobile-Low has no shafts");
        let still = RenderSettings {
            foliage: FoliageSettings { wind_levels: 0, ..mobile_low.foliage },
            ..mobile_low
        };
        assert_eq!(shed(OptionalPass::WindLevel, still), still, "still foliage stays still");
        let slowest =
            RenderSettings { sky: SkySettings { cube_interval: 60, ..mobile_low.sky }, ..mobile_low };
        assert_eq!(shed(OptionalPass::SkyFaceRate, slowest).sky.cube_interval, 60);

        let all: OptionalPasses = OptionalPass::ALL.into_iter().collect();
        for tier in table.tiers() {
            let settings = tier.render_settings();
            let shed = all.shed(settings);
            assert!(shed.sky.validate().is_ok() && shed.foliage.validate().is_ok(), "{}", tier.id);
            // Put back what may be shed: everything else, the look's own, is the tier's.
            let restored = RenderSettings {
                ambient_occlusion: settings.ambient_occlusion,
                sky: settings.sky,
                foliage: settings.foliage,
                bloom_levels: settings.bloom_levels,
                shafts: settings.shafts,
                ..shed
            };
            assert_eq!(restored, settings, "{}", tier.id);
        }
        for pass in OptionalPass::ALL {
            assert_eq!(OptionalPass::from_key(pass.key()), Some(pass));
            assert!(all.contains(pass) && !OptionalPasses::NONE.contains(pass));
        }
        assert_eq!(OptionalPass::from_key("Cirrus"), Some(OptionalPass::Cirrus));
        assert_eq!(OptionalPass::from_key("fog"), None);
        assert_eq!(all.iter().collect::<Vec<_>>(), OptionalPass::ALL);
        let one = OptionalPasses::NONE.with(OptionalPass::Cirrus);
        assert_eq!(one.iter().collect::<Vec<_>>(), [OptionalPass::Cirrus]);
        assert!(OptionalPasses::NONE.is_empty() && !one.is_empty());

        // The player's settings apply first: GTAO asked for and shed is gone.
        let full = quality(QualitySettings {
            ambient_occlusion: OcclusionSetting::Full,
            shed: OptionalPasses::NONE.with(OptionalPass::Gtao),
            ..QualitySettings::default()
        });
        assert_eq!(full.render_settings().ambient_occlusion.gtao, None);
    }

    // The tests below set the module's cvars, which are process-wide, so they run as one.
    #[test]
    fn quality_follows_cvars_and_settings() {
        let _set = CVARS_IN_USE.write().unwrap_or_else(PoisonError::into_inner);
        let timing = FrameTiming::default();
        // The player's tier and scale apply under `auto`.
        let mut player = quality(QualitySettings {
            tier: Some(TierId::MobileLow),
            render_scale: Some(0.7),
            dynamic_resolution: false,
            shadows: Switch::Auto,
            ambient_occlusion: OcclusionSetting::Auto,
            adaptation: Switch::Auto,
            glare: Switch::Auto,
            ceiling: None,
            shed: OptionalPasses::NONE,
        });
        assert_eq!(player.active(), ActiveTier { id: TierId::MobileLow, source: TierSource::Setting });
        assert_eq!(player.render_scale((1920, 1080), &timing), 0.7);
        assert!(!player.wants_gpu_timing());
        let mobile_low = player.tier().shadows;
        assert_eq!(player.render_settings().shadows, Some(mobile_low), "the tier's shadows");
        let unshadowed = quality(QualitySettings { shadows: Switch::Off, ..QualitySettings::default() });
        assert_eq!(unshadowed.render_settings().shadows, None, "the player turned them off");
        let unoccluded = quality(QualitySettings {
            ambient_occlusion: OcclusionSetting::Off,
            ..QualitySettings::default()
        });
        assert_eq!(unoccluded.render_settings().ambient_occlusion, AmbientOcclusion::OFF);
        // Glare (M6 V15): the tier's unless off, and never on a tier without it.
        let tier = |id, glare| {
            quality(QualitySettings { tier: Some(id), glare, ..QualitySettings::default() })
                .render_settings()
                .glare
        };
        assert!(tier(TierId::DesktopHigh, Switch::Auto).on() && tier(TierId::DesktopLow, Switch::On).on());
        assert_eq!(tier(TierId::DesktopHigh, Switch::Off), GlareSettings::OFF);
        assert_eq!(tier(TierId::MobileHigh, Switch::On), GlareSettings::OFF);

        // MetalFX's fixed-size scalers (M6 W17a): a tier's MetalFX under an app's override, resolved once; the scale
        // held at its base under the renderer that runs it, light heat passing the ladder's `Scale` rung to the
        // next that relieves something; a change of dynamic resolution asks for a new renderer once a change, the
        // fallback said, and MetalFX comes back.
        let mut fx = quality(QualitySettings::default());
        let tier = RenderSettings {
            temporal_upscaler: TemporalUpscaler::MetalFx,
            upscaler: Upscaler::MetalFx { sharpen: 50 },
            ..fx.tier_settings()
        };
        let overridden = |settings: RenderSettings| RenderSettings { shafts: false, ..settings };
        let running = |settings: &RenderSettings| {
            Running::of(settings, settings.temporal_upscaler == TemporalUpscaler::MetalFx)
        };
        let made = fx.fixed_size(overridden(tier));
        assert_eq!((made.temporal_upscaler, made.upscaler_fallback), (TemporalUpscaler::MetalFx, None));
        assert_eq!(made.upscaler, Upscaler::MetalFx { sharpen: 50 });
        fx.follow(running(&made));
        let light = ThermalReading {
            state: sapphire_core::thermal::ThermalState::Light,
            ..ThermalReading::default()
        };
        let mut now = Duration::ZERO;
        while fx.ladder().state().depth == 0 {
            now += Duration::from_millis(100);
            assert!(now < Duration::from_secs(600), "light heat never stepped");
            fx.follow_heat(now, &light);
        }
        let state = fx.ladder().state();
        assert_eq!(
            (state.depth, state.scale),
            (2, 1.0),
            "past the held scale, to the shed, holding no scale"
        );
        assert_ne!(state.shed, OptionalPasses::NONE);
        assert_eq!(fx.render_scale((1920, 1080), &timing), 1.0, "held at its base under MetalFX");
        assert_eq!(fx.update_tier(), None);
        fx.set_settings(QualitySettings { dynamic_resolution: true, ..fx.settings() });
        assert_eq!(fx.update_tier(), Some(fx.active()), "a new renderer, to resolve it again");
        assert_eq!(fx.update_tier(), None, "asked once");
        let made = fx.fixed_size(overridden(tier));
        let fallback = Some(UpscalerFallback::DynamicResolution);
        assert_eq!((made.temporal_upscaler, made.upscaler_fallback), (TemporalUpscaler::Taau, fallback));
        assert_eq!(made.upscaler, Upscaler::Edge { sharpen: 50 });
        fx.follow(running(&made));
        assert_eq!(fx.stats().upscaler_fallback, fallback, "said, from the renderer that draws");
        assert_eq!(fx.ladder().state().scale, 0.85, "the scale rung counts again");
        fx.set_settings(QualitySettings { dynamic_resolution: false, ..fx.settings() });
        assert_eq!(fx.update_tier(), Some(fx.active()), "MetalFX comes back");
        assert_eq!(fx.fixed_size(overridden(tier)).temporal_upscaler, TemporalUpscaler::MetalFx);
        // A renderer that can't be made: the MetalFX one keeps drawing, nothing is asked again while dynamic
        // resolution stays on, and off and on again asks again.
        let metal_fx = running(&fx.fixed_size(overridden(tier)));
        fx.follow(metal_fx);
        assert_eq!(fx.update_tier(), None, "nothing due");
        fx.set_settings(QualitySettings { dynamic_resolution: true, ..fx.settings() });
        assert_eq!(fx.update_tier(), Some(fx.active()));
        assert_eq!(fx.update_tier(), None, "the rebuild failed: not asked again each frame");
        fx.set_settings(QualitySettings { dynamic_resolution: false, ..fx.settings() });
        assert_eq!(fx.update_tier(), None, "nothing due under MetalFX");
        fx.set_settings(QualitySettings { dynamic_resolution: true, ..fx.settings() });
        assert_eq!(fx.update_tier(), Some(fx.active()), "asked again");
        // A tier without MetalFX in between (a GPU family's switch and back): nothing due under it, and the
        // change after it is asked.
        fx.follow(Running::default());
        fx.set_settings(QualitySettings { dynamic_resolution: false, ..fx.settings() });
        assert_eq!(fx.update_tier(), None);
        fx.follow(metal_fx);
        fx.set_settings(QualitySettings { dynamic_resolution: true, ..fx.settings() });
        assert_eq!(fx.update_tier(), Some(fx.active()), "asked after the switch back");
        // Moderate heat under the hold: the shed and the levels of detail's bias, never a scale.
        let mut held = quality(QualitySettings::default());
        held.follow(metal_fx);
        let moderate = ThermalReading {
            state: sapphire_core::thermal::ThermalState::Moderate,
            ..ThermalReading::default()
        };
        let mut now = Duration::ZERO;
        while held.ladder().state().depth < 4 {
            now += Duration::from_millis(100);
            assert!(now < Duration::from_secs(600), "moderate heat never reached the bias");
            held.follow_heat(now, &moderate);
        }
        let state = held.ladder().state();
        assert_eq!((state.depth, state.scale), (4, 1.0), "the shed and the bias, holding no scale");
        assert_ne!(state.shed, OptionalPasses::NONE);
        assert!(state.lod_bias > 0.0, "the bias's rung: {state:?}");
        held.follow_heat(now + Duration::from_secs(1), &moderate);
        assert_eq!(held.ladder().state().depth, 4, "and no deeper");
        // MetalFX's spatial scaler alone (M6 W17b), the temporal one left at TAAU: the edge upscaler under dynamic
        // resolution, the fallback said, and a change asks for a new renderer once.
        let mut alone = quality(QualitySettings::default());
        let asked = RenderSettings { upscaler: Upscaler::MetalFx { sharpen: 50 }, ..alone.tier_settings() };
        assert_eq!(asked.temporal_upscaler, TemporalUpscaler::Taau);
        let made = alone.fixed_size(asked);
        assert_eq!(made, asked, "nothing to resolve with dynamic resolution off");
        alone.follow(running(&made));
        assert_eq!(alone.update_tier(), None);
        alone.set_settings(QualitySettings { dynamic_resolution: true, ..alone.settings() });
        assert_eq!(alone.update_tier(), Some(alone.active()), "the spatial scaler alone is due");
        assert_eq!(alone.update_tier(), None, "asked once");
        let made = alone.fixed_size(asked);
        let fallback = Some(UpscalerFallback::DynamicResolution);
        assert_eq!(
            (made.temporal_upscaler, made.upscaler, made.upscaler_fallback),
            (TemporalUpscaler::Taau, Upscaler::Edge { sharpen: 50 }, fallback)
        );
        alone.follow(running(&made));
        assert_eq!(alone.stats().upscaler_fallback, fallback);
        assert_eq!(alone.update_tier(), None, "nothing due under the edge upscaler");

        let mut quality = quality(QualitySettings::default());
        assert_eq!(quality.active().id, TierId::DesktopHigh);
        assert_eq!(quality.render_scale((1920, 1080), &timing), 1.0);
        assert_eq!(quality.render_scale((3840, 2160), &timing), 1440.0 / 2160.0, "4K from 1440 rows");
        assert_eq!(quality.update_tier(), None, "r.tier hasn't changed");

        // A tier set through the cvar applies once, and back.
        TIER.set(TierChoice::Tier(TierId::DesktopLow)).unwrap();
        let previous = quality.update_tier().expect("a new tier");
        assert_eq!(previous.id, TierId::DesktopHigh);
        assert_eq!(quality.active(), ActiveTier { id: TierId::DesktopLow, source: TierSource::Cvar });
        assert_eq!(quality.update_tier(), None, "applied once");
        quality.restore(previous);
        assert_eq!(quality.active().id, TierId::DesktopHigh, "a failed rebuild goes back");
        assert_eq!(quality.update_tier(), None, "and isn't retried until the cvar changes");
        TIER.reset();
        assert_eq!(quality.update_tier(), None, "auto selects the tier already active");

        // Render scale and dynamic resolution through their cvars.
        RENDER_SCALE.set(0.5).unwrap();
        assert_eq!(quality.render_scale((1920, 1080), &timing), 0.5);
        RENDER_SCALE.set(0.1).unwrap();
        assert_eq!(quality.render_scale((1920, 1080), &timing), MIN_RENDER_SCALE);
        RENDER_SCALE.reset();
        DYNAMIC_RESOLUTION.set(Switch::On).unwrap();
        assert!(quality.wants_gpu_timing());
        quality.render_scale((1920, 1080), &timing);
        assert!(quality.stats().dynamic.enabled);
        DYNAMIC_RESOLUTION.reset();
        quality.render_scale((1920, 1080), &timing);
        let stats = quality.stats();
        assert!(!stats.dynamic.enabled);
        assert_eq!(
            (stats.base_scale, stats.render_scale, stats.device_tier),
            (1.0, 1.0, TierId::DesktopHigh)
        );
        // Here rather than a test of its own: both read `r.tier`, which this one sets.
        tier_changes_wait_for_the_game();
        cooling_respects_the_automatic_tier_after_an_override();
        mobile_low_releases_its_last_scale_only_when_the_floor_fits();
        a_tier_that_cant_be_built_falls_back_for_good();
        a_pinned_scale_holds_over_the_tiers_cap_and_dynamic_resolution();
        a_frame_that_draws_no_world_moves_neither_the_scale_nor_the_ladder_but_for_heat();
    }

    /// M6 Z3: Desktop-High settled under load, its scale down and a rung taken, then a minute's pause whose frames
    /// hold the world (0.2 ms each): the scale, the estimate and the rung stand, and heat still takes its own.
    /// Here rather than a test of its own: the scale reads `r.render_scale`, which the test above sets.
    fn a_frame_that_draws_no_world_moves_neither_the_scale_nor_the_ladder_but_for_heat() {
        use sapphire_core::thermal::ThermalState;
        let mut quality = quality(QualitySettings { dynamic_resolution: true, ..QualitySettings::default() });
        let budget = quality.tier().resolution_budget().gpu_frame;
        let reading = |state| ThermalReading { state, ..ThermalReading::default() };
        let calm = reading(ThermalState::Nominal);
        let draw = |quality: &mut Quality, frame: u64, world: bool, reading: &ThermalReading| {
            // Three times the budget at full scale, in proportion to the pixels, then the pause's.
            let full = budget.as_secs_f32() * 3.0 * quality.stats().render_scale.powi(2);
            let time = Duration::from_secs_f32(if world { full } else { 0.0002 });
            let gpu = (frame > 1).then(|| (frame - 1, time));
            quality.follow_world(world);
            quality.follow_heat(Duration::from_secs_f64(frame as f64 / 60.0), reading);
            quality.render_scale((1920, 1080), &FrameTiming { frame, gpu, frame_time: Duration::ZERO })
        };
        for frame in 1..=240 {
            draw(&mut quality, frame, true, &calm);
        }
        let settled = quality.stats();
        assert!(settled.render_scale < 1.0 && settled.ladder.state.depth > 0, "{settled:?}");
        // Refusing a renderer keeps even the current estimate and the previous frame's timing history.
        let settings = quality.settings();
        quality.set_settings(QualitySettings { tier: Some(TierId::DesktopLow), ..settings });
        let previous = quality.change_tier(Duration::from_secs(4)).unwrap();
        assert_eq!(quality.stats().dynamic.estimate, None, "a fresh budget on the new tier");
        quality.restore(previous);
        quality.set_settings(settings);
        assert_eq!(quality.stats(), settled);
        for frame in 241..=4_200 {
            assert_eq!(draw(&mut quality, frame, false, &calm), settled.render_scale, "frame {frame}");
        }
        assert_eq!(quality.stats(), settled);
        draw(&mut quality, 4_201, false, &reading(ThermalState::Severe));
        assert!(quality.ladder().state().depth > settled.ladder.state.depth, "heat's rungs at once");
    }

    /// M6 W18: a picture's pin holds over Desktop-Low's 1080 rows and over dynamic resolution under a load far
    /// past its budget, leaves dynamic resolution as it stood, and lets the tier's scale back once it's taken.
    /// Here rather than a test of its own: the scale reads `r.render_scale`, which the test above sets.
    fn a_pinned_scale_holds_over_the_tiers_cap_and_dynamic_resolution() {
        use std::time::Duration;
        let mut quality = quality(QualitySettings {
            tier: Some(TierId::DesktopLow),
            dynamic_resolution: true,
            ..QualitySettings::default()
        });
        let steady = FrameTiming::default();
        assert_eq!(quality.render_scale((2560, 1440), &steady), 0.75, "1080 of 1440 rows");
        let stood = format!("{:?}", quality.stats().dynamic);
        quality.pin_render_scale(Some(1.0));
        for frame in 1..=120u64 {
            let slow = Duration::from_millis(80);
            let over = FrameTiming { frame, gpu: Some((frame - 1, slow)), frame_time: slow };
            assert_eq!(quality.render_scale((2560, 1440), &over), 1.0, "frame {frame}");
        }
        assert_eq!(quality.pinned_render_scale(), Some(1.0));
        assert_eq!(quality.stats().render_scale, 1.0);
        assert_eq!(quality.stats().base_scale, 0.75);
        assert_eq!(format!("{:?}", quality.stats().dynamic), stood, "dynamic resolution as it stood");
        quality.pin_render_scale(None);
        assert_eq!(quality.stats().render_scale, 0.75);
        assert_eq!(quality.render_scale((2560, 1440), &steady), 0.75, "the tier's again");
        quality.pin_render_scale(Some(f32::NAN));
        assert_eq!(quality.render_scale((2560, 1440), &steady), 1.0);
        quality.pin_render_scale(Some(0.1));
        assert_eq!(quality.render_scale((2560, 1440), &steady), MIN_RENDER_SCALE);
        quality.pin_render_scale(None);
    }

    /// M4 H9: a tier whose renderer couldn't be built falls to the next lower of its class, and nothing asks for
    /// it again: not the player's choice, not `r.tier`, not the ladder's climb. A class's lowest has nowhere to go.
    fn a_tier_that_cant_be_built_falls_back_for_good() {
        use sapphire_core::thermal::ThermalState;
        assert_eq!(TierId::DesktopHigh.lower(), Some(TierId::DesktopLow));
        assert_eq!(TierId::MobileHigh.lower(), Some(TierId::MobileLow));
        assert_eq!((TierId::DesktopLow.lower(), TierId::MobileLow.lower()), (None, None));
        let low = Some(TierId::MobileLow);
        assert_eq!(TierId::MobileHigh.under(low), TierId::MobileLow);
        assert_eq!(TierId::DesktopHigh.under(low), TierId::DesktopHigh, "a ceiling holds its class alone");

        // A phone holding Mobile-High, as the player chose it.
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Vulkan, 8);
        let held = QualitySettings { tier: Some(TierId::MobileHigh), ..QualitySettings::default() };
        let mut quality = Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, held);
        assert_eq!(quality.active().id, TierId::MobileHigh);
        assert_eq!(quality.fall_back(), Some(TierId::MobileLow));
        assert_eq!(quality.active(), ActiveTier { id: TierId::MobileLow, source: TierSource::Setting });
        assert_eq!(quality.settings().ceiling, low);
        assert_eq!(quality.render_settings(), quality.render_settings_of(TierId::MobileLow));
        assert_eq!(quality.wanted_tier(), None, "the player's Mobile-High isn't asked for again");
        assert_eq!(quality.fall_back(), None, "Mobile-Low is the class's lowest");
        assert_eq!(quality.active().id, TierId::MobileLow);
        // The player's next settings keep the ceiling, whatever they say of it.
        quality.set_settings(QualitySettings { ceiling: None, ..held });
        assert_eq!((quality.settings().ceiling, quality.wanted_tier()), (low, None));
        TIER.set(TierChoice::Tier(TierId::MobileHigh)).unwrap();
        assert_eq!(quality.update_tier(), None, "r.tier gets the ceiling too");
        TIER.reset();
        quality.update_tier();
        // Automatic and calm: the ladder never climbs back to Mobile-High.
        quality.set_settings(QualitySettings { tier: None, ..quality.settings() });
        let calm = ThermalReading { state: ThermalState::Nominal, ..ThermalReading::default() };
        let mut now = Duration::ZERO;
        for _ in 0..3000 {
            now += Duration::from_millis(100);
            quality.follow_heat(now, &calm);
            assert_eq!(quality.wanted_tier(), None, "at {now:?}");
        }

        // A boot told of the ceiling before it starts (a device lost building Mobile-High) never makes it.
        let told = QualitySettings { ceiling: low, ..held };
        let quality = Quality::new(TierTable::shipped(), &GpuTable::shipped(), &phone, told);
        assert_eq!(quality.active(), ActiveTier { id: TierId::MobileLow, source: TierSource::Setting });
        assert_eq!(quality.wanted_tier(), None);
    }

    fn mobile_low_releases_its_last_scale_only_when_the_floor_fits() {
        let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Metal, 4);
        let settings = QualitySettings { dynamic_resolution: true, ..QualitySettings::default() };
        let table = TierTable::shipped();
        let gpus = GpuTable::shipped();
        for delay in 1..=3 {
            for full_ms in [34.0, 38.0, 41.0] {
                let mut quality = Quality::new(table.clone(), &gpus, &phone, settings);
                let mut samples = vec![Duration::ZERO];
                for frame in 1_u64..=10_800 {
                    let gpu =
                        frame.checked_sub(delay).filter(|&at| at > 0).map(|at| (at, samples[at as usize]));
                    let timing = FrameTiming { frame, gpu, frame_time: Duration::ZERO };
                    let now = Duration::from_secs_f64(frame as f64 / 30.0);
                    quality.follow_heat(now, &ThermalReading::default());
                    quality.render_scale((1280, 590), &timing);
                    let factor = quality.stats().dynamic.factor;
                    let ms = if frame <= 9000 { full_ms } else { 20.0 };
                    samples.push(Duration::from_secs_f32(ms * factor.powi(2) / 1000.0));
                    if (600..=9000).contains(&frame) {
                        let expected = if full_ms == 34.0 { 0.85 } else { 0.75 };
                        assert_eq!(factor, expected, "{full_ms} ms, delay {delay}, frame {frame}");
                    }
                }
                assert_eq!(quality.stats().dynamic.factor, 1.0, "recovered under lighter load");
            }
        }
    }

    fn cooling_respects_the_automatic_tier_after_an_override() {
        use sapphire_core::thermal::ThermalState;
        let critical = ThermalReading { state: ThermalState::Critical, ..ThermalReading::default() };
        let high = Some(TierId::MobileHigh);
        let low = Some(TierId::MobileLow);
        for (ram, recovery) in [(4, None), (8, high)] {
            let phone = device(FormFactor::Mobile, GpuKind::Integrated, GpuBackend::Metal, ram);
            for cvar in [false, true] {
                let mut quality = Quality::new(
                    TierTable::shipped(),
                    &GpuTable::shipped(),
                    &phone,
                    QualitySettings::default(),
                );
                if cvar {
                    TIER.set(TierChoice::Tier(TierId::MobileHigh)).unwrap();
                } else {
                    quality.set_settings(QualitySettings { tier: high, ..quality.settings() });
                }
                quality.change_tier(Duration::ZERO);
                assert_eq!(quality.active().id, TierId::MobileHigh);
                quality.follow_heat(Duration::from_secs(1), &critical);
                assert_eq!(quality.wanted_tier(), None, "the override still holds");
                TIER.reset();
                quality.set_settings(QualitySettings { tier: low, ..quality.settings() });
                assert_eq!(quality.wanted_tier(), low);
                // Auto while the Low renderer is still warming.
                quality.set_settings(QualitySettings { tier: None, ..quality.settings() });
                quality.change_tier(Duration::from_secs(2)).expect("heat still asks for Low");
                assert_eq!(quality.active().id, TierId::MobileLow);
                assert!(quality.ladder().state().depth > 0);
                for second in 3..=300 {
                    quality.follow_heat(Duration::from_secs(second), &ThermalReading::default());
                }
                assert_eq!(quality.wanted_tier(), recovery, "{ram} GiB, cvar {cvar}");
            }
        }
    }

    /// M4 T3: a tier the ladder, the player or `r.tier` asks for is only wanted until the game changes it, at a
    /// pause or a wipe; a chosen one holds whatever the heat; automatic goes back to the device's.
    fn tier_changes_wait_for_the_game() {
        use sapphire_core::thermal::ThermalState;
        let device = device(FormFactor::Desktop, GpuKind::Discrete, GpuBackend::Vulkan, 32);
        let mut quality =
            Quality::new(TierTable::shipped(), &GpuTable::shipped(), &device, QualitySettings::default());
        assert_eq!(quality.wanted_tier(), None);
        assert_eq!(quality.change_tier(Duration::ZERO), None, "nothing to change");
        // Critical heat walks the ladder down to its tier rung: wanted, not taken.
        let critical = ThermalReading { state: ThermalState::Critical, ..ThermalReading::default() };
        let mut now = Duration::ZERO;
        while quality.tier_request().is_none() {
            now += Duration::from_millis(100);
            assert!(now < Duration::from_secs(600), "the ladder never asked for a tier");
            quality.follow_heat(now, &critical);
        }
        assert_eq!(quality.wanted_tier(), Some(TierId::DesktopLow));
        assert_eq!(quality.active().id, TierId::DesktopHigh, "a fight's frames never change it");
        let low = quality.render_settings_of(TierId::DesktopLow);
        let previous = quality.change_tier(now).expect("the ladder's tier");
        assert_eq!(previous, ActiveTier { id: TierId::DesktopHigh, source: TierSource::Device });
        assert_eq!(quality.active(), ActiveTier { id: TierId::DesktopLow, source: TierSource::Ladder });
        assert_eq!(quality.render_settings(), low, "what the renderer was built with");
        assert_eq!(quality.wanted_tier(), None);
        // A renderer that can't be taken goes back, wanting it again.
        quality.restore(previous);
        assert_eq!(quality.active().id, TierId::DesktopHigh);
        assert_eq!(quality.wanted_tier(), Some(TierId::DesktopLow));
        quality.change_tier(now).expect("again");

        // The player chooses Desktop-High: wanted over the heat, and held there.
        quality.set_settings(QualitySettings { tier: Some(TierId::DesktopHigh), ..quality.settings() });
        assert_eq!(quality.wanted_tier(), Some(TierId::DesktopHigh));
        quality.change_tier(now).expect("the player's tier");
        assert_eq!(quality.active(), ActiveTier { id: TierId::DesktopHigh, source: TierSource::Setting });
        for _ in 0..6000 {
            now += Duration::from_millis(100);
            quality.follow_heat(now, &critical);
        }
        assert_eq!(quality.wanted_tier(), None, "a chosen tier's ladder steps down within it");
        assert!(quality.ladder().state().depth > 0);

        // Automatic again: the device's tier, then the ladder's as the heat asks.
        quality.set_settings(QualitySettings { tier: None, ..quality.settings() });
        assert_eq!(quality.wanted_tier(), Some(TierId::DesktopLow), "the ladder still asks");
        quality.change_tier(now).expect("the ladder's tier");
        assert_eq!(quality.active().source, TierSource::Ladder);
        quality.set_settings(QualitySettings { tier: Some(TierId::DesktopLow), ..quality.settings() });
        assert_eq!(quality.wanted_tier(), None, "chosen and active already");
        quality.set_settings(QualitySettings { dynamic_resolution: true, ..quality.settings() });
        assert!(quality.wants_gpu_timing(), "dynamic resolution follows at once");
    }
}
