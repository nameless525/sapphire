//! The water surface (M6 W3b; spec §5.21): each lake's and river's cooked surface (`sapphire_zone::water::drawn`,
//! a `.swater`: its mesh and its info texture) drawn with the water family's painted look
//! ([`sapphire_assets::material::WaterMaterial`], `shaders/water.wgsl`, whose header has the shading).
//!
//! - **A family of its own** ([`PipelineFamily::Water`]): two pipelines, the surface (a tier's variant) and the
//!   underside. **Nothing of it exists until a body is uploaded** ([`Renderer::upload_water`]) or a load declares
//!   water ([`PipelineInventory::water`]), so a zone without water builds none of it.
//! - **A body is one draw** (a zone has at most [`MAX_BODIES`]): its vertices and indices in buffers of its own,
//!   its info texture (`Rgba16Float`, metres, M6 H8a) and its uniforms, all made at its upload and let go of at
//!   its free; its material's block is read on the CPU each frame, as the sky reads its family's, so a hot
//!   reload of the material shows on the next frame. A body naming no material draws with the renderer's own
//!   ([`WaterMaterial::default`]), uploaded with the first body.
//! - **Where it draws: in the main pass, after the transparent surfaces and before the fog cards,** blended over
//!   what the pass drew, depth-tested against it and writing none, so mist in front of a lake draws over it and
//!   everything standing in it covers it where it stands out. Where the frame has the scene prepass's depth to
//!   read (the desktops, whose temporal AA runs it), its group binds that depth, which gives its alpha the
//!   water's own thickness; where the main pass writes that depth's stencil (M6 F5, `MainDepth::FromPrepass`),
//!   it can't be sampled there, so the water draws with the fog cards in their pass after it.
//! - **Refraction** (M6 W4, [`WaterSettings::refraction`]: the desktops): on a frame where a body's surface draws,
//!   the main pass ends after the transparent surfaces, a copy of the scene's colour is taken at half its size
//!   (`fs_refraction_copy`, [`WaterStats::refraction_copies`] and its bytes), and the water and the fog cards draw
//!   in a pass of their own after it, over the scene prepass's depth held read-only, as they do where the main pass
//!   writes F5's stencil. The surface reads the copy at its pixel moved by its slope's lean, so many metres of it as
//!   the water is deep (at most [`REFRACTION_REACH`]), seen at the surface's distance: the bed bends. Where the
//!   scene's depth at the moved pixel stands in front of the surface, it reads its own pixel, so nothing in front
//!   leaks into the water; and its share fades in over the first [`REFRACTION_FADE`] of depth, so the shore meets
//!   the full-sized frame with no seam. A frame with no surface in view takes no copy and splits nothing.
//! - **From above or below:** the surface pipeline culls the faces that look down, the underside's those that
//!   look up; a body whose bounds lie wholly below the camera draws the surface alone, wholly above the underside
//!   alone, and one the camera's height crosses both.
//! - **Tiers** ([`WaterSettings`], `tiers.ron`): the desktops read the scene's depth, two ripple layers,
//!   sparkles, the bed's band and the probe through its box; Mobile-High the bed's band and the probe along the
//!   reflected ray, no sparkles; Mobile-Low one ripple layer, no bed band and the sky alone. The row's kill line drops the
//!   sparkles and the second layer by the same settings.
//! - **Waves** (M6 H1a; `sapphire_look::water`): a body's material holds its waves at a storm's sea share
//!   ([`WaterParams::waves`]); each frame the renderer scales them by the frame's share
//!   ([`FramePacket::sea`](crate::FramePacket::sea), [`SeaState`]) and the tier's count ([`WaterSettings::waves`])
//!   before the uniforms go up, and grows each drawn body's bounds by the most they move it. The vertex stage
//!   moves the cooked mesh's vertices as they are: a wave shorter than twice the mesh's squares (4 m on the
//!   desktops' 2 m cook, 8 m on the phones' 4 m) aliases there, and one under four squares draws faceted, its
//!   slope per pixel carrying the look; H1b's grid is the dense mesh. A calm body sums no wave.
//! - **The sea** (M6 H1b, [`Renderer::upload_sea`]): a zone's ocean has no cooked mesh. It draws through a grid
//!   that follows the camera (`water::grid`, `ocean_grid.wgsl`): rings of squares, each twice the last's
//!   side ([`OceanSettings`]: 7 rings of 64 a side on Desktop-High, 6 of 48 on Desktop-Low, 5 of 32 on
//!   Mobile-High and 4 of 16 on Mobile-Low), each snapped to its own lattice so the waves don't swim, one draw a
//!   ring, and a skirt out to the horizon. It sums the body's waves as a lake does, so the twin answers it, each
//!   wave fading out where the rings' squares grow past a quarter of it; Mobile-Low's sea sums none and lies
//!   flat. Its two pipelines (the grid's surface and underside, from the same fragments) are built only for a sea
//!   ([`PipelineInventory::ocean`]).
//! - **Running water** (M6 H3b): a body whose info texture holds a current (a river's: its cooked flow scale
//!   above 0) draws its ripples riding it along the ribbon's `v` at the current's speed, in two phases half a
//!   cycle apart with a noise moving each point's start ([`WaterSettings::flow_phases`]: one on Mobile-Low),
//!   foam where it runs fast and shallow by the shore or a rock, and each of its falls ([`WaterFall`], the river
//!   cook's, at most [`MAX_FALLS`] a body) draws its sheet and the foam where it lands. A still body's pixels take
//!   none of it, as they were. The material holds the terms (`WaterMaterial::flow`).
//! - **A fall's look** (M6 H8b, under `WATER_LOOK`): the cook curves the sheet over its lip; its face takes its slope
//!   from the drawn triangles (the world position's screen derivatives), so a vertex carries no normal. From a
//!   lip band before its lip to its foot, the face draws a sheet over the water: two thin layers of threads riding
//!   down at the current's speed and faster (the second where the tier rides two ripple layers: not Mobile-Low), with
//!   gaps in its cover that widen toward the foot so the cliff shows through, sides wandering on noise, the water's
//!   teal where it pours thick over the lip and white once thrown, lit on its own slope. Where it lands, a core of
//!   whole foam and a ring broken by the current's noise spread over the pool. Far off, the sheet's cover fades to
//!   its expected share and the foam's pattern to its mean, the foam's edges softening by the pixel's width, so a
//!   far sheet keeps its gaps' share and the foot the same pale ring. No pass, binding or pipeline: the same pixels, behind the look's override.
//! - **The coast** (M6 H2, `sapphire_look::water`'s coast model): the sea's info texture is its cooked band along the
//!   zone's coast, ringed by land on its landward side (or one texel of open sea where it has none), which its grid's
//!   vertex stage reads too (outside the band, its nearest edge texel, so the sea rests under the land past it, as do
//!   the pixels' slope and crest foam, while their depth and shore distance read open sea there on every side): where
//!   the bed shoals near the shore, a train of breakers at the period and amplitude of the sea's largest wave at the
//!   frame's share (`WaterBody::shape.zw`) runs in along the shore distance's gradient, steepening as it breaks, and
//!   the swash runs up the sand and back on its period, a sheet of foam and wet film where it stands over the land.
//!   Mobile-Low's flat sea draws its foam line alone, breathing with the swash's period. [`OceanSettings::shore`]
//!   switches it, by an override constant (`OCEAN_SHORE`) on the sea's pipelines alone; off, the sea draws as H1b's
//!   did, and its coast's texture isn't uploaded: `Renderer::upload_sea` drops it for one texel of open sea.
//! - **Rain on water** (M6 H6): the rain's rings (`rings.wgsl`, W7's include, [`crate::rain_surfaces`]) bend
//!   every drawn body's surface, lakes, rivers and the sea, on the tiers that ring it ([`WaterSettings::rain_rings`]:
//!   three layers on the desktops, one on Mobile-High, none on Mobile-Low, as its surfaces), walking at most the
//!   frame's layers, so `rain_surfaces.ripples` 0 rings no water either. They fade where a pixel is wider than their
//!   waves, as a puddle's do, the rain roughening the ripples there instead, and stop under shelter: the water reads
//!   the world's shelter map (group 0's binding 23, which its frame group already bound) a quarter metre above its
//!   surface, so a bridge or a pier's roof keeps the water under it still. No pipeline is added: the ring include's
//!   `RAIN_RINGS` and `WATER_RAIN_RINGS` are constants on the existing ones, and a dry frame walks no ring.
//! - **The storm sea** (M6 H6): past half the frame's sea share, the storm's share ([`storm_share`], 0 at half to 1
//!   at a storm's) roughens each body's ripples where a pixel can show them, greys and darkens its bands and, on
//!   the sea's grid where the tier draws them ([`WaterSettings::whitecaps`]: all but Mobile-Low), breaks
//!   whitecaps where the waves' crests reach a share of the steepest they rise together, drawn as foam: no
//!   texture, the waves' own. At the coast they give way to its breakers as the sea's own waves do, by the
//!   breaker's envelope, from the coast's read its foam already makes. Every body takes the rest at the frame's share, a lake's too; at a share of 0.5 or
//!   under (the rain preset's 0.45) the storm's share is 0 and the constants the same, so it draws as with them off.
//! - **Ring events at points** (M6 W5, [`RingEvent`], [`FramePacket::ring_events`](crate::FramePacket::ring_events)):
//!   rings spreading from where a swimmer stroked, entered, dived, surfaced or left, and the points of a moving
//!   swimmer's wake, which the stage keeps and sends those that show most first. The tier's most
//!   ([`WaterSettings::ring_events`]: 32, 32, 16 and 8) go into one read-only storage buffer of [`MAX_RING_EVENTS`]
//!   records that every body's group binds (group 2's binding 5), written only while a body draws, and the surface
//!   walks them past the rain's layers (`rings.wgsl`'s `event_ring`, under the `WATER_RING_EVENTS` override,
//!   which 0 compiles out): each bends the slope where the surface lies within a metre of its height and draws pale
//!   foam on its crests, faded where a pixel is wider than its waves. A wake is a run of rings: each spreads at
//!   [`RING_EVENT_SPEED`], slower than a swimmer, so behind her they meet in a V. No pipeline, pass or texture is
//!   added. The buffer's header holds the count in its first word; its second and third carry the characters'
//!   mirror's plane height and gate width (M6 W11, f32 bits, `Water::set_mirror`), and its fourth is free.
//! - **Caustics** (M6 H4, [`WaterSettings::caustics`], `shaders/water_caustics.wgsl`): the sunlight the moving surface
//!   gathers into lines on what lies under it, a generated pattern (no texture) that leans with the sun, eases to
//!   its mean where its lines grow finer than a pixel, and is gone in shadow, at night and in a full storm. How much
//!   of the light gathers (`sun_gathers`, from the sun's own height, so the moon makes none, and less in a storm)
//!   and where the pattern stands at the frame's time (`CausticFrame`) are the frame's uniforms, worked out here
//!   once. **Through the surface** ([`WaterCaustics::Surface`], all but Mobile-Low) the surface's own pixels add it
//!   to the bed they let through, one read of the pattern a pixel, under the `WATER_CAUSTICS` override. **The dive
//!   pass** ([`WaterCaustics::Dive`], the desktops, [`DIVE_PASS`]): on a frame whose camera is under water by day,
//!   short of a full storm, one triangle after the main pass multiplies what's drawn under the surface by one more
//!   than the light there, its points rebuilt from the scene prepass's depth: no copy, no target, and scene colour's
//!   alpha left alone. Since M6 H4b it is no pass of its own: it draws last in the main pass, in whichever render pass
//!   is current (the first, beside the main pass's own depth, splitting nothing; the second where the frame takes one,
//!   which holds the prepass's depth read-only), so the scene's colour is never loaded and stored again for it; under
//!   MSAA alone it keeps its own pass, `DIVE_PASS`. Its fog is walked only where its light can show. Since M6 H4c the
//!   depth it's drawn over rejects the sky and the open water before they shade (`Less` against its far-plane
//!   triangle), the cascades' shadow is read only past the terms that cost no read (WARP's `fs_water_dive_flat` reads
//!   it everywhere), and the pattern is worked out only where its light could move a half float (`CAUSTIC_UNSEEN`),
//!   all three exact. The light fades
//!   with the frame's fog (the water's, the layers' and the volumes'), as what it falls on does. The pass's pipeline
//!   is built with the pairs, so a load that declares water and a tier change bring it, and a crossing builds
//!   nothing. A tier that dives also bends the picture while under (`Renderer::declares_bends`): the stage's one
//!   `Shimmer` in the bends' buffer ([`crate::vfx`]'s `distortion`), whose pipelines a load with water declares.
//! - **The look** (M6 H8a, [`WaterSettings::look`], the `WATER_LOOK` override): what makes a body read as water rather
//!   than as a pool, all of it in the surface's own pixels and vertices: no pass, pipeline or binding. Ripples calm to
//!   their mean where a pixel outgrows them, so far water mirrors instead of glittering; foam lies only where the water
//!   moves (a current past a brisk walk, the sea's swell); a current draws its ripples out along it, faster in the
//!   middle than at the banks, with pale streaks; and **the bank**: the surface draws a copy of its margin as its
//!   second instance ([`WaterStats::bank_draws`]), whose vertices on the land past the shore climb onto the ground the
//!   info texture holds there (at most `BANK_CLIMB`), where it darkens and glosses what the water wets and draws
//!   nothing else: half a metre of a lake's or a river's bank, the sea's beach as far as its swash runs. The water's
//!   own surface lies flat, so each of its pixels is drawn once. Off (`--water-look off`), Mobile-High's bed band,
//!   W10's bend, the rings' lip and the dive's light are as they were before it too. WARP draws no bank
//!   ([`draws_no_bank`]): its shader compiler crashes on the bank's fragment code, so its surface draws
//!   `fs_water_flat`, the surface without it. What a body's own colours, ripples and glint are is its material's: the
//!   presets under `content/water/`. Since M6 H8d a pixel a fall's sheet covers whole works out the sheet alone, not
//!   the water under it that the sheet hides (`fs_water`; WARP's `fs_water_flat` works out both), and the sea's grid
//!   compiles none of running water's code (`WATER_RUNS` off: the sea never runs); both exact. A dev build's
//!   `--water-sheet off` ([`WaterSettings::sheet`], `WATER_SHEET`) draws the falls without their sheet, to price it.
//! - **Counters** ([`WaterStats`], rule R9): bodies, draws, triangles, the screen pixels the drawn bodies'
//!   bounds cover (an upper bound of what the water shades), the bytes of the info textures and meshes, the
//!   info textures' also a row of the memory ledger, the waves the drawn bodies sum, the sea's rings and
//!   vertices drawn, the drawn bodies that flow, the rain's ring layers the drawn water walked, and the ring events
//!   it read and those past the tier's.
//! - **A frozen body** ([`WaterLook::frozen`], M6 V6) is held here as every body is, but draws as ice: never in
//!   the water's draws, but through the [`ice_surfaces`](crate::ice_surfaces) pipelines with the ice material the
//!   renderer made from its water material (`Water::stale_ice`), its uniforms unwritten, in the scene prepass
//!   (its depth, normal, velocity and mask) as well as the main pass. A zone whose bodies are all frozen builds no
//!   water pipeline, and a body uploaded unshown (one a trip brings) builds none, water's or the ice's, until it's
//!   shown, since it doesn't know yet whether it's frozen.
//!
//! [`Renderer::upload_water`]: crate::Renderer::upload_water
//! [`Renderer::upload_sea`]: crate::Renderer::upload_sea
//! [`PipelineInventory::water`]: crate::PipelineInventory::water
//! [`PipelineInventory::ocean`]: crate::PipelineInventory::ocean

pub(crate) mod grid;

use std::num::NonZeroU64;

use bytemuck::{Pod, Zeroable};
use glam::{Mat4, Vec2, Vec3, Vec4};
use sapphire_assets::material::{EnvironmentMaterial, Material, MaterialFamily, WaterMaterial, WaterParams};
use sapphire_assets::texture::Swizzle;
use sapphire_look::water::{MAX_WAVES, SWASH_LANDWARD, SeaState, ShoreTrain, checked_info_placement};
use sapphire_rhi::wgpu;
use sapphire_rhi::wgpu::util::DeviceExt;
use serde::{Deserialize, Serialize};

use crate::counts::PassCounts;
use crate::ice_surfaces::{IceSurfaceStats, ice_material};
use crate::materials::{MaterialHandle, MaterialRecord, Materials};
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::{SCENE_COLOR_FORMAT, VALUES_FORMAT};
use crate::rain_surfaces::MAX_RING_LAYERS;
use crate::shader_builds::Step;
use crate::shaders::{self, BuildOn, Program, ShaderSources};
use crate::{RenderError, buffer};
use grid::{GridIndices, MAX_RINGS, RING_BYTES, Rings};

/// The most bodies the renderer draws at once: a zone's most (`sapphire_zone::water::MAX_BODIES`).
pub const MAX_BODIES: usize = 16;

/// A body's probe when it has none shown (`water.wgsl`'s `NO_WATER_PROBE`).
pub(crate) const NO_PROBE: u32 = u32::MAX;

/// The most falls a body draws (M6 H3b): a river's first, downstream; `water.wgsl`'s `WATER_MAX_FALLS`.
pub const MAX_FALLS: usize = 4;

/// Bytes a vertex of a body's mesh takes: position and UV (`sapphire_zone::water::drawn::WaterVertex`).
pub(crate) const VERTEX_BYTES: u64 = 20;

/// The shader's constants.
mod override_constant {
    pub const SCENE_DEPTH: &str = "WATER_SCENE_DEPTH";
    pub const REFLECTION: &str = "WATER_REFLECTION";
    pub const RIPPLE_LAYERS: &str = "WATER_RIPPLE_LAYERS";
    pub const SPARKLES: &str = "WATER_SPARKLES";
    pub const BED_BAND: &str = "WATER_BED_BAND";
    pub const WAVES: &str = "WATER_WAVES";
    pub const OCEAN_CELLS: &str = "OCEAN_CELLS";
    pub const FLOW_PHASES: &str = "WATER_FLOW_PHASES";
    pub const OCEAN_SHORE: &str = "OCEAN_SHORE";
    pub const REFRACTION: &str = "WATER_REFRACTION";
    pub const RAIN_RINGS: &str = "WATER_RAIN_RINGS";
    pub const WHITECAPS: &str = "WATER_WHITECAPS";
    pub const RING_EVENTS: &str = "WATER_RING_EVENTS";
    pub const CAUSTICS: &str = "WATER_CAUSTICS";
    pub const LOOK: &str = "WATER_LOOK";
    pub const SHEET: &str = "WATER_SHEET";
    pub const RUNS: &str = "WATER_RUNS";
}

/// How many metres of the water's depth the refraction bends the bed by at the most (M6 W4; `water.wgsl`'s
/// `WATER_REFRACTION_REACH`): past it, deep water bends no further.
pub const REFRACTION_REACH: f32 = 2.0;

/// Over how many metres of depth the refraction's share fades in from the shore (M6 W4; `water.wgsl`'s
/// `WATER_REFRACTION_FADE`).
pub const REFRACTION_FADE: f32 = 0.3;

/// The most the water's margin climbs the ground beside it, metres (M6 H8a; `water.wgsl`'s `WATER_BANK_CLIMB`): on a
/// lake's or a river's bank, and on the sea's beach.
pub(crate) const BANK_CLIMB: [f32; 2] = [0.6, 1.5];

/// The refraction copy's format: the scene's colour's.
const REFRACTION_FORMAT: wgpu::TextureFormat = SCENE_COLOR_FORMAT;

/// The refraction copy's size for a scene of `size`: half, rounded up.
pub(crate) fn refraction_size((width, height): (u32, u32)) -> (u32, u32) {
    (width.div_ceil(2).max(1), height.div_ceil(2).max(1))
}

/// How many override constants the surface's pipelines take (`WaterSettings::constants`): [`WaterSettings`]'s and
/// the ring include's (M6 H6), each named once in `override_constant`. The grid's and the tests' reads go by name
/// (`constant_of`), never by place, so a new override grows this count and its list, and a list that drops one
/// fails to build.
const SURFACE_CONSTANTS: usize = 15;

/// How many the sea's grid takes: the surface's, then its own, the rings' squares a side (`OCEAN_CELLS`, M6 H1b),
/// its coast (`OCEAN_SHORE`, M6 H2) and no running water (`WATER_RUNS` off, M6 H8d: the sea never runs).
const GRID_CONSTANTS: usize = SURFACE_CONSTANTS + 3;

