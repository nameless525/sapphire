//! Temporal anti-aliasing and upsampling (M1 R7; spec §5.12 "Anti-aliasing and upscaling", look
//! pillar 6: clean, stable edges). Anime frames have two to three times the edge pixels of
//! realistic ones (hard light splits, inverted-hull outlines), so AA carries more of the look,
//! and softening those edges would lose it.
//!
//! # The frame
//!
//! With [`RenderSettings::temporal`](crate::RenderSettings::temporal) on:
//!
//! 1. **Jitter.** Every frame moves the projection by a sub-pixel offset from a Halton(2, 3)
//!    sequence ([`jitter`]), for every pass that draws geometry: the view's matrices carry it
//!    (`ViewUniforms`), so the prepasses, the main pass, its outlines and the sky all rasterize
//!    the same samples. The sequence has [`jitter_phases`] entries, more when the scene is
//!    upsampled (8 × the area ratio, as FSR 2 does), and follows the frame count, so it is the
//!    same in every run.
//! 2. **Velocity stays unjittered.** The scene prepass (M1 R2) compares unjittered clip
//!    positions, so geometry that holds still has exactly zero velocity whatever the jitter. The
//!    scene prepass's depth and velocity, and the character prepass's depth, are the resolve's
//!    inputs, so the frame graph runs the scene prepass under TAA (it culls it otherwise; the
//!    character prepass runs on every tier since M1 C5).
//! 3. **The responsive mask:** each pixel's reactivity, the share of the moving history cap it
//!    gives up. Characters' (0.5, as an `R8Unorm` mask stores it: 128/255) where a character (an
//!    instance the frame lists as one, since M1 C5; a skinned or morphed instance before) is the
//!    nearest surface, from the character prepass's depth against the scene prepass's; lines'
//!    (1) where an outline hull is, from the scene prepass's outline mask (M1 C4, P1); 0
//!    elsewhere, and on a fading character's surfaces and lines, which the masked prepasses mark
//!    in the outline mask (M1 C7), so the history keeps every turn of the proximity fade's
//!    dither. That dither turns by [`fade_turn`], its own 16-frame cycle, so every pixel takes
//!    each of its sixteen thresholds once a cycle and the resolve averages them into the fade.
//!    Since M6 F6 the resolve works it out as it gathers its tile, from the same texels the mask
//!    pass read (`reactivity` in `temporal.wgsl`), so the frame has no mask pass and no mask.
//! 4. **The resolve** (`taa` pass), a compute pass at the output's size, on HDR scene color
//!    before bloom and the tone curve, in a tonemap-weighted space (see `shaders/temporal.wgsl`,
//!    whose header also says how it is kept fast):
//!    - a reconstruction filter over the 3 × 3 scene pixels around each output pixel, sized in
//!      output pixels, which is also the upsample when the scene is smaller (TAAU);
//!    - variance clipping of the history in YCoCg (Salvi 2016; Playdead's clip toward the mean),
//!      fetched through a five-tap Catmull-Rom filter;
//!    - velocity dilation: a pixel follows the nearest surface of those 3 × 3 when that one is
//!      clearly nearer than its own, so silhouette edges move with the object in front;
//!    - reprojection from depth where no geometry is (the sky): the camera's motion at infinity;
//!    - lines (M1 P1): a hull pixel's velocity is its line's, the silhouette's motion as the
//!      outline prepass extrapolates it (`outline.wgsl`), not that of the hull points it shows,
//!      which slide through the silhouette when a body turns against the view. Pixels with a
//!      line in their 3 × 3 also try the camera's motion alone and none, and keep whichever
//!      reprojection's history matches this frame best (`line_motion`);
//!    - disocclusion rejection: the scene prepass's depth (hulls included) against the farthest
//!      of last frame's depths around where the pixel came from;
//!    - an accumulation weight in the history's alpha, capped lower for moving pixels (or ones
//!      resampled between texels, which thin lines don't survive) and lower again on reactive
//!      ones that move, by their reactivity, with a tighter clip box: a moving character keeps
//!      half the cap, and a moving line none, so it is drawn from the current frame.
//! 5. **Post** then blooms, grades and tone maps the resolved frame at the output's size.
//!
//! **The display frame (M6 F6).** Effects draw after the resolve, and the history must never
//! hold them ([`vfx`](crate::vfx)). On a frame whose effects draw there without depth of field,
//! the resolve writes its value twice, to the history and to a display frame at the output's size
//! (`cs_temporal_resolve_display`, the second of its two pipelines), which the effects then draw
//! over, loading it, and post reads. With depth of field on they draw over its composite's output,
//! a frame nothing else reads; on a frame with no effects there the resolve writes the history
//! alone. Neither path copies a frame: before F6 the effects drew over a whole copy of what post
//! would have read.
//!
//! **The measurement arm** ([`ResolveOutputs::Separate`], a dev sandbox's `--resolve-outputs
//! separate`, never a tier's) builds the frame as it was before F6, to price the change: the mask
//! pass (`responsive mask`, `R8Unorm` at the scene's size) and the resolve that reads it, and the
//! effects over a copy. Both arms build two pipelines and draw the same frame to the byte.
//!
//! The history is a pair of `Rgba16Float` textures at the output's size, the scene prepass's
//! depth a pair at the scene's size, both persistent and imported into each frame's graph: one
//! of each pair is written while the other holds last frame's. The main pass's depth is a
//! transient again (M1 P1), discarded after the pass. The history is dropped
//! ([`HistoryReset`]) when a renderer starts (a new renderer after device loss or a tier
//! change), when the output's size changes, and on a camera cut
//! ([`ViewData::cut`](crate::ViewData::cut)). A render-scale change keeps it: the history is at
//! the output's size, so it stays valid while dynamic resolution moves the scene's, as FSR 2 and
//! DLSS keep theirs (spec §5.12, "As built (M1 R7)"). A frame that never runs (its graph dropped
//! or rejected) writes nothing to them, and takes nothing from the frames after: they read the
//! history of the last frame that ran, at its place in the jitter (`Temporal::frame_lost`).
//!
//! `temporal.wgsl` is a program of its own ([`ShaderFile::Temporal`](crate::ShaderFile)): an
//! edited one rebuilds the arm's two pipelines on the layouts they had
//! ([`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources), M1 A8).
//!
//! # Inputs an external upscaler takes instead
//!
//! The resolve reads what DLSS, MetalFX temporal and FSR 2/3 take, at the scene's size: HDR
//! color, depth, velocity in texture coordinates (zero where none is: reproject from depth), what
//! the responsive mask is made from (FSR's reactive mask, DLSS's bias-current-color mask, MetalFX's
//! `reactiveMaskTexture`), the jitter in pixels, the exposure and a reset flag, plus the output
//! size (`TemporalInputs`), and nothing else (M1 P1): one of them replaces the `taa` pass behind
//! the same inputs. Such an upscaler takes the mask as a texture, which the resolve no longer
//! writes (M6 F6), so it needs a pass of its own ahead of it and a pipeline set of its own:
//! `ResolveFrame::Masked` panics on any but the measurement arm's resolves. Outline hulls are in all of them (M1 C4):
//! their depth, their line's velocity (the silhouette's, which serves any upscaler: a hull point's
//! would smear a turning body's line in each of them) and a reactivity of 1, so an upscaler takes
//! a moving line from the current frame as the resolve does. Only `line_motion`'s search among
//! reprojections is the resolve's own; an upscaler does without it.
//!
//! # MetalFX's temporal scaler (M6 W17a)
//!
//! [`TemporalUpscaler::MetalFx`] puts MetalFX's temporal scaler ([`sapphire_rhi::metal_fx`]) in
//! the resolve's place on Apple's GPUs, where the device has it (TAAU otherwise,
//! [`TemporalStats::fallback`]) and dynamic resolution is off (TAAU otherwise, resolved by
//! [`Quality::fixed_size`](crate::quality::Quality::fixed_size); the scale holds still while it runs,
//! [`Quality::follow_renderer`](crate::quality::Quality::follow_renderer)). Its arm builds one pipeline,
//! [`INPUTS_PASS`]'s (`fs_upscaler_inputs`), and neither resolve nor the history pair. That pass
//! writes what MetalFX takes besides what the resolve does, at the scene's size: the reactive
//! mask, `reactivity` scaled by the pixel's speed against the moving cap's (MetalFX's 1 drops the
//! history even where nothing moves, so a still line would alias), and motion completed with the
//! camera's at infinity where nothing drew (MetalFX takes no matrices to work it out from depth,
//! so the sky would smear). [`METAL_FX_PASS`], a raw-encoder pass of the frame graph's, then
//! scales into a persistent output at the frame's size, which effects draw over (it is no
//! history: MetalFX keeps its own) and post reads; wgpu clears it once, since wgpu-core can't see
//! the scaler's writes. A forced render-scale step makes the scaler again and resets
//! ([`HistoryReset::Rescale`]).
//!
//! # Later milestones
//!
//! - **External upscalers:** DLSS (`dlss_wgpu`, NVIDIA on Vulkan) is not built in M6 (W17c);
//!   FSR 3 or Arm ASR where MetalFX doesn't run.
//! - **Turning lines' stability:** drawn from the current frame, a line on a turning body
//!   changes from frame to frame 2.9 times as much as 4× MSAA's on the GPU tests' sphere (4.2
//!   before M1 P1), as each frame's jitter draws it anew. Reprojected exactly (with no motion,
//!   which is exact for that sphere alone) it would keep its history and change 2.0 times as
//!   much. Nothing in the frame gives a silhouette's exact motion; a closer estimate than the
//!   outline prepass's extrapolation would let moving lines keep some history.
//! - **Transparent surfaces** write the responsive mask (or FSR's transparency-and-composition
//!   mask) as they draw, since they write no velocity. The frame's effects don't need it: they
//!   draw after the resolve, so the history never holds them ([`vfx`](crate::vfx), M2 E2).
//! - **The character mask through the resolve:** post (M1 P2) and the effect stack (M1 P3) read
//!   the character mask, scene color's alpha, from the scene color before the resolve, at the
//!   scene's size and jittered, since the history's alpha holds the accumulation weight: right
//!   within a pixel, which they need no better. Only an effect that needs it hard-edged at the
//!   output's size might carry it through the resolve in a channel of its own; cut-ins won't,
//!   being views of their own that insets can draw (`sapphire_world::screen_effects`).
//! - **Thin features in still scenes:** where a jitter phase's samples all miss a line's end,
//!   its clip box closes on the background and the pixel flickers once a cycle; FSR 2's locks
//!   protect such pixels.
//! - **Sharpening:** see spec §5.12's R7 note for why the resolve ships without RCAS.
//! - **Mobile:** TAA stays off, MSAA on tile; a spatial upscaler (EASU and RCAS, or MetalFX
//!   spatial) for phones' internal resolutions.

