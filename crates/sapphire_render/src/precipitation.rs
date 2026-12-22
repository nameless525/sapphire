//! Falling rain, snow, hail and dust, and the shelter they fall past (M6 W6 and Y5, spec §5.12 and §5.21).
//!
//! # What falls
//!
//! The packet's [`PrecipitationFrame`] holds the weather frame's layers (`WeatherFrame::precipitation`, at most
//! [`MAX_LAYERS`], each a kind, a density, a size and a speed against the kind's look), resolved by the stage
//! (R4). Each layer the renderer can draw is **one instanced draw** of `precipitation.wgsl` (in a blend, two
//! with far sheets, below), its kind by the draw's own uniform, so a transition from rain to snow is two draws
//! through the one pipeline. A drop is four vertices and a hash: its slot's cycle picks where it starts in a box
//! about the camera (N8a's `procedural_particles.wgsl`: the hash and the wrap), it falls and drifts in the
//! frame's wind (Y1's `wind.wgsl`, sampled once a drop where it falls: the global wind, its turbulence and the
//! volumes the tier's GPU takes, `WindSettings::volumes`) for one fall through the box, and is born elsewhere,
//! so the wind bends the rain in closed form without any drop leaping as a gust swells. The box wraps the
//! world's drops through it: moving the camera moves none of them, and a drop is a function of the frame's time
//! and its eye alone, nothing kept between frames. Rain draws as streaks along its fall; snow as soft flakes
//! that flutter; hail as small bright pellets that fall fast and hop once off what they land on (one
//! closed-form hop from the moment they landed); dust as a slow haze of soft motes led by the wind, its opacity
//! building with its density.
//!
//! **Curl (M6 Y5, `PRECIP_CURL`):** a drop is displaced by its kind's share of N8a's ABC flow at where it
//! falls (`KindLook::curl`: snow and dust most, rain least), the flow's cells drifting with the frame's time
//! and its reach scaled by the field's turbulence, so calm air curls nothing; a displacement, not a speed, so
//! no drop leaps. **Far sheets (M6 Y5):** behind the box, a few large veils of the layer's kind facing the
//! camera, from 30 to 150 m, their pattern scrolled along the fall and carried around the eye by the wind (the
//! phases the CPU sums a frame, `SheetPhase`, which a tier change sets back), fading in with the layer's
//! density past a quarter and out where the shelter stands over them: farthest first, and every layer's sheets
//! before any layer's drops (M6 Y6), so in a blend of two kinds the later layer's sheets never veil the earlier
//! layer's drops. The frame's only layer draws its sheets as the first instances of its one draw, under its
//! drops, as Y5's did. In a blend, a layer with sheets draws them through its own uniform, then its drops in a
//! draw of their own through a copy of its uniform that names no sheets, so they keep their index and their hash
//! with no draw starting its instances past 0 (which the iOS Simulator can't, as `ui.wgsl` says): one more
//! draw a layer with sheets, in a blend only.
//!
//! **Far sheets in one draw (M6 Y5c).** After the resolve a layer's sheets draw through a pipeline of their own
//! (`vs_precipitation_sheets`), `SHEET_GROUP` sheets an instance (the desktops' three in one), every layer's before
//! every layer's drops, which draw through the drops' pipeline by their uniform's copy, as in a blend. A layer's
//! sheets are one quad scaled about the eye: each centred on the eye's level, as tall as its distance times
//! `PRECIPITATION_SHEET_HEIGHT` and as wide as the view at its distance plus 4 m, so a farther one is the nearest
//! scaled by the ratio of their distances but a little narrower in the view. An instance rasterizes its group's
//! nearest quad, as its own quad drew, and each pixel finds the farther ones by that ratio: its height on each the
//! same, its place across each the nearest's times a ratio of half widths, its depth the nearest's times the ratio
//! of distances, and no pixel of a farther one outside the nearest's. So each pixel gathers the scene's depth once
//! where three quads gathered it three times, reads each sheet's pattern and shelter as each quad's fragment did, and
//! blends them farthest first into one blend, where three quads rounded the frame to half floats at each: a pixel
//! only the nearest sheet covers gives its light and alpha to the bit, one where two or three overlap the same sum
//! rounded once. A farther sheet's light, fogged at its four corners as its quad's was, is handed on flat (four
//! corners and its place, sixteen values a sheet) and laid over its quad's two triangles as the rasterizer laid it;
//! the places, the same over a group, are flat too, never found again a pixel. The main pass (the phones, and
//! `--aa msaa`) still draws a quad a sheet: it has no scene depth to test the farther sheets against, and its
//! depth test hides each quad by its own depth. [`PrecipitationSettings::fused_sheets`] off (the `precip-sheets`
//! probe's arm, `--precipitation-sheets quads`) draws the quads after the resolve too, as before Y5c.
//!
//! **The streaks from a table (M6 Y5e).** Rain's and hail's far sheets draw streaks: each column around a sheet's
//! ring is a dashed line set across and along by two draws from its key, a hash of the kind's seed, the sheet and the
//! column, which every pixel of every sheet hashed again for each of the two carries, four hashes each. Nothing but
//! the kind's seed, which never changes, moves them, so each streaking kind keeps the two hashes its columns' draws
//! take their 24 bits from in a table of its own (the first three sheets' first 512 columns, `STREAK_SHEETS` and
//! `STREAK_COLUMNS`, 12 KiB, a uniform at binding 13 the draw selects by a dynamic offset a kind), written once as the
//! draw is made: a pixel reads its column's pair in place of the four hashes, integers the CPU hashes alike, and makes
//! them draws as it made the hash's, so its bits are the hash's (a table of the draws themselves moved Metal's
//! streaks by an ulp). It hashes past the table (a fourth sheet and on, which no tier draws, as the test
//! `a_kinds_streak_table_holds_its_columns_draws_as_the_shader_reads_them` holds the tiers' most at `STREAK_SHEETS`,
//! or a column past its stride). [`PrecipitationSettings::sheet_streaks`] picks it through the pipeline constant
//! `PRECIPITATION_SHEET_TABLE`, every tier's; [`SheetStreaks::Hash`] (the probes' arm, `--sheet-streaks hash`) hashes
//! as before.
//!
//! How much a tier draws is `tiers.ron`'s ([`PrecipitationSettings`]): drops a layer at its full density
//! (8,000, 6,000, 3,000 and 1,200, Mobile-Low without splashes or hops), of which a layer draws its density's
//! share; far sheets a layer (3, 3, 2 and 1); and whether drops curl (all but Mobile-Low). The
//! [`PrecipitationKinds::RainSnow`] arm is W6's draw but for M6 Z3's fixes: no hail, dust, sheets or curl. Since
//! M6 Z3's review a layer's seed and its `SheetPhase` go by its kind, never its slot, so a change of kinds
//! ending or turned back moves no layer; a drop's fall is a phase the CPU sums in `f64` over whole cycles, so a
//! change of speed changes its rate and never its place; and the tier's splashes are the pipeline constant
//! `PRECIPITATION_SPLASHES` (pillar 15), so a layer packs the same on every tier.
//!
//! # Where it draws
//!
//! **Under temporal AA, after the resolve,** beside the effects and never in the history: the renderer's one
//! predicate for drawing there (`draws_after_resolve`, M6 F6's `vfx::AfterResolveTargets`) holds on a frame
//! with drops, so a frame with rain and no effects still gets a frame other than the history to draw on. It
//! draws unjittered over that frame after the effects, testing depth by hand against the scene prepass's. Since
//! M6 Y5c it draws in the one render pass every draw after the resolve shares ([`crate::after_resolve`]).
//! **Without it** (the phones, and `--aa msaa`), at the end of the main pass after the effects, against its
//! depth. Each renderer builds the one of the two its antialiasing draws through.
//!
//! **Fog volumes (M6 V17).** A drop takes the fog at its own depth per vertex, the frame's fog volumes and the water's
//! fog included: both its pipelines take the fogged pipelines' constants when those do
//! (`PrecipitationDraw::set_fog`), so rain in mist pales into it with the trees. A far sheet takes the fog at its four
//! corners alone, far off the screen, with or without volumes: against the fog at each pixel it is up to 7 codes off
//! in rain, 13 in snow and 23 in dust in a bank, where without one it was already 6, 9 and 31.
//!
//! **Over froxel fog's grid (M6 V14b),** on a frame that lights it, a drop covers what's behind it, and so the
//! share of the light the grid's composite added in front of it: it draws through a second pipeline, whose
//! `fs_precipitation_froxels` adds the light the grid gathered in front of each pixel to the drop's own depth for the
//! share it covers (`froxel_lookup.wgsl`; the `froxels` module's "Lookups"), its group 3 the grid's gathered texture
//! and sampler. Built where the renderer's froxel pipelines are (a load that declares froxels, or the first frame
//! that lights the grid); every other frame draws through the one pipeline as before.
//!
//! # The shelter
//!
//! A zone that may rain or snow cooks a shelter tile for each cell (`sapphire_zone::shelter`): the height of
//! the highest static occluder over each texel, 0.5 m texels on the desktop cook and 1 m on the mobile one.
//! The stage lays the resident cells' tiles into one map about the camera, a [`ShelterMap`], and the renderer
//! keeps it in one `R16Uint` texture, re-uploaded only when the stage hands it a new map. A drop below the
//! occluder's height, one step back up its slant, collapses; rain lands as a splash on the occluder's top for
//! its first moments past it. `frame.wgsl`'s `shelter_height` and `shelter_exposure` are how every reader of
//! the exposure reads it (W7's rain on surfaces, W9's wet characters, G4's and V5's snow): they bind
//! the renderer's shelter texture and its place (`ShelterTexture::{view, place}`) as they like. With no map,
//! everything is open.
//!
//! **The surfaces' filtered read in one gather (M6 V5d, [`ShelterRead`]).** `shelter_open`, the exposure the rain's
//! surfaces, water's rings and the cover read through four texels about a point, takes the four in one
//! `textureGather` through the world's frame group's nearest sampler, in place of four loads: the same texels (the
//! gather's coordinate is the corner they share, half a texel from either edge of the footprint), the same masks for
//! texels off the map (which the gather reads clamped to its edge and the filter takes as open, as the loads left
//! them unread), comparisons and weights, so the same exposure to the bit, which a GPU test holds at points across the
//! map, on its edges and off it. By override constant (`SHELTER_GATHER`), on by default, so no pipeline is built with
//! another constant for it and every tier gathers; [`ShelterRead::Loads`], only a dev sandbox's `--shelter-read
//! loads`, builds the readers with it off to price it. That constant rides the receivers' constants
//! ([`RenderSettings::shelter_read`](crate::RenderSettings::shelter_read)), which every reader of the shelter takes
//! (the environment's, foliage's, terrain's, ice's and water's pipelines); the footprints' stamps (the effects'
//! `vfx_decal.wgsl`) take none of them and gather under either. The falling weather's own reads (`shelter_height`,
//! one texel at a time) are unchanged.
//!
//! # The water
//!
//! **A drop ends at the water's surface (M6 H6b).** The stage lays the zone's bodies' rest surfaces about the camera
//! into a second map in the shelter's encoding (`sapphire_stage`'s water window: 64 m a side at 1 m texels, from each
//! body's shape as the swim and the water twin read it, open where none lies), and the renderer keeps it in a texture
//! of its own that only these draws bind (binding 12, the vertex stage). A drop whose lowest point lies under the
//! surface at its column, where no roof stands over the water, collapses whole, with no splash: the water's own rain
//! rings (M6 H6) stand for it. A moving surface ends drops at its rest height, up to its waves' amplitude off the
//! drawn surface, which a thin streak over a storm's grey sea doesn't show. The far sheets stand past the map and
//! take none of it. **None falls with the camera under the surface** (the packet's `underwater`, the eye below its
//! surface): the frame draws no layer, the rain over the surface seen from below and the far sheets dropped with
//! the drops; with the eye over it, within the waterline's reach, it falls as ever.
//!
//! **By override constant** (`PRECIPITATION_WATER`), set where the pipelines take the water's fog
//! (`FOG_UNDER_WATER`, M6 W4 and V17), which a load that declares water or a sea, or the first frame under water,
//! gives them: no pipeline is added, and a zone without water builds them as before and pays nothing but the 2-byte
//! stand-in it binds. **A zone with both water and dry ground** draws every frame through the pipelines that read
//! the map, which reads open over dry ground: one texel read a drop's vertex. [`PrecipitationSettings::water`] off
//! (the `rain-meets-water` probe's arm) builds them without it and draws the rain under water too.
//!
//! # Counters (R9)
//!
//! [`PrecipitationStats`] in `RenderStats::precipitation`: the layers, drops and far sheets drawn, whether the
//! pass drew this frame, the shelter map's bytes resident and the pipelines built; the drops that end at the water
//! (each layer's box's share under its rest surface) and the water's map's bytes (M6 H6b). The pass's GPU time is
//! `precipitation` under temporal AA on a frame where it draws there alone, and the shared pass's otherwise
//! (`after_resolve`, M6 Y5c); in the main pass its time is the main pass's.

use std::sync::{Arc, Mutex, PoisonError};

use bevy_reflect::Reflect;
use bytemuck::{Pod, Zeroable};
use sapphire_look::vfx::stateless::particles_hash;
use sapphire_look::{Precipitation as Layer, PrecipitationKind};
use sapphire_rhi::wgpu;
use serde::{Deserialize, Serialize};

use crate::counts::PassCounts;
use crate::pipeline_builds::{PipelineBuilds, PipelineFamily};
use crate::pipelines::SCENE_COLOR_FORMAT;
use crate::shader_builds::Step;
use crate::shaders::{self, Program, ShaderSources};
use crate::wind::WindSettings;

/// The pass in the frame graph, for GPU timings, under temporal AA on a frame where the rain alone draws after the
/// resolve; with other families it shares a pass named for them all (M6 Y5c,
/// [`after_resolve::shared_pass`](crate::after_resolve::shared_pass)).
pub const PASS: &str = "precipitation";

/// The pipeline constant that has it draw after temporal AA's resolve.
const AFTER_RESOLVE_CONSTANT: &str = "PRECIPITATION_AFTER_RESOLVE";
/// The pipeline constant that draws hail, dust and the far sheets (M6 Y5): off, W6's draw (with Z3's fixes).
const STORM_CONSTANT: &str = "PRECIPITATION_STORM";
/// The pipeline constant that curls drops in N8a's flow (M6 Y5, the tier's [`PrecipitationSettings::curl`]).
const CURL_CONSTANT: &str = "PRECIP_CURL";
/// The pipeline constant that splashes rain and hops hail on what they land on (the tier's
/// [`PrecipitationSettings::splashes`]): a pipeline constant, never the uniform (M6 Z3, pillar 15).
const SPLASHES_CONSTANT: &str = "PRECIPITATION_SPLASHES";
/// The pipeline constant that ends drops at the water's surface (M6 H6b): set where its pipelines take the water's
/// fog ([`crate::fog::override_constant::UNDER_WATER`]), which a load that declares water or a sea builds them with.
pub(crate) const WATER_CONSTANT: &str = "PRECIPITATION_WATER";
/// The pipeline constant that reads the far sheets' streaks from their kind's table (M6 Y5e, the tier's
/// [`PrecipitationSettings::sheet_streaks`]).
const SHEET_TABLE_CONSTANT: &str = "PRECIPITATION_SHEET_TABLE";

/// The most layers a frame draws: the weather frame's (`WeatherFrame::precipitation`).
pub const MAX_LAYERS: usize = 3;

/// How many kinds fall ([`PrecipitationKind`]): a frame's layers are each a kind, and each kind's draw keeps its
/// seed and its sheets' phases wherever the frame lists it (M6 Z3).
const KIND_COUNT: usize = 4;

/// Where `kind`'s draw keeps its sheets' phases, below [`KIND_COUNT`] (M6 Z3): what [`pack`] indexes by. The match
/// is exhaustive, so a new kind doesn't compile until it's placed, and the check under it fails the build unless
/// every place is the kind's own number and its look's (its seed's), each below `KIND_COUNT`.
const fn kind_place(kind: PrecipitationKind) -> usize {
    match kind {
        PrecipitationKind::Rain => 0,
        PrecipitationKind::Snow => 1,
        PrecipitationKind::Hail => 2,
        PrecipitationKind::Dust => 3,
    }
}

const _: () = {
    let kinds =
        [PrecipitationKind::Rain, PrecipitationKind::Snow, PrecipitationKind::Hail, PrecipitationKind::Dust];
    let mut index = 0;
    while index < kinds.len() {
        let kind = kinds[index];
        let place = kind_place(kind);
        assert!(place < KIND_COUNT && place == kind as usize && place == KindLook::of(kind).kind as usize);
        index += 1;
    }
    assert!(kinds.len() == KIND_COUNT);
};