/// Sets the override constant `name` in `constants`.
fn set_constant(constants: &mut [(&'static str, f64)], name: &str, value: f64) {
    let slot = constants.iter_mut().find(|(each, _)| *each == name);
    slot.expect("every override set by name is in the list").1 = value;
}

/// The override constant `name`'s value in `constants`, if it is there; a name set twice fails, since a pipeline
/// takes only one of them.
#[cfg(test)]
fn constant_of(constants: &[(&'static str, f64)], name: &str) -> Option<f64> {
    let mut set = constants.iter().filter(|(each, _)| *each == name).map(|(_, value)| *value);
    let value = set.next();
    assert_eq!(set.count(), 0, "{name} set more than once");
    value
}

/// The sea's share past which it draws a storm's look (M6 H6): the rain preset's 0.45 and anything calmer draw as
/// before.
pub const STORM_FROM: f32 = 0.5;

/// The storm's share of the sea's `share` (M6 H6): 0 up to [`STORM_FROM`], rising to 1 at a storm's, 0 where it
/// isn't finite.
#[must_use]
pub fn storm_share(share: f32) -> f32 {
    let storm = (share - STORM_FROM) / (1.0 - STORM_FROM);
    if storm.is_finite() { storm.clamp(0.0, 1.0) } else { 0.0 }
}

/// A texel of a body's info texture (`sapphire_zone::water::drawn`'s layout): four half floats, little-endian.
pub type InfoTexel = [u8; 8];

/// The open sea's info texel: as deep as the texture says (32 m, `0x5000` as a half float), as far from a shore,
/// still. The sea's whole info texture (M6 H1b).
pub const OPEN_SEA: InfoTexel = [0x00, 0x50, 0x00, 0x50, 0, 0, 0, 0];

/// How far the sea's grid's skirt runs from the rings' middle, metres: its horizon (M6 H1b).
pub const SEA_HORIZON: f32 = grid::HORIZON;

/// What the water reflects ([`WaterSettings::reflection`]).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
pub enum WaterReflection {
    /// The sky alone (Mobile-Low).
    Sky,
    /// The body's reflection probe along the reflected ray as it is (Mobile-High), the sky where it has none.
    Probe,
    /// The body's probe through its box (the desktops).
    #[default]
    ProbeBox,
}

impl WaterReflection {
    const fn code(self) -> u32 {
        match self {
            Self::Sky => 0,
            Self::Probe => 1,
            Self::ProbeBox => 2,
        }
    }
}

/// Where the sun's caustics draw ([`WaterSettings::caustics`], M6 H4).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
pub enum WaterCaustics {
    /// Nowhere (Mobile-Low).
    #[default]
    Off,
    /// On the bed through the surface (Mobile-High).
    Surface,
    /// And on everything under the surface while the camera is under it, in a pass of its own, where the frame reads
    /// the scene prepass's depth (the desktops); the picture wobbles there too.
    Dive,
}

/// The water's settings for a renderer, from its quality tier (`tiers.ron`; see the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
#[serde(default)]
pub struct WaterSettings {
    /// Its alpha reads the scene prepass's depth as well as the bed's, where the frame runs the prepass (temporal
    /// AA's frames); elsewhere the bed's alone.
    pub scene_depth: bool,
    pub reflection: WaterReflection,
    /// How many ripple layers it reads, 1 or 2.
    pub ripple_layers: u8,
    pub sparkles: bool,
    /// The bed's colour through the shallows.
    pub bed_band: bool,
    /// How many of a body's Gerstner waves it sums, 0 to 4 (M6 H1a): the first, as authored. Four on every
    /// tier; the row's kill line takes Mobile-High to two and Desktop-Low to three.
    pub waves: u8,
    /// How many phases running water's ripples ride its current in, 1 or 2 (M6 H3b): two blend half a cycle apart
    /// so the ride never visibly starts over; one (Mobile-Low) starts over at each point's own time.
    pub flow_phases: u8,
    /// The sea's grid (M6 H1b).
    pub ocean: OceanSettings,
    /// The bed bent through the surface, from a half-sized copy of the scene's colour (M6 W4; the desktops): only
    /// where the frame reads the scene's depth ([`Self::scene_depth`] and the prepass), which keeps what stands in
    /// front out of it.
    pub refraction: bool,
    /// The most of the rain's ring layers the water walks, 0 to [`MAX_RING_LAYERS`] (M6 H6), and never more
    /// than the frame's (`rain_surfaces.ripples`): 0 rings no water.
    pub rain_rings: u8,
    /// Whether a storm's waves break in whitecaps on the sea's grid (M6 H6); off, the storm sea greys and roughens
    /// alone.
    pub whitecaps: bool,
    /// How many of a zone's floaters ride the water (M6 H5), the nearest the camera: 64, 64, 32 and 16. The stage's,
    /// on the CPU: the renderer draws them as any instance.
    pub floaters: u16,
    /// The most ring events at points the water draws (M6 W5), 0 to [`MAX_RING_EVENTS`]: 32, 32, 16 and 8. The
    /// stage keeps those that show most ([`FramePacket::ring_events`](crate::FramePacket::ring_events)); 0 draws
    /// none and compiles their loop out.
    pub ring_events: u8,
    /// Where the sun's caustics draw (M6 H4): the dive on the desktops, through the surface alone on Mobile-High, and
    /// nowhere on Mobile-Low.
    pub caustics: WaterCaustics,
    /// The water's look as it ships (M6 H8a): ripples that calm with the pixel's footprint, foam only where the water
    /// moves, a current's streaks and the wet bank. Off only for a measurement (the sandbox's `--water-look off`).
    pub look: bool,
    /// The bank's copy of each body's margin, with the look (M6 H8a): the wet film it draws up a bank and over the
    /// sea's beach. Off, the look draws without it (M6 H8c): only for a measurement (the sandbox's
    /// `--water-bank off`, the `bank-off` arm of `water-look-coast`, which prices the copy alone), or on a tier that
    /// steps it down: Mobile-High since H8c's step (the coast's look over its line there), whose beach and lake banks
    /// draw dry. No pipeline changes with it: the copy is the surface draw's second instance.
    pub bank: bool,
    /// A fall's sheet over its face, with the look (M6 H8b). Off, the look draws the falls without it (M6 H8d, the
    /// `WATER_SHEET` override): only for a measurement (the sandbox's `--water-sheet off`, the `sheet-off` arm of
    /// `water-look-falls`, which prices the sheet alone). Every tier draws it.
    pub sheet: bool,
}

impl Eq for WaterSettings {}

/// How a tier draws the sea's ring grid (M6 H1b; `tiers.ron`'s `water.ocean`, the [module docs](self)).
#[derive(Clone, Copy, Debug, PartialEq, Serialize, Deserialize, bevy_reflect::Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct OceanSettings {
    /// Rings about the camera, 1 to 8, each twice the last's squares.
    pub rings: u8,
    /// Squares a ring side, a multiple of 4 from 8 to 64.
    pub cells: u8,
    /// The innermost ring's squares, metres.
    pub spacing: f32,
    /// Whether the sea sums the body's waves (the tier's [`WaterSettings::waves`] of them); off, it lies flat
    /// (Mobile-Low).
    pub waves: bool,
    /// Whether the sea draws its coast (M6 H2): its cooked band's info texture, and where it sums waves, the
    /// breakers and the swash; where it lies flat, its foam line breathing with the swash's period. Off, the sea
    /// draws as open water to its shore, as H1b's did (the sandbox's `--shore-waves off`).
    pub shore: bool,
}

impl Default for OceanSettings {
    /// Desktop-High's: 7 rings of 64 from half a metre, about a kilometre each way, with its coast.
    fn default() -> Self {
        Self { rings: 7, cells: 64, spacing: 0.5, waves: true, shore: true }
    }
}

impl OceanSettings {
    /// `water.wgsl`'s `OCEAN_SHORE`: 0 no coast, 1 its foam line alone (a flat sea), 2 breakers and swash.
    fn shore_code(&self) -> u8 {
        match (self.shore, self.waves) {
            (false, _) => 0,
            (true, false) => 1,
            (true, true) => 2,
        }
    }

    /// How far the rings reach from their middle each way, metres; the skirt runs on from there to the horizon.
    pub fn reach(&self) -> f32 {
        f32::from(self.cells / 2) * self.spacing * (1u32 << self.rings.saturating_sub(1)) as f32
    }
}

impl Default for WaterSettings {
    /// The desktops' look.
    fn default() -> Self {
        Self {
            scene_depth: true,
            reflection: WaterReflection::ProbeBox,
            ripple_layers: 2,
            sparkles: true,
            bed_band: true,
            waves: MAX_WAVES as u8,
            ocean: OceanSettings::default(),
            flow_phases: 2,
            refraction: false,
            rain_rings: 3,
            whitecaps: true,
            floaters: 64,
            ring_events: MAX_RING_EVENTS as u8,
            caustics: WaterCaustics::Off,
            look: true,
            bank: true,
            sheet: true,
        }
    }
}

impl WaterSettings {
    /// The most ripple layers.
    pub const MAX_RIPPLE_LAYERS: u8 = 2;

    /// The most phases running water's ripples ride in.
    pub const MAX_FLOW_PHASES: u8 = 2;

    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if !(1..=Self::MAX_RIPPLE_LAYERS).contains(&self.ripple_layers) {
            return Err(("water.ripple_layers", "must be 1 or 2"));
        }
        if usize::from(self.waves) > MAX_WAVES {
            return Err(("water.waves", "must be 0 to 4"));
        }
        let ocean = self.ocean;
        if !(1..=MAX_RINGS).contains(&usize::from(ocean.rings)) {
            return Err(("water.ocean.rings", "must be 1 to 8"));
        }
        if !(8..=64).contains(&ocean.cells) || !ocean.cells.is_multiple_of(4) {
            return Err(("water.ocean.cells", "must be a multiple of 4 from 8 to 64"));
        }
        if !(ocean.spacing > 0.0 && ocean.spacing <= 16.0) {
            return Err(("water.ocean.spacing", "must be over 0 and at most 16 m"));
        }
        if !(1..=Self::MAX_FLOW_PHASES).contains(&self.flow_phases) {
            return Err(("water.flow_phases", "must be 1 or 2"));
        }
        if u32::from(self.rain_rings) > MAX_RING_LAYERS {
            return Err(("water.rain_rings", "must be within 0..=4"));
        }
        if usize::from(self.ring_events) > MAX_RING_EVENTS {
            return Err(("water.ring_events", "must be within 0..=32"));
        }
        Ok(())
    }

    /// How many Gerstner waves a body sums on this tier.
    pub fn wave_count(&self) -> usize {
        usize::from(self.waves).min(MAX_WAVES)
    }

    /// Whether a renderer that runs the scene prepass if `prepass` refracts (M6 W4): the bed is bent only where
    /// the scene's depth is read.
    pub fn refracts(&self, prepass: bool) -> bool {
        self.refraction && self.scene_depth && prepass
    }

    /// Whether a renderer that runs the scene prepass if `prepass` draws the dive's caustics (M6 H4): its points come
    /// from the scene's depth.
    pub fn dives(&self, prepass: bool) -> bool {
        self.caustics == WaterCaustics::Dive && self.scene_depth && prepass
    }

    /// The rain's ring layers the water walks on a frame whose puddles walk `frame` (M6 H6).
    pub fn ring_layers(&self, frame: u32) -> u32 {
        u32::from(self.rain_rings).min(MAX_RING_LAYERS).min(frame)
    }

    /// The most ring events at points a frame draws (M6 W5): the tier's, at most [`MAX_RING_EVENTS`].
    pub fn ring_event_count(&self) -> usize {
        usize::from(self.ring_events).min(MAX_RING_EVENTS)
    }

    /// The surface pipeline's constants, for a renderer that runs the scene prepass if `prepass`.
    fn constants(self, prepass: bool) -> [(&'static str, f64); SURFACE_CONSTANTS] {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        [
            (override_constant::SCENE_DEPTH, flag(self.scene_depth && prepass)),
            (override_constant::REFLECTION, f64::from(self.reflection.code())),
            (
                override_constant::RIPPLE_LAYERS,
                f64::from(self.ripple_layers.clamp(1, Self::MAX_RIPPLE_LAYERS)),
            ),
            (override_constant::SPARKLES, flag(self.sparkles)),
            // The look (M6 H8a) adds the bed's band where the tier reads no scene depth (Mobile-High): off, as before.
            (override_constant::BED_BAND, flag(self.bed_band && (self.look || self.scene_depth))),
            (override_constant::WAVES, self.wave_count() as f64),
            (override_constant::FLOW_PHASES, f64::from(self.flow_phases.clamp(1, Self::MAX_FLOW_PHASES))),
            (override_constant::REFRACTION, flag(self.refracts(prepass))),
            (override_constant::RAIN_RINGS, f64::from(self.ring_layers(MAX_RING_LAYERS))),
            // The sea's grid alone breaks whitecaps (`grid_constants`).
            (override_constant::WHITECAPS, 0.0),
            (crate::rain_surfaces::RAIN_RINGS, flag(self.ring_layers(MAX_RING_LAYERS) > 0)),
            (override_constant::RING_EVENTS, self.ring_event_count() as f64),
            (override_constant::CAUSTICS, flag(self.caustics != WaterCaustics::Off)),
            (override_constant::LOOK, flag(self.look)),
            (override_constant::SHEET, flag(self.sheet)),
        ]
    }

    /// The sea's grid pipelines' constants: the surface's, its waves none where the tier's sea lies flat and its
    /// whitecaps where the tier breaks them (M6 H6), then the sea's own: the rings' squares a side, its coast
    /// (M6 H2): none, its foam line alone where it lies flat, or breakers and swash; and no running water (M6 H8d):
    /// the sea's body never runs (`Renderer::upload_sea` gives it no flow scale), so its pipelines compile none of a
    /// current's or a fall's code, which drew nothing there.
    fn grid_constants(self, prepass: bool) -> [(&'static str, f64); GRID_CONSTANTS] {
        let flag = |on: bool| if on { 1.0 } else { 0.0 };
        let ocean: [(&'static str, f64); GRID_CONSTANTS - SURFACE_CONSTANTS] = [
            (override_constant::OCEAN_CELLS, f64::from(self.ocean.cells)),
            (override_constant::OCEAN_SHORE, f64::from(self.ocean.shore_code())),
            (override_constant::RUNS, 0.0),
        ];
        let mut constants = [("", 0.0); GRID_CONSTANTS];
        constants[..SURFACE_CONSTANTS].copy_from_slice(&self.constants(prepass));
        constants[SURFACE_CONSTANTS..].copy_from_slice(&ocean);
        if !self.ocean.waves {
            set_constant(&mut constants, override_constant::WAVES, 0.0);
        }
        set_constant(&mut constants, override_constant::WHITECAPS, flag(self.whitecaps));
        constants
    }
}

/// What the water drew in the last prepared frame, and what it holds (rule R9).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WaterStats {
    /// Bodies uploaded.
    pub bodies: u32,
    /// Bodies shown ([`WaterLook::shown`]), whether or not the view sees them.
    pub shown: u32,
    /// Surface draws: a body seen from above.
    pub draws: u32,
    /// Underside draws: a body seen from below.
    pub underside_draws: u32,
    /// Triangles those draws drew.
    pub triangles: u64,
    /// The main view's pixels the drawn bodies' bounds cover, held to the view: an upper bound of the pixels
    /// the water shades.
    pub bound_pixels: u64,
    /// Bytes of the bodies' info textures (W3a's budget: 4 MiB a zone on the desktops, 1 MiB on the phones).
    pub info_bytes: u64,
    /// Bytes of the bodies' vertices and indices.
    pub mesh_bytes: u64,
    /// Pipelines built: 0, 2 (the bodies' surface and underside, or the sea's grid's) or 4 (both pairs, M6 H1b), and
    /// with them the cooked bodies' rest depth (M6 W10), the refraction copy's (M6 W4) and the dive's (M6 H4), each
    /// where the tier has it.
    pub pipelines: u32,
    /// The Gerstner waves the drawn bodies sum this frame, at the frame's sea state and the tier's count (M6 H1a):
    /// none on a calm frame.
    pub waves: u32,
    /// The sea's grid's draws this frame (M6 H1b): its rings and its skirt, from above and from below.
    pub grid_draws: u32,
    /// The distinct vertices those draws stand, a side's worth: the rings' lattices without their holes and the
    /// skirt's far points.
    pub grid_vertices: u64,
    /// Drawn bodies whose water runs (M6 H3b): a river's, whose info texture holds a current.
    pub flowing: u32,
    /// Surface draws with the water's look as it ships ([`WaterSettings::look`], M6 H8a): every one of them, or none
    /// on the measurement without it.
    pub look_draws: u32,
    /// Those that draw the bank's copy of their margin too (M6 H8a): a second instance of the surface, a cooked
    /// body's, or the sea's rings where it has a coast; its triangles are in [`Self::triangles`].
    pub bank_draws: u32,
    /// Copies of the scene's colour taken for refraction this frame (M6 W4): 1 where a body's surface draws on a
    /// tier that refracts, else 0.
    pub refraction_copies: u32,
    /// Bytes of that copy: a half-sized `Rgba16Float`.
    pub refraction_bytes: u64,
    /// The dive's draws this frame (M6 H4): 1 with the camera under water by day, not under ice (M6 Z3), on a tier
    /// that dives, else 0. In the main pass since M6 H4b, a pass of its own only under MSAA.
    pub dive_passes: u32,
    /// The rain's ring layers the drawn water walked this frame (M6 H6): the tier's, at most the frame's, while
    /// rain rings and a body draws; 0 otherwise.
    pub rain_rings: u32,
    /// Ring events at points the water read this frame (M6 W5): the frame's, at most the tier's
    /// ([`WaterSettings::ring_events`]), while a body draws; 0 otherwise.
    pub ring_events: u32,
    /// The frame's ring events past the tier's most, not drawn: those that show least, since the stage sends those
    /// that show most first.
    pub ring_events_dropped: u32,
}

/// One body's uniforms (`water.wgsl`'s `WaterBody`).
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuWaterBody {
    params: WaterParams,
    /// xy: the info texture's origin (x, z); zw: one over its width and height in metres.
    info: [f32; 4],
    /// x: how far the drawn surface runs onto land, metres; y: the sea's height (M6 H1b); zw: the sea's breakers
    /// (M6 H2, [`ShoreTrain`]), their amplitude and whole cycles in the hour.
    shape: [f32; 4],
    /// x: its probe among those shown, or [`NO_PROBE`]; y: the storm's share ([`storm_share`], M6 H6), its
    /// `f32` bits (`shape.zw` is H2's breakers); zw: 0.
    probe: [u32; 4],
    /// Running water (M6 H3b): x its info texture's flow scale, metres a second (0 for still water, which draws
    /// none of it); y its falls, as a float; z, w where its current comes to rest along it, metres
    /// ([`WaterLook::rest`]; w 0 for nowhere).
    flow: [f32; 4],
    /// Each fall's lip and foot along the river (the ribbon's `v`) and its width at each, metres.
    falls: [[f32; 4]; MAX_FALLS],
}

/// The most ring events at points a frame draws (M6 W5): Desktop-High's, the size of the water's event buffer.
pub const MAX_RING_EVENTS: usize = 32;

/// How long a ring event's ring lasts, seconds (M6 W5; `rings.wgsl`'s `EVENT_RING_LIFE`): the stage lets one go
/// past it.
pub const RING_EVENT_LIFE: f32 = 2.0;

/// How fast a ring event's crest spreads at size 1, metres a second (M6 W5; `rings.wgsl`'s `EVENT_RING_SPEED`):
/// slower than a swimmer, so the rings a moving one leaves behind it meet in a V, its wake: about 19° each side at a
/// surface swim's 2.5 m/s, as a boat's Kelvin wedge.
pub const RING_EVENT_SPEED: f32 = 0.8;

/// Half a ring event's packet's width about its crest as it starts, metres at size 1 (M6 W5; `rings.wgsl`'s
/// `EVENT_RING_HALF_WIDTH`): with [`RING_EVENT_WIDENING`] and [`RING_EVENT_SPEED`], how far from where it started a
/// ring reaches (`RingEvent::reach`, M6 H6c).
pub const RING_EVENT_HALF_WIDTH: f32 = 0.12;
/// How much a ring event's packet widens a second, metres at size 1 (M6 W5; `rings.wgsl`'s `EVENT_RING_WIDENING`).
pub const RING_EVENT_WIDENING: f32 = 0.08;

/// A ring spreading on the water from a point (M6 W5, [`FramePacket::ring_events`](crate::FramePacket::ring_events)):
/// a swimmer's stroke, an entry, a dive, a leave, or one of the points a moving swimmer's wake leaves behind it.
/// Every drawn body's surface reads it where it lies within a metre of `at`'s height (`rings.wgsl`'s
/// `event_ring`): a packet of waves spreading at [`RING_EVENT_SPEED`] times its size and fading over
/// [`RING_EVENT_LIFE`], pale foam on its steepest crests.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct RingEvent {
    /// Where it started, on the water's surface, in the world.
    pub at: Vec3,
    /// How long ago it started, seconds on the frame's presented clock (`FramePacket::time_seconds`'s).
    pub age: f32,
    /// How fast what made it moved across the water, metres a second along world X and Z: a wake's point spreads
    /// its ring to the sides and behind, less ahead; zero for a ring alone.
    pub velocity: [f32; 2],
    /// How steep its ring rises, 0 to 1 of the events' steepest.
    pub strength: f32,
    /// Its scale, at least a share of a stroke's ring (1): its waves' length, its packet's width and its spread.
    pub size: f32,
}

impl RingEvent {
    /// Its two `vec4`s as `water.wgsl`'s `WaterRingEvent` reads them: where and how old, then how it moved, its
    /// strength and its size. A size under a tenth is read as a tenth.
    fn gpu(&self) -> [f32; 8] {
        let [vx, vz] = self.velocity;
        [self.at.x, self.at.y, self.at.z, self.age, vx, vz, self.strength.clamp(0.0, 1.0), self.size.max(0.1)]
    }

    /// How far from where it started, along the ground, its ring raises anything (M6 H6c), metres: its crest's
    /// spread and its packet's half width at its age, both by its size as the GPU reads them; past that `event_ring`
    /// is exactly 0. Its age is held to its life, past which it raises nothing.
    fn reach(&self) -> f32 {
        let age = self.age.clamp(0.0, RING_EVENT_LIFE);
        self.size.max(0.1) * (RING_EVENT_HALF_WIDTH + (RING_EVENT_SPEED + RING_EVENT_WIDENING) * age)
    }
}

/// The disc along the ground that holds every ring of `events` (M6 H6c), its centre's X and Z and its radius, metres:
/// a water pixel outside it takes no event's ring, so it reads none. A little wider than the rings reach, so a
/// rounding never leaves out a pixel one reaches; nothing reaches where there are none.
fn ring_events_reach(events: &[RingEvent]) -> [f32; 4] {
    let discs = events.iter().map(|event| (Vec2::new(event.at.x, event.at.z), event.reach()));
    let Some((low, high)) = discs.clone().fold(None, |bounds: Option<(Vec2, Vec2)>, (at, reach)| {
        let (low, high) = (at - Vec2::splat(reach), at + Vec2::splat(reach));
        Some(bounds.map_or((low, high), |(min, max)| (min.min(low), max.max(high))))
    }) else {
        return [0.0; 4];
    };
    let centre = 0.5 * (low + high);
    let radius = discs.map(|(at, reach)| at.distance(centre) + reach).fold(0.0, f32::max);
    [centre.x, centre.y, radius * (1.0 + RING_REACH_SLACK) + RING_REACH_SLACK, 0.0]
}

/// How much wider than its rings the events' disc is drawn (M6 H6c): a share of its radius, and as many metres.
const RING_REACH_SLACK: f32 = 1e-3;

/// The frame's ring events (`water.wgsl`'s `WaterRingEvents`, group 2's binding 5, a read-only storage buffer):
/// how many, then each.
#[repr(C)]
#[derive(Clone, Copy, Debug, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuRingEvents {
    /// The events' count; then the characters' mirror's plane height and gate width (M6 W11, f32 bits,
    /// [`Water::set_mirror`]; width 0 reads none); the fourth word is free.
    pub(crate) count: [u32; 4],
    /// The disc that holds every event's ring (M6 H6c, [`ring_events_reach`]): its centre's X and Z and its radius,
    /// metres; w 0. A pixel outside it reads no event.
    pub(crate) reach: [f32; 4],
    pub(crate) events: [[f32; 8]; MAX_RING_EVENTS],
}

/// A body's surface as the renderer takes it: a cooked `.swater`'s mesh and info texture
/// (`sapphire_zone::water::drawn`), read out of its archive by the caller.
#[derive(Clone, Copy, Debug)]
pub struct WaterSurface<'a> {
    /// Each vertex's position (x, y, z) and its UV across the info texture.
    pub vertices: &'a [[f32; 5]],
    /// Counter-clockwise from above.
    pub indices: &'a [u32],
    pub bounds: (Vec3, Vec3),
    pub info: WaterInfo<'a>,
}

/// A body's info texture (`sapphire_zone::water::drawn::InfoTexture`): R the water's depth (negative on land: the
/// ground's height over it), G the signed distance to its shore, B and A its flow, in metres and metres a second, `width` × `height` texels of `texel` metres from `origin` (x, z).
#[derive(Clone, Copy, Debug)]
pub struct WaterInfo<'a> {
    pub origin: [f32; 2],
    pub texel: f32,
    pub width: u32,
    pub height: u32,
    pub texels: &'a [InfoTexel],
    /// The body's fastest current, metres a second: 0 for still water, which draws no flow (M6 H3b).
    pub flow_scale: f32,
}

impl WaterInfo<'_> {
    fn placement(&self) -> Result<[f32; 4], RenderError> {
        if self.texels.len() as u64 != u64::from(self.width) * u64::from(self.height) {
            return Err(RenderError::InvalidWater("its info texture's texels don't add up"));
        }
        checked_info_placement(self.origin, self.texel, self.width, self.height)
            .ok_or(RenderError::InvalidWater("its info texture's placement isn't representable"))
    }
}

/// One fall of a river as drawn (M6 H3b; `sapphire_zone::water::river::CookedFall`): where along the river its
/// lip and foot are, in the metres its ribbon's `v` counts, and how wide the river is at each.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterFall {
    pub along: [f32; 2],
    pub width: [f32; 2],
}

/// A body's falls ([`WaterLook::falls`]): at most [`MAX_FALLS`], downstream.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterFalls {
    falls: [WaterFall; MAX_FALLS],
    count: u8,
}

impl WaterFalls {
    /// The first [`MAX_FALLS`] of `falls`.
    #[must_use]
    pub fn new(falls: &[WaterFall]) -> Self {
        let mut held = Self::default();
        for (slot, fall) in held.falls.iter_mut().zip(falls) {
            *slot = *fall;
            held.count += 1;
        }
        held
    }

    #[must_use]
    pub fn as_slice(&self) -> &[WaterFall] {
        &self.falls[..usize::from(self.count)]
    }

    /// Each fall as the shader reads it: lip and foot along, their widths.
    fn gpu(&self) -> [[f32; 4]; MAX_FALLS] {
        self.falls.map(|fall| [fall.along[0], fall.along[1], fall.width[0], fall.width[1]])
    }
}

/// A body uploaded ([`Renderer::upload_water`](crate::Renderer::upload_water)).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash)]
pub struct WaterHandle {
    slot: u32,
    generation: u32,
}

