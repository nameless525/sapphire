//! Ambient light and ambient occlusion (M1 W5; spec §5.12 "Lighting", look pillars 1 and 4): an
//! ambient probe grid baked by the cooker and relit as the sky and time of day change, the sky
//! cube prefiltered for reflections, capsule AO from the characters' bodies, and GTAO at half
//! resolution.
//!
//! # The probe grid
//!
//! A zone's grid ([`sapphire_assets::probes`], baked by the cooker's `probes` module) holds, per
//! probe of a sparse brick grid, the sky's visibility as SH and the bounce light of every
//! time-of-day key the bake lit, as L1 per channel.
//! [`Renderer::set_probe_grid`](crate::Renderer::set_probe_grid) uploads it whole (a hot reload
//! replaces it the same way):
//!
//! - **Its data** in one storage buffer of words: the kept bricks' probe indices, then per probe
//!   its data bits, its visibility and its bounce, the coefficients left as the half floats they
//!   were cooked as and decoded in the shader. One buffer keeps the relight within the
//!   4-storage-buffers-per-stage floor (see the crate docs, "Binding budget").
//! - **The brick table** as a 3D `R32Uint` texture, one texel per brick position.
//! - **The relit atlas**, a 3D `Rgba16Float` texture: each kept brick as 5³ texels (its 4³ cells
//!   with the probes it shares with its neighbors, so trilinear filtering never crosses into
//!   another brick), rows of up to 64 bricks, and five sub-volumes stacked along z: red's,
//!   green's and blue's L1 irradiance, the sky visibility's L1, and the probe data.
//!
//! Each frame with a grid, GTAO or a reflective character (M1 C7, below), one compute pass runs
//! before the main pass ([`PASSES`]: the frame graph opens one compute pass for all of it, after
//! the sky cube's face and the scene prepass), each of its dispatches only when due
//! (`probes.wgsl`, `occlusion.wgsl`):
//!
//! 1. **The sky's projection:** the sky cube projected to L2 SH, scaled per channel so a surface
//!    facing straight up under the open sky receives time of day's authored ambient sky (in the
//!    L1 irradiance the grid holds), as it does from the ambient hemisphere: the grid changes
//!    where ambient light comes from and what blocks it, never how strong time of day authored
//!    it. Then the transfer from a probe's visibility to its irradiance, exact for L2 visibility
//!    on the icosahedron's vertices ([`sapphire_math::sh::SkyTransfer`]). The cube holds the
//!    glows and clouds, so the grid's sky term follows them; the cooker's bake, which has no
//!    cube, lights with [`sky_radiance`], the same projection of the gradient alone. A face at a
//!    time: the sky light keeps each face's sums, and a frame projects only the faces the sky
//!    cube drew (one a frame on desktop, one every other frame on Mobile-Low; all six when a grid
//!    arrives) and sums the six. A workgroup a face sums its texels, one sum per thread; a second
//!    dispatch adds up each face's threads and a third totals the faces into the sky light, so
//!    its cost is latency, which a sixth of the samples cuts by about as much. The threads' sums
//!    pass between dispatches through a buffer of the pass's own, not workgroup memory (below,
//!    "Cost").
//! 2. **The prefilter** of those faces, all six once the scale settles (below, "Reflections").
//! 3. **The relight:** atlas texels relit as sky visibility × the sky plus the bounce of the keys
//!    the frame blends ([`FramePacket::probe_keys`]: time of day resolves keys and weights from
//!    the hour and the grid's key hours, rule R4; the renderer never sees an hour), each key's
//!    weight times the weather's share of the key light ([`ProbeKeys::share`], M6 Z3: the keys were
//!    baked under the clear day's sun, so a storm's lid dims their bounce as it dims the key), one
//!    thread per texel, about 10,000 for the courtyard. Amortized (`RelightSchedule`): every brick the frame
//!    a grid arrives, or the keys' weights jump (5% from one frame to the next) or the authored sky
//!    does (5% from the one last projected, when the projection also runs at once, as it does for
//!    what is left once a slower fade stops); after a smaller change (the
//!    projection of a face, the keys drifting with the hour) a quarter of the bricks a frame in
//!    turn, until every quarter has relit since the last change; nothing while nothing changes, and
//!    the next change then starts again at the first quarter, as the sky cube's faces start again at
//!    +X (M6 line 51), so a still sky leaves no trace on how the grid turns after it. The first frame
//!    drawn after held ones (M6 F7) relights every brick if any slice is due, as the held frames would
//!    have under their still sky.
//!    A brick's light is then at most three frames older than its neighbors', while the sky cube
//!    itself takes six (or twelve) frames to catch up with the sky, and draws nothing while it stands still.
//! 4. **The characters** (below).
//! 5. **GTAO** (below, "Ambient occlusion").
//!
//! The pass's uniforms are one buffer, staged with one write in the frames they change, or after
//! a frame lost before it ran, whose work on the schedule is due again (`Ambient::frame_lost`)
//! (`AmbientBlock`: the ambient uniforms, the relight's, GTAO's and the prefilter's per mip, each
//! at a 256-byte boundary), and its bind groups are made once: when a grid arrives, and for
//! GTAO's per view of the frame graph's pooled prepass textures, the last two seen (post's
//! caching). Its pipelines are built only for work that can run (below, "Cost").
//!
//! The environment shader then reads the grid (`ambient.wgsl`'s `grid_lookup`) behind a pipeline
//! constant set while a grid is uploaded, so content without a bake draws exactly as before: the
//! frame's hemisphere, the real path and the pin for the scenes from before W5. A lookup moves
//! off the surface along its normal and toward the camera, then weighs the cell's eight probes
//! by trilinear distance times three leak tests: whether each probe sees the point along each
//! axis (a probe whose free distance toward the point is shorter than the way to it has a wall
//! between them, and drops out), whether the surface faces it (DDGI's soft backface weight), and
//! whether it lies in open space. The weights' centroid within the cell is sampled through the
//! hardware filter: exact when a wall drops a whole face of the cell, and three fetches per
//! channel instead of eight. The relight flags each open cell (all eight corners in open space,
//! each seeing the others a full spacing away), whose lookup passes every test and so reads one
//! corner's data instead of all eight: most of the air above open ground. Since M6 E3 it also
//! classes each walled cell (`probes.wgsl`'s `cell_class`): a wall across one axis, the four corners on one side
//! of it open and seeing a whole spacing along the other two, and how far from that side the leak
//! test's every factor is 1 for those four and 0 for the far four. A point within that reach takes
//! the near four's trilinear and facing weights from the one corner's data, the same weights the
//! eight reads give, so the same light: a ground or a wall face alone in its cell. In the benchmark
//! district at midday on E3a's floor, Desktop-High's fight reads 76% of its per-pixel lookups by class
//! and its tour 61%, against 20% and 36% walled cells read whole and next to none at the kept bricks'
//! edge (`--measure-probe-paths`; docs/m6-plan.md, E3's "As built"). The class rides in the probe data's flags
//! (8 bits above the 3, a half float holding the sum exactly), so no texture, binding or format
//! changed; a dev sandbox's `--probe-cell-classes off` builds the lookup and relight as they were.
//! The grid's irradiance
//! replaces the hemisphere's by the trilinear share of the cell's corners inside the kept bricks
//! (the renderer marks the probes on the edge of an empty brick or of the grid at upload,
//! `PROBE_EDGE_BIT`), so it fades into the hemisphere over the last cell before an empty brick
//! or the grid's edge, and outside them the hemisphere stays.
//!
//! Where it reads the grid is a tier setting ([`ProbeLookup`], `tiers.ron`):
//! per pixel on desktop and Mobile-High; per vertex on Mobile-Low, whose per-pixel lookup cost
//! 38% of its main pass (spec §5.12 "Lighting"): the vertex shader reads the grid along the
//! vertex's normal and the triangle interpolates its irradiance and weight. The mobile cook's
//! grid is 3 m between probes, no finer than the world's vertices, so little is lost; the ambient
//! specular keeps the hemisphere there, which Mobile-Low doesn't draw.
//!
//! # Characters
//!
//! C2's stylized GI stays stylized: characters keep shading from a hemisphere (sky above, ground
//! below), flattened toward the camera and clamped in HSV, and the grid only decides what that
//! hemisphere is. Each character's entry (`GpuCharacterAmbient`, WGSL `CharacterAmbient`) holds
//! its sky and ground colors and the axis between them; the CPU fills them with the frame's own
//! (exactly what `ambient_light` reads), and where a grid exists the
//! `character ambient` pass replaces them with the grid's L1 at the body's center and its head,
//! as a hemisphere along the luminance gradient. The fragment stage has no storage buffer to
//! spare, and per-pixel grid lookups would bring the grid's cell structure onto faces, so the
//! character entry, already bound, carries it: one lookup pair per character per frame, and the
//! low frequency the anime look wants. Characters take capsule AO from the other characters'
//! bodies on the CPU, as one factor on their ambient (`axis.w`), and no GTAO: screen-space
//! occlusion would mark faces and hair with the noise and creases the look keeps off them.
//!
//! # Reflections
//!
//! With a grid and environment specular on, the sky cube's faces drawn each frame are prefiltered
//! into a reflection cube's roughness mips (`cs_prefilter`; [`ReflectionSettings`] per tier): mip
//! 0 is the sky at the ambient's scale, and each rougher mip filters the one before it with GGX's
//! lobe for the difference of their roughnesses, 32 importance samples a texel. The scale depends
//! on all six faces. When the sky catches up, or the ambient alone changes, one prefilter of all
//! faces reconciles the moving cube's incremental work to the same scale. The environment's
//! ambient specular reads the mip for its roughness where the grid's sky visibility along the
//! reflection vector sees the sky, and the grid's irradiance from that direction where geometry
//! blocks it. The cube and its prefilter are made with the first grid where environment specular
//! is on, since the environment reads them through the grid alone.
//!
//! Anime characters' reflection add (M1 C7, `anime_character.wgsl`) reads the same cube on every
//! tier, grid or not, at its region's roughness. The renderer says whether a reflective material
//! (`AnimeCharacterParams::FLAG_REFLECTION`) is in the draw list (`Ambient::set_reflective`):
//! the first time one is, the cube (at the tier's size, environment specular or not), the
//! projection, which the prefilter's scale reads, and the prefilter are made, and while one is,
//! both run as they do for a grid, all six faces again when they start after a pause. Without a
//! grid nothing else runs: the relight and the characters' pass wait for one.
//!
//! A zone's reflection probes (M5 L3, the `reflection_probes` module) take the cube's place where
//! they're shown: the environment's ambient specular reads its cell's probe after the grid's light, and a
//! character's reflection add the probe it stands by, each falling back to what it read before past
//! every probe's reach (its box and a short fade beyond). Their composition runs in the ambient pass,
//! after the sky's projection.
//!
//! # Ambient occlusion
//!
//! Per tier ([`AmbientOcclusion`], `tiers.ron`; the sandbox's `--ao off|capsule|full`), on the
//! environment's ambient light alone (its diffuse through Jimenez's multi-bounce fit, its
//! specular through Lagarde's specular occlusion), behind pipeline constants too:
//!
//! - **Capsule AO**, every tier: the nearest [`MAX_CAPSULES`] character bodies (64; 16 with
//!   capsules by cluster off, `RenderSettings::capsule_bins`), each a sphere at the point of its
//!   axis nearest the shaded point taking its cosine-weighted solid angle (Quílez's sphere
//!   occlusion), faded out between three and five radii. No pass: a pixel walks the bodies its
//!   light cluster's mask holds (M5 L18, `lights::capsule_bins`, which marks a body in every
//!   cluster within five radii of its axis), in index order, or every body with the bins off.
//! - **GTAO** ([`GtaoSettings`]), desktop (`occlusion.wgsl`; Mobile-High's until M6 F3): half resolution from
//!   the scene prepass's depth and normals, which it makes run. The depth is first reduced to
//!   view distance and `GTAO_DEPTH_MIPS` − 1 coarser mips (XeGTAO's prefilter), which samples
//!   read by how far they reach, so a wide search stays in the texture cache (it cost the M5 about
//!   three times as much at 1080p without them); then the search, a 5 × 5 depth-aware blur, and
//!   an upsample by depth in the environment shader. Its radius (1 m on desktop) stays under the
//!   grid's spacing: GTAO is contact occlusion, and the grid's sky visibility carries occlusion at
//!   larger scales, so the two layer rather than count the same creases twice. Its 4 × 4
//!   pattern moves every frame under temporal AA, whose resolve averages it, and holds still
//!   without. A scene too small for the view distance's mips (14 pixels or fewer on both sides)
//!   gets none: no textures, no dispatches, and the environment reads open occlusion.
//! - **Characters are capsule AO's alone:** GTAO leaves out every pixel where a character (the
//!   character prepass's depth, M1 C5) or an outline hull (the scene prepass's outline mask, M1
//!   C4) is the nearest surface, as it leaves out the sky, so neither occludes the world around
//!   it; their bodies' capsules darken it instead, on every tier alike, and a character's
//!   contact with the ground isn't counted twice. Characters don't read GTAO themselves.
//! - **What the prepass leaves to GTAO:** transparent surfaces write no prepass depth, so GTAO
//!   measures what lies behind them and they take capsule AO alone; alpha-tested surfaces
//!   occlude as the prepass draws them, so GTAO relies on it cutting their holes out. Foliage's
//!   cards are cut out there as the main pass cuts them (M1 W6), so a card occludes with its
//!   leaves, never its quad; other families' alpha-tested surfaces are still drawn whole there
//!   (the crate docs' later milestones).
//! - **Foliage** (M1 W6, `foliage.wgsl`) takes all of it as the environment does: the grid's
//!   irradiance along its volume normals (per vertex on Mobile-Low), then capsule AO and GTAO
//!   through the multi-bounce fit, under its own canopy occlusion, which stays as it was. Its
//!   surface pipelines take the same constants, so a grid arriving builds them anew too.
//!
//! # Cost
//!
//! Spec §3.3's "Light clustering, AO" row (1.5 ms on Desktop-Low; no figure for Mobile-Low) holds
//! the light-cluster pass and [`PASSES`]. Measured on the M5 at 1080p in the courtyard with its
//! grid (spec §5.12 "Lighting" has the numbers).
//!
//! **Nothing for work nothing reads.** A renderer without a grid, GTAO or a reflective character
//! records no ambient pass, builds none of its pipelines (nor their module), makes no reflection
//! cube, and stages its uniforms only when they change, which is once: content and tiers without
//! them pay nothing they can measure. Pipelines are built when their work can first run
//! (`AmbientPipelines`): GTAO's three with a renderer whose tier has it, the grid's light (the
//! projection's three, the relight and the characters', and the prefilter with the reflection
//! cube) with the first grid, a load-time cost, and the projection's three and the prefilter with
//! the first reflective character material drawn (M1 C7), at the draw-list rebuild that adds it,
//! as a new surface variant's pipelines are; each is kept after it. Built with every renderer,
//! W5's seven had cost each process about 0.75 s on the M5 with Metal's shader cache cold (10 ms
//! warm), and far more on CI's software backends, which compile them again for every golden
//! scene: WARP's scenes took 60–75 s instead of 9.
//!
//! **No workgroup memory in the projection.** W5 projected the sky in one workgroup whose threads
//! added up their sums in workgroup memory behind `workgroupBarrier`s, in a loop over the faces.
//! WARP, the Windows CI's CPU rasterizer, took 26–48 s to create that pipeline and 170–432 s more
//! to run it the first time: 3–8 minutes of every golden scene with a grid, which took 4–17
//! minutes each (timed per pipeline and dispatch on a throwaway CI branch). The threads' sums now
//! go through a buffer of the pass's own between three dispatches (`PROJECTION_PARTIALS_BYTES`),
//! added up in the order the workgroup added them, so the sky light is the same to the bit. On
//! the M5 the projection takes about 54 µs a frame instead of 197 (one face, 1080p, timed as a
//! pass of its own). GTAO's depth prefilter (a reduction behind barriers in a loop of three) and
//! temporal AA's resolve (one barrier) keep their workgroup memory: WARP creates and first runs
//! each in well under a second, and barrier-free versions of the prefilter cost the M5 47–120 µs
//! more at 1080p.
//!
//! # Later milestones
//!
//! - **Reflection probes** beyond M5 L3's: blending two boxes where they overlap rather than taking the
//!   nearest, following the sky's drift between key changes, a streamer bringing only the keys in play,
//!   and screen-space or planar reflections over them.
//! - **Probe visualization** (F5 part 2): spheres at each probe showing its irradiance, beside the
//!   overlay's grid readout.
//! - **Several grids and streaming**: one grid per zone today, uploaded whole; open worlds stream
//!   bricks by distance into a fixed atlas, which the brick table already indirects.
//! - **Dynamic objects and local lights in the bake**, and GTAO's bent normals for the grid's
//!   lookup direction.
//! - **Cheaper lookups:** Mobile-Low reads the grid per vertex; on the other tiers the per-pixel
//!   lookup is still most of the grid's cost (about a quarter of Desktop-High's main pass at
//!   1080p in the arcade): distant geometry could read it per vertex there too, and a brick's
//!   light could be stored compressed, in fewer sub-volumes to filter.
//!
//! [`sky_radiance`]: sapphire_look::sky::sky_radiance

use std::collections::HashSet;
use std::num::NonZeroU64;
use std::ops::Range;

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use glam::Vec3;
use sapphire_assets::probes::{
    ArchivedProbeGrid, BOUNCE_COEFFICIENTS, BRICK_CELLS, BRICK_PROBES, BRICK_SIDE, EMPTY_BRICK,
};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::buffer;
use crate::characters::{BodyKey, CharacterTable, GpuCharacter, body_key};
use crate::environment::ProbeLookup;
use crate::gpu_types::FrameUniforms;
use crate::graph::{FrameGraph, TextureId};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::Layouts;
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, ProbeRead, Program, ShaderSources};
use crate::sky::CubeState;
use crate::{CharacterBody, FramePacket, LOG_TARGET, RenderError};

pub(crate) mod reflection_probes;

pub use reflection_probes::ReflectionProbesHandle;
use reflection_probes::{
    ActiveBindings, ActiveProbes, ComposeUniforms, ProbeMode, ProbePicker, ProbeSet, ProbeSets, ProbeUniforms,
};

/// Ambient occlusion on a quality tier (`tiers.ron`,
/// [`RenderSettings::ambient_occlusion`](crate::RenderSettings::ambient_occlusion)): capsule AO
/// from characters' bodies, and GTAO.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct AmbientOcclusion {
    /// Capsule AO: every character's body darkens the ambient light of the environment and of
    /// the other characters around it. Every tier.
    pub capsules: bool,
    /// GTAO at half resolution, on the environment's ambient light: the desktop tiers (and Mobile-High's until M6
    /// F3, which took it to capsules alone).
    pub gtao: Option<GtaoSettings>,
}

impl AmbientOcclusion {
    /// No ambient occlusion: what the golden scenes from before M1 W5 pin (`--ao off`).
    pub const OFF: Self = Self { capsules: false, gtao: None };

    /// Checks GTAO's settings, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        match &self.gtao {
            Some(gtao) => gtao.validate(),
            None => Ok(()),
        }
    }
}

impl Default for AmbientOcclusion {
    fn default() -> Self {
        Self::OFF
    }
}

/// GTAO's cost on a tier: how many directions each pixel searches and how far.
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct GtaoSettings {
    /// Slices (directions in screen space) per pixel, 1..=4. A 4 × 4 pattern turns them from
    /// pixel to pixel, and the blur averages the turns.
    pub slices: u32,
    /// Depth samples along each side of a slice, 1..=8.
    pub steps: u32,
    /// How far, in meters, a surface occludes, above 0 and at most 8: contact scale, below the
    /// probe grid's spacing, which carries larger-scale occlusion as sky visibility.
    pub radius: f32,
}

/// Settings are compared as a whole, and a valid radius is finite, so equality is total.
impl Eq for GtaoSettings {}

impl GtaoSettings {
    /// The desktop tiers': two slices of four steps, out to 1 m.
    pub const DESKTOP: Self = Self { slices: 2, steps: 4, radius: 1.0 };

    /// The phones': one slice of four steps, out to 0.75 m. Mobile-High drew it until M6 F3; a player's
    /// [`OcclusionSetting::Full`](crate::quality::OcclusionSetting::Full) on a phone asks for it, so the
    /// timed probes' `full` arm prices what F3 took away.
    pub const MOBILE: Self = Self { slices: 1, steps: 4, radius: 0.75 };

    /// Checks the counts and the radius, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(1..=4).contains(&self.slices) {
            return Err(("ambient_occlusion.gtao.slices", "must be 1 to 4"));
        }
        if !(1..=8).contains(&self.steps) {
            return Err(("ambient_occlusion.gtao.steps", "must be 1 to 8"));
        }
        if !(self.radius.is_finite() && self.radius > 0.0 && self.radius <= 8.0) {
            return Err(("ambient_occlusion.gtao.radius", "must be above 0 and at most 8 meters"));
        }
        // The depth mip filter uses a 0.75-radius neighborhood and reciprocates its final
        // 40%. Keep that denominator normal even on GPUs that flush subnormal arithmetic.
        if !(0.4 * (0.75 * self.radius)).is_normal() {
            return Err(("ambient_occlusion.gtao.radius", "is too small for the depth filter's falloff"));
        }
        Ok(())
    }
}

