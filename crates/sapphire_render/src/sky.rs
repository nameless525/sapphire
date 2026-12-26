//! The sky (M1 W2; spec §5.12 "Sky", look pillars 1 and 3): the backdrop of every outdoor frame,
//! drawn in the anime way from one time-of-day key rather than a physical atmosphere.
//!
//! # Layers
//!
//! One fullscreen triangle in the main pass, at the far plane after the opaque surfaces and
//! outlines (depth test `Equal`, so only pixels no geometry covered shade), draws, back to front
//! (`shaders/sky.wgsl`):
//!
//! 1. **The gradient**, `sky_color()` in `frame.wgsl`, unchanged: the anime character shader
//!    reads it for ambient light too.
//! 2. **Stars**, procedural and fixed to the celestial sphere, which time of day turns with the
//!    hour ([`Celestial::sphere`](crate::Celestial)): two grids of cells on a cube around the
//!    sphere, each cell holding at most one star with a hashed position, brightness, color and
//!    twinkle. A star is a normalized Gaussian about a pixel wide, measured in pixels from the
//!    pixel's own footprint, so its summed light stays the same under sub-pixel camera motion
//!    and stars never shimmer; a grid whose cells shrink below a few pixels fades out. Optional
//!    maps tint the stars and set where they are dense, and add the Milky Way's glow.
//!    **The nebula** (M1 X1 part 2e) lies under them on the same sphere: an optional map whose
//!    three channels are the densities of three kinds of cloud (broad clouds, the bright wisps
//!    along them, sparse accents), each in a color time of day gives it, so a night's nebula can
//!    turn from violet at dusk to teal at midnight, and black by day draws nothing. With it comes
//!    a third, finer grid of stars (M5 L17: 256 cells an edge, most of them faint), dense where
//!    the map's clouds and wisps are and absent where they aren't, so the nebula reads as a crowd
//!    of stars; a material with a nebula map pays for it, one more star grid per night-sky pixel.
//! 3. **Glows** around the sun and moon: compact, so a body far out of view adds exactly
//!    nothing, and stretched along the horizon while the body is low, as anime skies spread a
//!    setting sun's warmth along it.
//! 4. **The sun and moon discs**, in HDR so they bloom, cut by the horizon, the moon with an
//!    optional face map (whose alpha can paint a crescent). The moon hides the stars behind it.
//! 5. **Cirrus**, a high layer on a plane over the camera, drifting at the sky material's own speeds
//!    (`cirrus[2..4]`; only the storm's deck reads the wind's field). A tier without it compiles it out
//!    (`SKY_CIRRUS`, M6 Z3).
//! 6. **Card clouds**, a band of cumulus cards around the horizon that drifts around it, as tall
//!    as its map: the sandbox's clouds stand on the horizon, the look-dev stage's band reaches 58°.
//! 7. **The storm** (M6 Y4, the [`storm`] module), while the weather gives its deck a cover
//!    ([`FramePacket::storm`]): storm cells on the horizon, distant towers of cloud with a glowing
//!    core that flashes with the strikes near them, and over everything the storm deck, a low lid
//!    of cloud painted in three bands by its thickness, lit by the key light from above and by the
//!    brightest flash from within over where it fell, thinning away over a lighter band at the
//!    horizon. A painted layer of the dome on a plane over the camera, like the cirrus, from a
//!    small tiling noise ([`storm::noise`]) the sky makes the first time a storm is declared. The
//!    deck's shadow on the world (M6 V12) is the shadows' (`shadows::clouds`): the same noise's body
//!    computed in the receivers, drifting by [`Sky::deck_drift`]. The deck reads no layer under it, so it
//!    is worked out first, and a 2 × 2 quad it covers whole skips every layer under it and the cells
//!    (M6 W4c, [`SkySettings::deck_skip`]): its pixels are the deck's color exactly either way.
//! 8. **The optics** (M6 V11, the [`optics`] module), while the frame carries any
//!    ([`FramePacket::sky_optics`], the day's moon phase): the aurora's curtains toward +Z
//!    over the stars, a halo 22° about the sun or the moon, a rainbow at 42° and 51° about the antisolar
//!    point over the card clouds, and the moon's face lit by its phase. Painted bands and arithmetic, with
//!    no texture: the sky has no fragment texture slot to spare.
//!
//! Both cloud layers sample RGBA maps whose B is a signed distance to the cloud's edge (0.5 on
//! the silhouette, rising inward). Coverage from time of day moves the dissolve threshold along
//! B, so clouds shrink to their cores and vanish instead of fading, and the silhouette stays one
//! pixel sharp at any magnification. Their colors are authored per key: a lit and a shade tone,
//! never a darkened albedo, and on the card clouds a rim toward the key light (the cirrus's wisps
//! are too thin for one). The sky material says who lights the card clouds
//! (`CloudShading`, `sapphire_assets::material`):
//!
//! - **Painted**, in the Genshin scheme (the cirrus always): R the lit amount, whose 0.5 line is
//!   the painted terminator, kept a pixel sharp too; G a painted rim; A opacity. The light stays
//!   where it was painted at every hour.
//! - **Lit by the key light** (M1 X1 part 2e): R and G the normal of each cloud's front lobe, a
//!   sphere facing the viewer, and A how open the lobe is to the sky (closed in the crevices
//!   between lobes and under the base). The key light, taken into the cloud's frame where the
//!   pixel looks, splits the lobes softly into the two tones along N·L, less the closed parts:
//!   a noon sun lights the tops over blue undersides, a golden-hour sun the sides toward it, and
//!   the moon the clouds at night. A backlit cloud's front darkens only partly, so its sun side
//!   stays lit under the rim, the anime way.
//!
//! # Data
//!
//! - **Time of day** (`sapphire_world::tod`) resolves the gradient, where the bodies and the
//!   celestial sphere are, and [`SkyLayers`](crate::SkyLayers): the discs' colors and glows, star
//!   brightness, the nebula's colors, and the clouds' colors and coverage, all blended in OkLab
//!   with the rest of the look.
//! - **The sky material** ([`FramePacket::sky_material`], [`SkyMaterial`]): the zone's disc sizes
//!   and softness, the moon's face, star twinkle, the star, Milky Way and nebula maps, and the
//!   two cloud maps with their scale, drift and dissolve softness and the card clouds' shading.
//!   Without one the renderer draws with [`SkyMaterial::default`], uploaded at creation: default
//!   discs, even stars, no nebula or clouds.
//! - **Each frame** the CPU folds both into one uniform block ([`SkyUniforms`], group 2 of the
//!   sky's pipelines), reading the material's block from the material buffer's CPU mirror. Cloud
//!   drift is reduced there in `f64` from the packet's unwrapped time, so it never jumps; the
//!   GPU copy of the sky family's buffer goes unread.
//! - **Post's lens flare** (M1 P2) takes the sun's disc as the frame draws it from there
//!   (`Sky::sun_disc`: its direction, angular radius and radiance), to find it on screen.
//!
//! # The sky cube
//!
//! A cubemap of the sky alone, no geometry, for the probes and reflections that read it: the
//! ambient probe grid's sky term and the reflection cube's prefiltered mips (W5, the
//! [`ambient`](crate::ambient) module), and later reflection-probe and screen-space-reflection
//! misses (C7's reflection add). It holds the gradient, the glows and both cloud layers, and
//! leaves out the discs and the stars: the bodies are the key light, which shading adds
//! analytically, so a disc would add them twice and alias at probe resolution, and stars are far
//! smaller than its texels, so they would only cost (the night sky's light there is the
//! gradient's).
//!
//! - **Format:** `Rg11b10Ufloat` (4 bytes a texel, HDR to 65,000) where the device renders and
//!   filters it, else `Rgba16Float`. One level: readers prefilter (W5's relight and prefilter).
//! - **Size and rate per tier** ([`SkySettings`], `tiers.ron`): 256² on desktop and 128² on
//!   Mobile-High, a face every frame; 64² on Mobile-Low, a face every other frame (a full cube
//!   every 0.4 s at 30 fps). The first recorded frame draws all six faces, so the cube is never
//!   empty.
//! - **Only while the sky moves** (M6 line 51, `FaceSchedule`): a face drawn again from the same
//!   inputs is the same face, so faces are due only once what they're drawn from changes (the cube's
//!   share of the sky's uniforms and of the frame's, which carry the hour, the weather, the look's
//!   sky, the clouds' drift and a zone's sky and fog; the material's group, the sky's own and the
//!   variant, which carry a texture streamed in, a storm's noise and new shaders). A change makes all
//!   six due, drawn at the tier's rate in turn; a still sky (a pause, a held hour without drifting
//!   clouds) draws none once the six have caught up. A cube that has caught up starts its next turn
//!   at +X, so two renderers that reach the same still sky by different ways turn alike from there.
//!   The first frame drawn after held ones (M6 F7) draws every face still due at once, as the held
//!   frames would have under their still sky. A texture of the material written over in place (hot
//!   reload) is a change too, though its group compares the same.
//! - **Faces** are WebGPU's (+X, −X, +Y, −Y, +Z, −Z), each oriented as a cube-map lookup reads
//!   it; the face pass draws the same shader through a view of the face (`cube_face_camera`).
//! - It is a persistent texture, outside the frame graph like the renderer's buffers: its pass
//!   is a side effect added before the main pass, so a reader added later sees this frame's face.
//!   Readers get it through [`Sky::cube_view`].
//!
//! # Cost
//!
//! The sky's budget is 0.1–0.3 ms of GPU time on every tier (M1 plan, W2). It shades most of the
//! screen, so its cost is arithmetic per pixel: the CPU works out every per-draw constant, edges
//! are linear ramps, the arctangent is a polynomial, and a star cell is hashed once before its
//! star's reach is known. Stars, the nebula, clouds and lit clouds are pipeline variants
//! (`Layers`), so a frame pays nothing for a layer time of day isn't drawing, nor a sky for a
//! layer its material doesn't have; within one, every layer is a branch every pixel takes alike,
//! skipped at zero. Pixels also skip what can't reach them, leaving their color
//! exactly as drawing it would: under the horizon the discs, stars and glows (below the glows'
//! fringe) and both cloud layers (per 2 × 2 quad, which their texels' derivatives need), and a
//! cloud layer's shading where its texel covers nothing. Mobile-Low drops the cirrus layer. The
//! cube adds one face of at most 256² per frame, which costs about a render pass. Measured on an
//! Apple M5 in the sandbox's default scene (spec §5.12, "Sky"), cube included: 0.16 ms by day and
//! 0.2 ms at night at 1080p on Desktop-High, 0.09–0.12 ms with Mobile-High's settings and
//! 0.05–0.08 ms with Mobile-Low's. A sky filling the view above the horizon costs about 0.32 ms
//! at 1080p, the arithmetic of its layers (see "Later milestones").
//!
//! # Pipelines
//!
//! The renderer builds the variants a sky without a nebula or lit clouds draws when it is
//! created (four into the main pass, two into the cube), so night falling never compiles a
//! pipeline mid-game. A sky material that has either builds every variant it can draw the first
//! time a frame draws with it (at most five more for both, compiled while that frame is
//! prepared: a zone's sky arrives with the zone's load). A sky with neither builds none of
//! them. The storm's variants (M6 Y4: each variant again with the storm, so six more for the
//! plainest sky) are built only when a load declares its weather may storm
//! ([`PipelineInventory::storm_sky`](crate::PipelineInventory::storm_sky)), or as first uses by the
//! first frame with a deck. The optics' (M6 V11: each main-pass variant again with them, the cube
//! drawing none, so four more for the plainest sky) likewise, by
//! [`PipelineInventory::sky_optics`](crate::PipelineInventory::sky_optics). [`SkyStats::pipelines`]
//! counts every sky pipeline built so far.
//!
//! # Later milestones
//!
//! - **Sparkle shapes** for the brightest stars.
//! - **A sky filling the view** within 0.3 ms at 1080p. Above the horizon every layer is
//!   arithmetic on every pixel: on an M5 at night, about 0.2 ms of full-screen shading for the
//!   stars and the Milky Way, 0.15 ms for the two cloud layers and 0.07 ms for the fog. The
//!   candidates are the star grids' per-pixel cell lookup and shading the smooth layers (the
//!   Milky Way, the glows, the fog) at a lower rate.
//! - **A graph resource:** the cube, and the reflection cube its readers prefilter (W5), become
//!   frame graph resources once textures can outlive a frame in it.

use std::f32::consts::FRAC_PI_2;
use std::num::NonZeroU64;
use std::ops::Range;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::{Mat3, Mat4, Vec3};
use sapphire_assets::material::{
    Material, MaterialFamily, SWIZZLE_BITS, SkyMaterial, SkyParams, swizzle_code,
};
use sapphire_assets::texture::Swizzle;
use sapphire_rhi::{GpuContext, wgpu};
use serde::{Deserialize, Serialize};

use crate::ambient::SKY_JUMP;
use crate::fog::GpuFog;
use crate::gpu_types::FrameUniforms;
use crate::materials::{MaterialHandle, Materials};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{FrameGroup, Layouts, SCENE_COLOR_FORMAT};
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};
use crate::{CameraData, DirectionalLight, FramePacket, LOG_TARGET, MAX_STORM_CELLS, RenderError};

pub(crate) mod optics;
pub(crate) mod storm;

use storm::{DeckDrift, StormBinding};

/// How much the sky costs on a quality tier (`tiers.ron`,
/// [`QualityTier`](crate::quality::QualityTier)): its cube's size and update rate, whether it
/// draws the cirrus layer, and how much of a storm it draws (M6 Y4). The card clouds, stars,
/// discs and the storm deck draw on every tier: they are the look.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct SkySettings {
    /// Texels along each edge of the sky cube's faces: a power of two in 16..=1024.
    pub cube_size: u32,
    /// Frames between face updates, 1..=60: 1 draws a face every frame, so the whole cube every
    /// six.
    pub cube_interval: u32,
    /// The high cirrus layer: one more texture sample per sky pixel. The pipelines' constant `SKY_CIRRUS` (M6 Z3).
    pub cirrus: bool,
    /// The storm cells drawn on the horizon (M6 Y4), 0 to [`MAX_STORM_CELLS`]: each a few more
    /// instructions on the pixels near the horizon. A table without it draws them all. The pipelines' constant
    /// `SKY_STORM_CELLS` (M6 Z3, pillar 15), never a uniform.
    #[serde(default = "every_cell")]
    pub storm_cells: u32,
    /// The storm deck's detail (M6 Y4): a second, finer read of its noise per pixel under it. A
    /// table without it draws it. The pipelines' constant `SKY_STORM_DETAIL` (M6 Z3).
    #[serde(default = "detail")]
    pub storm_detail: bool,
    /// The aurora's bands of curtains (M6 V11), 0 to 3: each a few more hashes per
    /// pixel of the night sky toward it. A table without it draws them all. The pipelines' constant
    /// `SKY_AURORA_BANDS` (M6 Z3).
    #[serde(default = "every_band")]
    pub aurora_bands: u32,
    /// The layers skipped under a whole storm deck (M6 W4c): where the deck covers every pixel of a 2 × 2 quad, the
    /// quad paints none of the layers under it, and its pixels are the deck's color exactly, as drawing them leaves
    /// them. On on every tier, since the frame is the same to the byte either way; off only for its probe's arm
    /// (the sandbox's `--sky-deck-skip`). A table without it skips. The pipelines' constant `SKY_DECK_SKIP`.
    #[serde(default = "deck_skip")]
    pub deck_skip: bool,
}

fn every_cell() -> u32 {
    MAX_STORM_CELLS as u32
}

fn detail() -> bool {
    true
}

fn every_band() -> u32 {
    optics::MAX_AURORA_BANDS
}

fn deck_skip() -> bool {
    true
}

impl Default for SkySettings {
    /// The desktop tiers' sky, which every golden image renders with; Desktop-High draws its faces every other
    /// frame (M6 W4b's step), which no capture tells apart.
    fn default() -> Self {
        Self {
            cube_size: 256,
            cube_interval: 1,
            cirrus: true,
            storm_cells: every_cell(),
            storm_detail: true,
            aurora_bands: every_band(),
            deck_skip: deck_skip(),
        }
    }
}

impl SkySettings {
    /// The most frames between face updates: a whole cube every 6 seconds at 60 fps.
    pub const MAX_CUBE_INTERVAL: u32 = 60;

    /// Checks the cube's size and interval, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(self.cube_size.is_power_of_two() && (16..=1024).contains(&self.cube_size)) {
            return Err(("sky.cube_size", "must be a power of two in 16..=1024"));
        }
        if !(1..=Self::MAX_CUBE_INTERVAL).contains(&self.cube_interval) {
            return Err(("sky.cube_interval", "must be within 1..=60"));
        }
        if self.storm_cells > MAX_STORM_CELLS as u32 {
            return Err(("sky.storm_cells", "must be within 0..=4"));
        }
        if self.aurora_bands > optics::MAX_AURORA_BANDS {
            return Err(("sky.aurora_bands", "must be within 0..=3"));
        }
        Ok(())
    }
}