/// How a body draws, besides its surface: its material, its probe and its margin onto land.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct WaterLook {
    /// A water material's handle, or none for the renderer's own look. A material of another family draws as
    /// none would.
    pub material: Option<MaterialHandle>,
    /// Its reflection probe: its place among the zone's reflection probes, which are those shown while it
    /// draws.
    pub probe: Option<u32>,
    /// How far its drawn surface runs onto land, metres (`WaterBody::shore_margin`).
    pub shore_margin: f32,
    /// Whether it draws: a body of the zone on stage. A body of the zone a trip is bringing is uploaded
    /// unshown, and shown when the zone arrives.
    pub shown: bool,
    /// A river's falls (M6 H3b), drawn where its water runs.
    pub falls: WaterFalls,
    /// Where a river's current comes to rest along it, `[from, to]` metres (the ribbon's `v`), to meet the still
    /// water of the lake it ends in (M6 H3b, `sapphire_zone::water::river::rest_reach`): before it enters the
    /// lake, or past a fall's foam at its mouth on into it, never over the foam; `[0, 0]` for a river that ends in
    /// no lake, which runs to its end, and for one with no room to rest past its foam.
    pub rest: [f32; 2],
    /// Its surface is frozen (`sapphire_zone::water::WaterSurface::Frozen`, M6 V6): it draws as ice, through the
    /// [`ice_surfaces`](crate::ice_surfaces) pipelines with an ice material made from its water material, and never
    /// as water. A sea never freezes: on one uploaded through the grid it's ignored, and the sea draws as water.
    pub frozen: bool,
}

/// What a body draws.
#[derive(Debug)]
enum Surface {
    /// A lake's or a river's cooked mesh, and its longest edge seen from above, metres (M6 H8a: how far a square of
    /// the bank's copy can reach from the bank).
    Mesh { vertices: wgpu::Buffer, indices: wgpu::Buffer, index_count: u32, side: f32 },
    /// The sea at its height, through the grid (M6 H1b), with its coast's info texture if `coast` (M6 H2).
    Sea { height: f32, coast: bool },
}

#[derive(Debug)]
struct Body {
    generation: u32,
    order: u32,
    surface: Surface,
    /// The info texture's view: kept to make its group again when the depth it reads changes.
    info: wgpu::TextureView,
    uniforms: wgpu::Buffer,
    bounds: (Vec3, Vec3),
    look: WaterLook,
    /// The info texture's origin and size in metres.
    placement: [f32; 4],
    /// Its info texture's flow scale: 0 for still water.
    flow_scale: f32,
    info_bytes: u64,
    mesh_bytes: u64,
    /// Its group with the depth and the refraction copy it reads (M6 W4), the two used last (the scene prepass's
    /// depth alternates frame by frame under temporal AA), made again only when either changes.
    groups: [Option<(GroupViews, wgpu::BindGroup)>; 2],
    last_group: usize,
    /// A frozen body's ice material (M6 V6) and what it was made from, once the renderer made it
    /// ([`Water::stale_ice`]).
    ice: Option<(MaterialHandle, EnvironmentMaterial)>,
    /// Its group for the debug views (M6 H7), with the stand-in depth: made with the first frame one shows it.
    debug_group: Option<wgpu::BindGroup>,
}

impl Body {
    /// Whether it draws as ice (M6 V6): a frozen lake's or river's cooked mesh. A sea never freezes.
    fn iced(&self) -> bool {
        self.look.frozen && matches!(self.surface, Surface::Mesh { .. })
    }
}

/// The views a body's group binds: the depth it reads and the refraction copy (M6 W4), or their stand-ins.
type GroupViews = (wgpu::TextureView, wgpu::TextureView);

/// One pipeline's build, for a batch.
type Build<'a> = Box<dyn FnOnce() -> wgpu::RenderPipeline + Send + 'a>;

/// What the water's pipelines are built with: fixed for a renderer's life but for the fog volumes' constants
/// (M6 V2), which it takes once the renderer draws volumes.
#[derive(Clone, Debug)]
pub(crate) struct WaterBuilder {
    device: wgpu::Device,
    layout: wgpu::PipelineLayout,
    /// The refraction copy's (M6 W4), where the tier refracts: its group 2 alone, the scene's colour and the
    /// sampler.
    copy_layout: Option<wgpu::PipelineLayout>,
    /// The dive pass's (M6 H4), where the tier dives: the frame's and the view's groups, and its own of the scene
    /// prepass's depth and normals.
    dive_layout: Option<wgpu::PipelineLayout>,
    samples: u32,
    depth_format: wgpu::TextureFormat,
    builds: PipelineBuilds,
    constants: Vec<(&'static str, f64)>,
    /// The sea's grid's (M6 H1b).
    grid_constants: Vec<(&'static str, f64)>,
    /// The cooked bodies' rest surfaces' depth pipeline's layout, the view's group alone, where the renderer traces
    /// screen-space reflections (M6 W10), which start water's rays there.
    rest_layout: Option<wgpu::PipelineLayout>,
    /// The device is WARP ([`draws_no_bank`]): the surface draws `fs_water_flat` and no bank's copy, the dive
    /// `fs_water_dive_flat` (M6 H4c).
    no_bank: bool,
}

/// Whether `adapter` is WARP, Windows' software D3D12 rasterizer, whose shader compiler crashes on the bank's
/// fragment code (M6 line 49: `d3d10warp.dll` on the first frame with water, whether or not a pixel reaches the bank):
/// there the surface draws `fs_water_flat`, its own pixels without the bank, and no bank's copy, so WARP's images
/// show no wet bank. lavapipe, the other software rasterizer, draws it.
pub fn draws_no_bank(adapter: &wgpu::AdapterInfo) -> bool {
    adapter.backend == wgpu::Backend::Dx12 && adapter.device_type == wgpu::DeviceType::Cpu
}

/// What of the water's pipelines a renderer builds: the cooked bodies' pair, the sea's grid's pair (M6 H1b), or
/// both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub(crate) struct WaterParts {
    pub bodies: bool,
    pub sea: bool,
}

impl WaterParts {
    /// The parts a load's `inventory` declares.
    pub(crate) fn declared(inventory: &crate::PipelineInventory) -> Self {
        Self { bodies: inventory.water, sea: inventory.ocean }
    }