/// The reflection source on a tier (`tiers.ron`,
/// [`RenderSettings::reflections`](crate::RenderSettings::reflections)): the sky cube
/// prefiltered into roughness mips, which the environment's ambient specular reads where a probe
/// grid lights it.
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(deny_unknown_fields)]
pub struct ReflectionSettings {
    /// Texels along each edge of the prefiltered cube's sharpest mip: a power of two in
    /// 16..=512. Mips halve down to 8 texels, the roughest at roughness 1.
    pub cube_size: u32,
}

impl Default for ReflectionSettings {
    /// The desktop tiers': half the sky cube's size, which mip 0's bilinear lookups then box
    /// filter.
    fn default() -> Self {
        Self { cube_size: 128 }
    }
}

impl ReflectionSettings {
    /// Checks the size, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(self.cube_size.is_power_of_two() && (16..=512).contains(&self.cube_size)) {
            return Err(("reflections.cube_size", "must be a power of two from 16 to 512"));
        }
        Ok(())
    }

    /// The cube's mips: 128 texels has 5, the last 8 texels a side.
    pub fn mips(&self) -> u32 {
        (self.cube_size.max(REFLECTION_MIN_SIZE) / REFLECTION_MIN_SIZE).ilog2() + 1
    }
}

/// Most time-of-day keys a frame blends the probe grid's bounce from: the two its hour lies
/// between, and two more while a cutscene crossfades to its own hour.
pub const MAX_PROBE_KEYS: usize = 4;

/// Which of the probe grid's baked keys this frame's bounce light blends, and by how much
/// ([`FramePacket::probe_keys`]): resolved by time of day from the frame's hour and the hours
/// the grid was baked at (rule R4). Weights of 0 are unused entries; the default has none, so a
/// grid lends sky light alone.
///
/// The keys were baked under the clear day's sun, so the weather's lid takes the same share of what
/// they bounce as it takes of the key light ([`Self::share`], M6 Z3): the grid's bounce and the
/// scene part of a reflection probe's cube, never the live sky either adds.
#[derive(Clone, Copy, Debug, PartialEq)]
pub struct ProbeKeys {
    /// Indices into the grid's keys.
    pub keys: [u32; MAX_PROBE_KEYS],
    pub weights: [f32; MAX_PROBE_KEYS],
    /// The share of the baked light the frame's weather lets through, 1 under a clear sky: time of
    /// day's share of the key light (`WeatherDocument::key_light_over`), by the same hours and weights
    /// as the keys.
    pub share: f32,
}

impl Default for ProbeKeys {
    /// No keys, at the clear day's share.
    fn default() -> Self {
        Self { keys: [0; MAX_PROBE_KEYS], weights: [0.0; MAX_PROBE_KEYS], share: 1.0 }
    }
}

impl ProbeKeys {
    /// Key `key` alone.
    pub fn single(key: u32) -> Self {
        let mut keys = Self::default();
        keys.keys[0] = key;
        keys.weights[0] = 1.0;
        keys
    }

    /// Whether every weight and the share are finite and at least 0.
    pub fn is_valid(&self) -> bool {
        self.weights.iter().chain([&self.share]).all(|weight| weight.is_finite() && *weight >= 0.0)
    }

    /// Each key's weight times [`Self::share`]: what the relight adds of each key's bounce. At a share of 1,
    /// the weights to the bit.
    pub fn bounce_weights(&self) -> [f32; MAX_PROBE_KEYS] {
        self.weights.map(|weight| weight * self.share)
    }
}

/// The most character bodies the environment's capsule AO reads in a frame, nearest the camera
/// first (WGSL `MAX_AMBIENT_CAPSULES`), with capsule bins on (M5 L18); 16 with them off
/// ([`UNBINNED_CAPSULES`](crate::lights::capsule_bins::UNBINNED_CAPSULES)).
pub const MAX_CAPSULES: usize = crate::lights::capsule_bins::BINNED_CAPSULES;

/// The ambient pass's name in the frame graph, for GPU timing: one compute pass for every
/// ambient dispatch of a frame (with a grid, the sky's projection, the reflection prefilter, the
/// relight and the characters' ambient; with GTAO, its depth prefilter, search and blur).
pub const PASSES: [&str; 1] = [AMBIENT_PASS];
const AMBIENT_PASS: &str = "ambient";

/// Threads per workgroup of the projection, the relight and the character pass (WGSL
/// `AMBIENT_WORKGROUP`).
pub(crate) const WORKGROUP: u32 = 64;
/// The prefilter's square workgroups (WGSL `PREFILTER_WORKGROUP`).
pub(crate) const PREFILTER_WORKGROUP: u32 = 8;
/// Texels a side of GTAO's workgroups (WGSL `GTAO_WORKGROUP`). The denoiser takes two
/// adjacent texels per thread. The depth prefilter's workgroup
/// reduces its 8 × 8 texels to one texel of the last mip: `8 = 2^(GTAO_DEPTH_MIPS − 1)`.
pub(crate) const GTAO_WORKGROUP: u32 = 8;
/// Mips of GTAO's half-resolution view distance (WGSL `GTAO_DEPTH_MIPS`).
pub(crate) const GTAO_DEPTH_MIPS: u32 = 4;
/// The fewest texels the view distance's longer side can have: a texture has a mip only while
/// its longer side still halves to a texel. Scenes whose half resolution is smaller (14 pixels
/// or fewer on both sides) get no GTAO.
const GTAO_MIN_SIDE: u32 = 1 << (GTAO_DEPTH_MIPS - 1);
/// GTAO's view distance: one float, writable as a storage texture on every WebGPU device.
const GTAO_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::R32Float;
/// GGX samples per texel of each rougher reflection mip: each filters the mip before it, already
/// blurred, so few are needed.
const PREFILTER_SAMPLES: u32 = 32;
/// The reflection cube's smallest mip, texels a side: roughness 1.
const REFLECTION_MIN_SIZE: u32 = 8;
/// Most reflection mips (512 texels down to 8).
const MAX_REFLECTION_MIPS: usize = 7;
/// Bytes between the regions of the ambient uniform buffer ([`AmbientBlock`]): the largest
/// uniform offset alignment WebGPU allows a device to need.
const REGION_ALIGNMENT: u64 = 256;
/// Where each struct of [`AmbientBlock`] starts in the uniform buffer.
const AMBIENT_REGION: u64 = std::mem::offset_of!(AmbientBlock, ambient) as u64;
const RELIGHT_REGION: u64 = std::mem::offset_of!(AmbientBlock, relight) as u64;
const GTAO_REGION: u64 = std::mem::offset_of!(AmbientBlock, gtao) as u64;
const PREFILTER_REGION: u64 = std::mem::offset_of!(AmbientBlock, prefilter) as u64;
const COMPOSE_REGION: u64 = std::mem::offset_of!(AmbientBlock, compose) as u64;
/// The slices the relight spreads its bricks over after a small change: each brick relights
/// within this many frames of the last change.
const RELIGHT_SLICES: u32 = 4;
/// The change past which the relight treats the light as jumping and relights every brick at once:
/// the summed change of the keys' weights from one frame to the next, and the authored ambient sky's
/// largest change in a channel from the sky last projected, relative to its larger value.
const KEY_JUMP: f32 = 0.05;
pub(crate) const SKY_JUMP: f32 = 0.05;
/// Bricks along a row and a column of the atlas.
const ATLAS_ROW: u32 = 64;
/// The atlas's sub-volumes along z (WGSL `ATLAS_SUB_VOLUMES`).
pub(crate) const ATLAS_SUB_VOLUMES: u32 = 5;
/// The relit atlas's, the reflection cube's and GTAO's format: filterable and writable as a
/// storage texture on every WebGPU device.
const STORAGE_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Rgba16Float;
/// WGSL `SkyLight`: the transfer's 27 columns, 9 radiance coefficients, the scale, and each cube
/// face's 9 coefficients.
pub(crate) const SKY_LIGHT_BYTES: u64 = (27 + 9 + 1 + 6 * 9) * 16;
/// WGSL `projection_partials`: per cube face, projection thread and L2 coefficient, a thread's
/// share of the face's sum (`vec4<f32>`), which the next dispatch adds up.
pub(crate) const PROJECTION_PARTIALS_BYTES: u64 = 6 * WORKGROUP as u64 * 9 * 16;
/// The probe data bit the renderer sets at upload on a probe some brick around it lacks: an
/// empty brick, or one past the grid's extent (WGSL `PROBE_EDGE_BIT`). The lookup fades the grid
/// out toward such probes. Cooked grids leave it clear (`ProbeData::UNUSED_BITS`).
pub(crate) const PROBE_EDGE_BIT: u32 = 1 << 31;

/// The frame group's ambient bindings (`ambient.wgsl`), after the character prepass's 8–10
/// (M1 C5).
pub(crate) mod frame_binding {
    pub const UNIFORMS: u32 = 11;
    pub const ATLAS: u32 = 12;
    pub const BRICKS: u32 = 13;
    pub const REFLECTION: u32 = 14;
    pub const OCCLUSION: u32 = 15;
    pub const SAMPLER: u32 = 16;
    /// Reflection probes' composed cubes, their cell table and their uniforms (M5 L3,
    /// `reflections.wgsl`): the table and uniforms only the world reads.
    pub const PROBE_CUBES: u32 = 17;
    pub const PROBE_CELLS: u32 = 18;
    pub const PROBE_UNIFORMS: u32 = 19;
}

/// The environment shader's pipeline constants for the ambient terms (`environment.wgsl`).
pub(crate) mod override_constant {
    pub const PROBES: &str = "AMBIENT_PROBES";
    pub const PROBES_PER_VERTEX: &str = "AMBIENT_PROBES_PER_VERTEX";
    pub const CAPSULE_AO: &str = "CAPSULE_AO";
    pub const GTAO: &str = "GTAO";
    /// The environment's reflection probes (M5 L3, `reflections.wgsl`), which foliage doesn't read.
    pub const REFLECTION_PROBES: &str = "REFLECTION_PROBES";
    /// The lookup through the relight's cell classes (M6 E3, `ambient.wgsl`'s `grid_lookup_by_class`): the
    /// environment's and foliage's with a grid, and the relight's, which bakes the classes.
    pub const CELL_CLASSES: &str = "AMBIENT_PROBE_CLASSES";
    /// A counted run's lookup paths (M6 E3, the `measure` module's counters): the environment's and foliage's.
    pub const MEASURE_PATHS: &str = "MEASURE_PROBE_PATHS";
}

/// How the environment reads a grid, past where ([`ProbeLookup`]) (M6 E3): through the relight's cell
/// classes, which every tier does and only a dev sandbox's `--probe-cell-classes off` doesn't, and whether a
/// counted run marks each lookup's path for the counters.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub(crate) struct GridReading {
    pub classes: bool,
    pub count_paths: bool,
}

#[cfg(test)]
impl GridReading {
    /// Every tier's: through the classes, uncounted.
    pub(crate) const SHIPPING: Self = Self { classes: true, count_paths: false };
}

/// The environment pipelines' ambient constants with `occlusion`, with a grid read where and how
/// `grid` says, or without one (`None`), and with reflection probes read the way `probes` says
/// (M5 L3): only those that are on, so a renderer without any builds the shader as it was before
/// W5, and one reading a grid without the classes as it was before M6 E3.
pub(crate) fn constants(
    occlusion: &AmbientOcclusion,
    grid: Option<(ProbeLookup, GridReading)>,
    probes: Option<ProbeMode>,
) -> Vec<(&'static str, f64)> {
    let lookup = grid.map(|(lookup, _)| lookup);
    let reading = grid.map(|(_, reading)| reading);
    let mut constants: Vec<(&'static str, f64)> = [
        (override_constant::PROBES, grid.is_some()),
        (override_constant::PROBES_PER_VERTEX, lookup == Some(ProbeLookup::PerVertex)),
        (override_constant::CELL_CLASSES, reading.is_some_and(|r| r.classes)),
        (override_constant::MEASURE_PATHS, reading.is_some_and(|r| r.count_paths)),
        (override_constant::CAPSULE_AO, occlusion.capsules),
        (override_constant::GTAO, occlusion.gtao.is_some()),
    ]
    .into_iter()
    .filter(|&(_, on)| on)
    .map(|(name, _)| (name, 1.0))
    .collect();
    if let Some(value) = probes.and_then(ProbeMode::constant) {
        constants.push((override_constant::REFLECTION_PROBES, value));
    }
    constants
}

/// One character body for capsule AO (WGSL `AmbientCapsule`). 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuAmbientCapsule {
    /// xyz: the body's base, world space; w: its radius.
    pub base: [f32; 4],
    /// xyz: its top; w: 0.
    pub top: [f32; 4],
}

/// Group 0 binding 11 (WGSL `AmbientUniforms`): where the grid is, the atlas, GTAO's size and the
/// capsules. 2,160 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct AmbientUniforms {
    /// xyz: the grid's first probe, world space; w: meters between probes.
    pub grid_origin: [f32; 4],
    /// xyz: cells along each axis (bricks × 4); w: 0.
    pub grid_cells: [f32; 4],
    /// xyz: bricks along each axis; w: 1 with a grid, 0 without.
    pub grid_bricks: [u32; 4],
    /// xyz: the atlas's bricks along each axis; w: texels of one sub-volume along z.
    pub atlas: [u32; 4],
    /// xyz: one atlas texel in texture coordinates; w: the reflection cube's roughest mip.
    pub atlas_texel: [f32; 4],
    /// xy: GTAO's texture size; zw: one texel in texture coordinates.
    pub occlusion_size: [f32; 4],
    /// x: capsules; y: character entries; z: the first sky cube face the projection projects;
    /// w: the faces it projects.
    pub counts: [u32; 4],
    pub capsules: [GpuAmbientCapsule; MAX_CAPSULES],
}

/// The relight's uniforms (WGSL `RelightUniforms`). 96 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct RelightUniforms {
    pub keys: [u32; 4],
    pub weights: [f32; 4],
    /// x: atlas texels; y: visibility coefficients; z: words of visibility per probe; w: keys.
    pub counts: [u32; 4],
    /// Where the data, the visibility and the bounce start in the words buffer.
    pub offsets: [u32; 4],
    pub atlas: [u32; 4],
    /// x: the first atlas texel this frame relights; y: the texel past its last; zw: 0.
    pub slice: [u32; 4],
}

/// One reflection mip's prefilter uniforms (WGSL `PrefilterUniforms`). 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct PrefilterUniforms {
    /// x: texels a side; y: the added lobe's GGX α; z: samples; w: 1 to scale by the sky's.
    pub mip: [f32; 4],
    /// x: the first face filtered this frame.
    pub faces: [u32; 4],
}

/// GTAO's uniforms (WGSL `GtaoUniforms`). 32 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GtaoUniforms {
    /// xy: the half-resolution textures' size; zw: the scene's.
    pub size: [f32; 4],
    /// x: radius; y: slices; z: steps; w: the frame's noise offset.
    pub params: [f32; 4],
}

/// Every ambient uniform of a frame, in one buffer staged with one write: each struct at a
/// multiple of [`REGION_ALIGNMENT`], where its bindings point. 4,864 bytes.
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct AmbientBlock {
    ambient: AmbientUniforms,
    _ambient_padding: [[u32; 4]; 9],
    relight: RelightUniforms,
    _relight_padding: [[u32; 4]; 10],
    gtao: GtaoUniforms,
    _gtao_padding: [[u32; 4]; 14],
    /// Per reflection mip.
    prefilter: [PrefilterRegion; MAX_REFLECTION_MIPS],
    /// The frame's reflection probe composition (M5 L3).
    compose: ComposeUniforms,
    _compose_padding: [[u32; 4]; 12],
}

/// One reflection mip's prefilter uniforms in [`AmbientBlock`].
#[repr(C)]
#[derive(Clone, Copy, Debug, Pod, Zeroable)]
struct PrefilterRegion {
    uniforms: PrefilterUniforms,
    _padding: [[u32; 4]; 14],
}

const _: () = {
    assert!(
        AMBIENT_REGION.is_multiple_of(REGION_ALIGNMENT) && RELIGHT_REGION.is_multiple_of(REGION_ALIGNMENT)
    );
    assert!(
        GTAO_REGION.is_multiple_of(REGION_ALIGNMENT) && PREFILTER_REGION.is_multiple_of(REGION_ALIGNMENT)
    );
    assert!(size_of::<PrefilterRegion>() as u64 == REGION_ALIGNMENT);
    assert!(COMPOSE_REGION.is_multiple_of(REGION_ALIGNMENT));
    assert!(size_of::<AmbientBlock>() == 4864);
};

/// `size` bytes of `buffer` from `offset`, as a binding.
fn region(buffer: &wgpu::Buffer, offset: u64, size: usize) -> wgpu::BindingResource<'_> {
    wgpu::BindingResource::Buffer(wgpu::BufferBinding { buffer, offset, size: NonZeroU64::new(size as u64) })
}

/// Ambient counters for the stats overlay (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct AmbientStats {
    /// A probe grid is uploaded.
    pub grid: bool,
    /// The grid's probes, its kept bricks and the brick positions of its extent.
    pub probes: u32,
    pub bricks: u32,
    pub brick_positions: u32,
    /// Time-of-day keys the grid was baked at, and how many the last frame blended.
    pub keys: u32,
    pub blended_keys: u32,
    /// GPU memory of the grid: its data, the relit atlas and the brick table.
    pub grid_bytes: u64,
    /// Capsule AO and GTAO, as the renderer was created.
    pub capsule_ao: bool,
    pub gtao: bool,
    /// Character bodies the last frame's environment took capsule AO from.
    pub capsules: u32,
    /// GTAO's textures: half the scene's size, zero without.
    pub gtao_size: (u32, u32),
    /// The reflection cube's sharpest mip, texels a side, and its mips; zero without one.
    pub reflection_size: u32,
    pub reflection_mips: u32,
    /// Reflection cube faces prefiltered since the renderer was created.
    pub prefiltered_faces: u64,
    /// Bricks the last frame relit: all of them when a grid arrives or the light jumps, a slice
    /// after a small change, none while nothing changes.
    pub relit_bricks: u32,
    /// The ambient pass's pipelines built: none without a grid, GTAO or a reflective character;
    /// GTAO's three with the renderer, the grid's light's five (six with the prefilter) when a
    /// grid first arrives, and the projection's three and the prefilter when a reflective
    /// character first draws (M1 C7).
    pub pipelines: u32,
    /// Compute dispatches the last recorded frame's ambient pass made: none without a grid, GTAO,
    /// a reflective character or a reflection probe to compose, when the pass doesn't run. The
    /// renderer's compute work counts here and in [`Self::probe_dispatches`], not in
    /// [`RenderStats::passes`](crate::RenderStats::passes), which counts draws.
    pub dispatches: u32,
    /// Of [`Self::dispatches`], the reflection probes' (M5 L3): each probe composed, its top level and
    /// then each rougher level's prefilter, so [`Self::composed_probes`] × [`Self::composed_mips`].
    pub probe_dispatches: u32,
    /// Reflection probe sets uploaded (M5 L3), and the bytes of their keys.
    pub probe_sets: u32,
    pub probe_key_bytes: u64,
    /// The size the shown set's keys are held at, texels a side: the cook's, or the size Mobile-Low composes
    /// at for a set uploaded on it, which then composes no larger on any tier until it's uploaded again; zero
    /// without one.
    pub probe_key_size: u32,
    /// Probes of the set shown, their composed cubes' size and levels, and the bytes of the composed
    /// texture; zero without one.
    pub reflection_probes: u32,
    pub composed_size: u32,
    pub composed_mips: u32,
    pub composed_bytes: u64,
    /// Probes the last recorded frame composed, and those composed since the renderer was created.
    pub composed_probes: u32,
    pub compositions: u64,
    /// The shown set is still being made, shown under a cover with probes not yet composed (M6 E4), and so read
    /// as none.
    pub probes_making: bool,
    /// The last recorded frame read the shown set while a probe of it was unmade, and the frames that did since
    /// the renderer was created (M6 E4): none, by construction, which the counted walks hold.
    pub read_unmade: bool,
    pub frames_read_unmade: u64,
}

