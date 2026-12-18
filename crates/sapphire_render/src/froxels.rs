//! Froxel fog (M6 V14a, spec §5.12 "Fog"'s froxel fog): the air itself lit by the key light through the shadow
//! cascades and by the local lights, on the desktops, in zones that opt in, over the analytic fog.
//!
//! # What it adds
//!
//! The analytic fog (the [`fog`](crate::fog) module) knows no shadow and no local light: its key light's lobe
//! glows wherever the fog is, its in-scatter is the same every way, and a lamp lights the surfaces about it but not
//! the air. The reference games' nights and valleys light the air: a street lamp's light hangs around it, the sun's
//! rays cut through a forest's haze and stop at the shadows. This grid gives what the analytic fog can't, and adds
//! only that over it (m6-plan §4, V14a's first open item, the orchestrator's default):
//!
//! - **the key light's shadowed lobe:** inside the grid, the share of the analytic fog's forward lobe the cascades
//!   shadow is taken back out (negative light), so the lobe streams past the casters in shafts;
//! - **the sun share** ([`FroxelAir::sun_share`], a zone's): that share of the fog's in-scatter, which the analytic
//!   fog spreads evenly every way, the grid lights by the key light through the cascades with a Henyey–Greenstein
//!   phase ([`SUN_PHASE`]) and takes the even share back, so air in a caster's shadow darkens from every angle,
//!   seen from the side as well as into the light, and lit air brightens toward the key light and dims away from
//!   it (the phase's mean is the even share, so over every way the light is the analytic fog's);
//! - **the local lights' in-scatter:** each clustered light's radiance through its range window and spot cone,
//!   scattered alike every way by the medium's extinction ([`LOCAL_SCATTER`]), unshadowed;
//! - **darkness lifted by every lamp:** V3's darkness takes the key light's share where a dark volume is (as the
//!   analytic fog dims its lobe and colour), but not the local lights', so a lamp lights the dark around it, every
//!   clustered light, where the analytic fog lifts by the four [`FogLift`](crate::fog::FogLift)s alone.
//!
//! So **a frame with no shadow, no local light and no sun share composes to the analytic picture exactly**: each
//! term above is 0 there, and the composite adds 0. The analytic fog stays as every pass draws it; what draws after
//! the composite looks the grid up (see "Lookups"), and water stops it at its surface.
//!
//! # The grid
//!
//! [`GRID`]: 128 × 72 froxels across the main view and 64 deep to [`FAR`] (120 m), exponential in view depth
//! from [`START`] (1 m; the first slice reaches back to the eye), so a froxel keeps its proportions: about 8% deeper
//! than the one before, 0.08 m deep at 1 m and 9 m at 120 m. It follows the main view and its temporal AA jitter (a
//! sixteenth of a froxel at most); it isn't blended with last frame's grid, so it holds still under a still camera
//! and steps by a froxel's light as the camera moves (see "Can't yet"). Two `Rgba16Float` 3D textures, 4.5 MiB
//! each and 9 MiB in all ([`GRID_BYTES`], inside spec §3.4's "about 14 MiB"), made with the first frame that draws
//! it and kept for the renderer's life: what each froxel scatters, and what each column gathered.
//!
//! # The passes
//!
//! One compute pass, [`PASS`], after the shadow maps, two dispatches (`shaders/froxels.wgsl`):
//!
//! - **light**, at each froxel's centre: first the medium there (the analytic layers' extinction and in-scatter
//!   colour: the distance layers past their starts and under their ceiling, the height layer by its falloff; each
//!   of the frame's fog volumes' density at that point, as `fog_ray` integrates it; and the share darkness leaves
//!   unlit), then what it scatters toward the eye that the analytic fog doesn't hold (above): the key light's
//!   visibility read once from the cascades (`cascade_visibility_once`), the local lights from the main view's
//!   cluster lists, each windowed to nothing at its range (`light_window`) and a spot's cone edge widened by the
//!   froxel's spread as seen from its light, so a halo has no edge sharper than a froxel for the composite's
//!   trilinear lookup to draw as a step. The medium isn't kept: it is read nowhere else. **What a froxel skips
//!   (M6 V14c), each where its term is exactly 0:** a fog volume whose bounding sphere doesn't hold the froxel's
//!   centre; the cascades' read and the key light's phase where neither the lost lobe (no light toward the key
//!   light, or no lit medium) nor a sun share takes them, so in a zone with no sun share the froxels facing away
//!   from the key light read no shadow (and, since M6 V14d, those whose lost lobe is too small to move the stored
//!   light, `froxel_lobe_held`: at most 2^-26 of the local lights' light, or of 1 with none, so the subtraction or the
//!   16-bit store gives back what it would unshadowed: exact where the local light is rounded before the subtraction;
//!   within one 32-bit ulp (rarely one 16-bit step after the store) where a compiler fuses the local light's own
//!   multiply into it; byte-identical on Metal's 76 captures); and the froxel's size, which only widens a spot's cone,
//!   where its cluster lists no light;
//! - **integrate**, front to back down each column: `S (1 − e^(−σℓ)) / σ` a slice, dimmed by the transmittance
//!   before it, gathered and stored at each slice's far edge.
//!
//! **The medium is the grid's own copy.** `fog_ray` integrates the layers and volumes in closed form along a ray,
//! so there is no function of a point to share: `cs_froxel_light` re-derives the medium at a point. A later term of
//! the analytic fog (W4's under-water terms, line 43) doesn't reach the grid on its own: it must be added to
//! `froxel_medium` too.
//!
//! Then [`COMPOSITE_PASS`], one fullscreen triangle after temporal AA's resolve, before the effects, the rain and
//! the beams: each pixel adds what its column gathered in front of what lies behind it, read trilinearly: to its
//! surface's depth (the scene prepass's) inside the grid, and to the grid's far end for the sky and everything past
//! [`FAR`], since the light gathered in front of a surface is the same whatever lies behind it. So the value at the
//! far end carries on and there is no step there. Characters, where the character prepass says one is nearest, take
//! their share of it ([`Fog::characters`]), as `fogged_pixel` gives them.
//!
//! **Water stops it (M6 V14b).** The scene prepass doesn't draw water, so a pixel of a lake would take the air's
//! light down to the lake's bed. The composite's depth is the nearer of the prepass's and the water's rest depth
//! (W10's, which the renderer draws where it traces reflections: lakes and rivers make it trace), and, where the
//! frame draws a sea and the eye is above it, the distance down the pixel's ray to the sea's plane
//! (`GpuFroxels::with_sea`, from `Water::sea_drawn`). Water's own fragment takes nothing
//! from the grid: what lies below the surface is fogged by the water, not the air, and the light in the air in front
//! of the surface is what the composite adds.
//!
//! # Lookups
//!
//! What draws after the composite (the effects, the rain, the beams) draws over the light it added, which is the
//! light in front of what lies behind them. Light that adds to the frame (a spark, a glow, a beam) needs nothing:
//! the air's light in front of it is in the frame already, and its own is dimmed by the analytic fog's transmittance,
//! equal to the grid's medium's, the fog volumes' included (M6 V17: the draws after the resolve take them, where the
//! tier lets them). A quad that covers what's behind it hides its share of that light, the light in front of it too,
//! so it adds back what the grid gathered in front of its own depth, for the share it covers: `froxel_in_front` in `shaders/froxel_lookup.wgsl`, the composite's own read (trilinear, at the slice's far edge,
//! scaled down through the first slice) at any view depth. The effects' sprites and ribbons read it per vertex
//! (`vs_vfx_froxels`, the `vfx` module's "Over froxel fog's grid") and the rain and snow per pixel
//! (`fs_precipitation_froxels`, the `precipitation` module's docs), each through a pipeline of its own, on a layout
//! whose own group carries the gathered texture (`FroxelDraw::lookup`); the plain pipelines draw as they did, so a
//! frame without the grid draws byte-identically. They're built where the froxel pipelines are: a load that declares
//! froxels, or the first frame that lights the grid. The beams take the analytic transmittance already, which is the
//! grid's, so they're left as they are.
//!
//! # One glow a lamp
//!
//! A lamp with a light beam (M6 V10) keeps its beam, the authored cone, and the grid lights none of its air: the
//! lights whose beams the frame draws are marked as the lights are packed with the share of their light the beam
//! draws (`GpuLight::cone`'s w, by the beam's position, its light's), and the light pass lights the rest
//! ([`FroxelStats::left_to_beams`] counts those marked). A light without a beam, and one whose beam the frame
//! doesn't draw (out of view, past the tier's cap), gets the grid's whole halo, and a beam fading at the cap hands
//! its light to the halo as it fades, so trading the cap's last place cross-fades rather than blinks. Only a frame
//! that can light the grid marks them: elsewhere (the phones) no light record changes for a beam.
//!
//! # Where it runs
//!
//! On a tier with `volumetric_fog` (Desktop-High and Desktop-Low, [`RenderSettings::froxels`]) and temporal AA
//! (whose scene prepass gives the composite its depth), on a frame whose packet asks for it
//! ([`FramePacket::froxels`]: the zone opted in, or the sandbox's `--froxels on`), with fog and a main view. Its
//! three pipelines (two compute, the composite) are built only when a load declares them
//! ([`PipelineInventory::froxels`]: a zone that opts in, on a tier with it) or a frame first asks; a renderer
//! whose zones never opt in builds, holds and dispatches nothing, a frame that doesn't light it draws through the
//! graph as one without it, and the phones never do.
//!
//! # Counters (R9)
//!
//! [`FroxelStats`] in `RenderStats::froxels`: the froxels lit this frame (the grid's whole, or 0), the local lights
//! the light pass read the clusters' lists from, whether its passes ran, the pipelines built, and the grid's bytes,
//! which the memory ledger reads. Its GPU time is [`PASS`] and [`COMPOSITE_PASS`].
//!
//! # Can't yet
//!
//! - **No temporal reuse.** The grid isn't jittered in depth or blended with last frame's, so a shaft's edge is a
//!   froxel's step (a slice's at most, 8% of its depth) and moves in steps with the camera; a jittered, reprojected
//!   grid needs a third texture (4.5 MiB, 13.5 in all) and is the first follow-up.
//! - **The grid follows temporal AA's jitter, which nothing resolves:** the composite draws after the resolve, so
//!   the grid's sixteenth of a froxel shimmers on gradients. Building it from the unjittered view is the fix.
//! - **It draws after depth of field:** the composite follows the focus composite, so its light is never blurred
//!   and keeps sharp edges over an out-of-focus background. Drawing it on the display frame before the focus pass
//!   is the fix.
//! - **Local lights cast no shadow** in the air, and spot shadows' tiles aren't read.
//! - **A beamed lamp has no halo past its cone:** the grid leaves a lamp whose beam draws to the beam alone, so its
//!   light lifts no air outside the authored cone. Which lights are left goes by position (a beam stands at its
//!   light's): a beamless light at the very spot of a beamed one is left with it.
//! - **Characters' share is linear:** the gathered light is scaled by it, where `fogged_pixel` scales optical depth.
//! - **Water stops it only where reflections trace:** with screen-space reflections off (`--ssr off`) there's no
//!   rest depth, and a lake takes the air's light to its bed; the sea's plane stops it on every tier with the grid.
//! - **The effect meshes and the stateless particles don't look it up,** and a sprite's lookup is per vertex, so a
//!   large covering quad across a lamp's halo takes the halo's light at its corners only.
//! - **A fog volume's shadowed air on a tier that leaves the volumes out of the draws after the resolve** (none
//!   shipped, `FogVolumeSettings::after_resolve`): the grid takes back the volume's light where the cascades shadow
//!   it, which such a draw doesn't hold, so a covering quad's light plus the lookup is held at none.
//! - **The rest depth is point-sampled at the trace's size** (half per axis on Desktop-High, a quarter on
//!   Desktop-Low) and never resolved, so along water's far edge (against the far shore or the sky) the composite's
//!   depth can snap in 2×2 or 4×4 blocks that crawl with the jitter; small at the lake golden's distances, unlooked
//!   at 1080p. Taking the rest depth only within a few metres of the prepass's would end it.
//! - **Not under water:** a frame with [`FramePacket::underwater`](crate::FramePacket::underwater) (M6 W4) lights
//!   no grid and draws the analytic picture, since `froxel_medium` has no term for the water's fog that `fog_ray`
//!   puts in front of the air's. Taking that term into the medium would light the air above the surface seen from
//!   below.
//!
//! [`Fog::characters`]: crate::Fog::characters
//! [`RenderSettings::froxels`]: crate::RenderSettings::froxels
//! [`FramePacket::froxels`]: crate::FramePacket::froxels
//! [`PipelineInventory::froxels`]: crate::PipelineInventory::froxels