/// The most drops a tier may draw at a layer's full density.
pub const MAX_DROPS: u32 = 65_536;

/// The most far sheets a tier may draw a layer (M6 Y5).
pub const MAX_FAR_SHEETS: u32 = 8;

/// The far sheets a fused draw's instance blends (M6 Y5c, `precipitation.wgsl`'s `PRECIPITATION_SHEET_GROUP`): the
/// desktops' three in one.
const SHEET_GROUP: u32 = 3;

/// The density from which a layer's far sheets fade in (M6 Y5): a drizzle draws none, a storm all of theirs.
const SHEETS_FROM: f32 = 0.25;

/// The far sheets whose streaks a kind's table holds (M6 Y5e, WGSL `PRECIPITATION_STREAK_SHEETS`): the most a tier
/// draws. A layer's sheets past them hash their columns as before.
const STREAK_SHEETS: u32 = 3;

/// The columns a sheet's streaks hold in the table, its stride (M6 Y5e, WGSL `PRECIPITATION_STREAK_COLUMNS`): more
/// than any of the first three sheets rounds its ring to at any count of sheets (the farthest of three, 115 m off,
/// 480), so the table holds every column they draw. A column past it hashes, so a count the GPU's `pow` rounds one
/// higher reads no wrong entry.
const STREAK_COLUMNS: u32 = 512;

/// A kind's streak table's vectors, two columns' words each (WGSL `PrecipitationStreaks::words`).
const STREAK_WORDS: usize = (STREAK_SHEETS * STREAK_COLUMNS / 2) as usize;

/// A kind's streak table as `precipitation.wgsl` reads it (M6 Y5e, WGSL `PrecipitationStreaks`): 12 KiB, inside the
/// phones' 16 KiB uniform binding.
type StreakTable = [[u32; 4]; STREAK_WORDS];

/// The bytes a kind's streak table takes among the draw's, a multiple of the dynamic offsets' 256.
pub(crate) const STREAK_TABLE_BYTES: u64 = size_of::<StreakTable>() as u64;
const _: () = assert!(STREAK_TABLE_BYTES.is_multiple_of(256));

/// The kinds whose far sheets draw streaks (`precipitation.wgsl`'s `precipitation_sheet_cover_at`), each with a streak
/// table, in the tables' order (M6 Y5e); snow's and dust's draw billows and read none.
const STREAKING: [PrecipitationKind; 2] = [PrecipitationKind::Rain, PrecipitationKind::Hail];

/// Where `kind`'s streak table lies among the draw's (M6 Y5e): its place in [`STREAKING`], none for a kind whose
/// sheets draw billows.
const fn streak_table(kind: PrecipitationKind) -> Option<u64> {
    match kind {
        PrecipitationKind::Rain => Some(0),
        PrecipitationKind::Hail => Some(1),
        PrecipitationKind::Snow | PrecipitationKind::Dust => None,
    }
}

/// The streak table of the kind whose seed is `seed` (M6 Y5e): for each of the first [`STREAK_SHEETS`] sheets and each
/// of [`STREAK_COLUMNS`] columns, the words of the two draws `precipitation_sheet_draws` hashes from the column's key,
/// the hashes `particles_unit(key, 0)` and `particles_unit(key, 1)` take their 24 bits from (integers, so the GPU's to
/// the bit), entry `sheet × STREAK_COLUMNS + column`, two entries a vector (the even one's in x and y). The shader
/// makes them draws as it makes the hash's.
fn streak_words(seed: u32) -> Vec<[u32; 4]> {
    let mut words = vec![[0; 4]; STREAK_WORDS];
    for sheet in 0..STREAK_SHEETS {
        for column in 0..STREAK_COLUMNS {
            let entry = (sheet * STREAK_COLUMNS + column) as usize;
            let key = particles_hash(seed ^ particles_hash(column ^ (sheet << 24)));
            let pair = 2 * (entry % 2);
            words[entry / 2][pair] = draw_word(key, 0);
            words[entry / 2][pair + 1] = draw_word(key, 1);
        }
    }
    words
}

/// The hash draw `draw` of the numbers `key` takes its 24 bits from (`particles_unit`'s): its word.
fn draw_word(key: u32, draw: u32) -> u32 {
    particles_hash(key.wrapping_add(draw.wrapping_mul(0x9E37_79B9)))
}

/// Which kinds the draw draws and how (M6 Y5): the `storm-precipitation` probe's arm, `--precipitation-kinds`.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum PrecipitationKinds {
    /// Rain, snow, hail and dust, with the tier's far sheets and curl.
    #[default]
    All,
    /// W6's draw (with M6 Z3's fixes): rain and snow alone, no far sheets and no curl, Y5's code compiled out. The
    /// golden scenes from before Y5 pin it.
    RainSnow,
}

/// Where a far sheet's streaks take their columns' draws (M6 Y5e, the module's "The streaks from a table"): the
/// `--sheet-streaks` arm.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
pub enum SheetStreaks {
    /// From the kind's table where it holds them, the hash's bits exactly: every tier's.
    #[default]
    Table,
    /// Hashed at every pixel, as before M6 Y5e: the probes' arm.
    Hash,
}

/// A layer's uniform's stride: what a dynamic offset steps by.
const LAYER_STRIDE: u64 = 256;

/// What a shelter texel holds for a height of 0 m (frame.wgsl's `SHELTER_ZERO`): heights from -1,024 m.
pub const SHELTER_ZERO: u16 = 32_768;
/// Shelter units a meter (frame.wgsl's `SHELTER_UNITS_PER_METER`): heights to 3.1 cm, to 1,024 m.
pub const SHELTER_UNITS_PER_METER: f32 = 32.0;
/// What a shelter texel holds where nothing stands.
pub const SHELTER_OPEN: u16 = 0;

/// The override constant that reads the shelter's four texels about a point in one gather (frame.wgsl's
/// `SHELTER_GATHER`, M6 V5d), on by default.
pub(crate) const GATHER_CONSTANT: &str = "SHELTER_GATHER";

/// How the readers of the shelter take the four texels its filter reads (M6 V5d, the module docs' "The surfaces'
/// filtered read in one gather", [`RenderSettings::shelter_read`](crate::RenderSettings::shelter_read)): the
/// exposure is the same to the bit under both.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub enum ShelterRead {
    /// One gather of the 2 × 2: what ships, on every tier.
    #[default]
    Gather,
    /// Four loads, as before V5d: the arm that prices the gather (`--shelter-read loads`).
    Loads,
}

impl ShelterRead {
    /// The constants the readers take for it beside the receivers' shadows: none for the gather, which is the WGSL
    /// default, so every shipping pipeline is built from the constants it was built from before V5d.
    pub(crate) fn constants(self) -> Option<(&'static str, f64)> {
        match self {
            Self::Gather => None,
            Self::Loads => Some((GATHER_CONSTANT, 0.0)),
        }
    }
}

/// How much falls on a tier (M6 W6 and Y5, `tiers.ron`).
#[derive(Clone, Copy, Debug, PartialEq, Eq, Serialize, Deserialize, Reflect)]
#[type_path = "sapphire::render"]
#[serde(default, deny_unknown_fields)]
pub struct PrecipitationSettings {
    /// Drops a layer draws at its full density, at most [`MAX_DROPS`].
    pub drops: u32,
    /// Whether rain splashes and hail hops on what it lands on: the pipeline constant `PRECIPITATION_SPLASHES`.
    pub splashes: bool,
    /// Far sheets a layer draws behind its box, at most [`MAX_FAR_SHEETS`] (M6 Y5).
    pub far_sheets: u32,
    /// Whether drops curl in N8a's flow (M6 Y5): the pipeline constant `PRECIP_CURL`.
    pub curl: bool,
    /// Which kinds draw (M6 Y5): every one but for the probe's arm and the golden scenes from before Y5.
    pub kinds: PrecipitationKinds,
    /// Whether drops end at the water's surface and none draws while the camera is under it (M6 H6b): on every
    /// tier, off only for the `rain-meets-water` probe's arm, which draws as before H6b.
    pub water: bool,
    /// Whether a layer's far sheets draw after the resolve in one fused draw (M6 Y5c, the module's "Far sheets in one
    /// draw"): on every tier, off only for the `precip-sheets` probe's arm (`--precipitation-sheets quads`), which
    /// draws each sheet as a quad of its own as before Y5c. In the main pass they are always quads.
    pub fused_sheets: bool,
    /// Where the far sheets' streaks take their columns' draws (M6 Y5e): from the kind's table on every tier, the
    /// hash's bits exactly; hashed for the probes' arm (`--sheet-streaks hash`). The pipeline constant
    /// `PRECIPITATION_SHEET_TABLE`.
    pub sheet_streaks: SheetStreaks,
}

impl Default for PrecipitationSettings {
    /// Desktop-High's.
    fn default() -> Self {
        Self {
            drops: 8_000,
            splashes: true,
            far_sheets: 3,
            curl: true,
            kinds: PrecipitationKinds::All,
            water: true,
            fused_sheets: true,
            sheet_streaks: SheetStreaks::Table,
        }
    }
}

impl PrecipitationSettings {
    /// Checks every knob is in its range, returning the field and what is wrong.
    pub fn validate(&self) -> Result<(), (&'static str, &'static str)> {
        if self.drops > MAX_DROPS {
            return Err(("precipitation.drops", "must be within 0..=65536"));
        }
        if self.far_sheets > MAX_FAR_SHEETS {
            return Err(("precipitation.far_sheets", "must be within 0..=8"));
        }
        Ok(())
    }

    /// The drops `layer` draws: its density's share of the tier's, none for a kind these settings don't draw.
    #[must_use]
    pub fn drops(&self, layer: &Layer) -> u32 {
        match self.look(layer.kind) {
            Some(_) => (self.drops as f32 * density(layer)).round() as u32,
            None => 0,
        }
    }

    /// The far sheets `layer` draws (M6 Y5): the tier's, from a density past a quarter, none under the
    /// `RainSnow` arm.
    #[must_use]
    pub fn sheets(&self, layer: &Layer) -> u32 {
        let draws = self.kinds == PrecipitationKinds::All && sheet_share(density(layer)) > 0.0;
        if draws { self.far_sheets.min(MAX_FAR_SHEETS) } else { 0 }
    }

    /// The look of `kind`, if these settings draw it.
    fn look(&self, kind: PrecipitationKind) -> Option<KindLook> {
        match (kind, self.kinds) {
            (PrecipitationKind::Hail | PrecipitationKind::Dust, PrecipitationKinds::RainSnow) => None,
            _ => Some(KindLook::of(kind)),
        }
    }

    /// The pipeline's constants beyond where it draws: the tier's splashes, alone under `RainSnow`, so its pipeline
    /// is W6's, and otherwise with Y5's kinds and sheets, the tier's curl, the GPU's wind volumes and where the sheets'
    /// streaks take their draws (M6 Y5e). A tier's difference is one of these, never the uniform (M6 Z3, pillar 15).
    fn constants(&self, wind: &WindSettings) -> Vec<(&'static str, f64)> {
        let splashes = (SPLASHES_CONSTANT, f64::from(u8::from(self.splashes)));
        match self.kinds {
            PrecipitationKinds::RainSnow => vec![splashes],
            PrecipitationKinds::All => vec![
                splashes,
                (STORM_CONSTANT, 1.0),
                (CURL_CONSTANT, f64::from(u8::from(self.curl))),
                wind.constant(),
                (SHEET_TABLE_CONSTANT, f64::from(u8::from(self.sheet_streaks == SheetStreaks::Table))),
            ],
        }
    }
}

/// A layer's density, 0 to 1, and none where it isn't finite.
fn density(layer: &Layer) -> f32 {
    if layer.density.is_finite() { layer.density.clamp(0.0, 1.0) } else { 0.0 }
}

/// How much of its kind's sheet opacity a layer of `density` draws: none to [`SHEETS_FROM`], all at 1.
fn sheet_share(density: f32) -> f32 {
    ((density - SHEETS_FROM) / (1.0 - SHEETS_FROM)).clamp(0.0, 1.0)
}

/// The shelter about the camera (see the [module docs](self#the-shelter)): a square of `size` texels a side
/// from the world's `origin` (x, z) at its first texel's corner, `texels_per_meter` to a meter, each the
/// occluder's height encoded as frame.wgsl reads it ([`encode_height`]), row by row along x, rows along z.
#[derive(Clone, Debug, PartialEq)]
pub struct ShelterMap {
    pub origin: [f32; 2],
    pub texels_per_meter: f32,
    pub size: u32,
    pub heights: Vec<u16>,
}

impl ShelterMap {
    /// An open map: nothing stands anywhere on it.
    #[must_use]
    pub fn open(origin: [f32; 2], texels_per_meter: f32, size: u32) -> Self {
        Self { origin, texels_per_meter, size, heights: vec![SHELTER_OPEN; (size as usize).pow(2)] }
    }

    /// Whether it holds a texel for each of its square's, with a finite place and a positive scale.
    #[must_use]
    pub fn is_valid(&self) -> bool {
        let texels = (self.size as usize).checked_mul(self.size as usize);
        self.size > 0
            && texels == Some(self.heights.len())
            && self.origin.iter().all(|value| value.is_finite())
            && self.texels_per_meter.is_finite()
            && self.texels_per_meter > 0.0
    }

    /// The occluder's top over the world's `x`, `z` as frame.wgsl's `shelter_height` reads it: `None` where
    /// nothing stands or off the map.
    #[must_use]
    pub fn height_at(&self, x: f32, z: f32) -> Option<f32> {
        let at = |value: f32, origin: f32| ((value - origin) * self.texels_per_meter).floor();
        let (column, row) = (at(x, self.origin[0]), at(z, self.origin[1]));
        let size = self.size as f32;
        if !(0.0..size).contains(&column) || !(0.0..size).contains(&row) {
            return None;
        }
        decode_height(self.heights[row as usize * self.size as usize + column as usize])
    }

    /// Its bytes resident on the GPU.
    #[must_use]
    pub fn bytes(&self) -> u64 {
        self.heights.len() as u64 * 2
    }
}

/// A height in meters as a shelter texel holds it: rounded up to the next unit, so an occluder never reads
/// lower than it stands, and held to the units' range. A height that isn't finite is open.
#[must_use]
pub fn encode_height(height: f32) -> u16 {
    if !height.is_finite() {
        return SHELTER_OPEN;
    }
    let units = (f64::from(height) * f64::from(SHELTER_UNITS_PER_METER)).ceil() + f64::from(SHELTER_ZERO);
    units.clamp(1.0, f64::from(u16::MAX)) as u16
}

/// What a shelter texel's height is, `None` where nothing stands.
#[must_use]
pub fn decode_height(units: u16) -> Option<f32> {
    (units != SHELTER_OPEN).then(|| (f32::from(units) - f32::from(SHELTER_ZERO)) / SHELTER_UNITS_PER_METER)
}

/// What falls this frame and the shelter it falls past ([`FramePacket::precipitation`](crate::FramePacket)).
#[derive(Clone, Debug, Default, PartialEq)]
pub struct PrecipitationFrame {
    /// The weather frame's layers, at most [`MAX_LAYERS`].
    pub layers: [Option<Layer>; MAX_LAYERS],
    /// The shelter about the camera, shared with the stage that laid it: the renderer uploads a map only when
    /// it is a new one (by its pointer).
    pub shelter: Option<Arc<ShelterMap>>,
    /// How much the rain rings puddles, 0 to 1: the weather's `rings` share (`WeatherEnvironment::rings`), which
    /// the rain's density scales (M6 W7, the [`rain_surfaces`](crate::rain_surfaces) module).
    pub rings: f32,
    /// The water's rest surface about the camera (M6 H6b, see the [module docs](self#the-water)), in the shelter's
    /// encoding, open where no body lies: the renderer uploads a map only when it is a new one (by its pointer).
    pub water: Option<Arc<ShelterMap>>,
}

impl PrecipitationFrame {
    /// Nothing falling and no shelter.
    pub(crate) fn clear(&mut self) {
        self.layers = [None; MAX_LAYERS];
        self.shelter = None;
        self.rings = 0.0;
        self.water = None;
    }
}