/// The renderer's ambient light and occlusion: the grid, the reflection cube, GTAO, their
/// pass and the frame group's bindings 11–16 ([`frame_binding`]).
#[derive(Debug)]
pub(crate) struct Ambient {
    device: wgpu::Device,
    occlusion: AmbientOcclusion,
    /// Where the environment reads a grid.
    lookup: ProbeLookup,
    /// How it reads one (M6 E3): the relight bakes the cell classes when the environment reads them.
    reading: GridReading,
    /// Temporal AA resolves the frames, so GTAO's pattern moves every frame.
    temporal: bool,
    /// The frame's uniforms, which [`Self::split_for_record`] completes.
    block: AmbientBlock,
    /// [`AmbientBlock`]'s buffer.
    uniform_buffer: wgpu::Buffer,
    sampler: wgpu::Sampler,
    placeholders: Placeholders,
    grid: Option<GpuGrid>,
    /// The tier's reflection cube.
    reflections: ReflectionSettings,
    /// Environment specular reads the cube, through a grid.
    environment_reflects: bool,
    /// A load said a grid is coming: its constants count before it arrives ([`Self::expect_grid`]).
    grid_expected: bool,
    /// A reflective character material is in the draw list (M1 C7), whose reflection add reads the
    /// cube, grid or not.
    reflective: bool,
    /// The cube, made when a grid first arrives with environment specular on, or a reflective
    /// character first draws.
    reflection: Option<Reflection>,
    gtao: Option<Gtao>,
    /// WGSL `SkyLight`, which the projection writes and the relight and prefilter read.
    sky_light: wgpu::Buffer,
    /// The sky's cube, which the projection and the prefilter read.
    sky_cube: wgpu::TextureView,
    layouts: AmbientLayouts,
    pipelines: AmbientPipelines,
    builds: PipelineBuilds,
    /// The frame's uniforms, which the projection and the character pass read.
    frame_uniforms: wgpu::Buffer,
    /// Group 0 of the compute passes that read the grid: the frame's and the ambient uniforms,
    /// the atlas, the brick table and the sampler.
    compute_frame: wgpu::BindGroup,
    /// The projection's group 3: the sky cube and the sky light, read-write. Made with the
    /// projection's pipeline.
    projection_group: Option<wgpu::BindGroup>,
    /// [`Self::block`] as last staged: a frame stages it only when it changed.
    staged: Option<AmbientBlock>,
    /// The character pass's group 1: the character buffer, read-write.
    character_group: Option<wgpu::BindGroup>,
    /// The keys the prepared frame blends, and its authored ambient sky.
    keys: ProbeKeys,
    sky: Vec3,
    schedule: RelightSchedule,
    /// Scratch for the capsules' choice: distance² to the camera, and the body.
    candidates: Vec<(f32, CharacterBody)>,
    capsule_keys: HashSet<BodyKey>,
    frames: u64,
    stats: AmbientStats,
    /// What [`Self::split_for_record`] last found, for [`Self::frame_lost`]: the schedule, the
    /// frame count and [`AmbientStats::prefiltered_faces`].
    before: (RelightSchedule, u64, u64),
    /// How the device reads the probes' cubes, and how the tier reads probes (M5 L3).
    read: ProbeRead,
    probe_mode: ProbeMode,
    /// A load said probes are coming: their constants and pipelines count before they arrive.
    probes_expected: bool,
    /// Every reflection probe set uploaded, and the one shown.
    probe_sets: ProbeSets,
    shown: Option<ActiveProbes>,
    /// Group 0's binding 19: the shown set's boxes and cell table, zeros without one.
    probe_uniforms: wgpu::Buffer,
    /// The prepared frame's reflection keys and main camera.
    reflection_keys: ProbeKeys,
    eye: Option<Vec3>,
    /// The last recorded frame ran the sky's projection, so the sky light is current.
    projected: bool,
    /// The shown set's schedule, [`AmbientStats::compositions`] and [`Self::projected`] before the last
    /// recorded frame, for [`Self::frame_lost`].
    probes_before: (Option<(ReflectionProbesHandle, reflection_probes::ComposeSchedule)>, u64, bool),
}

/// 1-texel stand-ins for the frame group's ambient bindings while nothing real is bound: they
/// are never read then, since the shaders' constants are off.
#[derive(Debug)]
struct Placeholders {
    atlas: wgpu::TextureView,
    bricks: wgpu::TextureView,
    reflection: wgpu::TextureView,
    /// Open: visibility 1.
    occlusion: wgpu::TextureView,
    /// Six layers, read as the device reads probes' cubes, and a cell with no probe (M5 L3).
    probe_cubes: wgpu::TextureView,
    probe_cells: wgpu::TextureView,
}

/// An uploaded grid.
#[derive(Debug)]
struct GpuGrid {
    atlas: wgpu::TextureView,
    bricks: wgpu::TextureView,
    /// Its kept bricks.
    kept: u32,
    /// The relight's group 3: its uniforms, the words, the sky light and the atlas to write.
    relight_group: wgpu::BindGroup,
    /// Kept alive by the bind group too; held to say whose it is.
    _words: wgpu::Buffer,
    /// The relight's uniforms but the keys and the slice: its counts, offsets and atlas.
    relight: RelightUniforms,
}

/// When the sky's projection runs, over which cube faces, and which bricks the relight relights:
/// every face and brick the frame a grid arrives; the faces the sky cube drew, and the authored
/// sky's scale alone when it jumps; every brick when the light jumps; after a small change of
/// what the relight reads (the sky's projection, or the keys' weights), a [`RELIGHT_SLICES`]th
/// of the bricks a frame in turn until every slice has relit since the last change; and nothing
/// while nothing changes. A change while slices are still due goes on from the next; one after
/// every slice has relit starts again at the first (M6 line 51), as the sky cube's faces start again
/// at +X (`sky`'s `FaceSchedule`): a grid that has caught up relights the same way whatever came
/// before, so the slices and the faces a change sets turning stay in step. The first frame after
/// held ones ([`Self::held`]) relights every brick if any slice is due, as the cube draws every face.
#[derive(Clone, Copy, Debug, Default)]
struct RelightSchedule {
    /// Every brick is due: a grid arrived.
    all: bool,
    /// Every face is due: the reflection cube's prefilter starts again after a pause (M1 C7).
    reproject: bool,
    /// The last frame's keys, and the authored ambient sky the projection last ran with.
    keys: ProbeKeys,
    sky: Vec3,
    /// Last observed ambient, including small changes deferred until the next face.
    seen: Vec3,
    /// Slices still due since the last change, and the slice the next one is.
    remaining: u32,
    next: u32,
    /// Frames were held since the last recorded one ([`Self::held`]).
    held: bool,
}

/// A frame's share of the grid's light: whether the sky's projection runs, the cube faces it
/// projects again (and the prefilter filters), and the kept bricks the relight relights.
#[derive(Clone, Debug, PartialEq, Eq)]
struct RelightWork {
    project: bool,
    faces: Range<u32>,
    bricks: Range<u32>,
}

impl RelightSchedule {
    /// A schedule that relights every brick next.
    fn all() -> Self {
        Self { all: true, ..Self::default() }
    }

    /// Projects (and prefilters) every face next, as when a grid arrives, the bricks as their
    /// schedule says.
    fn reproject(&mut self) {
        self.reproject = true;
    }

    /// A frame held the scene under a modal screen (M6 F7) and relit nothing: the frames a hold
    /// skips would have relit what was due under its still sky, so the next frame recorded relights
    /// every brick if any is due, and the grid has caught up as a renderer that never held would
    /// leave it (M6 line 51).
    fn held(&mut self) {
        self.held = true;
    }

    /// Goes back to `before`, as the last call to [`Self::frame`] found it, since the frame it was
    /// for never ran, but keeps what was asked for since (a new grid: every brick is due; a hold).
    fn restore(&mut self, before: Self) {
        let (all, reproject, held) = (self.all, self.reproject, self.held);
        *self = before;
        self.all |= all;
        self.reproject |= reproject;
        self.held |= held;
    }

    /// The work of a frame of a grid of `kept` bricks whose sky cube drew `faces`, which blends
    /// `keys` under the authored ambient sky `sky`. A jump in the sky also projects it again, so
    /// the relight reads the authored light the frame it changes.
    fn frame(&mut self, kept: u32, faces: Range<u32>, keys: ProbeKeys, sky: Vec3) -> RelightWork {
        let arrived = std::mem::take(&mut self.all);
        let reproject = std::mem::take(&mut self.reproject);
        let held = std::mem::take(&mut self.held);
        let faces = if arrived || reproject { 0..6 } else { faces };
        let sky_jump =
            arrived || (sky - self.sky).abs().max_element() > SKY_JUMP * sky.max(self.sky).max_element();
        // Accumulate slow changes against the last projection. Once a fade stops, even the
        // remainder below the jump threshold must reach a sky whose cube now draws nothing.
        let settled = self.seen == sky && self.sky != sky;
        self.seen = sky;
        let project = sky_jump || settled || !faces.is_empty();
        let changed = project || keys != self.keys;
        let jump = sky_jump
            || keys_change(&self.keys, &keys) > KEY_JUMP
            || (held && (changed || self.remaining > 0));
        if project {
            self.sky = sky;
        }
        self.keys = keys;
        if jump {
            (self.remaining, self.next) = (0, 0);
            return RelightWork { project, faces, bricks: 0..kept };
        }
        if changed {
            self.remaining = RELIGHT_SLICES;
        }
        if self.remaining == 0 {
            return RelightWork { project, faces, bricks: 0..0 };
        }
        self.remaining -= 1;
        let slice = self.next;
        self.next = if self.remaining == 0 { 0 } else { (slice + 1) % RELIGHT_SLICES };
        let per_slice = kept.div_ceil(RELIGHT_SLICES);
        let bricks = (slice * per_slice).min(kept)..((slice + 1) * per_slice).min(kept);
        RelightWork { project, faces, bricks }
    }
}

/// How far `b`'s blend of keys lies from `a`'s: the summed change of each key's weight times the weather's
/// share ([`ProbeKeys::bounce_weights`]), so a lid closing over the sky is a change of the bounce.
fn keys_change(a: &ProbeKeys, b: &ProbeKeys) -> f32 {
    let weight = |keys: &ProbeKeys, key: u32| -> f32 {
        keys.keys
            .iter()
            .zip(keys.bounce_weights())
            .filter(|&(&k, _)| k == key)
            .map(|(_, weight)| weight)
            .sum()
    };
    let mut change = 0.0;
    let keys = || a.keys.iter().chain(&b.keys);
    for (index, &key) in keys().enumerate() {
        if !keys().take(index).any(|&seen| seen == key) {
            change += (weight(a, key) - weight(b, key)).abs();
        }
    }
    change
}

/// The reflection cube and its prefilter's per-mip groups.
#[derive(Debug)]
struct Reflection {
    size: u32,
    mips: u32,
    view: wgpu::TextureView,
    /// Per mip: the prefilter's group 3 (the sky light, its source, its uniforms, the mip).
    groups: Vec<wgpu::BindGroup>,
}

/// GTAO's settings and its textures at the scene's size.
#[derive(Debug)]
struct Gtao {
    settings: GtaoSettings,
    /// The thermal ladder sheds it in place ([`Ambient::shed_gtao`]): no textures, so nothing
    /// dispatches and the environment reads the open stand-in.
    shed: bool,
    /// The scene's size last fitted to ([`Ambient::fit`]); `None` before the first frame.
    fitted: Option<(u32, u32)>,
    /// `None` also while the scene is too small for the view distance's mips
    /// ([`GTAO_MIN_SIDE`]).
    textures: Option<GtaoTextures>,
}

#[derive(Debug)]
struct GtaoTextures {
    /// The scene's size they were made for.
    scene: (u32, u32),
    size: (u32, u32),
    /// The view distance at half resolution and its [`GTAO_DEPTH_MIPS`] mips, which the search
    /// reads by how far each sample lies, so far samples stay in the texture cache (XeGTAO's
    /// depth prefilter).
    depths: wgpu::TextureView,
    depth_mips: [wgpu::TextureView; GTAO_DEPTH_MIPS as usize],
    raw: wgpu::TextureView,
    output: wgpu::TextureView,
    /// The blur's group 2: the raw term, the output and the uniforms.
    denoise_group: wgpu::BindGroup,
    /// The depth prefilter's group 2, per depth, character depth and outline mask views it was
    /// made for.
    depths_groups: ViewGroups<3>,
    /// The search's group 2, per normals view it was made for.
    search_groups: ViewGroups<1>,
}

/// Bind groups made for the frame graph's transient views, `N` to a group, for the last two sets
/// of views seen: the graph hands a pass the same pooled textures frame after frame, or two in
/// turn (temporal AA keeps the last frame's depth), so groups are made only after a resize.
#[derive(Debug, Default)]
struct ViewGroups<const N: usize> {
    entries: [Option<([wgpu::TextureView; N], wgpu::BindGroup)>; 2],
    /// The entry the next new set of views replaces.
    next: usize,
}

impl<const N: usize> ViewGroups<N> {
    /// The group for `views`, made by `make` if neither entry holds it.
    fn get(
        &mut self,
        views: [&wgpu::TextureView; N],
        make: impl FnOnce() -> wgpu::BindGroup,
    ) -> &wgpu::BindGroup {
        let held = self.entries.iter().position(|entry| {
            entry.as_ref().is_some_and(|(seen, _)| seen.iter().zip(views).all(|(seen, view)| seen == view))
        });
        let index = held.unwrap_or_else(|| {
            let index = self.next;
            self.next = 1 - index;
            self.entries[index] = Some((views.map(Clone::clone), make()));
            index
        });
        &self.entries[index].as_ref().expect("held or made").1
    }
}

#[derive(Clone, Debug)]
struct AmbientLayouts {
    compute_frame: wgpu::BindGroupLayout,
    projection: wgpu::BindGroupLayout,
    prefilter: wgpu::BindGroupLayout,
    relight: wgpu::BindGroupLayout,
    character: wgpu::BindGroupLayout,
    depths: wgpu::BindGroupLayout,
    search: wgpu::BindGroupLayout,
    denoise: wgpu::BindGroupLayout,
    /// A reflection probe's composition (M5 L3): the sky light, the sky cube, the probe's top level,
    /// its keys and the composition's uniforms.
    compose: wgpu::BindGroupLayout,
    /// Per kind of pipeline: the projection's three, the prefilter, the relight, the characters',
    /// GTAO's depth prefilter, search and blur, and the probes' composition.
    pipelines: [wgpu::PipelineLayout; 8],
}

/// The ambient pass's pipelines, each group built only once the renderer can run its work (see
/// the module docs, "Cost"): the sky's projection's three with the first grid or reflective
/// character, the reflection cube's prefilter with the cube, the grid's relight and characters'
/// pass when a grid first arrives, and GTAO's with the renderer on tiers that have it. Without
/// any of them there are none, and no module is made. What [`Ambient::rebuild`] builds.
#[derive(Debug, Default)]
pub(crate) struct AmbientPipelines {
    projection: Option<ProjectionPipelines>,
    prefilter: Option<wgpu::ComputePipeline>,
    grid: Option<GridPipelines>,
    occlusion: Option<OcclusionPipelines>,
    /// Reflection probes' composition (M5 L3), with the first set shown or expected.
    compose: Option<wgpu::ComputePipeline>,
}

/// The sky's projection's pipelines: each face's threads' sums, a face's sum and the sky light.
#[derive(Debug)]
struct ProjectionPipelines {
    projection: wgpu::ComputePipeline,
    projection_faces: wgpu::ComputePipeline,
    sky_light: wgpu::ComputePipeline,
}

impl ProjectionPipelines {
    const COUNT: u32 = 3;
}

/// The grid's own work's pipelines: the relight and the characters'.
#[derive(Debug)]
struct GridPipelines {
    relight: wgpu::ComputePipeline,
    character: wgpu::ComputePipeline,
}

/// GTAO's pipelines: the depth prefilter, the search and the blur.
#[derive(Debug)]
struct OcclusionPipelines {
    depths: wgpu::ComputePipeline,
    search: wgpu::ComputePipeline,
    denoise: wgpu::ComputePipeline,
}

/// Which of the ambient pass's pipelines to build.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
struct PipelineSet {
    /// The sky's projection.
    projection: bool,
    /// The reflection cube's prefilter.
    prefilter: bool,
    /// The grid's relight and the characters' pass.
    grid: bool,
    occlusion: bool,
    /// Reflection probes' composition.
    compose: bool,
}

impl PipelineSet {
    /// Those of `self` that `built` lacks.
    fn without(self, built: Self) -> Self {
        Self {
            projection: self.projection && !built.projection,
            prefilter: self.prefilter && !built.prefilter,
            grid: self.grid && !built.grid,
            occlusion: self.occlusion && !built.occlusion,
            compose: self.compose && !built.compose,
        }
    }

    fn is_empty(self) -> bool {
        self == Self::default()
    }
}

impl AmbientPipelines {
    /// Builds `set` from `sources`, from one module, made only if `set` holds a pipeline; the relight
    /// baking the cell classes if `classes` (M6 E3).
    fn new(
        device: &wgpu::Device,
        layouts: &AmbientLayouts,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
        set: PipelineSet,
        classes: bool,
    ) -> Self {
        if set.is_empty() {
            return Self::default();
        }
        let module = shaders::module(device, Program::Ambient, sources);
        // Only the relight takes the classes' constant: the characters' pass reads the grid as before
        // (M6 E3), and a pipeline without it is built as before.
        let classes: &[(&str, f64)] = if classes { &[(override_constant::CELL_CLASSES, 1.0)] } else { &[] };
        let build_with = |index: usize, entry_point: &str, zeroing: bool, constants: &[(&str, f64)]| {
            builds.compute(
                device,
                PipelineFamily::Ambient,
                &wgpu::ComputePipelineDescriptor {
                    label: Some(entry_point),
                    layout: Some(&layouts.pipelines[index]),
                    module: &module,
                    entry_point: Some(entry_point),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants,
                        zero_initialize_workgroup_memory: zeroing,
                    },
                    cache: builds.cache(),
                },
            )
        };
        // Every pipeline of `set` at once where the sources allow (M6 Z1d: GTAO's three one after another were a
        // quarter of a cold renderer's making), in the order they're taken below. GTAO's prefilter has no zeroing:
        // every thread writes its texel of the tile before any reads it, as in temporal AA's resolve, so zeroing it
        // first is wasted work. And the Android emulator's host Vulkan (MoltenVK, through SPIRV-Cross) can't
        // compile the loop that zeroes it: the pipeline failed, which wgpu takes for a lost device (QA-001).
        type Wanted<'a> = (bool, usize, &'static str, bool, &'a [(&'a str, f64)]);
        let wanted: [Wanted<'_>; 10] = [
            (set.projection, 0, "cs_sky_projection", true, &[]),
            (set.projection, 0, "cs_sky_projection_faces", true, &[]),
            (set.projection, 0, "cs_sky_light", true, &[]),
            (set.prefilter, 1, "cs_prefilter", true, &[]),
            (set.grid, 2, "cs_relight", true, classes),
            (set.grid, 3, "cs_character_ambient", true, &[]),
            (set.occlusion, 4, "cs_gtao_depths", false, &[]),
            (set.occlusion, 5, "cs_gtao", true, &[]),
            (set.occlusion, 6, "cs_gtao_denoise", true, &[]),
            (set.compose, 7, "cs_compose", true, &[]),
        ];
        let build_with = &build_with;
        let jobs = wanted
            .into_iter()
            .filter(|&(wanted, ..)| wanted)
            .map(|(_, index, entry_point, zeroing, constants)| {
                move || build_with(index, entry_point, zeroing, constants)
            })
            .collect();
        let mut built = BuildOn::sources(!sources.is_compiled_in()).run(jobs).into_iter();
        let mut next = move || built.next().expect("one for each pipeline wanted");
        Self {
            projection: set.projection.then(|| ProjectionPipelines {
                projection: next(),
                projection_faces: next(),
                sky_light: next(),
            }),
            prefilter: set.prefilter.then(&mut next),
            grid: set.grid.then(|| GridPipelines { relight: next(), character: next() }),
            occlusion: set.occlusion.then(|| OcclusionPipelines {
                depths: next(),
                search: next(),
                denoise: next(),
            }),
            compose: set.compose.then(&mut next),
        }
    }

    /// The groups built.
    fn set(&self) -> PipelineSet {
        PipelineSet {
            projection: self.projection.is_some(),
            prefilter: self.prefilter.is_some(),
            grid: self.grid.is_some(),
            occlusion: self.occlusion.is_some(),
            compose: self.compose.is_some(),
        }
    }

    /// Adds the groups `built` has that these lack.
    fn add(&mut self, built: Self) {
        let Self { projection, prefilter, grid, occlusion, compose } = built;
        self.projection = self.projection.take().or(projection);
        self.prefilter = self.prefilter.take().or(prefilter);
        self.grid = self.grid.take().or(grid);
        self.occlusion = self.occlusion.take().or(occlusion);
        self.compose = self.compose.take().or(compose);
    }

    /// Pipelines built.
    pub(crate) fn count(&self) -> u32 {
        let set = self.set();
        ProjectionPipelines::COUNT * u32::from(set.projection)
            + u32::from(set.prefilter)
            + 2 * u32::from(set.grid)
            + 3 * u32::from(set.occlusion)
            + u32::from(set.compose)
    }
}