use std::num::NonZeroU64;
use std::sync::atomic::{AtomicBool, Ordering};

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::Mat4;
use sapphire_rhi::metal_fx::{
    EXPOSURE_FORMAT, MetalFxError, ScalerCost, ScalerTexture, TemporalScaler, TemporalScalerDesc,
    TemporalScalerFrame,
};
use sapphire_rhi::{TransientDesc, wgpu};
use serde::{Deserialize, Serialize};

use crate::LOG_TARGET;
use crate::bind_cache::CachedBindGroup;
use crate::counts::{Counter, PassCounts};
use crate::graph::{FrameGraph, PassContext, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};

/// The frame graph passes temporal AA adds, the responsive mask's (the measurement arm's alone,
/// M6 F6), the resolve's and, in the resolve's place under MetalFX, MetalFX's inputs pass's (M6
/// W17a): what the overlay and the bench sum for its GPU time (`gpu taa`) against spec §3.3's
/// budget (0.8 ms on desktop). MetalFX's own pass takes no timestamps.
pub const PASSES: [&str; 3] = [MASK_PASS, RESOLVE_PASS, INPUTS_PASS];
const MASK_PASS: &str = "responsive mask";
const RESOLVE_PASS: &str = "taa";

/// MetalFX's inputs pass (M6 W17a, [`TemporalUpscaler::MetalFx`]): its reactive mask and completed motion, timed;
/// the scaler itself runs below wgpu, untimed, in [`METAL_FX_PASS`].
pub const INPUTS_PASS: &str = "upscaler inputs";
/// MetalFX's scaler, a raw-encoder pass ([`PassBuilder::raw_encoder`](crate::graph::PassBuilder::raw_encoder)):
/// never timed, so its time shows only inside the frame's span.
pub const METAL_FX_PASS: &str = "metal fx";
/// MetalFX's motion: velocity's format, completed where no geometry drew.
const MOTION_FORMAT: wgpu::TextureFormat = crate::pipelines::VELOCITY_FORMAT;

/// Which temporal upscaler runs in the resolve's place (M6 W17a): temporal AA's own resolve (TAAU), or MetalFX's
/// temporal scaler on Apple's devices. A tier's choice, or its GPU family's (`tiers.ron`'s `temporal_upscaler`),
/// or a dev sandbox's `--temporal-upscaler`; no player row. MetalFX runs only where
/// [`GpuCaps::metal_fx`](sapphire_rhi::GpuCaps::metal_fx) says its temporal scaler does (elsewhere TAAU, with one
/// warning, and [`TemporalStats::fallback`] says why), and only while dynamic resolution is off, since its textures
/// are fixed-size and a reset on each render-scale step would flash (spec §5.12):
/// [`Quality::fixed_size`](crate::quality::Quality::fixed_size) resolves it to TAAU then, with one warning and
/// [`QualityStats::upscaler_fallback`](crate::quality::QualityStats::upscaler_fallback), and
/// [`Quality::follow_renderer`](crate::quality::Quality::follow_renderer) holds the render scale at its base while
/// it runs, the thermal ladder passing its `Scale` rungs.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum TemporalUpscaler {
    /// Temporal AA's resolve, which upsamples where the scene is smaller: every shipped tier's.
    #[default]
    Taau,
    /// MetalFX's temporal scaler, behind the same inputs as the resolve plus a pass of its own
    /// ([`INPUTS_PASS`]).
    MetalFx,
}

impl TemporalUpscaler {
    /// Every upscaler, in the order the sandbox's `--temporal-upscaler` names them.
    pub const ALL: [Self; 2] = [Self::Taau, Self::MetalFx];

    /// Its name as the sandbox's `--temporal-upscaler` takes it.
    pub const fn name(self) -> &'static str {
        match self {
            Self::Taau => "taau",
            Self::MetalFx => "metal-fx",
        }
    }

    /// What runs on a device whose MetalFX temporal scaler is `metal_fx`, and why that isn't what was asked, if
    /// it isn't.
    pub fn on(self, metal_fx: bool) -> (Self, Option<UpscalerFallback>) {
        match self {
            Self::MetalFx if !metal_fx => (Self::Taau, Some(UpscalerFallback::NoMetalFx)),
            asked => (asked, None),
        }
    }
}

/// Why a renderer asked for MetalFX runs TAAU (M6 W17a, [`TemporalStats::fallback`]), or the edge upscaler in
/// MetalFX's spatial scaler's place (M6 W17b, [`PostStats::upscaler_fallback`](crate::PostStats::upscaler_fallback)).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum UpscalerFallback {
    /// The device has no MetalFX scaler of the kind asked for: not Apple's GPU, Vulkan on a Mac, the iOS
    /// Simulator, or for the temporal scaler with a reactive mask, an OS before macOS 14.4 or iOS 17.4.
    NoMetalFx,
    /// Dynamic resolution is on: MetalFX's textures are fixed-size
    /// ([`QualityStats::upscaler_fallback`](crate::quality::QualityStats::upscaler_fallback)).
    DynamicResolution,
    /// MetalFX refused a scaler for these sizes: the temporal arm then draws no upscale, since neither resolve is
    /// built under it, and post reads MetalFX's output as it was (black on a new one).
    Refused,
}

/// The responsive mask's format: one byte, each pixel's reactivity (FSR's reactive masks are
/// fractional too): 0, characters' or lines' (see the module docs).
pub(crate) const RESPONSIVE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R8Unorm;

/// How the resolve's frame is laid out (M6 F6), a measurement switch in B6's style: only a dev
/// sandbox's `--resolve-outputs` sets it, never a tier. Both draw the same frame to the byte and
/// build two pipelines.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ResolveOutputs {
    /// The shipping frame: the resolve works out the responsive mask inline and writes a display
    /// frame beside the history where effects draw over it, so nothing copies a frame.
    #[default]
    Inline,
    /// The frame before M6 F6: the responsive mask a pass of its own, and the effects after the
    /// resolve over a whole copy of the frame.
    Separate,
}

/// The history's format: the scene color's, so post reads it as it read scene color.
const HISTORY_FORMAT: wgpu::TextureFormat = SCENE_COLOR_FORMAT;

/// Invocations per workgroup. A live edit with the old 16 × 8 shape must fail validation:
/// those invocations each wrote one pixel and would leave half the output untouched.
pub(crate) const RESOLVE_GROUP: [u32; 3] = [8, 16, 1];
/// Output pixels per workgroup (WGSL `GROUP`). Each invocation writes one pixel in each half.
const RESOLVE_TILE: [u32; 2] = [2 * RESOLVE_GROUP[0], RESOLVE_GROUP[1]];
/// Entry points that receive this dispatch, including after a live shader edit.
pub(crate) const RESOLVE_ENTRIES: [&str; 3] =
    ["cs_temporal_resolve", "cs_temporal_resolve_display", "cs_temporal_resolve_masked"];