/// The sky's counters for the stats overlay (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SkyStats {
    /// Texels along each edge of the cube's faces.
    pub cube_size: u32,
    /// Cube faces drawn since the renderer was created.
    pub cube_faces: u64,
    /// The face the last recorded frame drew, if it drew one (0–5: +X, −X, +Y, −Y, +Z, −Z).
    pub last_face: Option<u8>,
    /// What the last prepared frame drew: stars, the nebula, card clouds and cirrus (each only
    /// while time of day gives it a brightness, color or coverage, and its map is bound), and
    /// whether the key light lit the card clouds.
    pub stars: bool,
    pub nebula: bool,
    pub clouds: bool,
    pub lit_clouds: bool,
    pub cirrus: bool,
    /// Whether the last prepared frame drew the storm deck (M6 Y4: the weather gave it a cover), and
    /// how many storm cells stood on its horizon, as many as the tier draws at most.
    pub storm: bool,
    pub storm_cells: u32,
    /// Which optics the last prepared frame drew (M6 V11): the rainbow, the halo, the aurora and the moon in a
    /// phase other than full.
    pub rainbow: bool,
    pub halo: bool,
    pub aurora: bool,
    pub moon_phase: bool,
    /// Packets whose `sky_material` wasn't an uploaded sky material since the renderer was
    /// created; they draw with the default sky material.
    pub ignored_materials: u32,
    /// The sky's pipelines built so far, into the main pass and the cube: 6 for a sky without a
    /// nebula or lit clouds, 12 once a storm is declared, 10 once the optics are (see the `sky` module's
    /// docs).
    pub pipelines: u32,
}

/// The sky's group 2 (WGSL `SkyUniforms`): the frame's sky layers, the sky material's shapes and
/// the clouds' drift, folded together on the CPU. 560 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct SkyUniforms {
    /// xyz: unit vector toward the sun; w: its disc's angular radius (0: a dark disc, skipped).
    pub sun: [f32; 4],
    /// rgb: the disc's radiance; w: the width of its edge, in radians.
    pub sun_disc: [f32; 4],
    /// rgb: the glow at its center; w: the glow's angular radius (0: none).
    pub sun_glow: [f32; 4],
    pub moon: [f32; 4],
    pub moon_disc: [f32; 4],
    pub moon_glow: [f32; 4],
    /// The moon face's axes on the sky: unit vectors to the right of and up the disc, as the
    /// viewer sees it (up toward the zenith), for its map.
    pub moon_right: [f32; 4],
    pub moon_up: [f32; 4],
    /// The rotation from world directions into the celestial sphere's frame, by columns.
    pub celestial: [[f32; 4]; 3],
    /// x: star brightness; y: twinkle, 0 to 1.
    pub stars: [f32; 4],
    /// rgb: the clouds' lit tone; w: card cloud coverage (0 skips the layer).
    pub cloud_lit: [f32; 4],
    /// rgb: their shade tone; w: cirrus coverage (0 skips the layer, as `SKY_CIRRUS` off does).
    pub cloud_shade: [f32; 4],
    /// rgb: their rim.
    pub cloud_rim: [f32; 4],
    /// x: card cloud repeats around the horizon; y: dissolve softness; z: drift around the
    /// horizon, in repeats (0 to 1).
    pub clouds: [f32; 4],
    /// x: cirrus scale; y: dissolve softness; zw: how far back along its drift the map is read, in repeats
    /// (0 to 1).
    pub cirrus: [f32; 4],
    /// x: the material's bound texture slots (`SkyParams::modes`); y: the slots whose swizzle is
    /// the identity, which the shader reads as sampled.
    pub modes: [u32; 4],
    /// Each texture slot's swizzle code (`SkyParams::swizzles`).
    pub swizzles: [u32; 4],
    /// The glows' shapes, sun then moon: x, z the inverse of the radius (0 without a glow); y, w
    /// how much a vertical offset counts, squared, less one, which spreads a low body's glow
    /// along the horizon.
    pub glow_shape: [f32; 4],
    /// rgb: the nebula's colors (M1 X1 part 2e) for its map's R, G and B, black without a map.
    pub nebula_clouds: [f32; 4],
    pub nebula_wisps: [f32; 4],
    pub nebula_accents: [f32; 4],
    /// The storm (M6 Y4). x: the deck's cover (0 skips it and the cells); y: its darkness; z: its
    /// base over the camera, in metres; w: 0 (its detail is `SKY_STORM_DETAIL`, M6 Z3).
    pub storm: [f32; 4],
    /// xy: the deck's drift, in noise tiles (0 to 10, set by [`Sky::prepare`]); z: noise tiles a
    /// metre; w: 0 (the cells drawn are `SKY_STORM_CELLS`).
    pub storm_drift: [f32; 4],
    /// xyz: toward the brightest flash under the deck; w: its weight (0: none).
    pub storm_flash: [f32; 4],
    /// Each storm cell: its azimuth, half width, top's height (0: none) and core's glow.
    pub storm_cells: [[f32; 4]; MAX_STORM_CELLS],
    /// The rainbow (M6 V11): xyz toward the antisolar point; w its strength (0: none).
    pub rainbow: [f32; 4],
    /// The halo: xyz toward its body (the brighter of the sun and the moon by its light, faded in over
    /// `optics::HALO_RISE`); w its strength (0: none), by how far that body leads the other.
    pub halo: [f32; 4],
    /// rgb: the halo's light.
    pub halo_color: [f32; 4],
    /// The aurora: x its strength (0: none); y, z its curtains' and rays' drift (0 to 1); w: 0 (the bands drawn
    /// are `SKY_AURORA_BANDS`, M6 Z3).
    pub aurora: [f32; 4],
    /// The moon's phase: xyz the sunlight on its face in the face's frame (x right, y up, z toward the
    /// viewer); w 1 to light the face by it (0: full, the face as it always drew).
    pub moon_phase: [f32; 4],
}

/// The sky pass's binding of [`SkyUniforms`] in group 2. Bindings 0 and 1 are the scene
/// group's instances and anime character materials, which `frame.wgsl` declares for every
/// scene pass; the sky reads neither, so its group 2 starts here.
const UNIFORMS_BINDING: u32 = 2;
/// The storm's noise and its sampler in group 2 (M6 Y4).
const STORM_NOISE_BINDING: u32 = 3;
const STORM_SAMPLER_BINDING: u32 = 4;

/// A low body's glow spreads along the horizon, as anime skies spread a setting sun's warmth
/// along it: vertical offsets count up to this many times, fully once the body is at the horizon
/// and not at all from 14.5° above it.
const GLOW_HORIZON_STRETCH: f32 = 2.0;

/// The sky: its pipelines, uniforms, default material and cube.
#[derive(Debug)]
pub(crate) struct Sky {
    settings: SkySettings,
    uniforms: wgpu::Buffer,
    /// Group 2 of the sky's pipelines, its layout, and what it binds for the storm (M6 Y4): its
    /// noise, a grey texel until a storm is first declared, and its sampler.
    bind_group: wgpu::BindGroup,
    group_layout: wgpu::BindGroupLayout,
    storm: StormBinding,
    deck_drift: DeckDrift,
    /// What the pipelines are built with besides their module and constants, kept to build more
    /// and to build them again from new shader sources (hot reload, [`Self::rebuild`]).
    builder: Builder,
    /// The variants built so far.
    pipelines: SkyPipelines,
    /// The material features whose variants are built: a bit per [`Features::bit`], and
    /// [`STORM_READY`] once the storm's are.
    ready: u8,
    /// [`SkyMaterial::default`], for packets without a sky material of their own.
    default_material: MaterialHandle,
    cube: SkyCube,
    /// What the last `prepare` computed for `record`.
    prepared: Option<PreparedSky>,
    stats: SkyStats,
}

#[derive(Clone, Copy, Debug)]
struct PreparedSky {
    uniforms: SkyUniforms,
    material: MaterialHandle,
    layers: Layers,
    /// The storm deck's drift without the camera's place, in tiles, which the cloud shadows read (M6 V12).
    deck: [f32; 2],
    look: SkyLook,
}

/// What tells one sky from another for the cube's faces (M6 Z3): what they draw, without what moves on its own from
/// frame to frame (the clouds' drift, the stars' twinkle), compared with the last recorded frame's
/// ([`Self::jumped`]). A lightning flash keys the sky's gradient and the clouds' tones, so it is a jump, and what was
/// composed while it turned is composed again (a probe composed mid-flash holds the flash); the flash's direction
/// (`storm_flash`) and the storm cells' glow are not in the look.
#[derive(Clone, Copy, Debug, PartialEq)]
struct SkyLook {
    material: MaterialHandle,
    /// The gradient, and the clouds' lit, shade and rim tones and the bodies' glows over it, in linear RGB.
    gradient: [Vec3; 3],
    over: [Vec3; 5],
    /// Toward the key light, the sun and the moon.
    toward: [Vec3; 3],
    /// Only the layers reflected in the cube contribute to a jump.
    layers: [f32; 4],
}

impl SkyLook {
    fn new(packet: &FramePacket, uniforms: &SkyUniforms, material: MaterialHandle) -> Self {
        let rgb = |color: &[f32; 4]| Vec3::new(color[0], color[1], color[2]);
        Self {
            material,
            gradient: [packet.sky.zenith, packet.sky.horizon, packet.sky.ground],
            over: [
                rgb(&uniforms.cloud_lit),
                rgb(&uniforms.cloud_shade),
                rgb(&uniforms.cloud_rim),
                rgb(&uniforms.sun_glow),
                rgb(&uniforms.moon_glow),
            ],
            toward: [-packet.sun.direction, rgb(&uniforms.sun), rgb(&uniforms.moon)],
            layers: [uniforms.cloud_lit[3], uniforms.cloud_shade[3], uniforms.storm[0], uniforms.storm[1]],
        }
    }

    /// Whether this sky jumps from `last`, the frame before's: another material, or a tone changed by more than
    /// [`SKY_JUMP`] of the brightest the gradient has, or a direction or a layer by as much of 1. An hour skip, a
    /// trip, a layer set at once and a lightning flash jump; weather turning over seconds and the hour's drift don't.
    fn jumped(&self, last: &Self) -> bool {
        let most = |a: &[Vec3], b: &[Vec3]| {
            a.iter().zip(b).map(|(a, b)| (*a - *b).abs().max_element()).fold(0.0, f32::max)
        };
        let brightest = self.gradient.iter().chain(&last.gradient).map(|tone| tone.max_element());
        let tones = most(&self.gradient, &last.gradient).max(most(&self.over, &last.over));
        let layers = self.layers.iter().zip(last.layers).map(|(a, b)| (a - b).abs()).fold(0.0, f32::max);
        self.material != last.material
            || tones > SKY_JUMP * brightest.fold(0.0, f32::max)
            || most(&self.toward, &last.toward).max(layers) > SKY_JUMP
    }
}

/// Which of the cube's faces still show a sky that was there before a jump (M6 Z3): every one from the frame the sky
/// jumps, less those drawn since, and none once the cube has caught up with what it's drawn from (M6 line 51: a jump
/// in what the cube doesn't draw, the stars or the optics, leaves every face as it was).
#[derive(Clone, Copy, Debug, Default)]
struct FaceTurn {
    /// The last recorded frame's sky.
    look: Option<SkyLook>,
    /// The faces that show the sky before a jump, as bits.
    old: u8,
}

impl FaceTurn {
    /// A recorded frame of the sky `look`, whose cube draws `faces`, and after them has `caught_up`
    /// ([`FaceSchedule::caught_up`]).
    fn follow(&mut self, look: SkyLook, faces: Range<u32>, caught_up: bool) {
        if self.look.is_some_and(|last| look.jumped(&last)) {
            self.old = 0b11_1111;
        }
        self.look = Some(look);
        for face in faces {
            self.old &= !(1 << face);
        }
        if caught_up {
            self.old = 0;
        }
    }
}

/// What a sky material can draw beyond the plainest sky, which decides the variants its frames
/// can draw (see the module docs' "Pipelines").
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Features {
    /// It binds a nebula map.
    nebula: bool,
    /// The key light shades its card clouds, whose map it binds.
    lit_clouds: bool,
}

/// [`Sky::ready`]'s bit for the storm's variants (M6 Y4), past the features' four.
const STORM_READY: u8 = 1 << 4;
/// [`Sky::ready`]'s bit for the optics' variants (M6 V11).
const OPTICS_READY: u8 = 1 << 5;

impl Features {
    /// Every set of features, in their bits' order.
    const ALL: [Self; 4] = [
        Self { nebula: false, lit_clouds: false },
        Self { nebula: true, lit_clouds: false },
        Self { nebula: false, lit_clouds: true },
        Self { nebula: true, lit_clouds: true },
    ];

    /// What a material with the block `params` can draw.
    fn of(params: &SkyParams) -> Self {
        let bound = |slot: usize| params.modes[0] & (1 << slot) != 0;
        Self {
            nebula: bound(SkyMaterial::NEBULA),
            lit_clouds: bound(SkyMaterial::CLOUDS) && params.modes[1] & SkyParams::LIT_CLOUDS != 0,
        }
    }

    /// Its bit in [`Sky::ready`].
    fn bit(self) -> u8 {
        1 << (u8::from(self.nebula) | u8::from(self.lit_clouds) << 1)
    }
}

/// Which of the sky's optional layers a frame draws, and so which pipeline variant draws it
/// (`SKY_STARS`, `SKY_CLOUDS`, `SKY_NEBULA` and `SKY_LIT_CLOUDS` in sky.wgsl): a frame compiles
/// nothing it doesn't draw, and the plainest sky keeps the plainest shader's registers. The discs
/// and glows are in every variant.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct Layers {
    /// The night sky: the stars and the Milky Way while time of day gives them a brightness, and
    /// the nebula while it gives that a color.
    stars: bool,
    /// Either cloud layer: one has a coverage and a map.
    clouds: bool,
    /// The nebula, with the night sky: time of day gives it a color, and its map is bound.
    nebula: bool,
    /// Lit card clouds, with the clouds: the material's card clouds are lit by the key light.
    lit_clouds: bool,
    /// The storm's deck and cells (M6 Y4): the weather gives the deck a cover.
    storm: bool,
    /// The optics (M6 V11): a rainbow, a halo, an aurora or a moon that isn't full. The main pass's alone.
    optics: bool,
}

impl Layers {
    /// Variants into the main pass, by [`Self::index`]; not every one can be drawn.
    const VARIANTS: usize = 64;
    /// Variants into the cube, by [`Self::cube_index`].
    const CUBE_VARIANTS: usize = 8;

    /// The layers `uniforms` draw with a material that has `features` on a tier with `settings`: the cirrus only
    /// where the tier draws it, and an aurora only where it draws a band.
    fn of(uniforms: &SkyUniforms, features: Features, settings: SkySettings) -> Self {
        // The nebula's colors are black without its map (`SkyUniforms::new`).
        let nebula = [uniforms.nebula_clouds, uniforms.nebula_wisps, uniforms.nebula_accents]
            .iter()
            .any(|color| color[..3].iter().any(|&c| c > 0.0));
        let clouds = uniforms.cloud_lit[3] > 0.0 || cirrus_drawn(uniforms, settings);
        Self {
            stars: uniforms.stars[0] > 0.0 || nebula,
            clouds,
            nebula,
            lit_clouds: clouds && features.lit_clouds,
            storm: uniforms.storm[0] > 0.0,
            optics: optics::draws(uniforms, settings),
        }
    }

    /// Every set of layers a material with `features` can draw, with `storm` each again with the
    /// storm, and with `optics` each of those again with the optics: those its frames can pick, so
    /// building them all ahead never compiles a pipeline as the hours pass or the weather turns.
    fn drawable(features: Features, storm: bool, optics: bool) -> impl Iterator<Item = Self> {
        const BOTH: [bool; 2] = [false, true];
        let storms = &BOTH[..1 + usize::from(storm)];
        let opticses = &BOTH[..1 + usize::from(optics)];
        opticses.iter().flat_map(move |&optics| {
            storms.iter().flat_map(move |&storm| {
                (0..8u32).filter_map(move |bits| {
                    let (stars, clouds, nebula) = (bits & 1 != 0, bits & 2 != 0, bits & 4 != 0);
                    let lit_clouds = clouds && features.lit_clouds;
                    let layers = Self { stars, clouds, nebula, lit_clouds, storm, optics };
                    (!nebula || stars && features.nebula).then_some(layers)
                })
            })
        })
    }

    /// The layers of the main pass's variant `index` ([`Self::index`]).
    fn at(index: usize) -> Self {
        Self {
            stars: index & 1 != 0,
            clouds: index & 2 != 0,
            nebula: index & 4 != 0,
            lit_clouds: index & 8 != 0,
            storm: index & 16 != 0,
            optics: index & 32 != 0,
        }
    }