use std::num::NonZeroU64;
use std::sync::{Mutex, PoisonError};

use bytemuck::{Pod, Zeroable};
use sapphire_rhi::wgpu;

use crate::counts::PassCounts;
use crate::gpu_types::FrameUniforms;
use crate::graph::PassContext;
use crate::lights::GpuLight;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::shadows::{ShadowUniforms, Shadows};

/// The compute pass in the frame graph, for GPU timings.
pub const PASS: &str = "froxels";

/// The composite's pass after temporal AA's resolve, on a frame where it alone draws there; with the effects, the rain
/// or the beams it shares a pass named for them all (M6 Y5c,
/// [`after_resolve::shared_pass`](crate::after_resolve::shared_pass)).
pub const COMPOSITE_PASS: &str = "froxels composite";

/// The grid's froxels across the main view, down it and deep (`FROXELS_X`, `FROXELS_Y`, `FROXELS_Z` in
/// `froxels.wgsl`).
pub const GRID: [u32; 3] = [128, 72, 64];

/// Its froxels in all.
pub const FROXELS: u32 = GRID[0] * GRID[1] * GRID[2];

/// How deep the grid reaches, metres of view depth.
pub const FAR: f32 = 120.0;

/// Where its exponential slices start, metres: the first slice runs from the eye to about 1.08 m.
pub const START: f32 = 1.0;