/// The tuning of the resolve. All are Proposals, set against 4× MSAA on the sandbox character
/// and by the GPU tests; spec §5.12's R7 note has the measurements.
mod tuning {
    /// The reconstruction filter, `exp(-k d²)` with `d` in output pixels. Frames count by how
    /// close their samples land, so the converged image is close to this Gaussian over the
    /// scene. k = 4 (σ ≈ 0.35 px) converged nearest a 64-sample reference of the GPU tests and
    /// upsampled best; Unreal's Blackman-Harris fit (k = 2.29, σ ≈ 0.47 px) visibly softened
    /// outlines and light splits, and sharper ones (6, 9) collect too little of each frame to
    /// converge as far.
    pub const FILTER_SHARPNESS: f32 = 4.0;
    /// The history's weight cap in frames' worth of samples, for pixels that hold still: four
    /// jitter cycles. A history starts as a running average after any reset, so the cap costs
    /// no convergence; at 16 the newest of eight phases still moved a converged edge by a few
    /// steps every frame (about 1,000 of 129,600 pixels by more than 2 in the stability test,
    /// against about 130 at 32).
    pub const HISTORY_STILL: f32 = 32.0;
    /// The cap for pixels moving `MOVING_SPEED` output pixels a frame or faster, or by half a
    /// pixel (see the resolve's resampling loss).
    pub const HISTORY_MOVING: f32 = 4.0;
    pub const MOVING_SPEED: f32 = 2.0;
    /// Responsive pixels (characters) moving that fast keep this fraction of the cap: the
    /// responsive mask holds the rest on them, their reactivity.
    pub const RESPONSIVE_HISTORY: f32 = 0.5;
    /// Line pixels (an outline hull's, or beside one) moving that fast keep this fraction: none,
    /// so a moving line is drawn from the current frame (M1 P1), as Blue Protocol keeps TAA's
    /// blur off its lines. On the sandbox character turning at 3 rad/s, against 4× MSAA, this
    /// alone raised the lines' strength from 81% (head) and 83% (figure) at characters' 0.5 to
    /// 89% and 91%; with the line's velocity and `line_motion` they keep 96% and 93%. A still
    /// line keeps the full history. Spec §5.12's P1 note has the measurements. It stays below
    /// `RESPONSIVE_HISTORY`: the resolve tells lines from characters by their higher reactivity.
    pub const OUTLINE_HISTORY: f32 = 0.0;
    const _: () = assert!(OUTLINE_HISTORY < RESPONSIVE_HISTORY);
    /// The clip box's half-width in standard deviations. Narrower boxes clip one-pixel outlines
    /// toward their brighter neighbors: at 1.0 they lost a visible share of their darkness
    /// against 4× MSAA.
    pub const CLIP_GAMMA: f32 = 1.5;
    /// On responsive pixels moving `MOVING_SPEED` or faster.
    pub const RESPONSIVE_CLIP_GAMMA: f32 = 1.0;
    /// How much nearer, as a fraction of its distance, a surface must be to count as another:
    /// to lend a neighbor its motion (velocity dilation), or to make a pixel it covered last
    /// frame disoccluded. Wide enough for one surface's own curvature across a few pixels and
    /// for objects' motion in depth between frames. A quarter since W25: at a tenth a one-pixel
    /// gap between grass blades, opened for a frame by the jitter and the sway, read as
    /// disoccluded and showed its one sample (28 dark specks a frame in the meadow); at a quarter
    /// 1.2 are left, with no ghosting behind a fighter or a walker. At a half a house wall's
    /// history crosses the edge of a tree trunk just in front of it.
    pub const DEPTH_MARGIN: f32 = 0.25;
}

/// The responsive mask's value on characters and on lines: the share of the moving cap each
/// gives up.
const CHARACTER_REACTIVITY: f32 = 1.0 - tuning::RESPONSIVE_HISTORY;
const OUTLINE_REACTIVITY: f32 = 1.0 - tuning::OUTLINE_HISTORY;

/// `reactivity` as an `R8Unorm` mask stores it, which the resolve works with: 128/255 for
/// characters' 0.5, the nearest code (a tie, which rounding to the nearest even code and away from
/// zero both take up), and lines' 1 as it is. The resolve read its reactivities from such a mask
/// before it worked them out inline (M6 F6): uploading the stored values keeps the two arms the same
/// frame, since the arm's mask pass stores each one's own code. That holds for today's codes (0,
/// 128, 255), which a GPU decodes exactly; a retune to another code would need its decode checked.
fn stored_reactivity(reactivity: f32) -> f32 {
    (reactivity * 255.0).round() / 255.0
}

/// Jitter phases at native resolution; upsampling multiplies them by the area ratio.
const BASE_PHASES: f32 = 8.0;
/// The longest jitter sequence.
const MAX_PHASES: u32 = 64;

/// The radical inverse of `index` in `base`: the Halton sequence's `index`th element, in [0, 1).
fn halton(mut index: u32, base: u32) -> f32 {
    let (mut fraction, mut value) = (1.0, 0.0);
    while index > 0 {
        fraction /= base as f32;
        value += fraction * (index % base) as f32;
        index /= base;
    }
    value
}

/// The jitter of frame `frame` in a sequence of `phases`, in scene pixels in [-0.5, 0.5), x right
/// and y down: Halton(2, 3) from its second element (the first is 0, 0).
pub fn jitter(frame: u64, phases: u32) -> [f32; 2] {
    let index = (frame % u64::from(phases.max(1))) as u32 + 1;
    [halton(index, 2) - 0.5, halton(index, 3) - 0.5]
}

/// How many jitter phases a scene `input_height` pixels high needs for an output `output_height`
/// high: 8 at native resolution, times the area ratio when upsampling (FSR 2's rule), so each
/// output pixel still gets samples near its center within one sequence; at most 64.
pub fn jitter_phases(input_height: u32, output_height: u32) -> u32 {
    let ratio = output_height as f32 / input_height.max(1) as f32;
    ((BASE_PHASES * ratio * ratio).ceil() as u32).clamp(BASE_PHASES as u32, MAX_PHASES)
}

/// `previous_clip_from_world × clip_from_world⁻¹`: this frame's unjittered clip space to the last
/// frame's, computed in f64 (camera translations far from the origin lose f32 precision in the
/// product). Exactly the identity when the camera held still, so still pixels reproject to
/// themselves.
pub(crate) fn previous_clip_from_clip(previous_clip_from_world: Mat4, clip_from_world: Mat4) -> Mat4 {
    if previous_clip_from_world == clip_from_world {
        return Mat4::IDENTITY;
    }
    (previous_clip_from_world.as_dmat4() * clip_from_world.as_dmat4().inverse()).as_mat4()
}

/// Why the history was dropped.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum HistoryReset {
    /// The renderer's first frame: a new renderer (startup, device loss, a tier change).
    Start,
    /// The output's size changed.
    Resize,
    /// The camera cut ([`ViewData::cut`](crate::ViewData::cut)).
    Cut,
    /// The scene's size changed under MetalFX (M6 W17a), whose textures are fixed-size: its scaler is made again
    /// and starts over, where the resolve keeps its history. Dynamic resolution resolves MetalFX to TAAU and
    /// [`Quality`](crate::quality::Quality) holds the render scale still under it, the ladder passing its `Scale`
    /// rungs, so only a scale set by hand (a test, `r.render_scale`) takes this.
    Rescale,
}

/// Temporal AA's counters (rule R9). The resolve's GPU time is the frame graph's `taa` pass
/// (and `responsive mask`), with F5's pass timings on.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct TemporalStats {
    /// Whether the renderer resolves temporally ([`RenderSettings::temporal`](crate::RenderSettings::temporal)).
    pub enabled: bool,
    /// The last recorded frame's scene (the resolve's input) and output sizes: they differ when
    /// it upsampled.
    pub input_size: (u32, u32),
    pub output_size: (u32, u32),
    /// Its jitter's position in the sequence, and the sequence's length.
    pub jitter_index: u32,
    pub jitter_phases: u32,
    /// Histories dropped since the renderer was created, the first frame's included.
    pub resets: u32,
    /// Why the last recorded frame dropped its history, if it did.
    pub reset: Option<HistoryReset>,
    /// The upscaler that runs (M6 W17a), and why it isn't the one the settings asked for, if it isn't.
    pub upscaler: TemporalUpscaler,
    pub fallback: Option<UpscalerFallback>,
    /// What making MetalFX's current scaler cost: its creation time, and the device's allocation step across it,
    /// its own textures. Zero under TAAU.
    pub scaler: ScalerCost,
    /// MetalFX's scalers made again for a new scene size at the same output ([`HistoryReset::Rescale`]).
    pub scaler_remakes: u32,
}

impl TemporalStats {
    /// The last recorded frame's jitter in scene pixels, x right and y down.
    pub fn jitter(&self) -> [f32; 2] {
        jitter(u64::from(self.jitter_index), self.jitter_phases)
    }
}

/// What the resolve reads (see the module docs): the inputs an external upscaler would take in
/// its place. Textures are the frame graph's, at the scene's size.
#[derive(Clone, Copy, Debug)]
pub(crate) struct TemporalInputs {
    /// HDR scene color, linear, before bloom and grading.
    pub color: TextureId,
    /// The scene prepass's depth (reverse-Z).
    pub depth: TextureId,
    /// The scene prepass's velocity, in texture coordinates; 0 where no geometry is.
    pub velocity: TextureId,
    /// What the responsive mask is made from, each pixel's reactivity (characters' where a
    /// character is the nearest surface and lines' where an outline hull is): the character
    /// prepass's depth, characters alone,
    pub characters: TextureId,
    /// and the scene prepass's outline mask, 1 where an outline hull is the nearest surface.
    pub outlines: TextureId,
}

/// What one frame's resolve writes beside the history (M6 F6).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) enum ResolveFrame {
    /// Nothing: the reactivity worked out inline, no effects drawing over the resolve itself.
    Inline,
    /// The display frame ([`display_desc`]), the history's twin that effects draw over.
    Display(TextureId),
    /// The measurement arm ([`ResolveOutputs::Separate`]): the mask pass writes this mask
    /// ([`responsive_desc`]) first, and the resolve reads it.
    Masked(TextureId),
}

/// The persistent textures one frame's graph imports (see [`TemporalTextures::import`]).
#[derive(Clone, Copy, Debug)]
pub(crate) struct TemporalTargets {
    /// This frame's kept depth, which the next frame reads as its last: the scene prepass's
    /// depth target, outline hulls included.
    pub depth: TextureId,
    /// Last frame's kept depth (this frame's after a reset, unread then).
    previous_depth: TextureId,
    /// Last frame's resolved frame.
    history: TextureId,
    /// This frame's resolved frame, which post reads and the next frame takes as its history: under MetalFX its
    /// output, which no frame reads back (the scaler keeps its history to itself).
    pub output: TextureId,
    /// MetalFX's exposure (M6 W17a), 1 × 1; `None` under the resolve.
    exposure: Option<TextureId>,
}

impl TemporalTargets {
    /// Last frame's resolved frame, which screen-space reflections read (M6 W10): stale after a reset, when they
    /// read none of it.
    pub(crate) fn last(&self) -> TextureId {
        self.history
    }

    /// The history this frame writes, which nothing drawn after the resolve may draw into: `None` under MetalFX,
    /// whose output is no history.
    pub(crate) fn history(&self) -> Option<TextureId> {
        self.exposure.is_none().then_some(self.output)
    }
}