/// Group 0's ambient entries in the frame layout ([`frame_binding`], `ambient.wgsl`): the grid's (its
/// uniforms, atlas, brick table and sampler) vertex- and fragment-visible, for the per-vertex
/// lookup ([`ProbeLookup::PerVertex`]); the reflection cube, GTAO and the reflection probes' (M5 L3,
/// their cubes as `read` says) fragment-visible.
pub(crate) fn frame_layout_entries(read: ProbeRead) -> [wgpu::BindGroupLayoutEntry; 9] {
    let fragment = wgpu::ShaderStages::FRAGMENT;
    let both = wgpu::ShaderStages::VERTEX_FRAGMENT;
    let texture = |binding, visibility, view_dimension, sample_type| wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false },
        count: None,
    };
    let float = wgpu::TextureSampleType::Float { filterable: true };
    [
        uniform_entry(frame_binding::UNIFORMS, both, size_of::<AmbientUniforms>()),
        texture(frame_binding::ATLAS, both, wgpu::TextureViewDimension::D3, float),
        texture(frame_binding::BRICKS, both, wgpu::TextureViewDimension::D3, wgpu::TextureSampleType::Uint),
        texture(frame_binding::REFLECTION, fragment, wgpu::TextureViewDimension::Cube, float),
        texture(frame_binding::OCCLUSION, fragment, wgpu::TextureViewDimension::D2, float),
        wgpu::BindGroupLayoutEntry {
            binding: frame_binding::SAMPLER,
            visibility: both,
            ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
            count: None,
        },
        texture(frame_binding::PROBE_CUBES, fragment, read.dimension(), float),
        texture(
            frame_binding::PROBE_CELLS,
            fragment,
            wgpu::TextureViewDimension::D3,
            wgpu::TextureSampleType::Uint,
        ),
        uniform_entry(frame_binding::PROBE_UNIFORMS, fragment, size_of::<ProbeUniforms>()),
    ]
}

fn uniform_entry(binding: u32, visibility: wgpu::ShaderStages, size: usize) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Uniform,
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size as u64),
        },
        count: None,
    }
}

fn storage_entry(binding: u32, read_only: bool, size: u64) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Buffer {
            ty: wgpu::BufferBindingType::Storage { read_only },
            has_dynamic_offset: false,
            min_binding_size: NonZeroU64::new(size),
        },
        count: None,
    }
}

fn texture_entry(
    binding: u32,
    view_dimension: wgpu::TextureViewDimension,
    sample_type: wgpu::TextureSampleType,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::Texture { sample_type, view_dimension, multisampled: false },
        count: None,
    }
}

fn storage_texture_entry(
    binding: u32,
    view_dimension: wgpu::TextureViewDimension,
    format: wgpu::TextureFormat,
) -> wgpu::BindGroupLayoutEntry {
    wgpu::BindGroupLayoutEntry {
        binding,
        visibility: wgpu::ShaderStages::COMPUTE,
        ty: wgpu::BindingType::StorageTexture {
            access: wgpu::StorageTextureAccess::WriteOnly,
            format,
            view_dimension,
        },
        count: None,
    }
}

impl AmbientLayouts {
    fn new(device: &wgpu::Device, layouts: &Layouts) -> Self {
        use wgpu::TextureSampleType as Sample;
        use wgpu::TextureViewDimension as Dimension;
        let compute = wgpu::ShaderStages::COMPUTE;
        let float = Sample::Float { filterable: true };
        let layout = |label, entries: &[wgpu::BindGroupLayoutEntry]| {
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor { label: Some(label), entries })
        };
        let compute_frame = layout(
            "ambient frame",
            &[
                uniform_entry(0, compute, size_of::<FrameUniforms>()),
                uniform_entry(frame_binding::UNIFORMS, compute, size_of::<AmbientUniforms>()),
                texture_entry(frame_binding::ATLAS, Dimension::D3, float),
                texture_entry(frame_binding::BRICKS, Dimension::D3, Sample::Uint),
                wgpu::BindGroupLayoutEntry {
                    binding: frame_binding::SAMPLER,
                    visibility: compute,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                    count: None,
                },
            ],
        );
        let projection = layout(
            "sky projection",
            &[
                texture_entry(4, Dimension::Cube, float),
                storage_entry(5, false, SKY_LIGHT_BYTES),
                storage_entry(8, false, PROJECTION_PARTIALS_BYTES),
            ],
        );
        let prefilter = layout(
            "reflection prefilter",
            &[
                storage_entry(2, true, SKY_LIGHT_BYTES),
                texture_entry(4, Dimension::Cube, float),
                uniform_entry(6, compute, size_of::<PrefilterUniforms>()),
                storage_texture_entry(7, Dimension::D2Array, STORAGE_FORMAT),
            ],
        );
        let relight = layout(
            "probe relight",
            &[
                uniform_entry(0, compute, size_of::<RelightUniforms>()),
                storage_entry(1, true, 4),
                storage_entry(2, true, SKY_LIGHT_BYTES),
                storage_texture_entry(3, Dimension::D3, STORAGE_FORMAT),
            ],
        );
        let character =
            layout("character ambient", &[storage_entry(2, false, size_of::<GpuCharacter>() as u64)]);
        let unfiltered = Sample::Float { filterable: false };
        let depths = layout(
            "gtao depths",
            &[
                texture_entry(2, Dimension::D2, Sample::Depth),
                uniform_entry(7, compute, size_of::<GtaoUniforms>()),
                storage_texture_entry(8, Dimension::D2, GTAO_DEPTH_FORMAT),
                storage_texture_entry(9, Dimension::D2, GTAO_DEPTH_FORMAT),
                storage_texture_entry(10, Dimension::D2, GTAO_DEPTH_FORMAT),
                storage_texture_entry(11, Dimension::D2, GTAO_DEPTH_FORMAT),
                texture_entry(13, Dimension::D2, Sample::Depth),
                texture_entry(14, Dimension::D2, unfiltered),
            ],
        );
        let search = layout(
            "gtao",
            &[
                texture_entry(3, Dimension::D2, unfiltered),
                storage_texture_entry(4, Dimension::D2, STORAGE_FORMAT),
                uniform_entry(7, compute, size_of::<GtaoUniforms>()),
                texture_entry(12, Dimension::D2, unfiltered),
            ],
        );
        let denoise = layout(
            "gtao denoise",
            &[
                texture_entry(5, Dimension::D2, unfiltered),
                storage_texture_entry(6, Dimension::D2, STORAGE_FORMAT),
                uniform_entry(7, compute, size_of::<GtaoUniforms>()),
            ],
        );
        let compose = layout(
            "reflection probe compose",
            &[
                storage_entry(2, true, SKY_LIGHT_BYTES),
                texture_entry(4, Dimension::Cube, float),
                storage_texture_entry(7, Dimension::D2Array, STORAGE_FORMAT),
                texture_entry(9, Dimension::D2Array, unfiltered),
                uniform_entry(10, compute, size_of::<ComposeUniforms>()),
            ],
        );
        let pipeline = |label, groups: &[Option<&wgpu::BindGroupLayout>]| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(label),
                bind_group_layouts: groups,
                immediate_size: 0,
            })
        };
        let pipelines = [
            pipeline("sky projection", &[Some(&compute_frame), None, None, Some(&projection)]),
            pipeline("reflection prefilter", &[Some(&compute_frame), None, None, Some(&prefilter)]),
            pipeline("probe relight", &[None, None, None, Some(&relight)]),
            pipeline("character ambient", &[Some(&compute_frame), Some(&character)]),
            pipeline("gtao depths", &[None, Some(&layouts.view), Some(&depths)]),
            pipeline("gtao", &[None, Some(&layouts.view), Some(&search)]),
            pipeline("gtao denoise", &[None, None, Some(&denoise)]),
            pipeline("reflection probe compose", &[Some(&compute_frame), None, None, Some(&compose)]),
        ];
        Self {
            compute_frame,
            projection,
            prefilter,
            relight,
            character,
            depths,
            search,
            denoise,
            compose,
            pipelines,
        }
    }
}

impl Placeholders {
    fn new(device: &wgpu::Device, queue: &wgpu::Queue, read: ProbeRead) -> Self {
        let texture = |label, dimension, layers, format| {
            device.create_texture(&wgpu::TextureDescriptor {
                label: Some(label),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: layers },
                mip_level_count: 1,
                sample_count: 1,
                dimension,
                format,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            })
        };
        let view = |texture: &wgpu::Texture, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                dimension: Some(dimension),
                ..Default::default()
            })
        };
        let atlas = texture("no probe atlas", wgpu::TextureDimension::D3, 1, STORAGE_FORMAT);
        let bricks = texture("no brick table", wgpu::TextureDimension::D3, 1, wgpu::TextureFormat::R32Uint);
        let reflection = texture("no reflection cube", wgpu::TextureDimension::D2, 6, STORAGE_FORMAT);
        let occlusion = texture("no gtao", wgpu::TextureDimension::D2, 1, STORAGE_FORMAT);
        let probe_cubes = texture("no reflection probes", wgpu::TextureDimension::D2, 6, STORAGE_FORMAT);
        let probe_cells = texture(
            "no reflection probe cells",
            wgpu::TextureDimension::D3,
            1,
            reflection_probes::CELL_FORMAT,
        );
        // Open: visibility 1 at the farthest depth, as half floats (1, 65504, 0, 1).
        let open: [u16; 4] = [0x3c00, 0x7bff, 0, 0x3c00];
        queue.write_texture(
            occlusion.as_image_copy(),
            bytemuck::cast_slice(&open),
            wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(8), rows_per_image: None },
            wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
        );
        Self {
            atlas: view(&atlas, wgpu::TextureViewDimension::D3),
            bricks: view(&bricks, wgpu::TextureViewDimension::D3),
            reflection: view(&reflection, wgpu::TextureViewDimension::Cube),
            occlusion: view(&occlusion, wgpu::TextureViewDimension::D2),
            probe_cubes: view(&probe_cubes, read.dimension()),
            probe_cells: view(&probe_cells, wgpu::TextureViewDimension::D3),
        }
    }
}

/// Select the exact baseline nearest prefix of `cap` bodies. An entry past the cap
/// witnesses any tie crossing the cutoff. Equal distances fall back to the baseline's
/// complete unstable sort so even its implementation-defined tie order stays unchanged.
#[inline]
fn select_capsules(
    bodies: impl Iterator<Item = CharacterBody> + Clone,
    eye: Vec3,
    cap: usize,
    candidates: &mut Vec<(f32, CharacterBody)>,
    keys: &mut HashSet<BodyKey>,
) {
    if bodies.size_hint().1.is_some_and(|n| n <= 64) {
        sort_capsules(bodies, eye, candidates, keys);
        return;
    }
    candidates.clear();
    for body in bodies.clone().filter(CharacterBody::casts) {
        let center = 0.5 * (body.base + body.top);
        let distance = center.distance_squared(eye);
        if candidates.len() == cap + 1 && distance.total_cmp(&candidates[cap].0).is_gt() {
            continue;
        }
        // A duplicate outside the prefix cannot later enter it: its distance is
        // identical and the cutoff only decreases. Deduplication needs cap + 1 slots.
        if candidates.iter().any(|(_, other)| *other == body) {
            continue;
        }
        let index = candidates.partition_point(|(d, _)| d.total_cmp(&distance).is_le());
        candidates.insert(index, (distance, body));
        candidates.truncate(cap + 1);
        // Common symmetric crowds: once the entire retained prefix ties, the
        // exact-order fallback is inevitable unless later nearer bodies replace
        // it. Taking it early is always correct and avoids an extra whole scan.
        if candidates.len() == cap + 1 && candidates[0].0.total_cmp(&candidates[cap].0).is_eq() {
            sort_capsules(bodies, eye, candidates, keys);
            return;
        }
    }
    if candidates.windows(2).any(|pair| pair[0].0.total_cmp(&pair[1].0).is_eq()) {
        sort_capsules(bodies, eye, candidates, keys);
    }
}

#[inline]
fn sort_capsules(
    bodies: impl Iterator<Item = CharacterBody>,
    eye: Vec3,
    candidates: &mut Vec<(f32, CharacterBody)>,
    keys: &mut HashSet<BodyKey>,
) {
    candidates.clear();
    keys.clear();
    // Only use the set for membership. Keep the first spelling of each body (including
    // signed zeros) in input order so the unstable sort sees exactly the same entries.
    for body in bodies {
        if body.casts() && keys.insert(body_key(&body)) {
            let center = 0.5 * (body.base + body.top);
            candidates.push((center.distance_squared(eye), body));
        }
    }
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
}

// Independent baseline with the original linear equality scan.
#[cfg(test)]
fn select_capsules_full(
    bodies: impl Iterator<Item = CharacterBody>,
    eye: Vec3,
    candidates: &mut Vec<(f32, CharacterBody)>,
) {
    candidates.clear();
    for body in bodies {
        if body.casts() && !candidates.iter().any(|(_, other)| *other == body) {
            let center = 0.5 * (body.base + body.top);
            candidates.push((center.distance_squared(eye), body));
        }
    }
    candidates.sort_unstable_by(|a, b| a.0.total_cmp(&b.0));
}