/// The frame's precipitation (rule R9), in [`RenderStats::precipitation`](crate::RenderStats).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct PrecipitationStats {
    /// Layers drawn: one draw when it is the frame's only layer; in a blend, one for its drops and one more for
    /// its far sheets where it has them (M6 Y6).
    pub layers: u32,
    /// Drops drawn, every layer's.
    pub drops: u32,
    /// Far sheets drawn, every layer's (M6 Y5).
    pub sheets: u32,
    /// 1 on a frame it drew after temporal AA's resolve (in the one render pass there since M6 Y5c, `after_resolve`), 0
    /// where the drops draw at the end of the main pass or none fall.
    pub passes: u32,
    /// Bytes of the shelter map resident on the GPU: none until a stage hands it one.
    pub shelter_bytes: u64,
    /// Pipelines built for it: 0 until a load declares it or a frame first has drops, then 1; 2 with froxel fog's
    /// lookups (M6 V14b).
    pub pipelines: u32,
    /// Drops that end at the water's surface (M6 H6b): of each layer's, its box's share under the water's rest
    /// surface by the map about the camera (the module's "The water"); none where its pipelines don't read the water.
    pub at_water: u32,
    /// Bytes of the water's map the GPU holds for this frame (M6 H6b): none until a stage hands it one, and none
    /// again once it hands none, though the texture stays resident until a larger map replaces it, as the
    /// shelter's does.
    pub water_bytes: u64,
}

/// What a kind looks like at its authored size and speed: the look a layer's size and speed scale.
#[derive(Clone, Copy, Debug, PartialEq)]
struct KindLook {
    kind: u32,
    /// Meters a second it falls.
    fall: f32,
    /// Meters a second it drifts in a unit of wind (`WindField::sample`'s units).
    drift: f32,
    /// A drop's half width, meters.
    half_width: f32,
    /// A streak's length in seconds of its fall: none for a flake.
    streak: f32,
    /// The box's half width and half height, and how far above the eye its centre is, meters.
    half_box: [f32; 2],
    lift: f32,
    /// A drop's opacity at full density.
    opacity: f32,
    /// The share of that opacity a layer keeps at no density: the rest builds with it.
    opacity_floor: f32,
    /// How much light it gives back.
    albedo: [f32; 3],
    /// Meters the curl's flow moves a drop at the field's full turbulence (M6 Y5).
    curl: f32,
    /// A far sheet's opacity at full density (M6 Y5).
    sheet: f32,
    /// The share of its fall speed it leaves what it lands on at: hail's hop (M6 Y5), 0 for no hop.
    bounce: f32,
}

impl KindLook {
    const RAIN: Self = Self {
        kind: 0,
        fall: 9.0,
        drift: 3.0,
        half_width: 0.006,
        streak: 0.0675,
        half_box: [14.0, 9.0],
        lift: 3.0,
        opacity: 0.42,
        opacity_floor: 0.5,
        albedo: [0.86, 0.91, 1.0],
        curl: 0.15,
        sheet: 0.14,
        bounce: 0.0,
    };
    const SNOW: Self = Self {
        kind: 1,
        fall: 1.2,
        drift: 2.5,
        half_width: 0.022,
        streak: 0.0,
        half_box: [12.0, 7.0],
        lift: 2.0,
        opacity: 0.85,
        opacity_floor: 0.5,
        albedo: [0.95, 0.96, 1.0],
        curl: 1.6,
        sheet: 0.22,
        bounce: 0.0,
    };
    /// Small hard pellets, bright as ice, falling fast and hopping once off what they land on (M6 Y5).
    const HAIL: Self = Self {
        kind: 2,
        fall: 14.0,
        drift: 1.2,
        half_width: 0.011,
        // About twice as long as wide at the preset's speed: a pellet, not a streak.
        streak: 0.0025,
        half_box: [12.0, 9.0],
        lift: 3.0,
        opacity: 0.8,
        opacity_floor: 0.5,
        albedo: [0.9, 0.94, 1.0],
        curl: 0.2,
        sheet: 0.12,
        bounce: 0.15,
    };
    /// A dense, slow haze of soft motes led by the wind, its opacity and its sheets building with its density
    /// until a sandstorm stands as a wall in the distance (M6 Y5); the state's sky and fog tint it.
    const DUST: Self = Self {
        kind: 3,
        fall: 0.35,
        drift: 4.0,
        half_width: 0.03,
        streak: 0.0,
        half_box: [16.0, 6.0],
        lift: 1.5,
        opacity: 0.4,
        opacity_floor: 0.15,
        albedo: [0.8, 0.64, 0.44],
        curl: 2.4,
        sheet: 0.6,
        bounce: 0.0,
    };

    /// The look of `kind`.
    const fn of(kind: PrecipitationKind) -> Self {
        match kind {
            PrecipitationKind::Rain => Self::RAIN,
            PrecipitationKind::Snow => Self::SNOW,
            PrecipitationKind::Hail => Self::HAIL,
            PrecipitationKind::Dust => Self::DUST,
        }
    }

    /// Its draws' seed: its kind's own, never its place in the frame's list (M6 Z3), so it never changes, nor does its
    /// streak table (M6 Y5e).
    const fn seed(&self) -> u32 {
        0x9E37_79B9_u32.wrapping_mul(self.kind + 1)
    }
}

/// How long a splash lasts, seconds past the occluder's top.
const SPLASH_SECONDS: f32 = 0.08;

/// One layer as its draw reads it (WGSL `PrecipitationLayer`, 128 bytes).
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Pod, Zeroable)]
pub(crate) struct GpuLayer {
    counts: [u32; 4],
    motion: [f32; 4],
    shape: [f32; 4],
    color: [f32; 4],
    shelter: [f32; 4],
    storm: [f32; 4],
    /// The phases ([`SheetPhase::at`]): the far sheets' fall and their first carry's weight, and the drops'
    /// cycles.
    phases: [f32; 4],
    /// The far sheets' two carries ([`SheetPhase::at`]).
    carries: [f32; 4],
    /// The water's map's place (M6 H6b), as `shelter` is the shelter's: w 0 with no map.
    water: [f32; 4],
}

const _: () = assert!(size_of::<GpuLayer>() as u64 <= LAYER_STRIDE);

impl GpuLayer {
    /// A layer of a frame, drawing `sheets` and `drops` over them, under the shelter at `place`.
    fn new(layer: &Layer, look: &KindLook, (drops, sheets): (u32, u32), place: [f32; 4]) -> Self {
        let positive = |value: f32| if value.is_finite() { value.clamp(0.05, 8.0) } else { 1.0 };
        let (size, speed) = (positive(layer.size), positive(layer.speed));
        let density = layer.density.clamp(0.0, 1.0);
        let floor = look.opacity_floor;
        let fall = look.fall * speed;
        Self {
            // A seed of its own a kind, never its place in the frame's list (M6 Z3): a change of kinds ending, or
            // turned back, reorders the list, and moves no drop. Two layers are never of one kind
            // (`WeatherDocument::frame_of` merges them), so two kinds never fall as one.
            counts: [look.kind, drops, 0, look.seed()],
            motion: [fall, look.drift, look.half_width * size, look.streak],
            shape: [
                look.half_box[0],
                look.half_box[1],
                look.lift,
                look.opacity * (floor + (1.0 - floor) * density),
            ],
            color: [look.albedo[0], look.albedo[1], look.albedo[2], SPLASH_SECONDS],
            shelter: place,
            storm: [look.curl, sheets as f32, look.sheet * sheet_share(density), look.bounce * fall],
            phases: [0.0; 4],
            carries: [0.0; 4],
            water: [0.0; 4],
        }
    }
}

/// The shelter map's texture, which every reader of the exposure binds: a 1 × 1 open map until a stage hands
/// it one. Always held (it is 2 bytes until then), so a reader binds it whether anything falls or not.
#[derive(Debug)]
pub(crate) struct ShelterTexture {
    texture: wgpu::Texture,
    view: wgpu::TextureView,
    map: Option<Arc<ShelterMap>>,
    place: [f32; 4],
}

impl ShelterTexture {
    pub(crate) fn new(device: &wgpu::Device, queue: &wgpu::Queue) -> Self {
        let (texture, view) = shelter_texture(device, 1);
        upload(queue, &texture, 1, &[SHELTER_OPEN]);
        Self { texture, view, map: None, place: [0.0; 4] }
    }

    /// Takes the frame's map, uploading it if it is a new one; none leaves everything open. True when it made
    /// a texture of a new size, whose view the groups that bind it must take again.
    pub(crate) fn prepare(
        &mut self,
        device: &wgpu::Device,
        queue: &wgpu::Queue,
        map: Option<&Arc<ShelterMap>>,
    ) -> bool {
        let map = map.filter(|map| map.is_valid());
        let same = match (&self.map, map) {
            (Some(held), Some(map)) => Arc::ptr_eq(held, map),
            (None, None) => true,
            _ => false,
        };
        if same {
            return false;
        }
        let mut replaced = false;
        match map {
            Some(map) => {
                if self.texture.width() != map.size {
                    (self.texture, self.view) = shelter_texture(device, map.size);
                    replaced = true;
                }
                upload(queue, &self.texture, map.size, &map.heights);
                self.place = [map.origin[0], map.origin[1], map.texels_per_meter, map.size as f32];
            }
            None => self.place = [0.0; 4],
        }
        self.map = map.cloned();
        replaced
    }

    /// What the readers bind.
    pub(crate) fn view(&self) -> &wgpu::TextureView {
        &self.view
    }

    /// Where the map lies (frame.wgsl's `shelter`): its w is 0 with no map, which reads everywhere open.
    pub(crate) fn place(&self) -> [f32; 4] {
        self.place
    }

    /// Its bytes resident: none while it holds no map.
    pub(crate) fn bytes(&self) -> u64 {
        self.map.as_ref().map_or(0, |map| map.bytes())
    }

    /// The map it holds, and where it lies: none while it holds none.
    pub(crate) fn map(&self) -> Option<(&ShelterMap, [f32; 4])> {
        self.map.as_deref().map(|map| (map, self.place))
    }
}

fn shelter_texture(device: &wgpu::Device, size: u32) -> (wgpu::Texture, wgpu::TextureView) {
    let texture = device.create_texture(&wgpu::TextureDescriptor {
        label: Some("shelter"),
        size: wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
        mip_level_count: 1,
        sample_count: 1,
        dimension: wgpu::TextureDimension::D2,
        format: wgpu::TextureFormat::R16Uint,
        usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
        view_formats: &[],
    });
    let view = texture.create_view(&wgpu::TextureViewDescriptor::default());
    (texture, view)
}

fn upload(queue: &wgpu::Queue, texture: &wgpu::Texture, size: u32, heights: &[u16]) {
    queue.write_texture(
        texture.as_image_copy(),
        bytemuck::cast_slice(heights),
        wgpu::TexelCopyBufferLayout { offset: 0, bytes_per_row: Some(size * 2), rows_per_image: Some(size) },
        wgpu::Extent3d { width: size, height: size, depth_or_array_layers: 1 },
    );
}

/// The pass's pipeline and the layers' uniforms, made when a load declares it or the first frame with drops.
#[derive(Debug)]
pub(crate) struct PrecipitationDraw {
    device: wgpu::Device,
    builds: PipelineBuilds,
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: PassPipelines,
    /// The pipelines over froxel fog's grid and their group 3 (M6 V14b), once built.
    lookups: Option<PrecipitationLookups>,
    /// What its pipeline is built for, kept for a rebuild.
    key: PipelineKey,
    uniforms: wgpu::Buffer,
    /// Each streaking kind's streak table, in [`STREAKING`]'s order (M6 Y5e), written as it is made and never again.
    streaks: wgpu::Buffer,
    /// The frame's draws: each layer's offsets into the uniforms, its drops and its far sheets.
    draws: Vec<LayerDraw>,
    /// Each kind's far sheets' phases, summed from frame to frame (M6 Y5), by its kind (M6 Z3).
    phases: [SheetPhase; KIND_COUNT],
    /// The group its draws last read and what it was made of, made again only when one of those changes.
    bound: Mutex<Option<(BindKey, wgpu::BindGroup)>>,
}

/// The pass's pipelines, for a rebuild: the plain ones and, once built, those over froxel fog's grid (M6 V14b).
#[derive(Debug)]
pub(crate) struct PrecipitationPipelines {
    plain: PassPipelines,
    lookups: Option<PassPipelines>,
}

impl PrecipitationPipelines {
    /// How many there are.
    pub(crate) fn count(&self) -> u32 {
        self.plain.count() + self.lookups.as_ref().map_or(0, PassPipelines::count)
    }
}

/// One of the pass's pipeline sets, plain or over froxel fog's grid: the drops' pipeline, which draws the far sheets
/// as quads where it draws them, and the fused far sheets' (M6 Y5c), where the key fuses them.
#[derive(Clone, Debug)]
struct PassPipelines {
    drops: wgpu::RenderPipeline,
    sheets: Option<wgpu::RenderPipeline>,
}

impl PassPipelines {
    fn count(&self) -> u32 {
        1 + u32::from(self.sheets.is_some())
    }
}