/// The resolve's constants (WGSL `TemporalUniforms` in `shaders/temporal.wgsl`, group 0).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct TemporalUniforms {
    /// xy: the scene's size in pixels; zw: reciprocals.
    pub input_size: [f32; 4],
    /// xy: the output's size in pixels; zw: reciprocals.
    pub output_size: [f32; 4],
    /// xy: the jitter in scene pixels; z: the filter's sharpness; w: the depth margin.
    pub jitter: [f32; 4],
    /// This frame's unjittered clip space to the last frame's.
    pub previous_clip_from_clip: [[f32; 4]; 4],
    /// x: exposure; y: 1 drops the history; z, w: the history's cap still and moving.
    pub history: [f32; 4],
    /// x: the moving cap's speed; y: characters' reactivity; z, w: clip γ, and responsive.
    pub response: [f32; 4],
    /// x: lines' reactivity; y: the reactivity above which a pixel is a line's; z: 1 when the
    /// camera moved.
    pub outlines: [f32; 4],
}

fn size_and_reciprocal((width, height): (u32, u32)) -> [f32; 4] {
    let (width, height) = (width as f32, height as f32);
    [width, height, width.recip(), height.recip()]
}

/// A texture kept across frames.
#[derive(Debug)]
struct Persistent {
    /// Kept so the texture lives as long as its view.
    _texture: wgpu::Texture,
    /// What passes sample: a depth with a stencil's depth aspect alone (M6 F5), else the whole texture.
    view: wgpu::TextureView,
    /// What passes draw into: the whole texture.
    whole: wgpu::TextureView,
    size: (u32, u32),
}

impl Persistent {
    /// A texture its pass writes as `usage` (a storage texture or an attachment), which later
    /// passes sample and tools and tests can copy.
    fn new(
        device: &wgpu::Device,
        label: &'static str,
        (width, height): (u32, u32),
        format: wgpu::TextureFormat,
        usage: wgpu::TextureUsages,
    ) -> Self {
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some(label),
            size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format,
            // Copyable, as the prepass targets are.
            usage: usage | wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_SRC,
            view_formats: &[],
        });
        let whole = texture.create_view(&wgpu::TextureViewDescriptor::default());
        let view = if format.has_stencil_aspect() {
            texture.create_view(&wgpu::TextureViewDescriptor {
                aspect: wgpu::TextureAspect::DepthOnly,
                ..Default::default()
            })
        } else {
            whole.clone()
        };
        Self { _texture: texture, view, whole, size: (width, height) }
    }
}

/// The history and kept-depth pairs.
#[derive(Debug, Default)]
pub(crate) struct TemporalTextures {
    /// Resolved frames, at the output's size.
    history: [Option<Persistent>; 2],
    /// Depths at the scene's size ([`TemporalTargets::depth`]).
    depth: [Option<Persistent>; 2],
    /// Which of each pair this frame writes; the other holds last frame's.
    write: usize,
    /// Whether the other of each pair holds the last recorded frame's.
    previous: bool,
    /// MetalFX's output and exposure (M6 W17a), in the history's place: no history pair is made, and one kept
    /// depth (the first of the pair) serves every frame.
    external: Option<ExternalTextures>,
}

/// MetalFX's persistent textures (M6 W17a).
#[derive(Debug)]
struct ExternalTextures {
    /// The scaler's output, at the output's size, `Rgba16Float`: made by wgpu and cleared once by a wgpu pass, since
    /// wgpu-core can't see the scaler's raw writes and would zero a texture it thinks unwritten before post reads
    /// it. Effects draw over it, as they do over the display frame: the scaler keeps its own history.
    output: Option<Persistent>,
    /// 1 × 1 [`EXPOSURE_FORMAT`]: the exposure post applies this frame, which MetalFX multiplies its input by for
    /// its own tone mapping (auto exposure is off and the pre-exposure 1). Cleared to the value by a wgpu pass,
    /// only on a frame where it changed. V4's eye adaptation will write it there.
    exposure: Persistent,
}

impl TemporalTextures {
    /// Imports this frame's textures into `graph`.
    pub(crate) fn import<'f>(&'f self, graph: &mut FrameGraph<'f>, reset: bool) -> TemporalTargets {
        if let Some(external) = &self.external {
            let kept = self.depth[0].as_ref().expect("`begin` makes this frame's textures");
            let depth = graph.import_depth_stencil("kept depth", &kept.view, &kept.whole);
            let output = external.output.as_ref().expect("`begin` makes this frame's textures");
            let output = graph.import_texture("metal fx output", &output.view);
            let exposure = Some(graph.import_texture("metal fx exposure", &external.exposure.view));
            return TemporalTargets { depth, previous_depth: depth, history: output, output, exposure };
        }
        let read = 1 - self.write;
        let view = |pair: &'f [Option<Persistent>; 2], slot: usize| {
            &pair[slot].as_ref().expect("`begin` makes this frame's textures").view
        };
        let kept = self.depth[self.write].as_ref().expect("`begin` makes this frame's textures");
        let depth = graph.import_depth_stencil("kept depth", &kept.view, &kept.whole);
        // After a reset nothing reads last frame's depth; this frame's stands in for the binding.
        let previous_depth = match &self.depth[read] {
            Some(previous) if !reset => graph.import_texture("previous kept depth", &previous.view),
            _ => depth,
        };
        TemporalTargets {
            depth,
            previous_depth,
            history: graph.import_texture("history", view(&self.history, read)),
            output: graph.import_texture("resolved", view(&self.history, self.write)),
            exposure: None,
        }
    }
}

/// The most textures a pass of temporal AA binds in group 1: the resolve writing the display frame.
const MAX_BINDINGS: usize = 9;

/// The resolve's pipelines, layouts and constants.
#[derive(Debug)]
pub(crate) struct TemporalPasses {
    device: wgpu::Device,
    builds: PipelineBuilds,
    arm: Arm,
    /// The arm's pipelines' layouts, in [`TemporalPipelines`]' order, which rebuilt pipelines keep.
    pipeline_layouts: Vec<wgpu::PipelineLayout>,
    pipelines: TemporalPipelines,
    /// Their group 1's.
    group_layouts: Vec<wgpu::BindGroupLayout>,
    uniform_buffer: wgpu::Buffer,
    /// Group 0: the constants and the sampler.
    shared: wgpu::BindGroup,
    /// Group 1 of each pipeline, one per write slot: the persistent textures alternate.
    groups: [[CachedBindGroup<MAX_BINDINGS>; 2]; 2],
    /// What the last `begin` computed for the uploads.
    uniforms: TemporalUniforms,
    /// MetalFX's scaler (M6 W17a), made for the scene and output sizes at the first frame that needs it, and
    /// what `begin` decided for its frame.
    scaler: Option<TemporalScaler>,
    /// The sizes, scene then output, MetalFX last refused a scaler for: not asked again until they change.
    refused: Option<((u32, u32), (u32, u32))>,
    external: ExternalFrame,
}

/// Which pipelines a [`Temporal`] builds: the resolve's, laid out as [`ResolveOutputs`] says, or MetalFX's inputs
/// pass (M6 W17a).
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Arm {
    Resolve(ResolveOutputs),
    MetalFx,
}

/// What [`Temporal::begin`] decided for MetalFX's frame.
#[derive(Clone, Copy, Debug, Default)]
struct ExternalFrame {
    /// The jitter as MetalFX takes it, in scene pixels.
    jitter: [f32; 2],
    /// What MetalFX multiplies the motion by: texture coordinates `uv_now - uv_prev` to scene pixels toward where
    /// the pixel was.
    motion_scale: [f32; 2],
    reset: bool,
    /// The output was made this frame, so a wgpu pass clears it first.
    clear_output: bool,
    /// An output made for a frame that never ran, still to clear.
    unclear: bool,
    /// A retained scaler whose first frame never ran still needs a reset.
    fresh_scaler: bool,
    /// The exposure to write this frame, where it changed.
    exposure: Option<f32>,
    /// The exposure last written, which the texture holds.
    written_exposure: Option<f32>,
}

/// The arm's two pipelines, from the `temporal` program.
#[derive(Debug)]
pub(crate) enum TemporalPipelines {
    /// [`ResolveOutputs::Inline`]: the resolve, and the resolve that writes the display frame too.
    Inline { resolve: wgpu::ComputePipeline, display: wgpu::ComputePipeline },
    /// [`ResolveOutputs::Separate`]: the responsive mask's pass, and the resolve that reads it.
    Separate { mask: wgpu::RenderPipeline, resolve: wgpu::ComputePipeline },
    /// [`TemporalUpscaler::MetalFx`] (M6 W17a): its inputs pass alone. MetalFX's scaler is no wgpu pipeline, and
    /// neither resolve is built.
    External { inputs: wgpu::RenderPipeline },
}

impl TemporalPipelines {
    /// How many there are, for [`Renderer::set_shader_sources`](crate::Renderer::set_shader_sources)'s count:
    /// two in either of the resolve's arms, one under MetalFX.
    pub(crate) fn count(&self) -> u32 {
        match self {
            Self::Inline { .. } | Self::Separate { .. } => 2,
            Self::External { .. } => 1,
        }
    }