    fn any(self) -> bool {
        self.bodies || self.sea
    }
}

/// A surface's and an underside's pipelines, built together; the cooked bodies' with their rest surfaces' depth
/// pipeline where the renderer traces screen-space reflections (M6 W10).
#[derive(Clone, Debug)]
struct Sides {
    surface: wgpu::RenderPipeline,
    underside: wgpu::RenderPipeline,
    rest: Option<wgpu::RenderPipeline>,
}

/// The water's pipelines: each pair once something asked for it, and with them, where the tier refracts, the
/// refraction copy's (M6 W4), and where it dives, the dive pass's (M6 H4).
#[derive(Clone, Debug, Default)]
pub(crate) struct WaterPipelines {
    /// The constants the pairs were built with, the builder's then: what [`Water::adopt`] takes a warm-up's by.
    constants: Vec<(&'static str, f64)>,
    bodies: Option<Sides>,
    sea: Option<Sides>,
    copy: Option<wgpu::RenderPipeline>,
    dive: Option<wgpu::RenderPipeline>,
}

impl WaterPipelines {
    /// Each pair `parts` lists, from one module, in one batch, and the refraction copy's and the dive's with them
    /// where the builder refracts and dives. Shared passes belong to the first pair built
    /// with this builder and shader source. Adding the second pair keeps them.
    fn build(
        builder: &WaterBuilder,
        sources: &ShaderSources,
        on: BuildOn,
        parts: WaterParts,
        shared: bool,
    ) -> Self {
        let module = shaders::module(&builder.device, Program::Water, sources);
        let module = &module;
        let wanted = [(false, parts.bodies), (true, parts.sea)];
        let copy = builder.copy_layout.as_ref().filter(|_| shared);
        let dive = builder.dive_layout.as_ref().filter(|_| shared);
        // The cooked bodies' rest depth (M6 W10) after their pair, where the renderer traces; then the copy (M6 W4)
        // and the dive (M6 H4).
        let rest = builder.rest_layout.is_some();
        let builds: Vec<_> = wanted
            .iter()
            .filter(|&&(_, wanted)| wanted)
            .flat_map(|&(sea, _)| [(sea, Some(false)), (sea, Some(true)), (sea, None)])
            .filter(|&(sea, side)| side.is_some() || (rest && !sea))
            .map(|(sea, side)| {
                Box::new(move || match side {
                    Some(underside) => builder.pipeline(module, sea, underside),
                    None => builder.rest_pipeline(module),
                }) as Build<'_>
            })
            .chain(copy.map(|layout| Box::new(move || builder.copy_pipeline(module, layout)) as Build<'_>))
            .chain(dive.map(|layout| Box::new(move || builder.dive_pipeline(module, layout)) as Build<'_>))
            .collect();
        let mut built = on.run(builds).into_iter();
        let mut pair = |wanted: bool, sea: bool| {
            wanted.then(|| Sides {
                surface: built.next().expect("a surface built"),
                underside: built.next().expect("an underside built"),
                rest: (rest && !sea).then(|| built.next().expect("a rest depth built")),
            })
        };
        let bodies = pair(parts.bodies, false);
        let sea = pair(parts.sea, true);
        let copy = copy.map(|_| built.next().expect("the copy built"));
        let dive = dive.map(|_| built.next().expect("the dive built"));
        Self { constants: builder.constants.clone(), bodies, sea, copy, dive }
    }

    /// The pairs it holds.
    fn parts(&self) -> WaterParts {
        WaterParts { bodies: self.bodies.is_some(), sea: self.sea.is_some() }
    }

    /// Pipelines it holds: two a pair, the cooked bodies' rest depth where the renderer traces (M6 W10), the
    /// refraction copy's and the dive's (M6 H4).
    pub(crate) fn count(&self) -> u32 {
        [&self.bodies, &self.sea]
            .into_iter()
            .flatten()
            .map(|sides| 2 + u32::from(sides.rest.is_some()))
            .sum::<u32>()
            + u32::from(self.copy.is_some())
            + u32::from(self.dive.is_some())
    }

    /// `parts` as a [`WaterParts`] missing from these.
    fn missing(&self, parts: WaterParts) -> WaterParts {
        WaterParts { bodies: parts.bodies && self.bodies.is_none(), sea: parts.sea && self.sea.is_none() }
    }

    /// Takes each pair of `built` these lack, and its copy's and dive's.
    fn fill(&mut self, built: Self) {
        self.constants = built.constants;
        if self.bodies.is_none() {
            self.bodies = built.bodies;
        }
        if self.sea.is_none() {
            self.sea = built.sea;
        }
        if self.copy.is_none() {
            self.copy = built.copy;
        }
        if self.dive.is_none() {
            self.dive = built.dive;
        }
    }
}

/// Premultiplied over what's there, keeping scene colour's alpha (the character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};

/// The dive pass's (M6 H4): what's drawn multiplied by one more than the source, scene colour's alpha (the
/// character mask) left as it is.
const DIVE_BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Dst,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent::REPLACE,
};

impl WaterBuilder {
    /// Whether its constants hold `fog_volumes` (M6 V2): every one, as the fogged pipelines take them.
    fn takes(&self, fog_volumes: &[(&'static str, f64)]) -> bool {
        fog_volumes.iter().all(|constant| self.constants.contains(constant))
    }

    /// Itself casting the storm deck's shadow (M6 V12, `CLOUD_SHADOWS` on in the receivers' constants), if it
    /// holds them and doesn't yet: `None` otherwise.
    fn with_clouds(&self) -> Option<Self> {
        let clouds = crate::shadows::override_constant::CLOUDS;
        if !self.constants.contains(&(clouds, 0.0)) {
            return None;
        }
        let mut builder = self.clone();
        for constants in [&mut builder.constants, &mut builder.grid_constants] {
            for (name, value) in constants.iter_mut() {
                if *name == clouds {
                    *value = 1.0;
                }
            }
        }
        Some(builder)
    }

    /// The builder a load expects: with `fog_volumes` where given and it lacks them, casting the deck's shadow
    /// where `clouds` and it can; `None` if that's itself.
    fn expecting(&self, fog_volumes: Option<&[(&'static str, f64)]>, clouds: bool) -> Option<Self> {
        let fogged = fog_volumes
            .filter(|constants| !self.takes(constants))
            .map(|constants| self.with_fog_volumes(constants));
        let base = fogged.as_ref().unwrap_or(self);
        match clouds.then(|| base.with_clouds()).flatten() {
            Some(clouded) => Some(clouded),
            None => fogged,
        }
    }

    /// Itself with `fog_volumes` in its constants, the bodies' and the sea's grid's (M6 H1b), in place of any they
    /// held.
    fn with_fog_volumes(&self, fog_volumes: &[(&'static str, f64)]) -> Self {
        let mut builder = self.clone();
        use crate::fog::override_constant as fog;
        let names = [fog::VOLUMES, fog::VOLUME_FALLOFF, fog::UNDER_WATER];
        for constants in [&mut builder.constants, &mut builder.grid_constants] {
            constants.retain(|(name, _)| !names.contains(name));
            constants.extend_from_slice(fog_volumes);
        }
        builder
    }

    /// The refraction copy's pipeline (M6 W4): a triangle over the half-sized target, each pixel the mean of the
    /// scene's four under it by one filtered read.
    fn copy_pipeline(
        &self,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        self.builds.render(
            &self.device,
            PipelineFamily::Water,
            &wgpu::RenderPipelineDescriptor {
                label: Some("water refraction copy"),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_refraction_copy"),
                    compilation_options: Default::default(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: None,
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_refraction_copy"),
                    compilation_options: Default::default(),
                    targets: &[Some(wgpu::ColorTargetState {
                        format: REFRACTION_FORMAT,
                        blend: None,
                        write_mask: wgpu::ColorWrites::ALL,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }

    /// The dive's pipeline (M6 H4): a triangle over the scene's colour, multiplying it, with the surface's
    /// constants, its receivers' shadows among them. Its depth state is in the main depth's format, never written
    /// (M6 H4b), so it draws last in the main pass, in whichever render pass is current, or under MSAA in its own
    /// pass over the scene prepass's depth held read-only. Its triangle lies on the far plane, reverse-Z's 0, and is
    /// tested `Less` (M6 H4c): a pixel nothing covers, the sky's or the open water's, is rejected before it shades,
    /// which the shader weighs out anyway (it lights only where the prepass's depth is over 0). The main pass's own
    /// depth holds whatever the prepass's does, both drawing the scene's opaque surfaces, and adds only the water's
    /// own, whose pixels the prepass leaves at 0 and the shader weighs out too: so either depth gives the same
    /// picture. WARP draws `fs_water_dive_flat` ([`draws_no_bank`]): every read whatever the pixel shows.
    fn dive_pipeline(
        &self,
        module: &wgpu::ShaderModule,
        layout: &wgpu::PipelineLayout,
    ) -> wgpu::RenderPipeline {
        let compilation_options =
            wgpu::PipelineCompilationOptions { constants: &self.constants, ..Default::default() };
        self.builds.render(
            &self.device,
            PipelineFamily::Water,
            &wgpu::RenderPipelineDescriptor {
                label: Some(DIVE_PASS),
                layout: Some(layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_water_dive"),
                    compilation_options: compilation_options.clone(),
                    buffers: &[],
                },
                primitive: wgpu::PrimitiveState::default(),
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: self.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::Less),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(if self.no_bank { "fs_water_dive_flat" } else { "fs_water_dive" }),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_COLOR_FORMAT,
                        blend: Some(DIVE_BLEND),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }

    fn vertex_layout(sea: bool) -> wgpu::VertexBufferLayout<'static> {
        const MESH: [wgpu::VertexAttribute; 2] = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        const RING: [wgpu::VertexAttribute; 1] = wgpu::vertex_attr_array![0 => Float32x4];
        if sea {
            wgpu::VertexBufferLayout {
                array_stride: RING_BYTES,
                step_mode: wgpu::VertexStepMode::Instance,
                attributes: &RING,
            }
        } else {
            wgpu::VertexBufferLayout {
                array_stride: VERTEX_BYTES,
                step_mode: wgpu::VertexStepMode::Vertex,
                attributes: &MESH,
            }
        }
    }

    /// A water pipeline of the main pass: its samples and depth, testing and never writing it; the surface
    /// culling faces that look down (the mesh's triangles face up, counter-clockwise from above, as the grid's
    /// do), the underside those that look up; the colour alone written. The sea's (M6 H1b) stands the grid's
    /// vertices from their index and a ring's instance.
    fn pipeline(&self, module: &wgpu::ShaderModule, sea: bool, underside: bool) -> wgpu::RenderPipeline {
        let constants = if sea { &self.grid_constants } else { &self.constants };
        let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
        let label = match (sea, underside) {
            (false, false) => "water surface",
            (false, true) => "water underside",
            (true, false) => "water sea surface",
            (true, true) => "water sea underside",
        };
        self.builds.render(
            &self.device,
            PipelineFamily::Water,
            &wgpu::RenderPipelineDescriptor {
                label: Some(label),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(if sea { "vs_ocean" } else { "vs_water" }),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(Self::vertex_layout(sea))],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(if underside { wgpu::Face::Front } else { wgpu::Face::Back }),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: self.depth_format,
                    depth_write_enabled: Some(false),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState { count: self.samples, ..Default::default() },
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some(match (underside, self.no_bank) {
                        (true, _) => "fs_water_underside",
                        (false, false) => "fs_water",
                        (false, true) => "fs_water_flat",
                    }),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: SCENE_COLOR_FORMAT,
                        blend: Some(BLEND),
                        write_mask: wgpu::ColorWrites::COLOR,
                    })],
                }),
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }

    /// The cooked bodies' rest surfaces' depth (M6 W10, `vs_water_rest`): their meshes as cooked, unmoved by the
    /// waves, seen from above, into a depth of their own that screen-space reflections' march starts water's rays
    /// on. No fragment stage: depth alone, the nearest kept.
    fn rest_pipeline(&self, module: &wgpu::ShaderModule) -> wgpu::RenderPipeline {
        let attributes = wgpu::vertex_attr_array![0 => Float32x3, 1 => Float32x2];
        self.builds.render(
            &self.device,
            PipelineFamily::Water,
            &wgpu::RenderPipelineDescriptor {
                label: Some(REST_PASS),
                layout: self.rest_layout.as_ref(),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some("vs_water_rest"),
                    compilation_options: wgpu::PipelineCompilationOptions {
                        constants: &self.constants,
                        ..Default::default()
                    },
                    buffers: &[Some(wgpu::VertexBufferLayout {
                        array_stride: VERTEX_BYTES,
                        step_mode: wgpu::VertexStepMode::Vertex,
                        attributes: &attributes,
                    })],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: REST_DEPTH_FORMAT,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::Greater),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: None,
                multiview_mask: None,
                cache: self.builds.cache(),
            },
        )
    }
}

/// The dive pass's name in the frame graph and its timings (M6 H4).
pub const DIVE_PASS: &str = "water dive";

/// Where the dive pass's group binds the scene prepass's depth, as the surface's does, and its normals.
pub(crate) const DIVE_BINDINGS: [u32; 2] = [2, 6];

/// The sun's height, its direction's y, over which the caustics come in (M6 H4): none from a sun on the horizon.
const CAUSTIC_SUN: [f32; 2] = [0.05, 0.35];

/// How much of `packet`'s sunlight gathers into caustics (M6 H4), 0 to 1, which both passes take (`frame.time.y`)
/// and a frame at 0 draws no dive pass for: by day, from the sun's own height and not the key light's, which turns to
/// the moon before the night is whole; less by the storm's share ([`storm_share`]), so a full storm's dark sky makes
/// none; and none from a key that gives no light.
pub(crate) fn sun_gathers(packet: &crate::FramePacket) -> f32 {
    let height = -packet.celestial.sun.direction.normalize_or(Vec3::Y).y;
    let t = ((height - CAUSTIC_SUN[0]) / (CAUSTIC_SUN[1] - CAUSTIC_SUN[0])).clamp(0.0, 1.0);
    let day = (1.0 - packet.day_night).clamp(0.0, 1.0) * (1.0 - storm_share(packet.sea));
    let gathers = day * t * t * (3.0 - 2.0 * t);
    // A packet that holds a NaN gathers nothing.
    if gathers > 0.0 && packet.sun.intensity * packet.sun.color.max_element() > 0.0 { gathers } else { 0.0 }
}

/// Where the caustics' pattern stands at a frame's time (M6 H4), WGSL's `FrameUniforms::caustics`
/// (`water_caustics.wgsl`): what each of the frame's pixels would work out alike.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct CausticFrame {
    /// The phases of the bends in the lattices, radians.
    waves: [f32; 4],
    /// The five lattices' drifts, cells, two a lattice, each within a cell.
    drifts: [f32; 10],
    /// How far along X and Z the sunlight in the water leans for each metre it goes down.
    lean: [f32; 2],
}

impl CausticFrame {
    /// The whole turns an hour, the shaders' clock's period, that each phase and drift takes, so none jumps as the
    /// clock wraps.
    const WAVES: [f64; 4] = [630.0, 516.0, 401.0, 458.0];
    const DRIFTS: [f64; 10] = [360.0, 144.0, -288.0, 252.0, 180.0, -360.0, -288.0, -115.0, 230.0, -202.0];
    /// Water's index of refraction, `water.wgsl`'s `WATER_IOR`.
    const IOR: f32 = 1.33;

    /// At `seconds` on the world's clock, `toward_sun` the unit vector to the key light.
    pub(crate) fn new(seconds: f64, toward_sun: Vec3) -> Self {
        let hours = seconds / sapphire_assets::material::SHADER_TIME_PERIOD;
        let turn = |turns: f64| {
            let at = (turns * hours).fract();
            if at.is_finite() { at } else { 0.0 }
        };
        let bent = Vec2::new(toward_sun.x, toward_sun.z) / Self::IOR;
        Self {
            waves: Self::WAVES.map(|turns| (turn(turns) * std::f64::consts::TAU) as f32),
            drifts: Self::DRIFTS.map(|turns| turn(turns) as f32),
            lean: (bent / (1.0 - bent.length_squared()).max(0.25).sqrt()).to_array(),
        }
    }
}

/// The rest depth's pass's name in the frame graph and its timings (M6 W10).
pub const REST_PASS: &str = "water rest depth";

/// The rest depth's format (M6 W10): reverse-Z as the scene's, cleared to 0, the far plane.
pub(crate) const REST_DEPTH_FORMAT: wgpu::TextureFormat = wgpu::TextureFormat::Depth32Float;

impl WaterBuilder {
    /// The debug views' surface pipeline (M6 H7): the surface's vertex stage and `fs_water_debug`, single-sampled
    /// into the replay's values ([`VALUES_FORMAT`]) and its depth and stencil in `depth_format`, testing depth as
    /// the surface does and writing it, so the nearest body's values are kept and the view's pass shades its edges.
    fn debug_pipeline(
        &self,
        module: &wgpu::ShaderModule,
        depth_format: wgpu::TextureFormat,
        sea: bool,
    ) -> wgpu::RenderPipeline {
        let constants = if sea { &self.grid_constants } else { &self.constants };
        let compilation_options = wgpu::PipelineCompilationOptions { constants, ..Default::default() };
        self.builds.render(
            &self.device,
            PipelineFamily::Debug,
            &wgpu::RenderPipelineDescriptor {
                label: Some(if sea { "sea debug view" } else { "water debug view" }),
                layout: Some(&self.layout),
                vertex: wgpu::VertexState {
                    module,
                    entry_point: Some(if sea { "vs_ocean" } else { "vs_water" }),
                    compilation_options: compilation_options.clone(),
                    buffers: &[Some(Self::vertex_layout(sea))],
                },
                primitive: wgpu::PrimitiveState {
                    front_face: wgpu::FrontFace::Ccw,
                    cull_mode: Some(wgpu::Face::Back),
                    ..Default::default()
                },
                depth_stencil: Some(wgpu::DepthStencilState {
                    format: depth_format,
                    depth_write_enabled: Some(true),
                    depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
                    stencil: Default::default(),
                    bias: Default::default(),
                }),
                multisample: wgpu::MultisampleState::default(),
                fragment: Some(wgpu::FragmentState {
                    module,
                    entry_point: Some("fs_water_debug"),
                    compilation_options,
                    targets: &[Some(wgpu::ColorTargetState {
                        format: VALUES_FORMAT,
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

/// What the water's owner is made with, from the renderer's settings.
pub(crate) struct WaterMaker<'a> {
    pub device: &'a wgpu::Device,
    pub frame_layout: &'a wgpu::BindGroupLayout,
    pub view_layout: &'a wgpu::BindGroupLayout,
    pub material_layout: &'a wgpu::BindGroupLayout,
    pub samples: u32,
    pub depth_format: wgpu::TextureFormat,
    pub builds: &'a PipelineBuilds,
    pub settings: WaterSettings,
    /// The renderer runs the scene prepass every frame (temporal AA's), whose depth the water may read.
    pub prepass: bool,
    /// The receivers' shadow constants, as every world surface takes them.
    pub shadows: Option<crate::shadows::ReceiverConstants>,
    /// The renderer traces screen-space reflections (M6 W10): the surface reads the trace, and the cooked bodies
    /// draw their rest surfaces' depth for the march.
    pub traces: bool,
    /// The renderer mirrors the characters in water (M6 W11, the `planar_reflection` module): the surface reads the
    /// mirrored picture where the desktops read the trace.
    pub mirrors: bool,
}

/// The water: its bodies, its pipelines once built, and the frame's draws.
#[derive(Debug)]
pub(crate) struct Water {
    builder: WaterBuilder,
    group_layout: wgpu::BindGroupLayout,
    sampler: wgpu::Sampler,
    /// A 1×1 depth the bodies' groups bind where they read no scene depth.
    stand_in: wgpu::TextureView,
    /// A 1×1 colour they bind where no refraction copy is taken (M6 W4).
    colour_stand_in: wgpu::TextureView,
    reads_depth: bool,
    /// The refraction copy (M6 W4), where the tier refracts: its group's layout, a 1×1 colour the bodies' groups bind
    /// where no copy is taken, and its group with the scene's colour it reads, the two used last.
    refraction: Option<Refraction>,
    /// The dive pass's group's layout (M6 H4), where the tier dives: the scene prepass's depth and normals.
    dive: Option<wgpu::BindGroupLayout>,
    pipelines: WaterPipelines,
    bodies: Vec<Option<Body>>,
    generations: Vec<u32>,
    /// The renderer's own look, uploaded with the first body.
    default_material: Option<MaterialHandle>,
    /// This frame's draws: a body's slot, and whether its surface and its underside draw.
    drawn: Vec<Drawn>,
    /// The sea's grid (M6 H1b): made with the first sea.
    grid: Option<Grid>,
    /// The tier's grid.
    ocean: OceanSettings,
    /// This frame's rings, where a sea draws.
    rings: Rings,
    /// This frame's frozen bodies drawn as ice (M6 V6): a body's slot and its ice material.
    iced: Vec<(u32, MaterialHandle)>,
    /// Whether frozen bodies draw as ice this frame: the tier draws ice and its pipelines are built.
    ice: bool,
    ice_stats: IceSurfaceStats,
    /// The sea's share this frame (M6 H1a), 0 calm to 1 a storm's, which scales every body's waves.
    sea: f32,
    /// Every body draws as still water ([`Self::set_still`]).
    still: bool,
    /// The Gerstner waves a body sums on this tier ([`WaterSettings::waves`]).
    wave_limit: usize,
    /// The rain's ring layers the water walks this frame ([`Self::set_rain`], M6 H6).
    rain_rings: u32,
    /// The tier's most ([`WaterSettings::rain_rings`]).
    settings: WaterSettings,
    /// The frame's ring events at points (M6 W5): the buffer every body's group binds, what goes into it next, and
    /// how many it held when last written.
    ring_buffer: wgpu::Buffer,
    ring_events: GpuRingEvents,
    ring_events_dropped: u32,
    ring_events_written: u32,
    /// The debug views' mesh and sea pipelines. Each builds with its first view
    /// and expires with the main pipelines whose sources and builder it shares.
    debug: DebugPipelines,
    stats: WaterStats,
}

/// What refraction keeps (M6 W4): the copy's group layout, and its groups for the scene's colour, the two used last.
#[derive(Debug)]
struct Refraction {
    group_layout: wgpu::BindGroupLayout,
    groups: [Option<(wgpu::TextureView, wgpu::BindGroup)>; 2],
    last_group: usize,
}

/// The sea's grid on the GPU (M6 H1b): its indices and the frame's rings' records.
#[derive(Clone, Debug)]
struct Grid {
    indices: wgpu::Buffer,
    ranges: GridIndices,
    rings: wgpu::Buffer,
    bytes: u64,
}

/// A water body's group 2 entries (its uniforms, the info texture, the scene's depth, the refraction copy's sampler
/// and colour, and the frame's ring events at points, M6 W5): what its layout binds, and what the pipelines' test
/// of the binding slots each family leaves free counts.
pub(crate) fn group_entries() -> [wgpu::BindGroupLayoutEntry; 6] {
    let entry = |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
    use wgpu::ShaderStages as S;
    let colour_texture = wgpu::BindingType::Texture {
        sample_type: wgpu::TextureSampleType::Float { filterable: true },
        view_dimension: wgpu::TextureViewDimension::D2,
        multisampled: false,
    };
    [
        entry(
            0,
            S::VERTEX_FRAGMENT,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size_of::<GpuWaterBody>() as u64),
            },
        ),
        // The info texture: the sea's grid reads its coast's in the vertex stage too (M6 H2).
        entry(
            1,
            S::VERTEX_FRAGMENT,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Float { filterable: true },
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
        entry(
            2,
            S::FRAGMENT,
            wgpu::BindingType::Texture {
                sample_type: wgpu::TextureSampleType::Depth,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            },
        ),
        entry(3, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
        entry(4, S::FRAGMENT, colour_texture),
        // The frame's ring events at points (M6 W5).
        entry(
            5,
            S::FRAGMENT,
            wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Storage { read_only: true },
                has_dynamic_offset: false,
                min_binding_size: NonZeroU64::new(size_of::<GpuRingEvents>() as u64),
            },
        ),
    ]
}

impl Water {
    pub(crate) fn new(maker: WaterMaker<'_>) -> Self {
        let device = maker.device;
        // The copy is of the resolved scene, which the water's pass draws into straight only with one sample.
        let settings =
            WaterSettings { refraction: maker.settings.refraction && maker.samples == 1, ..maker.settings };
        let dives = settings.dives(maker.prepass);
        let entry =
            |binding, visibility, ty| wgpu::BindGroupLayoutEntry { binding, visibility, ty, count: None };
        use wgpu::ShaderStages as S;
        let colour_texture = wgpu::BindingType::Texture {
            sample_type: wgpu::TextureSampleType::Float { filterable: true },
            view_dimension: wgpu::TextureViewDimension::D2,
            multisampled: false,
        };
        let group_entries = group_entries();
        let group_layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some("water body"),
            entries: &group_entries,
        });
        let layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some("water"),
            bind_group_layouts: &[
                Some(maker.frame_layout),
                Some(maker.view_layout),
                Some(&group_layout),
                Some(maker.material_layout),
            ],
            immediate_size: 0,
        });
        let reads_depth = settings.scene_depth && maker.prepass;
        // The copy reads the scene's colour through the same group's sampler and colour binding (`water.wgsl`'s
        // `water_info_sampler`, `water_refraction`), in a layout of its own: groups 0 and 1 left empty.
        let refraction = settings.refracts(maker.prepass).then(|| Refraction {
            group_layout: device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("water refraction copy"),
                entries: &[
                    entry(3, S::FRAGMENT, wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering)),
                    entry(4, S::FRAGMENT, colour_texture),
                ],
            }),
            groups: [None, None],
            last_group: 0,
        });
        let copy_layout = refraction.as_ref().map(|refraction| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("water refraction copy"),
                bind_group_layouts: &[None, None, Some(&refraction.group_layout)],
                immediate_size: 0,
            })
        });
        // The dive's group (M6 H4): the scene prepass's depth where the surface binds it, and its normals.
        let dive = dives.then(|| {
            let texture = |sample_type| wgpu::BindingType::Texture {
                sample_type,
                view_dimension: wgpu::TextureViewDimension::D2,
                multisampled: false,
            };
            let normals = texture(wgpu::TextureSampleType::Float { filterable: false });
            device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some(DIVE_PASS),
                entries: &[
                    entry(DIVE_BINDINGS[0], S::FRAGMENT, texture(wgpu::TextureSampleType::Depth)),
                    entry(DIVE_BINDINGS[1], S::FRAGMENT, normals),
                ],
            })
        });
        let dive_layout = dive.as_ref().map(|group| {
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(DIVE_PASS),
                bind_group_layouts: &[Some(maker.frame_layout), Some(maker.view_layout), Some(group)],
                immediate_size: 0,
            })
        });
        let mut constants = settings.constants(maker.prepass).to_vec();
        constants.extend(maker.shadows.iter().flatten().copied());
        let mut grid_constants = settings.grid_constants(maker.prepass).to_vec();
        grid_constants.extend(maker.shadows.iter().flatten().copied());
        // Screen-space reflections (M6 W10): the surface reads the trace, from the rest depth's pipeline's layout.
        // The characters mirrored in water (M6 W11): the surface reads the mirror, on a renderer that doesn't trace.
        if maker.mirrors {
            let read = (crate::planar_reflection::override_constant::READ, 1.0);
            constants.push(read);
            grid_constants.push(read);
        }
        let rest_layout = maker.traces.then(|| {
            let read = (crate::screen_reflections::override_constant::READ, 1.0);
            constants.push(read);
            grid_constants.push(read);
            device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some(REST_PASS),
                bind_group_layouts: &[None, Some(maker.view_layout)],
                immediate_size: 0,
            })
        });
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor {
            label: Some("water info"),
            mag_filter: wgpu::FilterMode::Linear,
            min_filter: wgpu::FilterMode::Linear,
            ..Default::default()
        });
        let stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("water depth stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::Depth32Float,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let colour_stand_in = device
            .create_texture(&wgpu::TextureDescriptor {
                label: Some("water refraction stand-in"),
                size: wgpu::Extent3d { width: 1, height: 1, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: REFRACTION_FORMAT,
                usage: wgpu::TextureUsages::TEXTURE_BINDING,
                view_formats: &[],
            })
            .create_view(&Default::default());
        let ring_buffer = buffer::filled(
            device,
            Some("water ring events"),
            bytemuck::bytes_of(&GpuRingEvents::zeroed()),
            wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_DST,
        );
        Self {
            builder: WaterBuilder {
                device: device.clone(),
                layout,
                copy_layout,
                dive_layout,
                samples: maker.samples,
                depth_format: maker.depth_format,
                builds: maker.builds.clone(),
                constants,
                grid_constants,
                rest_layout,
                no_bank: draws_no_bank(&device.adapter_info()),
            },
            group_layout,
            sampler,
            stand_in,
            colour_stand_in,
            reads_depth,
            refraction,
            dive,
            pipelines: WaterPipelines::default(),
            bodies: Vec::new(),
            generations: Vec::new(),
            default_material: None,
            drawn: Vec::new(),
            grid: None,
            ocean: settings.ocean,
            rings: Rings::default(),
            iced: Vec::new(),
            ice: false,
            ice_stats: IceSurfaceStats::default(),
            sea: 0.0,
            still: false,
            wave_limit: settings.wave_count(),
            rain_rings: 0,
            settings,
            ring_buffer,
            ring_events: GpuRingEvents::zeroed(),
            ring_events_dropped: 0,
            ring_events_written: 0,
            debug: DebugPipelines::default(),
            stats: WaterStats::default(),
        }
    }

    /// Sets the sea's share the next prepared frame scales every body's waves by ([`FramePacket::sea`]).
    ///
    /// [`FramePacket::sea`]: crate::FramePacket::sea
    pub(crate) fn set_sea(&mut self, share: f32) {
        self.sea = share;
    }

    /// Sets the ring layers the rain's rings walk on the next prepared frame's puddles (the frame's `rain.x`, M6 H6),
    /// which the water walks the tier's of at most.
    pub(crate) fn set_rain(&mut self, layers: u32) {
        self.rain_rings = self.settings.ring_layers(layers);
    }

    /// Takes the next prepared frame's ring events at points (M6 W5, [`FramePacket::ring_events`]), those that
    /// show most first: the tier's most of them, the rest counted dropped.
    ///
    /// [`FramePacket::ring_events`]: crate::FramePacket::ring_events
    pub(crate) fn set_ring_events(&mut self, events: &[RingEvent]) {
        let kept = events.len().min(self.settings.ring_event_count());
        for (slot, event) in self.ring_events.events.iter_mut().zip(&events[..kept]) {
            *slot = event.gpu();
        }
        self.ring_events.count[0] = kept as u32;
        self.ring_events.reach = ring_events_reach(&events[..kept]);
        self.ring_events_dropped = (events.len() - kept) as u32;
    }

    /// Gates the characters' mirror (M6 W11) to water on the plane at `plane`'s height, or to none: the plane's
    /// height and [`ON_PLANE`](crate::planar_reflection::ON_PLANE) ride the ring-events header's second and third
    /// words (words 1 and 2; 0 wide reads none; word 3 is free), written when they change. The water compares its
    /// rest height, before the waves, against them.
    pub(crate) fn set_mirror(&mut self, queue: &wgpu::Queue, plane: Option<f32>) {
        let gate = match plane {
            Some(height) => [height.to_bits(), crate::planar_reflection::ON_PLANE.to_bits()],
            None => [0, 0],
        };
        if self.ring_events.count[1..3] != gate {
            self.ring_events.count[1..3].copy_from_slice(&gate);
            queue.write_buffer(&self.ring_buffer, size_of::<u32>() as u64, bytemuck::cast_slice(&gate));
        }
    }

    /// Draws every body as still water from the next prepared frame, or a river running again
    /// ([`FramePacket::still_water`], M6 H3b).
    ///
    /// [`FramePacket::still_water`]: crate::FramePacket::still_water
    pub(crate) fn set_still(&mut self, still: bool) {
        self.still = still;
    }

    /// Whether its groups bind the scene prepass's depth.
    pub(crate) fn reads_depth(&self) -> bool {
        self.reads_depth
    }

    /// Whether this frame takes a refraction copy (M6 W4): the tier refracts, the copy's pipeline is built and a
    /// body's surface draws.
    pub(crate) fn refracts(&self) -> bool {
        self.refraction.is_some()
            && self.pipelines.copy.is_some()
            && self.drawn.iter().any(|drawn| drawn.surface)
    }

    /// The refraction copy's draw for a frame whose scene's colour is `scene`, its group made for it where it's
    /// new (M6 W4): `None` where the frame takes no copy.
    pub(crate) fn refraction_copy(&mut self, scene: &wgpu::TextureView) -> Option<RefractionCopy> {
        if !self.refracts() {
            return None;
        }
        let refraction = self.refraction.as_mut()?;
        let pipeline = self.pipelines.copy.clone()?;
        let hit = [refraction.last_group, 1 - refraction.last_group]
            .into_iter()
            .find(|&index| refraction.groups[index].as_ref().is_some_and(|(view, _)| view == scene));
        let index = hit.unwrap_or(1 - refraction.last_group);
        if hit.is_none() {
            let group = self.builder.device.create_bind_group(&wgpu::BindGroupDescriptor {
                label: Some("water refraction copy"),
                layout: &refraction.group_layout,
                entries: &[
                    wgpu::BindGroupEntry {
                        binding: 3,
                        resource: wgpu::BindingResource::Sampler(&self.sampler),
                    },
                    wgpu::BindGroupEntry { binding: 4, resource: wgpu::BindingResource::TextureView(scene) },
                ],
            });
            refraction.groups[index] = Some((scene.clone(), group));
        }
        refraction.last_group = index;
        let (_, group) = refraction.groups[index].as_ref()?;
        Some(RefractionCopy { pipeline, group: group.clone() })
    }

    /// Whether the tier dives (M6 H4): it draws the caustics and bends the picture while the camera is under water.
    pub(crate) fn has_dive(&self) -> bool {
        self.dive.is_some()
    }

    /// Takes the dive pass this frame (M6 H4) where `lit`, the camera under water by day and not under ice (M6 Z3),
    /// the tier dives and its pipeline is built; after [`Self::prepare`].
    pub(crate) fn set_dive(&mut self, lit: bool) {
        self.stats.dive_passes = u32::from(lit && self.pipelines.dive.is_some());
    }

    /// The frame's dive pass's draw (M6 H4): `None` on a frame that takes none ([`Self::set_dive`]).
    pub(crate) fn dive_draw(&self) -> Option<DiveDraw> {
        let pipeline = self.pipelines.dive.clone().filter(|_| self.stats.dive_passes > 0)?;
        Some(DiveDraw { pipeline, layout: self.dive.clone()? })
    }

    /// Builds the pairs `parts` lists, unless they're built.
    pub(crate) fn build(&mut self, sources: &ShaderSources, on: BuildOn, parts: WaterParts) {
        let missing = self.pipelines.missing(parts);
        if missing.any() {
            let shared = !self.held().any();
            self.pipelines.fill(WaterPipelines::build(&self.builder, sources, on, missing, shared));
            self.stats.pipelines = self.pipelines.count();
        }
    }

    /// The pairs it holds.
    pub(crate) fn held(&self) -> WaterParts {
        self.pipelines.parts()
    }

    /// A warm-up's step: what [`Self::build`] would build of `parts`, off the frame; and with `fog_volumes`, a
    /// load's fog volumes' constants (M6 V2), every pair it holds or `parts` lists built with them, whether or not
    /// they're built without. `None` when they're built as asked, or nothing is asked for.
    pub(crate) fn warm(
        &self,
        parts: WaterParts,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        clouds: bool,
        on: BuildOn,
    ) -> Option<Step<WaterPipelines>> {
        let (builder, wanted, shared) = match self.builder.expecting(fog_volumes.as_deref(), clouds) {
            Some(builder) => {
                let held = self.pipelines.parts();
                let wanted = WaterParts { bodies: held.bodies || parts.bodies, sea: held.sea || parts.sea };
                (builder, wanted, true)
            }
            None => (self.builder.clone(), self.pipelines.missing(parts), !self.held().any()),
        };
        if !wanted.any() {
            return None;
        }
        Some(Box::new(move |sources, _| WaterPipelines::build(&builder, sources, on, wanted, shared)))
    }

    /// Takes what a warm-up built, where a body didn't build its own meanwhile; or, with `fog_volumes` its load's
    /// ([`Self::warm`]) and the builder without them, in place of its own, taking the constants. Then a pair it
    /// holds that the warm-up didn't build, one an upload the load didn't declare built without them meanwhile, is
    /// built again with them where `on` says, as the sky builds the variants its warm-up lacks: the builder takes
    /// them from now on, so [`Self::set_fog_volumes`] would never build it again and it would draw unfogged.
    pub(crate) fn adopt(
        &mut self,
        built: WaterPipelines,
        fog_volumes: Option<Vec<(&'static str, f64)>>,
        clouds: bool,
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        let expecting = self.builder.expecting(fog_volumes.as_deref(), clouds);
        // One built with other constants than these then take: the first frame with volumes, under water or with a
        // deck came while it built, undeclared. Its pairs would draw without them for good, so they're let go, and
        // what they were for is built here, by the load's own prewarm (M6 Z1c).
        let built = match built.constants == expecting.as_ref().unwrap_or(&self.builder).constants {
            true => built,
            false => WaterPipelines::default(),
        };
        match expecting {
            Some(builder) => {
                self.builder = builder;
                let held = self.pipelines.parts();
                let lacking = WaterParts {
                    bodies: held.bodies && built.bodies.is_none(),
                    sea: held.sea && built.sea.is_none(),
                };
                self.pipelines = built;
                if lacking.any() {
                    self.build(sources, on, lacking);
                }
            }
            None if built.parts().any() => self.pipelines.fill(built),
            None => {}
        }
        self.debug = DebugPipelines::default();
        self.stats.pipelines = self.pipelines.count();
    }

    /// Takes the fog volumes' constants (M6 V2: the first frame with volumes, or a load that declared them), and
    /// builds the pairs it holds again with them where `on` says.
    pub(crate) fn set_fog_volumes(
        &mut self,
        fog_volumes: &[(&'static str, f64)],
        sources: &ShaderSources,
        on: BuildOn,
    ) {
        if self.builder.takes(fog_volumes) {
            return;
        }
        self.builder = self.builder.with_fog_volumes(fog_volumes);
        self.debug = DebugPipelines::default();
        let parts = self.pipelines.parts();
        if parts.any() {
            self.pipelines = WaterPipelines::build(&self.builder, sources, on, parts, true);
        }
    }

    /// Casts the storm deck's shadow (M6 V12: the first frame with a deck, or a load that declared one, on a tier
    /// that casts it), and builds the pairs it holds again so where `on` says.
    pub(crate) fn cast_clouds(&mut self, sources: &ShaderSources, on: BuildOn) {
        let Some(builder) = self.builder.with_clouds() else { return };
        self.builder = builder;
        // The debug views' too (M6 H7), built from the new builder by the next frame showing one.
        self.debug = DebugPipelines::default();
        let parts = self.pipelines.parts();
        if parts.any() {
            self.pipelines = WaterPipelines::build(&self.builder, sources, on, parts, true);
        }
    }

    /// The pairs it holds anew from new sources, if any.
    pub(crate) fn rebuild(&self) -> Option<Step<WaterPipelines>> {
        let parts = self.pipelines.parts();
        if !parts.any() {
            return None;
        }
        let builder = self.builder.clone();
        Some(Box::new(move |sources, _cancel| {
            WaterPipelines::build(&builder, sources, BuildOn::ThisThread, parts, true)
        }))
    }

    /// Replaces the pairs it holds with a rebuild's.
    pub(crate) fn set_pipelines(&mut self, pipelines: WaterPipelines) {
        let WaterPipelines { bodies, sea, copy, dive, .. } = pipelines;
        if self.pipelines.bodies.is_some() && bodies.is_some() {
            self.pipelines.bodies = bodies;
        }
        if self.pipelines.sea.is_some() && sea.is_some() {
            self.pipelines.sea = sea;
        }
        if self.pipelines.copy.is_some() && copy.is_some() {
            self.pipelines.copy = copy;
        }
        if self.pipelines.dive.is_some() && dive.is_some() {
            self.pipelines.dive = dive;
        }
        // Built from the sources the next frame showing a view hands it.
        self.debug = DebugPipelines::default();
    }

    /// Pipelines built.
    pub(crate) fn pipelines_built(&self) -> u32 {
        self.pipelines.count()
    }

    /// Takes another renderer's bodies and default material, which this one's material store shares (M4 T3, a
    /// tier change): their buffers and textures move, and their groups are made again for this one's depth. The
    /// sea's grid is this tier's own, made again with its rings.
    pub(crate) fn take_bodies(&mut self, other: &mut Self) {
        self.bodies = std::mem::take(&mut other.bodies);
        self.generations = std::mem::take(&mut other.generations);
        self.default_material = other.default_material.take();
        for body in self.bodies.iter_mut().flatten() {
            body.groups = [None, None];
            body.debug_group = None;
        }
        if self.bodies.iter().flatten().any(|body| matches!(body.surface, Surface::Sea { .. })) {
            self.make_grid();
        }
        self.count_bodies();
    }

    /// The renderer's own material, uploaded with the first body.
    fn default_material(
        &mut self,
        (queue, materials, material_layouts): (&wgpu::Queue, &mut Materials, &[wgpu::BindGroupLayout]),
    ) -> Result<(), RenderError> {
        if self.default_material.is_none() {
            let cooked = Material::from_document(
                &WaterMaterial::default(),
                &[Swizzle::IDENTITY; WaterMaterial::TEXTURE_SLOTS.len()],
            )?
            .to_cooked()
            .map_err(|error| RenderError::InvalidMaterial(error.into()))?;
            let device = &self.builder.device;
            let (handle, _) =
                materials.upload(device, queue, material_layouts, Material::read(&cooked)?, |_| None)?;
            self.default_material = Some(handle);
        }
        Ok(())
    }

    /// Resident handles include the hidden surfaces of every prefetched exit. Only shown bodies
    /// compete for this frame's draws. Freed slots retain their generations for stale-handle checks.
    fn free_slot(&mut self, shown: bool) -> Result<usize, RenderError> {
        if shown && self.bodies.iter().flatten().filter(|body| body.look.shown).count() >= MAX_BODIES {
            return Err(RenderError::WaterBodies(MAX_BODIES));
        }
        if let Some(slot) = self.bodies.iter().position(Option::is_none) {
            return Ok(slot);
        }
        self.bodies.push(None);
        self.generations.push(0);
        Ok(self.bodies.len() - 1)
    }

    /// Puts a body in `slot` drawing `surface` with `look`: its info texture's view, placement and bytes and its
    /// flow scale (M6 H3b: 0 for still water), and its bounds and mesh's bytes.
    fn place(
        &mut self,
        slot: usize,
        surface: Surface,
        (info, placement, info_bytes, flow_scale): (wgpu::TextureView, [f32; 4], u64, f32),
        (bounds, mesh_bytes): ((Vec3, Vec3), u64),
        look: WaterLook,
    ) -> WaterHandle {
        let uniforms = self.builder.device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water body"),
            size: size_of::<GpuWaterBody>() as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        self.generations[slot] = self.generations[slot].wrapping_add(1);
        let generation = self.generations[slot];
        self.bodies[slot] = Some(Body {
            generation,
            order: 0,
            surface,
            info,
            uniforms,
            bounds,
            look,
            placement,
            flow_scale: if flow_scale.is_finite() { flow_scale.max(0.0) } else { 0.0 },
            info_bytes,
            mesh_bytes,
            groups: [None, None],
            last_group: 0,
            ice: None,
            debug_group: None,
        });
        self.count_bodies();
        WaterHandle { slot: slot as u32, generation }
    }

    /// An info texture of `width` × `height` `texels`.
    fn info_texture(
        &self,
        queue: &wgpu::Queue,
        width: u32,
        height: u32,
        texels: &[InfoTexel],
    ) -> wgpu::TextureView {
        self.builder
            .device
            .create_texture_with_data(
                queue,
                &wgpu::TextureDescriptor {
                    label: Some("water info"),
                    size: wgpu::Extent3d { width, height, depth_or_array_layers: 1 },
                    mip_level_count: 1,
                    sample_count: 1,
                    dimension: wgpu::TextureDimension::D2,
                    format: wgpu::TextureFormat::Rgba16Float,
                    usage: wgpu::TextureUsages::TEXTURE_BINDING,
                    view_formats: &[],
                },
                wgpu::util::TextureDataOrder::LayerMajor,
                texels.as_flattened(),
            )
            .create_view(&Default::default())
    }

    /// Whether `surface` draws the bank's copy of its margin (M6 H8a): with the look and the bank (M6 H8c), a cooked
    /// body's, and the sea's
    /// where it has a coast the tier draws; never on WARP ([`draws_no_bank`]).
    fn banks(&self, surface: &Surface) -> bool {
        self.settings.look
            && self.settings.bank
            && !self.builder.no_bank
            && match *surface {
                Surface::Mesh { .. } => true,
                Surface::Sea { coast, .. } => coast && self.ocean.shore_code() > 0,
            }
    }

    /// Uploads `surface` as a body drawn with `look`, building the bodies' pipelines if they aren't and it's shown
    /// and not frozen (a load-time cost a prewarm saves; a body a trip brings unshown doesn't know yet whether it's
    /// frozen), and the renderer's own material with the first body.
    pub(crate) fn upload(
        &mut self,
        surface: WaterSurface<'_>,
        look: WaterLook,
        gpu: (&wgpu::Queue, &mut Materials, &[wgpu::BindGroupLayout]),
        sources: &ShaderSources,
    ) -> Result<WaterHandle, RenderError> {
        let info = surface.info;
        let placement = info.placement()?;
        if !surface.indices.len().is_multiple_of(3) {
            return Err(RenderError::InvalidWater("its indices don't add up"));
        }
        let slot = self.free_slot(look.shown)?;
        let queue = gpu.0;
        self.default_material(gpu)?;
        if look.shown && !look.frozen {
            self.build(sources, BuildOn::ThisThread, WaterParts { bodies: true, sea: false });
        }
        let device = &self.builder.device;
        let vertices = buffer::filled(
            device,
            Some("water vertices"),
            bytemuck::cast_slice(surface.vertices),
            wgpu::BufferUsages::VERTEX,
        );
        let indices = buffer::filled(
            device,
            Some("water indices"),
            bytemuck::cast_slice(surface.indices),
            wgpu::BufferUsages::INDEX,
        );
        let texture = self.info_texture(queue, info.width, info.height, info.texels);
        let index_count = surface.indices.len() as u32;
        let mesh_bytes = (size_of_val(surface.vertices) + size_of_val(surface.indices)) as u64;
        let side = longest_edge(surface.vertices, surface.indices);
        Ok(self.place(
            slot,
            Surface::Mesh { vertices, indices, index_count, side },
            (texture, placement, size_of_val(info.texels) as u64, info.flow_scale),
            (surface.bounds, mesh_bytes),
            look,
        ))
    }

    /// Uploads a zone's sea at `height` metres, drawn with `look` through the grid (M6 H1b), its coast's info
    /// texture `coast` (M6 H2; none, or a tier that draws no coast, one texel of open sea), building the grid's
    /// pipelines if they aren't (a load-time cost a prewarm saves) and its indices, and the renderer's own material
    /// with the first body.
    pub(crate) fn upload_sea(
        &mut self,
        height: f32,
        coast: Option<WaterInfo<'_>>,
        look: WaterLook,
        gpu: (&wgpu::Queue, &mut Materials, &[wgpu::BindGroupLayout]),
        sources: &ShaderSources,
    ) -> Result<WaterHandle, RenderError> {
        if !height.is_finite() {
            return Err(RenderError::InvalidWater("the sea's height isn't finite"));
        }
        let coast = coast
            .filter(|_| self.ocean.shore)
            .map(|info| info.placement().map(|placement| (info, placement)))
            .transpose()?;
        let slot = self.free_slot(look.shown)?;
        let queue = gpu.0;
        self.default_material(gpu)?;
        self.build(sources, BuildOn::ThisThread, WaterParts { bodies: false, sea: true });
        self.make_grid();
        // The coast's band, ringed by land on its landward side; or one texel of open sea over everything. The sea
        // never runs: no flow scale.
        let info = match coast {
            Some((info, placement)) => (
                self.info_texture(queue, info.width, info.height, info.texels),
                placement,
                size_of_val(info.texels) as u64,
                0.0,
            ),
            None => {
                (self.info_texture(queue, 1, 1, &[OPEN_SEA]), [0.0; 4], size_of_val(&OPEN_SEA) as u64, 0.0)
            }
        };
        let level = Vec3::new(0.0, height, 0.0);
        Ok(self.place(slot, Surface::Sea { height, coast: coast.is_some() }, info, ((level, level), 0), look))
    }

    /// The grid's indices and rings' buffer, unless they're made.
    fn make_grid(&mut self) {
        if self.grid.is_some() {
            return;
        }
        let ranges = GridIndices::new(u32::from(self.ocean.cells));
        let device = &self.builder.device;
        let indices = buffer::filled(
            device,
            Some("water sea grid"),
            bytemuck::cast_slice(&ranges.indices),
            wgpu::BufferUsages::INDEX,
        );
        let rings = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some("water sea rings"),
            // Each ring's record and its bank's copy (M6 H8a).
            size: 2 * RING_BYTES * MAX_RINGS as u64,
            usage: wgpu::BufferUsages::VERTEX | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        let bytes = indices.size() + rings.size();
        self.grid =
            Some(Grid { indices, ranges: GridIndices { indices: Vec::new(), ..ranges }, rings, bytes });
    }

    /// Lets go of a body: nothing draws it from the next frame. A stale handle frees nothing. `None` if it named
    /// none; else its ice material, if it had one (M6 V6), which the caller frees.
    pub(crate) fn free(&mut self, handle: WaterHandle) -> Option<Option<MaterialHandle>> {
        let slot = handle.slot as usize;
        let current = self
            .bodies
            .get(slot)
            .and_then(Option::as_ref)
            .is_some_and(|body| body.generation == handle.generation);
        if !current {
            return None;
        }
        let ice = self.bodies[slot].take().and_then(|body| body.ice).map(|(material, _)| material);
        self.count_bodies();
        Some(ice)
    }

    /// Whether a shown frozen body is held (M6 V6): the ice's pipelines have something to draw. An unshown one
    /// builds nothing, as it doesn't know yet whether it's frozen (one a trip brings).
    pub(crate) fn holds_ice(&self) -> bool {
        self.bodies.iter().flatten().any(|body| body.look.shown && body.iced())
    }

    /// Each frozen body whose ice material (M6 V6) is missing or was made from another water material than its
    /// own now: its handle, its ice material if it has one, and the ice material it should have
    /// ([`ice_material`], from its water material's block or the renderer's own look's). Nothing allocated while
    /// every body's is current.
    pub(crate) fn stale_ice(
        &self,
        materials: &Materials,
    ) -> Vec<(WaterHandle, Option<MaterialHandle>, EnvironmentMaterial)> {
        let mut stale = Vec::new();
        for (slot, body) in self.bodies.iter().enumerate() {
            let Some(body) = body.as_ref().filter(|body| body.iced()) else { continue };
            let made = ice_material(&self.params(body.look.material, materials));
            if body.ice.as_ref().is_some_and(|(_, from)| *from == made) {
                continue;
            }
            let handle = WaterHandle { slot: slot as u32, generation: body.generation };
            stale.push((handle, body.ice.as_ref().map(|(material, _)| *material), made));
        }
        stale
    }

    /// A body's info texture and where it lies, `[x, z, width]` in metres (M6 H8a): its ice's shore.
    pub(crate) fn shore(&self, handle: WaterHandle) -> Option<(&wgpu::TextureView, [f32; 3])> {
        let body = self.bodies.get(handle.slot as usize)?.as_ref()?;
        let [x, z, per_width, _] = body.placement;
        (body.generation == handle.generation).then_some((&body.info, [x, z, per_width.recip()]))
    }

    /// Sets a frozen body's ice material, `made` as it says (M6 V6, [`Self::stale_ice`]).
    pub(crate) fn set_ice(
        &mut self,
        handle: WaterHandle,
        material: MaterialHandle,
        made: EnvironmentMaterial,
    ) {
        if let Some(body) = self.body_mut(handle) {
            body.ice = Some((material, made));
        }
    }

    /// The block of `material` where it's a water material's, else the renderer's own look's.
    fn params(&self, material: Option<MaterialHandle>, materials: &Materials) -> WaterParams {
        let water = |handle: &MaterialHandle| {
            materials.record(*handle).is_some_and(|record| record.family == MaterialFamily::Water)
        };
        material
            .filter(water)
            .or(self.default_material)
            .filter(water)
            .and_then(|material| materials.params(material))
            .and_then(WaterParams::from_block)
            .unwrap_or_else(|| WaterMaterial::default().gpu_params(&[Swizzle::IDENTITY; 2]))
    }

    /// Sets how a body draws from the next frame. Whether `handle` names a lake's or a river's cooked mesh: `false`
    /// for the sea (which never freezes, M6 V6) or a stale handle.
    pub(crate) fn set_look(&mut self, handle: WaterHandle, look: WaterLook, order: u32) -> bool {
        let Some(body) = self.body_mut(handle) else { return false };
        body.look = look;
        body.order = order;
        matches!(body.surface, Surface::Mesh { .. })
    }

    fn body_mut(&mut self, handle: WaterHandle) -> Option<&mut Body> {
        self.bodies
            .get_mut(handle.slot as usize)
            .and_then(Option::as_mut)
            .filter(|body| body.generation == handle.generation)
    }

    fn count_bodies(&mut self) {
        let bodies = self.bodies.iter().flatten();
        self.stats.bodies = bodies.clone().count() as u32;
        self.stats.info_bytes = bodies.clone().map(|body| body.info_bytes).sum();
        let grid = self.grid.as_ref().map_or(0, |grid| grid.bytes);
        self.stats.mesh_bytes = bodies.map(|body| body.mesh_bytes).sum::<u64>() + grid;
    }

    pub(crate) fn stats(&self) -> WaterStats {
        self.stats
    }

    /// What its frozen bodies drew as ice in the last prepared frame (M6 V6), but for the pipeline, which the
    /// renderer counts.
    pub(crate) fn ice_stats(&self) -> IceSurfaceStats {
        self.ice_stats
    }

    /// Whether frozen bodies draw as ice from the next prepared frame: the tier draws ice and its pipelines are
    /// built (M6 V6).
    pub(crate) fn set_ice_drawn(&mut self, drawn: bool) {
        self.ice = drawn;
    }

    /// The CPU half of a frame: which bodies draw from `camera` (where the main view stands, with its
    /// `clip_from_world` and its size in pixels) and their uniforms, from their materials' blocks, and where the
    /// sea's rings stand. Without a view, nothing. A body's probe past those shown reflects the sky (`water.wgsl`
    /// checks it against the probes' count). One sea draws at most: the first shown, as a zone has one.
    pub(crate) fn prepare(
        &mut self,
        camera: Option<(Vec3, Mat4, (u32, u32))>,
        materials: &Materials,
        queue: &wgpu::Queue,
    ) {
        self.drawn.clear();
        self.iced.clear();
        self.stats.draws = 0;
        self.stats.underside_draws = 0;
        self.stats.triangles = 0;
        self.stats.bound_pixels = 0;
        self.stats.waves = 0;
        self.stats.grid_draws = 0;
        self.stats.grid_vertices = 0;
        self.stats.flowing = 0;
        self.stats.look_draws = 0;
        self.stats.bank_draws = 0;
        self.stats.refraction_copies = 0;
        self.stats.refraction_bytes = 0;
        self.stats.dive_passes = 0;
        self.stats.rain_rings = 0;
        self.stats.ring_events = 0;
        self.stats.ring_events_dropped = 0;
        // A caller can change visibility after upload. Bound the combined list before splitting it
        // into water, reflection and ice draws, all of which use fixed arrays.
        let shown = self
            .bodies
            .iter()
            .enumerate()
            .filter_map(|(slot, body)| body.as_ref().filter(|body| body.look.shown).map(|body| (slot, body)))
            .take(MAX_BODIES);
        self.stats.shown = shown.clone().count() as u32;
        self.ice_stats = IceSurfaceStats::default();
        let Some((eye, clip_from_world, size)) = camera else { return };
        let mut sea_drawn = false;
        for (slot, body) in shown {
            // A frozen body draws as ice (M6 V6), from either side through the ice's main pipeline (or its twin),
            // where the frame draws ice and its material is made; flat, so its bounds are its mesh's. A sea never
            // freezes: it draws as water whatever its look says.
            if body.iced() {
                let Surface::Mesh { index_count, .. } = body.surface else { continue };
                let Some((material, _)) = body.ice.as_ref().filter(|_| self.ice) else { continue };
                let pixels = bound_pixels(clip_from_world, body.bounds.0, body.bounds.1, size);
                if pixels > 0 {
                    self.iced.push((slot as u32, *material));
                    let stats = &mut self.ice_stats;
                    stats.frames = 1;
                    stats.draws += 1;
                    stats.triangles += u64::from(index_count / 3);
                    stats.bound_pixels += pixels;
                }
                continue;
            }
            let sea = match body.surface {
                Surface::Mesh { .. } if self.pipelines.bodies.is_some() => None,
                Surface::Sea { height, coast } if self.pipelines.sea.is_some() && !sea_drawn => {
                    Some((height, coast))
                }
                _ => continue,
            };
            let water = |handle: &MaterialHandle| {
                materials.record(*handle).is_some_and(|record| record.family == MaterialFamily::Water)
            };
            let Some(material) = body.look.material.filter(water).or(self.default_material).filter(water)
            else {
                continue;
            };
            let mut params = materials
                .params(material)
                .and_then(WaterParams::from_block)
                .unwrap_or_else(|| WaterMaterial::default().gpu_params(&[Swizzle::IDENTITY; 2]));
            // The waves at this frame's sea state and the tier's count, and the bounds grown by the most they move
            // the surface: up and down by their amplitudes, across by their reaches. The sea's run to its horizon
            // about the eye, and where its tier lies flat, it sums none.
            let limit = if sea.is_some() && !self.ocean.waves { 0 } else { self.wave_limit };
            let state = SeaState { storm: params.waves, share: self.sea };
            params.waves = state.waves(limit);
            // The sea's breakers at its coast (M6 H2), from every wave of its storm whatever the tier sums, where
            // the tier draws its coast; they raise it by their shoaled height and the swash's run at most.
            let train = match sea {
                Some((_, true)) => state.shore(),
                _ => ShoreTrain::default(),
            };
            let breaks = if self.ocean.waves { train.max_rise() } else { 0.0 };
            let (rise, reach) = (params.waves.max_amplitude() + breaks, params.waves.max_reach() + breaks);
            let grow = Vec3::new(reach, rise, reach);
            let bounds = match sea {
                Some((height, _)) => {
                    let horizon = Vec3::new(grid::HORIZON, 0.0, grid::HORIZON);
                    let level = Vec3::new(eye.x, height, eye.z);
                    (level - horizon, level + horizon)
                }
                None => body.bounds,
            };
            let (min, max) = (bounds.0 - grow, bounds.1 + grow);
            // Its margin stands on the bank beside it (M6 H8a): in view while that is, where the bank draws.
            let climb = if sea.is_some() { BANK_CLIMB[1] } else { BANK_CLIMB[0] };
            let banked = self.settings.look && self.settings.bank && !self.builder.no_bank;
            let seen = max + Vec3::Y * if banked { climb } else { 0.0 };
            let pixels = bound_pixels(clip_from_world, min, seen, size);
            if pixels == 0 {
                continue;
            }
            // From above, the surface; from below, the underside; within the body's height, both.
            let surface = eye.y >= min.y;
            let underside = eye.y <= max.y;
            self.drawn.push(Drawn { slot: slot as u32, surface, underside, material });
            let sides = u64::from(surface) + u64::from(underside);
            self.stats.draws += u32::from(surface);
            self.stats.underside_draws += u32::from(underside);
            self.stats.look_draws += u32::from(surface && self.settings.look);
            let banks = surface && self.banks(&body.surface);
            self.stats.bank_draws += u32::from(banks);
            // The bank copies the mesh or rings. Only the sea itself draws the horizon skirt.
            let (triangles, skirt) = match (&body.surface, &self.grid) {
                (Surface::Mesh { index_count, .. }, _) => (u64::from(index_count / 3), 0),
                (Surface::Sea { .. }, Some(grid)) => {
                    sea_drawn = true;
                    let cells = u32::from(self.ocean.cells);
                    self.rings = Rings::about(eye, usize::from(self.ocean.rings), cells, self.ocean.spacing);
                    // Each ring's record, then its bank's copy's (M6 H8a): `w` past 1.5, the second instance.
                    let mut records = [[[0.0_f32; 4]; 2]; MAX_RINGS];
                    for (pair, &[x, z, side, coarser]) in
                        records.iter_mut().zip(&self.rings.records[..self.rings.count])
                    {
                        *pair = [[x, z, side, coarser], [x, z, side, coarser + 2.0]];
                    }
                    queue.write_buffer(&grid.rings, 0, bytemuck::cast_slice(&records[..self.rings.count]));
                    self.stats.grid_draws += (self.rings.count as u32 + 1) * sides as u32;
                    self.stats.grid_vertices += grid::vertices_drawn(self.rings.count, cells);
                    let ranges = &grid.ranges;
                    let rings: u64 = self.rings.ranges[..self.rings.count]
                        .iter()
                        .map(|&place| ranges.range(place).len() as u64)
                        .sum();
                    let skirt = if self.rings.count > 0 { ranges.skirt.len() as u64 / 3 } else { 0 };
                    (rings / 3, skirt)
                }
                (Surface::Sea { .. }, None) => (0, 0),
            };
            self.stats.triangles += triangles * (sides + u64::from(banks)) + skirt * sides;
            self.stats.bound_pixels += pixels;
            self.stats.waves += params.waves.wave_count() as u32;
            let height = sea.map_or(0.0, |(height, _)| height);
            // Where the swash runs, the sea's film reaches as far up the sand.
            let margin = body.look.shore_margin.max(0.0);
            let margin = if train.amplitude > 0.0 { margin.max(SWASH_LANDWARD) } else { margin };
            let flowing = body.flow_scale > 0.0 && !self.still;
            self.stats.flowing += u32::from(flowing);
            // Still water draws no fall: a fall is where a river runs.
            let (falls, flow) = if flowing {
                let [from, to] = body.look.rest.map(|value| value.max(0.0));
                let falls = body.look.falls;
                (falls, [body.flow_scale, f32::from(falls.count), from.min(to), to])
            } else {
                (WaterFalls::default(), [0.0; 4])
            };
            let side = match body.surface {
                Surface::Mesh { side, .. } => side,
                Surface::Sea { .. } => 0.0,
            };
            let uniforms = GpuWaterBody {
                params,
                info: body.placement,
                shape: [margin, height, train.amplitude, train.cycles],
                probe: [
                    body.look.probe.unwrap_or(NO_PROBE),
                    storm_share(self.sea).to_bits(),
                    side.to_bits(),
                    0,
                ],
                flow,
                falls: falls.gpu(),
            };
            queue.write_buffer(&body.uniforms, 0, bytemuck::bytes_of(&uniforms));
        }
        // A river mouth and its lake overlap. Blend in presentation order, since asynchronous
        // uploads can change slot order between loads. Keep the slot-based visibility cap.
        let key = |slot: u32| (self.bodies[slot as usize].as_ref().expect("a drawn body").order, slot);
        self.drawn.sort_unstable_by_key(|draw| key(draw.slot));
        self.iced.sort_unstable_by_key(|&(slot, _)| key(slot));
        if self.refracts() {
            let (width, height) = refraction_size(size);
            let texel = REFRACTION_FORMAT.block_copy_size(None).unwrap_or(8);
            self.stats.refraction_copies = 1;
            self.stats.refraction_bytes = u64::from(width) * u64::from(height) * u64::from(texel);
        }
        if !self.drawn.is_empty() {
            self.stats.rain_rings = self.rain_rings;
            // The ring events go up only while something reads them, and once more as they run out.
            let count = self.ring_events.count[0];
            if count > 0 || self.ring_events_written > 0 {
                let bytes =
                    size_of::<[u32; 4]>() + size_of::<[f32; 4]>() + count as usize * size_of::<[f32; 8]>();
                queue.write_buffer(&self.ring_buffer, 0, &bytemuck::bytes_of(&self.ring_events)[..bytes]);
                self.ring_events_written = count;
            }
            self.stats.ring_events = count;
            self.stats.ring_events_dropped = self.ring_events_dropped;
        }
    }

    /// Whether any body draws this frame.
    pub(crate) fn draws(&self) -> bool {
        !self.drawn.is_empty()
    }

    /// The sea's height, metres, where it draws its surface this frame (M6 W10: screen-space reflections start its
    /// pixels' rays on its rest plane, out to [`SEA_HORIZON`]).
    pub(crate) fn sea_drawn(&self) -> Option<f32> {
        self.drawn.iter().filter(|drawn| drawn.surface).find_map(|drawn| {
            match self.bodies[drawn.slot as usize].as_ref().map(|body| &body.surface) {
                Some(Surface::Sea { height, .. }) => Some(*height),
                _ => None,
            }
        })
    }

    /// The plane the frame's characters are mirrored in (M6 W11, the `planar_reflection` module): of the bodies this
    /// frame draws from above whose surface is flat and still (a lake, never a river) and lies under `eye`, the one
    /// whose bounds lie nearest it, else the sea's; `None` where neither draws.
    pub(crate) fn mirror_plane(&self, eye: Vec3) -> Option<crate::planar_reflection::MirrorPlane> {
        use crate::planar_reflection::{FLAT, MirrorPlane};
        let mut nearest: Option<(f32, MirrorPlane)> = None;
        for drawn in self.drawn.iter().filter(|drawn| drawn.surface) {
            let Some(body) = self.bodies[drawn.slot as usize].as_ref() else { continue };
            let (min, max) = body.bounds;
            let still = body.flow_scale == 0.0 || self.still;
            if !matches!(body.surface, Surface::Mesh { .. })
                || !still
                || max.y - min.y > FLAT
                || max.y >= eye.y
            {
                continue;
            }
            let distance = (eye - eye.clamp(min, max)).length();
            if nearest.is_none_or(|(least, _)| distance < least) {
                let across = Some((Vec2::new(min.x, min.z), Vec2::new(max.x, max.z)));
                nearest = Some((distance, MirrorPlane { height: max.y, across }));
            }
        }
        let sea = || self.sea_drawn().filter(|&height| height < eye.y);
        nearest.map(|(_, plane)| plane).or_else(|| sea().map(|height| MirrorPlane { height, across: None }))
    }

    /// The cooked bodies' rest surfaces this frame draws from above, for screen-space reflections' march (M6 W10):
    /// `None` where none does or the renderer doesn't trace. Handles, so the frame's main pass may borrow the
    /// water whole.
    pub(crate) fn rest_draw(&self) -> Option<WaterRestDraw> {
        let pipeline = self.pipelines.bodies.as_ref()?.rest.clone()?;
        let mut meshes: [Option<(wgpu::Buffer, wgpu::Buffer, u32)>; MAX_BODIES] = Default::default();
        let mut any = false;
        for (mesh, drawn) in meshes.iter_mut().zip(self.drawn.iter().filter(|drawn| drawn.surface)) {
            if let Some(Body { surface: Surface::Mesh { vertices, indices, index_count, .. }, .. }) =
                self.bodies[drawn.slot as usize].as_ref()
            {
                *mesh = Some((vertices.clone(), indices.clone(), *index_count));
                any = true;
            }
        }
        any.then_some(WaterRestDraw { pipeline, meshes })
    }

    /// This frame's draw, with each drawn body's group made for `depth` (the scene prepass's, where it's read)
    /// and its material's from `records`: `None` when nothing draws. And its frozen bodies' draws as ice (M6 V6),
    /// `None` when none draws.
    pub(crate) fn split_for_record<'a>(
        &'a mut self,
        depth: Option<&wgpu::TextureView>,
        refraction: Option<&wgpu::TextureView>,
        records: &'a [MaterialRecord],
    ) -> (Option<WaterDraw<'a>>, Option<IceDraw<'a>>) {
        if self.drawn.is_empty() {
            return (None, self.ice_draw(records));
        }
        let depth = depth.filter(|_| self.reads_depth).unwrap_or(&self.stand_in);
        let refraction = refraction.unwrap_or(&self.colour_stand_in);
        for drawn in &self.drawn {
            let Some(body) = self.bodies[drawn.slot as usize].as_mut() else { continue };
            let hit = [body.last_group, 1 - body.last_group].into_iter().find(|&index| {
                body.groups[index]
                    .as_ref()
                    .is_some_and(|((view, copy), _)| view == depth && copy == refraction)
            });
            let index = hit.unwrap_or(1 - body.last_group);
            if hit.is_none() {
                let group = self.builder.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water body"),
                    layout: &self.group_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: body.uniforms.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&body.info),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(depth),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(refraction),
                        },
                        wgpu::BindGroupEntry { binding: 5, resource: self.ring_buffer.as_entire_binding() },
                    ],
                });
                body.groups[index] = Some(((depth.clone(), refraction.clone()), group));
            }
            body.last_group = index;
        }
        // A body a slot at most, so a frame's draws fit an array: nothing allocated a frame.
        let mut draws = [None; MAX_BODIES];
        for (draw, drawn) in draws.iter_mut().zip(&self.drawn) {
            let Some(body) = self.bodies[drawn.slot as usize].as_ref() else { continue };
            let Some(material) = records.get(drawn.material.index()) else { continue };
            let Some((_, group)) = body.groups[body.last_group].as_ref() else { continue };
            let shape = match (&body.surface, &self.grid) {
                (Surface::Mesh { vertices, indices, index_count, .. }, _) => {
                    DrawnShape::Mesh { vertices, indices, index_count: *index_count }
                }
                (Surface::Sea { .. }, Some(grid)) => DrawnShape::Grid {
                    rings: &grid.rings,
                    indices: &grid.indices,
                    ranges: &grid.ranges,
                    placed: self.rings,
                },
                (Surface::Sea { .. }, None) => continue,
            };
            let banks = self.banks(&body.surface);
            *draw = Some(BodyDraw {
                shape,
                copies: if banks { 2 } else { 1 },
                group,
                material: material.bind_group(),
                surface: drawn.surface,
                underside: drawn.underside,
            });
        }
        let water =
            WaterDraw { bodies: self.pipelines.bodies.as_ref(), sea: self.pipelines.sea.as_ref(), draws };
        (Some(water), self.ice_draw(records))
    }