    /// Every set of layers the features, the storm and the optics `ready` holds ([`Sky::ready`]'s bits) can
    /// draw.
    fn ready(ready: u8) -> Vec<Self> {
        let (storm, optics) = (ready & STORM_READY != 0, ready & OPTICS_READY != 0);
        Features::ALL
            .into_iter()
            .filter(|features| ready & features.bit() != 0)
            .flat_map(|features| Self::drawable(features, storm, optics))
            .collect()
    }

    /// The main pass's variant.
    fn index(self) -> usize {
        usize::from(self.stars)
            | usize::from(self.clouds) << 1
            | usize::from(self.nebula) << 2
            | usize::from(self.lit_clouds) << 3
            | usize::from(self.storm) << 4
            | usize::from(self.optics) << 5
    }

    /// The cube's variant, which draws no night sky and no optics: the clouds and the storm as the main pass
    /// does.
    fn cube_index(self) -> usize {
        usize::from(self.clouds) | usize::from(self.lit_clouds) << 1 | usize::from(self.storm) << 2
    }
}

/// What every sky pipeline is built with besides its module and its layers.
#[derive(Clone, Debug)]
struct Builder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    /// The main pass's sample count.
    samples: u32,
    /// The main pass's depth format (`pipelines::scene_depth_format`).
    depth_format: wgpu::TextureFormat,
    cube_format: wgpu::TextureFormat,
    builds: PipelineBuilds,
    /// The fog volumes' constants (M6 V2, `fog::FogVolumeSettings::constants`), which the main pass's variants
    /// take once the renderer draws volumes: the cube's faces, drawn from the world's origin, take the layers
    /// alone.
    fog_volumes: Vec<(&'static str, f64)>,
    /// The tier's sky ([`SkySettings`]): its cirrus, storm cells, deck detail and aurora bands are pipeline
    /// constants in every variant, never uniforms (M6 Z3, pillar 15).
    tier: SkySettings,
    /// The measurement counters' mark of the sky's pixels under a whole deck (M6 W4c,
    /// [`RenderSettings::measure_sky_deck`](crate::RenderSettings::measure_sky_deck)): the main pass's variants
    /// take `MEASURE_SKY_DECK`, the cube's never.
    measure_deck: bool,
}

/// The pipeline constants of a tier's `settings`, which every sky variant takes (M6 Z3, pillar 15).
fn tier_constants(settings: SkySettings) -> [(&'static str, f64); 5] {
    let switch = |on: bool| if on { 1.0 } else { 0.0 };
    [
        (CIRRUS_CONSTANT, switch(settings.cirrus)),
        (STORM_CELLS_CONSTANT, f64::from(settings.storm_cells.min(MAX_STORM_CELLS as u32))),
        (STORM_DETAIL_CONSTANT, switch(settings.storm_detail)),
        (AURORA_BANDS_CONSTANT, f64::from(settings.aurora_bands.min(optics::MAX_AURORA_BANDS))),
        (DECK_SKIP_CONSTANT, switch(settings.deck_skip)),
    ]
}

impl Builder {
    /// `layers`' pipeline from `module`: into the main pass's scene color at its sample count
    /// against its depth, or with `cube` into a cube face (one sample, no depth, no discs and no
    /// night sky).
    fn pipeline(&self, module: &wgpu::ShaderModule, layers: Layers, cube: bool) -> wgpu::RenderPipeline {
        let switch = |on: bool| if on { 1.0 } else { 0.0 };
        let mut constants = vec![
            (DISCS_CONSTANT, switch(!cube)),
            (STARS_CONSTANT, switch(layers.stars && !cube)),
            (CLOUDS_CONSTANT, switch(layers.clouds)),
            (NEBULA_CONSTANT, switch(layers.nebula && !cube)),
            (LIT_CLOUDS_CONSTANT, switch(layers.lit_clouds)),
            (STORM_CONSTANT, switch(layers.storm)),
            (OPTICS_CONSTANT, switch(layers.optics && !cube)),
        ];
        constants.extend(tier_constants(self.tier));
        if !cube {
            constants.extend(self.fog_volumes.iter().copied());
            if self.measure_deck {
                constants.push((MEASURE_DECK_CONSTANT, 1.0));
            }
        }
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
        // A fullscreen triangle at the far plane, drawn after the opaque surfaces: `Equal`
        // against the cleared depth (0) shades only pixels no geometry covered.
        let depth = (!cube).then(|| wgpu::DepthStencilState {
            format: self.depth_format,
            depth_write_enabled: Some(false),
            depth_compare: Some(wgpu::CompareFunction::Equal),
            stencil: Default::default(),
            bias: Default::default(),
        });
        let (label, format, samples) =
            if cube { ("sky cube", self.cube_format, 1) } else { ("sky", SCENE_COLOR_FORMAT, self.samples) };
        self.builds.render(
            &self.device,
            PipelineFamily::Sky,
            &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_sky"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: depth,
                multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_sky"),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// The sky-only cubemap and when each face is drawn.
#[derive(Debug)]
struct SkyCube {
    #[cfg_attr(not(test), expect(dead_code, reason = "its views keep it alive; tests read it back"))]
    texture: wgpu::Texture,
    /// One 2D view per face, to render into.
    faces: [wgpu::TextureView; 6],
    /// The whole cube, for readers.
    view: wgpu::TextureView,
    history: CubeHistory<CubeInputs>,
    turn: FaceTurn,
    /// What the last recorded frame changed, for [`Sky::frame_lost`].
    before: CubeBefore,
}

/// [`SkyCube`]'s turn before the last recorded frame took its faces, and the counters of [`SkyStats`] that followed.
#[derive(Clone, Debug)]
struct CubeBefore {
    turn: FaceTurn,
    cube_faces: u64,
    last_face: Option<u8>,
}

/// What the cube's faces were drawn from and the schedule that follows it (M6 line 51), and both as they were before
/// the last recorded frame, for [`Sky::frame_lost`]. Generic only so the unit tests can draw from a material's index
/// alone: the sky draws from [`CubeInputs`].
#[derive(Clone, Debug)]
struct CubeHistory<I> {
    schedule: FaceSchedule,
    /// What the last recorded frame drew its faces from, or would have.
    drawn_from: Option<I>,
    /// The schedule and what was drawn from before the last recorded frame.
    before: (FaceSchedule, Option<I>),
}

impl<I: Clone + PartialEq> CubeHistory<I> {
    fn new(interval: u32) -> Self {
        let schedule = FaceSchedule::new(interval);
        Self { schedule, drawn_from: None, before: (schedule, None) }
    }

    /// The faces a frame drawing from `inputs` draws as it's recorded.
    fn record(&mut self, inputs: I) -> Range<u32> {
        let changed = self.drawn_from.as_ref() != Some(&inputs);
        self.before = (self.schedule, self.drawn_from.replace(inputs));
        self.schedule.faces_due(changed)
    }

    /// A texture was written over in place, which the inputs that `bind` it read: every face is due again if the last
    /// recorded frame drew from them, and if the frame before it did, in the schedule a lost frame gives back (the
    /// last frame drew from other inputs, the texture changed under those it gives back).
    fn rewritten(&mut self, binds: impl Fn(&I) -> bool) {
        if self.drawn_from.as_ref().is_some_and(&binds) {
            self.schedule.rewritten();
        }
        if self.before.1.as_ref().is_some_and(&binds) {
            self.before.0.rewritten();
        }
    }

    /// The last recorded frame never ran: its faces are due again, and the next frame compares with what the last
    /// that ran drew from.
    fn frame_lost(&mut self) {
        let (schedule, drawn_from) = self.before.clone();
        self.schedule.restore(schedule);
        self.drawn_from = drawn_from;
    }
}

/// What the cube's faces are drawn from (M6 line 51): the cube's share of the sky's uniforms and of the frame's,
/// the variant and the groups it binds. A face drawn again from the same is the same face, so a face is due only
/// once these change ([`FaceSchedule`]). The uniforms compare as bits, so a NaN is the same input every frame.
#[derive(Clone, Debug)]
struct CubeInputs {
    uniforms: SkyUniforms,
    frame: CubeFrame,
    /// The variant, which new shaders replace.
    pipeline: wgpu::RenderPipeline,
    /// The material's group 3, made again when a texture of it is raised or lowered, or its payload replaced (a
    /// texture written over in place keeps it: [`Sky::texture_rewritten`]), and the material's index.
    material: wgpu::BindGroup,
    material_index: u32,
    /// The sky's group 2, made again when the storm's noise is first made.
    group: wgpu::BindGroup,
}

impl PartialEq for CubeInputs {
    fn eq(&self, other: &Self) -> bool {
        bytemuck::bytes_of(&self.uniforms) == bytemuck::bytes_of(&other.uniforms)
            && bytemuck::bytes_of(&self.frame) == bytemuck::bytes_of(&other.frame)
            && self.pipeline == other.pipeline
            && self.material == other.material
            && self.material_index == other.material_index
            && self.group == other.group
    }
}

/// The frame's uniforms a cube face reads (`sky.wgsl` through `sky_color` and `fogged_sky`, `frame.wgsl`): toward
/// the key light, the gradient and the fog's layers. Not the frame's time, which only the stars read, nor its fog
/// volumes or the water the camera is in, which the cube's variants are built without (`Builder::pipeline`).
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct CubeFrame {
    sun_direction: [f32; 4],
    sky: [[f32; 4]; 3],
    fog: GpuFog,
}

impl CubeFrame {
    fn of(frame: &FrameUniforms) -> Self {
        Self {
            sun_direction: frame.sun_direction,
            sky: [frame.sky_zenith, frame.sky_horizon, frame.sky_ground],
            fog: frame.fog,
        }
    }
}

/// Which cube faces each recorded frame draws: all six the first time; then, once what they're drawn from
/// changes (M6 line 51, [`CubeInputs`]), one every `interval` frames in turn until all six have been drawn since
/// the last change; and none while it stands still. A change while faces are still due goes on from the next
/// one, so a sky that moves every frame turns a face every `interval` frames as it always did; one after the cube
/// has caught up starts again at the first face (+X), as the first fill leaves it, so a cube that has caught up
/// turns the same way whatever came before (the relight's slices too, `ambient`'s `RelightSchedule`). The first
/// frame drawn after held ones ([`Self::held`]) draws every face at once if any is due, and the cube has caught up:
/// as a renderer that never held, when that frame doesn't move the sky (where it does, this one turns a face behind
/// for as long as the sky moves). A texture written over in place counts as a change ([`Self::rewritten`]).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct FaceSchedule {
    interval: u32,
    /// Frames recorded with a face due since the last face was drawn.
    waited: u32,
    next_face: u32,
    /// Faces still to draw since what they're drawn from last changed, 0 to [`CUBE_FACES`].
    due: u32,
    /// Whether every face has been drawn once.
    filled: bool,
    /// Frames were held since the last recorded one ([`Self::held`]).
    held: bool,
    /// A texture the faces read was written over in place since the last recorded frame ([`Self::rewritten`]).
    rewritten: bool,
}

impl FaceSchedule {
    fn new(interval: u32) -> Self {
        Self {
            interval: interval.max(1),
            waited: 0,
            next_face: 0,
            due: 0,
            filled: false,
            held: false,
            rewritten: false,
        }
    }

    /// A frame held the scene under a modal screen (M6 F7) and drew no face: the frames a hold skips would have
    /// drawn what was due under its still sky, so the next frame recorded draws it all at once, as the first frame
    /// does, and leaves the cube caught up as a renderer that never held would leave it (M6 line 51).
    fn held(&mut self) {
        self.held = true;
    }

    /// A texture the faces read was written over in place (hot reload, `Renderer::rewrite_texture_level` and
    /// `_tail`): its group is the same object, so [`CubeInputs`] can't tell, and the next recorded frame counts as a
    /// change.
    fn rewritten(&mut self) {
        self.rewritten = true;
    }

    /// The faces the next recorded frame draws, whose inputs `changed` since the last recorded frame's.
    fn faces_due(&mut self, changed: bool) -> Range<u32> {
        let held = std::mem::take(&mut self.held);
        let changed = changed | std::mem::take(&mut self.rewritten);
        if !self.filled {
            *self = Self { filled: true, ..Self::new(self.interval) };
            return 0..CUBE_FACES;
        }
        if changed {
            self.due = CUBE_FACES;
        }
        if self.due == 0 {
            return 0..0;
        }
        if held {
            *self = Self { filled: true, ..Self::new(self.interval) };
            return 0..CUBE_FACES;
        }
        self.waited += 1;
        if self.waited < self.interval {
            return 0..0;
        }
        self.waited = 0;
        let face = self.next_face;
        self.due -= 1;
        self.next_face = if self.due == 0 { 0 } else { (face + 1) % CUBE_FACES };
        face..face + 1
    }

    /// Every face shows what the last recorded frame drew them from.
    fn caught_up(&self) -> bool {
        self.filled && self.due == 0
    }

    /// Goes back to `before`, as the last call to [`Self::faces_due`] found it, since the frame
    /// it was for never ran, but keeps a fresh start since (new shaders: every face is due), a hold and a texture
    /// rewritten.
    fn restore(&mut self, before: Self) {
        let (filled, held, rewritten) = (self.filled, self.held, self.rewritten);
        *self = before;
        self.filled &= filled;
        self.held |= held;
        self.rewritten |= rewritten;
    }
}

/// Where the sky cube stands once a frame has taken its faces, for the reflection probes (`ambient`'s
/// `ComposeSchedule`).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct CubeState {
    /// Some face still shows the sky from before the cube last jumped (M6 Z3, `FaceTurn`).
    pub turning: bool,
    /// No face is due: each shows what the frame draws them from (M6 line 51, `FaceSchedule::caught_up`).
    pub caught_up: bool,
}

/// What a frame's sky needs from the renderer to record: borrowed for the frame graph's lifetime.
#[derive(Clone, Copy)]
pub(crate) struct SkyDraw<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
    /// The sky material's group 3.
    material: &'a wgpu::BindGroup,
}

impl SkyDraw<'_> {
    /// Draws the sky into the main pass: group 0 must be bound as the sky's frame group
    /// ([`FrameGroup::Sky`]), and group 1. Leaves group 2 and 3
    /// bound to the sky's, so mesh draws after it rebind theirs.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(self.pipeline);
        pass.set_bind_group(2, self.bind_group, &[]);
        pass.set_bind_group(3, self.material, &[]);
        pass.draw(0..3, 0..1);
    }
}

/// The cube faces a frame draws, and what drawing them needs.
pub(crate) struct CubePass<'a> {
    faces: Range<u32>,
    views: &'a [wgpu::TextureView; 6],
    pipeline: &'a wgpu::RenderPipeline,
    bind_group: &'a wgpu::BindGroup,
    material: &'a wgpu::BindGroup,
}

impl CubePass<'_> {
    /// The faces it draws, which the ambient pass then projects and prefilters (M1 W5).
    pub(crate) fn faces(&self) -> Range<u32> {
        self.faces.clone()
    }

    /// Records the faces, each its own render pass: `frame` and `view` are groups 0 and 1, the
    /// view group bound at `view_offset(face)` for each face's view.
    pub(crate) fn record(
        &self,
        encoder: &mut wgpu::CommandEncoder,
        frame: &wgpu::BindGroup,
        view: &wgpu::BindGroup,
        view_offset: impl Fn(u32) -> u32,
        labels: bool,
        timestamps: Option<wgpu::RenderPassTimestampWrites<'_>>,
    ) {
        for face in self.faces.clone() {
            // Timed as one pass, each face its own render pass: from the first's start to the
            // last's end, where a device takes timestamps at render passes' boundaries.
            let beginning_of_pass_write_index = timestamps
                .as_ref()
                .and_then(|t| t.beginning_of_pass_write_index)
                .filter(|_| face == self.faces.start);
            let end_of_pass_write_index = timestamps
                .as_ref()
                .and_then(|t| t.end_of_pass_write_index)
                .filter(|_| face + 1 == self.faces.end);
            let timestamp_writes = timestamps
                .as_ref()
                .filter(|_| beginning_of_pass_write_index.is_some() || end_of_pass_write_index.is_some())
                .map(|t| wgpu::RenderPassTimestampWrites {
                    query_set: t.query_set,
                    beginning_of_pass_write_index,
                    end_of_pass_write_index,
                });
            let mut pass = encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                label: labels.then_some("sky cube face"),
                color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                    view: &self.views[face as usize],
                    depth_slice: None,
                    resolve_target: None,
                    // The triangle covers the face; clearing is the cheapest load on tilers.
                    ops: wgpu::Operations {
                        load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                        store: wgpu::StoreOp::Store,
                    },
                })],
                depth_stencil_attachment: None,
                timestamp_writes,
                ..Default::default()
            });
            pass.set_pipeline(self.pipeline);
            pass.set_bind_group(0, frame, &[]);
            pass.set_bind_group(1, view, &[view_offset(face)]);
            pass.set_bind_group(2, self.bind_group, &[]);
            pass.set_bind_group(3, self.material, &[]);
            pass.draw(0..3, 0..1);
        }
    }
}