    /// The arm's pipelines, from `module` on `layouts` (in the variants' order), built where `on` says.
    fn new(
        device: &wgpu::Device,
        module: &wgpu::ShaderModule,
        layouts: &[wgpu::PipelineLayout],
        builds: &PipelineBuilds,
        (arm, on): (Arm, BuildOn),
    ) -> Self {
        let resolve = |label, layout, entry_point| {
            builds.compute(
                device,
                PipelineFamily::Temporal,
                &wgpu::ComputePipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    module,
                    entry_point: Some(entry_point),
                    // The tile loads cover every tap before the barrier. Zeroing the tile
                    // would make the workgroup wait for one thread to clear it first.
                    compilation_options: wgpu::PipelineCompilationOptions {
                        zero_initialize_workgroup_memory: false,
                        ..Default::default()
                    },
                    cache: builds.cache(),
                },
            )
        };
        // One fullscreen triangle's pipeline, writing `targets`.
        let fullscreen = |label, layout, entry_point, targets: &[Option<wgpu::ColorTargetState>]| {
            builds.render(
                device,
                PipelineFamily::Temporal,
                &wgpu::RenderPipelineDescriptor {
                    label: Some(label),
                    layout: Some(layout),
                    vertex: wgpu::VertexState {
                        module,
                        entry_point: Some("vs_fullscreen"),
                        compilation_options: Default::default(),
                        buffers: &[],
                    },
                    primitive: wgpu::PrimitiveState::default(),
                    depth_stencil: None,
                    multisample: wgpu::MultisampleState::default(),
                    fragment: Some(wgpu::FragmentState {
                        module,
                        entry_point: Some(entry_point),
                        compilation_options: Default::default(),
                        targets,
                    }),
                    multiview_mask: None,
                    cache: builds.cache(),
                },
            )
        };
        let target =
            |format| Some(wgpu::ColorTargetState { format, blend: None, write_mask: wgpu::ColorWrites::ALL });
        // An arm's two at once where `on` says (M6 Z1d).
        let [history, display, masked] = RESOLVE_ENTRIES;
        match arm {
            Arm::Resolve(ResolveOutputs::Inline) => {
                let (resolve, display) = on.join(
                    || resolve(RESOLVE_PASS, &layouts[0], history),
                    || resolve(DISPLAY_PIPELINE, &layouts[1], display),
                );
                Self::Inline { resolve, display }
            }
            Arm::Resolve(ResolveOutputs::Separate) => {
                let (mask, resolve) = on.join(
                    || fullscreen(MASK_PASS, &layouts[0], "fs_responsive_mask", &[target(RESPONSIVE_FORMAT)]),
                    || resolve(RESOLVE_PASS, &layouts[1], masked),
                );
                Self::Separate { mask, resolve }
            }
            Arm::MetalFx => Self::External {
                inputs: fullscreen(
                    INPUTS_PASS,
                    &layouts[0],
                    "fs_upscaler_inputs",
                    &[target(RESPONSIVE_FORMAT), target(MOTION_FORMAT)],
                ),
            },
        }
    }
}

/// The display resolve's pipeline label (its pass is the resolve's, `taa`).
const DISPLAY_PIPELINE: &str = "taa display";

/// Temporal AA's persistent state (see the module docs).
#[derive(Debug)]
pub(crate) struct Temporal {
    textures: TemporalTextures,
    passes: TemporalPasses,
    /// The kept depths' format: the scene's, with the main pass's tie bit where it may test `Equal`
    /// against the prepass's (M6 F5, `pipelines::scene_depth_format`).
    depth_format: wgpu::TextureFormat,
    /// Frames begun since the renderer was created: the jitter's index.
    frames: u64,
    stats: TemporalStats,
    /// What [`Self::begin`] last found, for [`Self::frame_lost`].
    before: Before,
}

/// The state [`Temporal::begin`] moves on.
#[derive(Clone, Copy, Debug, Default)]
struct Before {
    write: usize,
    /// No more than the frame found: never for a frame that made new, empty histories.
    previous: bool,
    frames: u64,
    stats: TemporalStats,
    /// MetalFX's exposure as the texture held it (M6 W17a).
    written_exposure: Option<f32>,
    /// The scaler had no submitted history yet.
    fresh_scaler: bool,
}

/// What [`Temporal::begin`] decided for a frame.
#[derive(Clone, Copy, Debug, PartialEq)]
pub(crate) struct TemporalFrame {
    /// The projection's jitter in scene pixels, x right and y down.
    pub jitter: [f32; 2],
    /// The proximity fade's dither turn ([`fade_turn`]).
    pub fade_turn: f32,
    pub reset: Option<HistoryReset>,
}

/// Frames in the proximity fade's dither cycle (M1 C7): one per threshold of its 4 × 4 matrix.
pub const FADE_TURNS: u32 = 16;

/// The proximity fade's dither turn in `frame` (M1 C7, `fade_threshold` in `frame.wgsl`): the
/// radical inverse of the frame in a [`FADE_TURNS`]-frame cycle, so over a cycle every pixel
/// takes each of the matrix's sixteen thresholds once, in an order that spreads them evenly, and
/// the history blends them into the fade with no pattern left. Its own cycle rather than the
/// jitter's: the jitter has eight phases at native resolution, and Halton's x over them turns
/// unevenly (its eighth is a sixteenth off), which left a faint screen door.
pub fn fade_turn(frame: u64) -> f32 {
    halton((frame % u64::from(FADE_TURNS)) as u32, 2)
}

impl Temporal {
    /// Temporal AA with `outputs`' pipelines built from `sources`, keeping depths in `depth_format`, upscaled by
    /// `upscaler` (what runs on the device: [`TemporalUpscaler::on`]), which fell back from what was asked for
    /// `fallback`'s reason, if it did.
    pub(crate) fn new(
        device: &wgpu::Device,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
        (outputs, depth_format): (ResolveOutputs, wgpu::TextureFormat),
        (upscaler, fallback): (TemporalUpscaler, Option<UpscalerFallback>),
    ) -> Self {
        let arm = match upscaler {
            TemporalUpscaler::Taau => Arm::Resolve(outputs),
            TemporalUpscaler::MetalFx => Arm::MetalFx,
        };
        let external = (arm == Arm::MetalFx).then(|| ExternalTextures {
            output: None,
            exposure: Persistent::new(
                device,
                "metal fx exposure",
                (1, 1),
                EXPOSURE_FORMAT,
                wgpu::TextureUsages::RENDER_ATTACHMENT,
            ),
        });
        Self {
            textures: TemporalTextures { external, ..TemporalTextures::default() },
            passes: TemporalPasses::new(device, builds, sources, arm),
            depth_format,
            frames: 0,
            stats: TemporalStats { enabled: true, upscaler, fallback, ..TemporalStats::default() },
            before: Before::default(),
        }
    }

    /// Its pipelines, to build again from new sources (see [`TemporalPasses::rebuild`]).
    pub(crate) fn rebuild(&self) -> Step<TemporalPipelines> {
        self.passes.rebuild()
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: TemporalPipelines) {
        self.passes.pipelines = pipelines;
    }