    /// This frame's frozen bodies drawn as ice (M6 V6), each with its ice material's slot and group 3 from
    /// `records`: `None` when none draws.
    fn ice_draw<'a>(&'a self, records: &'a [MaterialRecord]) -> Option<IceDraw<'a>> {
        if self.iced.is_empty() {
            return None;
        }
        let mut bodies = [None; MAX_BODIES];
        for (draw, &(slot, material)) in bodies.iter_mut().zip(&self.iced) {
            let Some(body) = self.bodies[slot as usize].as_ref() else { continue };
            let Surface::Mesh { vertices, indices, index_count, .. } = &body.surface else { continue };
            let Some(record) = records.get(material.index()) else { continue };
            *draw = Some(IceBodyDraw {
                vertices,
                indices,
                index_count: *index_count,
                slot: record.slot,
                material: record.bind_group(),
            });
        }
        Some(IceDraw { bodies })
    }

    /// The frame's frozen bodies for the scene prepass (M6 V6), the ones [`Self::split_for_record`]'s ice draws:
    /// their buffers, held apart from this, which the main pass records with.
    pub(crate) fn ice_prepass(&self, records: &[MaterialRecord]) -> Option<IcePrepassDraw> {
        if self.iced.is_empty() {
            return None;
        }
        let mut bodies = std::array::from_fn(|_| None);
        for (draw, &(slot, material)) in bodies.iter_mut().zip(&self.iced) {
            let Some(body) = self.bodies[slot as usize].as_ref() else { continue };
            let Surface::Mesh { vertices, indices, index_count, .. } = &body.surface else { continue };
            if records.get(material.index()).is_some() {
                *draw = Some((vertices.clone(), indices.clone(), *index_count));
            }
        }
        Some(IcePrepassDraw { bodies })
    }