/// The pipeline over froxel fog's grid (M6 V14b): its layout, whose group 3 is the grid's gathered texture and
/// sampler, and that group, made again only if the grid's view changes.
#[derive(Debug)]
pub(crate) struct PrecipitationLookups {
    layout: wgpu::BindGroupLayout,
    pipeline_layout: wgpu::PipelineLayout,
    pipeline: PassPipelines,
    /// The fog's constants its pipelines take (M6 V17): a warm-up's may be from before the pass's changed.
    fog: Vec<(&'static str, f64)>,
    bound: Mutex<Option<(wgpu::TextureView, wgpu::BindGroup)>>,
}

/// One layer's draws this frame (M6 Y6): its far sheets, the first instances through its uniform at `offset`;
/// in a blend, then its drops, through the copy of it at `drops_offset` that names no sheets (the same uniform
/// where it has none), so they keep the index and the hash they have past the sheets in one draw. The frame's
/// only layer draws both in that one draw through `offset`.
#[derive(Clone, Copy, Debug)]
struct LayerDraw {
    offset: u32,
    drops_offset: u32,
    /// Its kind's streak table's offset into the tables (M6 Y5e): 0 for a kind whose sheets read none.
    streaks: u32,
    drops: u32,
    sheets: u32,
    /// Of its drops, those that end at the water's surface ([`drops_at_water`], M6 H6b).
    at_water: u32,
}

/// What the pass's one pipeline is built for (see the [module docs](self#where-it-draws)).
#[derive(Clone, Debug)]
pub(crate) struct PipelineKey {
    /// The main pass's sample count and depth format, which it draws against without temporal AA.
    pub target: (u32, wgpu::TextureFormat),
    /// Whether it draws after temporal AA's resolve.
    pub after_resolve: bool,
    /// The tier's constants beyond that ([`PrecipitationSettings`]'s, with the GPU's wind volumes).
    pub constants: Vec<(&'static str, f64)>,
    /// The fog's constants, as the fogged pipelines take them (M6 V17).
    pub fog: Vec<(&'static str, f64)>,
    /// Whether drops may end at the water's surface (M6 H6b, [`PrecipitationSettings::water`]): they do where `fog`
    /// holds the water's ([`Self::reads_water`]).
    pub water: bool,
    /// Whether a layer's far sheets draw through pipelines of their own, fused (M6 Y5c): after the resolve, on a tier
    /// that draws them ([`PrecipitationSettings::fused_sheets`]). A tier that draws no sheet builds none.
    pub sheets: bool,
}

impl PipelineKey {
    /// For a renderer drawing `settings` with the GPU's `wind` volumes, through `fog`'s constants.
    pub(crate) fn new(
        target: (u32, wgpu::TextureFormat),
        after_resolve: bool,
        settings: &PrecipitationSettings,
        wind: &WindSettings,
        fog: Vec<(&'static str, f64)>,
    ) -> Self {
        let sheets = after_resolve
            && settings.fused_sheets
            && settings.kinds == PrecipitationKinds::All
            && settings.far_sheets > 0;
        Self {
            target,
            after_resolve,
            constants: settings.constants(wind),
            fog,
            water: settings.water,
            sheets,
        }
    }

    /// Whether its pipelines read the water's map (M6 H6b, [`WATER_CONSTANT`]): where they take the water's fog,
    /// which a load that declares water or a sea, or a first frame under water, gives them (M6 W4, V17), so a zone
    /// without water builds them as before and pays nothing.
    pub(crate) fn reads_water(&self) -> bool {
        self.water && self.fog.iter().any(|(name, _)| *name == crate::fog::override_constant::UNDER_WATER)
    }
}

/// What [`PrecipitationDraw::bind`]'s group is made of beside its own uniforms.
#[derive(Debug, PartialEq)]
struct BindKey {
    wind: wgpu::Buffer,
    shelter: wgpu::TextureView,
    water: wgpu::TextureView,
    depth: Option<wgpu::TextureView>,
}

impl PrecipitationDraw {
    /// Builds its pipeline from `sources` on this thread, for `key`: after temporal AA's resolve if it says so, at
    /// the end of the main pass of its target's samples and depth otherwise. `frame_layout` and `view_layout` are
    /// the world's frame group's and the view's.
    pub(crate) fn new(
        device: &wgpu::Device,
        (frame_layout, view_layout): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        key: PipelineKey,
        sources: &ShaderSources,
        builds: &PipelineBuilds,
    ) -> Self {
        let after_resolve = key.after_resolve;
        let uniform = |binding, min: u64, dynamic| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
            ty: wgpu::BindingType::Buffer {
                ty: wgpu::BufferBindingType::Uniform,
                has_dynamic_offset: dynamic,
                min_binding_size: wgpu::BufferSize::new(min),
            },
            count: None,
        };
        let mut entries = vec![
            uniform(8, size_of::<GpuLayer>() as u64, true),
            uniform(9, size_of::<crate::wind::WindBuffer>() as u64, false),
            // The far sheets' streak table of the layer's kind (M6 Y5e), which only fragments read.
            wgpu::BindGroupLayoutEntry {
                visibility: wgpu::ShaderStages::FRAGMENT,
                ..uniform(13, STREAK_TABLE_BYTES, true)
            },
            wgpu::BindGroupLayoutEntry {
                binding: 10,
                // The drops' in the vertex stage, the far sheets' in the fragment stage (M6 Y5).
                visibility: wgpu::ShaderStages::VERTEX_FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
            // The water's map (M6 H6b), which only a pipeline that reads the water reads, in the vertex stage.
            wgpu::BindGroupLayoutEntry {
                binding: 12,
                visibility: wgpu::ShaderStages::VERTEX,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Uint,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            },
        ];
        if after_resolve {
            entries.push(wgpu::BindGroupLayoutEntry {
                binding: 11,
                visibility: wgpu::ShaderStages::FRAGMENT,
                ty: wgpu::BindingType::Texture {
                    sample_type: wgpu::TextureSampleType::Depth,
                    view_dimension: wgpu::TextureViewDimension::D2,
                    multisampled: false,
                },
                count: None,
            });
        }
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: Some(PASS),
            entries: &entries,
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: Some(PASS),
            bind_group_layouts: &[Some(frame_layout), Some(view_layout), Some(&layout)],
            immediate_size: 0,
        });
        let pipeline = build_pipelines(device, (&pipeline_layout, Grid::Without), &key, sources, builds);
        let uniforms = device.create_buffer(&wgpu::BufferDescriptor {
            label: Some(PASS),
            // A layer's uniform, and a copy of it for its drops where it has far sheets (M6 Y6).
            size: LAYER_STRIDE * 2 * MAX_LAYERS as u64,
            usage: wgpu::BufferUsages::UNIFORM | wgpu::BufferUsages::COPY_DST,
            mapped_at_creation: false,
        });
        // A kind's seed never changes, so neither does its table: written once, here.
        let tables: Vec<[u32; 4]> =
            STREAKING.iter().flat_map(|&kind| streak_words(KindLook::of(kind).seed())).collect();
        let streaks = crate::buffer::filled(
            device,
            Some("precipitation streaks"),
            bytemuck::cast_slice(&tables),
            wgpu::BufferUsages::UNIFORM,
        );
        Self {
            device: device.clone(),
            builds: builds.clone(),
            layout,
            pipeline_layout,
            pipeline,
            lookups: None,
            key,
            uniforms,
            streaks,
            draws: Vec::with_capacity(MAX_LAYERS),
            phases: [SheetPhase::default(); KIND_COUNT],
            bound: Mutex::new(None),
        }
    }

    /// Takes the frame's layers: each one this pass draws, with drops, writes its uniform, and a copy of it for
    /// its drops where it has far sheets, which the frame's only layer writes too and never draws through.
    pub(crate) fn prepare(&mut self, queue: &wgpu::Queue, frame: &FrameLayers<'_>) {
        profiling::scope!("PrecipitationDraw::prepare");
        self.draws.clear();
        let mut slots = 0..2 * MAX_LAYERS as u64;
        for (layer, packed) in frame.layers.iter().zip(pack(&mut self.phases, frame)) {
            let (Some(layer), Some((mut gpu, drops, sheets))) = (layer, packed) else { continue };
            let look = frame.settings.look(layer.kind).expect("a packed layer has its kind's look");
            // The water's map where its pipelines read it (M6 H6b), and the drops it ends.
            let water = frame.water.filter(|_| self.key.reads_water());
            gpu.water = water.map_or([0.0; 4], |(_, place)| place);
            let at_water = water.map_or(0, |(map, _)| drops_at_water(map, frame.eye, &look, drops));
            let mut write = |gpu: &GpuLayer| {
                let offset = slots.next().expect("two slots a layer") * LAYER_STRIDE;
                queue.write_buffer(&self.uniforms, offset, bytemuck::bytes_of(gpu));
                offset as u32
            };
            let offset = write(&gpu);
            // Its drops' copy names no sheets, so the shader takes every instance for a drop.
            let drops_offset = if sheets > 0 {
                write(&GpuLayer { storm: [gpu.storm[0], 0.0, gpu.storm[2], gpu.storm[3]], ..gpu })
            } else {
                offset
            };
            let streaks = streak_table(layer.kind).map_or(0, |table| (table * STREAK_TABLE_BYTES) as u32);
            self.draws.push(LayerDraw { offset, drops_offset, streaks, drops, sheets, at_water });
        }
    }

    /// Builds the pipeline over froxel fog's grid (M6 V14b) from `sources` on this thread, unless it's built or the
    /// pass draws in the main pass (no grid there). `layouts` are the frame and view layouts [`Self::new`] took.
    pub(crate) fn build_lookups(
        &mut self,
        layouts: (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
        sources: &ShaderSources,
    ) {
        if let Some(step) = self.lookups_step(layouts) {
            self.lookups = Some(step(sources, &crate::shader_builds::Cancel::default()));
        }
    }

    /// What builds its pipeline over froxel fog's grid (M6 V14b) from a frame's sources, for a warm-up's thread
    /// and [`Self::adopt_lookups`]; `None` where it's built or the pass draws in the main pass (no grid there).
    pub(crate) fn lookups_step(
        &self,
        (frame_layout, view_layout): (&wgpu::BindGroupLayout, &wgpu::BindGroupLayout),
    ) -> Option<Step<PrecipitationLookups>> {
        if self.lookups.is_some() || !self.key.after_resolve {
            return None;
        }
        let (device, builds, key) = (self.device.clone(), self.builds.clone(), self.key.clone());
        let layouts = (frame_layout.clone(), view_layout.clone(), self.layout.clone());
        Some(Box::new(move |sources, _| {
            let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
                label: Some("precipitation froxels"),
                entries: &[
                    wgpu::BindGroupLayoutEntry {
                        binding: 0,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Texture {
                            sample_type: wgpu::TextureSampleType::Float { filterable: true },
                            view_dimension: wgpu::TextureViewDimension::D3,
                            multisampled: false,
                        },
                        count: None,
                    },
                    wgpu::BindGroupLayoutEntry {
                        binding: 1,
                        visibility: wgpu::ShaderStages::FRAGMENT,
                        ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::Filtering),
                        count: None,
                    },
                ],
            });
            let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
                label: Some("precipitation froxels"),
                bind_group_layouts: &[Some(&layouts.0), Some(&layouts.1), Some(&layouts.2), Some(&layout)],
                immediate_size: 0,
            });
            let pipeline =
                build_pipelines(&device, (&pipeline_layout, Grid::Lookups), &key, sources, &builds);
            PrecipitationLookups { layout, pipeline_layout, pipeline, fog: key.fog, bound: Mutex::new(None) }
        }))
    }

    /// The fog's constants its pipelines take (M6 V17).
    pub(crate) fn fog(&self) -> &[(&'static str, f64)] {
        &self.key.fog
    }

    /// Takes the fog's constants `fog` (M6 V17) and builds its pipelines again with them from `sources` on this
    /// thread, unless they have them.
    pub(crate) fn set_fog(&mut self, fog: Vec<(&'static str, f64)>, sources: &ShaderSources) {
        if self.key.fog != fog {
            self.key.fog = fog;
            let pipelines = self.rebuild()(sources, &crate::shader_builds::Cancel::default());
            self.set_pipelines(pipelines);
            if let Some(lookups) = &mut self.lookups {
                lookups.fog.clone_from(&self.key.fog);
            }
        }
    }

    /// Takes in a pass a warm-up made for the same renderer, where a frame or a load before made this one: the
    /// pipelines this one lacks, and all of them where the load brought fog constants (M6 V17) it was built without.
    /// One it built meanwhile over froxel fog's grid is built again from `sources`. A warm-up's from before the
    /// constants this one takes is dropped.
    pub(crate) fn adopt(&mut self, warmed: Self, sources: &ShaderSources) {
        if self.key.fog == warmed.key.fog {
            if let Some(lookups) = warmed.lookups {
                self.adopt_lookups(lookups, sources);
            }
        } else if self.key.fog.iter().all(|constant| warmed.key.fog.contains(constant)) {
            (self.key, self.pipeline) = (warmed.key, warmed.pipeline);
            match (&mut self.lookups, warmed.lookups) {
                (Some(held), None) => {
                    let layout = (&held.pipeline_layout, Grid::Lookups);
                    held.pipeline = build_pipelines(&self.device, layout, &self.key, sources, &self.builds);
                    held.fog.clone_from(&self.key.fog);
                }
                (held, lookups) => *held = lookups,
            }
        }
    }

    /// Takes in what [`Self::lookups_step`] built, unless one was built meanwhile: built again from `sources` on this
    /// thread where the fog's constants changed since the step was made (M6 V17), which [`Self::set_fog`] couldn't
    /// reach.
    pub(crate) fn adopt_lookups(&mut self, mut lookups: PrecipitationLookups, sources: &ShaderSources) {
        if self.lookups.is_some() {
            return;
        }
        if lookups.fog != self.key.fog {
            let layout = (&lookups.pipeline_layout, Grid::Lookups);
            lookups.pipeline = build_pipelines(&self.device, layout, &self.key, sources, &self.builds);
            lookups.fog.clone_from(&self.key.fog);
        }
        self.lookups = Some(lookups);
    }

    /// The fog's constants its pipeline over froxel fog's grid takes, where it has one.
    #[cfg(test)]
    pub(crate) fn lookups_fog(&self) -> Option<&[(&'static str, f64)]> {
        self.lookups.as_ref().map(|lookups| &lookups.fog[..])
    }

    /// Whether its pipeline over froxel fog's grid is built (M6 V14b).
    pub(crate) fn has_lookups(&self) -> bool {
        self.lookups.is_some()
    }

    /// Has the frame draw nothing.
    pub(crate) fn skip(&mut self) {
        self.draws.clear();
    }

    /// Whether the frame has drops to draw.
    pub(crate) fn has_drops(&self) -> bool {
        !self.draws.is_empty()
    }

    /// Whether it draws after temporal AA's resolve.
    pub(crate) fn after_resolve(&self) -> bool {
        self.key.after_resolve
    }

    /// The frame's counters, with `shelter_bytes` resident.
    pub(crate) fn stats(&self, (shelter_bytes, water_bytes): (u64, u64)) -> PrecipitationStats {
        PrecipitationStats {
            layers: self.draws.len() as u32,
            drops: self.draws.iter().map(|draw| draw.drops).sum(),
            sheets: self.draws.iter().map(|draw| draw.sheets).sum(),
            passes: u32::from(self.key.after_resolve && self.has_drops()),
            shelter_bytes,
            pipelines: self.pipeline.count()
                + self.lookups.as_ref().map_or(0, |lookups| lookups.pipeline.count()),
            at_water: self.draws.iter().map(|draw| draw.at_water).sum(),
            water_bytes,
        }
    }

    /// Its pipelines, to build from new sources (shader hot reload, off the frame thread: `shader_builds`), for
    /// [`Self::set_pipelines`] once every changed program built.
    pub(crate) fn rebuild(&self) -> Step<PrecipitationPipelines> {
        let (device, layout, builds) =
            (self.device.clone(), self.pipeline_layout.clone(), self.builds.clone());
        let lookups = self.lookups.as_ref().map(|lookups| lookups.pipeline_layout.clone());
        let key = self.key.clone();
        Box::new(move |sources, _| PrecipitationPipelines {
            plain: build_pipelines(&device, (&layout, Grid::Without), &key, sources, &builds),
            lookups: lookups
                .map(|layout| build_pipelines(&device, (&layout, Grid::Lookups), &key, sources, &builds)),
        })
    }

    /// Takes `pipelines` in; a lookups pipeline built since the rebuild began is kept, and one the rebuild made
    /// replaces it.
    pub(crate) fn set_pipelines(&mut self, pipelines: PrecipitationPipelines) {
        self.pipeline = pipelines.plain;
        if let (Some(lookups), Some(pipeline)) = (self.lookups.as_mut(), pipelines.lookups) {
            lookups.pipeline = pipeline;
        }
    }

    /// The group its draws read: the layers, the streak tables (M6 Y5e), the wind, the shelter and, after the
    /// resolve, the scene prepass's `depth`. Kept from the frame before while those are the same resources, and made
    /// again when one changes (a new shelter texture, the depth's view as the transient pool hands it out).
    fn bind(&self, inputs: &DrawInputs<'_>, depth: Option<&wgpu::TextureView>) -> wgpu::BindGroup {
        let mut bound = self.bound.lock().unwrap_or_else(PoisonError::into_inner);
        let same = |key: &BindKey| {
            key.wind == *inputs.wind
                && key.shelter == *inputs.shelter
                && key.water == *inputs.water
                && key.depth.as_ref() == depth
        };
        if let Some((_, group)) = bound.as_ref().filter(|(key, _)| same(key)) {
            return group.clone();
        }
        let layer = wgpu::BufferBinding {
            buffer: &self.uniforms,
            offset: 0,
            size: wgpu::BufferSize::new(size_of::<GpuLayer>() as u64),
        };
        let streaks = wgpu::BufferBinding {
            buffer: &self.streaks,
            offset: 0,
            size: wgpu::BufferSize::new(STREAK_TABLE_BYTES),
        };
        let entries = [
            wgpu::BindGroupEntry { binding: 8, resource: wgpu::BindingResource::Buffer(layer) },
            wgpu::BindGroupEntry { binding: 9, resource: inputs.wind.as_entire_binding() },
            wgpu::BindGroupEntry { binding: 13, resource: wgpu::BindingResource::Buffer(streaks) },
            wgpu::BindGroupEntry {
                binding: 10,
                resource: wgpu::BindingResource::TextureView(inputs.shelter),
            },
            wgpu::BindGroupEntry { binding: 12, resource: wgpu::BindingResource::TextureView(inputs.water) },
            wgpu::BindGroupEntry {
                binding: 11,
                resource: wgpu::BindingResource::TextureView(depth.unwrap_or(inputs.shelter)),
            },
        ];
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some(PASS),
            layout: &self.layout,
            entries: &entries[..if depth.is_some() { 6 } else { 5 }],
        });
        let key = BindKey {
            wind: inputs.wind.clone(),
            shelter: inputs.shelter.clone(),
            water: inputs.water.clone(),
            depth: depth.cloned(),
        };
        *bound = Some((key, group.clone()));
        group
    }

    /// Draws each layer into `pass`, groups 0 and 1 bound: four vertices a drop or a far sheet, two triangles.
    /// Every layer's far sheets first, farthest first (M6 Y5), then every layer's drops over them, so in a blend
    /// of two kinds a later layer's sheets never veil an earlier layer's drops (M6 Y6). Where `pipelines` fuse the
    /// sheets (M6 Y5c), each layer's draw through their own pipeline, [`SHEET_GROUP`] to an instance.
    fn draw_layers(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        pipelines: &PassPipelines,
        group: &wgpu::BindGroup,
    ) -> PassCounts {
        let mut counts = PassCounts::default();
        if let Some(sheets) = &pipelines.sheets {
            let mut layered = self.draws.iter().filter(|draw| draw.sheets > 0).peekable();
            if layered.peek().is_some() {
                pass.set_pipeline(sheets);
            }
            for draw in layered {
                let groups = draw.sheets.div_ceil(SHEET_GROUP);
                pass.set_bind_group(2, group, &[draw.offset, draw.streaks]);
                pass.draw(0..4, 0..groups);
                counts = counts.plus(&PassCounts::call(groups, 2));
            }
            pass.set_pipeline(&pipelines.drops);
            for draw in &self.draws {
                pass.set_bind_group(2, group, &[draw.drops_offset, draw.streaks]);
                pass.draw(0..4, 0..draw.drops);
                counts = counts.plus(&PassCounts::call(draw.drops, 2));
            }
            return counts;
        }
        pass.set_pipeline(&pipelines.drops);
        // One layer draws in one call, as Y5's did: its sheets are its first instances, so they already lie under
        // its drops, and a steady rain's frame keeps its draw count.
        if let [draw] = self.draws.as_slice() {
            pass.set_bind_group(2, group, &[draw.offset, draw.streaks]);
            pass.draw(0..4, 0..draw.sheets + draw.drops);
            return PassCounts::call(draw.sheets + draw.drops, 2);
        }
        for draw in self.draws.iter().filter(|draw| draw.sheets > 0) {
            pass.set_bind_group(2, group, &[draw.offset, draw.streaks]);
            pass.draw(0..4, 0..draw.sheets);
            counts = counts.plus(&PassCounts::call(draw.sheets, 2));
        }
        for draw in &self.draws {
            pass.set_bind_group(2, group, &[draw.drops_offset, draw.streaks]);
            pass.draw(0..4, 0..draw.drops);
            counts = counts.plus(&PassCounts::call(draw.drops, 2));
        }
        counts
    }

    /// Draws at the end of the main pass, its view group bound as group 1: without temporal AA.
    pub(crate) fn draw_main(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        frame: &wgpu::BindGroup,
        inputs: &DrawInputs<'_>,
    ) -> PassCounts {
        if self.key.after_resolve || self.draws.is_empty() {
            return PassCounts::default();
        }
        let group = self.bind(inputs, None);
        pass.set_bind_group(0, frame, &[]);
        self.draw_layers(pass, &self.pipeline, &group)
    }

    /// The group 3 of its pipelines over froxel fog's grid: the grid's gathered texture and its sampler (M6 V14b).
    fn bind_lookups(
        &self,
        lookups: &PrecipitationLookups,
        (grid, sampler): (&wgpu::TextureView, &wgpu::Sampler),
    ) -> wgpu::BindGroup {
        let mut bound = lookups.bound.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some((_, group)) = bound.as_ref().filter(|(held, _)| held == grid) {
            return group.clone();
        }
        let group = self.device.create_bind_group(&wgpu::BindGroupDescriptor {
            label: Some("precipitation froxels"),
            layout: &lookups.layout,
            entries: &[
                wgpu::BindGroupEntry { binding: 0, resource: wgpu::BindingResource::TextureView(grid) },
                wgpu::BindGroupEntry { binding: 1, resource: wgpu::BindingResource::Sampler(sampler) },
            ],
        });
        *bound = Some((grid.clone(), group.clone()));
        group
    }

    /// What draws it over temporal AA's frame, after the effects (`after_resolve`): its groups, made from the
    /// scene prepass's `depth`. `lookup` is froxel fog's grid on a frame that lights it (M6 V14b), which it draws over
    /// through its pipelines for that, once built.
    pub(crate) fn bind_after<'a>(
        &'a self,
        depth: &wgpu::TextureView,
        inputs: &DrawInputs<'_>,
        lookup: Option<(&wgpu::TextureView, &wgpu::Sampler)>,
    ) -> PrecipitationAfter<'a> {
        let group = self.bind(inputs, Some(depth));
        let lookups = self
            .lookups
            .as_ref()
            .zip(lookup)
            .map(|(lookups, lookup)| (&lookups.pipeline, self.bind_lookups(lookups, lookup)));
        PrecipitationAfter { draw: self, group, lookups }
    }
}