    /// Starts a frame whose scene is `input` pixels and output `output`: picks the jitter, makes
    /// the persistent textures fit, decides whether the history carries over, and computes the
    /// constants. `cut` is the view's camera cut; `exposure` post's multiplier;
    /// `previous_clip_from_clip` from [`previous_clip_from_clip`].
    pub(crate) fn begin(
        &mut self,
        input: (u32, u32),
        output: (u32, u32),
        cut: bool,
        exposure: f32,
        previous_clip_from_clip: Mat4,
    ) -> TemporalFrame {
        let device = &self.passes.device;
        let textures = &mut self.textures;
        let (write, frames, stats) = (textures.write, self.frames, self.stats);
        // MetalFX keeps no history of ours and reads no last depth: one kept depth serves every frame.
        let external = textures.external.is_some();
        textures.write = if external { 0 } else { 1 - textures.write };
        let resized = match &mut textures.external {
            Some(ExternalTextures { output: kept, .. }) => {
                let resized = kept.as_ref().is_none_or(|kept| kept.size != output);
                if resized {
                    let usage = wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::STORAGE_BINDING;
                    *kept = Some(Persistent::new(device, "metal fx output", output, HISTORY_FORMAT, usage));
                }
                resized
            }
            None => {
                let resized =
                    textures.history.iter().any(|history| history.as_ref().is_none_or(|h| h.size != output));
                if resized {
                    let usage = wgpu::TextureUsages::STORAGE_BINDING;
                    textures.history = std::array::from_fn(|_| {
                        Some(Persistent::new(device, "history", output, HISTORY_FORMAT, usage))
                    });
                }
                resized
            }
        };
        let depth = &mut textures.depth[textures.write];
        if depth.as_ref().is_none_or(|depth| depth.size != input) {
            let usage = wgpu::TextureUsages::RENDER_ATTACHMENT;
            *depth = Some(Persistent::new(device, "kept depth", input, self.depth_format, usage));
        }
        let mut reset = history_reset(textures.previous, resized, cut);
        let mut remade = false;
        let mut fresh_scaler = self.passes.external.fresh_scaler;
        if external {
            let scaler = &mut self.passes.scaler;
            let fits = scaler.as_ref().is_some_and(|scaler| scaler.desc().input_size == input);
            // Under the same output a new scene size is a render-scale step: `Quality` holds the scale still under
            // MetalFX, so only one set by hand gets here, and it starts the scaler over.
            if !fits && scaler.is_some() && reset.is_none() {
                reset = Some(HistoryReset::Rescale);
                remade = true;
                static WARNED: AtomicBool = AtomicBool::new(false);
                if !WARNED.swap(true, Ordering::Relaxed) {
                    tracing::warn!(
                        target: LOG_TARGET,
                        ?input,
                        ?output,
                        "the render scale stepped under MetalFX, whose textures are fixed-size: its scaler starts over"
                    );
                }
            }
            let refused = self.passes.refused == Some((input, output));
            if !refused
                && (!fits || scaler.as_ref().is_some_and(|scaler| scaler.desc().output_size != output))
            {
                *scaler = make_scaler(device, input, output, self.depth_format);
                fresh_scaler = scaler.is_some();
                self.passes.refused = scaler.is_none().then_some((input, output));
            }
            if fresh_scaler && reset.is_none() {
                reset = Some(HistoryReset::Rescale);
                remade = true;
            }
        }
        let scaler_cost = self.passes.scaler.as_ref().map(TemporalScaler::cost).unwrap_or_default();
        let written_exposure = self.passes.external.written_exposure;
        self.before = Before {
            write,
            previous: textures.previous && !resized,
            frames,
            stats,
            written_exposure,
            fresh_scaler,
        };
        textures.previous = true;

        let phases = jitter_phases(input.1, output.1);
        let index = (self.frames % u64::from(phases)) as u32;
        let jitter = jitter(self.frames, phases);
        let fade_turn = fade_turn(self.frames);
        self.frames += 1;
        let (character, outline) =
            (stored_reactivity(CHARACTER_REACTIVITY), stored_reactivity(OUTLINE_REACTIVITY));

        self.passes.uniforms = TemporalUniforms {
            input_size: size_and_reciprocal(input),
            output_size: size_and_reciprocal(output),
            jitter: [jitter[0], jitter[1], tuning::FILTER_SHARPNESS, tuning::DEPTH_MARGIN],
            previous_clip_from_clip: previous_clip_from_clip.to_cols_array_2d(),
            history: [
                exposure,
                if reset.is_some() { 1.0 } else { 0.0 },
                tuning::HISTORY_STILL,
                tuning::HISTORY_MOVING,
            ],
            response: [tuning::MOVING_SPEED, character, tuning::CLIP_GAMMA, tuning::RESPONSIVE_CLIP_GAMMA],
            outlines: [
                outline,
                0.5 * (CHARACTER_REACTIVITY + OUTLINE_REACTIVITY),
                if previous_clip_from_clip == Mat4::IDENTITY { 0.0 } else { 1.0 },
                0.0,
            ],
        };
        if external {
            let ExternalFrame { written_exposure, .. } = self.passes.external;
            // Velocity is `uv_now - uv_prev` in texture coordinates, and MetalFX takes the way back to where the
            // pixel was, in scene pixels; its jitter is the projection's, in scene pixels, as `jitter` gives it.
            // Of the four pairs of signs, these draw the GPU tests' moving camera closest to 4× MSAA (a mean
            // difference of 4.9 code values against 6.0 to 7.5) and the still stars steadiest.
            self.passes.external = ExternalFrame {
                jitter,
                motion_scale: [-(input.0 as f32), -(input.1 as f32)],
                reset: reset.is_some(),
                clear_output: resized || self.passes.external.unclear,
                unclear: false,
                fresh_scaler: false,
                exposure: (written_exposure != Some(exposure)).then_some(exposure),
                written_exposure: Some(exposure),
            };
        }
        self.stats = TemporalStats {
            enabled: true,
            input_size: input,
            output_size: output,
            jitter_index: index,
            jitter_phases: phases,
            resets: self.stats.resets + u32::from(reset.is_some()),
            reset,
            scaler: scaler_cost,
            scaler_remakes: self.stats.scaler_remakes + u32::from(remade),
            fallback: if external {
                self.passes.scaler.is_none().then_some(UpscalerFallback::Refused)
            } else {
                self.stats.fallback
            },
            ..self.stats
        };
        TemporalFrame { jitter, fade_turn, reset }
    }

    /// The frame [`Self::begin`] started never ran, so it wrote nothing: the frames after read the
    /// history of the last one that did, at the jitter's place after it. Textures it made for a
    /// new size stay, since sizes are checked again; they hold nothing to read.
    pub(crate) fn frame_lost(&mut self) {
        let Before { write, previous, frames, stats, written_exposure, fresh_scaler } = self.before;
        (self.textures.write, self.textures.previous) = (write, previous);
        (self.frames, self.stats) = (frames, stats);
        // MetalFX's textures: the exposure as it was, and an output made for the lost frame still to clear.
        let lost = self.passes.external;
        self.passes.external = ExternalFrame {
            written_exposure,
            fresh_scaler,
            unclear: lost.clear_output,
            ..ExternalFrame::default()
        };
    }

    /// The textures this frame imports, and the passes it records, borrowed apart.
    pub(crate) fn split_for_record(&mut self) -> (&TemporalTextures, &mut TemporalPasses) {
        (&self.textures, &mut self.passes)
    }

    /// The history the last recorded frame wrote, for tests that read its accumulation weight.
    #[cfg(test)]
    pub(crate) fn history(&self) -> &wgpu::Texture {
        &self.textures.history[self.textures.write].as_ref().expect("a frame was recorded")._texture
    }

    pub(crate) fn stats(&self) -> TemporalStats {
        self.stats
    }
}

/// MetalFX's scaler for a scene of `input` pixels into an output of `output`, on the kept depth's `depth_format`;
/// `None`, with an error logged, if MetalFX refuses it: the frame then draws no upscale, and post reads MetalFX's
/// output as it was, black if it is new, or the last frame MetalFX drew, the effects after the resolve drawn over
/// it once more ([`UpscalerFallback::Refused`]). The sizes are remembered, so a refusal is asked and logged once.
fn make_scaler(
    device: &wgpu::Device,
    input: (u32, u32),
    output: (u32, u32),
    depth_format: wgpu::TextureFormat,
) -> Option<TemporalScaler> {
    let sampled = |format, usage: wgpu::TextureUsages| ScalerTexture {
        format,
        usage: usage | wgpu::TextureUsages::TEXTURE_BINDING,
    };
    let attachment = wgpu::TextureUsages::RENDER_ATTACHMENT;
    let desc = TemporalScalerDesc {
        input_size: input,
        output_size: output,
        color: sampled(SCENE_COLOR_FORMAT, attachment),
        depth: sampled(depth_format, attachment | wgpu::TextureUsages::COPY_SRC),
        motion: sampled(MOTION_FORMAT, attachment),
        reactive: sampled(RESPONSIVE_FORMAT, attachment | wgpu::TextureUsages::COPY_SRC),
        output: sampled(
            HISTORY_FORMAT,
            attachment | wgpu::TextureUsages::STORAGE_BINDING | wgpu::TextureUsages::COPY_SRC,
        ),
    };
    match TemporalScaler::new(device, &desc) {
        Ok(scaler) => {
            let cost = scaler.cost();
            tracing::debug!(
                target: LOG_TARGET,
                ?input,
                ?output,
                creation = ?cost.creation,
                bytes = cost.bytes,
                "MetalFX's temporal scaler made"
            );
            Some(scaler)
        }
        Err(error) => {
            tracing::error!(target: LOG_TARGET, ?input, ?output, %error, "MetalFX made no temporal scaler");
            None
        }
    }
}

/// Whether, and why, a frame drops its history: with no previous frame, at a new output size or
/// on a camera cut.
fn history_reset(previous: bool, resized: bool, cut: bool) -> Option<HistoryReset> {
    if !previous {
        Some(HistoryReset::Start)
    } else if resized {
        Some(HistoryReset::Resize)
    } else if cut {
        Some(HistoryReset::Cut)
    } else {
        None
    }
}