    /// Builds the pipelines the debug views draw the shown bodies through (M6 H7), from `sources` for a replay depth
    /// in `depth_format`, unless they're built. The renderer calls it as it prepares a frame that shows a water view,
    /// where edited sources are checked: a reload drops these pipelines without building them again.
    pub(crate) fn build_debug(&mut self, sources: &ShaderSources, depth_format: wgpu::TextureFormat) {
        let builder = &self.builder;
        let mut module = None;
        for body in self.bodies.iter().flatten().filter(|body| body.look.shown && !body.iced()) {
            let sea = match body.surface {
                Surface::Mesh { .. } if self.pipelines.bodies.is_some() => false,
                Surface::Sea { coast: true, .. } if self.pipelines.sea.is_some() => true,
                _ => continue,
            };
            let pipeline = if sea { &mut self.debug.sea } else { &mut self.debug.mesh };
            pipeline.get_or_insert_with(|| {
                let module =
                    module.get_or_insert_with(|| shaders::module(&builder.device, Program::Water, sources));
                builder.debug_pipeline(module, depth_format, sea)
            });
        }
    }

    /// What the debug views draw this prepared frame with (M6 H7), into `into`: the surface of each cooked body
    /// whose surface the main pass draws, through the pipelines [`Self::build_debug`] built. Only a sea with a coast
    /// has a map to inspect.
    pub(crate) fn debug_draws(&mut self, into: &mut WaterDebugDraws) {
        into.clear();
        let builder = &self.builder;
        for drawn in self.drawn.iter().filter(|drawn| drawn.surface) {
            let Some(body) = self.bodies[drawn.slot as usize].as_mut() else { continue };
            if matches!(body.surface, Surface::Sea { coast: false, .. }) {
                continue;
            }
            let group = body.debug_group.get_or_insert_with(|| {
                builder.device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: Some("water body debug view"),
                    layout: &self.group_layout,
                    entries: &[
                        wgpu::BindGroupEntry { binding: 0, resource: body.uniforms.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 1,
                            resource: wgpu::BindingResource::TextureView(&body.info),
                        },
                        wgpu::BindGroupEntry {
                            binding: 2,
                            resource: wgpu::BindingResource::TextureView(&self.stand_in),
                        },
                        wgpu::BindGroupEntry {
                            binding: 3,
                            resource: wgpu::BindingResource::Sampler(&self.sampler),
                        },
                        // The refraction copy's stand-in (M6 W4) and the frame's ring events (M6 W5), which the
                        // shared layout names and the debug views read nothing of.
                        wgpu::BindGroupEntry {
                            binding: 4,
                            resource: wgpu::BindingResource::TextureView(&self.colour_stand_in),
                        },
                        wgpu::BindGroupEntry { binding: 5, resource: self.ring_buffer.as_entire_binding() },
                    ],
                })
            });
            let bindings = DebugBindings { group: group.clone(), material: drawn.material };
            match &body.surface {
                Surface::Mesh { vertices, indices, index_count, .. } => into.bodies.push(DebugBody {
                    vertices: vertices.clone(),
                    indices: indices.clone(),
                    index_count: *index_count,
                    bindings,
                }),
                Surface::Sea { .. } => {
                    // At most one sea is prepared. Its index data is already on the GPU.
                    if let Some(grid) = &self.grid {
                        into.sea = Some(DebugSea { grid: grid.clone(), rings: self.rings, bindings });
                    }
                }
            }
        }
        into.pipelines.clone_from(&self.debug);
    }
}

#[derive(Clone, Debug, Default)]
struct DebugPipelines {
    mesh: Option<wgpu::RenderPipeline>,
    sea: Option<wgpu::RenderPipeline>,
}

/// What the debug views' replay draws the water with in a frame (M6 H7, [`Water::debug_draws`]), held by the views
/// between frames so their bodies' list isn't allocated again.
#[derive(Debug, Default)]
pub(crate) struct WaterDebugDraws {
    pipelines: DebugPipelines,
    bodies: Vec<DebugBody>,
    sea: Option<DebugSea>,
}

/// One body's surface in a debug view's replay.
#[derive(Debug)]
struct DebugBody {
    vertices: wgpu::Buffer,
    indices: wgpu::Buffer,
    index_count: u32,
    bindings: DebugBindings,
}

#[derive(Debug)]
struct DebugSea {
    grid: Grid,
    rings: Rings,
    bindings: DebugBindings,
}

#[derive(Debug)]
struct DebugBindings {
    group: wgpu::BindGroup,
    material: MaterialHandle,
}

impl WaterDebugDraws {
    /// Draws nothing until the next [`Water::debug_draws`].
    pub(crate) fn clear(&mut self) {
        self.bodies.clear();
        self.sea = None;
    }

    /// The pipelines it holds, if any: the views count them among theirs.
    pub(crate) fn pipelines(&self) -> u32 {
        u32::from(self.pipelines.mesh.is_some()) + u32::from(self.pipelines.sea.is_some())
    }

    /// Draws each body's surface into a replay that bound the views' group 1, binding `frame` (the world's frame
    /// group) as group 0, each body's group 2 and its material's (from `records`) as group 3, and its buffers. What
    /// it drew.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
        records: &[MaterialRecord],
    ) -> PassCounts {
        let mut counts = PassCounts::default();
        if self.sea.is_none() && self.bodies.is_empty() {
            return counts;
        }
        pass.set_bind_group(0, frame, &[]);
        if let (Some(pipeline), Some(sea)) = (&self.pipelines.sea, &self.sea)
            && let Some(material) = records.get(sea.bindings.material.index())
        {
            pass.set_pipeline(pipeline);
            pass.set_bind_group(2, &sea.bindings.group, &[]);
            pass.set_bind_group(3, material.bind_group(), &[]);
            let grid = &sea.grid;
            counts = draw_grid(pass, (&grid.rings, &grid.indices), &grid.ranges, &sea.rings, 1);
        }
        let Some(pipeline) = self.pipelines.mesh.as_ref().filter(|_| !self.bodies.is_empty()) else {
            return counts;
        };
        pass.set_pipeline(pipeline);
        for body in &self.bodies {
            let Some(material) = records.get(body.bindings.material.index()) else { continue };
            pass.set_bind_group(2, &body.bindings.group, &[]);
            pass.set_bind_group(3, material.bind_group(), &[]);
            pass.set_vertex_buffer(0, body.vertices.slice(..));
            pass.set_index_buffer(body.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..body.index_count, 0, 0..1);
            counts = counts.plus(&PassCounts::call(1, u64::from(body.index_count / 3)));
        }
        counts
    }
}

/// A body that draws this frame: its slot, its sides and its material, current when it was prepared.
#[derive(Clone, Copy, Debug)]
struct Drawn {
    slot: u32,
    surface: bool,
    underside: bool,
    material: MaterialHandle,
}

/// The pixels of a `size` view that the box from `min` to `max` covers through `clip_from_world`, held to the
/// view: none where the whole box is outside a clip plane, the whole view where it straddles the eye.
fn bound_pixels(clip_from_world: Mat4, min: Vec3, max: Vec3, (width, height): (u32, u32)) -> u64 {
    let corners: [Vec4; 8] = std::array::from_fn(|i| {
        let pick = |bit, low: f32, high: f32| if i & bit == 0 { low } else { high };
        clip_from_world * Vec4::new(pick(1, min.x, max.x), pick(2, min.y, max.y), pick(4, min.z, max.z), 1.0)
    });
    // WebGPU clips depth to [0, w], including when the near plane maps to w.
    let outside = |test: fn(Vec4) -> bool| corners.iter().all(|&corner| test(corner));
    if outside(|c| c.x > c.w)
        || outside(|c| c.x < -c.w)
        || outside(|c| c.y > c.w)
        || outside(|c| c.y < -c.w)
        || outside(|c| c.z < 0.0)
        || outside(|c| c.z > c.w)
        || outside(|c| c.w <= 0.0)
    {
        return 0;
    }
    if corners.iter().any(|corner| corner.w <= 1e-6) {
        return u64::from(width) * u64::from(height);
    }
    let (mut low, mut high) = (Vec2::splat(1.0), Vec2::splat(-1.0));
    for corner in &corners {
        let ndc = corner.truncate().truncate() / corner.w;
        low = low.min(ndc);
        high = high.max(ndc);
    }
    let (low, high) = (low.clamp(Vec2::splat(-1.0), Vec2::ONE), high.clamp(Vec2::splat(-1.0), Vec2::ONE));
    // At least a pixel each way: a box in view that's thinner than a pixel (a flat body seen edge on) still draws.
    let span = (high - low) * 0.5;
    let across = |share: f32, pixels: u32| (share * pixels as f32).ceil().max(1.0) as u64;
    across(span.x, width) * across(span.y, height)
}

/// What one body's draw draws through.
#[derive(Clone, Copy, Debug)]
enum DrawnShape<'a> {
    /// A cooked mesh: one indexed draw.
    Mesh { vertices: &'a wgpu::Buffer, indices: &'a wgpu::Buffer, index_count: u32 },
    /// The sea's grid (M6 H1b): a draw a ring, each with its record, then the skirt with the outermost's.
    Grid { rings: &'a wgpu::Buffer, indices: &'a wgpu::Buffer, ranges: &'a GridIndices, placed: Rings },
}

/// One body's draw.
#[derive(Clone, Copy, Debug)]
struct BodyDraw<'a> {
    shape: DrawnShape<'a>,
    /// Its surface's instances: 2 with the look's bank copy of its margin (M6 H8a), else 1.
    copies: u32,
    group: &'a wgpu::BindGroup,
    material: &'a wgpu::BindGroup,
    surface: bool,
    underside: bool,
}

/// One frozen body's draw as ice (M6 V6): its mesh, and its ice material's slot in the environment family's buffer
/// and group 3.
#[derive(Clone, Copy, Debug)]
struct IceBodyDraw<'a> {
    vertices: &'a wgpu::Buffer,
    indices: &'a wgpu::Buffer,
    index_count: u32,
    slot: u32,
    material: &'a wgpu::BindGroup,
}

/// The frame's frozen bodies drawn as ice in the main pass (M6 V6, the [`ice_surfaces`](crate::ice_surfaces)
/// module), after terrain.
#[derive(Debug)]
pub(crate) struct IceDraw<'a> {
    bodies: [Option<IceBodyDraw<'a>>; MAX_BODIES],
}

impl IceDraw<'_> {
    /// Draws each body through `pipeline`, the ice's main pipeline or its `Equal` twin, with `frame` the world's
    /// frame group as group 0 and `scene` the environment family's scene group as group 2; group 1 stays as the
    /// pass bound it. Each body's ice material is its group 3, and its slot the draw's first instance, which
    /// `vs_ice` reads. Binds its own index buffers. What it drew: a call a body.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        (frame, scene): (&wgpu::BindGroup, &wgpu::BindGroup),
    ) -> PassCounts {
        let mut counts = PassCounts::default();
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(2, scene, &[]);
        for body in self.bodies.iter().flatten() {
            pass.set_bind_group(3, body.material, &[]);
            pass.set_vertex_buffer(0, body.vertices.slice(..));
            pass.set_index_buffer(body.indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..body.index_count, 0, body.slot..body.slot + 1);
            counts = counts.plus(&PassCounts::call(1, u64::from(body.index_count / 3)));
        }
        counts
    }
}

/// The frame's frozen bodies drawn into the scene prepass (M6 V6), its last draw: their depth, normal, velocity
/// and mask, so what reads that pass (temporal AA, depth of field, GTAO) reads the ice's surface and not the bed
/// under it. Each body's vertex and index buffers and its index count.
#[derive(Debug)]
pub(crate) struct IcePrepassDraw {
    bodies: [Option<(wgpu::Buffer, wgpu::Buffer, u32)>; MAX_BODIES],
}

impl IcePrepassDraw {
    /// Draws each body through `pipeline`, the ice's prepass pipeline, with `frame` the world's frame group as
    /// group 0; group 1 stays as the pass bound it. Binds its own vertex and index buffers. What it drew: a call a
    /// body.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipeline: &wgpu::RenderPipeline,
        frame: &wgpu::BindGroup,
    ) -> PassCounts {
        let mut counts = PassCounts::default();
        pass.set_pipeline(pipeline);
        pass.set_bind_group(0, frame, &[]);
        for (vertices, indices, index_count) in self.bodies.iter().flatten() {
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..*index_count, 0, 0..1);
            counts = counts.plus(&PassCounts::call(1, u64::from(index_count / 3)));
        }
        counts
    }
}

/// The refraction copy's draw (M6 W4): its pipeline and its group for the frame's scene colour.
#[derive(Debug)]
pub(crate) struct RefractionCopy {
    pipeline: wgpu::RenderPipeline,
    group: wgpu::BindGroup,
}

impl RefractionCopy {
    /// Draws the copy into the pass's half-sized target: one triangle over it.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) -> PassCounts {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(2, &self.group, &[]);
        pass.draw(0..3, 0..1);
        PassCounts::fullscreen()
    }
}

/// The dive pass's draw (M6 H4, [`Water::dive_draw`]).
#[derive(Debug)]
pub(crate) struct DiveDraw {
    pipeline: wgpu::RenderPipeline,
    /// Its group's, the scene prepass's depth and normals at [`DIVE_BINDINGS`].
    pub layout: wgpu::BindGroupLayout,
}

impl DiveDraw {
    /// Draws the caustics over the scene's colour, the view's group bound: one triangle with `frame`, the world's
    /// frame group, and `reads`, its own.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
        reads: &wgpu::BindGroup,
    ) -> PassCounts {
        pass.set_pipeline(&self.pipeline);
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(2, reads, &[]);
        pass.draw(0..3, 0..1);
        PassCounts::fullscreen()
    }
}

/// The frame's water draws in the main pass, or in the fog cards' pass after it (see the module docs for where).
#[derive(Debug)]
pub(crate) struct WaterDraw<'a> {
    /// The cooked bodies' pipelines and the sea's, those built.
    bodies: Option<&'a Sides>,
    sea: Option<&'a Sides>,
    draws: [Option<BodyDraw<'a>>; MAX_BODIES],
}

impl WaterDraw<'_> {
    /// Binds `frame`, the world's frame group, as group 0, and each body's groups 2 and 3; group 1 stays as the
    /// pass bound it. The surfaces first, then the undersides, each side's sea before its cooked bodies. What it
    /// drew: a call a body and side, a call a ring and the skirt for the sea.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>, frame: &wgpu::BindGroup) -> PassCounts {
        let mut counts = PassCounts::default();
        pass.set_bind_group(0, frame, &[]);
        for underside in [false, true] {
            for sea in [true, false] {
                let Some(sides) = (if sea { self.sea } else { self.bodies }) else { continue };
                let pipeline = if underside { &sides.underside } else { &sides.surface };
                let mut set = false;
                for body in self.draws.iter().flatten() {
                    let draws = if underside { body.underside } else { body.surface };
                    if !draws || matches!(body.shape, DrawnShape::Grid { .. }) != sea {
                        continue;
                    }
                    if !set {
                        pass.set_pipeline(pipeline);
                        set = true;
                    }
                    pass.set_bind_group(2, body.group, &[]);
                    pass.set_bind_group(3, body.material, &[]);
                    // The surface draws the bank's copy of its margin as its second instance (M6 H8a).
                    let copies = if underside { 1 } else { body.copies };
                    counts = counts.plus(&match body.shape {
                        DrawnShape::Mesh { vertices, indices, index_count } => {
                            pass.set_vertex_buffer(0, vertices.slice(..));
                            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
                            pass.draw_indexed(0..index_count, 0, 0..copies);
                            PassCounts::call(1, u64::from(index_count / 3 * copies))
                        }
                        DrawnShape::Grid { rings, indices, ranges, placed } => {
                            draw_grid(pass, (rings, indices), ranges, &placed, copies)
                        }
                    });
                }
            }
        }
        counts
    }
}

/// The cooked bodies' rest surfaces' depth draws (M6 W10, [`Water::rest_draw`]).
#[derive(Debug)]
pub(crate) struct WaterRestDraw {
    pipeline: wgpu::RenderPipeline,
    meshes: [Option<(wgpu::Buffer, wgpu::Buffer, u32)>; MAX_BODIES],
}

impl WaterRestDraw {
    /// Draws each body's mesh into the pass's depth, the view bound by the caller as group 1: a call a body, as
    /// the surface's (`WaterStats::draws`), which the frame's pass counts leave out.
    pub(crate) fn draw(&self, pass: &mut wgpu::RenderPass<'_>) {
        pass.set_pipeline(&self.pipeline);
        for (vertices, indices, index_count) in self.meshes.iter().flatten() {
            pass.set_vertex_buffer(0, vertices.slice(..));
            pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint32);
            pass.draw_indexed(0..*index_count, 0, 0..1);
        }
    }
}

/// A cooked mesh's longest edge seen from above, metres: `vertices` (x, y, z, then UV) through `indices`' triangles
/// (M6 H8a). 0 for none.
fn longest_edge(vertices: &[[f32; 5]], indices: &[u32]) -> f32 {
    let at = |index: u32| vertices.get(index as usize).map(|v| [v[0], v[2]]);
    let mut longest = 0.0_f32;
    for triangle in indices.as_chunks::<3>().0 {
        for k in 0..3 {
            if let (Some(a), Some(b)) = (at(triangle[k]), at(triangle[(k + 1) % 3])) {
                longest = longest.max((a[0] - b[0]).hypot(a[1] - b[1]));
            }
        }
    }
    longest
}