/// The key light's phase in the grid, Henyey–Greenstein's asymmetry: 0.4, so a zone's sun share brightens lit air
/// about 3.9 times toward the key light and 0.3 times away from it, and its mean over every way is the even share
/// the analytic fog gives ([`sun_phase`]).
pub const SUN_PHASE: f32 = 0.4;

/// The share of a local light's radiance the medium scatters toward the eye per unit of extinction: 1, so air lit
/// by a lamp takes the lamp's light as the analytic fog's air takes the fog's.
pub const LOCAL_SCATTER: f32 = 1.0;

/// The grid's bytes: two `Rgba16Float` textures of [`FROXELS`].
pub const GRID_BYTES: u64 = 2 * FROXELS as u64 * 8;

/// The texture's format.
const FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;

/// The light dispatch's workgroup side (`FROXEL_GROUP`), and the integrate's (`FROXEL_COLUMNS`).
const GROUP: u32 = 4;
const COLUMNS: u32 = 8;

/// View depth, metres, at grid depth `t`: 0 [`START`], 1 [`FAR`] (`froxel_view_depth`).
pub fn view_depth(t: f32) -> f32 {
    START * ((FAR / START).ln() * t).exp()
}

/// The view depth slice `k`'s near edge lies at: 0 for the first, which reaches back to the eye
/// (`froxel_slice_edge`).
pub fn slice_edge(k: u32) -> f32 {
    if k == 0 { 0.0 } else { view_depth(k as f32 / GRID[2] as f32) }
}

/// What the grid takes besides the fog, a frame's (R4: the stage resolves it from the zone on stage): what
/// [`FramePacket::froxels`](crate::FramePacket::froxels) carries for a frame that asks.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct FroxelAir {
    /// The share of the fog's in-scatter the key light carries, 0 to 1 (a zone's, `ZoneFroxels::sun_share`): the
    /// grid lights that share through the shadow cascades by [`SUN_PHASE`] in place of the analytic fog's even
    /// share, so shadowed air darkens by it from every angle. 0, the default, leaves the analytic fog's in-scatter
    /// as it is, and a frame with no shadow and no local light composes to the analytic picture exactly.
    pub sun_share: f32,
    /// A measurement's switch (M6 V14b, the sandbox's `--froxel-lookups off`): the draws after the composite take
    /// nothing from the grid (the module's "Lookups"), as before V14b. Off, the default, they look it up.
    pub lookups_off: bool,
}

/// The Henyey–Greenstein phase of asymmetry `g` at the cosine between the key light's travel and the way toward
/// the eye, times 4π, so its mean over every way is 1 (`cs_froxel_light`'s `phase`).
pub fn sun_phase(g: f32, cosine: f32) -> f32 {
    (1.0 - g * g) / (1.0 + g * g - 2.0 * g * cosine).max(1e-4).powf(1.5)
}

/// The grid's uniforms as the shaders read them (WGSL `FroxelUniforms`). 48 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuFroxels {
    /// x: [`START`]; y: [`FAR`]; z: ln(FAR / START); w: 0.
    pub depth: [f32; 4],
    /// x: [`LOCAL_SCATTER`]; y: the frame's sun share, held to 0 to 1; z: [`SUN_PHASE`]; w: 0.
    pub scatter: [f32; 4],
    /// x: the main view's near plane, metres; y: the sea's height, metres, and z 1, where the frame draws a sea's
    /// surface (M6 V14b: the composite stops at its plane), else 0 and 0; w: 0.
    pub view: [f32; 4],
}