/// The sky's own group 2: its uniforms, and the storm's noise and its sampler (M6 Y4). Counted beside group 0's sky
/// group against the fragment stage's textures (`pipelines`' free-slot test).
pub(crate) fn group_entries() -> [wgpu::BindGroupLayoutEntry; 3] {
    [
        wgpu::BindGroupLayoutEntry {
            binding: UNIFORMS_BINDING,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size_of::<SkyUniforms>() as u64),
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: STORM_NOISE_BINDING,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
            count: None,
        },
        wgpu::BindGroupLayoutEntry {
            binding: STORM_SAMPLER_BINDING,
            visibility: wgpu::ShaderStages::FRAGMENT,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
    ]
}

/// The sky's pipelines built so far, by variant, and the module later ones are built from: what
/// [`Sky::rebuild`] builds.
#[derive(Clone, Debug)]
pub(crate) struct SkyPipelines {
    module: wgpu::ShaderModule,
    /// Into the main pass, by [`Layers::index`].
    main: [Option<wgpu::RenderPipeline>; Layers::VARIANTS],
    /// Into a cube face, by [`Layers::cube_index`].
    cube: [Option<wgpu::RenderPipeline>; Layers::CUBE_VARIANTS],
    /// The fog's constants every one of `main` was built with ([`Builder::fog_volumes`] then): what
    /// [`Sky::adopt`] takes a warm-up's by.
    fog_volumes: Vec<(&'static str, f64)>,
}

impl SkyPipelines {
    /// None built yet, from `module` and for `builder`'s constants.
    fn new(module: wgpu::ShaderModule, builder: &Builder) -> Self {
        let fog_volumes = builder.fog_volumes.clone();
        Self { module, main: std::array::from_fn(|_| None), cube: Default::default(), fog_volumes }
    }

    /// How many are built, for
    /// [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)'s count.
    pub(crate) fn count(&self) -> u32 {
        self.main.iter().chain(&self.cube).filter(|pipeline| pipeline.is_some()).count() as u32
    }

    /// Builds the main pass's and the cube's variants of each of `layers` that aren't built yet.
    /// Returns how many it built.
    fn build(&mut self, builder: &Builder, layers: impl Iterator<Item = Layers>) -> u32 {
        let mut built = 0;
        for layers in layers {
            if self.main[layers.index()].is_none() {
                self.main[layers.index()] = Some(builder.pipeline(&self.module, layers, false));
                built += 1;
            }
            if self.cube[layers.cube_index()].is_none() {
                self.cube[layers.cube_index()] = Some(builder.pipeline(&self.module, layers, true));
                built += 1;
            }
        }
        built
    }

    /// Builds the main pass's variants built so far again from `builder`, whose fog volumes' constants changed
    /// (M6 V2), where `on` says: the cube's faces take none. Returns how many it built.
    fn refog(&mut self, builder: &Builder, on: BuildOn) -> u32 {
        self.fog_volumes.clone_from(&builder.fog_volumes);
        let built: Vec<Layers> = (0..Layers::VARIANTS)
            .filter(|&index| self.main[index].take().is_some())
            .map(Layers::at)
            .collect();
        self.build_all(builder, built.into_iter(), on)
    }

    /// [`Self::build`] of a batch, where `on` says.
    fn build_all(&mut self, builder: &Builder, layers: impl Iterator<Item = Layers>, on: BuildOn) -> u32 {
        self.build_into([true, true], builder, layers, on)
    }

    /// [`Self::build_all`] of the cube's variants alone.
    fn build_cube(&mut self, builder: &Builder, layers: impl Iterator<Item = Layers>, on: BuildOn) -> u32 {
        self.build_into([false, true], builder, layers, on)
    }

    /// [`Self::build_all`] into the main pass, the cube, or both.
    fn build_into(
        &mut self,
        [main, cube]: [bool; 2],
        builder: &Builder,
        layers: impl Iterator<Item = Layers>,
        on: BuildOn,
    ) -> u32 {
        let mut missing: Vec<(Layers, bool)> = Vec::new();
        for layers in layers {
            // Two materials' features share the layers neither adds to, so each is asked for once.
            if main && self.main[layers.index()].is_none() && !missing.contains(&(layers, false)) {
                missing.push((layers, false));
            }
            if cube
                && self.cube[layers.cube_index()].is_none()
                && !missing.iter().any(|&(other, cube)| cube && other.cube_index() == layers.cube_index())
            {
                missing.push((layers, true));
            }
        }
        let module = &self.module;
        let builds =
            missing.iter().map(|&(layers, cube)| move || builder.pipeline(module, layers, cube)).collect();
        for (&(layers, cube), pipeline) in missing.iter().zip(on.run(builds)) {
            let slot =
                if cube { &mut self.cube[layers.cube_index()] } else { &mut self.main[layers.index()] };
            *slot = Some(pipeline);
        }
        missing.len() as u32
    }
}

impl Sky {
    /// The sky's pipelines (for the main pass's `samples` and depth format, built from `sources`), its uniforms
    /// and cube, and the default sky material, uploaded into `materials`.
    pub(crate) fn new(
        gpu: &GpuContext,
        layouts: &Layouts,
        materials: &mut Materials,
        settings: SkySettings,
        (samples, depth_format): (u32, wgpu::TextureFormat),
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Result<Self, RenderError> {
        let device = gpu.device();
        let defaults = Material::from_document(
            &SkyMaterial::default(),
            &[Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()],
        )?
        .to_cooked()
        .map_err(|error| RenderError::InvalidMaterial(error.into()))?;
        let (default_material, _) =
            materials
                .upload(device, gpu.queue(), &layouts.materials, Material::read(&defaults)?, |_| None)?;

        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky uniforms"),
            size: size_of::<SkyUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("sky"),
            entries: &group_entries(),
        });
        let storm = StormBinding::new(gpu);
        let bind_group = storm.bind_group(device, &group_layout, &uniforms);
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("sky"),
            bind_group_layouts: &[
                Some(layouts.frame(FrameGroup::Sky)),
                Some(&layouts.view),
                Some(&group_layout),
                Some(&layouts.materials[MaterialFamily::Sky.index()]),
            ],
            immediate_size: 0,
        });
        let cube = SkyCube::new(gpu, settings);
        let builder = Builder {
            device: device.clone(),
            layout,
            samples,
            depth_format,
            cube_format: cube.format(),
            builds: builds.clone(),
            fog_volumes: Vec::new(),
            tier: settings,
            measure_deck: false,
        };
        // Build the plain material's cube variants now. A material with more
        // features builds its own variants when it arrives.
        // Main-pass variants need the load's fog constants, so they wait for warm-up
        // or the first frame without one ([`Self::owes_start`], M6 Z1c).
        let mut pipelines = SkyPipelines::new(shaders::module(device, Program::Sky, sources), &builder);
        pipelines.build_cube(&builder, Layers::drawable(Features::default(), false, false), BuildOn::Jobs);
        tracing::debug!(
            target: LOG_TARGET,
            cube_size = settings.cube_size,
            cube_format = ?cube.format(),
            cube_interval = settings.cube_interval,
            cirrus = settings.cirrus,
            "sky created"
        );
        let stats =
            SkyStats { cube_size: settings.cube_size, pipelines: pipelines.count(), ..SkyStats::default() };
        Ok(Self {
            settings,
            uniforms,
            bind_group,
            group_layout,
            storm,
            deck_drift: DeckDrift::default(),
            builder,
            pipelines,
            ready: 0,
            default_material,
            cube,
            prepared: None,
            stats,
        })
    }

    /// Marks the main pass's sky pixels in scene colour's alpha for the measurement counters (M6 W4c,
    /// [`RenderSettings::measure_sky_deck`](crate::RenderSettings::measure_sky_deck)): 16, and 17 under a whole
    /// storm deck. Called once, as the renderer is made, before any variant into the main pass is built.
    pub(crate) fn mark_deck_pixels(&mut self) {
        debug_assert!(self.pipelines.main.iter().all(Option::is_none), "no main variant built yet");
        self.builder.measure_deck = true;
    }

    /// Whether the plainest material's variants into the main pass, which every sky draws, are still to be built
    /// (M6 Z1c): [`Self::warm`] builds them with the fog's constants its load declares, else [`Self::start`].
    pub(crate) fn owes_start(&self) -> bool {
        self.ready & Features::default().bit() == 0
    }

    /// Builds what [`Self::owes_start`] says is still to be built, where `on` says.
    pub(crate) fn start(&mut self, on: BuildOn) {
        self.build_for(Features::default().bit(), on);
    }

    /// The pipelines built so far, to build anew from new sources (hot reload, off the frame
    /// thread: `shader_builds`), on the layout, sample count and cube format they were built
    /// with, and the module later ones come from: [`Self::set_pipelines`] takes them once the
    /// renderer knows every pipeline it rebuilt is valid.
    pub(crate) fn rebuild(&self) -> Step<SkyPipelines> {
        let (builder, built) = (self.builder.clone(), self.ready);
        Box::new(move |sources, cancel| {
            let module = shaders::module(&builder.device, Program::Sky, sources);
            let mut pipelines = SkyPipelines::new(module, &builder);
            // The plainest's into the cube, built with the sky whatever's ready.
            let plain = Layers::drawable(Features::default(), false, false);
            pipelines.build_cube(&builder, plain, BuildOn::ThisThread);
            let layers = Layers::ready(built).into_iter().take_while(|_| !cancel.is_set());
            pipelines.build(&builder, layers);
            pipelines
        })
    }

    /// The pipelines built so far, which a build off the frame thread checks it rebuilt all of
    /// (`shader_builds`).
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.pipelines.count()
    }

    /// Draws a cube face every `interval` frames from the next one due, carrying on in turn (the
    /// thermal ladder's [`OptionalPass::SkyFaceRate`](crate::quality::OptionalPass::SkyFaceRate)): a
    /// schedule, so nothing builds.
    pub(crate) fn set_cube_interval(&mut self, interval: u32) {
        let interval = interval.clamp(1, SkySettings::MAX_CUBE_INTERVAL);
        self.settings.cube_interval = interval;
        self.cube.history.schedule.interval = interval;
        self.cube.history.before.0.interval = interval;
    }

    /// Draws with `pipelines` from the next frame, which draws every face of the cube again, as
    /// the first frame does, so the cube shows the new shaders at once.
    pub(crate) fn set_pipelines(&mut self, pipelines: SkyPipelines) {
        self.pipelines = pipelines;
        self.cube.history.schedule = FaceSchedule::new(self.settings.cube_interval);
    }

    /// Sets the fog volumes' constants (M6 V2) and builds the main pass's variants built so far again with
    /// them, where `on` says. Returns how many it built: none if they didn't change.
    pub(crate) fn set_fog_volumes(&mut self, constants: Vec<(&'static str, f64)>, on: BuildOn) -> u32 {
        if self.builder.fog_volumes == constants {
            return 0;
        }
        self.builder.fog_volumes = constants;
        let rebuilt = self.pipelines.refog(&self.builder, on);
        self.stats.pipelines = self.pipelines.count();
        rebuilt
    }

    /// Builds every variant `material`, a sky material or not, can draw, for a prewarm.
    pub(crate) fn prewarm(&mut self, material: MaterialHandle, materials: &Materials, on: BuildOn) {
        self.build_for(self.features_of(material, materials).bit(), on);
    }

    /// Builds the storm's variants (M6 Y4) of every material drawn or declared so far, and makes its
    /// noise, for a prewarm whose weather may storm.
    pub(crate) fn prewarm_storm(&mut self, on: BuildOn) {
        self.build_for(STORM_READY, on);
    }

    /// Builds the optics' variants (M6 V11) of every material drawn or declared so far, for a prewarm whose
    /// weather or day may show them.
    pub(crate) fn prewarm_optics(&mut self, on: BuildOn) {
        self.build_for(OPTICS_READY, on);
    }

    /// What `material` can draw, or the default's if it isn't a sky material.
    fn features_of(&self, material: MaterialHandle, materials: &Materials) -> Features {
        let material = Some(material)
            .filter(|&handle| materials.record(handle).is_some_and(|r| r.family == MaterialFamily::Sky))
            .unwrap_or(self.default_material);
        let params: SkyParams = bytemuck::pod_read_unaligned(
            materials.params(material).expect("a sky material's block is in its family's mirror"),
        );
        Features::of(&params)
    }

    /// A warm-up's step (`warm_up`): what [`Self::prewarm`] of each of `materials` would build, on a clone of
    /// the pipelines, where `on` says, for [`Self::adopt`]; and with `fog_volumes`, the fog volumes' constants a
    /// load declared (M6 V2), every main variant built so far again with them first, so that taking it in builds
    /// nothing. `None` when it's built.
    pub(crate) fn warm(
        &self,
        materials: &[MaterialHandle],
        (storm, optics): (bool, bool),
        records: &Materials,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        on: BuildOn,
    ) -> Option<Step<SkyPipelines>> {
        let declared = if storm { STORM_READY } else { 0 } | if optics { OPTICS_READY } else { 0 };
        let wanted = materials.iter().fold(declared | Features::default().bit(), |bits, &material| {
            bits | self.features_of(material, records).bit()
        });
        let fog_volumes = fog_volumes.filter(|constants| *constants != self.builder.fog_volumes);
        if wanted & !self.ready == 0 && fog_volumes.is_none() {
            return None;
        }
        let (mut builder, mut pipelines, ready) =
            (self.builder.clone(), self.pipelines.clone(), self.ready | wanted);
        Some(Box::new(move |_, _| {
            if let Some(constants) = fog_volumes {
                builder.fog_volumes = constants;
                pipelines.refog(&builder, on);
            }
            if ready & STORM_READY != 0 {
                // Made here, off the frame's thread, for the frame that first draws a deck to upload.
                storm::noise();
            }
            pipelines.build_all(&builder, Layers::ready(ready).into_iter(), on);
            pipelines
        }))
    }

    /// What the materials drawn so far have had built, as bits: for a sky of another tier to build the same
    /// (M4 T3, [`Self::build_ready`]).
    pub(crate) fn ready(&self) -> u8 {
        self.ready
    }

    /// The storm's variants are built: a load declared a deck, or a frame drew one (M6 V12: what a tier change
    /// tells the next renderer's receivers by, to cast its shadow).
    pub(crate) fn storm_ready(&self) -> bool {
        self.ready & STORM_READY != 0
    }

    /// Builds every variant `ready` (another sky's [`Self::ready`]) says its materials and the storm can draw,
    /// where `on` says.
    pub(crate) fn build_ready(&mut self, ready: u8, on: BuildOn) {
        self.build_for(ready, on);
    }

    /// Draws `held`'s default material, which another renderer's material store holds, in place of its own
    /// (M4 T3): every renderer's default is the same block, so the sky taking another's place draws it the same.
    /// Keep the accumulated storm drift and its clock across the same change.
    pub(crate) fn take_live_state(&mut self, held: &Self) {
        self.default_material = held.default_material;
        self.deck_drift = held.deck_drift;
    }

    /// Takes in what a warm-up built that isn't built yet; and with `fog_volumes`, the constants the warm-up's
    /// load declared ([`Self::warm`], M6 V2), where this sky's main variants lack them, the warm-up's in their
    /// place, any built here meanwhile that it lacks built again with them. A warm-up's main variants built with
    /// other constants than these then take (an undeclared first frame with volumes or under water came while it
    /// built) are let go: what they were for is built here, by the load's own prewarm (M6 Z1c).
    pub(crate) fn adopt(&mut self, warmed: SkyPipelines, fog_volumes: Option<Vec<(&'static str, f64)>>) {
        let SkyPipelines { main, cube, fog_volumes: built_with, .. } = warmed;
        let (pipelines, builder) = (&mut self.pipelines, &mut self.builder);
        let held: Vec<Layers> =
            (0..Layers::VARIANTS).filter(|&index| pipelines.main[index].is_some()).map(Layers::at).collect();
        if let Some(constants) = fog_volumes.filter(|constants| *constants != builder.fog_volumes) {
            pipelines.main.fill(None);
            pipelines.fog_volumes.clone_from(&constants);
            builder.fog_volumes = constants;
        }
        if built_with == builder.fog_volumes {
            for (slot, pipeline) in pipelines.main.iter_mut().zip(main) {
                if slot.is_none() {
                    *slot = pipeline;
                }
            }
        }
        pipelines.build(builder, held.into_iter());
        for (slot, pipeline) in pipelines.cube.iter_mut().zip(cube) {
            if slot.is_none() {
                *slot = pipeline;
            }
        }
        self.stats.pipelines = self.pipelines.count();
    }

    /// Builds every variant the features and the storm `bits` add to those ready can draw, the first time:
    /// a material's features with the storm if it's ready, the storm with every material's ready. The storm's
    /// first makes its noise.
    fn build_for(&mut self, bits: u8, on: BuildOn) {
        if bits & !self.ready != 0 {
            self.ready |= bits;
            let built = self.pipelines.build_all(&self.builder, Layers::ready(self.ready).into_iter(), on);
            self.stats.pipelines = self.pipelines.count();
            if self.ready & STORM_READY != 0 && !self.storm.made() {
                self.storm.make(&self.builder.device);
                self.bind_group =
                    self.storm.bind_group(&self.builder.device, &self.group_layout, &self.uniforms);
            }
            tracing::debug!(target: LOG_TARGET, built, bits, "sky variants built");
        }
    }

    /// The CPU half of a frame: folds the packet's sky layers and its sky material (or the
    /// default) into the frame's uniforms. The first frame drawn with a material that has a
    /// nebula or lit clouds builds every variant it can draw (see the module docs).
    pub(crate) fn prepare(&mut self, packet: &FramePacket, materials: &Materials, on: BuildOn) {
        let requested = packet.sky_material;
        let material = requested
            .filter(|&handle| materials.record(handle).is_some_and(|r| r.family == MaterialFamily::Sky))
            .unwrap_or(self.default_material);
        if requested.is_some_and(|handle| handle != material) {
            self.stats.ignored_materials += 1;
        }
        let params: SkyParams = bytemuck::pod_read_unaligned(
            materials.params(material).expect("a sky material's block is in its family's mirror"),
        );
        let features = Features::of(&params);
        let mut uniforms = SkyUniforms::new(packet, &params);
        let storm = uniforms.storm[0] > 0.0;
        let optics = optics::draws(&uniforms, self.settings);
        // A storm or optics no load declared build their variants now, as first uses.
        let first = if storm { STORM_READY } else { 0 } | if optics { OPTICS_READY } else { 0 };
        self.build_for(features.bit() | first, on);
        let drift = self.deck_drift.advance(packet.time_seconds, packet.storm.drift, storm);
        let camera = packet.main_view().map_or(Vec3::ZERO, |view| view.camera.position);
        // Only a deck stands in the world: without one the camera's place is no input, or its every move would redraw
        // the cube's faces. The deck's base is the world's too (M6 V12 r2): painted that far over the camera less its
        // height.
        if storm {
            uniforms.storm_drift[..2].copy_from_slice(&anchored(drift, camera));
            uniforms.storm[2] = storm::over_camera(uniforms.storm[2], camera.y);
        }
        let layers = Layers::of(&uniforms, features, self.settings);
        self.stats.stars = uniforms.stars[0] > 0.0;
        self.stats.nebula = layers.nebula;
        self.stats.clouds = uniforms.cloud_lit[3] > 0.0;
        self.stats.lit_clouds = self.stats.clouds && features.lit_clouds;
        self.stats.cirrus = cirrus_drawn(&uniforms, self.settings);
        self.stats.storm = storm;
        self.stats.storm_cells =
            if storm { packet.storm.cells_drawn(self.settings.storm_cells as usize) as u32 } else { 0 };
        self.stats.rainbow = uniforms.rainbow[3] > 0.0;
        self.stats.halo = uniforms.halo[3] > 0.0;
        self.stats.aurora = uniforms.aurora[0] > 0.0 && self.settings.aurora_bands > 0;
        self.stats.moon_phase = uniforms.moon_phase[3] > 0.0;
        let look = SkyLook::new(packet, &uniforms, material);
        self.prepared = Some(PreparedSky { uniforms, material, layers, deck: drift, look });
    }

    /// The prepared frame's uniforms, the main pass's draw, and the cube faces this frame
    /// updates (none unless one is due: the first frame, or what they're drawn from changed, `frame` among it),
    /// for [`Renderer::record`](crate::Renderer::record), and where the cube stands with those: whether it still
    /// shows the sky from before it last jumped on some face (M6 Z3), and whether it has caught up (M6 line 51).
    /// Without a prepared frame (a bug the renderer's own `record` catches first), it draws the
    /// default sky with every layer off.
    pub(crate) fn record<'a>(
        &'a mut self,
        materials: &'a [crate::materials::MaterialRecord],
        frame: &FrameUniforms,
    ) -> (SkyUniforms, &'a wgpu::Buffer, SkyDraw<'a>, Option<CubePass<'a>>, CubeState) {
        let prepared = self.prepared.take();
        let look = prepared.as_ref().map(|prepared| prepared.look);
        let (uniforms, material, layers) = prepared
            .map_or((SkyUniforms::zeroed(), self.default_material, Layers::default()), |p| {
                (p.uniforms, p.material, p.layers)
            });
        let material_index = material.index() as u32;
        let material = materials[material.index()].bind_group();
        let built = "sky variants must be ready after warm-up or deferred startup and frame preparation";
        let pipeline = self.pipelines.main[layers.index()].as_ref().expect(built);
        let cube_pipeline = self.pipelines.cube[layers.cube_index()].as_ref().expect(built);
        let inputs = CubeInputs {
            uniforms: uniforms.cube_share(),
            frame: CubeFrame::of(frame),
            pipeline: cube_pipeline.clone(),
            material: material.clone(),
            material_index,
            group: self.bind_group.clone(),
        };
        self.cube.before = CubeBefore {
            turn: self.cube.turn,
            cube_faces: self.stats.cube_faces,
            last_face: self.stats.last_face,
        };
        let faces = self.cube.history.record(inputs);
        if let Some(look) = look {
            self.cube.turn.follow(look, faces.clone(), self.cube.history.schedule.caught_up());
        }
        self.stats.last_face = None;
        if !faces.is_empty() {
            self.stats.cube_faces += u64::from(faces.len() as u32);
            self.stats.last_face = Some((faces.end - 1) as u8);
        }
        let draw = SkyDraw { pipeline, bind_group: &self.bind_group, material };
        let cube = (!faces.is_empty()).then_some(CubePass {
            faces,
            views: &self.cube.faces,
            pipeline: cube_pipeline,
            bind_group: &self.bind_group,
            material,
        });
        let state =
            CubeState { turning: self.cube.turn.old != 0, caught_up: self.cube.history.schedule.caught_up() };
        (uniforms, &self.uniforms, draw, cube, state)
    }

    /// A frame held the scene (M6 F7) and recorded nothing of the sky: the next that records draws every cube face
    /// due at once, as the frames held would have under their still sky (M6 line 51).
    pub(crate) fn follow_hold(&mut self) {
        self.cube.history.schedule.held();
    }

    /// Texture data of material `material` (its index) was written over in place (hot reload): if the cube was last
    /// drawn with it, or the frame before was and the last is lost, every face is due again, since its group, the
    /// same object, compares the same (M6 line 51).
    pub(crate) fn texture_rewritten(&mut self, material: u32) {
        self.cube.history.rewritten(|inputs| inputs.material_index == material);
    }

    /// The frame [`Self::record`] took its cube faces for never ran: they are due again, and what it drew them
    /// from is forgotten, so the next frame compares with the last that ran.
    pub(crate) fn frame_lost(&mut self) {
        let CubeBefore { turn, cube_faces, last_face } = self.cube.before.clone();
        self.cube.history.frame_lost();
        self.cube.turn = turn;
        (self.stats.cube_faces, self.stats.last_face) = (cube_faces, last_face);
    }

    /// The storm deck's drift as the prepared frame draws it, in noise tiles (0 to 10), for the cloud
    /// shadows under it (M6 V12, `shadows::clouds`): none before the first `prepare`.
    pub(crate) fn deck_drift(&self) -> [f32; 2] {
        self.prepared.as_ref().map_or([0.0; 2], |prepared| prepared.deck)
    }

    /// The sun's disc as the prepared frame draws it, for post's lens flare: `None` before the
    /// first `prepare`.
    pub(crate) fn sun_disc(&self) -> Option<crate::post::BodyDisc> {
        let SkyUniforms { sun, sun_disc, .. } = self.prepared.as_ref()?.uniforms;
        Some(crate::post::BodyDisc {
            toward: Vec3::new(sun[0], sun[1], sun[2]),
            angular_radius: sun[3],
            radiance: Vec3::new(sun_disc[0], sun_disc[1], sun_disc[2]),
        })
    }

    /// The moon's disc as the prepared frame draws it, for post's moon flare (M6 V10b): its radiance before a face
    /// map or its phase darkens it, which the flare's step finds on the frame. `None` before the first `prepare`.
    pub(crate) fn moon_disc(&self) -> Option<crate::post::BodyDisc> {
        let SkyUniforms { moon, moon_disc, .. } = self.prepared.as_ref()?.uniforms;
        Some(crate::post::BodyDisc {
            toward: Vec3::new(moon[0], moon[1], moon[2]),
            angular_radius: moon[3],
            radiance: Vec3::new(moon_disc[0], moon_disc[1], moon_disc[2]),
        })
    }

    /// Where the prepared frame's light shafts stream from (M5 L13, M6 V10): the sun's disc's direction, or the
    /// moon's while `moon_shafts`, the sky draws the moon's disc (a dark one is skipped), the sun is down and the
    /// moon up. `None` before the first `prepare`. With the storm deck as the sky paints it (M6 V16): its noise's
    /// place over the camera, the tiles a unit of a direction's lifted run crosses (its height over the camera, in
    /// tiles) and its cover, so the shafts break where its painted body stands. The moon's with her glow as the
    /// sky paints it (M6 V16b, its phase's lit share and a lid's dimming in it), which her shafts never outshine.
    pub(crate) fn shaft_toward(&self, moon_shafts: bool) -> Option<crate::post::ShaftToward> {
        let SkyUniforms { sun, moon, moon_glow, storm, storm_drift, .. } = self.prepared.as_ref()?.uniforms;
        let drawn = moon[3] > 0.0;
        let (sun, moon) = (Vec3::new(sun[0], sun[1], sun[2]), Vec3::new(moon[0], moon[1], moon[2]));
        let deck = [storm_drift[0], storm_drift[1], storm[2] * storm_drift[2], storm[0]];
        let deck = if storm[0] > 0.0 { deck } else { crate::post::NO_DECK };
        let toward = crate::post::ShaftSource::choose(sun, moon, moon_shafts && drawn);
        let glare = Vec3::new(moon_glow[0], moon_glow[1], moon_glow[2]);
        let glare = (toward.source == crate::post::ShaftSource::Moon).then_some(glare);
        Some(crate::post::ShaftToward { deck, glare, ..toward })
    }

    /// The sky cube, for the probes and reflections that read it (see the module docs).
    pub(crate) fn cube_view(&self) -> &wgpu::TextureView {
        &self.cube.view
    }

    /// The cube texture, for tests that read its faces back.
    #[cfg(test)]
    pub(crate) fn cube_texture(&self) -> &wgpu::Texture {
        &self.cube.texture
    }

    pub(crate) fn stats(&self) -> SkyStats {
        self.stats
    }
}