/// The sea's rings, each through its range of `ranges` with its record in `rings` (each record followed by its bank's
/// copy's, M6 H8a, drawn as the second of `copies` instances), then the skirt with the outermost's record.
fn draw_grid(
    pass: &mut wgpu::RenderPass<'_>,
    (rings, indices): (&wgpu::Buffer, &wgpu::Buffer),
    ranges: &GridIndices,
    placed: &Rings,
    copies: u32,
) -> PassCounts {
    let mut counts = PassCounts::default();
    pass.set_index_buffer(indices.slice(..), wgpu::IndexFormat::Uint16);
    let record = |ring: usize| rings.slice(2 * ring as u64 * RING_BYTES..(2 * ring as u64 + 2) * RING_BYTES);
    for ring in 0..placed.count {
        let range = ranges.range(placed.ranges[ring]);
        pass.set_vertex_buffer(0, record(ring));
        pass.draw_indexed(range.clone(), 0, 0..copies);
        counts = counts.plus(&PassCounts::call(1, u64::from(range.len() as u32 / 3 * copies)));
    }
    if placed.count > 0 {
        pass.set_vertex_buffer(0, record(placed.count - 1));
        pass.draw_indexed(ranges.skirt.clone(), 0, 0..1);
        counts = counts.plus(&PassCounts::call(1, u64::from(ranges.skirt.len() as u32 / 3)));
    }
    counts
}

#[cfg(test)]
mod tests {
    use glam::camera::rh::proj::directx;
    use glam::camera::rh::view::look_at_mat4;

    use super::*;

    #[test]
    fn water_uploads_check_the_placement_before_allocating() {
        let info = WaterInfo {
            origin: [1.0, 2.0],
            texel: 2.0,
            width: 2,
            height: 1,
            texels: &[[0; 8]; 2],
            flow_scale: 0.0,
        };
        assert_eq!(info.placement().unwrap(), [1.0, 2.0, 0.25, 0.5]);
        assert!(WaterInfo { origin: [f32::NAN, 0.0], ..info }.placement().is_err());
        for texel in [0.0, f32::from_bits(1), f32::MAX] {
            assert!(WaterInfo { texel, ..info }.placement().is_err());
        }
    }

    fn view() -> Mat4 {
        projection() * look_at_mat4(Vec3::new(0.0, 6.0, 0.0), Vec3::ZERO, Vec3::NEG_Z)
    }

    fn projection() -> Mat4 {
        directx::perspective(0.9, 1.0, 0.05, 100.0)
    }

    /// WARP alone draws no bank (M6 line 49): lavapipe, the other software rasterizer, and D3D12 on a GPU draw it.
    #[test]
    fn only_warp_draws_no_bank() {
        use wgpu::{AdapterInfo, Backend, DeviceType};
        assert!(draws_no_bank(&AdapterInfo::new(DeviceType::Cpu, Backend::Dx12)));
        assert!(!draws_no_bank(&AdapterInfo::new(DeviceType::Cpu, Backend::Vulkan)));
        assert!(!draws_no_bank(&AdapterInfo::new(DeviceType::DiscreteGpu, Backend::Dx12)));
        assert!(!draws_no_bank(&AdapterInfo::new(DeviceType::IntegratedGpu, Backend::Metal)));
    }
    #[test]
    fn a_body_in_view_covers_its_box_and_one_outside_none() {
        let pixels = bound_pixels(view(), Vec3::new(-1.0, 0.0, -1.0), Vec3::new(1.0, 0.0, 1.0), (100, 100));
        // Two metres across at six, through 0.9 rad: about 0.35 of the view each way.
        assert!((1000..=1500).contains(&pixels), "{pixels}");
        assert_eq!(bound_pixels(view(), Vec3::new(40.0, 0.0, 0.0), Vec3::new(42.0, 0.0, 2.0), (100, 100)), 0);
    }

    #[test]
    fn wide_water_behind_the_eye_or_outside_depth_range_doesnt_draw() {
        let pixels = |projection, low, high| {
            bound_pixels(projection, Vec3::new(-20.0, -20.0, low), Vec3::new(20.0, 20.0, high), (640, 360))
        };
        let reverse = directx::perspective_infinite_reverse(0.9, 1.0, 0.1);
        assert_eq!(pixels(reverse, 1.0, 2.0), 0);
        assert_eq!(pixels(reverse, -0.05, -0.01), 0);
        assert_eq!(pixels(reverse, -0.2, 1.0), 640 * 360);
        assert_eq!(pixels(projection(), -140.0, -120.0), 0);
    }

    #[test]
    fn a_flat_body_seen_edge_on_still_counts_and_one_round_the_eye_covers_the_view() {
        let level = projection() * look_at_mat4(Vec3::new(0.0, 0.0, 6.0), Vec3::ZERO, Vec3::Y);
        let pixels = bound_pixels(level, Vec3::new(-2.0, 0.0, -2.0), Vec3::new(2.0, 0.0, 2.0), (100, 100));
        // A row of the view, at most.
        assert!((1..=100).contains(&pixels), "{pixels}");
        let around =
            bound_pixels(view(), Vec3::new(-50.0, -1.0, -50.0), Vec3::new(50.0, 8.0, 50.0), (64, 32));
        assert_eq!(around, 64 * 32);
    }

    #[test]
    fn the_tiers_settings_hold_one_or_two_ripple_layers() {
        assert!(WaterSettings::default().validate().is_ok());
        for layers in [0, 3] {
            let settings = WaterSettings { ripple_layers: layers, ..WaterSettings::default() };
            assert_eq!(settings.validate().unwrap_err().0, "water.ripple_layers");
        }
    }

    /// Every shipped tier sums four waves (M6 H1a), the shaders' limit; more is refused, and the count is the
    /// pipeline's `WATER_WAVES`.
    #[test]
    fn the_tiers_sum_up_to_four_waves() {
        assert_eq!(WaterSettings::default().wave_count(), MAX_WAVES);
        let five = WaterSettings { waves: 5, ..WaterSettings::default() };
        assert_eq!(five.validate().unwrap_err().0, "water.waves");
        let two = WaterSettings { waves: 2, ..WaterSettings::default() };
        assert_eq!(constant_of(&two.constants(true), "WATER_WAVES"), Some(2.0));
        for tier in crate::quality::TierTable::shipped().tiers() {
            assert_eq!(tier.render_settings().water.wave_count(), MAX_WAVES, "{:?}", tier.id);
        }
        // The waves run whole cycles in the shaders' clock's period.
        assert_eq!(
            f64::from(sapphire_look::water::WAVE_PERIOD),
            sapphire_assets::material::SHADER_TIME_PERIOD
        );
    }

    /// The sea's grid (M6 H1b): each tier's rings, cells and spacing inside their limits, its pipelines' constants
    /// the surface's with the cells beside them, and Mobile-Low's sea flat (`WATER_WAVES` 0 on its grid alone); and
    /// its coast (M6 H2) on every tier, Mobile-Low's its foam line alone.
    #[test]
    fn the_tiers_seas_hold_their_grids_and_mobile_lows_lies_flat() {
        for (field, ocean) in [
            ("water.ocean.rings", OceanSettings { rings: 9, ..OceanSettings::default() }),
            ("water.ocean.cells", OceanSettings { cells: 66, ..OceanSettings::default() }),
            ("water.ocean.cells", OceanSettings { cells: 10, ..OceanSettings::default() }),
            ("water.ocean.spacing", OceanSettings { spacing: 0.0, ..OceanSettings::default() }),
        ] {
            assert_eq!(WaterSettings { ocean, ..WaterSettings::default() }.validate().unwrap_err().0, field);
        }
        let grids: Vec<(u8, u8, f32, bool, f64)> = crate::quality::TierTable::shipped()
            .tiers()
            .iter()
            .map(|tier| {
                let water = tier.render_settings().water;
                let constants = water.grid_constants(true);
                let names: std::collections::HashSet<_> = constants.iter().map(|(name, _)| *name).collect();
                assert_eq!(names.len(), constants.len(), "each override once: {:?}", tier.id);
                assert!(!names.contains(""), "{:?}", tier.id);
                // The grid's own after the surface's, every one of the surface's but its waves and whitecaps as the
                // surface has it.
                for (name, value) in water.constants(true) {
                    let expected = match name {
                        "WATER_WAVES" if !water.ocean.waves => 0.0,
                        "WATER_WHITECAPS" => f64::from(u8::from(water.whitecaps)),
                        _ => value,
                    };
                    assert_eq!(constant_of(&constants, name), Some(expected), "{name} {:?}", tier.id);
                }
                let of = |name| constant_of(&constants, name).expect(name);
                assert_eq!(of("OCEAN_CELLS"), f64::from(water.ocean.cells), "{:?}", tier.id);
                assert_eq!(of("WATER_RUNS"), 0.0, "the sea never runs (M6 H8d): {:?}", tier.id);
                let summed = if water.ocean.waves { water.wave_count() } else { 0 };
                assert_eq!(of("WATER_WAVES"), summed as f64, "{:?}", tier.id);
                let OceanSettings { rings, cells, spacing, waves, shore } = water.ocean;
                assert!(shore, "every tier draws the coast: {:?}", tier.id);
                (rings, cells, spacing, waves, of("OCEAN_SHORE"))
            })
            .collect();
        assert_eq!(
            grids,
            [
                (7, 64, 0.5, true, 2.0),
                (6, 48, 0.5, true, 2.0),
                (5, 32, 1.0, true, 2.0),
                (4, 16, 1.0, false, 1.0)
            ],
            "Mobile-Low's flat sea draws its foam line alone"
        );
        let off = OceanSettings { shore: false, ..OceanSettings::default() };
        let off = WaterSettings { ocean: off, ..WaterSettings::default() }.grid_constants(true);
        assert_eq!(constant_of(&off, "OCEAN_SHORE"), Some(0.0));
        // Desktop-High's rings reach about a kilometre each way.
        assert_eq!(OceanSettings::default().reach(), 1024.0);
    }

    /// Every tier draws a fall's sheet with the look, off only for a measurement (M6 H8d's `--water-sheet off`); the
    /// cooked bodies' pipelines leave running water on, by the shader's default, and the sea's grid alone turns it off.
    #[test]
    fn every_tier_draws_the_sheet_and_the_sea_alone_compiles_no_running_water() {
        for tier in crate::quality::TierTable::shipped().tiers() {
            let water = tier.render_settings().water;
            assert!(water.sheet, "{:?}", tier.id);
            assert_eq!(constant_of(&water.constants(true), "WATER_SHEET"), Some(1.0), "{:?}", tier.id);
            assert_eq!(constant_of(&water.grid_constants(true), "WATER_SHEET"), Some(1.0), "{:?}", tier.id);
            assert_eq!(constant_of(&water.constants(true), "WATER_RUNS"), None, "{:?}", tier.id);
        }
        let off = WaterSettings { sheet: false, ..WaterSettings::default() };
        assert_eq!(constant_of(&off.constants(true), "WATER_SHEET"), Some(0.0));
        let source = shaders::ShaderFile::Water.compiled_in();
        assert!(source.contains("override WATER_RUNS: bool = true;"));
        assert!(source.contains("override WATER_SHEET: bool = true;"));
    }

    /// The tests' reader refuses a list that sets an override twice (M6 H6): a pipeline would take one of them.
    #[test]
    #[should_panic(expected = "WATER_WAVES set more than once")]
    fn a_constant_set_twice_is_refused() {
        let mut constants = WaterSettings::default().constants(true).to_vec();
        constants.push(("WATER_WAVES", 0.0));
        constant_of(&constants, "WATER_WAVES");
    }

    /// Running water rides in two phases on every tier but Mobile-Low, which rides in one (M6 H3b); none or three
    /// is refused, and the count is the pipeline's `WATER_FLOW_PHASES`.
    #[test]
    fn the_tiers_ride_running_water_in_one_or_two_phases() {
        for phases in [0, 3] {
            let settings = WaterSettings { flow_phases: phases, ..WaterSettings::default() };
            assert_eq!(settings.validate().unwrap_err().0, "water.flow_phases");
        }
        let one = WaterSettings { flow_phases: 1, ..WaterSettings::default() };
        assert_eq!(constant_of(&one.constants(true), "WATER_FLOW_PHASES"), Some(1.0));
        for tier in crate::quality::TierTable::shipped().tiers() {
            let phases = tier.render_settings().water.flow_phases;
            let expected = if tier.id == crate::quality::TierId::MobileLow { 1 } else { 2 };
            assert_eq!(phases, expected, "{:?}", tier.id);
        }
    }

    /// The rain rings water on every tier but Mobile-Low (M6 H6): three layers on the desktops, one on Mobile-High,
    /// each at most the frame's puddles' (so `--ripples off` rings no water either), the pipelines' `RAIN_RINGS` on
    /// with a layer; whitecaps on all but Mobile-Low; five layers refused.
    #[test]
    fn the_tiers_ring_water_in_the_rain_and_break_whitecaps_but_mobile_low() {
        let five = WaterSettings { rain_rings: 5, ..WaterSettings::default() };
        assert_eq!(five.validate().unwrap_err().0, "water.rain_rings");
        let shipped: Vec<(u8, bool, u32)> = crate::quality::TierTable::shipped()
            .tiers()
            .iter()
            .map(|tier| {
                let settings = tier.render_settings();
                let water = settings.water;
                let frame = settings.rain_surfaces.ripples;
                assert!(u32::from(water.rain_rings) <= frame, "{:?}: no more than its puddles'", tier.id);
                let constants = water.constants(true);
                let flag = |on: bool| f64::from(u8::from(on));
                let grid = water.grid_constants(true);
                for (constants, whitecaps) in [(&constants[..], false), (&grid[..], water.whitecaps)] {
                    let read = |name| constant_of(constants, name).expect(name);
                    assert_eq!(read("WATER_RAIN_RINGS"), f64::from(water.rain_rings), "{:?}", tier.id);
                    assert_eq!(read("WATER_WHITECAPS"), flag(whitecaps), "{:?}: the sea's alone", tier.id);
                    assert_eq!(read("RAIN_RINGS"), flag(water.rain_rings > 0), "{:?}", tier.id);
                }
                (water.rain_rings, water.whitecaps, water.ring_layers(frame))
            })
            .collect();
        assert_eq!(shipped, [(3, true, 3), (3, true, 3), (1, true, 1), (0, false, 0)]);
        // The frame's layers bound the water's: a frame whose puddles walk none rings no water.
        assert_eq!(WaterSettings::default().ring_layers(0), 0);
        assert_eq!(WaterSettings::default().ring_layers(2), 2);
    }

    /// The storm's look comes in past half the sea's share (M6 H6): the rain preset's 0.45 draws as calm water does.
    #[test]
    fn the_storm_comes_in_past_half_the_seas_share() {
        for (share, storm) in [(0.0, 0.0), (0.45, 0.0), (0.5, 0.0), (0.75, 0.5), (1.0, 1.0), (2.0, 1.0)] {
            assert_eq!(storm_share(share), storm, "{share}");
        }
        assert_eq!(storm_share(f32::NAN), 0.0);
    }

    /// Running water's ride (M6 H3b) is a function of the shaders' clock alone, which a walk of 90 frames at 30 a
    /// second and one of 180 at 60 bring to one time (so the ride, read on the GPU, is the same: this shows the
    /// clock's wrap, not the renderer's frames); the two phases' shares add to 1 at every time, so the blend never
    /// dims, and each phase starts over where its share is 0.
    #[test]
    #[ignore = "needs a GPU"]
    fn running_water_rides_alike_at_two_frame_rates() {
        use sapphire_assets::material::shader_time;

        let text = shaders::ShaderFile::Water.compiled_in();
        let start = text.find("fn water_ride(").expect("water_ride");
        let end = text[start..].find("\n}\n").expect("its end") + start + 3;
        let expression = "vec4<f32>(water_ride(input.x, input.y, input.z, input.w, 0u), \
            water_ride(input.x, input.y, input.z, input.w, 1u))";
        let walk = |rate: u32, frames: u32| {
            let mut seconds = 1234.5f64;
            for _ in 0..frames {
                seconds += 1.0 / f64::from(rate);
            }
            shader_time(seconds)
        };
        let (thirty, sixty) = (walk(30, 90), walk(60, 180));
        assert_eq!(thirty, sixty, "the clock reached the same time");
        let flow = |time: f32| [time, 0.5, 2.5, 0.37];
        let rides =
            shaders::evaluate_on_gpu(&text[start..end], None, expression, &[flow(thirty), flow(sixty)]);
        assert_eq!(rides[0], rides[1]);
        let times: Vec<[f32; 4]> = (0..64).map(|step| flow(step as f32 * 0.0625)).collect();
        for (input, [ride, share, other_ride, other_share]) in
            times.iter().zip(shaders::evaluate_on_gpu(&text[start..end], None, expression, &times))
        {
            assert!((share + other_share - 1.0).abs() < 1e-5, "{input:?}");
            // Each rides at most half a cycle's reach either way: 2.5 m/s over 2 s.
            assert!(ride.abs() <= 2.5 + 1e-4 && other_ride.abs() <= 2.5 + 1e-4, "{input:?}");
            // A phase at its reach's end has no share: it starts over unseen.
            if ride.abs() > 2.4 {
                assert!(share < 0.05, "{input:?}: {share}");
            }
        }
    }

    /// The running-water phases' shader functions (M6 H3b), with the constants they read, for a test to evaluate.
    fn phase_functions() -> String {
        let text = shaders::ShaderFile::Water.compiled_in();
        let function = |name: &str| {
            let start = text.find(&format!("fn {name}(")).expect(name);
            let end = text[start..].find("\n}\n").expect("its end") + start + 3;
            &text[start..end]
        };
        let line = |name: &str| {
            let start = text.find(&format!("const {name}:")).expect(name);
            let end = text[start..].find('\n').expect("its end") + start + 1;
            &text[start..end]
        };
        [
            line("WATER_RIDE_STILL"),
            line("WATER_PHASE_JUMP"),
            line("WATER_CLOSE_LEAST"),
            "const WATER_FLOW_PHASES: u32 = 2u;\n",
            function("water_step"),
            function("water_ride"),
            function("water_rest"),
            function("water_close_reach"),
            function("water_phase_weight"),
            function("water_phase_close"),
            function("water_phase_jump"),
        ]
        .concat()
    }

    /// The water's functions `names`, as `water.wgsl` holds them, for a test to evaluate with the look on (M6 H8a).
    fn look_functions(names: &[&str]) -> String {
        let text = shaders::ShaderFile::Water.compiled_in();
        let constants = text.lines().filter(|line| line.starts_with("const WATER_"));
        let mut source = String::from("const WATER_LOOK: bool = true;\n");
        source.extend(constants.flat_map(|line| [line, "\n"]));
        for name in names {
            let start = text.find(&format!("fn {name}(")).expect(name);
            let end = text[start..].find("\n}\n").expect("its end") + start + 3;
            source.push_str(&text[start..end]);
        }
        source
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_still_reach_keeps_the_ribbons_direction_and_opposing_light_has_no_glint() {
        let source = look_functions(&["water_river_direction", "water_glint_distribution", "water_ggx"]);
        let results = shaders::evaluate_on_gpu(
            &source,
            None,
            "vec4<f32>(water_river_direction(input.xy, vec2<f32>(input.z, 0.0), vec2<f32>(0.0, 1.0),
                         vec2<f32>(0.0, 1.0), vec2<f32>(1.0, 0.0)),
                         water_glint_distribution(vec3<f32>(0.0, 1.0, 0.0), vec3<f32>(0.0, input.w, 0.0), 0.5),
                         water_ggx(1.0, 0.5))",
            &[[0.0, 0.0, 1.0, 0.0], [0.0, 0.0, -1.0, 1.0], [0.0, -1.0, 1.0, 1.0]],
        );
        for (row, direction) in results.iter().zip([Vec2::X, Vec2::X, Vec2::NEG_Y]) {
            assert!(Vec2::from_slice(row).abs_diff_eq(direction, 1e-5), "{row:?}");
        }
        assert_eq!(results[0][2], 0.0);
        assert!((results[1][2] - results[1][3]).abs() < 1e-4);
    }

    #[test]
    #[ignore = "needs a GPU"]
    fn a_ripple_beyond_the_image_keeps_the_probe_and_a_bend_behind_the_eye_keeps_the_pixel() {
        let text = shaders::ShaderFile::Reflections.compiled_in();
        let start = text.find("fn water_trace_coverage(").expect("coverage");
        let end = text[start..].find("\n}\n").expect("its end") + start + 3;
        let source = look_functions(&["water_bent_pixel"]) + &text[start..end];
        let projected = shaders::evaluate_on_gpu(
            &source,
            None,
            "vec4f(water_bent_pixel(input, vec2f(8), vec2f(4.5)), water_trace_coverage(input.xy, vec2f(8)), 0.0)",
            &[[1.61, 1.53, 0.0, -0.158], [0.5, 0.5, 0.0, 1.0], [0.9375, 0.5, 0.0, 0.0], [0.5, 0.0, 0.0, 1.0]],
        );
        assert_eq!(projected[0], [4.5, 4.5, 0.0, 0.0]);
        assert_eq!(projected[1], [6.0, 2.0, 1.0, 0.0]);
        assert_eq!(projected[2], [4.5, 4.5, 0.5, 0.0]);
        assert_eq!(projected[3][2], 0.0);
    }

    /// The ripples calm instead of glittering (M6 H8a): a noise octave's slope has no mean, so fading it out leaves the
    /// surface flat, not tilted; and what a pixel shows of it falls from all, where the pixel is small beside its
    /// cells, to nothing where it's as wide as three quarters of one, never rising in between.
    #[test]
    #[ignore = "needs a GPU"]
    fn ripples_fade_to_a_calm_surface_as_a_pixel_outgrows_them() {
        let source =
            look_functions(&["water_hash", "water_noise_slope", "water_octave", "water_ripple_octave"]);
        let slopes = |cells: f32| {
            let inputs: Vec<[f32; 4]> = (0..64 * 64)
                .map(|at| [(at % 64) as f32 * 0.37, (at / 64) as f32 * 0.37, cells, 0.0])
                .collect();
            let found = shaders::evaluate_on_gpu(
                &source,
                None,
                "vec4<f32>(water_ripple_octave(input.xy, 3u, input.z), 0.0, 0.0)",
                &inputs,
            );
            let count = found.len() as f32;
            let mean =
                found.iter().fold([0.0f32; 2], |sum, at| [sum[0] + at[0] / count, sum[1] + at[1] / count]);
            let strength = (found.iter().map(|at| at[0] * at[0] + at[1] * at[1]).sum::<f32>() / count).sqrt();
            (mean, strength)
        };
        let (mean, whole) = slopes(0.0);
        assert!(whole > 0.3, "the ripples' strength: {whole}");
        assert!(mean.iter().all(|mean| mean.abs() < 0.05 * whole), "no tilt left: {mean:?} of {whole}");
        let shown: Vec<f32> = (0..=20).map(|step| slopes(step as f32 * 0.05).1 / whole).collect();
        assert!(shown.windows(2).all(|pair| pair[1] <= pair[0] + 1e-5), "it only falls: {shown:?}");
        assert!(shown[4] > 0.999, "whole at a fifth of a cell: {shown:?}");
        assert!(shown[15..].iter().all(|&shown| shown == 0.0), "none past three quarters: {shown:?}");
    }

    /// A fall's foot keeps its foam at a distance (M6 H8b): over the ring where it lands, the foam a pixel 0.2, 0.5, 1
    /// and 2 m wide sees (200 m off at 1080 rows and a 60° view, and the low goldens' and a grazing pool's) has the
    /// mean a pixel 5 mm wide sees (5 m off) within a tenth (three twentieths at 2 m, where the softened edges' area
    /// tells), its broken pattern fading to its mean rather than to
    /// nothing, its spread falling as it does; the core whole close and at 0.2 m; and up close the pattern breaks the
    /// ring.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_falls_foot_keeps_its_foams_mean_from_close_to_far() {
        let source = look_functions(&[
            "water_step",
            "water_octave",
            "water_hash",
            "water_value_noise",
            "water_foot_foam",
        ]);
        let foam = |footprint: f32| {
            // The foot 10 m wide, its foam reaching 3 m downstream: 12 m across by 4.6 m along, the noise read at eight
            // places a ring apart so its own mean is the noise's.
            let inputs: Vec<[f32; 4]> = (0..8 * 120 * 46)
                .map(|at| {
                    let (place, x, y) = (at / (120 * 46), at % 120, at / 120 % 46);
                    [
                        -6.0 + x as f32 * 0.1 + 0.05,
                        -0.6 + y as f32 * 0.1 + 0.05,
                        footprint,
                        place as f32 * 13.7,
                    ]
                })
                .collect();
            let found = shaders::evaluate_on_gpu(
                &source,
                None,
                "vec4<f32>(water_foot_foam(input.xy, 5.0, 3.0, \
                 water_value_noise((input.xy + vec2<f32>(input.w, 0.0)) * vec2<f32>(0.9, 0.35), 17u), input.z), \
                 0.0, 0.0, 0.0)",
                &inputs,
            );
            let count = found.len() as f32;
            let mean = found.iter().map(|at| at[0]).sum::<f32>() / count;
            let spread = (found.iter().map(|at| (at[0] - mean).powi(2)).sum::<f32>() / count).sqrt();
            let r =
                |input: &[f32; 4]| (input[0] / 5.0).hypot(input[1] / if input[1] > 0.0 { 3.0 } else { 0.6 });
            let core =
                found.iter().zip(&inputs).filter(|(_, input)| r(input) < 0.25).all(|(at, _)| at[0] > 0.99);
            (mean, spread, core)
        };
        let (close, close_spread, close_core) = foam(0.005);
        let (_, _, far_core) = foam(0.2);
        assert!(close > 0.1 && close_core && far_core, "foam {close}, its core whole near and at 0.2 m");
        let mut spread = close_spread;
        // Within a tenth to a metre; at 2 m within three twentieths, the softened edges' area growing with their
        // radius (0.18 to 0.2).
        for (footprint, within) in [(0.2, 0.1), (0.5, 0.1), (1.0, 0.1), (2.0, 0.15)] {
            let (far, far_spread, _) = foam(footprint);
            assert!(
                (far - close).abs() <= within * close,
                "its mean {close} near, {far} at a {footprint} m pixel"
            );
            assert!(far_spread <= spread + 1e-3, "its spread grows at a {footprint} m pixel: {far_spread}");
            spread = far_spread;
        }
        assert!(close_spread > spread * 1.5, "broken near: {close_spread} against {spread} at 2 m");
    }

    /// A fall's sheet keeps its cover at a distance (M6 H8b): where its gaps open below 0.08, 0.35 and 0.62 of its
    /// threads' noise (the lip, the middle, the foot), the share pixels 5 mm and 7 cm wide cover (up close, and where
    /// the fine layer has faded and the coarse still shows) is within a tenth of the share a pixel 1 m wide covers, so
    /// a far sheet neither turns solid at the top nor empty at the foot. The threads are `water_sheet_threads`', as
    /// the sheet reads them: one layer and two, at a phase's peak (weights 1 and 0) and at the even crossfade, each
    /// layer's noise the phases' weighted mean, its spread `water_phases_spread`'s, as `water_ridden_spread` takes it.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_falls_sheet_keeps_its_cover_from_close_to_far() {
        let source = look_functions(&[
            "water_step",
            "water_octave",
            "water_hash",
            "water_value_noise",
            "water_sheet_threads",
            "water_sheet_cover",
            "water_phases_spread",
        ]) + "