impl TemporalPasses {
    fn new(device: &wgpu::Device, builds: &PipelineBuilds, sources: &ShaderSources, arm: Arm) -> Self {
        use wgpu::ShaderStages as S;
        let entry =
            |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
        let texture = |binding, visibility, sample_type| {
            let ty = wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            };
            entry(binding, visibility, ty)
        };
        let written = |binding| {
            let ty = wgpu::BindingType::StorageTexture {
                access: wgpu::StorageTextureAccess::WriteOnly,
                format: HISTORY_FORMAT,
                view_dimension: wgpu::TextureViewDimension::D2,
            };
            entry(binding, S::COMPUTE, ty)
        };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let depth = wgpu::TextureSampleType::Depth;
        // Read through the nearest sampler (or `textureLoad`); the history alone is filtered.
        let loaded = wgpu::TextureSampleType::Float { filterable: false };
        let filtered = wgpu::TextureSampleType::Float { filterable: true };
        let both = S::FRAGMENT | S::COMPUTE;
        let uniforms = wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size_of::<TemporalUniforms>() as u64),
        };
        let linear = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering);
        let nearest = wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering);
        let shared_layout = layout(
            "temporal",
            &[entry(0, both, uniforms), entry(1, both, linear), entry(2, S::COMPUTE, nearest)],
        );
        // The resolve's bindings 0 to 6, whose 3 is the character prepass's depth inline and the mask
        // in the measurement arm; inline, 7 is the outline mask and the display resolve's 8 its output.
        let resolve = |reactivity: wgpu::TextureSampleType| {
            [
                texture(0, S::COMPUTE, loaded),
                texture(1, S::COMPUTE, depth),
                texture(2, S::COMPUTE, loaded),
                texture(3, S::COMPUTE, reactivity),
                texture(4, S::COMPUTE, filtered),
                texture(5, S::COMPUTE, depth),
                written(6),
                texture(7, S::COMPUTE, loaded),
                written(8),
            ]
        };
        // The mask pass's textures, which MetalFX's inputs pass reads too, with the velocity.
        let mask = [
            texture(0, S::FRAGMENT, depth),
            texture(1, S::FRAGMENT, depth),
            texture(2, S::FRAGMENT, loaded),
            texture(3, S::FRAGMENT, loaded),
        ];
        let (names, group_layouts): (&[&str], Vec<_>) = match arm {
            Arm::Resolve(ResolveOutputs::Inline) => {
                let entries = resolve(depth);
                (
                    &[RESOLVE_PASS, DISPLAY_PIPELINE],
                    vec![layout(RESOLVE_PASS, &entries[..8]), layout(DISPLAY_PIPELINE, &entries)],
                )
            }
            Arm::Resolve(ResolveOutputs::Separate) => (
                &[MASK_PASS, RESOLVE_PASS],
                vec![layout(MASK_PASS, &mask[..3]), layout(RESOLVE_PASS, &resolve(loaded)[..7])],
            ),
            Arm::MetalFx => (&[INPUTS_PASS], vec![layout(INPUTS_PASS, &mask)]),
        };
        let pipeline_layouts = names
            .iter()
            .zip(&group_layouts)
            .map(|(name, group)| {
                device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                    label: Some(name),
                    bind_group_layouts: &[Some(&shared_layout), Some(group)],
                    immediate_size: 0,
                })
            })
            .collect::<Vec<_>>();
        let module = shaders::module(device, Program::Temporal, sources);
        let on = BuildOn::sources(!sources.is_compiled_in());
        let pipelines = TemporalPipelines::new(device, &module, &pipeline_layouts, builds, (arm, on));
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("temporal uniforms"),
            size: size_of::<TemporalUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // Both clamp to the edge (the default address mode).
        let linear = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("temporal linear clamp"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let nearest = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("temporal nearest clamp"),
            ..Default::default()
        });
        let shared = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("temporal"),
            layout: &shared_layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: uniform_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(&linear) },
                wgpu::BindGroupEntry { binding: 2, resource: wgpu::BindingResource::Sampler(&nearest) },
            ],
        });
        Self {
            device: device.clone(),
            builds: builds.clone(),
            arm,
            pipeline_layouts,
            pipelines,
            group_layouts,
            uniform_buffer,
            shared,
            groups: Default::default(),
            uniforms: TemporalUniforms::default(),
            scaler: None,
            refused: None,
            external: ExternalFrame::default(),
        }
    }

    /// The pipelines, to build again from new sources on the layouts they had (off the frame
    /// thread: `shader_builds`), for the renderer to keep if every rebuilt pipeline is valid.
    fn rebuild(&self) -> Step<TemporalPipelines> {
        let (device, layouts, builds, arm) =
            (self.device.clone(), self.pipeline_layouts.clone(), self.builds.clone(), self.arm);
        Box::new(move |sources, _| {
            let module = shaders::module(&device, Program::Temporal, sources);
            let on = BuildOn::sources(!sources.is_compiled_in());
            TemporalPipelines::new(&device, &module, &layouts, &builds, (arm, on))
        })
    }

    /// The constants for this frame, and the buffer the frame's uploads write them to.
    pub(crate) fn uniforms(&self) -> (TemporalUniforms, &wgpu::Buffer) {
        (self.uniforms, &self.uniform_buffer)
    }

    /// Whether MetalFX runs in the resolve's place (M6 W17a): the renderer then asks for no display frame, since
    /// effects draw over MetalFX's output, which is no history.
    pub(crate) fn is_external(&self) -> bool {
        self.arm == Arm::MetalFx
    }

    /// Adds the frame's resolve, a compute pass, from `inputs` and last frame's history and depth
    /// into `targets.output`, and whatever `frame` asks of it beside the history: the display frame
    /// too, or (the measurement arm) the responsive mask's pass first, whose draw counts in
    /// `counter`. `slot` is the frame's write slot ([`TemporalTextures::write_slot`]), which picks
    /// the bind groups for its textures.
    ///
    /// # Panics
    ///
    /// If `frame` isn't one this renderer's arm draws: a mask without the measurement arm, or no
    /// mask, or a display frame, with it.
    #[expect(clippy::too_many_arguments, reason = "the passes' inputs, targets and counts")]
    pub(crate) fn record<'f>(
        &'f mut self,
        graph: &mut FrameGraph<'f>,
        inputs: TemporalInputs,
        targets: TemporalTargets,
        frame: ResolveFrame,
        slot: usize,
        labels: bool,
        counter: &'f Counter,
    ) {
        let Self {
            ref device,
            ref pipelines,
            ref group_layouts,
            ref shared,
            ref mut groups,
            ref mut scaler,
            external,
            ..
        } = *self;
        let [first, second] = groups;
        // The inline arm's two resolves take frames in turn: the one this frame doesn't run lets its
        // cached groups go, so they hold no texture the pool has given up (a display frame after the
        // last effect, a scene set left behind by a scale step), as post's focus groups do. The arm
        // runs both of its pipelines every frame.
        match frame {
            ResolveFrame::Inline => *second = Default::default(),
            ResolveFrame::Display(_) => *first = Default::default(),
            ResolveFrame::Masked(_) => {}
        }
        let (first, second) = (&mut first[slot], &mut second[slot]);
        let first_layout = &group_layouts[0];
        let second_layout = group_layouts.last().expect("every arm has a layout");
        let TemporalInputs { color, depth, velocity, characters, outlines } = inputs;
        let TemporalTargets { history, previous_depth, output, exposure, .. } = targets;
        match (pipelines, frame) {
            (TemporalPipelines::Inline { resolve: pipeline, .. }, ResolveFrame::Inline) => {
                let textures =
                    [color, depth, velocity, characters, history, previous_depth, output, outlines];
                let pass = Resolve { device, pipeline, layout: first_layout, shared, group: first, labels };
                pass.add(graph, textures, &[6]);
            }
            (TemporalPipelines::Inline { display: pipeline, .. }, ResolveFrame::Display(display)) => {
                let textures =
                    [color, depth, velocity, characters, history, previous_depth, output, outlines, display];
                let pass = Resolve { device, pipeline, layout: second_layout, shared, group: second, labels };
                pass.add(graph, textures, &[6, 8]);
            }
            (
                TemporalPipelines::Separate { mask: mask_pipeline, resolve: pipeline },
                ResolveFrame::Masked(mask),
            ) => {
                let pass = graph.add_pass(MASK_PASS).read(characters).read(depth).read(outlines);
                pass.write(mask).record(move |ctx| {
                    let label = labels.then_some(MASK_PASS);
                    let views = [ctx.view(characters), ctx.view(depth), ctx.view(outlines)];
                    let group = first.get(device, label, first_layout, &views);
                    draw_fullscreen(ctx, label, mask, mask_pipeline, shared, group);
                    counter.add(&PassCounts::fullscreen());
                });
                let textures = [color, depth, velocity, mask, history, previous_depth, output];
                let pass = Resolve { device, pipeline, layout: second_layout, shared, group: second, labels };
                pass.add(graph, textures, &[6]);
            }
            (TemporalPipelines::External { inputs: pipeline }, ResolveFrame::Inline) => {
                let exposure = exposure.expect("MetalFX's targets have its exposure");
                let size = graph.size(depth);
                let reactive = graph.create_texture("reactive mask", responsive_desc(size));
                let motion = graph.create_texture("upscaler motion", motion_desc(size));
                let pass =
                    graph.add_pass(INPUTS_PASS).read(characters).read(depth).read(outlines).read(velocity);
                pass.write(reactive).write(motion).record(move |ctx| {
                    let label = labels.then_some(INPUTS_PASS);
                    let views =
                        [ctx.view(characters), ctx.view(depth), ctx.view(outlines), ctx.view(velocity)];
                    let group = first.get(device, label, first_layout, &views);
                    let attachment = |texture| {
                        Some(wgpu::RenderPassColorAttachment {
                            view: ctx.view(texture),
                            depth_slice: None,
                            resolve_target: None,
                            ops: wgpu::Operations {
                                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                                store: wgpu::StoreOp::Store,
                            },
                        })
                    };
                    let timestamp_writes = ctx.timestamp_writes();
                    let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                        label,
                        color_attachments: &[attachment(reactive), attachment(motion)],
                        timestamp_writes,
                        ..Default::default()
                    });
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, shared, &[]);
                    pass.set_bind_group(1, group, &[]);
                    pass.draw(0..3, 0..1);
                    counter.add(&PassCounts::fullscreen());
                });
                // The exposure where it changed, and an output made this frame, each cleared to its value by wgpu:
                // wgpu-core then counts them written, where it can't see the scaler's own writes.
                let clears = [(external.exposure, exposure), (external.clear_output.then_some(0.0), output)];
                for (value, texture) in clears {
                    let Some(value) = value else { continue };
                    graph.add_pass(CLEAR_PASS).write(texture).side_effect().record(move |ctx| {
                        let color = wgpu::Color { r: f64::from(value), g: 0.0, b: 0.0, a: 0.0 };
                        ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
                            label: labels.then_some(CLEAR_PASS),
                            color_attachments: &[Some(wgpu::RenderPassColorAttachment {
                                view: ctx.view(texture),
                                depth_slice: None,
                                resolve_target: None,
                                ops: wgpu::Operations {
                                    load: wgpu::LoadOp::Clear(color),
                                    store: wgpu::StoreOp::Store,
                                },
                            })],
                            ..Default::default()
                        });
                    });
                }
                // MetalFX refused this size (logged as its scaler was made): post reads the last output.
                let Some(scaler) = scaler.as_mut() else { return };
                let pass = graph.add_pass(METAL_FX_PASS).raw_encoder().read(color).read(depth).read(reactive);
                pass.read(motion).read(exposure).read(output).write(output).record(move |ctx| {
                    let frame = TemporalScalerFrame {
                        color: ctx.texture(color),
                        depth: ctx.texture(depth),
                        motion: ctx.texture(motion),
                        reactive: ctx.texture(reactive),
                        exposure: ctx.texture(exposure),
                        output: ctx.texture(output),
                        jitter: external.jitter,
                        motion_scale: external.motion_scale,
                        reset: external.reset,
                    };
                    if let Err(error) = scaler.encode(ctx.encoder, &frame) {
                        report_encode(&error);
                    }
                });
            }
            (_, frame) => panic!("the renderer asked {frame:?} of a temporal pass built for {:?}", self.arm),
        }
    }
}