/// The names of `sky.wgsl`'s pipeline-overridable constants that turn the discs, the night sky,
/// the clouds, the nebula, lit card clouds, the storm and the optics on.
pub(crate) const DISCS_CONSTANT: &str = "SKY_DISCS";
pub(crate) const STARS_CONSTANT: &str = "SKY_STARS";
pub(crate) const CLOUDS_CONSTANT: &str = "SKY_CLOUDS";
pub(crate) const NEBULA_CONSTANT: &str = "SKY_NEBULA";
pub(crate) const LIT_CLOUDS_CONSTANT: &str = "SKY_LIT_CLOUDS";
pub(crate) const STORM_CONSTANT: &str = "SKY_STORM";
pub(crate) const OPTICS_CONSTANT: &str = "SKY_OPTICS";
/// The tier's sky (M6 Z3, pillar 15; [`SkySettings`]): the cirrus, how many storm cells, the deck's detail and
/// how many aurora bands, `sky.wgsl`'s constants in every variant.
pub(crate) const CIRRUS_CONSTANT: &str = "SKY_CIRRUS";
pub(crate) const STORM_CELLS_CONSTANT: &str = "SKY_STORM_CELLS";
pub(crate) const STORM_DETAIL_CONSTANT: &str = "SKY_STORM_DETAIL";
pub(crate) const AURORA_BANDS_CONSTANT: &str = "SKY_AURORA_BANDS";
/// Whether the layers are skipped under a whole storm deck (M6 W4c, [`SkySettings::deck_skip`]), in every variant.
pub(crate) const DECK_SKIP_CONSTANT: &str = "SKY_DECK_SKIP";
/// The counted run's mark of the sky's pixels in scene colour's alpha (M6 W4c), the main pass's variants alone.
pub(crate) const MEASURE_DECK_CONSTANT: &str = "MEASURE_SKY_DECK";

/// Faces of the sky cube, each with a view of its own after the main view's in the view buffer.
pub(crate) const CUBE_FACES: u32 = 6;