fn ride(at: vec2<f32>, salt: u32, weights: vec2<f32>) -> vec2<f32> {
    let noise = weights.x * water_value_noise(at, salt) + weights.y * water_value_noise(at + vec2<f32>(17.3, 5.9), salt + 1u);
    return water_phases_spread(noise, weights.x + weights.y, dot(weights, weights));
}
";
        let cover = |gaps: f32, footprint: f32, layers: u32, weights: [f32; 2]| {
            let inputs: Vec<[f32; 4]> = (0..200 * 200)
                .map(|at| {
                    [(at % 200) as f32 * 0.093 + 0.01, (at / 200) as f32 * 0.271 + 0.02, gaps, footprint]
                })
                .collect();
            let w = format!("vec2<f32>({:?}, {:?})", weights[0], weights[1]);
            let found = shaders::evaluate_on_gpu(
                &source,
                None,
                &format!(
                    "vec4<f32>(water_sheet_cover(water_sheet_threads(ride(input.xy * WATER_SHEET_THREADS.xy, 41u, {w}), \
                     ride(input.xy * WATER_SHEET_THREADS.zw, 43u, {w}), water_octave(input.w * WATER_SHEET_THREADS.z), \
                     {layers}u), input.z, water_octave(input.w * WATER_SHEET_THREADS.x)), 0.0, 0.0, 0.0)"
                ),
                &inputs,
            );
            found.iter().map(|at| at[0]).sum::<f32>() / found.len() as f32
        };
        let mut found = Vec::new();
        for layers in [1, 2] {
            for weights in [[1.0, 0.0], [0.5, 0.5]] {
                for gaps in [0.08, 0.35, 0.62] {
                    let far = cover(gaps, 1.0, layers, weights);
                    let near = [0.005, 0.07].map(|footprint| cover(gaps, footprint, layers, weights));
                    found.push((layers, weights, gaps, near, far));
                }
            }
        }
        for &(layers, weights, gaps, near, far) in &found {
            assert!(
                near.iter().all(|close| (far - close).abs() <= 0.1),
                "{layers} layers, weights {weights:?}, gaps at {gaps}: cover {near:?} near, {far} far; all {found:?}"
            );
            assert!(near[0] < 1.0 || gaps < 0.1, "gaps at {gaps} open up close: {near:?}");
        }
    }

    /// Slow running water never pops (M6 H3b): at every speed up to a running river's, from at rest through the
    /// slowest the crossfade shows, a 1/256 s step moves the blended pattern by at most three times what the current
    /// carries it in that step (the step's ride, and a phase starting over at a share of at most a step's), so no
    /// phase starting over shows; and below `WATER_RIDE_STILL` the two phases read one pattern, apart by at most
    /// their jump and a whole reach, both closing with the speed, so at rest they're one.
    #[test]
    #[ignore = "needs a GPU"]
    fn slow_running_water_never_pops_as_a_phase_starts_over() {
        let source = phase_functions();
        let offset = |phase: u32| {
            format!(
                "vec2<f32>(0.0, -water_ride(input.x, input.y, input.z, input.w, {phase}u).x) + \
                 water_phase_jump(water_phase_close(input.z, 1.0), {phase}u)"
            )
        };
        let offsets = format!("vec4<f32>({}, {})", offset(0), offset(1));
        let weights = "vec4<f32>(water_phase_weight(water_ride(input.x, input.y, input.z, input.w, 0u)), \
            water_phase_weight(water_ride(input.x, input.y, input.z, input.w, 1u)), 0.0, 0.0)";
        let (rate, step, still, jump) = (0.5f32, 1.0f32 / 256.0, 0.25f32, [1.37f32, 2.61]);
        for speed in [0.0f32, 0.0625, 0.125, 0.2, 0.25, 1.0, 2.5] {
            let inputs: Vec<[f32; 4]> = (0..1024).map(|at| [at as f32 * step, rate, speed, 0.37]).collect();
            let places = shaders::evaluate_on_gpu(&source, None, &offsets, &inputs);
            let shares = shaders::evaluate_on_gpu(&source, None, weights, &inputs);
            for at in 1..inputs.len() {
                let (before, after) = (places[at - 1], places[at]);
                let moved = |phase: usize| {
                    let at = 2 * phase;
                    (after[at] - before[at]).hypot(after[at + 1] - before[at + 1])
                };
                // A phase moves by its ride's step, or starts over, jumping its reach (speed / rate), at a share of
                // at most a step's (2 rate step): never more than twice the step's ride on top.
                let pop: f32 =
                    (0..2).map(|phase| shares[at - 1][phase].min(shares[at][phase]) * moved(phase)).sum();
                assert!(pop <= 3.0 * speed * step + 1e-4, "{speed} m/s at {:?}: {pop}", inputs[at]);
            }
            if speed < still {
                let close = (jump[0].hypot(jump[1]) / still + 1.0 / rate) * speed + 1e-4;
                for (input, place) in inputs.iter().zip(&places) {
                    let apart = (place[2] - place[0]).hypot(place[3] - place[1]);
                    assert!(apart <= close, "{speed} m/s at {input:?}: {apart} m apart");
                }
            }
        }
    }

    /// A river coming to rest keeps its phases' patterns whole (M6 H3b): through its rest reach, for the nature
    /// river's 0.65 m/s over 24 m, a 3 m/s river over 24 m, 2 m/s over the 12 m least rest past a fall, a slow
    /// river's 1.2 m/s over its 6 m least, and short rivers with no fall resting over half the way to their lake,
    /// 1.5 m/s over 9.2 m and 1 m/s over 5 m, the second phase's jump closing stretches its pattern along the river
    /// by at most 0.35 of a metre a metre, and each phase's pattern where it shows, its ride's own slowing too, never
    /// folds or squeezes past 0.4, at several times. The jump closes by its closing reach's share, which eases over
    /// 12 m at the least; closing it by the rested speed, which falls below 0.25 m/s over a few metres, would warp
    /// the nature river's by 0.42 and fold a fast river's, and closing it over a short rest would fold a short one's.
    #[test]
    #[ignore = "needs a GPU"]
    fn a_rivers_phases_keep_their_pattern_as_it_comes_to_rest() {
        let source = phase_functions()
            + "fn place_of(v: f32, time: f32, base: f32, reach: f32, phase: u32) -> vec2<f32> {
    let kept = water_rest(vec2<f32>(100.0 - reach, 100.0), v);
    let ride = water_ride(time, 0.5, base * kept, 0.37, phase);
    let closing = water_rest(water_close_reach(vec2<f32>(100.0 - reach, 100.0)), v);
    let jump = water_phase_jump(water_phase_close(base, closing), phase);
    return vec2<f32>(v - ride.x + jump.y, water_phase_weight(ride));
}
";
        let expression = "vec4<f32>(place_of(input.x, input.y, input.z, input.w, 0u), \
            place_of(input.x, input.y, input.z, input.w, 1u))";
        let jump = "vec4<f32>(water_phase_jump(water_phase_close(input.z, \
            water_rest(water_close_reach(vec2<f32>(100.0 - input.w, 100.0)), input.x)), 1u).y, 0.0, 0.0, 0.0)";
        let step = 1.0f32 / 32.0;
        // The nature river; fast water over 24 m and the least past a fall; a slow river's least past a fall, 6 m;
        // and short rivers with no fall, resting over half the way to their lake: the zone test's brook, 9.2 m, and
        // a 10 m river, 5 m.
        for (base, reach) in
            [(0.65f32, 24.0f32), (3.0, 24.0), (2.0, 12.0), (1.2, 6.0), (1.5, 9.2), (1.0, 5.0)]
        {
            for time in [0.0f32, 0.55, 1.1, 1.7] {
                let first = 100.0 - reach.max(12.0) - 2.0;
                let inputs: Vec<[f32; 4]> = (0..((reach.max(12.0) + 3.0) / step) as u32)
                    .map(|at| [first + at as f32 * step, time, base, reach])
                    .collect();
                let places = shaders::evaluate_on_gpu(&source, None, expression, &inputs);
                let jumps = shaders::evaluate_on_gpu(&source, None, jump, &inputs);
                for at in 1..inputs.len() {
                    let warp = ((jumps[at][0] - jumps[at - 1][0]) / step).abs();
                    assert!(
                        warp <= 0.35,
                        "{base} m/s over {reach} m at {:?}: the jump warps by {warp}",
                        inputs[at]
                    );
                    let (before, after) = (places[at - 1], places[at]);
                    for phase in [0, 2] {
                        // Where a phase shows: a phase starting over has no share and may jump.
                        if before[phase + 1].min(after[phase + 1]) < 0.05 {
                            continue;
                        }
                        let stretch = (after[phase] - before[phase]) / step;
                        assert!(
                            (0.4..=1.7).contains(&stretch),
                            "{base} m/s over {reach} m at {:?}, phase {}: {stretch}",
                            inputs[at],
                            phase / 2,
                        );
                    }
                }
            }
        }
    }

    /// The shader's running-water constants are the renderer's and the river cook's (M6 H3b): its falls, the rapids'
    /// thresholds, the score a site is kept at and a fall's foot band, so the drawn foam and the cooked sites agree,
    /// and a river's rest starts past the foam it draws.
    #[test]
    fn the_shaders_running_water_constants_are_the_cooks() {
        use sapphire_zone::water::river::{
            FLOW_JOIN_LEAST, FOOT_BAND, FOOT_SHARE, RAPIDS_DEEP, RAPIDS_FAR, RAPIDS_FAST, RAPIDS_MIN,
            RAPIDS_NEAR, RAPIDS_SHALLOW, RAPIDS_SLOW,
        };
        let source = shaders::ShaderFile::Water.compiled_in();
        for constant in [
            format!("const WATER_MAX_FALLS: u32 = {MAX_FALLS}u;"),
            format!("const WATER_RAPIDS_SLOW: f32 = {RAPIDS_SLOW:?};"),
            format!("const WATER_RAPIDS_FAST: f32 = {RAPIDS_FAST:?};"),
            format!("const WATER_RAPIDS_DEEP: f32 = {RAPIDS_DEEP:?};"),
            format!("const WATER_RAPIDS_SHALLOW: f32 = {RAPIDS_SHALLOW:?};"),
            format!("const WATER_RAPIDS_FAR: f32 = {RAPIDS_FAR:?};"),
            format!("const WATER_RAPIDS_NEAR: f32 = {RAPIDS_NEAR:?};"),
            format!("const WATER_RAPIDS_KEPT: f32 = {RAPIDS_MIN:?};"),
            format!("const WATER_FOOT_BAND: f32 = {FOOT_BAND:?};"),
            format!("const WATER_FOOT_SHARE: f32 = {FOOT_SHARE:?};"),
            format!("const WATER_CLOSE_LEAST: f32 = {FLOW_JOIN_LEAST:?};"),
            format!("falls: array<vec4<f32>, {MAX_FALLS}>,"),
        ] {
            assert!(source.contains(&constant), "{constant}");
        }
    }

    #[test]
    fn the_ring_includes_event_constants_are_the_renderers() {
        let source = shaders::ShaderFile::Rings.compiled_in();
        for constant in [
            format!("const EVENT_RING_SPEED: f32 = {RING_EVENT_SPEED:?};"),
            format!("const EVENT_RING_LIFE: f32 = {RING_EVENT_LIFE:?};"),
            format!("const EVENT_RING_HALF_WIDTH: f32 = {RING_EVENT_HALF_WIDTH:?};"),
            format!("const EVENT_RING_WIDENING: f32 = {RING_EVENT_WIDENING:?};"),
        ] {
            assert!(source.contains(&constant), "{constant}");
        }
        let water = shaders::ShaderFile::Water.compiled_in();
        assert!(water.contains(&format!("events: array<WaterRingEvent, {MAX_RING_EVENTS}>,")));
        assert_eq!(size_of::<GpuRingEvents>(), 32 + 32 * MAX_RING_EVENTS);
    }

    /// The events' disc (M6 H6c) holds every ring they raise: a point just past an event's reach, on the side away
    /// from the disc's centre, lies outside its ring's packet by `rings.wgsl`'s test, and inside the disc; none at all
    /// is an empty disc.
    #[test]
    fn the_ring_events_disc_holds_every_ring() {
        assert_eq!(ring_events_reach(&[]), [0.0; 4]);
        let event = |x: f32, z: f32, age: f32, size: f32| RingEvent {
            at: Vec3::new(x, 0.3, z),
            age,
            size,
            strength: 1.0,
            ..RingEvent::default()
        };
        let events = [
            event(1.0, -2.0, 0.0, 1.0),
            event(-3.5, 0.5, 1.2, 1.4),
            event(0.2, 4.0, 1.99, 0.6),
            event(2.5, 2.5, 3.0, 0.05),
            event(-1.0, -1.0, -0.5, 1.0),
        ];
        let [x, z, radius, w] = ring_events_reach(&events);
        assert_eq!(w, 0.0);
        let centre = Vec2::new(x, z);
        for event in &events {
            let at = Vec2::new(event.at.x, event.at.z);
            let reach = event.reach();
            // `event_ring`'s packet: nothing at or past its crest's spread and its half width.
            let [.., age, _, _, _, size] = event.gpu();
            let age = age.clamp(0.0, RING_EVENT_LIFE);
            let edge =
                size * RING_EVENT_SPEED * age + size * (RING_EVENT_HALF_WIDTH + RING_EVENT_WIDENING * age);
            assert!((reach - edge).abs() < 1e-5, "{event:?}: {reach} against {edge}");
            let out = if at == centre { Vec2::X } else { (at - centre).normalize() };
            assert!((at + out * reach).distance(centre) < radius, "{event:?} within {radius}");
        }
    }

    #[test]
    fn the_tiers_draw_32_32_16_and_8_ring_events() {
        let table = crate::quality::TierTable::shipped();
        let counts: Vec<usize> =
            table.tiers().iter().map(|tier| tier.render_settings().water.ring_event_count()).collect();
        assert_eq!(counts, [32, 32, 16, 8]);
        let constants = WaterSettings { ring_events: 8, ..WaterSettings::default() }.constants(true);
        assert_eq!(constant_of(&constants, override_constant::RING_EVENTS), Some(8.0));
        let off = WaterSettings { ring_events: 0, ..WaterSettings::default() };
        assert_eq!(constant_of(&off.constants(true), override_constant::RING_EVENTS), Some(0.0));
        assert!(WaterSettings { ring_events: 33, ..WaterSettings::default() }.validate().is_err());
    }

    /// The caustics (M6 H4): a dive pass on the desktops, through the surface alone on Mobile-High, none on
    /// Mobile-Low; the dive only over the scene prepass's depth.
    #[test]
    fn the_desktops_dive_and_mobile_high_shows_caustics_through_the_surface() {
        let table = crate::quality::TierTable::shipped();
        let tiers: Vec<_> = table
            .tiers()
            .iter()
            .map(|tier| {
                let settings = tier.render_settings();
                let shows = constant_of(&settings.water.constants(true), override_constant::CAUSTICS);
                (settings.water.caustics, shows, settings.water.dives(settings.temporal))
            })
            .collect();
        assert_eq!(
            tiers,
            [
                (WaterCaustics::Dive, Some(1.0), true),
                (WaterCaustics::Dive, Some(1.0), true),
                (WaterCaustics::Surface, Some(1.0), false),
                (WaterCaustics::Off, Some(0.0), false),
            ]
        );
        let dive = WaterSettings { caustics: WaterCaustics::Dive, ..WaterSettings::default() };
        assert!(dive.dives(true) && !dive.dives(false));
        assert!(!WaterSettings { scene_depth: false, ..dive }.dives(true));
    }

    /// Caustics by day from a sun over the horizon alone, by its own height, never the moon's (M6 H4).
    #[test]
    fn the_sun_gathers_by_day_alone() {
        let toward = |height: f32| -Vec3::new((1.0 - height * height).sqrt(), height, 0.0);
        let packet = |day_night: f32, height: f32, intensity: f32| {
            let mut packet = crate::FramePacket { day_night, ..Default::default() };
            packet.celestial.sun.direction = toward(height);
            packet.sun.direction = toward(height);
            packet.sun.color = Vec3::ONE;
            packet.sun.intensity = intensity;
            packet
        };
        assert_eq!(sun_gathers(&packet(0.0, 0.8, 1.0)), 1.0);
        let low = sun_gathers(&packet(0.5, 0.2, 1.0));
        assert!((low - 0.25).abs() < 1e-6, "half up its rise, half way to night: {low}");
        assert_eq!(sun_gathers(&packet(1.0, 0.8, 1.0)), 0.0, "at night");
        assert_eq!(sun_gathers(&packet(0.0, 0.04, 1.0)), 0.0, "on the horizon");
        assert_eq!(sun_gathers(&packet(0.0, 0.8, 0.0)), 0.0, "with no light");
        assert_eq!(sun_gathers(&packet(f32::NAN, 0.8, 1.0)), 0.0);
        // A storm takes them as it grows, from half the sea's share, with no step on the way, and the whole of one all.
        let storm = |sea: f32| sun_gathers(&crate::FramePacket { sea, ..packet(0.0, 0.8, 1.0) });
        assert_eq!((storm(STORM_FROM), storm(0.75), storm(1.0)), (1.0, 0.5, 0.0));
        let grows: Vec<f32> = (0..=200).map(|i| storm(i as f32 / 200.0)).collect();
        assert!(grows.windows(2).all(|pair| (0.0..0.0101).contains(&(pair[0] - pair[1]))), "{grows:?}");
        // After sunset the key is the moon's, high, while the night is still coming in.
        let mut dusk = packet(0.7, -0.2, 1.0);
        dusk.sun.direction = toward(0.8);
        dusk.celestial.moon.direction = toward(0.8);
        assert_eq!(sun_gathers(&dusk), 0.0, "the moon gathers none");
    }

    /// The dive's light under its bound leaves every half float the scene's colour holds as it was, whether the blend
    /// adds in half floats or in single ones (M6 H4c), so the pixels that skip the pattern draw the same bytes; and
    /// the shader's bound is this one.
    #[test]
    fn the_dive_light_under_its_bound_leaves_the_colour_as_it_was() {
        use half::f16;
        // `water_caustics.wgsl`'s `CAUSTIC_UNSEEN`, bounding the light from above with the pattern at its brightest.
        const UNSEEN: f32 = 1.0 / 8192.0;
        let source = shaders::ShaderFile::WaterCaustics.compiled_in();
        assert!(source.contains("const CAUSTIC_UNSEEN: f32 = 1.0 / 8192.0;"));
        // The light at the bound, as the fragment's output holds it in the half-float target.
        let light = f16::from_f32(UNSEEN);
        let mut checked = 0;
        for bits in 0..0x7c00u16 {
            let colour = f16::from_bits(bits);
            // `DIVE_BLEND`: the source times the colour, plus the colour.
            let single = f16::from_f32(light.to_f32() * colour.to_f32() + colour.to_f32());
            let product = f16::from_f32(light.to_f32() * colour.to_f32());
            let in_half = f16::from_f32(product.to_f32() + colour.to_f32());
            assert_eq!((single.to_bits(), in_half.to_bits()), (bits, bits), "{colour}");
            checked += 1;
        }
        assert_eq!(checked, 31_744, "every finite half float from 0 up");
    }

    /// The pattern's phases and drifts end the clock's hour where they began, and the lean is Snell's (M6 H4).
    #[test]
    fn the_caustics_meet_themselves_as_the_clock_wraps() {
        let source = shaders::ShaderFile::Water.compiled_in();
        assert!(source.contains(&format!("const WATER_IOR: f32 = {:?};", CausticFrame::IOR)));
        let sun = Vec3::new(0.6, 0.8, 0.0);
        let period = sapphire_assets::material::SHADER_TIME_PERIOD;
        let (start, end) = (CausticFrame::new(0.0, sun), CausticFrame::new(period, sun));
        assert_eq!(start, end);
        assert_eq!((start.waves, start.drifts), ([0.0; 4], [0.0; 10]));
        let refracted = (0.6_f32 / CausticFrame::IOR).asin().tan();
        assert!((start.lean[0] - refracted).abs() < 1e-5 && start.lean[1] == 0.0, "{:?}", start.lean);
        let later = CausticFrame::new(5.0, sun);
        assert!((later.drifts[0] - 0.5).abs() < 1e-6 && (later.drifts[2] + 0.4).abs() < 1e-6, "{later:?}");
        assert_eq!(CausticFrame::new(f64::NAN, sun), start);
    }

    #[test]
    fn a_body_holds_its_first_falls() {
        let fall = |at: f32| WaterFall { along: [at, at + 3.0], width: [8.0, 10.0] };
        let many: Vec<WaterFall> = (0..6).map(|index| fall(index as f32 * 10.0)).collect();
        let held = WaterFalls::new(&many);
        assert_eq!(held.as_slice(), &many[..MAX_FALLS]);
        assert_eq!(held.gpu()[1], [10.0, 13.0, 8.0, 10.0]);
        assert!(WaterFalls::new(&[]).as_slice().is_empty());
    }

    #[test]
    fn scene_depth_is_read_only_where_the_prepass_runs() {
        let read =
            |settings: WaterSettings, prepass| constant_of(&settings.constants(prepass), "WATER_SCENE_DEPTH");
        assert_eq!(read(WaterSettings::default(), true), Some(1.0));
        assert_eq!(read(WaterSettings::default(), false), Some(0.0));
        assert_eq!(read(WaterSettings { scene_depth: false, ..WaterSettings::default() }, true), Some(0.0));
    }
}