impl Ambient {
    /// The ambient light and occlusion of a renderer with `occlusion`, a grid read per `lookup`,
    /// temporal AA or not, and a reflection cube of `reflections`, which the environment reads
    /// if `environment_reflects` (environment specular on). `sky_cube` is the sky's cube, which
    /// the projection and the prefilter read. Builds GTAO's pipelines if `occlusion` has it; the
    /// grid's light, its pipelines and the reflection cube wait for a grid ([`Self::set_grid`])
    /// or a reflective character ([`Self::set_reflective`]).
    #[expect(
        clippy::too_many_arguments,
        reason = "the renderer's shared buffers and layouts, and the tier's settings, each read once"
    )]
    pub(crate) fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &Layouts,
        frame_uniforms: &wgpu::Buffer,
        sky_cube: &wgpu::TextureView,
        occlusion: AmbientOcclusion,
        (lookup, reading): (ProbeLookup, GridReading),
        temporal: bool,
        reflections: ReflectionSettings,
        environment_reflects: bool,
        probe_mode: ProbeMode,
        builds: &PipelineBuilds,
        sources: &ShaderSources,
    ) -> Self {
        let ambient_layouts = AmbientLayouts::new(device, layouts);
        // GTAO runs every frame on the tiers that have it; the grid's light waits for a grid.
        let set = PipelineSet { occlusion: occlusion.gtao.is_some(), ..PipelineSet::default() };
        let pipelines =
            AmbientPipelines::new(device, &ambient_layouts, builds, sources, set, reading.classes);
        let uniform_buffer = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("ambient uniforms"),
            size: size_of::<AmbientBlock>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let sky_light = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("sky light"),
            size: SKY_LIGHT_BYTES,
            usage: wgpu::BufferUsages::STORAGE,
            mapped_at_creation: false,
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("ambient"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            mipmap_filter: wgpu::MipmapFilterMode::Linear,
            ..Default::default()
        });
        let read = sources.read();
        let placeholders = Placeholders::new(device, queue, read);
        // Zeros: no cells, so the environment finds no probe.
        let probe_uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("reflection probes"),
            size: size_of::<ProbeUniforms>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let gtao =
            occlusion.gtao.map(|settings| Gtao { settings, shed: false, fitted: None, textures: None });
        let compute_frame = compute_frame_group(
            device,
            &ambient_layouts,
            frame_uniforms,
            &uniform_buffer,
            (&placeholders.atlas, &placeholders.bricks),
            &sampler,
        );
        let mut block = AmbientBlock::zeroed();
        block.ambient.occlusion_size = [1.0; 4];
        let stats = AmbientStats {
            capsule_ao: occlusion.capsules,
            gtao: occlusion.gtao.is_some(),
            pipelines: pipelines.count(),
            ..AmbientStats::default()
        };
        Self {
            device: device.clone(),
            occlusion,
            lookup,
            reading,
            temporal,
            block,
            uniform_buffer,
            sampler,
            placeholders,
            grid: None,
            reflections,
            environment_reflects,
            grid_expected: false,
            reflective: false,
            reflection: None,
            gtao,
            sky_light,
            sky_cube: sky_cube.clone(),
            layouts: ambient_layouts,
            pipelines,
            builds: builds.clone(),
            frame_uniforms: frame_uniforms.clone(),
            compute_frame,
            projection_group: None,
            staged: None,
            character_group: None,
            keys: ProbeKeys::default(),
            sky: Vec3::ZERO,
            schedule: RelightSchedule::default(),
            before: (RelightSchedule::default(), 0, 0),
            candidates: Vec::new(),
            capsule_keys: HashSet::new(),
            frames: 0,
            stats,
            read,
            probe_mode,
            probes_expected: false,
            probe_sets: ProbeSets::default(),
            shown: None,
            probe_uniforms,
            reflection_keys: ProbeKeys::default(),
            eye: None,
            projected: false,
            probes_before: (None, 0, false),
        }
    }

    /// The environment pipelines' ambient constants as things stand: the tier's occlusion, and
    /// the grid while one is uploaded.
    pub(crate) fn constants(&self) -> Vec<(&'static str, f64)> {
        let probes = (self.shown.is_some() || self.probes_expected).then_some(self.probe_mode);
        let grid = (self.grid.is_some() || self.grid_expected).then_some((self.lookup, self.reading));
        constants(&self.occlusion, grid, probes)
    }

    /// Builds now what a grid's arrival would, for a load that says one's coming
    /// ([`PipelineInventory::probe_grid`](crate::PipelineInventory::probe_grid)). Its constants count from
    /// here on, and until the next [`Self::set_grid`] a lookup finds no grid and reads the hemisphere.
    pub(crate) fn expect_grid(&mut self, sources: &ShaderSources) {
        let prefilter = self.environment_reflects;
        self.prepare_work(
            sources,
            PipelineSet { projection: true, prefilter, grid: true, occlusion: false, compose: false },
        );
        self.grid_expected = true;
    }

    /// The frame group's bindings 11–19: the uniforms, the atlas and brick table, the reflection
    /// cube, GTAO's output, the sampler and the reflection probes' cubes, cells and uniforms, or
    /// stand-ins for those there are none of. An `inset` always takes GTAO's open stand-in: the output is the main
    /// view's, read by pixel, so it would darken the picture by what stands behind it.
    pub(crate) fn frame_entries(&self, inset: bool) -> [wgpu::BindGroupEntry<'_>; 9] {
        fn view(binding: u32, view: &wgpu::TextureView) -> wgpu::BindGroupEntry<'_> {
            wgpu::BindGroupEntry { binding, resource: wgpu::BindingResource::TextureView(view) }
        }
        let placeholders = &self.placeholders;
        let (atlas, bricks) =
            self.grid.as_ref().map_or((&placeholders.atlas, &placeholders.bricks), |g| (&g.atlas, &g.bricks));
        let reflection = self.reflection.as_ref().map_or(&placeholders.reflection, |r| &r.view);
        let occlusion = self
            .gtao
            .as_ref()
            .filter(|_| !inset)
            .and_then(|gtao| gtao.textures.as_ref())
            .map_or(&placeholders.occlusion, |textures| &textures.output);
        [
            wgpu::BindGroupEntry {
                binding: frame_binding::UNIFORMS,
                resource: region(&self.uniform_buffer, AMBIENT_REGION, size_of::<AmbientUniforms>()),
            },
            view(frame_binding::ATLAS, atlas),
            view(frame_binding::BRICKS, bricks),
            view(frame_binding::REFLECTION, reflection),
            view(frame_binding::OCCLUSION, occlusion),
            wgpu::BindGroupEntry {
                binding: frame_binding::SAMPLER,
                resource: wgpu::BindingResource::Sampler(&self.sampler),
            },
            view(
                frame_binding::PROBE_CUBES,
                self.shown.as_ref().map_or(&placeholders.probe_cubes, |s| &s.view),
            ),
            view(
                frame_binding::PROBE_CELLS,
                self.shown.as_ref().map_or(&placeholders.probe_cells, |s| &s.cells),
            ),
            wgpu::BindGroupEntry {
                binding: frame_binding::PROBE_UNIFORMS,
                resource: self.probe_uniforms.as_entire_binding(),
            },
        ]
    }

    /// Uploads `grid`, replacing any grid there was, or removes it (`None`). The first grid also
    /// builds the light work's pipelines from `sources` and, with environment specular on, makes
    /// the reflection cube, all kept for the grids after it. The frame group and the environment
    /// pipelines must then be rebuilt ([`Self::frame_entries`], [`Self::constants`]).
    ///
    /// A grid's leaving keeps its constants, as if the next were expected: the pipelines built for
    /// one read the hemisphere where there's none, exactly, and turning them off would build every
    /// environment and foliage surface again on this thread, as a trip into a zone without a grid
    /// arrives (M5 M6). Only a renderer that never had or expected a grid builds without them.
    pub(crate) fn set_grid(
        &mut self,
        queue: &wgpu::Queue,
        grid: Option<&ArchivedProbeGrid>,
        sources: &ShaderSources,
    ) -> Result<(), RenderError> {
        let keep_constants = grid.is_none() && (self.grid.is_some() || self.grid_expected);
        self.grid = grid
            .map(|grid| {
                GpuGrid::new(&self.device, queue, &self.layouts, &self.sky_light, &self.uniform_buffer, grid)
            })
            .transpose()?;
        self.grid_expected = keep_constants;
        if self.grid.is_some() {
            let prefilter = self.environment_reflects;
            self.prepare_work(
                sources,
                PipelineSet { projection: true, prefilter, grid: true, occlusion: false, compose: false },
            );
        }
        let (atlas, bricks) = self
            .grid
            .as_ref()
            .map_or((&self.placeholders.atlas, &self.placeholders.bricks), |g| (&g.atlas, &g.bricks));
        self.compute_frame = compute_frame_group(
            &self.device,
            &self.layouts,
            &self.frame_uniforms,
            &self.uniform_buffer,
            (atlas, bricks),
            &self.sampler,
        );
        let uniforms = &mut self.block.ambient;
        let stats = &mut self.stats;
        match grid {
            Some(grid) => {
                let origin = grid.origin();
                let spacing = grid.spacing.to_native();
                let bricks = grid.bricks();
                let [x, y, z, layer_depth] = self.grid.as_ref().expect("just installed").relight.atlas;
                let atlas = [x, y, z];
                let texels = atlas.map(|bricks| bricks * BRICK_SIDE);
                uniforms.grid_origin = [origin[0], origin[1], origin[2], spacing];
                let cells = bricks.map(|bricks| (bricks * BRICK_CELLS) as f32);
                uniforms.grid_cells = [cells[0], cells[1], cells[2], 0.0];
                uniforms.grid_bricks = [bricks[0], bricks[1], bricks[2], 1];
                uniforms.atlas = [x, y, z, layer_depth];
                let depth = texels[2] * ATLAS_SUB_VOLUMES;
                uniforms.atlas_texel[..3]
                    .copy_from_slice(&[texels[0], texels[1], depth].map(|size| (size as f32).recip()));
                *stats = AmbientStats {
                    grid: true,
                    probes: grid.probe_count() as u32,
                    bricks: grid.brick_count() as u32,
                    brick_positions: grid.brick_table.len() as u32,
                    keys: grid.key_hours.len() as u32,
                    grid_bytes: grid_bytes(grid, atlas),
                    ..*stats
                };
                tracing::info!(
                    target: LOG_TARGET,
                    probes = stats.probes,
                    bricks = stats.bricks,
                    brick_positions = stats.brick_positions,
                    keys = stats.keys,
                    bytes = stats.grid_bytes,
                    "probe grid uploaded"
                );
            }
            None => {
                uniforms.grid_bricks = [0; 4];
                *stats = AmbientStats {
                    grid: false,
                    probes: 0,
                    bricks: 0,
                    brick_positions: 0,
                    keys: 0,
                    blended_keys: 0,
                    grid_bytes: 0,
                    relit_bricks: 0,
                    ..*stats
                };
            }
        }
        self.schedule = RelightSchedule::all();
        Ok(())
    }

    /// Whether the draw list holds a reflective character material, as last said.
    pub(crate) fn reflective(&self) -> bool {
        self.reflective
    }

    /// Says whether a reflective character material is in the draw list (M1 C7), whose
    /// reflection add reads the cube. The first time one is builds the projection and the
    /// prefilter from `sources` and makes the cube, if a grid hasn't; while one is, the pass
    /// prefilters the faces the sky cube draws, every face when that starts again after a pause.
    /// Returns whether the cube was made, so the frame group must be rebuilt
    /// ([`Self::frame_entries`]).
    pub(crate) fn set_reflective(&mut self, reflective: bool, sources: &ShaderSources) -> bool {
        if reflective == self.reflective {
            return false;
        }
        self.reflective = reflective;
        if !reflective {
            return false;
        }
        // The environment's prefilter kept the cube current, or it missed what the sky drew since.
        if !(self.grid.is_some() && self.environment_reflects) {
            self.schedule.reproject();
        }
        let made = self.reflection.is_none();
        self.prepare_work(
            sources,
            PipelineSet { projection: true, prefilter: true, ..PipelineSet::default() },
        );
        made
    }

    /// Builds what `set`'s work needs that isn't built yet: its pipelines from `sources`, the
    /// projection's group with the projection, the reflection cube with the prefilter.
    fn prepare_work(&mut self, sources: &ShaderSources, set: PipelineSet) {
        if set.prefilter && self.reflection.is_none() {
            let reflection = Reflection::new(
                &self.device,
                &self.layouts,
                self.reflections,
                &self.sky_cube,
                &self.sky_light,
                &self.uniform_buffer,
            );
            self.block.ambient.atlas_texel[3] = reflection.mips.saturating_sub(1) as f32;
            self.stats.reflection_size = reflection.size;
            self.stats.reflection_mips = reflection.mips;
            self.reflection = Some(reflection);
        }
        if set.projection {
            self.make_projection_group();
        }
        self.build_pipelines(sources, set);
    }

    /// Makes the projection's group, if it isn't made.
    fn make_projection_group(&mut self) {
        if self.projection_group.is_none() {
            // The projection threads' sums, which the next dispatch adds up: the pass's own, kept
            // alive by the group.
            let partials = self.device.create_buffer(&wgpu::BufferDescriptor {
                label: Some("sky projection sums"),
                size: PROJECTION_PARTIALS_BYTES,
                usage: wgpu::BufferUsages::STORAGE,
                mapped_at_creation: false,
            });
            self.projection_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("sky projection"),
                layout: &self.layouts.projection,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 4,
                        resource: wgpu::BindingResource::TextureView(&self.sky_cube),
                    },
                    wgpu::BindGroupEntry { binding: 5, resource: self.sky_light.as_entire_binding() },
                    wgpu::BindGroupEntry { binding: 8, resource: partials.as_entire_binding() },
                ],
            }));
        }
    }

    /// Builds now what showing a set of reflection probes would (M5 L3), for a load that says one's coming
    /// ([`PipelineInventory::reflection_probes`](crate::PipelineInventory::reflection_probes)): the sky's
    /// projection, the prefilter and the composition. Their constants count from here on.
    pub(crate) fn expect_probes(&mut self, sources: &ShaderSources) {
        self.prepare_probe_work(sources);
        self.probes_expected = true;
    }

    /// Builds what composing probes needs that isn't built: the projection's group and the pipelines.
    fn prepare_probe_work(&mut self, sources: &ShaderSources) {
        self.make_projection_group();
        let set = PipelineSet { projection: true, prefilter: true, compose: true, ..PipelineSet::default() };
        self.build_pipelines(sources, set);
    }

    /// Uploads a zone's reflection probes, every key of every probe (M5 L3, the
    /// [`reflection_probes`] module). Nothing reads them until they're shown ([`Self::show_probes`]).
    pub(crate) fn upload_probes(
        &mut self,
        queue: &wgpu::Queue,
        probes: &sapphire_assets::reflections::ArchivedReflectionProbes,
    ) -> Result<ReflectionProbesHandle, RenderError> {
        // Mobile-Low holds every key at the size it composes at, a quarter of the bytes of the mobile cook's.
        let hold =
            if self.probe_mode == ProbeMode::CharactersOnce { self.reflections.cube_size } else { u32::MAX };
        let set = ProbeSet::new(&self.device, queue, probes, hold)?;
        tracing::info!(
            target: LOG_TARGET,
            probes = set.boxes.len(),
            keys = set.keys,
            baked = probes.size(),
            size = set.size,
            bytes = set.bytes,
            "reflection probes uploaded"
        );
        let handle = self.probe_sets.insert(set);
        self.update_probe_stats();
        Ok(handle)
    }

    /// Lets `handle`'s probes go, hiding them first if they're shown. Returns whether they were, so the
    /// frame group must be rebuilt.
    pub(crate) fn free_probes(&mut self, queue: &wgpu::Queue, handle: ReflectionProbesHandle) -> bool {
        let shown = self.shown.as_ref().is_some_and(|shown| shown.handle == handle);
        if shown {
            self.hide_probes(queue);
        }
        self.probe_sets.remove(handle);
        self.update_probe_stats();
        shown
    }

    /// Shows `handle`'s probes in place of any shown, or none (`None`): their composed texture at the tier's
    /// size, cell table and groups are made, the composition's pipelines built if a load didn't expect
    /// them, and the next frame composes every probe, or with `spread` (a show under a cover, M6 E4) the
    /// tier's bound a frame, the set read as none until it's whole. The frame group and the environment
    /// pipelines must then be rebuilt ([`Self::frame_entries`], [`Self::constants`]). Hiding them keeps their
    /// constants, as a grid's leaving does: the environment finds no probe.
    pub(crate) fn show_probes(
        &mut self,
        queue: &wgpu::Queue,
        handle: Option<ReflectionProbesHandle>,
        sources: &ShaderSources,
        spread: bool,
    ) -> Result<(), RenderError> {
        let Some(handle) = handle else {
            self.hide_probes(queue);
            return Ok(());
        };
        if self.shown.as_ref().is_some_and(|shown| shown.handle == handle) {
            return Ok(());
        }
        if self.probe_sets.get(handle).is_none() {
            return Err(RenderError::UnknownReflectionProbes(handle));
        }
        self.prepare_probe_work(sources);
        let set = self.probe_sets.get(handle).expect("checked above");
        let bindings = ActiveBindings {
            compose: &self.layouts.compose,
            prefilter: &self.layouts.prefilter,
            sky_light: &self.sky_light,
            sky_cube: &self.sky_cube,
            uniforms: (&self.uniform_buffer, COMPOSE_REGION),
        };
        let frozen = self.probe_mode == ProbeMode::CharactersOnce;
        let size = self.reflections.cube_size;
        let spread = spread.then(|| self.probe_mode.spread());
        let shown = ActiveProbes::new(
            &self.device,
            queue,
            handle,
            set,
            size,
            self.read,
            frozen,
            spread,
            &bindings,
            &self.probe_uniforms,
        );
        self.shown = Some(shown);
        // The last recorded frame composed another set, or this one before it was hidden and shown again (M6
        // E4's reshow): should that frame turn out lost, its schedule isn't this set's to take back.
        self.probes_before.0 = None;
        self.update_probe_stats();
        tracing::info!(
            target: LOG_TARGET,
            probes = self.stats.reflection_probes,
            key_size = self.stats.probe_key_size,
            key_bytes = self.stats.probe_key_bytes,
            composed_size = self.stats.composed_size,
            composed_bytes = self.stats.composed_bytes,
            spread = spread.unwrap_or(0),
            "reflection probes shown"
        );
        Ok(())
    }

    /// The set shown, if any: what shows it again ([`Renderer::show_reflection_probes_again`]).
    ///
    /// [`Renderer::show_reflection_probes_again`]: crate::Renderer::show_reflection_probes_again
    pub(crate) fn shown_probes(&self) -> Option<ReflectionProbesHandle> {
        self.shown.as_ref().map(|shown| shown.handle)
    }

    /// Hides the shown set and shows it again under a cover, composed afresh over frames (M6 E4): the timed
    /// unit's stand-in for a trip's show. Nothing if none is shown.
    pub(crate) fn show_probes_again(
        &mut self,
        queue: &wgpu::Queue,
        sources: &ShaderSources,
        spread: bool,
    ) -> Result<(), RenderError> {
        let Some(handle) = self.shown_probes() else { return Ok(()) };
        self.hide_probes(queue);
        self.show_probes(queue, Some(handle), sources, spread)
    }

    /// Before a frame lists its characters: the shown set is read from the frame that makes it whole (M6 E4).
    /// Returns whether that's this frame, when what drew it as none (an inset's picture) must draw again.
    pub(crate) fn follow_probe_read(&mut self, queue: &wgpu::Queue) -> bool {
        // Nothing composes without the composition's pipelines, so nothing would be made.
        let built = self.pipelines.compose.is_some();
        let now = self
            .shown
            .as_mut()
            .filter(|_| built)
            .is_some_and(|shown| shown.follow_read(queue, &self.probe_uniforms));
        self.stats.probes_making = self.shown.as_ref().is_some_and(|shown| !shown.read);
        now
    }

    /// Whether the set shown is whole, as of the last frame recorded: every probe composed since it was shown, or
    /// none is shown (M6 E4). What covers a show waits for it.
    pub(crate) fn probes_whole(&self) -> bool {
        self.shown.as_ref().is_none_or(|shown| shown.schedule.whole())
    }

    /// Hides the probes shown, if any: the environment's uniforms go back to none.
    fn hide_probes(&mut self, queue: &wgpu::Queue) {
        if self.shown.take().is_some() {
            queue.write_buffer(&self.probe_uniforms, 0, bytemuck::bytes_of(&ProbeUniforms::zeroed()));
            self.update_probe_stats();
        }
    }

    /// Hands every uploaded set to `next`, another tier's ambient pass (M4 T3), which shows the one shown
    /// here at its own size and in its own way. Refused, this one keeps them all and goes on as it was.
    pub(crate) fn hand_probes_to(
        &mut self,
        next: &mut Self,
        queue: &wgpu::Queue,
        sources: &ShaderSources,
    ) -> Result<(), RenderError> {
        next.probe_sets = std::mem::take(&mut self.probe_sets);
        let shown = self.shown.as_ref().map(|shown| shown.handle);
        // Whole on its first frame, as any tier's new renderer shows what it takes.
        if let Err(error) = next.show_probes(queue, shown, sources, false) {
            self.probe_sets = std::mem::take(&mut next.probe_sets);
            next.update_probe_stats();
            return Err(error);
        }
        self.shown = None;
        next.update_probe_stats();
        self.update_probe_stats();
        Ok(())
    }

    /// Composes every probe out of date with the next frame: a capture's, so no golden depends on the
    /// rotation.
    pub(crate) fn finish_probes(&mut self) {
        if let Some(shown) = &mut self.shown {
            shown.schedule.finish();
        }
    }

    /// What picks a character's probe, while probes are shown and read (M6 E4: not while a set is made).
    pub(crate) fn probe_picker(&self) -> Option<&ProbePicker> {
        self.shown.as_ref().filter(|shown| shown.read).map(|shown| &shown.picker)
    }

    fn update_probe_stats(&mut self) {
        let shown = self.shown.as_ref();
        self.stats.probes_making = shown.is_some_and(|shown| !shown.read);
        self.stats.probe_sets = self.probe_sets.len();
        self.stats.probe_key_bytes = self.probe_sets.bytes();
        self.stats.reflection_probes = shown.map_or(0, |shown| shown.groups.len() as u32);
        self.stats.probe_key_size =
            shown.and_then(|shown| self.probe_sets.get(shown.handle)).map_or(0, |set| set.size);
        self.stats.composed_size = shown.map_or(0, |shown| shown.size);
        self.stats.composed_mips = shown.map_or(0, |shown| shown.mips);
        self.stats.composed_bytes = shown.map_or(0, |shown| shown.bytes);
    }

    /// Whether a grid is here or expected, and whether the reflection cube's prefilter is built: what an
    /// ambient pass of another tier builds before it takes this one's place (M4 T3, [`Self::build_held`]).
    pub(crate) fn held(&self) -> (bool, bool, bool) {
        (
            self.grid.is_some() || self.grid_expected,
            self.pipelines.set().prefilter,
            self.shown.is_some() || self.probes_expected,
        )
    }

    /// Builds what [`Self::held`] of another ambient pass says it has: a grid's pipelines, expecting it, the
    /// reflection cube's, and reflection probes', expecting them.
    pub(crate) fn build_held(
        &mut self,
        (grid, reflection, probes): (bool, bool, bool),
        sources: &ShaderSources,
    ) {
        if grid {
            self.expect_grid(sources);
        }
        if reflection {
            self.build_reflection_pipelines(sources);
        }
        if probes {
            self.expect_probes(sources);
        }
    }

    /// Builds the pipelines a reflective character's first frame would ([`Self::set_reflective`]): the sky's
    /// projection and the prefilter, but not the cube, which that frame makes (M3 K1: a reflective material's
    /// upload builds them).
    pub(crate) fn build_reflection_pipelines(&mut self, sources: &ShaderSources) {
        self.build_pipelines(
            sources,
            PipelineSet { projection: true, prefilter: true, ..PipelineSet::default() },
        );
    }

    /// Builds `set`'s pipelines that aren't built yet, from `sources`.
    fn build_pipelines(&mut self, sources: &ShaderSources, set: PipelineSet) {
        let missing = set.without(self.pipelines.set());
        if !missing.is_empty() {
            let classes = self.reading.classes;
            let built =
                AmbientPipelines::new(&self.device, &self.layouts, &self.builds, sources, missing, classes);
            self.pipelines.add(built);
            self.stats.pipelines = self.pipelines.count();
        }
    }

    /// Points the character pass at the characters' buffer, after it was replaced.
    pub(crate) fn set_character_buffer(&mut self, buffer: &wgpu::Buffer) {
        self.character_group = Some(self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("character ambient"),
            layout: &self.layouts.character,
            entries: &[wgpu::BindGroupEntry { binding: 2, resource: buffer.as_entire_binding() }],
        }));
    }

    /// A warm-up's step (`warm_up`): the pipelines [`Self::expect_grid`] (`grid`),
    /// [`Self::build_reflection_pipelines`] (`reflection`) and [`Self::expect_probes`] (`probes`) would build,
    /// for [`Self::adopt`]. `None` when they're built.
    pub(crate) fn warm(&self, grid: bool, reflection: bool, probes: bool) -> Option<Step<AmbientPipelines>> {
        let mut set = PipelineSet::default();
        if probes {
            set.projection = true;
            set.prefilter = true;
            set.compose = true;
        }
        if grid {
            set.projection = true;
            set.prefilter |= self.environment_reflects;
            set.grid = true;
        }
        if reflection {
            set.projection = true;
            set.prefilter = true;
        }
        let missing = set.without(self.pipelines.set());
        if missing.is_empty() {
            return None;
        }
        let (device, layouts, builds) = (self.device.clone(), self.layouts.clone(), self.builds.clone());
        let classes = self.reading.classes;
        Some(Box::new(move |sources, _| {
            AmbientPipelines::new(&device, &layouts, &builds, sources, missing, classes)
        }))
    }

    /// Takes in the groups a warm-up built that aren't built yet.
    pub(crate) fn adopt(&mut self, built: AmbientPipelines) {
        self.pipelines.add(built);
        self.stats.pipelines = self.pipelines.count();
    }

    /// The constants the environment pipelines take once [`Self::expect_grid`] (if `grid`) and
    /// [`Self::expect_probes`] (if `probes`) have run, for a warm-up's mesh pipelines.
    pub(crate) fn constants_expecting(&self, grid: bool, probes: bool) -> Vec<(&'static str, f64)> {
        let grid = (grid || self.grid.is_some() || self.grid_expected).then_some((self.lookup, self.reading));
        let probes = (probes || self.shown.is_some() || self.probes_expected).then_some(self.probe_mode);
        constants(&self.occlusion, grid, probes)
    }

    /// The passes' pipelines built so far, to build again from new sources (hot reload, off the
    /// frame thread: `shader_builds`), on the layouts they had: none if none were built.
    pub(crate) fn rebuild(&self) -> Step<AmbientPipelines> {
        let (device, layouts, builds) = (self.device.clone(), self.layouts.clone(), self.builds.clone());
        let (set, classes) = (self.pipelines.set(), self.reading.classes);
        Box::new(move |sources, _| AmbientPipelines::new(&device, &layouts, &builds, sources, set, classes))
    }

    /// The pipelines built so far, which a build off the frame thread checks it rebuilt all of
    /// (`shader_builds`).
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.pipelines.count()
    }

    pub(crate) fn set_pipelines(&mut self, pipelines: AmbientPipelines) {
        self.pipelines = pipelines;
    }

    /// The CPU half of a frame: the capsules the environment reads (the resolved live
    /// `characters`, one per body, nearest its main view first, at most `capsules`), the keys the
    /// relight blends, and the character entries the character pass reads. Allocates
    /// nothing once its scratch has grown.
    pub(crate) fn prepare(&mut self, packet: &FramePacket, characters: CharacterTable<'_>, capsules: usize) {
        let cap = capsules.min(MAX_CAPSULES);
        profiling::scope!("Ambient::prepare");
        let mut capsules = 0;
        if self.occlusion.capsules
            && let Some(view) = packet.main_view()
        {
            let eye = view.camera.position;
            select_capsules(
                characters.bodies.iter().copied(),
                eye,
                cap,
                &mut self.candidates,
                &mut self.capsule_keys,
            );
            for (gpu, (_, body)) in self.block.ambient.capsules[..cap].iter_mut().zip(&self.candidates) {
                *gpu = GpuAmbientCapsule {
                    base: body.base.extend(body.radius).to_array(),
                    top: body.top.extend(0.0).to_array(),
                };
                capsules += 1;
            }
        }
        self.block.ambient.counts = [capsules, characters.count, 0, 0];
        self.stats.capsules = capsules;
        // The projection's sky, with a grid or for a reflective character's cube.
        self.sky = packet.ambient.sky * packet.ambient.intensity;
        // What reflection probes compose against (M5 L3).
        self.reflection_keys = packet.reflection_keys;
        self.eye = packet.main_view().map(|view| view.camera.position);
        if let Some(grid) = &self.grid {
            let keys = if packet.probe_keys.is_valid() { packet.probe_keys } else { ProbeKeys::default() };
            self.keys = keys;
            self.stats.blended_keys = keys
                .keys
                .iter()
                .zip(keys.weights)
                .filter(|&(&key, weight)| weight > 0.0 && key < grid.relight.counts[3])
                .count() as u32;
        }
    }

    /// The capsules the environment's capsule AO reads this frame, nearest first, `(base, top,
    /// radius)` (M5 L18's binning): none without capsule AO or a view.
    pub(crate) fn capsules(&self) -> impl Iterator<Item = (Vec3, Vec3, f32)> + '_ {
        let ambient = &self.block.ambient;
        let count = (ambient.counts[0] as usize).min(MAX_CAPSULES);
        ambient.capsules[..count].iter().map(|capsule| {
            (Vec3::from_slice(&capsule.base[..3]), Vec3::from_slice(&capsule.top[..3]), capsule.base[3])
        })
    }

    /// Sheds GTAO from the next frame, or brings it back (the thermal ladder's
    /// [`OptionalPass::Gtao`](crate::quality::OptionalPass::Gtao)), in place: its pipelines and the
    /// environment's stay, and [`Self::fit`] drops or makes its textures. Shed, the environment
    /// reads the open stand-in, whose visibility of exactly 1 leaves capsule AO as it was: the
    /// picture of a renderer made without GTAO. Nothing where the tier has no GTAO.
    pub(crate) fn shed_gtao(&mut self, shed: bool) {
        if let Some(gtao) = &mut self.gtao
            && gtao.shed != shed
        {
            gtao.shed = shed;
            gtao.fitted = None;
        }
    }

    /// Whether GTAO draws this frame, and so reads the scene prepass, which makes it run: it has its textures, so it
    /// is neither shed nor in a scene too small for it.
    pub(crate) fn gtao_runs(&self) -> bool {
        self.gtao.as_ref().is_some_and(|gtao| gtao.textures.is_some())
    }

    /// Makes GTAO's textures fit a scene of `size` pixels, before a frame records, or drops them
    /// for a scene too small for the view distance's mips ([`GTAO_MIN_SIDE`]) or while it is shed
    /// ([`Self::shed_gtao`]): GTAO then dispatches nothing and the environment reads the open
    /// stand-in, as without GTAO (review PW-001). Returns whether the output changed, so the frame
    /// group, which binds it, must be rebuilt.
    pub(crate) fn fit(&mut self, size: (u32, u32)) -> bool {
        let Some(gtao) = &mut self.gtao else { return false };
        if gtao.fitted == Some(size) {
            return false;
        }
        gtao.fitted = Some(size);
        let half = (size.0.div_ceil(2), size.1.div_ceil(2));
        if gtao.shed || half.0.max(half.1) < GTAO_MIN_SIDE {
            self.block.ambient.occlusion_size = [1.0; 4];
            self.stats.gtao_size = (0, 0);
            return gtao.textures.take().is_some();
        }
        gtao.textures = Some(GtaoTextures::new(&self.device, &self.layouts, &self.uniform_buffer, size));
        self.block.ambient.occlusion_size =
            [half.0 as f32, half.1 as f32, (half.0 as f32).recip(), (half.1 as f32).recip()];
        self.stats.gtao_size = half;
        true
    }

    /// Splits the ambient work of a frame whose sky cube draws `faces` and then stands as `cube` says (turning while
    /// another face still shows the sky from before a jump, caught up once none is due), into its uploads and its
    /// pass, for [`Renderer::record`](crate::Renderer::record); [`Self::fit`] first. The uniforms are staged only
    /// when they changed since they last were.
    pub(crate) fn split_for_record(&mut self, faces: Range<u32>, cube: CubeState) -> AmbientRecord<'_> {
        self.before = (self.schedule, self.frames, self.stats.prefiltered_faces);
        let shown_schedule = self.shown.as_ref().map(|shown| (shown.handle, shown.schedule));
        self.probes_before = (shown_schedule, self.stats.compositions, self.projected);
        self.frames += 1;
        let Self {
            ref device,
            temporal,
            ref mut block,
            ref uniform_buffer,
            ref grid,
            environment_reflects,
            reflective,
            ref reflection,
            ref mut gtao,
            ref layouts,
            ref pipelines,
            ref compute_frame,
            ref projection_group,
            ref character_group,
            keys,
            sky,
            ref mut schedule,
            frames,
            ref mut staged,
            ref mut stats,
            probe_mode,
            ref mut shown,
            reflection_keys,
            eye,
            ref mut projected,
            ..
        } = *self;
        let mut light = None;
        // The cube is read while the environment reads it through a grid, or a reflective
        // character draws (M1 C7).
        let reflected =
            reflection.as_ref().filter(|_| reflective || (environment_reflects && grid.is_some()));
        // The reflection probes due this frame (M5 L3), composed after the sky's projection, which must
        // see every face again if it missed the last frame's.
        let mut composing = 0;
        if let (Some(active), Some(_)) = (shown.as_mut(), &pipelines.compose) {
            let frozen = probe_mode == ProbeMode::CharactersOnce;
            let keys = reflection_probes::composed_keys(reflection_keys, frozen);
            active.schedule.follow_cube(cube.turning);
            let faces = faces.len() as u32;
            composing = active.schedule.frame(keys, sky, faces, cube.caught_up, eye, &active.boxes);
            if composing != 0 {
                block.compose = active.compose_uniforms(keys);
                // Composition must see the scale for the ambient it is accepting, even if
                // the last change was too small to project on its own (including a capture).
                schedule.seen = sky;
                if !*projected {
                    schedule.reproject();
                }
            }
        }
        let shown: &Option<ActiveProbes> = shown;
        stats.composed_probes = composing.count_ones();
        stats.compositions += u64::from(composing.count_ones());
        // The frame's passes read the set only once this frame's composition has made it whole (M6 E4).
        stats.read_unmade = shown.as_ref().is_some_and(|shown| shown.read && !shown.schedule.whole());
        stats.frames_read_unmade += u64::from(stats.read_unmade);
        // The projection is built with the first grid, reflective character or probes.
        if let (true, Some(projection), Some(projection_group)) =
            (grid.is_some() || reflected.is_some() || composing != 0, &pipelines.projection, projection_group)
        {
            let kept = grid.as_ref().map_or(0, |grid| grid.kept);
            let work = schedule.frame(kept, faces, keys, sky);
            let texels = [work.bricks.start * BRICK_PROBES, work.bricks.end * BRICK_PROBES];
            stats.relit_bricks = work.bricks.len() as u32;
            block.ambient.counts[2..].copy_from_slice(&[work.faces.start, work.faces.len() as u32]);
            // Mip zero bakes a shared scale. Reconcile all six at rest or on the last face.
            // A moving sky can skip a frame while the light still needs a new projection.
            let projected_faces = work.faces.len() as u32;
            let faces = if work.project && cube.caught_up { 0..6 } else { work.faces };
            let mut prefilter = None;
            if let (Some(reflection), Some(pipeline)) =
                (reflected.filter(|_| !faces.is_empty()), &pipelines.prefilter)
            {
                stats.prefiltered_faces += u64::from(faces.len() as u32);
                for (region, uniforms) in
                    block.prefilter.iter_mut().zip(reflection.uniform_values(faces.start))
                {
                    region.uniforms = uniforms;
                }
                prefilter = Some(PrefilterWork { pipeline, reflection, faces });
            }
            // The grid's own work, with its pipelines (built with the first grid).
            let mut relight = None;
            let mut characters = None;
            if let (Some(grid), Some(grid_pipelines)) = (grid, &pipelines.grid) {
                block.relight = RelightUniforms {
                    keys: keys.keys,
                    weights: keys.bounce_weights(),
                    slice: [texels[0], texels[1], 0, 0],
                    ..grid.relight
                };
                relight = (texels[1] > texels[0]).then_some((
                    &grid_pipelines.relight,
                    &grid.relight_group,
                    texels[1] - texels[0],
                ));
                let entries = block.ambient.counts[1];
                characters = character_group
                    .as_ref()
                    .filter(|_| entries > 1)
                    .map(|group| (&grid_pipelines.character, group, entries - 1));
            }
            let compose = match (shown, &pipelines.compose, &pipelines.prefilter) {
                (Some(shown), Some(compose), Some(prefilter)) if composing != 0 => {
                    Some(ComposeWork { compose, prefilter, shown, probes: composing })
                }
                _ => None,
            };
            light = Some(LightWork {
                compute_frame,
                projection: work.project.then_some((projection, projection_group, projected_faces)),
                prefilter,
                relight,
                characters,
                compose,
            });
        }
        *projected = light.is_some();
        let occlusion = gtao.as_mut().and_then(|gtao| {
            let settings = gtao.settings;
            let textures = gtao.textures.as_mut()?;
            // Built with the renderer when it has GTAO.
            let pipelines = pipelines.occlusion.as_ref()?;
            // Under temporal AA the pattern moves every frame by the golden ratio's fraction.
            let noise = if temporal { (frames as f64 * 0.618_033_988_75).fract() as f32 } else { 0.0 };
            block.gtao = GtaoUniforms {
                size: [
                    textures.size.0 as f32,
                    textures.size.1 as f32,
                    textures.scene.0 as f32,
                    textures.scene.1 as f32,
                ],
                params: [settings.radius, settings.slices as f32, settings.steps as f32, noise],
            };
            Some(OcclusionWork { pipelines, device, layouts, uniform_buffer, textures })
        });
        stats.dispatches = light.as_ref().map_or(0, LightWork::dispatches)
            + if occlusion.is_some() { OcclusionWork::DISPATCHES } else { 0 };
        stats.probe_dispatches =
            light.as_ref().and_then(|light| light.compose.as_ref()).map_or(0, ComposeWork::dispatches);
        let block: &AmbientBlock = block;
        let changed =
            staged.as_ref().is_none_or(|staged| bytemuck::bytes_of(staged) != bytemuck::bytes_of(block));
        if changed {
            *staged = Some(*block);
        }
        AmbientRecord {
            upload: changed.then_some(AmbientUpload { block, buffer: uniform_buffer }),
            pass: (light.is_some() || occlusion.is_some()).then_some(AmbientPass { light, occlusion }),
        }
    }

    /// A frame held the scene (M6 F7) and recorded nothing of the grid's light: the next that records
    /// relights every brick due at once, as the sky cube draws every face (M6 line 51).
    pub(crate) fn follow_hold(&mut self) {
        self.schedule.held();
    }

    /// The frame [`Self::split_for_record`] split never ran: the uniforms it staged were never
    /// written, and the work it took from the schedule is due again.
    pub(crate) fn frame_lost(&mut self) {
        let (schedule, frames, prefiltered_faces) = self.before;
        self.staged = None;
        self.schedule.restore(schedule);
        (self.frames, self.stats.prefiltered_faces) = (frames, prefiltered_faces);
        // The probes it composed are due again, and the sky light is as it was.
        let (probes, compositions, projected) = self.probes_before;
        if let (Some(shown), Some((handle, schedule))) = (&mut self.shown, probes)
            && shown.handle == handle
        {
            shown.schedule = schedule;
        }
        (self.stats.compositions, self.projected) = (compositions, projected);
    }

    pub(crate) fn stats(&self) -> AmbientStats {
        self.stats
    }
}