/// A pass that clears one of MetalFX's persistent textures to its value (M6 W17a).
const CLEAR_PASS: &str = "metal fx clear";

/// Logs a frame MetalFX couldn't encode, once a process: its textures are the ones the scaler was made for, so
/// this is a bug.
fn report_encode(error: &MetalFxError) {
    static WARNED: AtomicBool = AtomicBool::new(false);
    if !WARNED.swap(true, Ordering::Relaxed) {
        tracing::error!(target: LOG_TARGET, %error, "MetalFX couldn't encode a frame: post reads the last");
    }
}

/// The resolve's compute pass, on one of its pipelines.
struct Resolve<'f> {
    device: &'f wgpu::Device,
    pipeline: &'f wgpu::ComputePipeline,
    layout: &'f wgpu::BindGroupLayout,
    shared: &'f wgpu::BindGroup,
    group: &'f mut CachedBindGroup<MAX_BINDINGS>,
    labels: bool,
}

impl<'f> Resolve<'f> {
    /// Adds the pass, binding `textures` to group 1 in order: it writes those at `written` (the
    /// first of them the history, whose size it dispatches over) and reads the rest.
    fn add<const N: usize>(self, graph: &mut FrameGraph<'f>, textures: [TextureId; N], written: &[usize]) {
        let (width, height) = graph.size(textures[written[0]]);
        let mut builder = graph.add_pass(RESOLVE_PASS);
        for (index, &texture) in textures.iter().enumerate() {
            builder = if written.contains(&index) { builder.write(texture) } else { builder.read(texture) };
        }
        let Self { device, pipeline, layout, shared, group, labels } = self;
        builder.record(move |ctx| {
            let label = labels.then_some(RESOLVE_PASS);
            let views = textures.map(|texture| ctx.view(texture));
            let group = group.get(device, label, layout, &views);
            let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label,
                timestamp_writes: ctx.compute_timestamp_writes(),
            });
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, shared, &[]);
            pass.set_bind_group(1, group, &[]);
            pass.dispatch_workgroups(width.div_ceil(RESOLVE_TILE[0]), height.div_ceil(RESOLVE_TILE[1]), 1);
        });
    }
}

impl TemporalTextures {
    /// The slot of each pair this frame writes.
    pub(crate) fn write_slot(&self) -> usize {
        self.write
    }
}

/// The measurement arm's responsive mask, a transient at the scene's `size`.
pub(crate) fn responsive_desc((width, height): (u32, u32)) -> TransientDesc {
    TransientDesc {
        width,
        height,
        format: RESPONSIVE_FORMAT,
        sample_count: 1,
        // Copyable like the prepass targets, so tests can read it back.
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING
            | wgpu::TextureUsages::COPY_SRC,
    }
}

/// MetalFX's motion (M6 W17a), a transient at the scene's `size`.
pub(crate) fn motion_desc((width, height): (u32, u32)) -> TransientDesc {
    TransientDesc {
        width,
        height,
        format: MOTION_FORMAT,
        sample_count: 1,
        usage: wgpu::TextureUsages::RENDER_ATTACHMENT | wgpu::TextureUsages::TEXTURE_BINDING,
    }
}

/// The display frame (M6 F6), a transient at the output's `size`: the history's twin, which the
/// resolve writes, effects draw over and post reads.
pub(crate) fn display_desc((width, height): (u32, u32)) -> TransientDesc {
    TransientDesc {
        width,
        height,
        format: HISTORY_FORMAT,
        sample_count: 1,
        usage: wgpu::TextureUsages::STORAGE_BINDING
            | wgpu::TextureUsages::RENDER_ATTACHMENT
            | wgpu::TextureUsages::TEXTURE_BINDING,
    }
}

/// Draws one fullscreen triangle into `output`, every pixel of which it writes.
fn draw_fullscreen(
    ctx: &mut PassContext<'_>,
    label: Option<&str>,
    output: TextureId,
    pipeline: &wgpu::RenderPipeline,
    shared: &wgpu::BindGroup,
    group: &wgpu::BindGroup,
) {
    let timestamp_writes = ctx.timestamp_writes();
    let mut pass = ctx.encoder.begin_render_pass(&wgpu::RenderPassDescriptor {
        label,
        color_attachments: &[Some(wgpu::RenderPassColorAttachment {
            view: ctx.view(output),
            depth_slice: None,
            resolve_target: None,
            // Every pixel is drawn; clearing is still the cheapest load on tilers.
            ops: wgpu::Operations {
                load: wgpu::LoadOp::Clear(wgpu::Color::BLACK),
                store: wgpu::StoreOp::Store,
            },
        })],
        timestamp_writes,
        ..Default::default()
    });
    pass.set_pipeline(pipeline);
    pass.set_bind_group(0, shared, &[]);
    pass.set_bind_group(1, group, &[]);
    pass.draw(0..3, 0..1);
}

#[cfg(test)]
mod gpu_tests;

#[cfg(test)]
mod tests {
    use glam::Vec3;

    use super::*;
    use crate::CameraData;

    #[test]
    fn the_fade_turns_through_every_sixteenth_once_a_cycle() {
        let turns: Vec<f32> = (0..u64::from(FADE_TURNS)).map(fade_turn).collect();
        let mut sixteenths: Vec<u32> = turns.iter().map(|turn| (turn * 16.0) as u32).collect();
        assert!(turns.iter().all(|turn| (turn * 16.0).fract() == 0.0), "{turns:?}");
        sixteenths.sort_unstable();
        assert_eq!(sixteenths, (0..16).collect::<Vec<_>>());
        // Spread: any two frames in a row are half a turn apart, any four a quarter's spacing.
        assert_eq!(turns[..4], [0.0, 0.5, 0.25, 0.75]);
        assert_eq!(fade_turn(u64::from(FADE_TURNS) + 3), turns[3], "a cycle");
    }

    #[test]
    fn jitter_follows_halton_2_3_from_its_second_element() {
        assert_eq!(halton(1, 2), 0.5);
        assert_eq!(halton(6, 2), 0.375);
        assert!((halton(5, 3) - 7.0 / 9.0).abs() < 1e-6);
        assert_eq!(jitter(0, 8), [0.0, 1.0 / 3.0 - 0.5]);
        assert_eq!(jitter(1, 8), [-0.25, 2.0 / 3.0 - 0.5]);
        assert_eq!(jitter(8, 8), jitter(0, 8), "the sequence repeats");
        // Every phase is distinct and inside the pixel.
        for phases in [8, 18, 64] {
            let all: Vec<[f32; 2]> = (0..u64::from(phases)).map(|frame| jitter(frame, phases)).collect();
            for (i, a) in all.iter().enumerate() {
                assert!(a.iter().all(|v| (-0.5..0.5).contains(v)), "{a:?}");
                assert!(all[..i].iter().all(|b| a != b), "phase {i} of {phases} repeats");
            }
            // Its average sits within a sixteenth of a pixel of the center, so the converged
            // image is where the unjittered one would be.
            let mean = all.iter().fold([0.0; 2], |sum, j| [sum[0] + j[0], sum[1] + j[1]]);
            for axis in mean {
                assert!((axis / phases as f32).abs() < 1.0 / 16.0, "{phases}: {mean:?}");
            }
        }
    }

    #[test]
    fn upsampling_lengthens_the_sequence_by_the_area_ratio() {
        assert_eq!(jitter_phases(1080, 1080), 8, "native");
        assert_eq!(jitter_phases(1440, 2160), 18, "1.5× as FSR 2's rule gives");
        assert_eq!(jitter_phases(1080, 2160), 32);
        assert_eq!(jitter_phases(270, 2160), MAX_PHASES, "capped");
        assert_eq!(jitter_phases(0, 2160), MAX_PHASES);
        assert_eq!(jitter_phases(2160, 1080), 8, "never below native's");
    }

    #[test]
    fn a_still_camera_reprojects_to_itself_exactly() {
        let camera = CameraData::look_at(
            Vec3::new(1000.0, 2.0, 5.0),
            Vec3::new(1000.0, 1.0, 0.0),
            Vec3::Y,
            0.8,
            1.7,
            0.05,
        );
        let clip_from_world = camera.proj * camera.view;
        assert_eq!(previous_clip_from_clip(clip_from_world, clip_from_world), Mat4::IDENTITY);
        // A moved camera maps a point's clip position now to where it was.
        let moved = CameraData::look_at(
            Vec3::new(1000.2, 2.0, 5.0),
            Vec3::new(1000.0, 1.0, 0.0),
            Vec3::Y,
            0.8,
            1.7,
            0.05,
        );
        let previous = moved.proj * moved.view;
        let reproject = previous_clip_from_clip(previous, clip_from_world);
        let point = Vec3::new(1000.3, 1.2, -0.5).extend(1.0);
        let (now, then) = (clip_from_world * point, previous * point);
        let mapped = reproject * now;
        let ndc = |clip: glam::Vec4| clip.truncate() / clip.w;
        assert!((ndc(mapped) - ndc(then)).length() < 1e-5, "{:?} vs {:?}", ndc(mapped), ndc(then));
    }

    #[test]
    fn the_history_is_dropped_on_start_resize_and_cuts() {
        assert_eq!(history_reset(false, true, false), Some(HistoryReset::Start));
        assert_eq!(history_reset(true, true, true), Some(HistoryReset::Resize));
        assert_eq!(history_reset(true, false, true), Some(HistoryReset::Cut));
        assert_eq!(history_reset(true, false, false), None);
    }
}