impl GpuFroxels {
    pub(crate) fn new(near: f32, air: FroxelAir) -> Self {
        let sun_share = if air.sun_share.is_finite() { air.sun_share.clamp(0.0, 1.0) } else { 0.0 };
        Self {
            depth: [START, FAR, (FAR / START).ln(), 0.0],
            scatter: [LOCAL_SCATTER, sun_share, SUN_PHASE, 0.0],
            view: [near, 0.0, 0.0, 0.0],
        }
    }

    /// These, with the sea's surface at `sea` metres where the frame draws one.
    pub(crate) fn with_sea(self, sea: Option<f32>) -> Self {
        let (height, drawn) =
            sea.filter(|height| height.is_finite()).map_or((0.0, 0.0), |height| (height, 1.0));
        Self { view: [self.view[0], height, drawn, 0.0], ..self }
    }
}

const FROXEL_MAX: f32 = 65_504.0;

/// Match the light pass's common scale into the half-float grid.
fn lit_for_grid(scatter: [f32; 3], extinction: f32) -> ([f32; 3], f32) {
    let peak = scatter.into_iter().map(f32::abs).fold(extinction, f32::max);
    let scale = FROXEL_MAX / peak.max(FROXEL_MAX);
    (scatter.map(|v| v * scale), extinction * scale)
}

/// What a column gathered to each slice's far edge, on the CPU (the integrate entry's twin): the light, and the
/// transmittance. `lit` is each slice's in-scatter per metre and extinction per metre, front to back; `stretch` is
/// the column ray's metres per metre of view depth.
pub fn gather(lit: &[([f32; 3], f32)], stretch: f32) -> Vec<([f32; 3], f32)> {
    let mut gathered = [0.0_f32; 3];
    let mut transmittance = 1.0_f32;
    let mut near = 0.0;
    let mut out = Vec::with_capacity(lit.len());
    for (k, &(scatter, extinction)) in lit.iter().enumerate() {
        let (scatter, extinction) = lit_for_grid(scatter, extinction);
        let far = slice_edge(k as u32 + 1);
        let span = (far - near) * stretch;
        near = far;
        let depth = extinction * span;
        let kept = (-depth).exp();
        let through = if depth > 1e-6 { (1.0 - kept) / extinction.max(1e-12) } else { span };
        for (sum, light) in gathered.iter_mut().zip(scatter) {
            *sum += light * transmittance * through;
        }
        transmittance *= kept;
        out.push((gathered.map(|v| v.clamp(-FROXEL_MAX, FROXEL_MAX)), transmittance));
    }
    out
}

/// Froxel fog's counters (rule R9), from the last prepared frame.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct FroxelStats {
    /// The froxels lit this frame: the grid's [`FROXELS`] where its passes ran, else 0.
    pub froxels: u32,
    /// The local lights the grid's light pass read its clusters' lists from, 0 where it didn't run: the frame's
    /// drawn lights (`RenderStats::lights`), every one binned, whether or not its range reaches the grid's 120 m.
    pub lights: u32,
    /// Of those, the lights whose beams the frame draws (M6 V10), which the light pass leaves to them (one glow a
    /// lamp, the module's "One glow a lamp"): 0 where it didn't run.
    pub left_to_beams: u32,
    /// Its passes that ran: 2 (the compute pass and the composite) or 0.
    pub passes: u32,
    /// Its pipelines built: 3 once made, else 0.
    pub pipelines: u32,
    /// The grid's bytes on the GPU: [`GRID_BYTES`] once made, else 0 (the memory ledger's row).
    pub bytes: u64,
}

/// The grid's textures and their views.
#[derive(Debug)]
struct Grid {
    lit: wgpu::TextureView,
    gathered: wgpu::TextureView,
}

impl Grid {
    fn new(device: &wgpu::Device) -> Self {
        let texture = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: GRID[0], height: GRID[1], depth_or_array_layers: GRID[2] },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D3,
                    format: FORMAT,
                    usage: wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        Self { lit: texture("froxel light"), gathered: texture("froxel gathered") }
    }
}

/// The pipelines: two compute, one composite.
#[derive(Clone, Debug)]
pub(crate) struct FroxelPipelines {
    light: wgpu::ComputePipeline,
    integrate: wgpu::ComputePipeline,
    composite: wgpu::RenderPipeline,
}

impl FroxelPipelines {
    /// Pipelines per set, for hot reload's count.
    pub(crate) const COUNT: u32 = 3;
}

/// The layouts the pipelines are built on.
#[derive(Clone, Debug)]
struct FroxelLayouts {
    /// The compute passes' group 0: the frame's constants, lights, light lists, shadows' uniforms, cascades and
    /// comparison sampler, visible to compute (the frame groups are the fragment stage's).
    frame: wgpu::BindGroupLayout,
    /// Group 2 of each: light, integrate, composite.
    passes: [wgpu::BindGroupLayout; 3],
    /// Each pipeline's layout: light, integrate, composite.
    pipelines: [wgpu::PipelineLayout; 3],
}