/// The compute passes' group 0 over `atlas` and `bricks`.
fn compute_frame_group(
    device: &wgpu::Device,
    layouts: &AmbientLayouts,
    frame_uniforms: &wgpu::Buffer,
    uniforms: &wgpu::Buffer,
    (atlas, bricks): (&wgpu::TextureView, &wgpu::TextureView),
    sampler: &wgpu::Sampler,
) -> wgpu::BindGroup {
    device.create_bind_group(&wgpu::BindGroupDescriptor {
        label: Some("ambient frame"),
        layout: &layouts.compute_frame,
        entries: &[
            wgpu::BindGroupEntry { binding: 0, resource: frame_uniforms.as_entire_binding() },
            wgpu::BindGroupEntry {
                binding: frame_binding::UNIFORMS,
                resource: region(uniforms, AMBIENT_REGION, size_of::<AmbientUniforms>()),
            },
            wgpu::BindGroupEntry {
                binding: frame_binding::ATLAS,
                resource: wgpu::BindingResource::TextureView(atlas),
            },
            wgpu::BindGroupEntry {
                binding: frame_binding::BRICKS,
                resource: wgpu::BindingResource::TextureView(bricks),
            },
            wgpu::BindGroupEntry {
                binding: frame_binding::SAMPLER,
                resource: wgpu::BindingResource::Sampler(sampler),
            },
        ],
    })
}

/// The atlas's bricks along each axis for `kept` bricks: rows of up to [`ATLAS_ROW`], up to
/// [`ATLAS_ROW`] rows a layer.
fn atlas_layout(kept: u32, max_side: u32) -> [u32; 3] {
    let row = (max_side / BRICK_SIDE).clamp(1, ATLAS_ROW);
    let kept = kept.max(1);
    let x = kept.min(row);
    let y = kept.div_ceil(row).min(row);
    let z = kept.div_ceil(row * row);
    [x, y, z]
}

/// The GPU memory a grid takes: its words, the atlas and the brick table.
fn grid_bytes(grid: &ArchivedProbeGrid, atlas: [u32; 3]) -> u64 {
    let texels = atlas.iter().map(|&bricks| u64::from(bricks * BRICK_SIDE)).product::<u64>();
    let atlas_bytes = texels * u64::from(ATLAS_SUB_VOLUMES) * 8;
    let table_bytes = grid.brick_table.len() as u64 * 4;
    atlas_bytes + table_bytes + probe_word_count(grid) as u64 * 4
}

/// The words of [`probe_layout`]'s buffer.
fn probe_word_count(grid: &ArchivedProbeGrid) -> usize {
    let visibility_words = (grid.visibility_coefficients.to_native() as usize).div_ceil(2);
    let bounce_words = BOUNCE_COEFFICIENTS as usize / 2 * grid.key_hours.len();
    grid.brick_probes.len() + grid.probe_count() * (1 + visibility_words + bounce_words)
}

/// The grid's data as the relight reads it (`probe_words` in `probes.wgsl`): the kept bricks'
/// probe indices, then per probe its data bits, its visibility (half floats, two to a word, the
/// lower first, padded to whole words) and per key its bounce. Returns the words, the offsets of
/// the data, the visibility and the bounce, and the visibility's words per probe.
fn probe_layout(grid: &ArchivedProbeGrid) -> (Vec<u32>, [u32; 4], u32) {
    let coefficients = grid.visibility_coefficients.to_native() as usize;
    let visibility_words = coefficients.div_ceil(2);
    let mut words = Vec::with_capacity(probe_word_count(grid));
    words.extend(grid.brick_probes.iter().map(|index| index.to_native()));
    let data = words.len() as u32;
    let edges = edge_probes(grid);
    words.extend(
        grid.probe_data
            .iter()
            .zip(edges)
            .map(|(bits, edge)| bits.to_native() | if edge { PROBE_EDGE_BIT } else { 0 }),
    );
    let visibility = words.len() as u32;
    // Two half floats to a word, the first in the low 16 bits; an odd last one with a zero.
    let pair = |low: u16, high: u16| u32::from(low) | u32::from(high) << 16;
    for probe in grid.visibility.chunks_exact(coefficients) {
        for two in probe.chunks(2) {
            words.push(pair(two[0].to_native(), two.get(1).map_or(0, |half| half.to_native())));
        }
    }
    let bounce = words.len() as u32;
    words.extend(
        grid.bounce.as_chunks::<2>().0.iter().map(|[low, high]| pair(low.to_native(), high.to_native())),
    );
    (words, [data, visibility, bounce, 0], visibility_words as u32)
}

/// Per probe, whether some brick it belongs to (up to eight: it may be a corner, on an edge or a
/// face, or inside) is empty or past the grid's extent: the probes the grid fades out toward.
fn edge_probes(grid: &ArchivedProbeGrid) -> Vec<bool> {
    let bricks = grid.bricks().map(i64::from);
    let kept = |brick: [i64; 3]| {
        brick.iter().zip(bricks).all(|(&b, n)| (0..n).contains(&b))
            && grid.brick_table[(brick[0] + bricks[0] * (brick[1] + bricks[1] * brick[2])) as usize]
                .to_native()
                != EMPTY_BRICK
    };
    let side = i64::from(BRICK_CELLS);
    let mut edges = vec![false; grid.probe_count()];
    for (position, entry) in grid.brick_table.iter().enumerate() {
        let entry = entry.to_native();
        if entry == EMPTY_BRICK {
            continue;
        }
        let position = position as i64;
        let brick =
            [position % bricks[0], position / bricks[0] % bricks[1], position / (bricks[0] * bricks[1])];
        for local in 0..BRICK_PROBES {
            let probe = grid.brick_probes[(entry * BRICK_PROBES + local) as usize].to_native() as usize;
            if edges[probe] {
                continue;
            }
            let offset =
                [local % BRICK_SIDE, local / BRICK_SIDE % BRICK_SIDE, local / (BRICK_SIDE * BRICK_SIDE)];
            // Along each axis, the brick holding the probe, or the two either side of the face
            // it lies on.
            let around = |axis: usize| {
                let at = brick[axis] * side + i64::from(offset[axis]);
                let low = at.div_euclid(side);
                if at.rem_euclid(side) == 0 { [low - 1, low] } else { [low, low] }
            };
            let (xs, ys, zs) = (around(0), around(1), around(2));
            edges[probe] = xs.iter().any(|&x| ys.iter().any(|&y| zs.iter().any(|&z| !kept([x, y, z]))));
        }
    }
    edges
}

impl GpuGrid {
    fn new(
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        layouts: &AmbientLayouts,
        sky_light: &wgpu::Buffer,
        uniforms: &wgpu::Buffer,
        grid: &ArchivedProbeGrid,
    ) -> Result<Self, RenderError> {
        let kept = grid.brick_count() as u32;
        let limits = device.limits();
        let max_side = limits.max_texture_dimension_3d;
        let atlas = atlas_layout(kept, max_side);
        let texels = kept.checked_mul(BRICK_PROBES).ok_or(RenderError::ProbeGridTooLarge { bricks: kept })?;
        let fits = atlas[2] <= max_side / (BRICK_SIDE * ATLAS_SUB_VOLUMES)
            && atlas[0].max(atlas[1]) <= max_side / BRICK_SIDE
            && grid.bricks().iter().all(|&bricks| bricks <= max_side)
            && texels.div_ceil(WORKGROUP) <= limits.max_compute_workgroups_per_dimension;
        if !fits {
            return Err(RenderError::ProbeGridTooLarge { bricks: kept });
        }
        let (words, offsets, visibility_words) = probe_layout(grid);
        let word_bytes = (words.len() * 4) as u64;
        if word_bytes > limits.max_storage_buffer_binding_size {
            return Err(RenderError::ProbeGridTooLarge { bricks: kept });
        }
        // A grid may arrive on a device already lost: no API that panics on one.
        let words_buffer = buffer::filled(
            device,
            Some("probe grid"),
            bytemuck::cast_slice(&words),
            wgpu::BufferUsages::STORAGE,
        );
        let atlas_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("probe atlas"),
            size: wgpu::Extent3d {
                width: atlas[0] * BRICK_SIDE,
                height: atlas[1] * BRICK_SIDE,
                depth_or_array_layers: atlas[2] * BRICK_SIDE * ATLAS_SUB_VOLUMES,
            },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: STORAGE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let bricks = grid.bricks();
        let table = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("brick table"),
            size: wgpu::Extent3d { width: bricks[0], height: bricks[1], depth_or_array_layers: bricks[2] },
            mip_level_count: 1,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D3,
            format: wgpu::TextureFormat::R32Uint,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
            view_formats: &[],
        });
        let entries: Vec<u32> = grid.brick_table.iter().map(|entry| entry.to_native()).collect();
        queue.write_texture(
            table.as_image_copy(),
            bytemuck::cast_slice(&entries),
            wgpu::TexelCopyBufferLayout {
                offset: 0,
                bytes_per_row: Some(bricks[0] * 4),
                rows_per_image: Some(bricks[1]),
            },
            table.size(),
        );
        let atlas_view = atlas_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let relight_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("probe relight"),
            layout: &layouts.relight,
            entries: &[
                wgpu::BindGroupEntry {
                    binding: 0,
                    resource: region(uniforms, RELIGHT_REGION, size_of::<RelightUniforms>()),
                },
                wgpu::BindGroupEntry { binding: 1, resource: words_buffer.as_entire_binding() },
                wgpu::BindGroupEntry { binding: 2, resource: sky_light.as_entire_binding() },
                wgpu::BindGroupEntry {
                    binding: 3,
                    resource: wgpu::BindingResource::TextureView(&atlas_view),
                },
            ],
        });
        let keys = grid.key_hours.len() as u32;
        let coefficients = grid.visibility_coefficients.to_native();
        Ok(Self {
            atlas: atlas_view,
            bricks: table.create_view(&wgpu::TextureViewDescriptor::default()),
            kept,
            relight_group,
            _words: words_buffer,
            relight: RelightUniforms {
                keys: [0; 4],
                weights: [0.0; 4],
                counts: [texels, coefficients, visibility_words, keys],
                offsets,
                atlas: [atlas[0], atlas[1], atlas[2], atlas[2] * BRICK_SIDE],
                slice: [0; 4],
            },
        })
    }
}