/// What draws the rain and snow over temporal AA's frame ([`PrecipitationDraw::after_resolve`]), its groups made
/// before the pass it draws in begins.
#[derive(Debug)]
pub(crate) struct PrecipitationAfter<'a> {
    draw: &'a PrecipitationDraw,
    group: wgpu::BindGroup,
    /// Its pipelines over froxel fog's grid and their group 3, on a frame that lights the grid.
    lookups: Option<(&'a PassPipelines, wgpu::BindGroup)>,
}

impl PrecipitationAfter<'_> {
    /// Draws into `pass`, over what the effects drew. `frame` and `view` are groups 0 and 1.
    pub(crate) fn draw(
        &self,
        pass: &mut wgpu::RenderPass<'_>,
        (frame, view): (&wgpu::BindGroup, &wgpu::BindGroup),
    ) -> PassCounts {
        pass.set_bind_group(0, frame, &[]);
        pass.set_bind_group(1, view, &[0]);
        let pipelines = match &self.lookups {
            Some((pipelines, grid)) => {
                pass.set_bind_group(3, grid, &[]);
                *pipelines
            }
            None => &self.draw.pipeline,
        };
        self.draw.draw_layers(pass, pipelines, &self.group)
    }
}

/// The frame's layers as their draws read them, in the frame's order, each with its drops and far sheets: none
/// for a layer that draws no drop. Sums each kind's phases in `phases`, by its kind (M6 Z3).
fn pack(
    phases: &mut [SheetPhase; KIND_COUNT],
    frame: &FrameLayers<'_>,
) -> [Option<(GpuLayer, u32, u32)>; MAX_LAYERS] {
    let mut packed = [None; MAX_LAYERS];
    for (layer, packed) in frame.layers.iter().zip(&mut packed) {
        let Some(layer) = layer else { continue };
        let Some(look) = frame.settings.look(layer.kind) else { continue };
        let drops = frame.settings.drops(layer);
        if drops == 0 {
            continue;
        }
        let sheets = frame.settings.sheets(layer);
        let mut gpu = GpuLayer::new(layer, &look, (drops, sheets), frame.place);
        let drift = gpu.motion[1];
        let carry = [frame.air[0] * drift, frame.air[1] * drift];
        let fall = (gpu.motion[0], 2.0 * gpu.shape[1]);
        (gpu.phases, gpu.carries) = phases[kind_place(layer.kind)].at(frame.time, fall, carry);
        *packed = Some((gpu, drops, sheets));
    }
    packed
}

/// What a frame's layers are drawn with ([`PrecipitationDraw::prepare`]).
pub(crate) struct FrameLayers<'a> {
    pub layers: &'a [Option<Layer>; MAX_LAYERS],
    /// The frame's time, seconds, unwrapped.
    pub time: f64,
    /// The global wind's air across the ground, m/s a unit of drift (`WindState::direction`'s xz times its w).
    pub air: [f32; 2],
    pub settings: PrecipitationSettings,
    /// The shelter's place ([`ShelterTexture::place`]).
    pub place: [f32; 4],
    /// The water's map and its place (M6 H6b), where the stage handed one.
    pub water: Option<(&'a ShelterMap, [f32; 4])>,
    /// The main view's eye, in the world.
    pub eye: [f32; 3],
}

/// The share of a box of `look`'s about `eye` under the water's rest surface on `map`, of its `drops` (M6 H6b): the
/// drops that end at the water, since the hash spreads a layer's drops evenly through its box. Read at its columns a
/// metre apart, each column's share its height under the surface; a column off the map or over no water holds none.
/// An estimate of what the vertex stage ends, which tests each drop's lowest point against the map's texel and any
/// roof over it: it counts for the stats alone.
fn drops_at_water(map: &ShelterMap, eye: [f32; 3], look: &KindLook, drops: u32) -> u32 {
    let [half, half_height] = look.half_box;
    let floor = eye[1] + look.lift - half_height;
    let columns = (2.0 * half).ceil() as i32;
    let mut under = 0.0_f64;
    for row in 0..columns {
        for column in 0..columns {
            let x = eye[0] - half + column as f32 + 0.5;
            let z = eye[2] - half + row as f32 + 0.5;
            if let Some(surface) = map.height_at(x, z) {
                under += f64::from(((surface - floor) / (2.0 * half_height)).clamp(0.0, 1.0));
            }
        }
    }
    let share = under / f64::from((columns * columns).max(1));
    (share * f64::from(drops)).round() as u32
}

/// How far a far sheet's pattern scrolls before it repeats, meters: `precipitation.wgsl`'s streak length (7) and
/// billow size (14, its second octave 7) both divide it.
const SHEET_FALL_PERIOD: f64 = 14.0;

/// How many cycles a drop's slot runs through before its places repeat: `precipitation.wgsl` hashes a slot's
/// cycle modulo 256, so the drops' phase wraps by whole periods of it and no drop moves at the wrap (M6 Z3).
const DROP_CYCLES: f64 = 256.0;

/// How far the wind carries a far sheet's pattern on one carry, meters, from one setting back to the next: the
/// carry in full view is within a quarter of it, so at the nearest sheet (30 m) its columns stay within 10% of
/// their spacing however long the wind blows.
const SHEET_CARRY_SPAN: f64 = 12.0;

/// A layer's phases (M6 Y5): how far its far sheets' pattern has fallen, and two carries by the wind; and, from
/// the same fall, how many boxes' heights its drops have fallen (M6 Z3), so a blend of speed moves no drop and
/// the shaders' clock wrapping at an hour jumps none.
///
/// Each phase is its rate times the frame's time plus an offset, the offset moved when the rate changes so the
/// phase carries on from where it stood: steady weather gives the closed form at any frame rate (to rounding: a
/// carry set back on another frame rounds differently in `f64`), and a blend of speed or wind changes how fast
/// the pattern moves, never where it stands. The carries are flow-map-like: each
/// runs a saw over [`SHEET_CARRY_SPAN`] meters of wind, half a saw apart, weighted by a triangle that is nought
/// where it is set back, so the pattern is never carried more than a few meters (an unbounded carry, dotted
/// with each pixel's own tangent around the ring, shears the pattern finer the longer the wind blows). A tier
/// change rebuilds the draw and sets the phases back, so the sheets jump once there.
#[derive(Clone, Copy, Debug, Default)]
struct SheetPhase {
    /// The fall's, the carry's and the wind's speed's rates, m/s, as they were last frame; `None` before a
    /// first frame.
    rates: Option<[f64; 4]>,
    offsets: [f64; 4],
    /// Each carry's saw, as last set back, and where the wind's whole carry stood then, less half a span.
    bases: [Option<(f64, [f64; 2])>; 2],
}

impl SheetPhase {
    /// The phases at `time` for a fall of `fall` m/s through a box `height` meters tall and a carry of `carry`
    /// m/s: the fall, wrapped to [`SHEET_FALL_PERIOD`], the first carry's weight, and the drops' cycles, the fall
    /// in boxes' heights wrapped to [`DROP_CYCLES`]; and the two carries, meters.
    fn at(&mut self, time: f64, (fall, height): (f32, f32), carry: [f32; 2]) -> ([f32; 4], [f32; 4]) {
        let (x, z) = (f64::from(carry[0]), f64::from(carry[1]));
        let speed = x.hypot(z);
        let rates = [f64::from(fall), x, z, speed];
        if let Some(held) = self.rates
            && held != rates
        {
            for ((offset, held), rate) in self.offsets.iter_mut().zip(held).zip(rates) {
                *offset += (held - rate) * time;
            }
        }
        self.rates = Some(rates);
        let [fall, across, along, travelled] =
            [0, 1, 2, 3].map(|axis| rates[axis] * time + self.offsets[axis]);
        let toward = if speed > 0.0 { [x / speed, z / speed] } else { [0.0; 2] };
        let mut carries = [0.0; 4];
        let mut weight = 0.0;
        for (index, base) in self.bases.iter_mut().enumerate() {
            let saws = travelled / SHEET_CARRY_SPAN + 0.5 * index as f64;
            let (saw, share) = (saws.floor(), saws - saws.floor());
            // Set back where its weight is nought: to half a span against the wind, then carried on.
            if base.is_none_or(|(held, _)| held != saw) {
                let back = (share - 0.5) * SHEET_CARRY_SPAN;
                *base = Some((saw, [across - toward[0] * back, along - toward[1] * back]));
            }
            let start = base.map_or([0.0; 2], |(_, start)| start);
            carries[2 * index] = (across - start[0]) as f32;
            carries[2 * index + 1] = (along - start[1]) as f32;
            if index == 0 {
                weight = 1.0 - (2.0 * share - 1.0).abs();
            }
        }
        let cycles = (fall / f64::from(height)).rem_euclid(DROP_CYCLES);
        ([fall.rem_euclid(SHEET_FALL_PERIOD) as f32, weight as f32, cycles as f32, 0.0], carries)
    }
}

/// What the draws bind beside their own: the frame's wind, the shelter and the water's map (M6 H6b).
#[derive(Clone, Copy)]
pub(crate) struct DrawInputs<'a> {
    pub wind: &'a wgpu::Buffer,
    pub shelter: &'a wgpu::TextureView,
    pub water: &'a wgpu::TextureView,
}

/// What blends premultiplied light over what's behind, and keeps scene color's alpha (post's character mask).
const BLEND: wgpu::BlendState = wgpu::BlendState {
    color: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::One,
        dst_factor: wgpu::BlendFactor::OneMinusSrcAlpha,
        operation: wgpu::BlendOperation::Add,
    },
    alpha: wgpu::BlendComponent {
        src_factor: wgpu::BlendFactor::Zero,
        dst_factor: wgpu::BlendFactor::One,
        operation: wgpu::BlendOperation::Add,
    },
};

/// Which of the pass's pipeline sets: the plain one, after the resolve or in the main pass, or the one over froxel
/// fog's grid (M6 V14b), after the resolve alone.
#[derive(Clone, Copy, Debug)]
enum Grid {
    Without,
    Lookups,
}

/// Builds one of the pass's pipeline sets (see the [module docs](self#where-it-draws)) on `layout`: the drops' and,
/// where `key` fuses them, the far sheets' (M6 Y5c).
fn build_pipelines(
    device: &wgpu::Device,
    (layout, grid): (&wgpu::PipelineLayout, Grid),
    key: &PipelineKey,
    sources: &ShaderSources,
    builds: &PipelineBuilds,
) -> PassPipelines {
    let module = shaders::module(device, Program::Precipitation, sources);
    let after_resolve = key.after_resolve;
    let drops = match (grid, after_resolve) {
        (Grid::Lookups, _) => "fs_precipitation_froxels",
        (Grid::Without, true) => "fs_precipitation_resolved",
        (Grid::Without, false) => "fs_precipitation",
    };
    let sheets = match grid {
        Grid::Lookups => "fs_precipitation_sheets_froxels",
        Grid::Without => "fs_precipitation_sheets",
    };
    let build = |entries| build_pipeline(device, (layout, &module, entries), key, builds);
    PassPipelines {
        drops: build(("vs_precipitation", drops)),
        sheets: key.sheets.then(|| build(("vs_precipitation_sheets", sheets))),
    }
}

/// Builds one of the pass's pipelines on `layout` from `module` through its vertex and fragment `entries`.
fn build_pipeline(
    device: &wgpu::Device,
    (layout, module, (vertex, fragment)): (&wgpu::PipelineLayout, &wgpu::ShaderModule, (&str, &str)),
    key: &PipelineKey,
    builds: &PipelineBuilds,
) -> wgpu::RenderPipeline {
    let ((samples, depth_format), after_resolve) = (key.target, key.after_resolve);
    let mut constants = vec![(AFTER_RESOLVE_CONSTANT, if after_resolve { 1.0 } else { 0.0 })];
    constants.extend_from_slice(&key.constants);
    constants.extend_from_slice(&key.fog);
    if key.reads_water() {
        constants.push((WATER_CONSTANT, 1.0));
    }
    let compilation_options =
        wgpu::PipelineCompilationOptions { constants: &constants, ..Default::default() };
    let depth_stencil = (!after_resolve).then(|| wgpu::DepthStencilState {
        format: depth_format,
        depth_write_enabled: Some(false),
        depth_compare: Some(wgpu::CompareFunction::GreaterEqual),
        stencil: Default::default(),
        bias: Default::default(),
    });
    let samples = if after_resolve { 1 } else { samples };
    builds.render(
        device,
        PipelineFamily::Precipitation,
        &wgpu::RenderPipelineDescriptor {
            label: Some(PASS),
            layout: Some(layout),
            vertex: wgpu::VertexState {
                module,
                entry_point: Some(vertex),
                compilation_options: compilation_options.clone(),
                buffers: &[],
            },
            primitive: wgpu::PrimitiveState {
                topology: wgpu::PrimitiveTopology::TriangleStrip,
                ..Default::default()
            },
            depth_stencil,
            multisample: wgpu::MultisampleState { count: samples, ..Default::default() },
            fragment: Some(wgpu::FragmentState {
                module,
                entry_point: Some(fragment),
                compilation_options,
                targets: &[Some(wgpu::ColorTargetState {
                    format: SCENE_COLOR_FORMAT,
                    blend: Some(BLEND),
                    write_mask: wgpu::ColorWrites::COLOR,
                })],
            }),
            multiview_mask: None,
            cache: builds.cache(),
        },
    )
}