/// The light pipeline's constants: the fog volumes' (the tier's) and the receivers' shadows.
#[derive(Clone, Debug, Default)]
pub(crate) struct FroxelConstants {
    pub fog_volumes: Vec<(&'static str, f64)>,
    pub shadows: Vec<(&'static str, f64)>,
}

/// The grid, its pipelines, uniforms and groups: made when a load declares froxels or the first frame that asks.
#[derive(Debug)]
pub(crate) struct FroxelDraw {
    device: wgpu::Device,
    builds: PipelineBuilds,
    layouts: FroxelLayouts,
    constants: FroxelConstants,
    pipelines: FroxelPipelines,
    grid: Grid,
    uniforms: wgpu::Buffer,
    sampler: wgpu::Sampler,
    /// The compute passes' groups 2: light, integrate.
    groups: [wgpu::BindGroup; 2],
    /// The compute passes' group 0, made again whenever the renderer's frame groups are ([`Self::bind_frame`]).
    frame: Option<wgpu::BindGroup>,
    /// The composite's group 2 and the depth views it was made with (the scene's, the characters' and the water's),
    /// made again when the pool hands out others.
    bound: Mutex<crate::bind_cache::DepthBindings<[wgpu::TextureView; 2]>>,
    /// The 1 × 1 water depth the composite binds where the frame draws no lake or river (M6 V14b), at the far plane.
    no_water: wgpu::TextureView,
    /// The frame's uniforms, which the sea's height joins once the frame's water is known (`Self::follow_sea`).
    written: GpuFroxels,
    /// Whether this frame lights the grid, and by how many local lights: drawn, and of those left to beams.
    runs: bool,
    /// The draws after the composite look this frame's grid up (M6 V14b): it runs, and [`FroxelAir::lookups_off`]
    /// isn't set.
    looked_up: bool,
    lights: (u32, u32),
}

impl FroxelDraw {
    /// Builds its pipelines from `sources` on this thread, with `constants`; `layouts` are the world's frame
    /// group's and the view's.
    pub(crate) fn new(
        device: &wgpu::Device,
        (world_layout, view_layout): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        constants: FroxelConstants,
        sources: &ShaderSources,
        builds: &PipelineBuilds,
    ) -> Self {
        let layouts = layouts(device, world_layout, view_layout);
        let pipelines = build(device, &layouts.pipelines, &constants, sources, builds);
        let grid = Grid::new(device);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(PASS),
            size: size_of::<GpuFroxels>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some(COMPOSITE_PASS),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let view = wgpu::BindingResource::TextureView;
        let group = |index: usize, entries: &[wgpu::BindGroupEntry<'_>]| {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some(PASS),
                layout: &layouts.passes[index],
                entries,
            })
        };
        let uniform = || wgpu::BindGroupEntry { binding: 0, resource: uniforms.as_entire_binding() };
        let groups = [
            group(0, &[uniform(), wgpu::BindGroupEntry { binding: 3, resource: view(&grid.lit) }]),
            group(
                1,
                &[
                    uniform(),
                    wgpu::BindGroupEntry { binding: 4, resource: view(&grid.lit) },
                    wgpu::BindGroupEntry { binding: 5, resource: view(&grid.gathered) },
                ],
            ),
        ];
        let no_water = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("froxel no water"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: crate::water::REST_DEPTH_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&wgpu::TextureViewDescriptor::default());
        Self {
            device: device.clone(),
            builds: builds.clone(),
            layouts,
            constants,
            pipelines,
            grid,
            uniforms,
            sampler,
            groups,
            frame: None,
            bound: Mutex::default(),
            no_water,
            written: GpuFroxels::default(),
            runs: false,
            looked_up: false,
            lights: (0, 0),
        }
    }