impl Reflection {
    fn new(
        device: &wgpu::Device,
        layouts: &AmbientLayouts,
        settings: ReflectionSettings,
        sky_cube: &wgpu::TextureView,
        sky_light: &wgpu::Buffer,
        uniforms: &wgpu::Buffer,
    ) -> Self {
        let mips = settings.mips();
        let size = settings.cube_size;
        let texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("reflection cube"),
            size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 6 },
            mip_level_count: mips,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: STORAGE_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let view = texture.create_view(&wgpu::TextureViewDescriptor {
            label: Some("reflection cube"),
            dimension: Some(wgpu::TextureViewDimension::Cube),
            ..Default::default()
        });
        let mip_view = |mip: u32, dimension| {
            texture.create_view(&wgpu::TextureViewDescriptor {
                label: Some("reflection mip"),
                dimension: Some(dimension),
                base_mip_level: mip,
                mip_level_count: Some(1),
                ..Default::default()
            })
        };
        // Mip 0 reads the sky cube; each rougher mip the one before it.
        let groups = (0..mips)
            .map(|mip| {
                let source = (mip > 0).then(|| mip_view(mip - 1, wgpu::TextureViewDimension::Cube));
                let target = mip_view(mip, wgpu::TextureViewDimension::D2Array);
                device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("reflection prefilter"),
                    layout: &layouts.prefilter,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 2, resource: sky_light.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(source.as_ref().unwrap_or(sky_cube)),
                        },
                        wgpu::BindGroupEntry {
                            binding: 6,
                            resource: region(
                                uniforms,
                                PREFILTER_REGION + REGION_ALIGNMENT * u64::from(mip),
                                size_of::<PrefilterUniforms>(),
                            ),
                        },
                        wgpu::BindGroupEntry {
                            binding: 7,
                            resource: wgpu::BindingResource::TextureView(&target),
                        },
                    ],
                })
            })
            .collect();
        Self { size, mips, view, groups }
    }

    /// Each mip's prefilter uniforms for a frame whose filtered faces start at `first_face`.
    /// Mip `i` is roughness `i / (mips − 1)`; GGX lobes of roughness α and α' convolve to about
    /// one of √(α² + α'²), so each mip adds the lobe that takes the one before it there.
    fn uniform_values(&self, first_face: u32) -> [PrefilterUniforms; MAX_REFLECTION_MIPS] {
        prefilter_values(self.size, self.mips, first_face)
    }
}

/// Each mip's prefilter uniforms for a chain of `mips` from `size` a side, whose filtered faces start at
/// `first_face` ([`Reflection::uniform_values`]; a reflection probe's chain too, M5 L3).
fn prefilter_values(size: u32, mips: u32, first_face: u32) -> [PrefilterUniforms; MAX_REFLECTION_MIPS] {
    let mut values = [PrefilterUniforms::default(); MAX_REFLECTION_MIPS];
    let last = (mips - 1).max(1) as f32;
    let alpha = |mip: u32| (mip as f32 / last).powi(2);
    for (mip, value) in (0..mips).zip(values.iter_mut()) {
        let added =
            if mip == 0 { 0.0 } else { (alpha(mip).powi(2) - alpha(mip - 1).powi(2)).max(0.0).sqrt() };
        let samples = if mip == 0 { 1 } else { PREFILTER_SAMPLES };
        *value = PrefilterUniforms {
            mip: [(size >> mip) as f32, added, samples as f32, if mip == 0 { 1.0 } else { 0.0 }],
            faces: [first_face, 0, 0, 0],
        };
    }
    values
}

impl GtaoTextures {
    fn new(
        device: &wgpu::Device,
        layouts: &AmbientLayouts,
        uniforms: &wgpu::Buffer,
        scene: (u32, u32),
    ) -> Self {
        let size = (scene.0.div_ceil(2).max(1), scene.1.div_ceil(2).max(1));
        let texture = |label| {
            device
                .create_texture(&wgpu::TextureDescriptor {
                    label: Some(label),
                    size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: STORAGE_FORMAT,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING
                        | wgpu::TextureUsages::STORAGE_BINDING
                        | wgpu::TextureUsages::COPY_SRC,
                    view_formats: &[],
                })
                .create_view(&wgpu::TextureViewDescriptor::default())
        };
        let raw = texture("gtao raw");
        let output = texture("gtao");
        let depth_texture = device.create_texture(&wgpu::TextureDescriptor {
            label: Some("gtao depths"),
            size: wgpu::Extent3d { width: size.0, height: size.1, depth_or_array_layers: 1 },
            mip_level_count: GTAO_DEPTH_MIPS,
            sample_count: 1,
            dimension: wgpu::TextureDimension::D2,
            format: GTAO_DEPTH_FORMAT,
            usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::STORAGE_BINDING,
            view_formats: &[],
        });
        let depths = depth_texture.create_view(&wgpu::TextureViewDescriptor::default());
        let depth_mips = std::array::from_fn(|mip| {
            depth_texture.create_view(&wgpu::TextureViewDescriptor {
                base_mip_level: mip as u32,
                mip_level_count: Some(1),
                ..wgpu::TextureViewDescriptor::default()
            })
        });
        let denoise_group = device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("gtao denoise"),
            layout: &layouts.denoise,
            entries: &[
                wgpu::BindGroupEntry { binding: 5, resource: wgpu::BindingResource::TextureView(&raw) },
                wgpu::BindGroupEntry { binding: 6, resource: wgpu::BindingResource::TextureView(&output) },
                wgpu::BindGroupEntry { binding: 7, resource: gtao_uniforms(uniforms) },
            ],
        });
        Self {
            scene,
            size,
            depths,
            depth_mips,
            raw,
            output,
            denoise_group,
            depths_groups: ViewGroups::default(),
            search_groups: ViewGroups::default(),
        }
    }

    /// The depth prefilter's, the search's and the blur's groups 2 for this frame's `views`.
    fn groups(
        &mut self,
        device: &wgpu::Device,
        layouts: &AmbientLayouts,
        uniforms: &wgpu::Buffer,
        views: GtaoViews<'_>,
    ) -> [&wgpu::BindGroup; 3] {
        let Self { depth_mips, depths, raw, depths_groups, search_groups, denoise_group, .. } = self;
        let GtaoViews { depth, normals, outlines, characters } = views;
        let view = wgpu::BindingResource::TextureView;
        let depths_group = depths_groups.get([depth, characters, outlines], || {
            let mip = |binding: u32| wgpu::BindGroupEntry {
                binding,
                resource: view(&depth_mips[(binding - 8) as usize]),
            };
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao depths"),
                layout: &layouts.depths,
                entries: &[
                    wgpu::BindGroupEntry { binding: 2, resource: view(depth) },
                    wgpu::BindGroupEntry { binding: 7, resource: gtao_uniforms(uniforms) },
                    mip(8),
                    mip(9),
                    mip(10),
                    mip(11),
                    wgpu::BindGroupEntry { binding: 13, resource: view(characters) },
                    wgpu::BindGroupEntry { binding: 14, resource: view(outlines) },
                ],
            })
        });
        let search_group = search_groups.get([normals], || {
            device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("gtao"),
                layout: &layouts.search,
                entries: &[
                    wgpu::BindGroupEntry { binding: 3, resource: view(normals) },
                    wgpu::BindGroupEntry { binding: 4, resource: view(raw) },
                    wgpu::BindGroupEntry { binding: 7, resource: gtao_uniforms(uniforms) },
                    wgpu::BindGroupEntry { binding: 12, resource: view(depths) },
                ],
            })
        });
        [depths_group, search_group, denoise_group]
    }
}

/// GTAO's uniforms in the ambient uniform buffer `uniforms`, as a binding.
fn gtao_uniforms(uniforms: &wgpu::Buffer) -> wgpu::BindingResource<'_> {
    region(uniforms, GTAO_REGION, size_of::<GtaoUniforms>())
}

/// A frame's ambient work, split for recording: its uploads, and its pass.
pub(crate) struct AmbientRecord<'a> {
    /// When the uniforms changed.
    pub upload: Option<AmbientUpload<'a>>,
    /// With a grid or GTAO.
    pub pass: Option<AmbientPass<'a>>,
}

/// The ambient share of a frame's uploads pass: every ambient uniform, in one write.
pub(crate) struct AmbientUpload<'a> {
    block: &'a AmbientBlock,
    buffer: &'a wgpu::Buffer,
}

impl AmbientUpload<'_> {
    pub(crate) fn write(&self, belt: &mut wgpu::util::StagingBelt, encoder: &mut wgpu::CommandEncoder) {
        buffer::stage(belt, encoder, self.buffer, 0, bytemuck::bytes_of(self.block));
    }
}

/// The reflection mips a frame filters, for the faces it filters.
struct PrefilterWork<'a> {
    pipeline: &'a wgpu::ComputePipeline,
    reflection: &'a Reflection,
    faces: Range<u32>,
}

/// A frame's light work, each part with its pipelines and only when due: the sky's projection
/// (its group and the faces it projects), the prefilter, and with a grid the relight (its group
/// and the texels it relights) and the characters (their group and the entries past the
/// fallback).
struct LightWork<'a> {
    compute_frame: &'a wgpu::BindGroup,
    projection: Option<(&'a ProjectionPipelines, &'a wgpu::BindGroup, u32)>,
    prefilter: Option<PrefilterWork<'a>>,
    relight: Option<(&'a wgpu::ComputePipeline, &'a wgpu::BindGroup, u32)>,
    characters: Option<(&'a wgpu::ComputePipeline, &'a wgpu::BindGroup, u32)>,
    compose: Option<ComposeWork<'a>>,
}

/// The reflection probes a frame composes (M5 L3), as bits, and what composing them needs: each one's
/// top level, then its rougher levels by the reflection cube's prefilter.
struct ComposeWork<'a> {
    compose: &'a wgpu::ComputePipeline,
    prefilter: &'a wgpu::ComputePipeline,
    shown: &'a ActiveProbes,
    probes: u64,
}

impl ComposeWork<'_> {
    fn dispatches(&self) -> u32 {
        self.probes.count_ones() * self.shown.mips
    }

    fn dispatch(self, pass: &mut wgpu::ComputePass<'_>) {
        let Self { compose, prefilter, shown, probes } = self;
        for probe in (0..shown.groups.len()).filter(|&probe| probes & (1 << probe) != 0) {
            let groups = &shown.groups[probe];
            let size = shown.size.div_ceil(PREFILTER_WORKGROUP);
            pass.set_pipeline(compose);
            pass.set_bind_group(3, &groups.compose, &[]);
            pass.dispatch_workgroups(size, size, 6);
            pass.set_pipeline(prefilter);
            for (mip, group) in (1..shown.mips).zip(&groups.prefilter) {
                let size = (shown.size >> mip).div_ceil(PREFILTER_WORKGROUP);
                pass.set_bind_group(3, group, &[]);
                pass.dispatch_workgroups(size, size, 6);
            }
        }
    }
}

impl LightWork<'_> {
    /// The dispatches it makes: the projection's three (the sky light's alone when it projects
    /// no face), one per mip for the prefilter, and one for each other part due.
    fn dispatches(&self) -> u32 {
        self.projection.map_or(0, |(_, _, faces)| if faces > 0 { 3 } else { 1 })
            + self.prefilter.as_ref().map_or(0, |prefilter| prefilter.reflection.mips)
            + u32::from(self.relight.is_some())
            + u32::from(self.characters.is_some())
            + self.compose.as_ref().map_or(0, ComposeWork::dispatches)
    }

    fn dispatch(self, pass: &mut wgpu::ComputePass<'_>) {
        let Self { compute_frame, projection, prefilter, relight, characters, compose } = self;
        if let Some((pipelines, group, faces)) = projection {
            // The three share a layout, so the groups stay bound; wgpu orders each dispatch's
            // writes before the next one's reads.
            pass.set_bind_group(0, compute_frame, &[]);
            pass.set_bind_group(3, group, &[]);
            if faces > 0 {
                pass.set_pipeline(&pipelines.projection);
                pass.dispatch_workgroups(faces, 1, 1);
                pass.set_pipeline(&pipelines.projection_faces);
                pass.dispatch_workgroups((faces * 9).div_ceil(WORKGROUP), 1, 1);
            }
            pass.set_pipeline(&pipelines.sky_light);
            pass.dispatch_workgroups(1, 1, 1);
        }
        if let Some(PrefilterWork { pipeline, reflection, faces }) = prefilter {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, compute_frame, &[]);
            for (mip, group) in (0..reflection.mips).zip(&reflection.groups) {
                let size = (reflection.size >> mip).div_ceil(PREFILTER_WORKGROUP);
                pass.set_bind_group(3, group, &[]);
                pass.dispatch_workgroups(size, size, faces.len() as u32);
            }
        }
        if let Some((pipeline, group, texels)) = relight {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(3, group, &[]);
            pass.dispatch_workgroups(texels.div_ceil(WORKGROUP), 1, 1);
        }
        if let Some((pipeline, group, count)) = characters {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(0, compute_frame, &[]);
            pass.set_bind_group(1, group, &[]);
            pass.dispatch_workgroups(count.div_ceil(WORKGROUP), 1, 1);
        }
        if let Some(compose) = compose {
            pass.set_bind_group(0, compute_frame, &[]);
            compose.dispatch(pass);
        }
    }
}

/// What GTAO reads, in a frame's graph: the scene prepass's depth, normals and outline mask, and
/// the character prepass's depth, which leave characters and their hulls out.
#[derive(Clone, Copy, Debug)]
pub(crate) struct GtaoInputs {
    pub depth: TextureId,
    pub normals: TextureId,
    pub outlines: TextureId,
    pub characters: TextureId,
}

/// [`GtaoInputs`]' views in a frame.
#[derive(Clone, Copy)]
struct GtaoViews<'v> {
    depth: &'v wgpu::TextureView,
    normals: &'v wgpu::TextureView,
    outlines: &'v wgpu::TextureView,
    characters: &'v wgpu::TextureView,
}

/// A frame's GTAO: its pipelines, its textures, and what making their groups for the frame's
/// views needs.
struct OcclusionWork<'a> {
    pipelines: &'a OcclusionPipelines,
    device: &'a wgpu::Device,
    layouts: &'a AmbientLayouts,
    uniform_buffer: &'a wgpu::Buffer,
    textures: &'a mut GtaoTextures,
}

impl OcclusionWork<'_> {
    /// The depth prefilter, the search and the blur.
    const DISPATCHES: u32 = 3;
}

/// A frame's ambient pass: the grid's work, then GTAO's.
pub(crate) struct AmbientPass<'a> {
    light: Option<LightWork<'a>>,
    occlusion: Option<OcclusionWork<'a>>,
}