#[cfg(test)]
mod tests {
    use sapphire_look::vfx::stateless::particles_unit;

    use super::*;

    fn layer(kind: PrecipitationKind, density: f32) -> Layer {
        Layer { kind, density, size: 1.0, speed: 1.0 }
    }

    const KINDS: [PrecipitationKind; 4] =
        [PrecipitationKind::Rain, PrecipitationKind::Snow, PrecipitationKind::Hail, PrecipitationKind::Dust];

    #[test]
    fn a_layer_draws_its_densitys_share_of_the_tiers_drops_of_every_kind() {
        let settings = PrecipitationSettings { drops: 8_000, ..PrecipitationSettings::default() };
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, 1.0)), 8_000);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Snow, 0.25)), 2_000);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, 4.0)), 8_000, "held to the full density");
        assert_eq!(settings.drops(&layer(PrecipitationKind::Rain, f32::NAN)), 0);
        assert_eq!(settings.drops(&layer(PrecipitationKind::Hail, 0.6)), 4_800, "M6 Y5");
        assert_eq!(settings.drops(&layer(PrecipitationKind::Dust, 0.9)), 7_200, "M6 Y5");
        // The arm that is W6's draw: rain and snow as before, hail and dust none.
        let w6 = PrecipitationSettings { kinds: PrecipitationKinds::RainSnow, ..settings };
        assert_eq!(w6.drops(&layer(PrecipitationKind::Snow, 0.25)), 2_000);
        assert_eq!(w6.drops(&layer(PrecipitationKind::Hail, 1.0)), 0);
        assert_eq!(w6.drops(&layer(PrecipitationKind::Dust, 1.0)), 0);
        assert!(PrecipitationSettings { drops: MAX_DROPS + 1, ..settings }.validate().is_err());
        let too_many = PrecipitationSettings { far_sheets: MAX_FAR_SHEETS + 1, ..settings };
        assert_eq!(too_many.validate(), Err(("precipitation.far_sheets", "must be within 0..=8")));
    }

    /// M6 Y5: 3, 3, 2 and 1 far sheets a layer by tier, curl on all but Mobile-Low; a layer draws them from a
    /// density past a quarter, none under the `RainSnow` arm, whose pipeline takes no constant but the tier's splashes (M6 Z3).
    #[test]
    fn the_far_sheets_and_the_curl_go_by_tier_and_density() {
        let tiers: Vec<_> = crate::quality::TierTable::shipped()
            .tiers()
            .iter()
            .map(|tier| {
                let settings = tier.render_settings().precipitation;
                (tier.id, settings.far_sheets, settings.curl, settings.kinds)
            })
            .collect();
        use crate::quality::TierId::*;
        let all = PrecipitationKinds::All;
        for expected in [
            (DesktopHigh, 3, true, all),
            (DesktopLow, 3, true, all),
            (MobileHigh, 2, true, all),
            (MobileLow, 1, false, all),
        ] {
            assert!(tiers.contains(&expected), "{expected:?} in {tiers:?}");
        }
        let settings = PrecipitationSettings::default();
        for kind in KINDS {
            assert_eq!(settings.sheets(&layer(kind, 0.25)), 0, "{kind:?}: a drizzle has none");
            assert_eq!(settings.sheets(&layer(kind, 0.3)), 3, "{kind:?}");
            assert_eq!(settings.sheets(&layer(kind, f32::NAN)), 0, "{kind:?}");
        }
        let w6 = PrecipitationSettings { kinds: PrecipitationKinds::RainSnow, ..settings };
        assert_eq!(w6.sheets(&layer(PrecipitationKind::Rain, 1.0)), 0);
        let wind = WindSettings { volumes: 4, cpu_volumes: 4 };
        assert_eq!(
            w6.constants(&wind),
            [("PRECIPITATION_SPLASHES", 1.0)],
            "W6's pipeline, the tier's splashes"
        );
        assert_eq!(
            settings.constants(&wind),
            [
                ("PRECIPITATION_SPLASHES", 1.0),
                ("PRECIPITATION_STORM", 1.0),
                ("PRECIP_CURL", 1.0),
                ("WIND_VOLUMES", 4.0),
                ("PRECIPITATION_SHEET_TABLE", 1.0)
            ]
        );
        let flat = PrecipitationSettings { curl: false, ..settings };
        assert_eq!(flat.constants(&wind)[2], ("PRECIP_CURL", 0.0));
        // M6 Y5e: the sheets' streaks from their kind's table on every tier, hashed for the probes' arm alone.
        for tier in crate::quality::TierTable::shipped().tiers() {
            let streaks = tier.render_settings().precipitation.sheet_streaks;
            assert_eq!(streaks, SheetStreaks::Table, "{:?}", tier.id);
        }
        let hashed = PrecipitationSettings { sheet_streaks: SheetStreaks::Hash, ..settings };
        assert_eq!(hashed.constants(&wind)[4], ("PRECIPITATION_SHEET_TABLE", 0.0));
    }

    /// M6 Y5: hail hops once, a short hop off what it lands on (its speed off it a share of its fall); no other
    /// kind does. Snow and dust curl most, rain least; dust's sheets are the thickest, a sandstorm's wall.
    #[test]
    fn hail_hops_short_and_snow_and_dust_curl_most() {
        let looks = KINDS.map(KindLook::of);
        let hail = GpuLayer::new(&layer(PrecipitationKind::Hail, 1.0), &looks[2], (100, 3), [0.0; 4]);
        let speed = hail.storm[3];
        let (height, lasts) = (speed * speed / (2.0 * 9.81), 2.0 * speed / 9.81);
        assert!((0.15..0.5).contains(&height) && (0.2..0.7).contains(&lasts), "{height} m over {lasts} s");
        // A whole hop draws: one lasts less than a fall through the box, so the shader's image a box lower
        // (a stone that came back in at the top) holds it to its end, at up to half again the presets' speed.
        // And a stone is a pellet, its half length at most three half widths.
        for speed in [1.0, 1.2, 1.5] {
            let stones = Layer { speed, ..layer(PrecipitationKind::Hail, 1.0) };
            let gpu = GpuLayer::new(&stones, &looks[2], (100, 3), [0.0; 4]);
            let (fall, hop, half_height) = (gpu.motion[0], gpu.storm[3], gpu.shape[1]);
            let (lasts, period) = (2.0 * hop / 9.81, 2.0 * half_height / fall);
            assert!(lasts < period, "at {speed}: a hop of {lasts} s in a fall of {period} s");
            let half_length = 0.5 * fall * gpu.motion[3];
            assert!(half_length <= 3.0 * gpu.motion[2], "at {speed}: {half_length} m long");
        }
        for (look, kind) in looks.iter().zip(KINDS) {
            let gpu = GpuLayer::new(&layer(kind, 1.0), look, (100, 3), [0.0; 4]);
            assert_eq!(gpu.storm[3] > 0.0, kind == PrecipitationKind::Hail, "{kind:?} hops");
        }
        let [rain, snow, hail, dust] = looks;
        assert!(rain.curl < hail.curl && hail.curl < snow.curl && snow.curl < dust.curl);
        assert!(looks.iter().all(|look| look.sheet <= dust.sheet));
    }

    #[test]
    fn a_height_reads_back_at_or_above_itself_within_a_unit() {
        for height in [-12.0_f32, -0.01, 0.0, 0.015, 3.5, 3.51, 700.25] {
            let read = decode_height(encode_height(height)).expect("a height stands");
            assert!(read >= height && read - height < 1.0 / SHELTER_UNITS_PER_METER, "{height} read {read}");
        }
        assert_eq!(encode_height(f32::NAN), SHELTER_OPEN);
        assert_eq!(decode_height(SHELTER_OPEN), None);
        assert_eq!(encode_height(-5_000.0), 1, "held to the lowest height, never open");
        assert_eq!(encode_height(5_000.0), u16::MAX);
    }

    #[test]
    fn a_map_reads_its_texels_by_place_and_nothing_off_it() {
        let mut map = ShelterMap::open([-4.0, 10.0], 2.0, 4);
        assert!(map.is_valid());
        map.heights[2 * 4 + 1] = encode_height(3.0);
        // Texel (1, 2) is x in [-3.5, -3), z in [11, 11.5).
        assert_eq!(map.height_at(-3.25, 11.25), Some(3.0));
        assert_eq!(map.height_at(-3.75, 11.25), None, "open");
        assert_eq!(map.height_at(-4.01, 11.25), None, "off the map");
        assert_eq!(map.height_at(-2.0, 12.0), None, "past its far edge");
        assert_eq!(map.bytes(), 32);
        assert!(!ShelterMap { size: 3, ..map.clone() }.is_valid(), "a texel short");
        assert!(!ShelterMap { texels_per_meter: 0.0, ..map }.is_valid());
    }

    /// The sheets' phases (M6 Y5): steady weather is the closed form at any frame rate, to rounding, and a change
    /// of rate moves how fast they go from where they stand, never jumping them.
    #[test]
    fn the_sheets_phases_carry_on_through_a_change_of_speed_or_wind() {
        let near = |a: [f32; 4], b: [f32; 4]| a.iter().zip(b).all(|(a, b)| (a - b).abs() < 1e-4);
        let (mut sixty, mut thirty) = (SheetPhase::default(), SheetPhase::default());
        for frame in 0..600 {
            let time = f64::from(frame) / 60.0;
            let a = sixty.at(time, (8.0, 20.0), [1.5, -0.5]);
            if frame % 2 == 0 {
                let b = thirty.at(time, (8.0, 20.0), [1.5, -0.5]);
                assert!(near(a.0, b.0) && near(a.1, b.1), "at {time}: {a:?} and {b:?}");
            }
        }
        let (steady, carries) = SheetPhase::default().at(10.0, (8.0, 20.0), [1.5, -0.5]);
        assert_eq!(steady[0], (80.0_f64.rem_euclid(SHEET_FALL_PERIOD)) as f32);
        // 15.8 m of wind: the first carry 3.8 m past its setting back, the second 9.8 m past.
        let travelled = 10.0 * 1.5_f32.hypot(0.5);
        let first = travelled.rem_euclid(12.0) - 6.0;
        assert!((carries[0].hypot(carries[1]) - first.abs()).abs() < 1e-3, "{carries:?}");
        assert!((steady[1] - (1.0 - (2.0 * travelled.rem_euclid(12.0) / 12.0 - 1.0).abs())).abs() < 1e-5);

        let mut phase = SheetPhase::default();
        let (before, held) = phase.at(1_800.0, (8.0, 20.0), [1.0, 0.0]);
        let (after, carried) = phase.at(1_800.0 + 1.0 / 60.0, (10.4, 20.0), [2.8, 0.0]);
        let moved = |a: f32, b: f32, period: f32| (b - a).rem_euclid(period);
        assert!(moved(before[0], after[0], 14.0) < 0.2, "{before:?} to {after:?}");
        assert!((after[1] - before[1]).abs() < 0.01, "{before:?} to {after:?}");
        assert!((carried[0] - held[0]).abs() < 0.05 || after[1] < 0.01, "{held:?} to {carried:?}");
    }

    /// S8 (M6 Y5): through ten minutes of a steady wind, the nearest sheet's columns are as close together as
    /// designed within 10% in the carry in fuller view; through a turn of the wind or a reversal, at any phase of
    /// the saws, within 2×; and within 10% again from two saws after it.
    #[test]
    fn the_sheets_columns_keep_their_spacing_however_long_the_wind_blows() {
        // The fewest and the most columns a radian about the eye, against the design, when carry `carry` is
        // dotted with each bearing's own tangent at `distance` (precipitation.wgsl's `precipitation_sheet_cover`).
        let spacing = |carry: [f32; 2], distance: f32| {
            let turns =
                |bearing: f32| bearing - (carry[0] * bearing.cos() - carry[1] * bearing.sin()) / distance;
            let (mut narrowest, mut widest) = (f32::MAX, 0.0_f32);
            for step in 0..360 {
                let bearing = (step as f32).to_radians();
                let rate = (turns(bearing + 1e-3) - turns(bearing - 1e-3)) / 2e-3;
                narrowest = narrowest.min(rate);
                widest = widest.max(rate);
            }
            (narrowest, widest)
        };
        // The carry in fuller view's columns a radian, between `fewest` and `most` times the design.
        let holds = |phase: &mut SheetPhase, frame: u32, wind: [f32; 2], (fewest, most): (f32, f32)| {
            let time = f64::from(frame) / 60.0;
            let ([_, weight, ..], carries) = phase.at(time, (8.0, 20.0), wind);
            let index = usize::from(weight < 0.5);
            let (narrowest, widest) = spacing([carries[2 * index], carries[2 * index + 1]], 30.0);
            assert!(
                narrowest >= fewest - 1e-3 && widest <= most + 1e-3,
                "at {time} s in {wind:?}: {narrowest} to {widest}, against {fewest} to {most}"
            );
        };
        let (steady, tenth, twice) = ([7.5, 0.0], (0.9, 1.1), (0.5, 2.0));
        let mut phase = SheetPhase::default();
        for frame in 0..=36_000 {
            holds(&mut phase, frame, steady, tenth);
        }
        // A saw is 96 frames at 7.5 m/s, a carry set back at frame 36,000: turn at every eighth frame of one,
        // from the frame after that reset, so a reversal one frame after a reset, the limit, is among them.
        for start in (36_001..36_097).step_by(8) {
            for turned in [[-12.0, 16.0], [-7.5, 0.0]] {
                let mut turning = phase;
                for frame in start..start + 480 {
                    // Two saws of the new wind take at most 3.2 s; after them the bound is 10% again.
                    holds(&mut turning, frame, turned, if frame < start + 240 { twice } else { tenth });
                }
            }
            for frame in start..start + 8 {
                holds(&mut phase, frame, steady, tenth);
            }
        }
    }

    /// The weather frames of `blends` at 60 Hz from `start` seconds, through the presets' document, each frame's
    /// layers packed by kind: what each kind's draw reads, frame by frame.
    fn packed_by_kind(blends: &[(&str, &str, f32)], start: f64) -> Vec<[Option<GpuLayer>; 4]> {
        let document = sapphire_tod::weather::WeatherDocument::from_ron(include_str!(
            "../../../content/weather/presets.weather.ron"
        ))
        .expect("the presets read");
        let state = |name: &str| document.state(name).expect("a preset");
        let mut phases = [SheetPhase::default(); KIND_COUNT];
        blends
            .iter()
            .enumerate()
            .map(|(frame, &(from, to, weight))| {
                let blend =
                    sapphire_tod::weather::WeatherBlend { from: Some(state(from)), to: state(to), weight };
                let layers = document.frame_over(Some(blend), None).precipitation;
                let frame = FrameLayers {
                    layers: &layers,
                    time: start + frame as f64 / 60.0,
                    air: [2.0, -1.0],
                    settings: PrecipitationSettings::default(),
                    place: [0.0; 4],
                    water: None,
                    eye: [0.0; 3],
                };
                let mut kinds = [None; 4];
                for (gpu, ..) in pack(&mut phases, &frame).into_iter().flatten() {
                    kinds[gpu.counts[0] as usize] = Some(gpu);
                }
                kinds
            })
            .collect()
    }

    /// Z3 1a: a layer is its kind's, wherever the frame lists it. Rain to snow ending (weight 0.999, then the
    /// snow alone) keeps the snow's seed and its sheets' phases where a snow that was alone all along has them;
    /// and a change turned back, which swaps the two layers' places in the frame, moves neither.
    #[test]
    fn a_layer_keeps_its_seed_and_phases_by_kind_through_a_change() {
        const SNOW: usize = 1;
        let ending = packed_by_kind(&[("rain", "snow", 0.999), ("rain", "snow", 1.0)], 1_800.0);
        let alone = packed_by_kind(&[("snow", "snow", 1.0), ("snow", "snow", 1.0)], 1_800.0);
        for frame in 0..2 {
            let (a, b) = (ending[frame][SNOW].expect("snow falls"), alone[frame][SNOW].expect("snow falls"));
            assert_eq!(a.counts[3], b.counts[3], "frame {frame}: the snow's seed");
            assert_eq!((a.phases, a.carries), (b.phases, b.carries), "frame {frame}: the snow's sheets");
        }
        let onward = packed_by_kind(&[("rain", "snow", 0.75), ("rain", "snow", 0.75)], 1_800.0);
        let turned = packed_by_kind(&[("rain", "snow", 0.75), ("snow", "rain", 0.25)], 1_800.0);
        assert_eq!(onward[1], turned[1], "a change turned back moves no layer");
        assert!(onward[1][0].is_some() && onward[1][SNOW].is_some());
    }

    /// The shaders' clock, which wraps at an hour (`FrameUniforms::time`).
    const SHADER_CLOCK: f64 = sapphire_assets::material::SHADER_TIME_PERIOD;

    /// A drop's cycle and its age in it, seconds, as `vs_precipitation` reckons them for a slot whose phase is
    /// `unit`: from the layer's phases, whatever the shaders' clock reads.
    fn drop_cycle(gpu: &GpuLayer, unit: f32) -> (f32, f32) {
        let period = 2.0 * gpu.shape[1] / gpu.motion[0];
        let cycles = gpu.phases[2] + unit;
        let cycle = cycles.floor();
        (cycle, (cycles - cycle) * period)
    }

    /// Z3 1b: a drop's place is its slot's cycle and its age in it, whose rate a change of speed moves and never
    /// the place. Through two seconds of drizzle easing toward rain at 60 Hz, half an hour on, every slot steps at
    /// most one cycle a frame and ages by the frame's time within 5% within one; and so it does across the
    /// shaders' clock's wrap.
    #[test]
    fn a_drops_cycle_runs_on_through_a_change_of_speed_and_the_clocks_wrap() {
        let units: Vec<f32> = (0..64).map(|slot| (slot as f32 + 0.5) / 64.0).collect();
        let run = |start: f64, speed: &dyn Fn(f64) -> f32| {
            let mut phases = [SheetPhase::default(); KIND_COUNT];
            let mut last: Option<Vec<(f32, f32)>> = None;
            for frame in 0..120 {
                let time = start + f64::from(frame) / 60.0;
                let rain = Layer { speed: speed(time), ..layer(PrecipitationKind::Rain, 1.0) };
                let layers = [Some(rain), None, None];
                let settings = PrecipitationSettings::default();
                let frame_layers = FrameLayers {
                    layers: &layers,
                    time,
                    air: [0.0; 2],
                    settings,
                    place: [0.0; 4],
                    water: None,
                    eye: [0.0; 3],
                };
                let (gpu, ..) = pack(&mut phases, &frame_layers)[0].expect("rain falls");
                let drops: Vec<_> = units.iter().map(|&unit| drop_cycle(&gpu, unit)).collect();
                for (slot, ((cycle, age), (was, aged))) in drops.iter().zip(last.iter().flatten()).enumerate()
                {
                    let step = (cycle - was).rem_euclid(256.0);
                    assert!(step == 0.0 || step == 1.0, "at {time} s slot {slot} stepped {step} cycles");
                    if step == 0.0 {
                        let rate = (age - aged) * 60.0;
                        assert!(
                            (rate - 1.0).abs() < 0.05,
                            "at {time} s slot {slot} aged at {rate}× the clock"
                        );
                    }
                }
                last = Some(drops);
            }
        };
        // A minute's drizzle to rain, 0.8 to 1.0 of the kind's speed.
        run(1_800.0, &|time| 0.8 + 0.2 * ((time - 1_800.0) / 60.0) as f32);
        run(SHADER_CLOCK - 1.0, &|_| 1.0);
    }

    /// Z3 2a (pillar 15): a tier's difference is a pipeline constant, never the uniform: a layer packs the same
    /// on every tier, drawing as many drops and sheets.
    #[test]
    fn a_layer_packs_the_same_on_every_tier() {
        let layers = [Some(layer(PrecipitationKind::Rain, 1.0)), None, None];
        let packed: Vec<_> = (crate::quality::TierTable::shipped().tiers().iter())
            .map(|tier| {
                let settings = PrecipitationSettings {
                    drops: 1_000,
                    far_sheets: 2,
                    ..tier.render_settings().precipitation
                };
                let frame = FrameLayers {
                    layers: &layers,
                    time: 10.0,
                    air: [1.0, 0.5],
                    settings,
                    place: [0.0; 4],
                    water: None,
                    eye: [0.0; 3],
                };
                pack(&mut [SheetPhase::default(); KIND_COUNT], &frame)[0].expect("rain falls").0
            })
            .collect();
        assert!(packed.windows(2).all(|pair| pair[0] == pair[1]), "{packed:#?}");
        let wind = WindSettings::default();
        for kinds in [PrecipitationKinds::All, PrecipitationKinds::RainSnow] {
            for splashes in [false, true] {
                let settings = PrecipitationSettings { splashes, kinds, ..PrecipitationSettings::default() };
                let constant = (SPLASHES_CONSTANT, f64::from(u8::from(splashes)));
                assert_eq!(settings.constants(&wind)[0], constant, "{kinds:?}");
            }
        }
    }

    /// M6 H6b: a box's drops at the water are its share under the rest surface, column by column; none over open
    /// ground or off the map.
    #[test]
    fn the_drops_at_water_are_the_boxs_share_under_its_surface() {
        let look = KindLook::RAIN;
        let height = 2.0 * look.half_box[1];
        // The eye 1 m up: the rain's box from 3 + 1 - 9 = -5 m to 13 m.
        let eye = [0.0, 1.0, 0.0];
        let mut map = ShelterMap::open([-64.0, -64.0], 1.0, 128);
        assert_eq!(drops_at_water(&map, eye, &look, 8_000), 0, "no water");
        map.heights.fill(encode_height(-5.0 + 0.25 * height));
        assert_eq!(drops_at_water(&map, eye, &look, 8_000), 2_000, "a quarter of the box under it");
        map.heights.fill(encode_height(40.0));
        assert_eq!(drops_at_water(&map, eye, &look, 8_000), 8_000, "the whole box");
        // Water over the box's western half alone, its every column under it.
        for (index, texel) in map.heights.iter_mut().enumerate() {
            if (index % 128) as f32 - 64.0 >= 0.0 {
                *texel = SHELTER_OPEN;
            }
        }
        assert_eq!(drops_at_water(&map, eye, &look, 8_000), 4_000);
        assert_eq!(drops_at_water(&map, [500.0, 1.0, 0.0], &look, 8_000), 0, "off the map");
    }

    /// M6 H6b: the pipelines read the water's map where they take the water's fog and the tier's setting is on: so a
    /// zone without water, whose load gives them no water's fog, builds them as before.
    #[test]
    fn the_pipelines_read_the_water_where_they_take_its_fog() {
        let wind = WindSettings { volumes: 4, cpu_volumes: 4 };
        let target = (1, wgpu::TextureFormat::Depth32Float);
        let under = vec![(crate::fog::override_constant::UNDER_WATER, 1.0)];
        let settings = PrecipitationSettings::default();
        assert!(PipelineKey::new(target, true, &settings, &wind, under.clone()).reads_water());
        assert!(!PipelineKey::new(target, true, &settings, &wind, Vec::new()).reads_water(), "a dry zone");
        let off = PrecipitationSettings { water: false, ..settings };
        assert!(!PipelineKey::new(target, true, &off, &wind, under).reads_water(), "the probe's `off` arm");
    }

    #[test]
    fn the_sheets_draw_fused_after_the_resolve_on_a_tier_that_draws_them() {
        let wind = WindSettings { volumes: 4, cpu_volumes: 4 };
        let target = (1, wgpu::TextureFormat::Depth32Float);
        let key = |after: bool, settings: &PrecipitationSettings| {
            PipelineKey::new(target, after, settings, &wind, Vec::new()).sheets
        };
        let tiers = crate::quality::TierTable::shipped();
        for id in crate::quality::TierId::ALL {
            let settings = tiers.get(id).render_settings().precipitation;
            assert!(settings.fused_sheets, "{id:?}: fused on every tier");
            assert_eq!(key(true, &settings), settings.far_sheets > 0, "{id:?}: where it draws sheets");
            assert!(!key(false, &settings), "{id:?}: the main pass draws quads");
            let quads = PrecipitationSettings { fused_sheets: false, ..settings };
            assert!(!key(true, &quads), "{id:?}: the probe's `quads` arm");
        }
        let none = PrecipitationSettings { far_sheets: 0, ..PrecipitationSettings::default() };
        assert!(!key(true, &none), "no sheet, no pipeline");
        let w6 =
            PrecipitationSettings { kinds: PrecipitationKinds::RainSnow, ..PrecipitationSettings::default() };
        assert!(!key(true, &w6), "W6's arm draws no sheet");
    }

    #[test]
    fn a_fused_instance_holds_the_shaders_group_of_sheets() {
        let source = shaders::ShaderFile::Precipitation.compiled_in();
        assert!(source.contains(&format!("const PRECIPITATION_SHEET_GROUP: u32 = {SHEET_GROUP}u;")));
        // Up to the most a layer draws in as many instances as the shader counts groups.
        let instances = [1, 2, 3, 4, MAX_FAR_SHEETS].map(|sheets: u32| sheets.div_ceil(SHEET_GROUP));
        assert_eq!(instances, [1, 1, 1, 2, 3]);
    }

    #[test]
    fn a_layer_packs_as_the_shader_reads_it() {
        assert_eq!(size_of::<GpuLayer>(), 144);
        let rain = layer(PrecipitationKind::Rain, 0.5);
        let look = KindLook::RAIN;
        let gpu = GpuLayer::new(&rain, &look, (4_000, 3), [1.0, 2.0, 2.0, 64.0]);
        assert_eq!(gpu.counts[..3], [0, 4_000, 0], "splashes are the pipeline's");
        assert_eq!(gpu.motion[0], KindLook::RAIN.fall);
        assert_eq!(gpu.shelter, [1.0, 2.0, 2.0, 64.0]);
        // W6's opacity, to the bit: half the kind's at no density, all of it at full.
        assert_eq!(gpu.shape[3], look.opacity * (0.5 + 0.5 * 0.5));
        assert_eq!(gpu.storm, [look.curl, 3.0, look.sheet * sheet_share(0.5), 0.0]);
        let snow = GpuLayer::new(&layer(PrecipitationKind::Snow, 0.5), &KindLook::SNOW, (4_000, 0), [0.0; 4]);
        assert_ne!(gpu.counts[3], snow.counts[3], "each kind its own seed");
        // Each kind as `precipitation.wgsl` numbers it, its fall at the layer's speed; dust builds its opacity
        // with its density from a little of it.
        for (index, kind) in KINDS.into_iter().enumerate() {
            let look = KindLook::of(kind);
            let fast = Layer { speed: 1.5, ..layer(kind, 1.0) };
            let gpu = GpuLayer::new(&fast, &look, (10, 1), [0.0; 4]);
            assert_eq!((gpu.counts[0], gpu.counts[2]), (index as u32, 0), "{kind:?}");
            assert_eq!(gpu.motion[0], look.fall * 1.5, "{kind:?}");
            assert_eq!(gpu.shape[3], look.opacity, "{kind:?} at full density");
        }
        let thin = GpuLayer::new(&layer(PrecipitationKind::Dust, 0.0), &KindLook::DUST, (1, 0), [0.0; 4]);
        assert!(thin.shape[3] < 0.2 * KindLook::DUST.opacity && thin.storm[2] == 0.0);
    }

    /// M6 Y5e: a kind's streak table holds each column's two draws' words as `precipitation.wgsl` hashes them, whose
    /// 24 bits over 2^24 are the draws, for every column the table's sheets draw at any count of sheets a tier may
    /// draw, laid out as the shader reads it.
    #[test]
    fn a_kinds_streak_table_holds_its_columns_draws_as_the_shader_reads_them() {
        let source = shaders::ShaderFile::Precipitation.compiled_in();
        for declared in [
            format!("const PRECIPITATION_STREAK_SHEETS: u32 = {STREAK_SHEETS}u;"),
            format!("const PRECIPITATION_STREAK_COLUMNS: u32 = {STREAK_COLUMNS}u;"),
            format!("words: array<vec4<u32>, {STREAK_WORDS}>,"),
        ] {
            assert!(source.contains(&declared), "{declared}");
        }
        assert_eq!(STREAK_TABLE_BYTES, 12_288, "inside the phones' 16 KiB uniform binding");
        let tiers = crate::quality::TierTable::shipped();
        let most = tiers.tiers().iter().map(|tier| tier.render_settings().precipitation.far_sheets).max();
        assert_eq!(most, Some(STREAK_SHEETS), "the most a tier draws, each in the table");
        // Every column the table's sheets round their rings to (`precipitation_sheet_streaks`), at every count of
        // sheets, with one to spare for the GPU's `pow` rounding one higher.
        for count in 1..=MAX_FAR_SHEETS {
            for sheet in 0..count.min(STREAK_SHEETS) {
                let share = (f64::from(sheet) + 0.5) / f64::from(count);
                let distance = 30.0 * 5.0_f64.powf(share);
                let columns = (std::f64::consts::TAU * distance / 1.5).round();
                assert!(
                    columns < f64::from(STREAK_COLUMNS),
                    "{count} sheets, sheet {sheet}: {columns} columns"
                );
            }
        }
        for kind in STREAKING {
            let seed = KindLook::of(kind).seed();
            let words = streak_words(seed);
            assert_eq!(words.len(), STREAK_WORDS);
            for (sheet, column) in [(0, 0), (0, 1), (1, 280), (1, 419), (2, 479), (2, STREAK_COLUMNS - 1)] {
                let entry = (sheet * STREAK_COLUMNS + column) as usize;
                let key = particles_hash(seed ^ particles_hash(column ^ (sheet << 24)));
                let pair = &words[entry / 2][2 * (entry % 2)..][..2];
                let draws = pair.iter().map(|&word| (word >> 8) as f32 * (1.0 / 16_777_216.0));
                let what = format!("{kind:?}, {sheet}, {column}");
                assert_eq!(
                    draws.collect::<Vec<_>>(),
                    [particles_unit(key, 0), particles_unit(key, 1)],
                    "{what}"
                );
            }
            assert_eq!(
                GpuLayer::new(&layer(kind, 1.0), &KindLook::of(kind), (1, 3), [0.0; 4]).counts[3],
                seed
            );
        }
        let [rain, hail] = STREAKING.map(|kind| streak_words(KindLook::of(kind).seed()));
        assert_ne!(rain, hail, "each kind its own");
        assert_eq!(
            KINDS.map(streak_table),
            [Some(0), None, Some(1), None],
            "rain's and hail's, by their places"
        );
    }

    /// M6 Y5e: the streak table reads the hash bit for bit on the GPU: `precipitation.wgsl`'s own
    /// `precipitation_sheet_streaks` and `precipitation_sheet_draws`, compiled reading the table (over it in a uniform
    /// as the draw binds it) and hashing, give the same bits for rain's and hail's seeds at every column of every sheet
    /// of every count of sheets from 1 to 8, at its middle and on its edge, and past the table (the sheets past its
    /// third, and a ring wider than its columns), and each column's draws are the CPU's `particles_unit`.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_streak_table_reads_the_hashed_streaks_bit_for_bit() {
        let source = shaders::ShaderFile::Precipitation.compiled_in();
        let start = source.find("// A far sheet's streaks at `turns`").expect("the streaks");
        let end = source.find("// The streak table's pair").expect("the table's read");
        let declared = |name: &str| {
            let head = format!("const {name}:");
            source.lines().find(|line| line.starts_with(&head)).unwrap_or_else(|| panic!("{name}"))
        };
        let constants = [
            "PRECIPITATION_SHEET_SPACING",
            "PRECIPITATION_SHEET_LENGTH",
            "PRECIPITATION_STREAK_SHEETS",
            "PRECIPITATION_STREAK_COLUMNS",
        ]
        .map(declared)
        .join("\n");
        let program = |table: bool| {
            format!(
                "const PRECIPITATION_SHEET_TABLE: bool = {table};\n{constants}\n\
                 struct StreaksTest {{ counts: vec4<u32>, words: array<vec4<u32>, {STREAK_WORDS}> }}\n\
                 @group(0) @binding(0) var<uniform> precipitation: StreaksTest;\n\
                 fn precipitation_sheet_pair(index: u32) -> vec4<u32> {{ return precipitation.words[index]; }}\n\
                 {}\n{}",
                shaders::ShaderFile::ProceduralParticles.compiled_in(),
                &source[start..end],
            )
        };
        // x: the sheet in the low four bits and, above them, the column whose draws are read; y: the sheet's ring, m;
        // z: turns about the eye; w: meters fallen.
        let mut state = 0x6A09_E667_u32;
        let mut fallen = move || {
            state = particles_hash(state);
            (state >> 8) as f32 / 16_777_216.0 * 14.0
        };
        let mut inputs = Vec::new();
        for count in 1..=MAX_FAR_SHEETS {
            for sheet in 0..count {
                let share = (sheet as f32 + 0.5) / count as f32;
                let ring = std::f32::consts::TAU * 30.0 * 5.0_f32.powf(share);
                let columns = (ring / 1.5).round().max(1.0) as u32;
                for column in 0..columns {
                    let x = (sheet | column << 4) as f32;
                    inputs.push([x, ring, (column as f32 + 0.5) / columns as f32, fallen()]);
                    inputs.push([x, ring, column as f32 / columns as f32, fallen()]);
                }
            }
        }
        // Past the table's columns: a ring of 149 m, 624 columns, for each sheet it holds.
        let wide = std::f32::consts::TAU * 149.0;
        for sheet in 0..STREAK_SHEETS {
            for column in STREAK_COLUMNS - 8..624 {
                inputs.push([(sheet | column << 4) as f32, wide, (column as f32 + 0.5) / 624.0, fallen()]);
            }
        }
        let read = "vec4<f32>(precipitation_sheet_streaks(u32(input.x) & 15u, input.y, input.z, input.w), \
                    precipitation_sheet_draws(u32(input.x) & 15u, u32(input.x) >> 4u), 0.0)";
        let uniform_bytes = size_of::<[u32; 4]>() + size_of::<StreakTable>();
        let [table, hashed] = [true, false].map(|table| {
            shaders::GpuEvaluator::new(&program(table), Some(uniform_bytes), read, inputs.len())
        });
        for kind in STREAKING {
            let seed = KindLook::of(kind).seed();
            let mut uniform = bytemuck::bytes_of(&[0, 0, 0, seed]).to_vec();
            uniform.extend_from_slice(bytemuck::cast_slice(&streak_words(seed)));
            let (from_table, from_hash) =
                (table.evaluate(Some(&uniform), &inputs), hashed.evaluate(Some(&uniform), &inputs));
            let mut patterns = std::collections::BTreeSet::new();
            for ((input, a), b) in inputs.iter().zip(&from_table).zip(&from_hash) {
                let (sheet, column) = (input[0] as u32 & 15, input[0] as u32 >> 4);
                let what = format!("{kind:?}, sheet {sheet}, column {column}, {input:?}");
                assert_eq!(a.map(f32::to_bits), b.map(f32::to_bits), "{what}");
                let key = particles_hash(seed ^ particles_hash(column ^ (sheet << 24)));
                let draws = [particles_unit(key, 0), particles_unit(key, 1)];
                assert_eq!(
                    [a[1], a[2]].map(f32::to_bits),
                    draws.map(f32::to_bits),
                    "{what}: the CPU's draws"
                );
                patterns.insert(a[0].to_bits());
            }
            assert!(
                patterns.len() > inputs.len() / 8,
                "{kind:?}: the streaks read {} values",
                patterns.len()
            );
        }
    }

    /// The shelter's read (M6 V5d): the gather passes no constant, since it is the WGSL default, and the loads pass
    /// `SHELTER_GATHER` off alone, riding the receivers' constants (none with shadows off); every tier gathers; and
    /// every program that reads the shelter declares the constant, a bool on by default.
    #[test]
    fn the_gather_is_every_readers_default_and_the_loads_pass_one_constant() {
        use sapphire_rhi::wgpu::naga;

        assert_eq!(ShelterRead::default(), ShelterRead::Gather);
        assert_eq!(ShelterRead::Gather.constants(), None);
        assert_eq!(ShelterRead::Loads.constants(), Some((GATHER_CONSTANT, 0.0)));
        for tier in crate::quality::TierTable::shipped().tiers() {
            let settings = tier.render_settings();
            assert_eq!(settings.shelter_read, ShelterRead::Gather, "{:?}", tier.id);
            let shipped = settings.receiver_constants().expect("every tier casts shadows");
            assert!(shipped.iter().all(|(name, _)| *name != GATHER_CONSTANT), "{:?}", tier.id);
            let loads = crate::RenderSettings { shelter_read: ShelterRead::Loads, ..settings };
            let constants = loads.receiver_constants().expect("shadows");
            assert_eq!(constants, [&shipped[..], &[(GATHER_CONSTANT, 0.0)]].concat(), "{:?}", tier.id);
            let dark = crate::RenderSettings { shadows: None, ..loads };
            assert_eq!(dark.receiver_constants(), None, "{:?}: no receivers' constants to ride", tier.id);
        }
        for program in
            [Program::Environment, Program::Foliage, Program::Terrain, Program::Water, Program::VfxDecal]
        {
            let module = shaders::validate(program, &ShaderSources::compiled_in()).expect("validates");
            let found = module.overrides.iter().find(|(_, o)| o.name.as_deref() == Some(GATHER_CONSTANT));
            let (_, declared) = found.unwrap_or_else(|| panic!("{program:?} doesn't declare it"));
            let init = declared.init.expect("a default");
            assert!(
                matches!(
                    module.global_expressions[init],
                    naga::Expression::Literal(naga::Literal::Bool(true))
                ),
                "{program:?}"
            );
        }
    }

    /// The shelter's filtered read in one gather (M6 V5d, [`ShelterRead::Gather`]) is its four loads' to the bit on the
    /// GPU: `frame.wgsl`'s own `shelter_open`, built with `SHELTER_GATHER` on and off and bound as the renderer binds
    /// it (a non-filtering nearest sampler at the frame group's binding 10), over maps of a single texel, of odd sizes
    /// and of the stage's three tiles a side, near the origin and far from it, at random points across each and a few
    /// texels past every edge, on the texels' centres and corners along the edges, and far off the map; and both within
    /// a hair of the CPU's filter of the same four texels.
    #[test]
    #[ignore = "needs a GPU"]
    fn the_shelters_gather_reads_its_four_loads_bit_for_bit() {
        use sapphire_rhi::{GpuContext, GpuContextDesc, GpuInstance, GpuInstanceDesc};
        use wgpu::ShaderStages as S;

        let frame = shaders::ShaderFile::Frame.compiled_in();
        let start = frame.find("const SHELTER_ZERO: f32").expect("the shelter's constants");
        let end =
            frame.find("// Whether `position` is under the open sky").expect("the exposure, past the filter");
        let source = format!(
            "@group(0) @binding(0) var shelter_map: texture_2d<u32>;\n\
             @group(0) @binding(1) var<uniform> place: vec4<f32>;\n\
             @group(0) @binding(2) var<storage, read> probes: array<vec4<f32>>;\n\
             @group(0) @binding(3) var<storage, read_write> opens: array<f32>;\n\
             @group(0) @binding(10) var character_sampler: sampler;\n{}\n\
             @compute @workgroup_size(64)\n\
             fn cs_shelter(@builtin(global_invocation_id) id: vec3<u32>) {{\n\
                 if id.x < arrayLength(&probes) {{\n\
                     opens[id.x] = shelter_open(shelter_map, place, probes[id.x].xyz);\n\
                 }}\n\
             }}\n",
            &frame[start..end]
        );
        let instance = GpuInstance::new(&GpuInstanceDesc::default()).expect("instance");
        let gpu = GpuContext::new(&instance, &GpuContextDesc::default(), None).expect("device");
        let device = gpu.device();
        let module = device.create_shader_module(wgpu::ShaderModuleDescriptor {
            label: None,
            source: wgpu::ShaderSource::Wgsl(source.into()),
        });
        let buffer_entry = |binding, ty| wgpu::BindGroupLayoutEntry {
            binding,
            visibility: S::COMPUTE,
            ty: wgpu::BindingType::Buffer { ty, has_dynamic_offset: false, min_binding_size: None },
            count: None,
        };
        let layout = device.create_bind_group_layout(&wgpu::BindGroupLayoutDescriptor {
            label: None,
            entries: &[
                wgpu::BindGroupLayoutEntry {
                    binding: 0,
                    visibility: S::COMPUTE,
                    ty: wgpu::BindingType::Texture {
                        sample_type: wgpu::TextureSampleType::Uint,
                        view_dimension: wgpu::TextureViewDimension::D2,
                        multisampled: false,
                    },
                    count: None,
                },
                buffer_entry(1, wgpu::BufferBindingType::Uniform),
                buffer_entry(2, wgpu::BufferBindingType::Storage { read_only: true }),
                buffer_entry(3, wgpu::BufferBindingType::Storage { read_only: false }),
                wgpu::BindGroupLayoutEntry {
                    binding: 10,
                    visibility: S::COMPUTE,
                    ty: wgpu::BindingType::Sampler(wgpu::SamplerBindingType::NonFiltering),
                    count: None,
                },
            ],
        });
        let pipeline_layout = device.create_pipeline_layout(&wgpu::PipelineLayoutDescriptor {
            label: None,
            bind_group_layouts: &[Some(&layout)],
            immediate_size: 0,
        });
        let [gather, loads] = [1.0, 0.0].map(|on| {
            device.create_compute_pipeline(&wgpu::ComputePipelineDescriptor {
                label: None,
                layout: Some(&pipeline_layout),
                module: &module,
                entry_point: Some("cs_shelter"),
                compilation_options: wgpu::PipelineCompilationOptions {
                    constants: &[(GATHER_CONSTANT, on)],
                    ..Default::default()
                },
                cache: None,
            })
        });
        // The character prepass's sampler, which the world's frame group binds there: nearest, clamped to the edge.
        let sampler = device.create_sampler(&wgpu::SamplerDescriptor::default());
        let mut next = {
            let mut state = 0x9E37_79B9_u32;
            move || {
                state ^= state << 13;
                state ^= state >> 17;
                state ^= state << 5;
                state as f32 / u32::MAX as f32
            }
        };
        // (size, texels a meter, origin): one texel, odd sizes, the desktop and mobile cooks' three tiles a side.
        let maps = [
            (1, 1.0, [2.0, -3.0]),
            (37, 2.0, [-9.3, 4.1]),
            (192, 1.0, [-96.5, 1000.25]),
            (384, 2.0, [-96.0, -96.0]),
            (384, 2.0, [5123.5, -7781.0]),
        ];
        let (mut shut, mut open, mut between) = (0, 0, 0);
        for (size, texels_per_meter, origin) in maps {
            let heights = (0..size * size)
                .map(|_| if next() < 0.3 { SHELTER_OPEN } else { encode_height(-2.0 + 12.0 * next()) })
                .collect();
            let map = ShelterMap { origin, texels_per_meter, size, heights };
            assert!(map.is_valid());
            let at = |texel: f32, axis: usize| origin[axis] + texel / texels_per_meter;
            let reach = size as f32 + 6.0;
            let mut probes: Vec<[f32; 4]> = (0..6000)
                .map(|_| {
                    [at(-3.0 + reach * next(), 0), -3.0 + 14.0 * next(), at(-3.0 + reach * next(), 1), 0.0]
                })
                .collect();
            // The texels' centres and corners along every edge, each at a height under and over its occluders.
            let size = size as f32;
            let edges = [-2.0, -1.0, 0.0, 1.0, size - 2.0, size - 1.0, size, size + 1.0];
            for x in edges.iter().flat_map(|&x| [x, x + 0.5]) {
                for z in edges.iter().flat_map(|&z| [z, z + 0.5]) {
                    for y in [-2.5, 4.0, 11.0] {
                        probes.push([at(x, 0), y, at(z, 1), 0.0]);
                    }
                }
            }
            for far in [-1.0e4, 1.0e4] {
                probes.extend([[far, 0.0, origin[1], 0.0], [origin[0], 0.0, far, 0.0], [far, 0.0, far, 0.0]]);
            }
            let texture = device.create_texture(&wgpu::TextureDescriptor {
                label: None,
                size: wgpu::Extent3d { width: map.size, height: map.size, depth_or_array_layers: 1 },
                mip_level_count: 1,
                sample_count: 1,
                dimension: wgpu::TextureDimension::D2,
                format: wgpu::TextureFormat::R16Uint,
                usage: wgpu::TextureUsages::TEXTURE_BINDING | wgpu::TextureUsages::COPY_DST,
                view_formats: &[],
            });
            upload(gpu.queue(), &texture, map.size, &map.heights);
            let view = texture.create_view(&Default::default());
            let buffer = |bytes: &[u8], usage: wgpu::BufferUsages| {
                let buffer = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes.len() as u64,
                    usage: usage | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                gpu.queue().write_buffer(&buffer, 0, bytes);
                buffer
            };
            let place = [origin[0], origin[1], texels_per_meter, size];
            let place = buffer(bytemuck::bytes_of(&place), wgpu::BufferUsages::UNIFORM);
            let inputs = buffer(bytemuck::cast_slice(&probes), wgpu::BufferUsages::STORAGE);
            let bytes = (probes.len() * size_of::<f32>()) as u64;
            let read = |pipeline: &wgpu::ComputePipeline| -> Vec<f32> {
                let usage = wgpu::BufferUsages::STORAGE | wgpu::BufferUsages::COPY_SRC;
                let results = buffer(&vec![0; bytes as usize], usage);
                let readback = device.create_buffer(&wgpu::BufferDescriptor {
                    label: None,
                    size: bytes,
                    usage: wgpu::BufferUsages::MAP_READ | wgpu::BufferUsages::COPY_DST,
                    mapped_at_creation: false,
                });
                let group = device.create_bind_group(&wgpu::BindGroupDescriptor {
                    label: None,
                    layout: &layout,
                    entries: &[
                        wgpu::BindGroupEntry {
                            binding: 0,
                            resource: wgpu::BindingResource::TextureView(&view),
                        },
                        wgpu::BindGroupEntry { binding: 1, resource: place.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 2, resource: inputs.as_entire_binding() },
                        wgpu::BindGroupEntry { binding: 3, resource: results.as_entire_binding() },
                        wgpu::BindGroupEntry {
                            binding: 10,
                            resource: wgpu::BindingResource::Sampler(&sampler),
                        },
                    ],
                });
                let mut encoder = device.create_command_encoder(&Default::default());
                {
                    let mut pass = encoder.begin_compute_pass(&Default::default());
                    pass.set_pipeline(pipeline);
                    pass.set_bind_group(0, &group, &[]);
                    pass.dispatch_workgroups(probes.len().div_ceil(64) as u32, 1, 1);
                }
                encoder.copy_buffer_to_buffer(&results, 0, &readback, 0, bytes);
                gpu.queue().submit([encoder.finish()]);
                readback.map_async(wgpu::MapMode::Read, .., |result| result.expect("map"));
                device.poll(wgpu::PollType::wait_indefinitely()).expect("poll");
                bytemuck::pod_collect_to_vec(&readback.get_mapped_range(..).expect("mapped"))
            };
            let (gathered, loaded) = (read(&gather), read(&loads));
            for ((probe, gathered), loaded) in probes.iter().zip(&gathered).zip(&loaded) {
                assert_eq!(gathered.to_bits(), loaded.to_bits(), "{size} texels, at {probe:?}");
                let cpu = cpu_open(&map, *probe);
                assert!(
                    (gathered - cpu).abs() <= 1.0e-3,
                    "{size} texels, at {probe:?}: {gathered} on the CPU {cpu}"
                );
                match *gathered {
                    0.0 => shut += 1,
                    1.0 => open += 1,
                    _ => between += 1,
                }
            }
        }
        assert!(shut > 1000 && open > 1000 && between > 1000, "{shut} shut, {open} open, {between} between");
    }

    /// The CPU's `shelter_open`: the four texels about `probe` filtered as the shader filters them.
    fn cpu_open(map: &ShelterMap, probe: [f32; 4]) -> f32 {
        let texel = [0, 1].map(|axis| (probe[2 * axis] - map.origin[axis]) * map.texels_per_meter - 0.5);
        let low = texel.map(f32::floor);
        let open = |dx: f32, dz: f32| {
            let (x, z, size) = (low[0] + dx, low[1] + dz, map.size as f32);
            let on = (0.0..size).contains(&x) && (0.0..size).contains(&z);
            let height = on.then(|| decode_height(map.heights[z as usize * map.size as usize + x as usize]));
            if height.flatten().is_some_and(|height| probe[1] < height) { 0.0 } else { 1.0 }
        };
        let mix = |a: f32, b: f32, t: f32| a + (b - a) * t;
        let t = [texel[0] - low[0], texel[1] - low[1]];
        mix(mix(open(0.0, 0.0), open(1.0, 0.0), t[0]), mix(open(0.0, 1.0), open(1.0, 1.0), t[0]), t[1])
    }
}