    /// Binds the compute passes' group 0 to the renderer's frame resources: whenever its frame groups are made
    /// again (a light buffer grown, the shadows remade), and once when it is made.
    pub(crate) fn bind_frame(
        &mut self,
        frame: &wgpu::Buffer,
        lights: (&wgpu::Buffer, &wgpu::Buffer),
        shadows: &Shadows,
    ) {
        let [shadow_uniforms, cascades, _atlas, sampler] = shadows.frame_entries(false);
        let entries = [
            wgpu::BindGroupEntry { binding: 0, resource: frame.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 1, resource: lights.0.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 2, resource: lights.1.as_entire_binding() },
            shadow_uniforms,
            cascades,
            sampler,
        ];
        self.frame = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout: &self.layouts.frame,
            entries: &entries,
        }));
    }

    /// Takes a frame that lights the grid (a main view whose near plane is `near`, fog, and a packet that asks with
    /// `air`), by `lights` local lights.
    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, near: f32, air: FroxelAir, lights: (u32, u32)) {
        self.runs = true;
        self.looked_up = !air.lookups_off;
        self.lights = lights;
        self.written = GpuFroxels::new(near, air);
        queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.written));
    }

    /// Takes the sea whose surface the frame draws at `sea` metres, once its water is known (M6 V14b): the
    /// composite stops at its plane. Writes the uniforms again only where the sea changes them.
    pub(crate) fn follow_sea(&mut self, queue: &wgpu::Queue, sea: Option<f32>) {
        let with = self.written.with_sea(sea);
        if self.runs && with != self.written {
            self.written = with;
            queue.write_buffer(&self.uniforms, 0, bytemuck::bytes_of(&self.written));
        }
    }

    /// What the draws after the composite look the grid up through on a frame that lights it (M6 V14b, the module's
    /// "Lookups"): its gathered texture and the filtering sampler the composite reads it with. The texture is the
    /// renderer's for its life. `None` on a frame that doesn't light it, or whose air turns the lookups off.
    pub(crate) fn lookup(&self) -> Option<(&wgpu::TextureView, &wgpu::Sampler)> {
        (self.runs() && self.looked_up).then_some((&self.grid.gathered, &self.sampler))
    }

    /// Has the frame light nothing.
    pub(crate) fn skip(&mut self) {
        self.bound = Mutex::default();
        (self.runs, self.looked_up, self.lights) = (false, false, (0, 0));
    }

    /// Whether the frame lights the grid.
    pub(crate) fn runs(&self) -> bool {
        self.runs && self.frame.is_some()
    }

    /// The frame's counters.
    pub(crate) fn stats(&self) -> FroxelStats {
        let runs = self.runs();
        FroxelStats {
            froxels: if runs { FROXELS } else { 0 },
            lights: if runs { self.lights.0 } else { 0 },
            left_to_beams: if runs { self.lights.1 } else { 0 },
            passes: if runs { 2 } else { 0 },
            pipelines: FroxelPipelines::COUNT,
            bytes: GRID_BYTES,
        }
    }

    /// Its pipelines, to build from new sources (shader hot reload, off the frame thread: `shader_builds`), for
    /// [`Self::set_pipelines`] once every changed program built.
    pub(crate) fn rebuild(&self) -> Step<FroxelPipelines> {
        let (device, layouts, builds) =
            (self.device.clone(), self.layouts.pipelines.clone(), self.builds.clone());
        let constants = self.constants.clone();
        Box::new(move |sources, _| build(&device, &layouts, &constants, sources, &builds))
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: FroxelPipelines) {
        self.pipelines = pipelines;
    }

    /// Lights and gathers the grid in one compute pass of two dispatches, the main view's group bound as group 1:
    /// after the shadow maps and the light clusters.
    pub(crate) fn record(&self, ctx: &mut PassContext<'_>, view: &wgpu::BindGroup, labels: bool) {
        let Some(frame) = self.frame.as_ref().filter(|_| self.runs) else { return };
        let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
            label: labels.then_some(PASS),
            timestamp_writes: ctx.compute_timestamp_writes(),
        });
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        let froxels = [GRID[0].div_ceil(GROUP), GRID[1].div_ceil(GROUP), GRID[2].div_ceil(GROUP)];
        // wgpu orders each dispatch's storage writes before the next's reads.
        pass.set_pipeline(&self.pipelines.light);
        pass.set_bind_group(2, &self.groups[0], &[]);
        pass.dispatch_workgroups(froxels[0], froxels[1], froxels[2]);
        pass.set_pipeline(&self.pipelines.integrate);
        pass.set_bind_group(2, &self.groups[1], &[]);
        pass.dispatch_workgroups(GRID[0].div_ceil(COLUMNS), GRID[1].div_ceil(COLUMNS), 1);
    }

    /// The composite's group 2: the uniforms, the gathered grid and its sampler, the scene prepass's and the
    /// character prepass's depths and the water's rest depth (M6 V14b). Kept from the frame before while the views
    /// are the same.
    fn bind_composite(
        &self,
        scene: &wgpu::TextureView,
        characters: &wgpu::TextureView,
        water: &wgpu::TextureView,
    ) -> wgpu::BindGroup {
        let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(group) = bound.get(Some(scene), |held| held[0] == *characters && held[1] == *water) {
            return group;
        }
        let view = wgpu::BindingResource::TextureView;
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(COMPOSITE_PASS),
            layout: &self.layouts.passes[2],
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: self.uniforms.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 6, resource: view(&self.grid.gathered) },
                wgpu::BindGroupEntry { binding: 7, resource: wgpu::BindingResource::Sampler(&self.sampler) },
                wgpu::BindGroupEntry { binding: 8, resource: view(scene) },
                wgpu::BindGroupEntry { binding: 9, resource: view(characters) },
                wgpu::BindGroupEntry { binding: 10, resource: view(water) },
            ],
        });
        bound.insert([characters.clone(), water.clone()], Some(scene), &group);
        group
    }

    /// What lays what each column gathered over temporal AA's frame, before the effects (the renderer's
    /// `after_resolve`): its group, made before the pass it draws in begins from the scene prepass's `depth`, the
    /// character prepass's `characters` and the lakes' and rivers' rest depth `water` where the frame draws it
    /// (M6 V14b).
    pub(crate) fn composite_after(
        &self,
        depth: &wgpu::TextureView,
        characters: &wgpu::TextureView,
        water: Option<&wgpu::TextureView>,
    ) -> CompositeAfter<'_> {
        let group = self.bind_composite(depth, characters, water.unwrap_or(&self.no_water));
        CompositeAfter { pipeline: &self.pipelines.composite, group }
    }
}

/// What lays froxel fog's composite over temporal AA's frame ([`FroxelDraw::composite_after`]).
#[derive(Debug)]
pub(crate) struct CompositeAfter<'a> {
    pipeline: &'a wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

impl CompositeAfter<'_> {
    /// Draws into `pass`, under everything else drawn there: one triangle over the frame. `frame` and `view` are
    /// groups 0 and 1.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        (frame, view): (&wgpu::BindGroup, &wgpu::BindGroup),
    ) -> PassCounts {
        pass.set_pipeline(self.pipeline);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        pass.set_bind_group(2, &self.group, &[]);
        pass.draw(0..3, 0..1);
        PassCounts::call(1, 1)
    }
}

/// The layouts of its groups and pipelines.
fn layouts(
    device: &wgpu::Device,
    world_layout: &wgpu::BindGroupLayout,
    view_layout: &wgpu::BindGroupLayout,
) -> FroxelLayouts {
    use wgpu::ShaderStages as S;
    let buffer = |binding, ty, min: u64, visibility| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(min),
        },
        count: None,
    };
    let storage = wgpu::BufferBindingType::Storage { read_only: true };
    let uniform = wgpu::BufferBindingType::Uniform;
    let frame = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
        label: Some(PASS),
        entries: &[
            buffer(0, uniform, size_of::<FrameUniforms>() as u64, S::COMPUTE),
            buffer(1, storage, size_of::<GpuLight>() as u64, S::COMPUTE),
            buffer(2, storage, size_of::<u32>() as u64, S::COMPUTE),
            buffer(4, uniform, size_of::<ShadowUniforms>() as u64, S::COMPUTE),
            wgpu::BindGroupLayoutEntry {
                binding: 5,
                visibility: S::COMPUTE,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2Array,
                    multisampled: false,
                },
                count: None,
            },
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: S::COMPUTE,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Comparison),
                count: None,
            },
        ],
    });
    let uniforms = |visibility| buffer(0, uniform, size_of::<GpuFroxels>() as u64, visibility);
    let written = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: S::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format: FORMAT,
            view_dimension: wgpu::TextureViewDimension::D3,
        },
        count: None,
    };
    let read = |binding, visibility, filterable| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable },
            view_dimension: wgpu::TextureViewDimension::D3,
            multisampled: false,
        },
        count: None,
    };
    let depth = |binding| wgpu::BindGroupLayoutEntry {
        binding,
        visibility: S::FRAGMENT,
        ty: wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Depth,
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        },
        count: None,
    };
    let group = |entries: &[wgpu::BindGroupLayoutEntry]| {
        device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(PASS), entries })
    };
    let passes = [
        group(&[uniforms(S::COMPUTE), written(3)]),
        group(&[uniforms(S::COMPUTE), read(4, S::COMPUTE, false), written(5)]),
        group(&[
            uniforms(S::FRAGMENT),
            read(6, S::FRAGMENT, true),
            wgpu::BindGroupLayoutEntry {
                binding: 7,
                visibility: S::FRAGMENT,
                ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                count: None,
            },
            depth(8),
            depth(9),
            depth(10),
        ]),
    ];
    let pipeline = |frame: &wgpu::BindGroupLayout, pass: &wgpu::BindGroupLayout| {
        device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[Some(frame), Some(view_layout), Some(pass)],
            immediate_size: 0,
        })
    };
    let pipelines =
        [pipeline(&frame, &passes[0]), pipeline(&frame, &passes[1]), pipeline(world_layout, &passes[2])];
    FroxelLayouts { frame, passes, pipelines }
}