impl<'a> AmbientPass<'a> {
    /// Adds the pass to `graph`, a side effect, since what it writes is persistent. With GTAO it
    /// reads `inputs` (the scene prepass's, which makes it run) and the main view through `view`
    /// (group 1, at offset 0). Add it after the sky cube's face, which the projection and the
    /// prefilter read, and the prepasses, and before the main pass, which reads what it writes.
    pub(crate) fn add(
        self,
        graph: &mut FrameGraph<'a>,
        view: &'a wgpu::BindGroup,
        inputs: GtaoInputs,
        labels: bool,
    ) {
        let Self { light, occlusion } = self;
        let mut builder = graph.add_pass(AMBIENT_PASS).side_effect();
        if occlusion.is_some() {
            let GtaoInputs { depth, normals, outlines, characters } = inputs;
            builder = builder.read(depth).read(normals).read(outlines).read(characters);
        }
        builder.record(move |ctx| {
            // GTAO's groups for the frame's views: made before the pass begins, after a resize.
            let gtao =
                occlusion.map(|OcclusionWork { pipelines, device, layouts, uniform_buffer, textures }| {
                    let size = textures.size;
                    let groups = (size.0.div_ceil(GTAO_WORKGROUP), size.1.div_ceil(GTAO_WORKGROUP));
                    let views = GtaoViews {
                        depth: ctx.view(inputs.depth),
                        normals: ctx.view(inputs.normals),
                        outlines: ctx.view(inputs.outlines),
                        characters: ctx.view(inputs.characters),
                    };
                    (pipelines, groups, textures.groups(device, layouts, uniform_buffer, views))
                });
            let mut pass = ctx.encoder.begin_compute_pass(&wgpu::ComputePassDescriptor {
                label: labels.then_some(AMBIENT_PASS),
                timestamp_writes: ctx.compute_timestamp_writes(),
            });
            if let Some(light) = light {
                light.dispatch(&mut pass);
            }
            if let Some((pipelines, groups, [depths, search, denoise])) = gtao {
                pass.set_pipeline(&pipelines.depths);
                pass.set_bind_group(1, view, &[0]);
                pass.set_bind_group(2, depths, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
                pass.set_pipeline(&pipelines.search);
                pass.set_bind_group(2, search, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
                pass.set_pipeline(&pipelines.denoise);
                pass.set_bind_group(2, denoise, &[]);
                pass.dispatch_workgroups(groups.0, groups.1, 1);
            }
        });
    }
}

#[cfg(test)]
mod tests {
    use sapphire_assets::probes::{EMPTY_BRICK, ProbeData, ProbeGrid};

    use super::*;
    use crate::lights::capsule_bins::UNBINNED_CAPSULES;
    use crate::shaders::{ShaderFile, evaluate_on_gpu};

    fn gtao_function<'a>(source: &'a str, signature: &str) -> &'a str {
        let start = source.find(signature).expect("the function");
        let end = source[start..].find("\n}\n").expect("its end");
        &source[start..start + end + 3]
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn gtao_mips_match_the_logarithmic_rule_at_every_rounded_offset() {
        // Beyond 80 on either axis only the last mip is reachable.
        let mut offsets: Vec<_> =
            (-80..=80).flat_map(|x| (-80..=80).map(move |y| [x as f32, y as f32, 0.0, 0.0])).collect();
        offsets.push([4096.0, 0.0, 0.0, 0.0]);
        let mip = gtao_function(ShaderFile::Occlusion.compiled_in(), "fn gtao_sample_mip(");
        let levels = evaluate_on_gpu(mip, None, "vec4<f32>(f32(gtao_sample_mip(input.xy)))", &offsets);
        for ([x, y, ..], [level, ..]) in offsets.into_iter().zip(levels) {
            let length = f64::from(x).hypot(f64::from(y));
            let expected = (length.max(1.0).log2() - 3.3).clamp(0.0, 3.0).floor();
            assert_eq!(f64::from(level), expected, "offset ({x}, {y})");
        }
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn gtao_arc_cosine_stays_finite_just_past_one() {
        // A normalized dot along the view ray rounds just above 1 for a surface beside the camera
        // (own review RS2-3), and `sqrt` of what's left below 0 is NaN. The inputs reach the shader
        // through a buffer, so no compiler can fold them: without the guard Metal returns NaN here
        // in spite of its fast math, and CI's lavapipe job runs this too.
        let source = ShaderFile::Occlusion.compiled_in();
        let pi = source.lines().find(|line| line.starts_with("const GTAO_PI")).expect("its constant");
        let acos = gtao_function(source, "fn gtao_acos(");
        let wgsl = format!("{pi}\n{acos}");
        let inputs: Vec<f32> = vec![1.000_000_2, 1.000_000_5, -1.000_000_2, 1.0, -1.0, 0.5, 0.0, -0.5];
        let expected = inputs.iter().map(|x: &f32| x.clamp(-1.0, 1.0).acos());
        let results = evaluate_on_gpu(
            &wgsl,
            None,
            "vec4<f32>(gtao_acos(input.x))",
            &inputs.iter().map(|&x| [x; 4]).collect::<Vec<_>>(),
        );
        for ((x, expected), result) in inputs.iter().zip(expected).zip(results) {
            assert!((result[0] - expected).abs() < 1e-3, "acos({x}) is {expected}, not {}", result[0]);
        }
    }

    #[test]
    fn constants_are_only_those_that_are_on() {
        assert!(constants(&AmbientOcclusion::OFF, None, None).is_empty(), "the shader as before W5");
        let all = AmbientOcclusion { capsules: true, gtao: Some(GtaoSettings::DESKTOP) };
        let names = |lookup, reading| -> Vec<&str> {
            constants(&all, Some((lookup, reading)), None).iter().map(|(name, _)| *name).collect()
        };
        let shipping = GridReading::SHIPPING;
        assert_eq!(
            names(ProbeLookup::PerPixel, shipping),
            ["AMBIENT_PROBES", "AMBIENT_PROBE_CLASSES", "CAPSULE_AO", "GTAO"]
        );
        assert_eq!(
            names(ProbeLookup::PerVertex, shipping),
            ["AMBIENT_PROBES", "AMBIENT_PROBES_PER_VERTEX", "AMBIENT_PROBE_CLASSES", "CAPSULE_AO", "GTAO"]
        );
        // M6 E3's arm builds the lookup as it was: the constants from before it, and nothing else.
        let before = GridReading { classes: false, count_paths: false };
        assert_eq!(names(ProbeLookup::PerPixel, before), ["AMBIENT_PROBES", "CAPSULE_AO", "GTAO"]);
        assert_eq!(
            names(ProbeLookup::PerVertex, before),
            ["AMBIENT_PROBES", "AMBIENT_PROBES_PER_VERTEX", "CAPSULE_AO", "GTAO"]
        );
        // A counted run marks the paths; without a grid neither constant is passed.
        let counted = GridReading { classes: true, count_paths: true };
        assert_eq!(
            names(ProbeLookup::PerPixel, counted),
            ["AMBIENT_PROBES", "AMBIENT_PROBE_CLASSES", "MEASURE_PROBE_PATHS", "CAPSULE_AO", "GTAO"]
        );
        let capsules = AmbientOcclusion { capsules: true, gtao: None };
        assert_eq!(constants(&capsules, None, None), [("CAPSULE_AO", 1.0)]);
        // Reflection probes add theirs on desktop tiers, and nothing where only characters read them (M5 L3).
        assert_eq!(
            constants(&AmbientOcclusion::OFF, None, Some(ProbeMode::Parallax)),
            [("REFLECTION_PROBES", 2.0)]
        );
        assert_eq!(
            constants(&AmbientOcclusion::OFF, None, Some(ProbeMode::Plain)),
            [("REFLECTION_PROBES", 1.0)]
        );
        assert!(constants(&AmbientOcclusion::OFF, None, Some(ProbeMode::CharactersOnce)).is_empty());
    }

    #[test]
    fn settings_are_checked() {
        assert_eq!(GtaoSettings::DESKTOP.validate(), Ok(()));
        let bad = [
            GtaoSettings { slices: 0, ..GtaoSettings::DESKTOP },
            GtaoSettings { steps: 9, ..GtaoSettings::DESKTOP },
            GtaoSettings { radius: f32::NAN, ..GtaoSettings::DESKTOP },
            GtaoSettings { radius: 0.0, ..GtaoSettings::DESKTOP },
            GtaoSettings { radius: f32::from_bits(1), ..GtaoSettings::DESKTOP },
            GtaoSettings { radius: f32::MIN_POSITIVE, ..GtaoSettings::DESKTOP },
        ];
        for settings in bad {
            assert!(settings.validate().is_err(), "{settings:?}");
            assert!(AmbientOcclusion { capsules: false, gtao: Some(settings) }.validate().is_err());
        }
        assert!(ReflectionSettings { cube_size: 96 }.validate().is_err());
        assert!(ReflectionSettings { cube_size: 1024 }.validate().is_err());
        assert_eq!(ReflectionSettings::default().validate(), Ok(()));
        // 128 → 8 in five mips; 16 → 8 in two.
        assert_eq!(ReflectionSettings { cube_size: 128 }.mips(), 5);
        assert_eq!(ReflectionSettings { cube_size: 16 }.mips(), 2);
        assert!(ReflectionSettings { cube_size: 512 }.mips() as usize <= MAX_REFLECTION_MIPS);
    }

    #[test]
    fn rougher_mips_add_the_difference_of_their_lobes() {
        // One stand-in reflection's uniforms, without a device: only the size and mips matter.
        let alpha = |mip: u32, mips: u32| (mip as f32 / (mips - 1) as f32).powi(2);
        let mips = 5;
        let mut total = 0.0f32;
        for mip in 1..mips {
            let added = (alpha(mip, mips).powi(2) - alpha(mip - 1, mips).powi(2)).sqrt();
            total = (total * total + added * added).sqrt();
            assert!((total - alpha(mip, mips)).abs() < 1e-6, "mip {mip}: {total}");
        }
    }

    #[test]
    fn the_relight_runs_all_at_once_in_slices_or_not_at_all() {
        let sky = Vec3::new(0.3, 0.4, 0.6);
        let keys = ProbeKeys { keys: [2, 3, 0, 0], weights: [0.5, 0.5, 0.0, 0.0], share: 1.0 };
        let mut schedule = RelightSchedule::all();
        let work = |project, faces, bricks| RelightWork { project, faces, bricks };
        // A grid arrives: every face projected, every brick relit.
        assert_eq!(schedule.frame(10, 2..3, keys, sky), work(true, 0..6, 0..10));
        // Nothing changes: nothing runs.
        assert_eq!(schedule.frame(10, 0..0, keys, sky), work(false, 0..0, 0..0));
        // The sky cube draws a face: its projection, then each slice of 3 bricks in turn, the
        // last one short, and nothing after.
        assert_eq!(schedule.frame(10, 4..5, keys, sky), work(true, 4..5, 0..3));
        for bricks in [3..6, 6..9, 9..10, 0..0] {
            assert_eq!(schedule.frame(10, 0..0, keys, sky), work(false, 0..0, bricks));
        }
        // The keys' weights drift a little: slices again, from the first since every slice had relit (M6 line 51),
        // every slice after the last change.
        let drift = |by: f32| ProbeKeys { weights: [0.5 - by, 0.5 + by, 0.0, 0.0], ..keys };
        assert_eq!(schedule.frame(10, 0..0, drift(0.001), sky), work(false, 0..0, 0..3));
        assert_eq!(schedule.frame(10, 0..0, drift(0.002), sky), work(false, 0..0, 3..6));
        for bricks in [6..9, 9..10, 0..3, 0..0] {
            assert_eq!(schedule.frame(10, 0..0, drift(0.002), sky), work(false, 0..0, bricks));
        }
        // A jump in the keys or the authored sky: every brick at once, and for the sky's a
        // projection of no face, the scale alone. A small change of the sky alone waits for the
        // cube's next face.
        assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky), work(false, 0..0, 0..10));
        assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky * 1.2), work(true, 0..0, 0..10));
        assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky * 1.21), work(false, 0..0, 0..0));
        assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky * 1.21), work(true, 0..0, 0..3));
        // A reflective character's prefilter starting again (M1 C7): every face, and the bricks
        // in slices, as after any projection: from the first, since the jumps relit every brick.
        for _ in 0..3 {
            schedule.frame(10, 0..0, drift(0.1), sky * 1.21);
        }
        schedule.reproject();
        assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky * 1.21), work(true, 0..6, 0..3));
        // A change while slices are due goes on from the next; once every slice has relit, the next change
        // starts again at the first, whichever slice came last.
        assert_eq!(schedule.frame(10, 1..2, drift(0.1), sky * 1.21), work(true, 1..2, 3..6));
        for bricks in [6..9, 9..10, 0..3, 0..0] {
            assert_eq!(schedule.frame(10, 0..0, drift(0.1), sky * 1.21), work(false, 0..0, bricks));
        }
        assert_eq!(schedule.frame(10, 2..3, drift(0.1), sky * 1.21), work(true, 2..3, 0..3));
        assert_eq!(schedule.frame(0, 3..4, keys, sky), work(true, 3..4, 0..0), "no grid: faces alone");

        // After held frames, every brick at once if any slice is due (M6 line 51), and then from the first.
        let mut schedule = RelightSchedule::all();
        schedule.frame(10, 0..6, keys, sky);
        assert_eq!(schedule.frame(10, 1..2, keys, sky), work(true, 1..2, 0..3));
        schedule.held();
        assert_eq!(schedule.frame(10, 0..0, keys, sky), work(false, 0..0, 0..10), "three slices were due");
        assert_eq!(schedule.frame(10, 0..0, keys, sky), work(false, 0..0, 0..0));
        schedule.held();
        assert_eq!(schedule.frame(10, 0..0, keys, sky), work(false, 0..0, 0..0), "none was");
        assert_eq!(schedule.frame(10, 2..3, keys, sky), work(true, 2..3, 0..3), "the hold is spent");
        schedule.held();
        assert_eq!(schedule.frame(10, 0..6, keys, sky), work(true, 0..6, 0..10), "the cube caught up too");

        // A lost frame's work is due again, in the slice it would have relit.
        let mut schedule = RelightSchedule::all();
        let before = schedule;
        assert_eq!(schedule.frame(10, 0..6, keys, sky), work(true, 0..6, 0..10));
        schedule.restore(before);
        assert_eq!(schedule.frame(10, 0..6, keys, sky), work(true, 0..6, 0..10), "a grid's arrival");
        let before = schedule;
        assert_eq!(schedule.frame(10, 2..3, keys, sky), work(true, 2..3, 0..3));
        schedule.restore(before);
        assert_eq!(schedule.frame(10, 2..3, keys, sky), work(true, 2..3, 0..3), "the same slice");
        // What was asked for since the lost frame stays asked for.
        let before = schedule;
        schedule.frame(10, 0..0, keys, sky);
        schedule = RelightSchedule::all();
        schedule.restore(before);
        assert_eq!(schedule.frame(10, 0..0, keys, sky), work(true, 0..6, 0..10), "a new grid");
        let before = schedule;
        schedule.frame(10, 0..0, keys, sky);
        schedule.reproject();
        schedule.restore(before);
        assert!(schedule.reproject, "a prefilter starting again");
        let entering = ProbeKeys { keys: [2, 3, 4, 0], ..drift(0.1) };
        assert!(keys_change(&drift(0.1), &entering) == 0.0);
        assert!((keys_change(&keys, &ProbeKeys::single(2)) - 1.0).abs() < 1e-6);
        // A lid closing over the sky (M6 Z3) is a change of the bounce by the share it takes: a snap is a jump, a
        // turn over seconds drifts in slices, and the relight adds each key's weight times the share.
        let lidded = ProbeKeys { share: 0.2, ..keys };
        assert!((keys_change(&keys, &lidded) - 0.8).abs() < 1e-6);
        assert_eq!(lidded.bounce_weights(), [0.1, 0.1, 0.0, 0.0]);
        assert_eq!(keys.bounce_weights(), keys.weights, "a clear sky's weights to the bit");
        let mut schedule = RelightSchedule::all();
        schedule.frame(10, 0..0, keys, sky);
        assert_eq!(schedule.frame(10, 0..0, lidded, sky), work(false, 0..0, 0..10), "a snap: every brick");
        let turning = ProbeKeys { share: 0.19, ..keys };
        assert_eq!(schedule.frame(10, 0..0, turning, sky), work(false, 0..0, 0..3), "a drift: a slice");
        assert!(
            !ProbeKeys { share: f32::NAN, ..keys }.is_valid()
                && !ProbeKeys { share: -1.0, ..keys }.is_valid()
        );
    }

    #[test]
    fn the_atlas_lays_bricks_in_rows_and_layers() {
        assert_eq!(atlas_layout(52, 256), [51, 2, 1]);
        assert_eq!(atlas_layout(51 * 51 + 1, 256), [51, 51, 2]);
        assert_eq!(atlas_layout(0, 2048), [1, 1, 1]);
        assert_eq!(atlas_layout(80, 2048), [64, 2, 1]);
        assert_eq!(atlas_layout(64 * 64 + 1, 2048), [64, 64, 2]);
        for kept in [1, 63, 64, 65, 4096, 5000] {
            let [x, y, z] = atlas_layout(kept, 2048);
            assert!(x * y * z >= kept, "{kept} bricks fit");
        }
    }

    /// A one-brick grid with three keys, L1 or L2 visibility.
    fn grid(coefficients: u32) -> ProbeGrid {
        let probes = BRICK_PROBES as usize;
        let keys = 3;
        let half = |value: f32| half::f16::from_f32(value).to_bits();
        ProbeGrid {
            origin: [0.0; 3],
            spacing: 1.0,
            bricks: [1, 1, 2],
            brick_table: vec![0, EMPTY_BRICK],
            brick_probes: (0..BRICK_PROBES).rev().collect(),
            key_hours: vec![6.0, 12.0, 18.0],
            visibility_coefficients: coefficients,
            visibility: (0..probes * coefficients as usize).map(|i| half(i as f32)).collect(),
            bounce: (0..probes * keys * 12).map(|i| half(-(i as f32))).collect(),
            probe_data: (0..probes)
                .map(|i| ProbeData { free: [i as u8 % 32; 6], valid: true }.to_bits())
                .collect(),
        }
    }

    #[test]
    fn probe_words_hold_every_section_in_order() {
        for coefficients in [4, 9] {
            let cooked = grid(coefficients).to_cooked().unwrap();
            let archived = ProbeGrid::read(&cooked).unwrap();
            let (words, offsets, visibility_words) = probe_layout(archived);
            let probes = BRICK_PROBES as usize;
            assert_eq!(visibility_words, coefficients.div_ceil(2));
            assert_eq!(words[0], BRICK_PROBES - 1, "the brick probes first");
            assert_eq!(offsets[0], BRICK_PROBES, "then the data");
            // Probe 5 is the brick's local probe 119, on its top face: an edge, the grid ending
            // past it.
            assert_eq!(words[offsets[0] as usize + 5], archived.probe_data[5].to_native() | PROBE_EDGE_BIT);
            let visibility = offsets[1] as usize;
            assert_eq!(visibility, offsets[0] as usize + probes);
            // Probe 2's visibility starts at its own word, low half first, padded for L2.
            let decode = |word: u32, high: bool| {
                half::f16::from_bits(if high { (word >> 16) as u16 } else { word as u16 }).to_f32()
            };
            let first = visibility + 2 * visibility_words as usize;
            assert_eq!(decode(words[first], false), (2 * coefficients) as f32);
            assert_eq!(decode(words[first], true), (2 * coefficients + 1) as f32);
            if coefficients == 9 {
                assert_eq!(words[first + 4] >> 16, 0, "the ninth's pad");
            }
            let bounce = offsets[2] as usize;
            assert_eq!(bounce, visibility + probes * visibility_words as usize);
            // Probe 1, key 2, green's first: coefficient (1 × 3 + 2) × 12 + 4.
            let index = (3 + 2) * 12 + 4;
            assert_eq!(decode(words[bounce + index / 2], index % 2 == 1), -(index as f32));
            assert_eq!(words.len(), bounce + probes * 3 * 6);
            assert_eq!(grid_bytes(archived, [1, 1, 1]), {
                let atlas = 5 * 5 * 5 * 5 * 8;
                (atlas + 2 * 4 + words.len() * 4) as u64
            });
        }
    }

    #[test]
    fn probes_on_the_kept_bricks_edge_are_marked() {
        // Two bricks side by side along x, kept, and a third above the first, empty: inside are
        // the probes off every outer face of the pair, the face between them included.
        let pair =
            ProbeGrid { bricks: [2, 2, 1], brick_table: vec![0, 1, EMPTY_BRICK, EMPTY_BRICK], ..grid(4) };
        // Probe indices in grid order (x fastest over 9 × 5 × 5), shared on the face between.
        let index = |[x, y, z]: [u32; 3]| x + 9 * (y + 5 * z);
        let brick_probes: Vec<u32> = (0..2)
            .flat_map(|brick| {
                (0..BRICK_PROBES).map(move |local| index([brick * 4 + local % 5, local / 5 % 5, local / 25]))
            })
            .collect();
        let probes = 9 * 5 * 5;
        let pair = ProbeGrid {
            brick_probes,
            visibility: vec![0; probes * 4],
            bounce: vec![0; probes * 3 * 12],
            probe_data: vec![0; probes],
            ..pair
        };
        let cooked = pair.to_cooked().unwrap();
        let edges = edge_probes(ProbeGrid::read(&cooked).unwrap());
        let inside: Vec<usize> = (0..probes).filter(|&probe| !edges[probe]).collect();
        let expected: Vec<usize> = (1..4)
            .flat_map(|z| (1..4).flat_map(move |y| (1..8).map(move |x| index([x, y, z]) as usize)))
            .collect();
        let mut expected = expected;
        expected.sort_unstable();
        assert_eq!(inside, expected, "7 × 3 × 3 probes off the outer faces");
    }

    #[test]
    fn bounded_capsules_preserve_the_exact_ordered_gpu_prefix() {
        // Compare the bytes sent to the GPU, including signed zero, rather than
        // float equality. Equal-distance entries must keep the full sort's order.
        let prefix = |candidates: &[(f32, CharacterBody)], cap: usize| -> Vec<[u32; 8]> {
            candidates
                .iter()
                .take(cap)
                .map(|(_, body)| {
                    let base = body.base.extend(body.radius).to_array();
                    let top = body.top.extend(0.0).to_array();
                    [base[0], base[1], base[2], base[3], top[0], top[1], top[2], top[3]].map(f32::to_bits)
                })
                .collect()
        };
        let mut keys = HashSet::new();
        for seed in 0..32u64 {
            let mut random = seed + 1;
            for count in [0, 1, 8, 16, 17, 18, 32, 63, 64, 65, 129, 256, 512] {
                for kind in 0..4 {
                    let mut bodies = Vec::new();
                    for i in 0..count {
                        random = random.wrapping_mul(6364136223846793005).wrapping_add(1);
                        let center = if kind == 1 {
                            Vec3::ZERO
                        } else if kind == 2 && i % 3 == 0 {
                            Vec3::splat(f32::MAX)
                        } else {
                            Vec3::new((random >> 32) as u32 as f32 * 0.0001, i as f32, 2.0)
                        };
                        let radius = if kind == 3 && i % 7 == 0 { 0.0 } else { 0.1 + i as f32 * 0.001 };
                        let body = CharacterBody::capsule(center - Vec3::Y, center + Vec3::Y, radius);
                        bodies.push(body);
                        if i % 4 == 0 {
                            bodies.push(body);
                        }
                    }
                    if bodies.len() >= 2 {
                        bodies[0] = CharacterBody::capsule(Vec3::ZERO, Vec3::Y, 0.5);
                        bodies[1] = bodies[0];
                        bodies[1].base.x = -0.0;
                    }
                    for (eye, cap) in [Vec3::ZERO, Vec3::new(12.0, -3.0, 9.0), Vec3::splat(f32::MAX)]
                        .into_iter()
                        .flat_map(|eye| [(eye, UNBINNED_CAPSULES), (eye, MAX_CAPSULES)])
                    {
                        let mut expected = Vec::new();
                        let mut actual = Vec::new();
                        select_capsules_full(bodies.iter().copied(), eye, &mut expected);
                        select_capsules(bodies.iter().copied(), eye, cap, &mut actual, &mut keys);
                        assert_eq!(
                            prefix(&actual, cap),
                            prefix(&expected, cap),
                            "seed={seed} count={count} kind={kind} cap={cap}"
                        );
                        // Iterators without an upper bound must also use the exact prefix.
                        let mut index = 0;
                        let input = &bodies;
                        let unknown_length = std::iter::from_fn(move || {
                            let body = input.get(index).copied();
                            index += 1;
                            body
                        });
                        select_capsules(unknown_length, eye, cap, &mut actual, &mut keys);
                        assert_eq!(prefix(&actual, cap), prefix(&expected, cap));
                    }
                }
            }
        }
    }

    #[test]
    fn bounded_capsules_keep_seventeen_unless_ties_require_the_full_sort() {
        let mut bodies: Vec<_> = (0..100)
            .map(|i| {
                CharacterBody::capsule(Vec3::new(i as f32, -1.0, 0.0), Vec3::new(i as f32, 1.0, 0.0), 0.5)
            })
            .collect();
        let mut candidates = Vec::new();
        let mut keys = HashSet::new();
        select_capsules(bodies.iter().copied(), Vec3::ZERO, UNBINNED_CAPSULES, &mut candidates, &mut keys);
        assert_eq!(candidates.len(), UNBINNED_CAPSULES + 1);

        // A tie just beyond the selected sixteen must still trigger the fallback:
        // the full unstable sort can put either tied body in its last GPU slot.
        bodies[16].base.x = bodies[15].base.x;
        bodies[16].top.x = bodies[15].top.x;
        bodies[16].radius = 0.75;
        select_capsules(bodies.iter().copied(), Vec3::ZERO, UNBINNED_CAPSULES, &mut candidates, &mut keys);
        assert_eq!(candidates.len(), bodies.len());
        let mut expected = Vec::new();
        select_capsules_full(bodies.iter().copied(), Vec3::ZERO, &mut expected);
        assert_eq!(candidates, expected);
    }
}