impl SkyCube {
    fn new(gpu: &GpuContext, settings: SkySettings) -> Self {
        let compact = gpu.format_support(wgpu::TextureFormat::Rg11b10Ufloat);
        // Half of `Rgba16Float`'s memory and bandwidth, with range enough for the glows.
        let format = if compact.renderable && compact.filterable {
            wgpu::TextureFormat::Rg11b10Ufloat
        } else {
            SCENE_COLOR_FORMAT
        };
        let size = settings.cube_size;
        let texture = gpu.device().create_texture(&wgpu::TextureDescriptor {
            label: Some("sky cube"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            usage: wgpu::TextureUsages::RENDER_ATTACHMENT
                | wgpu::TextureUsages::TEXTURE_BINDING
                | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let faces = std::array::from_fn(|face| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("sky cube face"),
                dimension: Some(wgpu::TextureViewDimension::D2),
                base_array_layer: face as u32,
                array_layer_count: Some(1),
                ..Default::default()
            })
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("sky cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let history = CubeHistory::new(settings.cube_interval);
        let turn = FaceTurn::default();
        let before = CubeBefore { turn, cube_faces: 0, last_face: None };
        Self { texture, faces, view, history, turn, before }
    }

    fn format(&self) -> wgpu::TextureFormat {
        self.faces[0].texture().format()
    }
}

/// The directions across, up and through cube face `face` (WebGPU's order: +X, −X, +Y, −Y, +Z,
/// −Z): a cube-map lookup reads the texel at `(s, t)` (each −1 to 1, `t` down the face) in
/// direction `forward + s·right − t·up`.
fn cube_face_axes(face: usize) -> [Vec3; 3] {
    match face {
        0 => [Vec3::NEG_Z, Vec3::Y, Vec3::X],
        1 => [Vec3::Z, Vec3::Y, Vec3::NEG_X],
        2 => [Vec3::X, Vec3::NEG_Z, Vec3::Y],
        3 => [Vec3::X, Vec3::Z, Vec3::NEG_Y],
        4 => [Vec3::X, Vec3::Y, Vec3::Z],
        _ => [Vec3::NEG_X, Vec3::Y, Vec3::NEG_Z],
    }
}

/// A camera at the origin seeing cube face `face` exactly as a cube-map lookup reads it: a 90°
/// square frustum whose pixel at `(x, y)` (from the top left) is the face's texel there. Its view
/// is mirrored (cube maps are left-handed), which only matters to geometry drawn through it;
/// the sky draws directions.
pub(crate) fn cube_face_camera(face: usize) -> CameraData {
    let [right, up, forward] = cube_face_axes(face);
    // View space looks down −Z with +X right and +Y up (NDC y up is the face's top row).
    let view = Mat4::from_mat3(Mat3::from_cols(right, up, -forward).transpose());
    let proj = glam::camera::rh::proj::directx::perspective_infinite_reverse(FRAC_PI_2, 1.0, 0.1);
    CameraData { view, proj, position: Vec3::ZERO }
}

/// How many times the card cloud band repeats around the horizon for a material `scale`: a whole
/// number, at least 1, so the band joins itself where the azimuth wraps.
fn band_repeats(scale: f32) -> f32 {
    scale.round().max(1.0)
}

/// Bit `i` set for each of the sky family's texture slots whose swizzle code (in a block's
/// `swizzles`, two to a word) is the identity's.
fn identity_swizzles(swizzles: &[u32; 4]) -> u32 {
    let identity = swizzle_code(Swizzle::IDENTITY);
    (0..SkyMaterial::TEXTURE_SLOTS.len()).fold(0, |bits, slot| {
        let code = (swizzles[slot / 2] >> (SWIZZLE_BITS * (slot % 2) as u32)) & ((1 << SWIZZLE_BITS) - 1);
        if code == identity { bits | 1 << slot } else { bits }
    })
}

/// `value` within 0..=1, and 0 when it isn't finite: what a branch on it may trust.
fn unit(value: f32) -> f32 {
    if value.is_finite() { value.clamp(0.0, 1.0) } else { 0.0 }
}

/// Where `value × seconds` lands within one repeat, computed in `f64` so drift stays smooth for
/// as long as the session runs.
fn drift(speed: f32, seconds: f64) -> f32 {
    let repeats = f64::from(speed) * seconds;
    // Narrowing can round the last fraction to one. Canonicalize negative zero
    // too because the cube compares the shader inputs byte for byte.
    let phase = repeats.rem_euclid(1.0) as f32;
    if phase > 0.0 && phase < 1.0 { phase } else { 0.0 }
}

/// Whether `uniforms` draw the cirrus on a tier with `settings`: it has a share, and the tier draws it.
fn cirrus_drawn(uniforms: &SkyUniforms, settings: SkySettings) -> bool {
    settings.cirrus && uniforms.cloud_shade[3] > 0.0
}

impl SkyUniforms {
    /// What of the block the cube's faces read (M6 line 51, [`CubeInputs`]): all of it but the discs, the night
    /// sky and the optics, which its variants are built without (`Builder::pipeline`), so a twinkle, the hour's
    /// turn of the stars or an aurora's drift redraws no face.
    fn cube_share(&self) -> Self {
        let none = [0.0; 4];
        Self {
            // Glows read the directions, while the main pass alone reads the disc radii.
            sun: [self.sun[0], self.sun[1], self.sun[2], 0.0],
            moon: [self.moon[0], self.moon[1], self.moon[2], 0.0],
            sun_disc: none,
            moon_disc: none,
            moon_right: none,
            moon_up: none,
            celestial: [none; 3],
            stars: none,
            nebula_clouds: none,
            nebula_wisps: none,
            nebula_accents: none,
            rainbow: none,
            halo: none,
            halo_color: none,
            aurora: none,
            moon_phase: none,
            ..*self
        }
    }

    /// The block for `packet`'s sky drawn with `params` (a sky material's block), its storm's
    /// ([`storm::uniforms`]) and its optics' ([`optics::apply`]) included: the same on every tier, whose
    /// differences are the pipelines' constants (M6 Z3, pillar 15).
    pub(crate) fn new(packet: &FramePacket, params: &SkyParams) -> Self {
        let layers = &packet.sky_layers;
        let toward = |light: &DirectionalLight| (-light.direction).try_normalize().unwrap_or(Vec3::Y);
        let (sun, moon) = (toward(&packet.celestial.sun), toward(&packet.celestial.moon));
        let disc = |body: &crate::SkyDisc, size: f32, softness: f32| {
            let radiance = body.color.max(Vec3::ZERO) * body.intensity.max(0.0);
            // A disc without light, or one that isn't finite, draws nothing: radius 0 skips it.
            let radiance = if radiance.is_finite() { radiance } else { Vec3::ZERO };
            let radius = if radiance == Vec3::ZERO { 0.0 } else { size * 0.5 };
            (radiance.extend(size * softness).to_array(), radius)
        };
        let glow = |body: &crate::SkyDisc| {
            let radius = if body.glow_radius.is_finite() { body.glow_radius.max(0.0) } else { 0.0 };
            let color = body.glow.max(Vec3::ZERO);
            let color = if color.is_finite() && radius > 0.0 { color } else { Vec3::ZERO };
            color.extend(radius).to_array()
        };
        let shape = |body: Vec3, glow: &[f32; 4]| {
            let stretch =
                GLOW_HORIZON_STRETCH + (1.0 - GLOW_HORIZON_STRETCH) * (body.y * 4.0).clamp(0.0, 1.0);
            [if glow[3] > 0.0 { glow[3].recip() } else { 0.0 }, stretch * stretch - 1.0]
        };
        let [sun_size, sun_softness, moon_size, moon_softness] = params.discs;
        let (sun_disc, sun_radius) = disc(&layers.sun, sun_size, sun_softness);
        let (moon_disc, moon_radius) = disc(&layers.moon, moon_size, moon_softness);
        // The moon's face stands upright: up toward the zenith, or along −Z at the zenith itself.
        let moon_up = (Vec3::Y - moon * moon.y).try_normalize().unwrap_or(Vec3::NEG_Z);
        let moon_right = moon.cross(moon_up);
        let celestial = Mat3::from_quat(packet.celestial.sphere.normalize()).transpose();
        let celestial = if celestial.is_finite() { celestial } else { Mat3::IDENTITY };
        let bound = |slot: usize| params.modes[0] & (1 << slot) != 0;
        let seconds = packet.time_seconds;
        let clouds = &layers.clouds;
        let coverage = if bound(SkyMaterial::CLOUDS) { unit(clouds.coverage) } else { 0.0 };
        let cirrus = if bound(SkyMaterial::CIRRUS) { unit(clouds.cirrus) } else { 0.0 };
        // A layer with no coverage stands still: its drift would redraw the cube's faces for nothing drawn.
        let card_speed = if coverage > 0.0 { params.clouds[2] } else { 0.0 };
        let [cirrus_x, cirrus_z] = if cirrus > 0.0 { [params.cirrus[2], params.cirrus[3]] } else { [0.0; 2] };
        let color = |rgb: Vec3, w: f32| {
            let rgb = rgb.max(Vec3::ZERO);
            (if rgb.is_finite() { rgb } else { Vec3::ZERO }).extend(w).to_array()
        };
        let stars = if layers.stars.is_finite() { layers.stars.max(0.0) } else { 0.0 };
        let nebula = if bound(SkyMaterial::NEBULA) { layers.nebula } else { crate::Nebula::default() };
        let (sun_glow, moon_glow) = (glow(&layers.sun), glow(&layers.moon));
        let ([sun_inverse, sun_stretch], [moon_inverse, moon_stretch]) =
            (shape(sun, &sun_glow), shape(moon, &moon_glow));
        let mut uniforms = Self {
            sun: sun.extend(sun_radius).to_array(),
            sun_disc,
            sun_glow,
            moon: moon.extend(moon_radius).to_array(),
            moon_disc,
            moon_glow,
            moon_right: moon_right.extend(0.0).to_array(),
            moon_up: moon_up.extend(0.0).to_array(),
            celestial: [
                celestial.x_axis.extend(0.0).to_array(),
                celestial.y_axis.extend(0.0).to_array(),
                celestial.z_axis.extend(0.0).to_array(),
            ],
            stars: [stars, unit(params.stars[0]), 0.0, 0.0],
            cloud_lit: color(clouds.lit, coverage),
            cloud_shade: color(clouds.shade, cirrus),
            cloud_rim: color(clouds.rim, 0.0),
            clouds: [band_repeats(params.clouds[0]), params.clouds[1], drift(card_speed, seconds), 0.0],
            cirrus: [
                params.cirrus[0],
                params.cirrus[1],
                // Read that far back along its scroll, so its wisps go the way the scroll points, as the
                // storm's deck goes the way its wind blows.
                drift(-cirrus_x, seconds),
                drift(-cirrus_z, seconds),
            ],
            modes: [params.modes[0], identity_swizzles(&params.swizzles), 0, 0],
            swizzles: params.swizzles,
            glow_shape: [sun_inverse, sun_stretch, moon_inverse, moon_stretch],
            nebula_clouds: color(nebula.clouds, 0.0),
            nebula_wisps: color(nebula.wisps, 0.0),
            nebula_accents: color(nebula.accents, 0.0),
            ..storm::uniforms(&packet.storm)
        };
        optics::apply(&mut uniforms, packet);
        uniforms
    }
}

#[cfg(test)]
mod gpu_tests;

/// The storm deck's noise anchored to the world (M6 V12 r2): its drift `drift` (tiles) plus where a camera at
/// `camera` stands over the noise, folded in f64 so a far camera keeps its fraction. The sky paints its deck
/// about the camera, so this lays the painted noise where the cloud shadows cast it.
pub(crate) fn anchored(drift: [f32; 2], camera: Vec3) -> [f32; 2] {
    let tiles = f64::from(storm::TILES_PER_METRE);
    let fold = |drift: f32, metres: f32| {
        let place = (f64::from(drift) + f64::from(metres) * tiles).rem_euclid(storm::DRIFT_WRAP);
        place as f32 % storm::DRIFT_WRAP as f32
    };
    [fold(drift[0], camera.x), fold(drift[1], camera.z)]
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;

    use glam::{Quat, Vec2};

    use super::*;
    use crate::{CloudLight, SkyDisc, SkyLayers};

    fn params(material: &SkyMaterial) -> SkyParams {
        material.gpu_params(&[Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()])
    }

    #[test]
    fn the_default_packet_draws_the_gradient_alone() {
        let uniforms = SkyUniforms::new(&FramePacket::default(), &params(&SkyMaterial::default()));
        assert_eq!(uniforms.sun_disc[..3], [0.0; 3]);
        assert_eq!(uniforms.moon_disc[..3], [0.0; 3]);
        assert_eq!((uniforms.sun[3], uniforms.moon[3]), (0.0, 0.0), "dark discs are skipped");
        assert_eq!((uniforms.sun_glow[3], uniforms.moon_glow[3]), (0.0, 0.0));
        assert_eq!(uniforms.stars[0], 0.0);
        assert_eq!((uniforms.cloud_lit[3], uniforms.cloud_shade[3]), (0.0, 0.0));
    }

    /// Z3 2a (pillar 15): a tier's difference is a pipeline constant, never a uniform: a frame with the cirrus,
    /// a storm's deck and cells and an aurora packs one block, whatever the tier, with no tier's lane in it; each
    /// tier's cirrus, cells, detail and bands are its pipelines' constants, and its cirrus picks its variants.
    #[test]
    fn every_tier_packs_the_same_uniforms() {
        let mut material = SkyMaterial::default();
        let map = Some(sapphire_assets::AssetId::from_text("00000000-0000-0000-0000-000000000001"));
        material.clouds.map = map;
        material.cirrus.map = map;
        let cell = crate::StormCell { azimuth: 1.0, half_width: 0.1, height: 0.1, glow: 0.5 };
        let packet = FramePacket {
            sky_layers: SkyLayers {
                clouds: CloudLight { coverage: 0.5, cirrus: 0.8, ..CloudLight::default() },
                ..SkyLayers::default()
            },
            storm: crate::StormSky {
                deck: crate::StormDeck { cover: 0.7, base: 600.0, darkness: 0.5, drift: 1.0 },
                cells: [cell; 4],
                ..crate::StormSky::default()
            },
            sky_optics: crate::SkyOptics { aurora: 0.7, ..crate::SkyOptics::default() },
            ..FramePacket::default()
        };
        let uniforms = SkyUniforms::new(&packet, &params(&material));
        assert!(uniforms.cloud_shade[3] > 0.0 && uniforms.storm[0] > 0.0 && uniforms.aurora[0] > 0.0);
        assert_eq!((uniforms.storm[3], uniforms.storm_drift[3], uniforms.aurora[3]), (0.0, 0.0, 0.0));
        let switch = |on: bool| if on { 1.0 } else { 0.0 };
        for tier in crate::quality::TierTable::shipped().tiers() {
            let sky = tier.render_settings().sky;
            let expected = [
                (CIRRUS_CONSTANT, switch(sky.cirrus)),
                (STORM_CELLS_CONSTANT, f64::from(sky.storm_cells)),
                (STORM_DETAIL_CONSTANT, switch(sky.storm_detail)),
                (AURORA_BANDS_CONSTANT, f64::from(sky.aurora_bands)),
                (DECK_SKIP_CONSTANT, 1.0),
            ];
            assert_eq!(tier_constants(sky), expected, "{:?}", tier.id);
            let layers = Layers::of(&uniforms, Features::default(), sky);
            assert_eq!(layers.clouds, sky.cirrus || uniforms.cloud_lit[3] > 0.0, "{:?}", tier.id);
        }
    }

    #[test]
    fn clouds_need_their_maps_and_the_tier() {
        let clouds = CloudLight { coverage: 0.7, cirrus: 2.0, ..CloudLight::default() };
        let mut packet = FramePacket {
            sky_layers: SkyLayers { clouds, ..SkyLayers::default() },
            ..FramePacket::default()
        };
        let bare = SkyUniforms::new(&packet, &params(&SkyMaterial::default()));
        assert_eq!((bare.cloud_lit[3], bare.cloud_shade[3]), (0.0, 0.0), "no maps, no clouds");
        let mut material = SkyMaterial::default();
        let map = Some(sapphire_assets::AssetId::from_text("00000000-0000-0000-0000-000000000001"));
        material.clouds.map = map;
        material.cirrus.map = map;
        let drawn = SkyUniforms::new(&packet, &params(&material));
        assert_eq!((drawn.cloud_lit[3], drawn.cloud_shade[3]), (0.7, 1.0), "coverage is clamped to 1");
        let low = SkySettings { cirrus: false, ..SkySettings::default() };
        assert!(
            cirrus_drawn(&drawn, SkySettings::default()) && !cirrus_drawn(&drawn, low),
            "the tier's cirrus"
        );
        packet.sky_layers.clouds.coverage = f32::NAN;
        assert_eq!(SkyUniforms::new(&packet, &params(&material)).cloud_lit[3], 0.0, "NaN is no cover");
    }

    /// `cirrus_layer` (sky.wgsl) reads the map at `dir.xz / lift * scale + cirrus.zw`, so a wisp stands where that is
    /// its place on the map. It drifts the way its scroll points, as the storm's deck goes the way its wind blows.
    #[test]
    fn the_cirrus_drifts_the_way_its_scroll_points() {
        let mut material = SkyMaterial::default();
        material.cirrus.map =
            Some(sapphire_assets::AssetId::from_text("00000000-0000-0000-0000-000000000001"));
        material.cirrus.scroll = [0.004, -0.0015];
        let params = params(&material);
        let clouds = CloudLight { cirrus: 0.8, ..CloudLight::default() };
        let read = |time_seconds: f64| {
            let packet = FramePacket {
                time_seconds,
                sky_layers: SkyLayers { clouds, ..SkyLayers::default() },
                ..FramePacket::default()
            };
            let [_, _, x, z] = SkyUniforms::new(&packet, &params).cirrus;
            Vec2::new(x, z)
        };
        // How far a wisp has gone from one time to the other, in repeats: the other way from the map's reading.
        let gone = read(10.0) - read(20.0);
        let gone = gone - gone.round();
        assert!((gone - Vec2::new(0.04, -0.015)).length() < 1e-6, "{gone}");
        let (mut deck, wind) = (DeckDrift::default(), Vec2::new(12.0, -4.5));
        let start = Vec2::from(deck.advance(10.0, wind, true));
        let blown = start - Vec2::from(deck.advance(11.0, wind, true));
        assert!((blown - blown.round()).dot(gone) > 0.0, "with a wind blowing that way: {blown}");
    }

    #[test]
    fn identity_swizzles_are_marked_for_the_shader() {
        use sapphire_assets::texture::Component;
        let ra01 = Swizzle([Component::R, Component::A, Component::Zero, Component::One]);
        let mut swizzles = [Swizzle::IDENTITY; SkyMaterial::TEXTURE_SLOTS.len()];
        swizzles[SkyMaterial::CIRRUS] = ra01;
        let mut material = SkyMaterial::default();
        material.cirrus.map =
            Some(sapphire_assets::AssetId::from_text("00000000-0000-0000-0000-000000000002"));
        let block = material.gpu_params(&swizzles);
        assert_eq!(
            identity_swizzles(&block.swizzles),
            0b101111,
            "every slot but the cirrus' two-channel map"
        );
    }

    #[test]
    fn each_layer_set_has_its_variant() {
        let plain = Features::default();
        let indices: Vec<usize> = Layers::drawable(plain, false, false).map(Layers::index).collect();
        assert_eq!(indices, [0, 1, 2, 3], "the plainest sky's four variants, as before the nebula");
        let cube: Vec<usize> = Layers::drawable(plain, false, false).map(Layers::cube_index).collect();
        assert_eq!(cube, [0, 0, 1, 1], "and the cube's two");
        let mut uniforms = SkyUniforms::new(&FramePacket::default(), &params(&SkyMaterial::default()));
        let layers = |stars, clouds| Layers { stars, clouds, ..Layers::default() };
        assert_eq!(
            Layers::of(&uniforms, plain, SkySettings::default()),
            Layers::default(),
            "the gradient alone"
        );
        uniforms.cloud_shade[3] = 0.4;
        assert_eq!(
            Layers::of(&uniforms, plain, SkySettings::default()),
            layers(false, true),
            "cirrus alone draws clouds"
        );
        uniforms.stars[0] = 0.1;
        assert_eq!(Layers::of(&uniforms, plain, SkySettings::default()), layers(true, true));
        // A material with a nebula and lit clouds: lit clouds whenever clouds draw, and the
        // nebula, which brings the night sky's variant, while it has a color.
        let both = Features { nebula: true, lit_clouds: true };
        let lit = Layers::of(&uniforms, both, SkySettings::default());
        let only = Layers { stars: true, clouds: true, lit_clouds: true, ..Layers::default() };
        assert_eq!(lit, only);
        uniforms.stars[0] = 0.0;
        uniforms.nebula_wisps = [0.0, 0.2, 0.3, 0.0];
        let nebula = Layers::of(&uniforms, both, SkySettings::default());
        assert_eq!(nebula, Layers { nebula: true, ..only });
        // Its frames draw only variants built for it: five more than the plainest sky's six.
        let drawable: Vec<Layers> = Layers::drawable(both, false, false).collect();
        assert!(drawable.contains(&lit) && drawable.contains(&nebula));
        let main =
            |features| Layers::drawable(features, false, false).map(Layers::index).collect::<BTreeSet<_>>();
        let cube = |features| {
            Layers::drawable(features, false, false).map(Layers::cube_index).collect::<BTreeSet<_>>()
        };
        assert_eq!(main(both).union(&main(plain)).count() + cube(both).union(&cube(plain)).count(), 6 + 5);
        assert!(main(both).iter().all(|&index| index < Layers::VARIANTS));
        // The storm (M6 Y4): each of them again, the plainest sky's six and the richest's eleven, only once
        // it's ready; a deck's cover picks it.
        let count = |ready: u8| {
            let layers = Layers::ready(ready);
            let main: BTreeSet<usize> = layers.iter().map(|layers| layers.index()).collect();
            let cube: BTreeSet<usize> = layers.iter().map(|layers| layers.cube_index()).collect();
            assert!(main.iter().all(|&index| index < Layers::VARIANTS));
            assert!(cube.iter().all(|&index| index < Layers::CUBE_VARIANTS));
            main.len() + cube.len()
        };
        assert_eq!(count(plain.bit()), 6);
        assert_eq!(count(plain.bit() | STORM_READY), 12);
        assert_eq!(count(plain.bit() | both.bit() | STORM_READY), 22);
        uniforms.storm[0] = 0.5;
        assert!(Layers::of(&uniforms, both, SkySettings::default()).storm);
        // The optics (M6 V11): each main-pass variant again, the cube drawing none: four more for the plainest
        // sky, with the storm's eight more; any optic picks them.
        assert_eq!(count(plain.bit() | OPTICS_READY), 10);
        assert_eq!(count(plain.bit() | STORM_READY | OPTICS_READY), 20);
        assert!(!Layers::of(&uniforms, both, SkySettings::default()).optics);
        for lane in [
            &mut uniforms.rainbow[3],
            &mut uniforms.halo[3],
            &mut uniforms.aurora[0],
            &mut uniforms.moon_phase[3],
        ] {
            *lane = 1.0;
        }
        assert!(Layers::of(&uniforms, both, SkySettings::default()).optics);
    }

    #[test]
    fn a_nebula_and_lit_clouds_need_their_material() {
        let mut packet = FramePacket::default();
        packet.sky_layers.nebula.clouds = Vec3::new(0.1, 0.3, 0.4);
        packet.sky_layers.nebula.accents = Vec3::new(f32::NAN, 1.0, -2.0);
        let mut material = SkyMaterial::default();
        let bare = SkyUniforms::new(&packet, &params(&material));
        assert_eq!(bare.nebula_clouds, [0.0; 4], "no map, no nebula");
        assert_eq!(Features::of(&params(&material)), Features::default());
        let map = Some(sapphire_assets::AssetId::from_text("00000000-0000-0000-0000-000000000003"));
        material.stars.nebula = map;
        material.clouds.shading = sapphire_assets::material::CloudShading::Lit;
        assert_eq!(
            Features::of(&params(&material)),
            Features { nebula: true, lit_clouds: false },
            "lit clouds need their map"
        );
        material.clouds.map = map;
        assert_eq!(Features::of(&params(&material)), Features { nebula: true, lit_clouds: true });
        let drawn = SkyUniforms::new(&packet, &params(&material));
        assert_eq!(drawn.nebula_clouds, [0.1, 0.3, 0.4, 0.0]);
        assert_eq!(
            drawn.nebula_accents,
            [0.0, 1.0, 0.0, 0.0],
            "colors that aren't finite or positive are black"
        );
    }

    #[test]
    fn the_band_repeats_a_whole_number_of_times() {
        assert_eq!(band_repeats(1.0), 1.0);
        assert_eq!(band_repeats(2.4), 2.0);
        assert_eq!(band_repeats(0.2), 1.0, "at least once around");
    }

    #[test]
    fn drift_wraps_in_f64_and_never_jumps() {
        // An hour and a half of drift at 0.002 repeats a second, past where f32 time would round.
        let speed = 0.002;
        let at = |seconds: f64| drift(speed, seconds);
        assert_eq!(at(0.0), 0.0);
        assert!((at(250.0) - 0.5).abs() < 1e-6);
        let step = 1.0 / 60.0;
        let late = 5.0e6;
        let moved = (at(late + step) - at(late)).rem_euclid(1.0);
        assert!((moved - speed * step as f32).abs() < 1e-6, "a frame's drift late in a session: {moved}");
        assert_eq!(drift(speed, f64::NAN), 0.0);
        assert_eq!(drift(1.0, 1.0 - 1e-9).to_bits(), drift(1.0, 1.0).to_bits());
        assert_eq!(drift(-1.0, 1.0).to_bits(), 0.0_f32.to_bits());
        assert!((drift(-speed, 250.0) - 0.5).abs() < 1e-6, "negative speeds drift the other way");
    }

    #[test]
    fn discs_and_the_celestial_sphere_come_from_the_packet() {
        let mut packet = FramePacket::default();
        packet.celestial.sun.direction = Vec3::new(0.0, -1.0, -1.0);
        packet.celestial.moon.direction = Vec3::new(1.0, -0.2, 0.0);
        packet.celestial.sphere = Quat::from_rotation_y(0.5);
        packet.sky_layers.sun =
            SkyDisc { color: Vec3::ONE, intensity: 20.0, glow: Vec3::splat(0.5), glow_radius: 0.4 };
        let material = SkyMaterial::default();
        let uniforms = SkyUniforms::new(&packet, &params(&material));
        let sun = Vec3::from_slice(&uniforms.sun[..3]);
        assert!(sun.abs_diff_eq(Vec3::new(0.0, 1.0, 1.0).normalize(), 1e-6), "toward the sun");
        assert!((uniforms.sun[3] - material.sun.size.to_radians() * 0.5).abs() < 1e-7, "the disc's radius");
        assert_eq!(uniforms.sun_disc[..3], [20.0; 3]);
        assert_eq!(uniforms.sun_glow, [0.5, 0.5, 0.5, 0.4]);
        // 45° up, the sun's glow is round: its inverse radius, and no stretch.
        assert_eq!(uniforms.glow_shape[..2], [2.5, 0.0]);
        // The moon's face axes are perpendicular to it, up toward the zenith.
        let (moon, right, up) = (
            Vec3::from_slice(&uniforms.moon[..3]),
            Vec3::from_slice(&uniforms.moon_right[..3]),
            Vec3::from_slice(&uniforms.moon_up[..3]),
        );
        assert!(moon.dot(right).abs() < 1e-6 && moon.dot(up).abs() < 1e-6 && up.y > 0.0);
        assert!(right.cross(up).dot(moon) < 0.0, "seen from inside the sphere, right × up faces the viewer");
        // World to celestial undoes the sphere's turn.
        let celestial =
            Mat3::from_cols_array_2d(&uniforms.celestial.map(|column| [column[0], column[1], column[2]]));
        let star = Vec3::new(0.3, 0.5, 0.8).normalize();
        assert!((celestial * (packet.celestial.sphere * star)).abs_diff_eq(star, 1e-6));
    }

    #[test]
    fn display_only_layers_do_not_mark_a_drifting_cube_as_turning() {
        let packet = FramePacket::default();
        let mut sky = SkyUniforms::zeroed();
        let material = MaterialHandle::from_raw(0);
        let mut turn = FaceTurn::default();
        turn.follow(SkyLook::new(&packet, &sky, material), 0..6, true);
        sky.cloud_lit[3] = 0.01;
        turn.follow(SkyLook::new(&packet, &sky, material), 0..1, false);
        let drifting = sky.cube_share();
        sky.rainbow[3] = 1.0;
        sky.halo[3] = 1.0;
        sky.aurora[0] = 1.0;
        sky.stars[0] = 1.0;
        sky.sun[3] = 0.1;
        sky.moon[3] = 0.2;
        assert_eq!(bytemuck::bytes_of(&sky.cube_share()), bytemuck::bytes_of(&drifting));
        turn.follow(SkyLook::new(&packet, &sky, material), 1..2, false);
        assert_eq!(turn.old, 0);
        sky.cloud_lit[3] = 1.0;
        turn.follow(SkyLook::new(&packet, &sky, material), 2..3, false);
        assert_eq!(turn.old, 0b11_1011);
    }

    /// The cube's faces are old from the frame its sky jumps until each is drawn again (M6 Z3): a trip's other sky, a
    /// light or a layer that jumps, another material; never for a sky that moves slowly or comes back the same.
    #[test]
    fn a_jump_of_the_sky_leaves_the_cubes_faces_old_until_theyre_drawn() {
        let packet = FramePacket::default();
        let look = SkyLook::new(&packet, &SkyUniforms::zeroed(), MaterialHandle::from_raw(0));
        let mut turn = FaceTurn::default();
        turn.follow(look, 0..6, true);
        assert_eq!(turn.old, 0, "the first frame fills the cube");
        turn.follow(look, 0..1, false);
        assert_eq!(turn.old, 0, "the same sky");
        // An hour that turns the whole sky over, a hundredth a frame.
        let mut slow = look;
        for _ in 0..200 {
            slow.gradient[0] += Vec3::splat(0.01 * slow.gradient[1].max_element());
            slow.layers[0] += 0.01;
            turn.follow(slow, 0..0, false);
            assert_eq!(turn.old, 0, "a slow change jumps nowhere");
        }
        let jumps: [fn(&mut SkyLook); 5] = [
            |look| look.gradient[1] *= 0.5,
            |look| look.over[0] = look.gradient[1],
            |look| look.toward[0] = -look.toward[0],
            |look| look.layers[3] = 0.6,
            |look| look.material = MaterialHandle::from_raw(1),
        ];
        for (case, jump) in jumps.iter().enumerate() {
            let mut turn = FaceTurn::default();
            turn.follow(look, 0..6, true);
            let mut other = look;
            jump(&mut other);
            turn.follow(other, 2..3, false);
            assert_eq!(turn.old, 0b11_1011, "{case}: every face but the one this frame draws");
            for face in [3, 4, 5, 0] {
                turn.follow(other, face..face + 1, false);
                assert_ne!(turn.old, 0, "{case}");
            }
            turn.follow(other, 1..2, true);
            assert_eq!(turn.old, 0, "{case}: each is drawn again");
            // A jump of what the cube doesn't draw (M6 line 51: the stars, the optics) leaves it caught up, every
            // face as it was.
            let mut turn = FaceTurn::default();
            turn.follow(look, 0..6, true);
            turn.follow(other, 0..0, true);
            assert_eq!(turn.old, 0, "{case}: nothing to draw again");
        }
    }

    #[test]
    fn lost_frames_give_their_faces_back() {
        let mut schedule = FaceSchedule::new(2);
        let before = schedule;
        assert_eq!(schedule.faces_due(true), 0..6);
        schedule.restore(before);
        assert_eq!(schedule, FaceSchedule::new(2), "the first fill is due again");
        assert_eq!(schedule.faces_due(true), 0..6);
        assert_eq!(schedule.faces_due(true), 0..0);
        let before = schedule;
        assert_eq!(schedule.faces_due(true), 0..1);
        schedule.restore(before);
        assert_eq!(schedule.faces_due(false), 0..1, "the same face is due again");
        // New shaders between the lost frame and the next: every face is due.
        let before = schedule;
        assert_eq!(schedule.faces_due(true), 0..0);
        schedule = FaceSchedule::new(2);
        schedule.restore(before);
        assert_eq!(schedule.faces_due(false), 0..6);
        // A change only the lost frame saw: nothing came of it (`Sky::frame_lost` compares the next with the last that
        // ran).
        let before = schedule;
        assert_eq!(schedule.faces_due(true), 0..0);
        schedule.restore(before);
        assert!(schedule.caught_up(), "nothing came of it");
    }

    #[test]
    fn cube_faces_match_webgpu_cube_lookups() {
        // The direction through each face's center and its top-left corner, as a lookup reads
        // them (the WebGPU / Vulkan cube-map selection rules).
        let expected = [
            (Vec3::X, Vec3::new(1.0, 1.0, 1.0)),
            (Vec3::NEG_X, Vec3::new(-1.0, 1.0, -1.0)),
            (Vec3::Y, Vec3::new(-1.0, 1.0, -1.0)),
            (Vec3::NEG_Y, Vec3::new(-1.0, -1.0, 1.0)),
            (Vec3::Z, Vec3::new(-1.0, 1.0, 1.0)),
            (Vec3::NEG_Z, Vec3::new(1.0, 1.0, -1.0)),
        ];
        for (face, (center, corner)) in expected.into_iter().enumerate() {
            let camera = cube_face_camera(face);
            let world_from_clip = (camera.proj * camera.view).inverse();
            let through = |x: f32, y: f32| {
                let near = world_from_clip * glam::Vec4::new(x, y, 1.0, 1.0);
                (near.truncate() / near.w).normalize()
            };
            assert!(through(0.0, 0.0).abs_diff_eq(center, 1e-5), "face {face} center");
            assert!(through(-1.0, 1.0).abs_diff_eq(corner.normalize(), 1e-5), "face {face} top left");
        }
    }

    #[test]
    fn faces_update_in_turn_after_a_full_first_frame() {
        let faces = |interval: u32, frames: usize| {
            let mut schedule = FaceSchedule::new(interval);
            (0..frames).map(|_| schedule.faces_due(true)).collect::<Vec<_>>()
        };
        assert_eq!(faces(1, 9), [0..6, 0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 0..1, 1..2]);
        assert_eq!(faces(2, 6), [0..6, 0..0, 0..1, 0..0, 1..2, 0..0]);
    }

    /// M6 line 51: a still sky draws no face once the cube has caught up; a change makes all six due in turn, from
    /// the next one while some are due and from +X once none is, so a cube that has caught up turns alike after it.
    #[test]
    fn faces_are_drawn_only_while_what_they_show_changes() {
        fn run(schedule: &mut FaceSchedule, changes: &[bool]) -> Vec<Range<u32>> {
            changes.iter().map(|&changed| schedule.faces_due(changed)).collect()
        }
        let mut schedule = FaceSchedule::new(1);
        assert_eq!(
            run(&mut schedule, &[true, false, false]),
            [0..6, 0..0, 0..0],
            "the fill, then a still sky"
        );
        // A change, then the sky stands still: every face once, in turn, then none.
        let turned = [0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 0..0, 0..0];
        assert_eq!(run(&mut schedule, &[true, false, false, false, false, false, false, false]), turned);
        // Two faces in, another change: all six due again, going on from the third.
        assert_eq!(run(&mut schedule, &[true, false, true]), [0..1, 1..2, 2..3]);
        assert_eq!(run(&mut schedule, &[false; 6]), [3..4, 4..5, 5..6, 0..1, 1..2, 0..0]);
        assert!(schedule.caught_up());
        // Caught up, a change starts again at +X, whichever face came last.
        assert_eq!(schedule.faces_due(true), 0..1);
        // Every other frame on a slower tier, the frames between counting only while a face is due.
        let mut schedule = FaceSchedule::new(2);
        let faces =
            [true, true, false, false, false, false, false, false, false, false, false, false, false, false]
                .map(|changed| schedule.faces_due(changed));
        let expected = [0..6, 0..0, 0..1, 0..0, 1..2, 0..0, 2..3, 0..0, 3..4, 0..0, 4..5, 0..0, 5..6, 0..0];
        assert_eq!(faces, expected);
        assert!(schedule.caught_up());
        assert_eq!([false, true, false].map(|changed| schedule.faces_due(changed)), [0..0, 0..0, 0..1]);
    }

    #[test]
    fn a_texture_rewritten_in_place_makes_every_face_due() {
        let mut schedule = FaceSchedule::new(1);
        assert_eq!([true, false].map(|changed| schedule.faces_due(changed)), [0..6, 0..0]);
        schedule.rewritten();
        let before = schedule;
        assert_eq!(schedule.faces_due(false), 0..1, "a change, though the inputs compare the same");
        // A lost frame gives it back.
        schedule.restore(before);
        let faces: Vec<_> = (0..7).map(|_| schedule.faces_due(false)).collect();
        assert_eq!(faces, [0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 0..0]);
    }

    #[test]
    fn a_texture_rewritten_under_a_lost_frame_redraws_what_the_last_frame_run_drew() {
        // Materials by index, as `Sky::texture_rewritten` tells them: 1 and 2.
        let mut history = CubeHistory::new(1);
        assert_eq!([1, 1].map(|material| history.record(material)), [0..6, 0..0], "frame N-1 draws from 1");
        assert_eq!(history.record(2), 0..1, "frame N records 2");
        history.rewritten(|&material| material == 1);
        history.frame_lost();
        let faces: Vec<_> = (0..7).map(|_| history.record(1)).collect();
        assert_eq!(
            faces,
            [0..1, 1..2, 2..3, 3..4, 4..5, 5..6, 0..0],
            "1's new texture, though 1 compares the same"
        );
        // Had frame N run, 2's faces go on with no more due; nor does a rewrite of a material drawn from by neither.
        assert_eq!(history.record(2), 0..1);
        history.rewritten(|&material| material == 1);
        let faces: Vec<_> = (0..6).map(|_| history.record(2)).collect();
        assert_eq!(faces, [1..2, 2..3, 3..4, 4..5, 5..6, 0..0]);
        history.rewritten(|&material| material == 1);
        assert_eq!(history.record(2), 0..0);
    }

    #[test]
    fn the_first_frame_after_a_hold_draws_every_face_due() {
        let mut schedule = FaceSchedule::new(2);
        assert_eq!(
            [true, true, false, false].map(|changed| schedule.faces_due(changed)),
            [0..6, 0..0, 0..1, 0..0]
        );
        // Held with five faces due: the next frame draws them all, and the cube has caught up, as a renderer that
        // never held would leave it under the hold's still sky.
        schedule.held();
        assert_eq!(schedule.faces_due(false), 0..6);
        assert!(schedule.caught_up());
        assert_eq!([false, true, false].map(|changed| schedule.faces_due(changed)), [0..0, 0..0, 0..1]);
        // So does a sky that changed under the hold; held with nothing due and nothing changed, nothing is drawn.
        schedule.held();
        assert_eq!(schedule.faces_due(true), 0..6);
        schedule.held();
        assert_eq!(schedule.faces_due(false), 0..0);
        assert_eq!(schedule.faces_due(true), 0..0, "the hold is spent");
        // A lost frame gives back the hold it caught up for, and keeps one since.
        schedule.held();
        let before = schedule;
        assert_eq!(schedule.faces_due(false), 0..6);
        schedule.restore(before);
        assert_eq!(schedule.faces_due(false), 0..6);
        let before = FaceSchedule { held: false, ..before };
        schedule.held();
        schedule.restore(before);
        assert_eq!(schedule.faces_due(false), 0..6);
    }

    /// What the cube's variants read (M6 line 51): of the frame's uniforms only what `CubeFrame::of` copies, of the
    /// sky's only what `SkyUniforms::cube_share` keeps, of group 0 nothing else, and of the groups compared by
    /// identity no buffer, so no change the cube draws goes unseen by [`CubeInputs`]. It walks `vs_sky`, `fs_sky`
    /// and what they call as `Builder::pipeline` builds the cube's variants (no discs, stars, nebula or optics, no
    /// fog volumes or water; every other layer either way, so every variant), leaving out what those constants
    /// switch off; a read added where the cube sees it, of anything its inputs don't compare, fails here.
    #[test]
    fn the_cubes_variants_read_only_what_its_inputs_compare() {
        use std::collections::{BTreeMap, HashMap, HashSet};

        use sapphire_rhi::wgpu::naga::{self, Expression as E, Handle, Statement as S};

        use crate::fog::override_constant;
        use crate::shaders::{self, Program, ShaderSources};

        #[derive(Clone, Copy, PartialEq)]
        enum Value {
            Bool(bool),
            U32(u32),
        }
        // The constants every cube variant is built with: `Builder::pipeline`'s with `cube`, and the fog's left at
        // their defaults (`fog_volumes` joins only the main pipelines').
        let fixed: BTreeMap<&str, Option<Value>> = [
            (DISCS_CONSTANT, Some(Value::Bool(false))),
            (STARS_CONSTANT, Some(Value::Bool(false))),
            (NEBULA_CONSTANT, Some(Value::Bool(false))),
            (OPTICS_CONSTANT, Some(Value::Bool(false))),
            (override_constant::VOLUMES, None),
            (override_constant::VOLUME_FALLOFF, None),
            (override_constant::UNDER_WATER, None),
        ]
        .into();
        let module =
            shaders::validate(Program::Sky, &ShaderSources::compiled_in()).expect("the sky validates");
        let literal = |expression: &E| match *expression {
            E::Literal(naga::Literal::Bool(value)) => Some(Value::Bool(value)),
            E::Literal(naga::Literal::U32(value)) => Some(Value::U32(value)),
            _ => None,
        };
        let constant = |handle: Handle<naga::Override>| {
            let r#override = &module.overrides[handle];
            let value = *fixed.get(r#override.name.as_deref()?)?;
            value.or_else(|| literal(&module.global_expressions[r#override.init?]))
        };

        struct Walk<'m, F: Fn(Handle<naga::Override>) -> Option<Value>> {
            module: &'m naga::Module,
            constant: F,
            walked: HashSet<Handle<naga::Function>>,
            /// Globals read, with the member read (`None`: the whole of it).
            reads: Vec<(Handle<naga::GlobalVariable>, Option<u32>)>,
            /// The walked function's locals whose value is known where the walk is: WGSL's `&&` and `||` short-circuit
            /// through a local (naga's `logical`), so `SKY_OPTICS && …` lands in one.
            locals: HashMap<Handle<naga::LocalVariable>, Value>,
        }
        impl<F: Fn(Handle<naga::Override>) -> Option<Value>> Walk<'_, F> {
            fn known(&self, function: &naga::Function, handle: Handle<E>) -> Option<Value> {
                use naga::BinaryOperator as B;
                match function.expressions[handle] {
                    E::Literal(naga::Literal::Bool(value)) => Some(Value::Bool(value)),
                    E::Literal(naga::Literal::U32(value)) => Some(Value::U32(value)),
                    E::Override(handle) => (self.constant)(handle),
                    E::Load { pointer } => match function.expressions[pointer] {
                        E::LocalVariable(local) => self.locals.get(&local).copied(),
                        _ => None,
                    },
                    E::Unary { op: naga::UnaryOperator::LogicalNot, expr } => {
                        match self.known(function, expr)? {
                            Value::Bool(value) => Some(Value::Bool(!value)),
                            Value::U32(_) => None,
                        }
                    }
                    E::Binary { op, left, right } => {
                        let (left, right) = (self.known(function, left), self.known(function, right));
                        let bools = |value: Option<Value>| match value {
                            Some(Value::Bool(value)) => Some(value),
                            _ => None,
                        };
                        match (op, left, right) {
                            (B::LogicalAnd, _, _)
                                if bools(left) == Some(false) || bools(right) == Some(false) =>
                            {
                                Some(Value::Bool(false))
                            }
                            (B::LogicalOr, _, _)
                                if bools(left) == Some(true) || bools(right) == Some(true) =>
                            {
                                Some(Value::Bool(true))
                            }
                            (B::LogicalAnd | B::LogicalOr, Some(Value::Bool(a)), Some(Value::Bool(b))) => {
                                Some(Value::Bool(if op == B::LogicalAnd { a && b } else { a || b }))
                            }
                            (_, Some(Value::U32(a)), Some(Value::U32(b))) => Some(Value::Bool(match op {
                                B::Equal => a == b,
                                B::NotEqual => a != b,
                                B::Less => a < b,
                                B::LessEqual => a <= b,
                                B::Greater => a > b,
                                B::GreaterEqual => a >= b,
                                _ => return None,
                            })),
                            _ => None,
                        }
                    }
                    _ => None,
                }
            }

            /// What `handle` reads to give its value, leaving out what a known condition makes no part of it.
            fn expression(&mut self, function: &naga::Function, handle: Handle<E>) {
                use naga::BinaryOperator as B;
                let each = |walk: &mut Self, handles: &[Option<Handle<E>>]| {
                    for &handle in handles.iter().flatten() {
                        walk.expression(function, handle);
                    }
                };
                match function.expressions[handle] {
                    E::AccessIndex { base, index } => match function.expressions[base] {
                        E::GlobalVariable(global) => self.reads.push((global, Some(index))),
                        _ => each(self, &[Some(base)]),
                    },
                    E::GlobalVariable(global) => self.reads.push((global, None)),
                    E::Binary { op: op @ (B::LogicalAnd | B::LogicalOr), left, right } => {
                        let decides = Value::Bool(op == B::LogicalOr);
                        if self.known(function, left) == Some(decides) {
                            each(self, &[Some(left)]);
                        } else if self.known(function, right) == Some(decides) {
                            each(self, &[Some(right)]);
                        } else {
                            each(self, &[Some(left), Some(right)]);
                        }
                    }
                    E::Select { condition, accept, reject } => match self.known(function, condition) {
                        Some(Value::Bool(true)) => each(self, &[Some(accept)]),
                        Some(Value::Bool(false)) => each(self, &[Some(reject)]),
                        _ => each(self, &[Some(condition), Some(accept), Some(reject)]),
                    },
                    E::Compose { ref components, .. } => {
                        let components: Vec<_> = components.iter().copied().map(Some).collect();
                        each(self, &components);
                    }
                    E::Access { base, index } => each(self, &[Some(base), Some(index)]),
                    E::Splat { value: expr, .. }
                    | E::Swizzle { vector: expr, .. }
                    | E::Load { pointer: expr }
                    | E::Unary { expr, .. }
                    | E::Derivative { expr, .. }
                    | E::Relational { argument: expr, .. }
                    | E::As { expr, .. }
                    | E::ArrayLength(expr) => each(self, &[Some(expr)]),
                    E::Binary { left, right, .. } => each(self, &[Some(left), Some(right)]),
                    E::Math { arg, arg1, arg2, arg3, .. } => each(self, &[Some(arg), arg1, arg2, arg3]),
                    E::ImageSample {
                        image,
                        sampler,
                        coordinate,
                        array_index,
                        offset,
                        level,
                        depth_ref,
                        ..
                    } => {
                        let (a, b) = match level {
                            naga::SampleLevel::Exact(h) | naga::SampleLevel::Bias(h) => (Some(h), None),
                            naga::SampleLevel::Gradient { x, y } => (Some(x), Some(y)),
                            _ => (None, None),
                        };
                        let handles = [
                            Some(image),
                            Some(sampler),
                            Some(coordinate),
                            array_index,
                            offset,
                            depth_ref,
                            a,
                            b,
                        ];
                        each(self, &handles);
                    }
                    E::ImageLoad { image, coordinate, array_index, sample, level } => {
                        each(self, &[Some(image), Some(coordinate), array_index, sample, level]);
                    }
                    E::ImageQuery { image, query } => {
                        let level = match query {
                            naga::ImageQuery::Size { level } => level,
                            _ => None,
                        };
                        each(self, &[Some(image), level]);
                    }
                    _ => {}
                }
            }

            fn block(&mut self, function: &naga::Function, block: &naga::Block) {
                for statement in block.iter() {
                    match *statement {
                        S::Block(ref block) => self.block(function, block),
                        S::If { condition, ref accept, ref reject } => {
                            match self.known(function, condition) {
                                Some(Value::Bool(true)) => self.block(function, accept),
                                Some(Value::Bool(false)) => self.block(function, reject),
                                _ => {
                                    // Either way: a local stays known after only if both ways leave it the same.
                                    self.expression(function, condition);
                                    let before = self.locals.clone();
                                    self.block(function, accept);
                                    let accepted = std::mem::replace(&mut self.locals, before);
                                    self.block(function, reject);
                                    self.locals.retain(|local, value| accepted.get(local) == Some(value));
                                }
                            }
                        }
                        S::Switch { selector, ref cases } => {
                            self.expression(function, selector);
                            for case in cases {
                                self.block(function, &case.body);
                            }
                            self.locals.clear();
                        }
                        S::Loop { ref body, ref continuing, break_if } => {
                            self.locals.clear();
                            self.block(function, body);
                            self.block(function, continuing);
                            if let Some(condition) = break_if {
                                self.expression(function, condition);
                            }
                            self.locals.clear();
                        }
                        S::Return { value: Some(value) } => self.expression(function, value),
                        S::Store { pointer, value } => {
                            self.expression(function, pointer);
                            self.expression(function, value);
                            if let E::LocalVariable(local) = function.expressions[pointer] {
                                match self.known(function, value) {
                                    Some(known) => self.locals.insert(local, known),
                                    None => self.locals.remove(&local),
                                };
                            }
                        }
                        S::Call { function: callee, ref arguments, .. } => {
                            for &argument in arguments {
                                self.expression(function, argument);
                            }
                            if self.walked.insert(callee) {
                                let callee = &self.module.functions[callee];
                                let caller = std::mem::take(&mut self.locals);
                                self.block(callee, &callee.body);
                                self.locals = caller;
                            }
                        }
                        S::Emit(_) | S::Break | S::Continue | S::Return { value: None } | S::Kill => {}
                        ref other => {
                            panic!("the sky's shader uses a statement this walk can't read: {other:?}")
                        }
                    }
                }
            }
        }

        let mut walk = Walk {
            module: &module,
            constant,
            walked: HashSet::new(),
            reads: Vec::new(),
            locals: HashMap::new(),
        };
        for entry in &module.entry_points {
            walk.locals.clear();
            walk.block(&entry.function, &entry.function.body);
        }
        // A member covered is one whose bytes reach what the cube compares: written over, it changes it.
        let covers = |members: &[naga::StructMember],
                      member: u32,
                      compared: &dyn Fn(&[u8]) -> Vec<u8>,
                      size: usize| {
            let member = &members[member as usize];
            let bytes = module.types[member.ty].inner.size(module.to_ctx()) as usize;
            let mut written = vec![0u8; size];
            written[member.offset as usize..member.offset as usize + bytes].fill(0x3f);
            compared(&written) != compared(&vec![0u8; size])
        };
        let frame = |bytes: &[u8]| {
            bytemuck::bytes_of(&CubeFrame::of(bytemuck::from_bytes::<FrameUniforms>(bytes))).to_vec()
        };
        let sky = |bytes: &[u8]| {
            bytemuck::bytes_of(&bytemuck::from_bytes::<SkyUniforms>(bytes).cube_share()).to_vec()
        };
        /// What the cube compares of a uniform's bytes.
        type Compared<'c> = &'c dyn Fn(&[u8]) -> Vec<u8>;
        let mut members_read = BTreeMap::<String, Vec<String>>::new();
        for (global, member) in walk.reads {
            let variable = &module.global_variables[global];
            let name = variable.name.clone().unwrap_or_default();
            // A global with no binding is the shader's own (`var<private>`).
            let Some(binding) = variable.binding.as_ref() else { continue };
            // What tells the cube a binding changed: an allow-list, so a binding read that nothing tells fails.
            let (compared, size): (Compared<'_>, usize) = match (binding.group, binding.binding) {
                // The frame's uniforms: what `CubeFrame::of` copies.
                (0, 0) => (&frame, size_of::<FrameUniforms>()),
                // The face's view: its own, written once as the cube is made.
                (1, 0) => continue,
                // The sky's uniforms: what `SkyUniforms::cube_share` keeps.
                (2, 2) => (&sky, size_of::<SkyUniforms>()),
                // The storm's noise and its sampler: made once, with a new group 2, which `CubeInputs` compares.
                (2, 3 | 4) => continue,
                // The material's maps, sampler and payload: its group 3, compared, is made again when a map is raised
                // or lowered or the payload replaced, and a map written over in place says so
                // (`Sky::texture_rewritten`).
                (3, _) => continue,
                // Anything else, the frame's other bindings, a view's, the scene group's: nothing tells the cube.
                (group, binding) => panic!("the cube reads `{name}` (group {group}, binding {binding})"),
            };
            let naga::TypeInner::Struct { ref members, span } = module.types[variable.ty].inner else {
                panic!("`{name}` is a uniform struct");
            };
            assert_eq!(span as usize, size, "`{name}`'s size");
            let member = member.unwrap_or_else(|| panic!("the cube reads the whole of `{name}`"));
            let member_name = members[member as usize].name.clone().unwrap_or_default();
            assert!(
                covers(members, member, compared, span as usize),
                "the cube reads `{name}.{member_name}`, which `CubeInputs` doesn't compare"
            );
            members_read.entry(name).or_default().push(member_name);
        }
        // What the walk found, so it can't pass on reading nothing: the frame's gradient, key and fog, and the sky's
        // layers.
        let frame_read = members_read.values().flatten().collect::<BTreeSet<_>>();
        for member in
            ["sky_zenith", "sky_horizon", "sky_ground", "sun_direction", "fog", "cloud_lit", "storm"]
        {
            assert!(frame_read.contains(&member.to_owned()), "the walk found `{member}`: {members_read:?}");
        }
    }

    #[test]
    fn settings_are_checked() {
        assert_eq!(SkySettings::default().validate(), Ok(()));
        let bad_size = SkySettings { cube_size: 100, ..SkySettings::default() };
        assert_eq!(bad_size.validate().unwrap_err().0, "sky.cube_size");
        let bad_interval = SkySettings { cube_interval: 0, ..SkySettings::default() };
        assert_eq!(bad_interval.validate().unwrap_err().0, "sky.cube_interval");
    }
}