/// What adds light (or takes the key light's shadowed share away) over what's behind, keeping scene color's alpha
/// (post's character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Builds the three pipelines on `layouts` (see the [module docs](self#the-passes)).
fn build(
    device: &wgpu::Device,
    layouts: &[wgpu::PipelineLayout; 3],
    constants: &FroxelConstants,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> FroxelPipelines {
    let module = shaders::module(device, Program::Froxels, sources);
    let compute = |layout, entry_point, constants: &[(&str, f64)]| {
        builds.compute(
            device,
            PipelineFamily::Froxels,
            &wgpu::ComputePipelineDescriptor {
                label: Some(entry_point),
                layout: Some(layout),
                module: &module,
                entry_point: Some(entry_point),
                compilation_options: wgpu::PipelineCompilationOptions { constants, ..Default::default() },
                cache: builds.cache(),
            },
        )
    };
    let light_constants: Vec<_> = constants.fog_volumes.iter().chain(&constants.shadows).copied().collect();
    let light = compute(&layouts[0], "cs_froxel_light", &light_constants);
    let integrate = compute(&layouts[1], "cs_froxel_integrate", &[]);
    let composite = builds.render(
        device,
        PipelineFamily::Froxels,
        &wgpu::RenderPipelineDescriptor {
            label: Some(COMPOSITE_PASS),
            layout: Some(&layouts[2]),
            vertex: wgpu::VertexState {
                module: &module,
                entry_point: Some("vs_froxel_composite"),
                compilation_options: Default::default(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState::default(),
            depth_stencil: None,
            multisample: wgpu::MultisampleState::default(),
            fragment: Some(wgpu::FragmentState {
                module: &module,
                entry_point: Some("fs_froxel_composite"),
                compilation_options: Default::default(),
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_COLOR_FORMAT,
                    blend: Some(BLEND),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: builds.cache(),
        },
    );
    FroxelPipelines { light, integrate, composite }
}

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::Fog;
    use crate::HeightFog;

    /// The slices run from the eye to [`FAR`], exponential past the first, each about 8% deeper than the one
    /// before, and the grid's bytes are spec §3.4's 14 MiB at most.
    #[test]
    fn the_grid_reaches_its_far_end_in_exponential_slices() {
        assert_eq!(slice_edge(0), 0.0);
        assert!((slice_edge(GRID[2]) - FAR).abs() < 1e-3, "{}", slice_edge(GRID[2]));
        for k in 2..GRID[2] {
            let ratio = slice_edge(k + 1) / slice_edge(k);
            assert!((ratio - (FAR / START).powf(1.0 / GRID[2] as f32)).abs() < 1e-4, "{k}: {ratio}");
        }
        assert_eq!(GRID_BYTES, 9_437_184);
        const { assert!(GRID_BYTES <= 14 << 20) };
    }

    #[test]
    fn dense_slices_keep_the_ratio_of_signed_light_to_extinction() {
        for extinction in [12.0_f32.exp(), 20.0_f32.exp()] {
            let light = [-0.25 * extinction, 0.0, 2.0 * extinction];
            let (stored, density) = lit_for_grid(light, extinction);
            assert!(stored.into_iter().chain([density]).all(|v| v.abs() < 65_520.0));
            let (gathered, transmittance) = gather(&[(light, extinction)], 1.0)[0];
            assert_eq!(transmittance, 0.0);
            assert!((gathered[0] + 0.25).abs() < 1e-5);
            assert!((gathered[2] - 2.0).abs() < 1e-5);
        }
    }

    /// Through a homogeneous medium the gathered transmittance is `Fog::ray`'s at each slice's far edge, and a
    /// grid shadowed throughout takes back exactly the analytic fog's lobe: what the column gathers is
    /// `−sun × (1 − T)`, within 1e-4 relative (f32 sums over 64 slices).
    #[test]
    fn a_homogeneous_column_matches_the_analytic_ray() {
        let density = 0.02;
        let fog = Fog {
            height: HeightFog { color: Vec3::splat(0.5), density, falloff: 0.0, base: 0.0 },
            sun_inscatter: Vec3::new(2.0, 1.5, 1.0),
            characters: 1.0,
            ..Fog::default()
        };
        let (eye, horizon) = (Vec3::new(0.0, 1.0, 0.0), Vec3::ONE);
        // A column 20° off the view's axis, looking straight at the key light.
        let stretch = 1.0 / 20.0_f32.to_radians().cos();
        let direction = Vec3::new(20.0_f32.to_radians().sin(), 0.0, -20.0_f32.to_radians().cos());
        let toward_key = direction;
        let lobe = fog.ray(eye, direction, 1.0, 1.0, horizon, toward_key).sun;
        let shadowed = (-lobe * density).to_array();
        let lit: Vec<_> = (0..GRID[2]).map(|_| (shadowed, density)).collect();
        for (k, &(gathered, transmittance)) in gather(&lit, stretch).iter().enumerate() {
            let distance = slice_edge(k as u32 + 1) * stretch;
            let ray = fog.ray(eye, direction, distance, 1.0, horizon, toward_key);
            assert!((transmittance - ray.transmittance).abs() <= 1e-4 * ray.transmittance.max(1e-3), "{k}");
            let expected = -ray.sun * (1.0 - ray.transmittance);
            for (got, want) in gathered.iter().zip(expected.to_array()) {
                assert!((got - want).abs() <= 1e-4 * want.abs().max(1e-3), "{k}: {got} against {want}");
            }
        }
    }

    /// The sun share's phase gives back over every way what the analytic fog's even share gives: its mean over the
    /// sphere is 1 (within 1e-3, a midpoint sum over the cosine), it is forward toward the key light, and 0.4's
    /// brightest and dimmest are about 3.9 and 0.3.
    #[test]
    fn the_sun_phase_keeps_the_even_share_on_average() {
        let steps = 20_000;
        let mean = (0..steps)
            .map(|i| sun_phase(SUN_PHASE, -1.0 + 2.0 * (i as f32 + 0.5) / steps as f32))
            .sum::<f32>()
            / steps as f32;
        assert!((mean - 1.0).abs() < 1e-3, "{mean}");
        assert!((sun_phase(SUN_PHASE, 1.0) - 3.889).abs() < 1e-2);
        assert!((sun_phase(SUN_PHASE, -1.0) - 0.306).abs() < 1e-2);
        assert_eq!(sun_phase(0.0, 0.3), 1.0, "no asymmetry, the even share");
        // A frame's share is held to 0 to 1, and one that isn't a number is none.
        for (given, held) in [(0.5, 0.5), (2.0, 1.0), (-1.0, 0.0), (f32::NAN, 0.0)] {
            assert_eq!(
                GpuFroxels::new(0.1, FroxelAir { sun_share: given, ..FroxelAir::default() }).scatter[1],
                held,
                "{given}"
            );
        }
    }

    /// Nothing gathers where nothing scatters: the composite adds exactly 0 to a frame with no shadow, no local
    /// light and no sun share.
    #[test]
    fn a_lit_column_with_no_lamp_gathers_nothing() {
        let lit: Vec<_> = (0..GRID[2]).map(|k| ([0.0; 3], 0.01 * k as f32)).collect();
        assert!(gather(&lit, 1.3).iter().all(|(gathered, _)| *gathered == [0.0; 3]));
    }

    /// The key light's lost lobe under `froxel_lobe_held`'s room changes no stored value (M6 V14d), so the light entry
    /// may skip the cascades there: taken from a rounded local light by at most 2^-26 of it, with the lobe's product
    /// plain or fused, it leaves the 32-bit light as it was; taken from none by at most 2^-26, the 16-bit store rounds
    /// it to a zero (of either sign), which the integrate entry's sum can't tell from the unshadowed zero. It checks
    /// the lobe product's fusion only: a compiler that fuses the local light's own multiply into the subtraction can
    /// move a shadowed froxel by one 32-bit ulp, which this can't model. The shader's room is this one.
    #[test]
    fn a_lost_lobe_inside_the_room_changes_no_stored_value() {
        let room = 2.0_f32.powi(-26);
        let source = include_str!("../shaders/froxels.wgsl");
        assert!(source.lines().any(|line| line == "const FROXEL_LOBE_ROOM: f32 = 0x1p-26f;"));
        // Local lights' light from the smallest normal float to past the HDR target's room, at every mantissa's
        // edge: a power of two (the widest step below it) and just under the next.
        let mut locals = Vec::new();
        for exponent in -126..=20 {
            let power = 2.0_f32.powi(exponent);
            locals.extend([power, power * (2.0 - f32::EPSILON), power * 1.5, power * 1.000_123]);
        }
        for local in locals {
            // The lobe and the lit extinction in any split that the room holds, the shadow anywhere between none
            // (`share` 0) and all.
            for lit in [1.0, 0.37, 0.002] {
                let lobe = local * room / lit;
                if lobe * lit > local * room {
                    continue;
                }
                for share in [1.0, 0.999_999, 0.75, 0.5, 0.123, 1e-3, 0.0] {
                    let taken = lobe * (share * lit);
                    assert_eq!((local - taken).to_bits(), local.to_bits(), "{local} {lit} {share}");
                    let fused = (-lobe).mul_add(share * lit, local);
                    assert_eq!(fused.to_bits(), local.to_bits(), "{local} {lit} {share}");
                }
            }
        }
        for most in [room, room * 0.999, room * 0.5, room * 1e-3, f32::MIN_POSITIVE, 0.0] {
            for share in [1.0, 0.5, 0.0] {
                let stored = half::f16::from_f32(0.0 - most * share);
                assert_eq!(f32::from(stored), 0.0, "{most} {share}");
            }
        }
        // Past the room the store keeps it: the threshold is the store's own.
        assert_ne!(f32::from(half::f16::from_f32(-4.0 * room)), 0.0);
    }

    /// The lookups' read (M6 V14b) slices the grid as it's built: `froxel_lookup.wgsl`'s depth, start and far end
    /// are [`GRID`]'s, [`START`] and [`FAR`].
    #[test]
    fn the_lookups_read_the_grid_as_it_is_built() {
        let source = include_str!("../shaders/froxel_lookup.wgsl");
        let constant = |name: &str| {
            let line =
                source.lines().find(|line| line.starts_with(&format!("const {name}: f32 = "))).unwrap();
            line.trim_end_matches(';').rsplit(' ').next().unwrap().parse::<f32>().unwrap()
        };
        assert_eq!(constant("FROXEL_LOOKUP_SLICES"), GRID[2] as f32);
        assert_eq!(constant("FROXEL_LOOKUP_START"), START);
        assert_eq!(constant("FROXEL_LOOKUP_FAR"), FAR);
    }
}
